use super::*;
use crate::{tests::*, walk::UnusedSkeletons};
use fastrand::Rng;
use p101_engine::{
    Engine,
    abi::{ExtraData, Name, PaletteEntry, PoseHandler, TargetId},
};
use std::{cell::Cell, ffi::CString, mem::zeroed, ptr::null_mut};

thread_local! {
    static SEARCHES: Cell<usize> = const { Cell::new(0) };
}

/// A palette that searches a figure with the client's own code.
struct FakePalette;

impl FakePalette {
    const BUCKET_COUNT: u32 = 61;

    extern "system-unwind" fn find(palette: *mut ObjectPalette, name: *const c_char) -> *mut Node {
        Self::find_cached(palette, name).unwrap_or_else(|| {
            SEARCHES.set(SEARCHES.get() + 1);
            let found = Self::search(palette, name);
            if !found.is_null() {
                Self::insert(palette, name, found);
            }
            found
        })
    }

    fn search(palette: *mut ObjectPalette, name: *const c_char) -> *mut Node {
        let root = engine().object_palette.search_root.get(palette);
        let find = read_method(root, &engine().node.find_by_name);
        unsafe { find(root, &name.cast_mut().cast()) }
    }

    /// Returns the node that the palette has cached, if any. The client's own code answers: without
    /// a figure to search, it looks nowhere else.
    fn find_cached(palette: *mut ObjectPalette, name: *const c_char) -> Option<*mut Node> {
        let layout = on_game_thread(|game| game.engine().map(|e| &e.object_palette));
        let root = layout.search_root.get(palette);
        layout.search_root.set(palette, null_mut());
        let found = unsafe { layout.map(|palette| &palette.find.target).function()(palette, name) };
        layout.search_root.set(palette, root);
        (!found.is_null()).then_some(found)
    }

    extern "system-unwind" fn insert(
        palette: *mut ObjectPalette,
        name: *const c_char,
        object: *mut Node,
    ) {
        assert_eq!(Self::find_cached(palette, name), None);
        let bucket = BoneSearch::hash(unsafe { CStr::from_ptr(name) }) % Self::BUCKET_COUNT;
        let buckets = engine().object_palette.buckets.get(palette);
        let bucket = buckets.wrapping_add(bucket as usize);
        let next = unsafe { bucket.read() };
        let entry = Box::leak(Box::new(PaletteEntry { next, name, object }));
        unsafe { bucket.write(entry) };
    }

    extern "system-unwind" fn clear(_: *mut ObjectPalette) {}

    extern "system-unwind" fn delete(palette: *mut ObjectPalette, _: u32) -> *mut ObjectPalette {
        palette
    }
}

struct Fixture {
    names: Vec<*const c_char>,
    node_vtable: usize,
    leaf_vtable: usize,
    skeleton_vtable: usize,
    unknown_vtable: usize,
    unsearchable_data: *mut ExtraData,
}

struct TestFigure {
    root: *mut Node,
    palette: *mut ObjectPalette,
    handler: *mut PoseHandler,
    requested: Vec<*const c_char>,
}

impl Fixture {
    const NAME_COUNT: usize = 32;
    /// The names from this one on belong to no node.
    const FIRST_MISSING_NAME: usize = 24;

    fn new(engine: &'static mut Engine) -> Self {
        extern "system-unwind" fn find_nothing(_: *mut Node, _: *const *mut Name) -> *mut Node {
            null_mut()
        }

        engine.object_palette.insert.target = fake_function(FakePalette::insert);
        let engine = start(engine);
        UnusedSkeletons::start(engine).unwrap();
        let cut = &CUT;
        install_fake(FindBone::site(), FakePalette::find, cut);
        install_fake(ClearPalette::site(), FakePalette::clear, cut);
        install_fake(DeletePalette::site(), FakePalette::delete, cut);
        let layout = &engine.node;
        let name = |text: String| CString::new(text).unwrap().into_raw().cast_const();
        let unsearchable_name = name("NoTraverse".into()).cast_mut().cast();
        TestGame::write_global(&layout.unsearchable_name, unsearchable_name);
        let unsearchable_data = fake_object(0);
        let data_name = &engine.extra_data.name;
        data_name.set(unsearchable_data, unsearchable_name);
        let vtable = |find| {
            let vtable = fake_object(0);
            layout.find_by_name.slot.set(vtable, Some(find));
            vtable.addr()
        };
        Self {
            names: (0..Self::NAME_COUNT)
                .map(|at| name(format!("b{at}")))
                .collect(),
            node_vtable: layout.vtable.address().addr(),
            leaf_vtable: vtable(engine.map(|e| &e.node.find_self).function()),
            skeleton_vtable: UnusedSkeletons::skipped_vtable().unwrap().addr(),
            unknown_vtable: vtable(find_nothing),
            unsearchable_data,
        }
    }

    fn object(&self, vtable: usize, name: Option<usize>, children: &[*mut Node]) -> *mut Node {
        let node = fake_object(vtable);
        let name = name.map_or(null_mut(), |name| self.names[name].cast_mut().cast());
        engine().node.name.set(node, name);
        set_children(node, children);
        node
    }

    fn random_tree(&self, random: &mut Rng, depth: usize) -> *mut Node {
        let name = random.usize(..Self::NAME_COUNT);
        let name = Some(name).filter(|name| *name < Self::FIRST_MISSING_NAME);
        if depth == 0 || depth < 3 && random.usize(..4) == 0 {
            return self.object(self.leaf_vtable, name, &[]);
        }
        let children = [(); 4].map(|()| match random.usize(..8) {
            0 => null_mut(),
            _ => self.random_tree(random, depth - 1),
        });
        let is_skeleton = depth < 3 && random.usize(..8) == 0;
        let vtable = if is_skeleton {
            self.skeleton_vtable
        } else {
            self.node_vtable
        };
        let node = self.object(vtable, name, &children);
        if depth < 3 && random.usize(..12) == 0 {
            let list = vec![self.unsearchable_data].leak().as_mut_ptr();
            engine().node.extra_data.set(node, list);
            engine().node.extra_count.set(node, 1);
        }
        node
    }

    /// Makes a figure with an animation that requests these bones.
    fn figure(&self, root: *mut Node, requested: &[usize]) -> TestFigure {
        let (palette, handler, binding) = (fake_object(0), fake_object(0), fake_object(0));
        let layout = &engine().object_palette;
        layout.bucket_count.set(palette, FakePalette::BUCKET_COUNT);
        layout.buckets.set(palette, fake_object(0));
        layout.search_root.set(palette, root);
        let layout = &engine().controller_manager;
        let controller = fake_object(layout.vtable.address().addr());
        layout.palette.set(controller, palette);
        layout.binding.set(controller, binding);
        layout.handler.set(controller, handler);
        engine().node.first_controller.set(root, controller);
        let requested: Vec<_> = requested.iter().map(|&name| self.names[name]).collect();
        let targets = requested.iter().map(|&name| TargetId {
            names: [name; 5],
            ..unsafe { zeroed() }
        });
        let targets = targets.collect::<Vec<_>>().leak();
        let count = targets.len().try_into().unwrap();
        layout.target_ids.set(binding, targets.as_mut_ptr());
        layout.target_id_count.set(binding, count);
        layout.expected_target_count.set(binding, count);
        TestFigure {
            root,
            palette,
            handler,
            requested,
        }
    }
}

impl TestFigure {
    fn attach_part(&self, part: *mut Node) {
        unsafe { engine().node.children.get(self.root).items.write(part) };
    }

    /// Finds these bones through our hook, checks each against the game's own search, and returns
    /// how often the game searched.
    fn count_searches(&self, names: &[*const c_char]) -> usize {
        SEARCHES.set(0);
        for &name in names {
            let cached = FakePalette::find_cached(self.palette, name);
            let found = unsafe { FindBone::entry(self.palette, name) };
            let expected = cached.unwrap_or_else(|| FakePalette::search(self.palette, name));
            assert_eq!(found, expected);
            let cached = FakePalette::find_cached(self.palette, name);
            assert_eq!(cached.unwrap_or(null_mut()), expected);
        }
        SEARCHES.get()
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn index_matches_engine_search() {
    in_own_process(|engine| {
        let fixture = Fixture::new(engine);
        let mut random = Rng::with_seed(7);
        let requested: Vec<_> = (0..Fixture::NAME_COUNT).step_by(2).collect();
        for _ in 0..600 {
            let root = fixture.random_tree(&mut random, 4);
            let figure = fixture.figure(root, &requested);
            figure.count_searches(&fixture.names);
            figure.count_searches(&fixture.names);
        }
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn index_costs_one_search_per_binding() {
    let invalidations: [fn(&TestFigure); 4] = [
        |figure| unsafe { ClearPalette::entry(figure.palette) },
        |figure| unsafe {
            DeletePalette::entry(figure.palette, 1);
        },
        |figure| {
            let targets = &engine().controller_manager.targets;
            targets.set(figure.handler, fake_object(0));
        },
        |_| BoneSearch::on_frame_end(),
    ];
    in_own_process(|engine| {
        let fixture = Fixture::new(engine);
        let [first, second, late_bone, missing] = [0, 1, 2, 3];
        let leaf = |name| fixture.object(fixture.leaf_vtable, Some(name), &[]);
        let figure_with = |part| {
            let root = fixture.object(fixture.node_vtable, None, &[part, leaf(first)]);
            fixture.figure(root, &[missing, second, late_bone, first])
        };
        let bind = |figure: TestFigure| figure.count_searches(&figure.requested);
        let figure = || figure_with(null_mut());
        assert_eq!(bind(figure()), 1);
        let skeleton = fixture.object(fixture.skeleton_vtable, Some(late_bone), &[leaf(second)]);
        assert_eq!(bind(figure_with(skeleton)), 3);
        assert_eq!(bind(figure_with(skeleton)), 3, "the root was found before");
        let unknown_object = fixture.object(fixture.unknown_vtable, None, &[]);
        assert_eq!(bind(figure_with(unknown_object)), 4);

        for invalidate in invalidations {
            let figure = figure();
            assert_eq!(figure.count_searches(&figure.requested[..2]), 1);
            invalidate(&figure);
            figure.attach_part(leaf(late_bone));
            assert_eq!(bind(figure), 1);
        }
        let bound = figure();
        let layout = &self::engine().controller_manager;
        layout.target_count.set(bound.handler, 4);
        let missing = fixture.names[missing];
        assert_eq!(bound.count_searches(&[missing; 2]), 2);
        let bucket_count = &self::engine().object_palette.bucket_count;
        bucket_count.set(bound.palette, 0);
        let is_cached = on_game_thread(|game| BoneSearch::is_cached(game, bound.palette, missing));
        assert_eq!(is_cached, Err(CutError::NoBuckets));
    });
}
