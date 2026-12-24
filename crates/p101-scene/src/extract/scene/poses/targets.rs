//! What the controller of a figure animates.

use crate::extract::fallback::FigureFallback;
use p101_engine::abi::{AnimationTarget, Controller, Node, PoseHandler};
use p101_hooks::{GameMemory, MemoryError};
use std::{
    hash::{Hash, Hasher},
    ptr::null_mut,
};

/// What one animation target of the engine moves or changes.
#[derive(Clone, Copy, Hash)]
pub(super) enum Target {
    Node(*mut Node),
    Controller(*mut Controller),
}

impl Target {
    /// Returns the node that the target moves, shows or hides, or null if it does something else.
    pub fn node(self, game: GameMemory<'_>) -> Result<*mut Node, MemoryError> {
        let layout = &game.engine().controller;
        match self {
            Self::Node(node) => Ok(node),
            Self::Controller(controller)
                if !controller.is_null()
                    && game.read_vtable(controller)? == layout.visibility_vtable.address() =>
            {
                game.read_field(&layout.target, controller)
            }
            Self::Controller(_) => Ok(null_mut()),
        }
    }
}

impl From<AnimationTarget> for Target {
    fn from(target: AnimationTarget) -> Self {
        match target.index {
            AnimationTarget::NODE => Self::Node(target.object.cast()),
            _ => Self::Controller(target.object.cast()),
        }
    }
}

/// Where the engine's list of a figure's animation targets lies, and how long it is.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Targets {
    controller: *mut Controller,
    handler: *mut PoseHandler,
    first: *mut AnimationTarget,
    count: u32,
}

impl Targets {
    const MAX_TARGETS: u32 = 1 << 12;

    /// Returns the list of the controller. It is empty if nothing is animated and also, with the reason,
    /// if the game has to draw the figure.
    pub fn find(
        game: GameMemory<'_>,
        controller: *mut Controller,
    ) -> Result<(Self, Option<FigureFallback>), MemoryError> {
        if controller.is_null() {
            return Ok((Self::default(), None));
        }
        let layout = &game.engine().controller_manager;
        if game.read_vtable(controller)? != layout.vtable.address() {
            return Ok((Self::default(), Some(FigureFallback::UnknownController)));
        }
        let handler = game.read_field(&layout.handler, controller)?;
        if handler.is_null() {
            return Ok((Self::default(), None));
        }
        let targets = Self {
            controller,
            handler,
            first: game.read_field(&layout.targets, handler)?,
            count: game.read_field(&layout.target_count, handler)?,
        };
        if targets.count > Self::MAX_TARGETS {
            return Ok((Self::default(), Some(FigureFallback::TooManyTargets)));
        }
        Ok((targets, None))
    }

    pub fn iter(self, game: GameMemory<'_>) -> impl Iterator<Item = Result<Target, MemoryError>> {
        (0..self.count as usize)
            .map(move |index| Ok(game.read(self.first.wrapping_add(index))?.into()))
    }

    pub fn hash(self, game: GameMemory<'_>, mut hasher: impl Hasher) -> Result<u64, MemoryError> {
        for target in self.iter(game) {
            target?.hash(&mut hasher);
        }
        Ok(hasher.finish())
    }
}
