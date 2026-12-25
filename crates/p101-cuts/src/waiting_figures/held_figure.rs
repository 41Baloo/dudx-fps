use super::{
    CUT,
    pending_part::{PendingPart, StrongPart},
};
use crate::cut::CutError;
use p101_engine::{
    FieldOffset,
    abi::{ActorManager, Body, CppString, Node, RenderBehavior},
};
use p101_hooks::Game;

pub(super) struct HeldFigure {
    part: StrongPart,
    animations: Animations,
}

impl HeldFigure {
    pub fn hold(game: Game<'_>, body: *mut Body) -> Result<Option<Self>, CutError> {
        let Some(animations) = Animations::from_body(game, body)? else {
            return Ok(None);
        };
        let part = PendingPart::add(game, body)?.upgrade(game);
        Ok(part.map(|part| Self { part, animations }))
    }

    /// Only the check runs in a panic barrier: the game's functions may throw.
    pub fn finish(self) {
        let can_keep = CUT
            .feature
            .try_with_game(|game| CUT.run(|| self.can_keep_animations(game)));
        if can_keep != Some(true) {
            return self.part.complete();
        }
        let layout = self.part.engine.map(|e| &e.figure_building);
        let body = self.part.remove();
        unsafe {
            layout.map(|layout| &layout.attach_weapons).function()(body.object());
            layout.map(|layout| &layout.bind_animations).function()(self.animations.manager);
            layout.map(|layout| &layout.enter_scene.target).function()(body.object());
        }
    }

    fn can_keep_animations(&self, game: Game<'_>) -> Result<bool, CutError> {
        let layout = &game.engine().figure_building;
        let body = self.part.body();
        Ok(PendingPart::is_last(game, body)?
            && game.read_field(&layout.needs_rebuild, body)? == 0
            && Animations::from_body(game, body)? == Some(self.animations))
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Animations {
    manager: *mut ActorManager,
    model: *mut Node,
}

impl Animations {
    fn from_body(game: Game<'_>, body: *mut Body) -> Result<Option<Self>, CutError> {
        let engine = game.engine();
        let layout = &engine.figure_building;
        let Some(behavior) = game.read_shared(&layout.animation_behavior, body)? else {
            return Ok(None);
        };
        let animations = Self {
            manager: game.read_field(&engine.render_behavior.actor_manager, behavior)?,
            model: game.read_field(&engine.body.model, body)?,
        };
        let is_complete = !animations.manager.is_null()
            && !animations.model.is_null()
            && game.read_field(&engine.render_behavior.body, behavior)? == body;
        if !is_complete {
            return Ok(None);
        }
        let requested = Self::read_string(game, &layout.animation_file, behavior)?;
        let resolved = Self::read_string(game, &layout.resolved_path, behavior)?;
        Ok(Self::is_same_file(&requested, &resolved).then_some(animations))
    }

    fn read_string(
        game: Game<'_>,
        field: &FieldOffset<RenderBehavior, CppString<u8>>,
        behavior: *mut RenderBehavior,
    ) -> Result<Vec<u8>, CutError> {
        const MAX_LEN: usize = 0x400;
        let string = game.read_field(field, behavior)?;
        if string.length > string.capacity {
            return Err(CutError::InvalidLength);
        }
        if string.length > MAX_LEN {
            return Err(CutError::StringTooLong);
        }
        let characters = if string.is_inline() {
            field.address_in(behavior).unwrap_or_default().cast()
        } else {
            string.characters
        };
        let mut name = Vec::new();
        game.read_to_vec(characters, string.length, &mut name)?;
        Ok(name)
    }

    fn is_same_file(requested: &[u8], resolved: &[u8]) -> bool {
        const DEFAULT_PACKAGE: &[u8] = b"|Mob|WorldData|";
        const SHARED_PACKAGE: &[u8] = b"|_Shared|WorldData|";
        let (package, path) = Self::split_path(requested);
        let (resolved_package, resolved_path) = Self::split_path(resolved);
        let package = if package.is_empty() {
            DEFAULT_PACKAGE
        } else {
            package
        };
        !path.is_empty()
            && path == resolved_path
            && [package, SHARED_PACKAGE, b""].contains(&resolved_package)
    }

    fn split_path(name: &[u8]) -> (&[u8], &[u8]) {
        let separator = name.iter().rposition(|byte| *byte == b'|');
        name.split_at(separator.map_or(0, |separator| separator + 1))
    }
}
