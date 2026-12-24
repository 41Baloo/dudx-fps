use crate::{
    drawn_meshes,
    test_scene::{TestScene, translated},
};
use p101_scene::stream::*;

/// The depth counts from the origin, wherever the camera is.
#[test]
fn sort_key_decides_depth() {
    use SortMode::*;
    let looks_along_z = [[0., 0., -1.], [0., 1., 0.], [1., 0., 0.]];
    let mut scene = TestScene::new();
    scene.camera = Transform {
        rotation: looks_along_z,
        ..translated([0., 0., 5.])
    };
    let expected = [
        (1, Center, 0, 1_000_020.),
        (1, Last, 0, 900_000.),
        (0, First, 10, 99_990.),
        (0, Furthest, 0, 21.),
        (0, Center, 0, 20.),
        (0, Nearest, 0, 19.),
        (0, Off, 2, 17.),
        (-1, Center, 0, -999_980.),
    ];
    let meshes = expected.map(|(rank, mode, adjust, depth)| {
        let mesh = scene.add_mesh(scene.world, 0.);
        scene.set_local_transform(mesh, translated([0., 0., 20.]));
        let sort_key = Some(SortKey { rank, mode, adjust });
        scene.send_state(mesh, |state| state.render_state.sort_key = sort_key);
        (mesh, depth)
    });
    let plan = scene.plan();
    let depths = plan.draws().map(|draw| (draw.mesh, draw.depth.unwrap()));
    assert_eq!(depths.collect::<Vec<_>>(), meshes);
}

#[test]
fn equal_depths_keep_the_scene_order() {
    let mut scene = TestScene::new();
    let blended = [(); 1200].map(|()| scene.add_blended_mesh(scene.world, 10.));
    let far = scene.add_blended_mesh(scene.world, 12.);
    let opaque = [9., 11.].map(|x| scene.add_mesh(scene.world, x));
    let expected = [&opaque[..], &[far], &blended].concat();
    assert_eq!(drawn_meshes(&scene.plan()), expected);
}
