use p101_engine::abi::{
    AnimationTarget, Controller, Node, ObjectPalette, PoseBinding, PoseHandler,
};
use p101_hooks::{Game, MemoryError};
use std::ptr::null_mut;

/// Identifies a binding. Its index is valid only while none of this changes.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct BindingKey {
    palette: *mut ObjectPalette,
    pub search_root: *mut Node,
    controller_manager: *mut Controller,
    handler: *mut PoseHandler,
    pub pose_binding: *mut PoseBinding,
    target_count: u32,
    targets: *mut AnimationTarget,
    expected_target_count: u16,
}

impl BindingKey {
    /// Returns the key of the current binding, or `None` if no animation is being bound or it has
    /// all its targets.
    pub fn read(game: Game<'_>, palette: *mut ObjectPalette) -> Result<Option<Self>, MemoryError> {
        let engine = game.engine();
        let layout = &engine.controller_manager;
        let search_root = game.read_field(&engine.object_palette.search_root, palette)?;
        let controller_manager = Self::find_controller_manager(game, palette, search_root)?;
        let Some(controller_manager) = controller_manager else {
            return Ok(None);
        };
        let pose_binding = game.read_field(&layout.binding, controller_manager)?;
        if pose_binding.is_null() {
            return Ok(None);
        }
        let expected_target_count = game.read_field(&layout.expected_target_count, pose_binding)?;
        let handler = game.read_field(&layout.handler, controller_manager)?;
        let (target_count, targets) = if handler.is_null() {
            (0, null_mut())
        } else {
            let targets = game.read_field(&layout.targets, handler)?;
            (game.read_field(&layout.target_count, handler)?, targets)
        };
        if target_count == u32::from(expected_target_count) {
            return Ok(None);
        }
        Ok(Some(Self {
            palette,
            search_root,
            controller_manager,
            handler,
            pose_binding,
            target_count,
            targets,
            expected_target_count,
        }))
    }

    /// Returns the figure's controller that plays its animations through this palette, or `None` if
    /// it has none.
    fn find_controller_manager(
        game: Game<'_>,
        palette: *mut ObjectPalette,
        search_root: *mut Node,
    ) -> Result<Option<*mut Controller>, MemoryError> {
        const MAX_CONTROLLERS: usize = 64;
        let engine = game.engine();
        if search_root.is_null() {
            return Ok(None);
        }
        let mut controller = game.read_field(&engine.node.first_controller, search_root)?;
        for _ in 0..MAX_CONTROLLERS {
            if controller.is_null() {
                break;
            }
            if game.read_vtable(controller)? == engine.controller_manager.vtable.address()
                && game.read_field(&engine.controller_manager.palette, controller)? == palette
            {
                return Ok(Some(controller));
            }
            controller = game.read_field(&engine.controller.next, controller)?;
        }
        Ok(None)
    }
}
