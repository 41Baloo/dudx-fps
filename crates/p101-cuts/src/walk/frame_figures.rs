//! What the updates of the bodies and the scene's walk have to know of each other, and which figure
//! is the player's.

#[cfg(test)]
pub(super) mod tests;

use crate::{cut::CutError, engine_tree::EngineTree};
use hashbrown::HashMap;
use p101_engine::abi::{Body, Node};
use p101_hooks::Game;
use std::cell::RefCell;

thread_local! {
    static FRAME_FIGURES: RefCell<FrameFigures> = RefCell::default();
}

/// What the last frame's walk and the updates of this frame did with a figure.
#[derive(Clone, Copy, Default)]
pub(super) struct FigureStatus {
    /// Whether it was queued in the last frame. It may have missed that walk, but never more than
    /// three in a row.
    pub was_queued: bool,
    /// Whether its body was updated in this frame.
    pub is_updated: bool,
    /// Whether an update of this frame was forced.
    pub is_forced: bool,
}

#[derive(Default)]
pub(super) struct FrameFigures {
    /// The player's figure at its last full update, `None` before the first. It may be gone by now.
    player: Option<*mut Node>,
    figures: HashMap<*mut Node, FigureStatus>,
    /// The figures queued in this frame. One may be gone by now.
    pub queued: Vec<*mut Node>,
    /// Whether a body that is updated now has to do its own walk. It has to once the game has begun
    /// to update the world, because the bodies that leave are updated after the scene's walk.
    requires_own_walks: bool,
}

impl FrameFigures {
    pub fn with<R>(work: impl FnOnce(&mut Self) -> R) -> R {
        FRAME_FIGURES.with_borrow_mut(work)
    }

    /// Returns the status of a figure, all `false` if there is none.
    pub fn get(&self, figure: *mut Node) -> FigureStatus {
        self.figures.get(&figure).copied().unwrap_or_default()
    }

    pub fn add_update(&mut self, figure: *mut Node, is_forced: bool) {
        let status = self.figures.entry(figure).or_default();
        status.is_updated = true;
        status.is_forced |= is_forced;
    }

    /// Remembers the figure if it is the player's.
    pub fn track_player(
        &mut self,
        game: Game<'_>,
        body: *mut Body,
        figure: *mut Node,
    ) -> Result<(), CutError> {
        let owner = game.read_shared(&game.engine().body.owner, body)?;
        if let Some(owner) = owner
            && game.is_local_player(owner)?
        {
            self.player = Some(figure);
        }
        Ok(())
    }

    /// Returns whether the figure can leave its own walk to this frame's scene walk: it was queued
    /// in the last frame, so that walk should reach it. Always `false` once the update of the world
    /// has begun or while the player is unknown, and for the player's figure and the one that
    /// carries it, because the camera follows the player's.
    pub fn can_skip_own_walk(&self, game: Game<'_>, figure: *mut Node) -> bool {
        !self.requires_own_walks
            && self.get(figure).was_queued
            && self.player.is_some_and(|player| player != figure)
            && self.player_or_carrier(game) != Some(figure)
    }

    /// Returns the figure in which the player's sits as a passenger, or else the player's own. A
    /// rider hangs beside the mount and not in it. `None` if the player is unknown or not in the
    /// scene.
    pub fn player_or_carrier(&self, game: Game<'_>) -> Option<*mut Node> {
        EngineTree::top_level_ancestor(*game, self.player?)
    }

    pub fn require_own_walks(&mut self) {
        self.requires_own_walks = true;
    }

    /// Ends the frame, and keeps for the next one which figures were queued.
    pub fn end_frame(&mut self) {
        let status = FigureStatus {
            was_queued: true,
            ..Default::default()
        };
        self.requires_own_walks = false;
        self.figures.clear();
        let queued = self.queued.drain(..);
        self.figures.extend(queued.map(|figure| (figure, status)));
    }
}
