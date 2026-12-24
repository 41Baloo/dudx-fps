use crate::tests::*;
use p101_engine::abi::{
    ActorManager, Body, ControlBlock, ControlVtable, RenderBehavior, SharedPtr,
};

/// Makes a body with an animation behavior. The game seems to be the only owner of both.
pub(super) fn fake_body(control: &'static ControlVtable) -> *mut Body {
    let (layout, body) = (&engine().figure_building, fake_object(0));
    layout.weak_self.set(body, shared_ptr(body, control));
    let behavior = shared_ptr(fake_object(0), control);
    layout.animation_behavior.set(body, behavior);
    body
}

pub(super) fn behavior_of(body: *mut Body) -> *mut RenderBehavior {
    engine().figure_building.animation_behavior.get(body).object
}

/// Returns the manager of the animations, which is null until they are initialized.
pub(super) fn manager_of(body: *mut Body) -> *mut ActorManager {
    let layout = &engine().render_behavior;
    layout.actor_manager.get(behavior_of(body))
}

pub(super) fn set_manager(body: *mut Body, manager: *mut ActorManager) {
    let layout = &engine().render_behavior;
    layout.actor_manager.set(behavior_of(body), manager);
}

pub(super) fn add_pending_parts(body: *mut Body, count: i32) {
    let pending = &engine().figure_building.pending_parts;
    pending.set(body, pending.get(body).strict_add_signed(count));
}

/// The counts of a body of which we hold nothing.
pub(super) const RELEASED: [u32; 3] = [0, 1, 1];

/// Returns the pending parts of a body and its strong and weak references.
pub(super) fn body_counts(body: *mut Body) -> [u32; 3] {
    let layout = &engine().figure_building;
    let [strong, weak] = reference_counts(&layout.weak_self.get(body));
    [layout.pending_parts.get(body), strong, weak]
}

/// Returns the strong and weak references to an object.
pub(super) fn reference_counts<T>(pointer: &SharedPtr<T>) -> [u32; 2] {
    let ControlBlock { strong, weak, .. } = unsafe { pointer.control.read() };
    [strong, weak]
}

/// Lets an object look as if the game had dropped it.
pub(super) fn mark_dropped<T>(pointer: &SharedPtr<T>) {
    unsafe { (*pointer.control).strong = 0 };
}
