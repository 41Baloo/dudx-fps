use super::{figure_walker::THREADS, *};
use crate::{
    tests::with_saved_client,
    walk::{FrameFigures, SkipGuard},
};
use p101_engine::abi::{ChildArray, Transform};
use p101_hooks::{
    StopSignal, VtableCopy, Walker,
    testing::{FieldAccess, fake_function, new_object},
};
use std::{
    array::from_fn,
    collections::HashSet,
    sync::{LazyLock, Mutex},
    thread::{self, ThreadId},
    time::{Duration, Instant},
};

/// The address of a list whose jobs were started, and the thread if it was walking.
type StartedJobs = (usize, Option<ThreadId>);

static STARTED_JOBS: LazyLock<Mutex<HashSet<StartedJobs>>> = LazyLock::new(Mutex::default);

extern "system-unwind" fn start_jobs(process: *mut UpdateProcess, _: *mut Node) {
    let list = unsafe { (*process).jobs.addr() };
    let walker = Walker::try_with(|_| thread::current().id());
    STARTED_JOBS.lock().unwrap().insert((list, walker));
}

extern "system-unwind" fn make_list(memory: *mut JobList, _: u16, _: u32, _: u32) -> *mut JobList {
    memory
}

struct Crowd {
    engine: Live<Engine>,
    random: fastrand::Rng,
    root: *mut Node,
    process: *mut UpdateProcess,
    figures: Vec<*mut Node>,
    nodes: Vec<*mut Node>,
}

impl Crowd {
    const OBJECT_BYTES: usize = 0x1000;

    /// Makes a world of figures, and after each a tree that is none.
    fn new(engine: Live<Engine>) -> Self {
        const FIGURE_COUNT: usize = 60;
        SkipGuard::create_vtable(engine).unwrap();
        let overrides = [ParallelWalk::root_override(engine).unwrap()];
        let root_vtable = VtableCopy::new(engine, overrides).unwrap();
        let process: *mut UpdateProcess = new_object(
            engine.update_process.start_jobs.vtable().addr(),
            Self::OBJECT_BYTES,
        );
        unsafe { (*process).jobs = Box::leak(Box::default()) };
        let mut crowd = Self {
            engine,
            random: fastrand::Rng::with_seed(7),
            root: null_mut(),
            process,
            figures: Vec::new(),
            nodes: Vec::new(),
        };
        let trees: Vec<_> = (0..2 * FIGURE_COUNT).map(|_| crowd.new_tree()).collect();
        crowd.root = crowd.new_node(&trees);
        engine.node.local.set(crowd.root, Transform::IDENTITY);
        engine.node.world.set(crowd.root, Transform::IDENTITY);
        assert!(unsafe { root_vtable.install_on(crowd.root) });
        crowd.figures = trees.into_iter().step_by(2).collect();
        crowd
    }

    fn new_tree(&mut self) -> *mut Node {
        let mesh = self.engine.map(|e| &e.mesh);
        let meshes = [(); 100].map(|()| {
            let node: *mut Node = new_object(mesh.vtable.address().addr(), Self::OBJECT_BYTES);
            let bound = from_fn(|_| self.random.f32() + 0.1);
            mesh.local_bound.set(node.cast(), bound);
            node
        });
        let root = self.new_node(&meshes);
        self.nodes.extend(meshes.into_iter().chain([root]));
        root
    }

    fn new_node(&self, children: &[*mut Node]) -> *mut Node {
        let layout = &self.engine.node;
        let node = new_object(layout.vtable.address().addr(), Self::OBJECT_BYTES);
        layout.reference_count.set(node, 1);
        let len = children.len() as u16;
        let child_array = ChildArray {
            items: children.to_vec().leak().as_mut_ptr(),
            capacity: len,
            len,
            non_null_count: len,
            grow_by: 1,
        };
        layout.children.set(node, child_array);
        (children.iter()).for_each(|&child| layout.parent.set(child, node));
        node
    }

    fn start_walkers() {
        let threads = (0..FigureWalker::COUNT).map(|_| {
            let run = || FigureWalker::run(&StopSignal::default());
            thread::spawn(run).thread().clone()
        });
        assert!(THREADS.set(threads.collect()).is_ok());
    }

    fn walk(&self, update_node: UpdateNode) -> Vec<(Transform, [f32; 4])> {
        let layout = &self.engine.node;
        for &figure in &self.figures {
            FrameFigures::with(|frame| frame.add_update(figure, false));
        }
        WorldRoot::begin_update(self.root);
        unsafe { update_node(self.root, self.process) };
        WorldRoot::end_update();
        let nodes = self.nodes.iter().chain([&self.root]);
        nodes
            .map(|&node| (layout.world.get(node), layout.world_bound.get(node)))
            .collect()
    }

    fn check_walk(&mut self) {
        for &node in &self.nodes {
            let transform = Transform {
                rotation: from_fn(|_| self.random.f32() - 0.5),
                translation: from_fn(|_| self.random.f32() * 10.0),
                scale: self.random.f32() + 0.5,
            };
            self.engine.node.local.set(node, transform);
        }
        let placements = self.walk(WalkScene::site().replacement);
        let queued_count = FrameFigures::with(|frame| frame.queued.len());
        assert_eq!(queued_count, self.figures.len());
        let game_walk = self.engine.map(|e| &e.node.update.target).function();
        assert!(self.walk(game_walk) == placements);
    }
}

#[test]
#[ignore = "run by `cargo xtask check-client FOLDER`"]
fn walks_of_several_threads_match_the_game() {
    with_saved_client(
        |engine| {
            let process = &mut engine.update_process;
            process.start_jobs.target = fake_function(start_jobs);
            process.make_job_list = fake_function(make_list);
        },
        |engine| {
            let mut crowd = Crowd::new(engine);
            crowd.check_walk();
            Crowd::start_walkers();
            let start = Instant::now();
            while STARTED_JOBS.lock().unwrap().is_empty() {
                crowd.check_walk();
                assert!(start.elapsed() < Duration::from_secs(20), "no walker helps");
            }
            (0..200).for_each(|_| crowd.check_walk());

            let started = STARTED_JOBS.lock().unwrap();
            let threads: HashSet<_> = started.iter().map(|(_, thread)| thread.unwrap()).collect();
            let lists: HashSet<_> = started.iter().map(|(list, _)| list).collect();
            assert_eq!([lists.len(), threads.len()], [started.len(); 2]);
        },
    );
}
