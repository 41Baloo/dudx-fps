use super::*;
use crate::{tests::*, walk::frame_figures::tests::track_body};
use p101_engine::Engine;
use p101_hooks::{Live, testing::TestProcess};
use std::ptr::{dangling_mut, null_mut};

/// Behind the camera of a new world, which looks along the x axis.
const BEHIND: Vec3 = Vec3::new(-1000., 0., 0.);
/// 47° beside the axis of the view. The view ends at 45°, and the frustum with room to spare
/// for a turning camera at 48°.
const AT_THE_EDGE: Vec3 = Vec3::new(682., 0., 731.);

/// A world that the game is about to draw.
pub(in crate::walk::parallel_walk) struct World {
    scene: &'static TestGame,
    pub engine: Live<Engine>,
    pub root: *mut Node,
}

impl World {
    pub fn new() -> Self {
        let scene = TestGame::from_supported_image();
        let engine = start(scene.engine.get());
        let root = scene.root.get();
        let (controller, game_camera) = (fake_object(0), fake_object(0));
        let client = &engine.client;
        client.player_id.set(scene.client, PLAYER);
        client.camera_controller.set(scene.client, controller);
        client.active_camera.set(controller, game_camera);
        let camera = &engine.camera.engine_camera;
        camera.set(game_camera, scene.camera.get());
        engine.node.world.set(root, engine.node.local.get(root));
        Self {
            scene,
            engine,
            root,
        }
    }

    pub fn new_figure_out_of_view(&self) -> *mut Node {
        let figure = fake_node(self.root);
        self.place(figure, BEHIND, BEHIND, 10., 1.);
        figure
    }

    /// Places a figure whose last walk left it at `last` with a scale of 1, and that has moved to
    /// `now` and got the new `scale` since.
    fn place(&self, figure: *mut Node, last: Vec3, now: Vec3, radius: f32, scale: f32) {
        let node = &self.engine.node;
        let at = |position: Vec3, scale| Transform {
            translation: position.to_array(),
            scale,
            ..Transform::IDENTITY
        };
        node.world.set(figure, at(last, 1.));
        node.world_bound.set(figure, last.extend(radius).to_array());
        node.local.set(figure, at(now, scale));
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn figure_out_of_view_misses_three_walks() {
    TestProcess::run(|| {
        let world = World::new();
        let (root, client) = (world.root, world.scene.client);
        let (node, cutscene_camera) = (&world.engine.node, &world.engine.client.cutscene_camera);
        let figure = world.new_figure_out_of_view();
        let mut frame = FrameFigures::default();
        track_body(&mut frame, PLAYER, fake_node(root));
        let misses_walk = |frame: &FrameFigures| {
            let mut figures = vec![figure];
            on_game_thread(|game| OutOfView::remove_from(&mut figures, game, root, frame));
            figures.is_empty()
        };
        assert!((0..4).all(|_| {
            FrameCounter::advance();
            !misses_walk(&frame)
        }));
        frame.queued.push(figure);
        frame.end_frame();
        let skipped = (0..4).filter(|_| {
            FrameCounter::advance();
            misses_walk(&frame)
        });
        assert_eq!(skipped.count(), 3);
        while FrameCounter::is_due(figure) {
            FrameCounter::advance();
        }

        for (last, now, radius, scale, is_out) in [
            (BEHIND, -BEHIND, 10., 1., false),
            (-BEHIND, BEHIND, 10., 1., false),
            (BEHIND, AT_THE_EDGE, 10., 1., false),
            (BEHIND, BEHIND, 0., 1., false),
            (BEHIND, BEHIND, 10., 6., false),
            (BEHIND, BEHIND, 10., 1., true),
        ] {
            world.place(figure, last, now, radius, scale);
            assert_eq!(misses_walk(&frame), is_out, "{last} {now} {radius} {scale}");
        }
        node.world.set(root, node.local.get(figure));
        assert!(!misses_walk(&frame), "the root is not at the origin");
        node.world.set(root, Transform::IDENTITY);
        cutscene_camera.set(client, dangling_mut());
        assert!(!misses_walk(&frame), "in a cutscene");
        cutscene_camera.set(client, null_mut());
        track_body(&mut frame, PLAYER, figure);
        assert!(!misses_walk(&frame), "the player's");
        track_body(&mut frame, PLAYER, fake_node(root));
        assert!(misses_walk(&frame));
        frame.add_update(figure, true);
        assert!(!misses_walk(&frame), "forced");
    });
}
