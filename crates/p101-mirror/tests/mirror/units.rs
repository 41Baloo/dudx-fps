use crate::{
    assert_plan, drawn_meshes,
    test_scene::{TestScene, translated, translated_x},
};
use p101_mirror::plan::FallbackReasons;
use p101_scene::{stream::*, world_split::DrawId};

impl TestScene {
    /// Adds a billboard that shows its z axis to the camera, with its y axis up.
    fn add_billboard(&mut self, parent: NodeId, x: f32) -> NodeId {
        let node = self.add_node(NodeKind::BillboardNode, Some(parent), translated_x(x));
        let mode = Some(BillboardMode::RigidScreenAligned);
        self.send(BillboardModeSet { node, mode });
        node
    }
}

#[test]
fn unoriented_bounds_decide_visibility_and_order() {
    let mut scene = TestScene::new();
    let sign = scene.add_billboard(scene.world, 10.);
    let text = scene.add_blended_mesh(sign, 12.);
    let hidden = scene.add_blended_mesh(sign, 0.);
    scene.set_local_transform(hidden, translated([0., 0., 14.]));
    let plan = scene.plan();
    assert_eq!(drawn_meshes(&plan), [text]);
    assert!(plan.lists.partly_visible.contains(&sign));
    let draw = plan.draw(0).unwrap();
    assert_eq!(
        (draw.world.translation.to_array(), draw.depth),
        ([10., 0., 12.], Some(22.))
    );
}

#[test]
fn game_draws_whole_units() {
    for is_billboard in [true, false] {
        let mut scene = TestScene::new();
        let world = scene.world;
        let unit = if is_billboard {
            scene.add_billboard(world, 10.)
        } else {
            scene.add_node(NodeKind::SortAdjustNode, Some(world), translated_x(10.))
        };
        let text = scene.add_mesh(unit, 0.);
        scene.add_filler_nodes(unit);
        scene.plan();
        let icon = scene.add_mesh(unit, 0.);
        let plan = scene.plan();
        let ids: Vec<_> = plan.draws().map(|draw| draw.id).collect();
        assert_eq!(ids, [text, icon].map(|mesh| DrawId::of_mesh(unit, mesh)));
        for mesh in [icon, text] {
            scene.set_local_transform(mesh, translated_x(-30.));
            scene.send(MeshDrawnByGame { mesh });
            assert_plan(&scene.plan(), &[], &[(unit, FallbackReasons::EXCLUDED)]);
        }
        scene.set_hidden(text, true);
        assert_plan(&scene.plan(), &[], &[(unit, FallbackReasons::EXCLUDED)]);
        scene.set_local_transform(icon, translated_x(0.));
        scene.send_mesh(icon);
        assert_plan(&scene.plan(), &[icon], &[]);
    }
}

#[test]
fn game_draws_billboards_with_unsupported_parts() {
    let mut scene = TestScene::new();
    let signs = [(); 2].map(|()| scene.add_billboard(scene.world, 10.));
    for sign in signs {
        scene.add_mesh(sign, 0.);
    }
    let bone = scene.add_child(signs[0], 0.);
    scene.add_skinned_mesh(signs[0], &[bone]);
    scene.add_node(NodeKind::ParticleSystem, Some(signs[1]), translated_x(0.));
    let fallbacks = [
        (signs[0], FallbackReasons::MISSING_BONES),
        (signs[1], FallbackReasons::NESTED_PARTICLES),
    ];
    assert_plan(&scene.plan(), &[], &fallbacks);
}
