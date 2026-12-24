//! The figures outside the view, which miss three walks in four.

#[cfg(test)]
pub(super) mod tests;

use crate::{
    cut::{Cut, CutError},
    frame_counter::FrameCounter,
    walk::FrameFigures,
};
use glam::Vec3;
use p101_engine::abi::{Node, Transform};
use p101_hooks::{Game, GameMemory, MemoryError};
use p101_scene::{FrustumPlanes, stream::Camera};

static CUT: Cut = Cut::new("figures out of view");

pub(super) struct OutOfView;

impl OutOfView {
    /// Takes out the figures that miss this walk. The player's figure or the one that carries it
    /// stays. So does a figure whose update was forced, that was not queued in the last frame and
    /// so may be new, whose turn it is, or that cannot be read. All stay while the view or the
    /// player is unknown, or if the root is moved, turned or scaled, because the positions of the
    /// figures are relative to it.
    pub fn remove_from(
        figures: &mut Vec<*mut Node>,
        game: Game<'_>,
        root: *mut Node,
        frame: &FrameFigures,
    ) {
        let frustum = CUT.run(|| {
            if game.read_field(&game.engine().node.world, root)? != Transform::IDENTITY {
                return Ok(None);
            }
            Ok(Self::frustum(game)?)
        });
        let Some(frustum) = frustum else {
            return;
        };
        let Some(player_or_carrier) = frame.player_or_carrier(game) else {
            return;
        };
        figures.retain(|&figure| {
            let status = frame.get(figure);
            figure == player_or_carrier
                || status.is_forced
                || !status.was_queued
                || FrameCounter::is_due(figure)
                || !CUT.run(|| game.batch(|game| Self::is_out_of_view(game, figure, &frustum)))
        });
    }

    /// Returns a frustum somewhat wider than that of the camera with which the game is about to
    /// draw, or `None` in a cutscene and for a camera that sees nothing.
    fn frustum(game: Game<'_>) -> Result<Option<FrustumPlanes>, MemoryError> {
        let engine = game.engine();
        let client = game.client()?;
        let cutscene = game.read_field(&engine.client.cutscene_camera, client)?;
        if !cutscene.is_null() {
            return Ok(None);
        }
        let controller = game.read_field(&engine.client.camera_controller, client)?;
        let game_camera = game.read_field(&engine.client.active_camera, controller)?;
        let camera = game.read_field(&engine.camera.engine_camera, game_camera)?;
        let camera = Camera::read(**game, camera)?;
        Ok(FrustumPlanes::wider_than_engine(&camera))
    }

    /// Returns whether the figure is out of view, both where its last walk placed it and at its new
    /// position. There it may face any way, with a radius to spare. Always `false` for a figure
    /// without a bound or with a new scale.
    fn is_out_of_view(
        game: GameMemory<'_>,
        figure: *mut Node,
        frustum: &FrustumPlanes,
    ) -> Result<bool, CutError> {
        let node = &game.engine().node;
        let local = game.read_field(&node.local, figure)?;
        let world = game.read_field(&node.world, figure)?;
        if local.scale != world.scale {
            return Ok(false);
        }
        let bound = game.read_field(&node.world_bound, figure)?;
        let [center @ .., radius] = bound;
        let reach = Vec3::from(world.translation).distance(Vec3::from(center)) + 2. * radius;
        let [x, y, z] = local.translation;
        Ok(radius > 0. && !frustum.intersects([x, y, z, reach]) && !frustum.intersects(bound))
    }
}
