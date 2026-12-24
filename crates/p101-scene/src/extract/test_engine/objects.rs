use super::{FieldAccess, StructAccess, TestGame};
use p101_engine::abi::{
    AnimationTarget, Body, ClientObject, Controller, Node, RenderBehavior, SharedPtr, Vector,
};
use std::ptr::null_mut;

/// An object of the game with what it needs to animate a figure.
#[derive(Clone, Copy)]
pub struct TestObject {
    pub address: *mut ClientObject,
    pub body: *mut Body,
    pub behavior: *mut RenderBehavior,
    pub controller_manager: *mut Controller,
    pub targets: *mut [AnimationTarget],
}

impl TestGame {
    /// Lists each of these bones twice, a controller that hides and shows the last one, and something that
    /// is no node.
    fn animation_targets(&self, bones: &[*mut Node]) -> *mut [AnimationTarget] {
        const NODE: u16 = u16::MAX;
        let layout = &self.engine.controller;
        let target = |object, index| {
            let target = Self::zeroed(|target: &mut AnimationTarget| {
                target.object = object;
                target.index = index;
            });
            target.get()
        };
        let blinking = bones.last().map(|&bone| {
            let vtable = layout.visibility_vtable.address().addr();
            let controller = Self::allocate(vtable, 0x100);
            layout.target.set(controller, bone);
            target(controller.cast(), 0)
        });
        let other = target(Self::allocate(0, 0x40), 0);
        let nodes = bones.iter().map(|bone| target(bone.cast(), NODE));
        let nodes = nodes.clone().chain(nodes);
        let targets = blinking.into_iter().chain([other]).chain(nodes);
        targets.collect::<Vec<_>>().leak()
    }

    /// Makes the object that animates these bones of the figure with this root.
    pub fn object_of_figure(&self, root: *mut Node, bones: &[*mut Node]) -> TestObject {
        let (engine, targets) = (self.engine, self.animation_targets(bones));
        let (layout, handler) = (&engine.controller_manager, Self::allocate(0, 0x100));
        layout.target_count.set(handler, targets.len() as u32);
        layout.targets.set(handler, targets.cast());
        let controller_manager = Self::allocate(layout.vtable.address().addr(), 0x200);
        layout.handler.set(controller_manager, handler);

        let body = Self::allocate(0, 0x600);
        engine.body.model.set(body, root);
        engine.body.fade_alpha.set(body, 1.);
        let (layout, actor_manager) = (&engine.render_behavior, Self::allocate(0, 0x100));
        (layout.controller_manager).set(actor_manager, controller_manager);
        let behavior = Self::allocate(layout.tick_animated.vtables[1].address().addr(), 0x500);
        layout.body.set(behavior, body);
        layout.actor_manager.set(behavior, actor_manager);
        let address = Self::allocate(0, 0x400);
        engine.object.render_behavior.set(address, behavior);
        TestObject {
            address,
            body,
            behavior,
            controller_manager,
            targets,
        }
    }

    pub fn set_objects(&self, objects: &[*mut ClientObject]) {
        let (engine, owner) = (self.engine, Self::allocate(0, 0x400));
        engine.client.root_object.set(self.client, owner);
        let objects = objects.iter().map(|&object| SharedPtr {
            object,
            control: null_mut(),
        });
        let range = objects.collect::<Vec<_>>().leak().as_mut_ptr_range();
        let children = Vector {
            begin: range.start,
            end: range.end,
            capacity_end: range.end,
        };
        engine.object.children.set(owner, children);
    }
}
