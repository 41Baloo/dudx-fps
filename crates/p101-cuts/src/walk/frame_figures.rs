use crate::{cut::CutError, engine_tree::EngineTree};
use hashbrown::HashMap;
use p101_engine::abi::{Body, Node};
use p101_hooks::Game;
use std::cell::RefCell;

thread_local! {
    static FRAME_FIGURES: RefCell<FrameFigures> = RefCell::default();
}

#[derive(Clone, Copy, Default)]
pub(super) struct FigureStatus {
    /// In the last frame. A figure out of view may still have missed that walk.
    pub was_queued: bool,
    pub is_updated: bool,
    pub is_forced: bool,
}

#[derive(Default)]
pub(super) struct FrameFigures {
    /// May be gone by now.
    player: Option<*mut Node>,
    figures: HashMap<*mut Node, FigureStatus>,
    pub queued: Vec<*mut Node>,
    /// Set once the game updates the world: bodies updated later miss the scene's walk.
    requires_own_walks: bool,
}

impl FrameFigures {
    pub fn with<R>(work: impl FnOnce(&mut Self) -> R) -> R {
        FRAME_FIGURES.with_borrow_mut(work)
    }

    pub fn get(&self, figure: *mut Node) -> FigureStatus {
        self.figures.get(&figure).copied().unwrap_or_default()
    }

    pub fn add_update(&mut self, figure: *mut Node, is_forced: bool) {
        let status = self.figures.entry(figure).or_default();
        status.is_updated = true;
        status.is_forced |= is_forced;
    }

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

    pub fn can_skip_own_walk(&self, game: Game<'_>, figure: *mut Node) -> bool {
        !self.requires_own_walks
            && self.get(figure).was_queued
            && self.player.is_some_and(|player| player != figure)
            && self.player_or_carrier(game) != Some(figure)
    }

    /// A mount is no carrier: its rider hangs beside it.
    pub fn player_or_carrier(&self, game: Game<'_>) -> Option<*mut Node> {
        EngineTree::top_level_ancestor(*game, self.player?)
    }

    pub fn require_own_walks(&mut self) {
        self.requires_own_walks = true;
    }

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
