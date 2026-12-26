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
        let Some(player_top_level_node) = frame.player_top_level_node(game) else {
            return;
        };
        figures.retain(|&figure| {
            let status = frame.get(figure);
            figure == player_top_level_node
                || status.is_forced
                || !status.was_queued
                || FrameCounter::is_due(figure)
                || !CUT.run(|| game.batch(|game| Self::is_out_of_view(game, figure, &frustum)))
        });
    }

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

    /// Tests both where the last walk placed the figure and where it is now.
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
