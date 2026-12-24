use crate::{
    assert_plan, drawn_meshes,
    test_scene::{TestScene, translated, translated_x},
};
use glam::Vec3;
use p101_mirror::plan::FallbackReasons;
use p101_scene::stream::*;

/// The view reaches 3° past the engine's. Its sides are given at the distance 1, wherever the near
/// plane is. The last mesh lies behind the far plane. Sides that lean past a right angle to the view
/// hide nothing in front of the camera.
#[test]
fn culls_outside_wider_sides() {
    let mut scene = TestScene::new();
    let [inside, beside, outside] = [(); 3].map(|()| scene.add_mesh(scene.world, 100.));
    scene.add_mesh(scene.world, 152.);
    type Narrow = fn(&mut Frustum);
    let sides: [(Vec3, Narrow); 4] = [
        (Vec3::Y, |it| it.top = 0.5),
        (Vec3::NEG_Y, |it| it.bottom = -0.5),
        (Vec3::Z, |it| it.right = 0.5),
        (Vec3::NEG_Z, |it| it.left = -0.5),
    ];
    let wide = scene.frustum;
    for near in [1., 10.] {
        for (side, narrow) in sides {
            scene.frustum = Frustum { near, ..wide };
            narrow(&mut scene.frustum);
            for (mesh, offset) in [(inside, 50.), (beside, 57.), (outside, 59.)] {
                let place = Vec3::X * 100. + side * offset;
                scene.set_local_transform(mesh, translated(place.into()));
            }
            let plan = scene.plan();
            assert_eq!(drawn_meshes(&plan), [inside, beside]);
            assert_eq!(plan.lists.partly_visible, [beside].into());
        }
    }
    let (left, right) = (-20., 20.);
    scene.frustum = Frustum {
        left,
        right,
        ..wide
    };
    assert_eq!(drawn_meshes(&scene.plan()), [inside, beside, outside]);
}

/// The bound of a skin holds the bones that count for it. Without bounds of bones it is the skin's own.
#[test]
fn culls_skins_by_bone_bounds() {
    let mut scene = TestScene::new();
    let [near, far] = [0., 80.].map(|z| {
        let local = translated([10., 0., z]);
        scene.add_node(NodeKind::Node, Some(scene.world), local)
    });
    let skin = scene.add_skinned_mesh(scene.world, &[near, far]);
    scene.set_local_transform(skin, translated_x(12.));
    let root = SkinRoot {
        node: near,
        ..scene.skin_root()
    };
    scene.send_skin(skin, root, &[(near, Some(0.)), (far, Some(1.))]);
    let center = scene.plan().draw(0).unwrap().center;
    assert_eq!(center.to_array(), [12., 0., 40.5]);
    let bones = [(far, Some(1.)), (near, None)];
    scene.send_skin(skin, scene.skin_root(), &bones);
    assert!(drawn_meshes(&scene.plan()).is_empty());

    for (x, expected) in [(-10., vec![]), (10., vec![skin])] {
        scene.send(Mesh {
            skin: Some(scene.skin_root()),
            bones: &TestScene::bones(&[far]),
            palette_ranges: &TestScene::submesh_ranges(&[(0, 1)]),
            palette_bones: &[0.into()],
            ..TestScene::point_mesh(skin, 1.)
        });
        scene.set_local_transform(skin, translated_x(x));
        assert_eq!(drawn_meshes(&scene.plan()), expected);
    }

    scene.send_skin(skin, scene.skin_root(), &[(far, Some(1.))]);
    assert_plan(&scene.plan(), &[], &[]);
    scene.send(NodeDestroyed { node: far });
    let fallbacks = [(skin, FallbackReasons::MISSING_BONES)];
    assert_plan(&scene.plan(), &[], &fallbacks);
    scene.send(MeshDrawnByGame { mesh: skin });
    assert_plan(&scene.plan(), &[], &[(skin, FallbackReasons::EXCLUDED)]);
}

#[test]
fn culling_updates_with_bounds() {
    let mut scene = TestScene::new();
    let mesh = scene.add_mesh(scene.world, -10.);
    for (radius, expected) in [(1., vec![]), (20., vec![mesh]), (1., vec![])] {
        scene.send(TestScene::point_mesh(mesh, radius));
        assert_eq!(drawn_meshes(&scene.plan()), expected);
    }
}

#[test]
fn game_draws_only_meshes_with_nan_transforms() {
    let mut scene = TestScene::new();
    let [bone, nan_bone] = [10., f32::NAN].map(|x| scene.add_child(scene.world, x));
    let skins = [[bone, bone], [bone, nan_bone]];
    let [skin, nan_skin] = skins.map(|bones| scene.add_skinned_mesh(scene.world, &bones));
    let bones = [(bone, Some(1.)), (nan_bone, None)];
    scene.send_skin(nan_skin, scene.skin_root(), &bones);
    let [mesh, nan_mesh] = [20., f32::NAN].map(|x| scene.add_mesh(scene.world, x));
    let fallbacks = [nan_skin, nan_mesh].map(|mesh| (mesh, FallbackReasons::NON_FINITE_TRANSFORM));
    assert_plan(&scene.plan(), &[skin, mesh], &fallbacks);
}

#[test]
fn zero_scale_hides_children() {
    let mut scene = TestScene::new();
    let figure = scene.add_child(scene.world, 10.);
    let bone = scene.add_child(figure, 0.);
    let mesh = scene.add_mesh(figure, 1.);
    let skin = scene.add_skinned_mesh(figure, &[bone]);
    let zero_scale = Transform {
        scale: 0.,
        ..translated_x(10.)
    };
    scene.set_local_transform(figure, zero_scale);
    assert_plan(&scene.plan(), &[], &[]);
    scene.set_local_transform(figure, translated_x(10.));
    assert_plan(&scene.plan(), &[mesh, skin], &[]);
}
