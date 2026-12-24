use crate::{
    drawn_meshes, fallback_reasons,
    test_scene::{TestScene, TestShader},
};
use p101_mirror::plan::FallbackReasons;
use p101_scene::stream::*;
use std::sync::Arc;

#[test]
fn counts_triangles_of_strips() {
    let mut scene = TestScene::new();
    let mesh = scene.add_mesh(scene.world, 10.);
    scene.send(Mesh {
        primitive: Primitive::TriangleStrip,
        submesh_ranges: &TestScene::submesh_ranges(&[(0, 5)]),
        ..TestScene::point_mesh(mesh, 1.)
    });
    let plan = scene.plan();
    let (submesh, _) = plan.draw(0).unwrap().submeshes().next().unwrap();
    assert_eq!(submesh.primitive_count, 3);
}

#[test]
fn rejects_short_streams_and_wrong_palettes() {
    let mut scene = TestScene::new();
    let mesh = scene.add_mesh(scene.world, 10.);
    let shader = scene.add_blob(TestShader::vertex(&[("g_SkinBoneMatrix3", 6)]));
    scene.send_state(mesh, |state| state.vertex_shader = shader);
    let bones = TestScene::bones(&[scene.world; 3]);
    for (vertices, palette, expected) in [
        (3, 2, FallbackReasons::empty()),
        (2, 2, FallbackReasons::INVALID_GEOMETRY),
        (3, 0, FallbackReasons::INVALID_BONE_PALETTE),
        (3, 3, FallbackReasons::INVALID_BONE_PALETTE),
    ] {
        scene.send(Mesh {
            strides: &[4.into(); 2],
            buffers: &[TestScene::vertex_buffer(); 2],
            submesh_ranges: &TestScene::submesh_ranges(&[(0, 3), (0, vertices)]),
            skin: Some(scene.skin_root()),
            bones: &bones,
            palette_ranges: &TestScene::submesh_ranges(&[(0, palette)]),
            palette_bones: &[0, 1, 2].map(U16::new),
            ..TestScene::point_mesh(mesh, 1.)
        });
        assert_eq!(fallback_reasons(&scene.plan(), mesh), expected);
    }
}

#[test]
fn replaced_buffers_stay_only_in_plans() {
    const IN_TEST_SCENE: usize = 1;
    let mut scene = TestScene::new();
    let mesh = scene.add_mesh(scene.world, 10.);
    let mut plans = vec![];
    for number in 1..=2 {
        let vertices = scene.add_blob(vec![number; 12]);
        let stages = [TextureStage {
            texture: number.into(),
            ..TextureStage::empty(0)
        }];
        scene.send(Mesh {
            buffers: &[vertices],
            ..TestScene::point_mesh(mesh, 1.)
        });
        scene.send_state(mesh, |state| state.texture_stages = &stages);
        plans.push(scene.plan());
    }
    scene.send(NodeDestroyed { node: mesh });
    let plan = scene.plan();
    assert!(drawn_meshes(&plan).is_empty());
    assert!(plan.geometry(mesh.index()).is_none());
    for (plan, number) in plans.iter().zip(1..) {
        let draw = plan.draw(0).unwrap();
        assert_eq!({ draw.pipeline_state().textures[0].texture }, number.into());
        let buffer = &draw.geometry().streams[0].buffer;
        assert_eq!(buffer.bytes, [number; 12]);
        assert_eq!(Arc::strong_count(buffer), 1 + IN_TEST_SCENE);
    }
}

#[test]
fn meshes_share_a_state_until_released() {
    let mut scene = TestScene::new();
    let mut meshes = [(); 2].map(|()| scene.add_mesh(scene.world, 10.));
    for fog_depth in 0..20_u8 {
        for mesh in meshes {
            scene.send_state(mesh, |state| {
                state.render_state.fog.depth = fog_depth.into()
            });
        }
        let plan = scene.plan();
        let slots: Vec<_> = plan.draws().map(|draw| draw.pipeline_state_slot).collect();
        assert_eq!(slots[0], slots[1]);
        assert!(slots[0] < 3);
        scene.send(NodeDestroyed { node: meshes[1] });
        meshes[1] = scene.add_mesh(scene.world, 10.);
    }
}
