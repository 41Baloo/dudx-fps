use crate::{
    FrustumPlanes,
    extract::error::FrameError,
    stream::{self, Frustum, Transform},
    world_split::WorldFallback,
};
use p101_engine::abi::{Camera, Node, View};
use p101_hooks::{Game, GameMemory, MemoryError};

/// The game's call that draws the world.
#[derive(Clone, Copy)]
pub struct WorldViewCall {
    pub camera: *mut Camera,
    pub root: *mut Node,
}

impl WorldViewCall {
    /// Returns the call with these arguments, or `None` if it draws another view or has no camera or root.
    pub fn new(
        game: Game<'_>,
        view: *mut View,
        camera: *mut *mut Camera,
        scene: *mut *mut Node,
    ) -> Result<Option<Self>, MemoryError> {
        let engine = game.engine();
        let presenter = game.read_field(&engine.client.presenter, game.client()?)?;
        if presenter.is_null() || view != game.read_field(&engine.presenter.view, presenter)? {
            return Ok(None);
        }
        let (camera, root) = (game.read(camera)?, game.read(scene)?);
        let is_complete = !camera.is_null() && !root.is_null();
        Ok(is_complete.then_some(Self { camera, root }))
    }

    pub(super) fn read_view(&self, game: GameMemory<'_>) -> Result<WorldView, FrameError> {
        if !Self::has_render_target(game)? {
            return Err(WorldFallback::NoRenderTarget.into());
        }
        let camera = stream::Camera::read(game, self.camera)?;
        let frustum = FrustumPlanes::wider_than_engine(&camera).ok_or(WorldFallback::NoVolume)?;
        let time = game.read_field(&game.engine().client.total_time, game.client()?)?;
        if !time.is_finite() {
            return Err(WorldFallback::InvalidTime.into());
        }
        Ok(WorldView {
            camera,
            frustum,
            time,
        })
    }

    fn has_render_target(game: GameMemory<'_>) -> Result<bool, MemoryError> {
        let layout = &game.engine().renderer;
        let renderer = game.read_global(&layout.instance)?;
        if renderer.is_null() {
            return Ok(false);
        }
        let target_group = game.read_field(&layout.target, renderer)?;
        Ok(!target_group.is_null() && !game.read_field(&layout.surface, target_group)?.is_null())
    }
}

/// The world's view as the game is about to draw it.
pub(crate) struct WorldView {
    pub camera: stream::Camera,
    /// Wider than what the camera shows, see [`FrustumPlanes::wider_than_engine`].
    pub frustum: FrustumPlanes,
    /// Seconds on the game's clock.
    pub time: f64,
}

impl stream::Camera {
    pub fn read(game: GameMemory<'_>, camera: *mut Camera) -> Result<Self, MemoryError> {
        let layout = &game.engine().camera;
        let world = game.read_field_as(&game.engine().node.world, camera.cast())?;
        let frustum = game.read_field(&layout.frustum, camera)?;
        Ok(Self {
            world: Transform::from_array(world),
            frustum: Frustum {
                left: frustum.left,
                right: frustum.right,
                top: frustum.top,
                bottom: frustum.bottom,
                near: frustum.near,
                far: frustum.far,
            },
            is_orthographic: game.read_field(&layout.is_orthographic, camera)? != 0,
        })
    }
}
