use super::*;
use crate::{frame_counter::FrameCounter, tests::*};
use p101_engine::{
    FieldOffset,
    abi::{DenseArray, mesh::SkinningModifier},
};
use std::{
    cell::Cell,
    ptr::{dangling_mut, null_mut},
};

thread_local! {
    static UPDATES: Cell<usize> = const { Cell::new(0) };
}

struct Fixture {
    engine: &'static Engine,
    root: *mut Node,
    figure: *mut Node,
    mesh: *mut Node,
    /// The first bone of the current skeleton.
    skeleton: *mut Node,
}

impl Fixture {
    extern "system-unwind" fn update_node(_: *mut Node, _: *mut UpdateProcess) {
        UPDATES.set(UPDATES.get() + 1);
    }

    extern "system-unwind" fn collect(_: *mut Node, _: *const Rtti, _: *mut c_void) {}

    fn new(engine: &'static mut Engine) -> Self {
        let layout = &mut engine.node;
        TestGame::replace(&mut layout.update, Self::update_node);
        TestGame::replace(&mut layout.collect, Self::collect);
        let engine = start(engine);
        UnusedSkeletons::start(engine).unwrap();
        let root = fake_node(null_mut());
        let figure = Self::new_figure();
        set_children(root, &[figure]);
        Self {
            engine: engine.get(),
            root,
            figure,
            mesh: fake_object(engine.mesh.vtable.address().addr()),
            skeleton: null_mut(),
        }
    }

    fn new_figure() -> *mut Node {
        let figure = fake_node(null_mut());
        let name = Node::FIGURE_ROOT_NAME.as_ptr().cast_mut().cast();
        engine().node.name.set(figure, name);
        figure
    }

    fn new_skeleton<const N: usize>() -> [*mut Node; N] {
        let bones = [(); N].map(|()| fake_node(null_mut()));
        for pair in bones.windows(2) {
            set_children(pair[0], &pair[1..]);
        }
        engine().node.flags.set(bones[0], Node::HIDDEN);
        bones
    }

    /// Gives the figure a new skeleton beside these children.
    fn replace_skeleton(&mut self, others: &[*mut Node]) -> [*mut Node; 9] {
        let bones = Self::new_skeleton();
        self.skeleton = bones[0];
        set_children(self.figure, &[others, &bones[..1]].concat());
        bones
    }

    fn list<T>(items: &[*mut T]) -> DenseArray<T> {
        let count = items.len() as u32;
        DenseArray {
            items: items.to_vec().leak().as_mut_ptr(),
            capacity: count,
            len: count,
        }
    }

    fn bind_skin(&self, bones: &[*mut Node], root_parent: *mut Node) {
        let skin: *mut SkinningModifier = object_of_class("NiSkinningMeshModifier");
        let draw_state = &self.engine.mesh.draw_state;
        let draw_state = draw_state.address_in(self.mesh.cast()).unwrap();
        unsafe {
            (*skin).bone_count = bones.len() as u32;
            (*skin).bones = bones.to_vec().leak().as_mut_ptr();
            (*skin).root_parent = root_parent;
            (*draw_state).modifiers[0] = skin.cast();
            (*draw_state).modifier_count = 1;
        }
    }

    /// Lets the game find a bone of the figure by a new name.
    fn find_by_name(&self, bone: *mut Node) {
        let layout = &self.engine.node;
        let name = fake_object(0);
        layout.name.set(bone, name);
        let find = read_method(self.figure, &layout.find_by_name);
        assert_eq!(unsafe { find(self.figure, &name) }, bone);
    }

    fn is_skipped(&self, node: *mut Node) -> bool {
        UPDATES.set(0);
        unsafe { read_method(node, &self.engine.node.update)(node, null_mut()) };
        UPDATES.get() == 0
    }

    fn run_frame(&self) {
        FrameCounter::advance();
        on_game_thread(|game| UnusedSkeletons::scan(game, self.root));
    }

    fn is_skipped_after_scan(&self) -> bool {
        self.run_frame();
        self.is_skipped(self.skeleton)
    }

    fn assert_updated_after(&self, request: impl FnOnce()) {
        request();
        assert!(!self.is_skipped(self.skeleton));
        assert!(self.is_skipped_after_scan());
    }

    fn assert_updated_while<T, V>(
        &self,
        field: &FieldOffset<T, V>,
        owner: *mut T,
        used: V,
        unused: V,
    ) {
        field.set(owner, used);
        assert!(!self.is_skipped_after_scan(), "{field:?}");
        field.set(owner, unused);
        assert!(self.is_skipped_after_scan(), "{field:?}");
    }

    fn skips_only_unused_skeletons(&mut self) {
        let layout = &self.engine.node;
        let [small_skeleton, ..] = Self::new_skeleton::<7>();
        let [skeleton, second, .., last] = self.replace_skeleton(&[self.mesh, small_skeleton]);
        assert!(self.is_skipped_after_scan() && !self.is_skipped(small_skeleton));
        assert!(self.is_skipped_after_scan(), "scanned again while skipped");

        let other_controller = object_of_class("NiVisController");
        self.assert_updated_while(&layout.flags, skeleton, 0, Node::HIDDEN);
        self.assert_updated_while(&layout.reference_count, last, 2, 1);
        self.assert_updated_while(&layout.world_bound, last, [0., 0., 0., 0.5], [0.; 4]);
        self.assert_updated_while(&layout.properties, last, dangling_mut(), null_mut());
        self.assert_updated_while(&layout.collision, last, dangling_mut(), null_mut());
        self.assert_updated_while(&layout.parent, second, self.figure, skeleton);
        self.assert_updated_while(&layout.first_controller, last, other_controller, null_mut());
        for (bones, root_parent) in [(&[last][..], self.figure), (&[], last)] {
            self.bind_skin(bones, root_parent);
            assert!(!self.is_skipped_after_scan());
        }
        self.bind_skin(&[self.figure], self.figure);
        assert!(self.is_skipped_after_scan());
        let mesh = fake_object(self.engine.mesh.vtable.address().addr());
        set_children(last, &[mesh]);
        assert!(!self.is_skipped_after_scan());
    }

    fn updates_skeletons_that_particles_read(&mut self) {
        let layout = &self.engine.particles;
        let [system, other_system] = [(); 2].map(|()| object_of_class("NiPSParticleSystem"));
        let [.., last] = self.replace_skeleton(&[system, other_system]);
        let [forces_step, colliders_step, general_step] = [
            "NiPSSimulatorForcesStep",
            "NiPSSimulatorCollidersStep",
            "NiPSSimulatorGeneralStep",
        ]
        .map(object_of_class);
        let invalid = Self::list(&[dangling_mut()]);
        layout.influences.set(general_step, invalid);
        let simulator = fake_object(0);
        let steps = Self::list(&[general_step, forces_step, colliders_step]);
        layout.steps.set(simulator, steps);
        layout.simulator.set(system, simulator);
        assert!(self.is_skipped_after_scan());

        let input: *mut *mut Node = fake_object(0);
        let plane_node_offset = 0xb0;
        unsafe { input.byte_add(plane_node_offset).write(last) };
        let (input, none) = (|| Self::list(&[input.cast()]), || Self::list(&[]));
        self.assert_updated_while(&layout.emitters, system, input(), none());
        for step in [forces_step, colliders_step] {
            self.assert_updated_while(&layout.influences, step, input(), none());
        }
    }

    fn updates_skeletons_of_shown_or_edited_figures(&mut self) {
        let layout = &self.engine.node;
        let [skeleton, .., last] = self.replace_skeleton(&[]);
        let held_outfit = fake_node(null_mut());
        layout.reference_count.set(held_outfit, 2);
        set_children(held_outfit, &[skeleton]);
        set_children(self.figure, &[held_outfit]);
        layout.flags.set(skeleton, 0);
        layout.flags.set(held_outfit, Node::HIDDEN);
        assert!(self.is_skipped_after_scan());
        layout.flags.set(held_outfit, 0);
        assert!(!self.is_skipped(skeleton));
        layout.flags.set(held_outfit, Node::HIDDEN);

        let edit = |parent, child| {
            on_game_thread(|game| UnusedSkeletons::before_edit(*game, parent, child));
        };
        edit(Self::new_figure(), self.mesh);
        assert!(self.is_skipped(skeleton));
        for (parent, child) in [(last, self.mesh), (self.root, self.figure)] {
            self.assert_updated_after(|| edit(parent, child));
        }
    }

    fn updates_requested_skeleton(&mut self) {
        let layout = &self.engine.node;
        let [skeleton, ..] = self.replace_skeleton(&[]);
        assert!(self.is_skipped_after_scan());
        self.assert_updated_after(|| unsafe {
            read_method(skeleton, &layout.collect)(skeleton, null_mut(), null_mut())
        });

        for found in [&[0][..], &[1], &[0, 1]] {
            let bones = self.replace_skeleton(&[]);
            assert!(self.is_skipped_after_scan());
            for &bone in found {
                self.find_by_name(bones[bone]);
            }
            self.run_frame();
            let path = &bones[..=found[found.len() - 1]];
            assert!(!path.iter().any(|&bone| self.is_skipped(bone)), "{found:?}");
        }
    }

    fn skips_only_recently_scanned(&mut self) {
        let [skeleton, ..] = self.replace_skeleton(&[]);
        assert!(self.is_skipped_after_scan());
        set_children(self.root, &[]);
        (0..SkippedSkeletons::MAX_SCAN_AGE).for_each(|_| self.run_frame());
        assert!(!self.is_skipped(skeleton));
        set_children(self.root, &[self.figure]);
        assert!(self.is_skipped_after_scan());
        p101_hooks::Shutdown::request("the test");
        assert!(!self.is_skipped(skeleton));
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn unused_skeleton_is_skipped_until_requested() {
    in_own_process(|engine| {
        let mut fixture = Fixture::new(engine);
        fixture.skips_only_unused_skeletons();
        fixture.updates_skeletons_that_particles_read();
        fixture.updates_skeletons_of_shown_or_edited_figures();
        fixture.updates_requested_skeleton();
        fixture.skips_only_recently_scanned();
    });
}
