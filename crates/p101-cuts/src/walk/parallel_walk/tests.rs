use super::{figure_walker::THREADS, *};
use crate::{
    tests::*,
    walk::{FrameFigures, SkipGuard, Walks},
};
use p101_engine::abi::Transform;
use p101_hooks::{StopSignal, VtableCopy, Walker};
use std::{
    array::from_fn,
    collections::HashSet,
    ptr::null_mut,
    sync::{LazyLock, Mutex},
    thread::{self, ThreadId},
    time::Instant,
};

/// The address of a list whose jobs were started, and the thread if it was walking.
type StartedJobs = (usize, Option<ThreadId>);

static STARTED_JOBS: LazyLock<Mutex<HashSet<StartedJobs>>> = LazyLock::new(Mutex::default);

/// The world transform and bound of a node.
type Placement = (Transform, [f32; 4]);

extern "system-unwind" fn start_jobs(process: *mut UpdateProcess, _: *mut Node) {
    let list = unsafe { (*process).jobs.addr() };
    let mut started = STARTED_JOBS.lock().unwrap();
    started.insert((list, Walker::try_with(|_| thread::current().id())));
}

extern "system-unwind" fn make_list(
    memory: *mut JobList,
    max_concurrent: u16,
    flag: u32,
    buckets: u32,
) -> *mut JobList {
    assert_eq!((max_concurrent, flag, buckets), (0x20, 7, 61));
    memory
}

/// An MXCSR that sets denormal results to zero, which no thread does by itself.
pub(super) const TEST_MXCSR: u32 = 0x9f80;

/// Returns a walk without the game's process.
pub(super) fn test_walk(engine: Live<Engine>) -> ParallelWalk {
    ParallelWalk {
        engine,
        process: Default::default(),
        job_list: Default::default(),
        mxcsr: TEST_MXCSR,
    }
}

/// A world with a crowd in it, which the client's own code walks through.
struct Crowd {
    engine: Live<Engine>,
    random: fastrand::Rng,
    root: *mut Node,
    process: *mut UpdateProcess,
    figures: Vec<*mut Node>,
    nodes: Vec<*mut Node>,
}

impl Crowd {
    const FIGURE_COUNT: usize = 60;
    const ROUND_COUNT: usize = 200;

    fn new(engine: &'static mut Engine) -> Self {
        TestGame::replace(&mut engine.update_process.start_jobs, start_jobs);
        engine.update_process.make_job_list = fake_function(make_list);
        let engine = start(engine);
        SkipGuard::create_vtable(engine).unwrap();
        let overrides = [ParallelWalk::root_override(engine).unwrap()];
        let root_vtable = VtableCopy::new(engine, overrides).unwrap();
        let root = fake_node(null_mut());
        assert!(unsafe { root_vtable.install_on(root) });

        let mut jobs = JobList::default();
        jobs.max_concurrent = 0x20;
        jobs.flag = 7;
        jobs.bucket_count = 61;
        let process: *mut UpdateProcess =
            fake_object(engine.update_process.start_jobs.vtable().addr());
        unsafe { (*process).jobs = Box::leak(Box::new(jobs)) };
        let mut crowd = Self {
            engine,
            random: fastrand::Rng::with_seed(7),
            root,
            process,
            figures: Vec::new(),
            nodes: Vec::new(),
        };
        crowd.add_children();
        engine.node.local.set(root, Transform::IDENTITY);
        crowd
    }

    fn start_walkers() {
        let threads = (0..FigureWalker::COUNT).map(|_| {
            let run = || FigureWalker::run(&StopSignal::default());
            thread::spawn(run).thread().clone()
        });
        assert!(THREADS.set(threads.collect()).is_ok());
    }

    /// Adds the figures, and after each a tree that is none.
    fn add_children(&mut self) {
        let trees = (0..2 * Self::FIGURE_COUNT).map(|_| self.add_tree());
        let trees: Vec<_> = trees.collect();
        set_children(self.root, &trees);
        self.figures = trees.into_iter().step_by(2).collect();
    }

    /// Returns the root of a tree with a hundred meshes.
    fn add_tree(&mut self) -> *mut Node {
        let mesh = &self.engine.mesh;
        let meshes = [(); 100].map(|()| {
            let node: *mut Node = fake_object(mesh.vtable.address().addr());
            let bound = from_fn(|_| self.random.f32() + 0.1);
            mesh.local_bound.set(node.cast(), bound);
            node
        });
        let root = fake_node(null_mut());
        set_children(root, &meshes);
        self.nodes.push(root);
        self.nodes.extend(meshes);
        root
    }

    fn move_all(&mut self) {
        for &node in &self.nodes {
            let transform = Transform {
                rotation: from_fn(|_| self.random.f32() - 0.5),
                translation: from_fn(|_| self.random.f32() * 10.0),
                scale: self.random.f32() + 0.5,
            };
            self.engine.node.local.set(node, transform);
        }
    }

    /// Returns where a walk has placed all nodes.
    fn walk(&self, update_node: UpdateNode) -> Vec<Placement> {
        let layout = &self.engine.node;
        let nodes = self.nodes.iter().chain([&self.root]);
        for &figure in &self.figures {
            FrameFigures::with(|frame| frame.add_update(figure, false));
        }
        WorldRoot::begin_update(self.root);
        unsafe { update_node(self.root, self.process) };
        WorldRoot::end_update();
        nodes
            .map(|&node| (layout.world.get(node), layout.world_bound.get(node)))
            .collect()
    }

    /// Moves all nodes and compares the walk through the hook with that of the engine alone.
    fn assert_same_walk(&mut self, queued_count: usize) {
        self.move_all();
        let placements = self.walk(read_method(self.root, &self.engine.node.update));
        let count = FrameFigures::with(|frame| frame.queued.len());
        assert_eq!(count, queued_count);
        let update_node = self.engine.map(|e| &e.node.update.target).function();
        assert!(self.walk(update_node) == placements);
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn parallel_walk_matches_engine() {
    in_own_process(|engine| {
        let mut crowd = Crowd::new(engine);
        crowd.assert_same_walk(0);
        assert_eq!(
            crowd.engine.node.world.get(crowd.root),
            Transform::IDENTITY,
            "the first walk moves the root"
        );
        crowd.assert_same_walk(Crowd::FIGURE_COUNT);
        Crowd::start_walkers();
        let start = Instant::now();
        while STARTED_JOBS.lock().unwrap().is_empty() {
            crowd.walk(read_method(crowd.root, &crowd.engine.node.update));
            assert!(
                start.elapsed() < FigureWalker::MAX_SLEEP * 9 / 10,
                "nobody wakes the walkers"
            );
        }
        for _ in 0..Crowd::ROUND_COUNT {
            crowd.assert_same_walk(Crowd::FIGURE_COUNT);
        }

        let foreign_vtable = VtableCopy::new(crowd.engine, []).unwrap();
        assert!(unsafe { foreign_vtable.install_on(crowd.figures[0]) });
        crowd.assert_same_walk(Crowd::FIGURE_COUNT - 1);
        assert!(unsafe { foreign_vtable.remove_from(crowd.figures[0]) });
        crowd.assert_same_walk(Crowd::FIGURE_COUNT);

        Walks::on_frame_end();
        let unknown_vtable = fake_object::<Node>(0).addr();
        unsafe { crowd.process.cast::<usize>().write(unknown_vtable) };
        crowd.assert_same_walk(0);

        let started = STARTED_JOBS.lock().unwrap();
        let threads: HashSet<_> = started.iter().map(|(_, thread)| thread.unwrap()).collect();
        let lists: HashSet<_> = started.iter().map(|(list, _)| list).collect();
        assert_eq!(started.len(), lists.len(), "two walkers share a list");
        assert_eq!(started.len(), threads.len(), "a walker uses two lists");
        assert!(threads.len() > 1);
    });
}
