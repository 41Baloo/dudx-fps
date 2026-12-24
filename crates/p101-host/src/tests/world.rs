//! A test scene with opaque geometry, a two-part figure and overlapping glass panes, which we and the engine draw
//! in turn. The camera looks along the x-axis. The y-axis points up, the z-axis to the right.

use super::engine::TestEngine;
use p101_draw::testing::Screenshot;
use p101_engine::abi::{Camera, CameraFrustum, Node, Transform, mesh::*};
use p101_scene::extract::test_engine::{FieldAccess, StructAccess, TestGame, TestMesh};

/// What changes in the test world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Start,
    Move,
    AddMesh,
    RemoveMesh,
    HideWorld,
}

impl Action {
    /// In the order in which they are applied: each changes the world that the one before has left.
    pub const ALL: [Self; 5] = [
        Self::Start,
        Self::Move,
        Self::AddMesh,
        Self::RemoveMesh,
        Self::HideWorld,
    ];

    /// Returns how many meshes the engine still draws after this action: that of the sky, and in the world two panes
    /// whose shader it picks at each draw.
    pub fn engine_mesh_count(self) -> usize {
        if self == Self::HideWorld { 1 } else { 3 }
    }

    /// Reads the action from the color of the interface.
    pub fn shown_in(screenshot: &Screenshot) -> Self {
        let [.., blue] = screenshot.color(0, 0);
        Self::ALL[usize::from(blue)]
    }
}

pub struct World {
    engine: &'static TestEngine,
    moved_bone: *mut Node,
    moved_mesh: TestMesh,
    removed_mesh: TestMesh,
    added_mesh: TestMesh,
}

impl World {
    /// Makes the scene and gives it to the game in place of the last one.
    pub fn new(engine: &'static TestEngine) -> Self {
        engine.draws_world.set(true);
        let game = engine.game;
        let (sky, root) = (game.node("NiNode"), game.node("NiNode"));
        let add_node = |parent| game.add_node(parent, "NiNode");
        let figure = add_node(root);
        let bones = [figure; 3].map(add_node);
        let sky_quad = engine.quad([9., 0., 0.], 1., [0x20, 0x40, 0x80], 1.);
        let floor = engine.quad([8., -0.5, 0.], 0.5, [0x60, 0x50, 0x40], 1.);
        let moved_mesh = engine.quad([5., 0.4, -0.6], 0.2, [0xc0, 0x40, 0x20], 1.);
        let yellow_mesh = engine.quad([5., 0.5, 0.5], 0.3, [0xe0, 0xe0, 0x00], 1.);
        let glass = engine.quad([4., 0., 0.], 0.5, [0xff, 0x00, 0x00], 0.5);
        let engine_panes = [
            engine.quad([3., 0.2, 0.2], 0.4, [0x00, 0xff, 0x00], 0.5),
            engine.quad([1.5, 0., -0.1], 0.3, [0x00, 0x00, 0xff], 0.5),
        ];
        let added_mesh = engine.quad([2.5, 0.1, -0.1], 0.3, [0xff, 0x00, 0xff], 0.5);
        let removed_mesh = engine.quad([2., -0.2, -0.2], 0.4, [0xff, 0xff, 0xff], 0.5);
        let mut skin = engine.quad([0.; 3], 1., [0x40, 0xc0, 0xc0], 1.);
        Self::set_transform(game, bones[0], [6., -0.7, -0.6], 0.15);
        Self::set_transform(game, bones[1], [6., -0.7, 0.], 0.15);
        for pane in &engine_panes {
            pane.draw_state
                .edit(|state| state.picks_shader_per_draw = 1);
        }
        game.skin(&mut skin, figure, bones);
        Self::bind_submeshes(engine, &skin);
        game.attach(sky, sky_quad.node);
        game.attach(figure, skin.node);
        let ours = [&floor, &moved_mesh, &yellow_mesh, &glass, &removed_mesh];
        for mesh in ours.into_iter().chain(&engine_panes) {
            game.attach(root, mesh.node);
        }
        game.set_transform_controller(moved_mesh.node);
        game.set_objects(&[game.object_of_figure(figure, &bones).address]);
        game.sky.set(Some(sky));
        game.root.set(root);
        Self::set_camera(game, [0.; 3]);
        Self {
            engine,
            moved_bone: bones[1],
            moved_mesh,
            removed_mesh,
            added_mesh,
        }
    }

    pub fn apply(&self, action: Action) {
        let game = self.engine.game;
        match action {
            Action::Start => {}
            Action::Move => {
                Self::set_transform(game, self.moved_mesh.node, [5., 0.3, -0.3], 0.2);
                Self::set_transform(game, self.moved_bone, [6., -0.6, 0.2], 0.15);
                Self::set_camera(game, [0.5, 0.1, -0.1]);
            }
            Action::AddMesh => game.attach(game.root.get(), self.added_mesh.node),
            Action::RemoveMesh => game.detach(game.root.get(), self.removed_mesh.node),
            Action::HideWorld => self.engine.draws_world.set(false),
        }
    }

    fn set_transform(game: &TestGame, node: *mut Node, translation: [f32; 3], scale: f32) {
        let local = Transform {
            translation,
            scale,
            ..Transform::IDENTITY
        };
        game.engine.node.local.set(node, local);
    }

    fn set_camera(game: &TestGame, position: [f32; 3]) {
        let camera: *mut Camera = game.camera.get();
        let layout = game.engine.get();
        Self::set_transform(game, camera.cast(), position, 1.);
        let world = layout.node.local.get(camera.cast());
        layout.node.world.set(camera.cast(), world);
        layout.camera.is_orthographic.set(camera, 1);
        let frustum = CameraFrustum {
            left: -1.,
            right: 1.,
            top: 1.,
            bottom: -1.,
            near: 0.,
            far: 10.,
        };
        layout.camera.frustum.set(camera, frustum);
    }

    /// Splits the skin into two submeshes, each with a bone of its own. The third bone moves nothing.
    fn bind_submeshes(engine: &TestEngine, skin: &TestMesh) {
        const IDENTITY: [f32; 13] = [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1.];
        let one_bone = [0, 1].map(|start| DataRegion { start, count: 1 });
        let one_bone = TestGame::leak_array(&one_bone);
        skin.palette.edit(|palette| palette.regions = one_bone);
        skin.modifier.edit(|modifier| {
            modifier.root_parent_to_skin = IDENTITY;
            modifier.skin_to_bone = TestGame::leak_array(&[IDENTITY; 3]);
        });
        skin.draw_state.edit(|state| state.submesh_count = 2);
        let program = TestGame::program(&engine.programs.skinned);
        skin.pass.edit(|pass| pass.vertex_program = program);
    }
}

impl TestEngine {
    /// Makes a square mesh that faces the camera.
    fn quad(&self, position: [f32; 3], scale: f32, color: [u8; 3], alpha: f32) -> TestMesh {
        const ALPHA_BLENDED: u16 = 1 | 6 << 1 | 7 << 5;
        const DEPTH_TESTED: u16 = 1 | 3 << 2;
        let (game, mut mesh) = (self.game, self.game.mesh());
        let texture = self.texture(color);
        mesh.map.edit(|map| map.texture = texture);
        let vertices = TestEngine::quad_vertices();
        mesh.vertices = game.vertex_stream(TestGame::STATIC_ACCESS, &vertices, &[[0, 4]; 2]);
        mesh.indices = game.index_stream(&TestEngine::QUAD_INDICES, &[[0, 6]; 2]);
        game.set_mesh_streams(&mesh);
        mesh.free_static_copies();
        mesh.set_alpha(alpha);
        let programs = &self.programs;
        let properties = mesh.properties.get();
        properties.alpha.edit(|alpha| alpha.flags = 0);
        if alpha < 1. {
            properties.alpha.edit(|alpha| alpha.flags = ALPHA_BLENDED);
            properties.depth.edit(|depth| depth.flags = DEPTH_TESTED);
        }
        properties.fog.edit(|fog| fog.flags = 0);
        mesh.pass.edit(|pass| {
            pass.vertex_program = TestGame::program(&programs.rigid);
            pass.pixel_program = TestGame::program(&programs.pixel);
        });
        mesh.draw_state.edit(|state| state.submesh_count = 1);
        World::set_transform(game, mesh.node, position, scale);
        mesh
    }
}
