use super::*;
use crate::tests::*;
use p101_engine::{
    Engine,
    abi::{Simulator, Transform},
};
use std::{cell::RefCell, ffi::c_void, ptr::null_mut};

const SYSTEM_TIME: f32 = 12.5;
/// The time that the game's walk left in the shared process.
const WALK_TIME: f32 = 3.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    StoreTime,
    Complete,
    /// Updated at this time, with the controllers and the modifiers running or not.
    UpdateTrees(f32, [u8; 2]),
    Cull,
    UpdateBound,
}

thread_local! {
    static STEPS: RefCell<Vec<Step>> = const { RefCell::new(Vec::new()) };
}

fn record(step: Step) {
    STEPS.with_borrow_mut(|steps| steps.push(step));
}

extern "system-unwind" fn store_time(_: *mut Node, _: *mut UpdateProcess) {
    record(Step::StoreTime);
}

extern "system-unwind" fn complete(_: *mut Simulator, _: *mut Node, _: *mut c_void) -> u8 {
    record(Step::Complete);
    1
}

extern "system-unwind" fn update_trees(_: *mut Node, process: *mut UpdateProcess) {
    let process = unsafe { *process };
    let flags = [process.runs_controllers, process.submits_modifiers];
    record(Step::UpdateTrees(process.time, flags));
}

extern "system-unwind" fn cull(_: *mut Node, _: *mut Culler) {
    record(Step::Cull);
}

extern "system-unwind" fn update_bound(_: *mut BoundUpdater, _: *mut Node) {
    record(Step::UpdateBound);
}

/// Creates a particle system with its simulator and one master, and returns both nodes.
fn new_system(engine: &Engine) -> [*mut Node; 2] {
    let layout = &engine.particles;
    let system: *mut Node = fake_object(layout.update_trees.vtable().addr());
    let mesh = engine.mesh.draw_state.address_in(system.cast()).unwrap();
    unsafe {
        (*mesh).modifiers[0] = fake_object(layout.complete.vtable().addr());
        (*mesh).modifier_count = 1;
        (*mesh).enabled_modifiers = 1;
    }
    let master = fake_node(null_mut());
    let masters = TestGame::new_children(&[master]);
    layout.masters.set(system, masters);
    [system, master]
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn updates_trees_only_in_view() {
    in_own_process(|engine| {
        let layout = &mut engine.particles;
        layout.store_time = fake_function(store_time);
        TestGame::replace(&mut layout.update_trees, update_trees);
        TestGame::replace(&mut layout.complete, complete);
        let engine = start(engine);
        install_fake(UpdateTrees::site(), update_trees, &CUT);
        install_fake(CullSystem::site(), cull, &CUT);
        let [system, master] = new_system(&engine);
        engine.particles.time.set(system, SYSTEM_TIME);
        let process: *mut UpdateProcess =
            fake_object(engine.update_process.start_jobs.vtable().addr());
        unsafe { (*process).time = WALK_TIME };
        TestGame::write_global(&engine.update_process.instance, process);
        let frame = || unsafe {
            UpdateTrees::entry(system, process);
            let walk = STEPS.take();
            CullSystem::entry(system, null_mut());
            (walk, STEPS.take())
        };
        let process_before = unsafe { *process };
        let updated = Step::UpdateTrees(SYSTEM_TIME, [1, 1]);
        let in_view = vec![Step::Complete, updated, Step::Cull];
        assert_eq!(frame(), (vec![Step::StoreTime], in_view));
        assert_eq!(unsafe { *process }, process_before, "the game's process");

        let updated = Step::UpdateTrees(WALK_TIME, [0, 0]);
        engine.node.first_controller.set(master, fake_object(0));
        assert_eq!(frame(), (vec![updated], vec![Step::Cull]));
    });
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn bound_encloses_every_particle() {
    in_own_process(|engine| {
        let engine = start(engine);
        install_fake(UpdateBound::site(), update_bound, &CUT);
        let (layout, node) = (&engine.particles, &engine.node);
        let [system, master] = new_system(&engine);
        let mesh = fake_object(engine.mesh.vtable.address().addr());
        let set_bound = |bound| engine.mesh.local_bound.set(mesh, bound);
        set_bound([1., 0., 0., 1.]);
        let local = Transform {
            rotation: [1., 0., 0., 0., 1., 0., 0., 0., 1.],
            translation: [0., 3., 4.],
            scale: 2.,
        };
        node.local.set(mesh.cast(), local);
        let trees = fake_node(null_mut());
        set_children(master, &[mesh.cast()]);
        let world = Transform {
            rotation: [0., -1., 0., 1., 0., 0., 0., 0., 1.],
            translation: [100., 0., 0.],
            scale: 2.,
        };
        node.world.set(trees, world);
        let positions = TestGame::leak_array(&[[-10., 0., 0.], [f32::NAN; 3], [10., 0., 1.]]);
        let mut particles = layout.arrays.get(system);
        particles.positions = positions;
        particles.sizes = TestGame::leak_array(&[0.5, 1., 1.]);
        particles.scales = TestGame::leak_array(&[-1., 1., 1.]);
        particles.tree_parent = trees;
        let mut bound = |count| {
            particles.count = count;
            layout.arrays.set(system, particles);
            unsafe { UpdateBound::entry(null_mut(), system) };
            (STEPS.take(), node.world_bound.get(trees))
        };
        assert_eq!(bound(0), (vec![Step::UpdateBound], [0.; 4]));
        let reach = 5. + 2. * 2.;
        let size = Vec3::new(20. + 1.5 * reach, 2. * reach, 2. * reach);
        let expected = [100., 4.5, 2., size.length()];
        assert_eq!(bound(3), (vec![], expected));
        set_bound([f32::NAN, 0., 0., 1.]);
        assert_eq!(bound(3).0, [Step::UpdateBound]);
        set_bound([1., 0., 0., 1.]);
        unsafe { positions.write([f32::NAN; 3]) };
        assert_eq!(bound(1), (vec![Step::UpdateBound], expected));
        let other_class = engine.mesh.vtable.address().addr();
        let mesh = engine.mesh.draw_state.address_in(system.cast()).unwrap();
        unsafe {
            system.cast::<usize>().write(other_class);
            (*mesh).modifiers[1] = fake_object(layout.quad_generator_vtable.address().addr());
            (*mesh).modifier_count = 2;
            (*mesh).enabled_modifiers = 0b11;
        }
        assert_eq!(bound(3).0, [Step::UpdateBound]);
    });
}
