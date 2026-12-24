use crate::{
    drawn_meshes,
    test_scene::{TestScene, translated_x},
    x_of,
};
use p101_scene::stream::NodeKind;
use std::time::Duration;

#[test]
fn plans_newest_complete_frame() {
    let mut scene = TestScene::new();
    let mesh = scene.add_mesh(scene.world, 0.);
    let mut records = vec![];
    for x in [10., 11., 12.] {
        scene.set_local_transform(mesh, translated_x(x));
        records.extend(scene.finish_frame());
    }
    scene.set_local_transform(mesh, translated_x(-10.));
    records.append(&mut scene.stream);
    let plan = scene.advance_with(&records).unwrap().unwrap();
    let found = (plan.number, plan.timestamp, plan.time);
    assert_eq!(found, (3, Duration::from_micros(21), 3. / 144.));
    assert_eq!(x_of(&plan, mesh), 12.);
    assert!(scene.advance_with(&[]).unwrap().is_none());
    assert!(drawn_meshes(&scene.plan()).is_empty());
}

#[test]
fn draws_only_the_current_world() {
    let mut scene = TestScene::new();
    let other_world = scene.add_node(NodeKind::Node, None, translated_x(0.));
    let worlds = [scene.world, other_world];
    let meshes = worlds.map(|world| scene.add_mesh(world, 10.));
    for (world, mesh) in worlds.into_iter().zip(meshes) {
        scene.world = world;
        assert_eq!(drawn_meshes(&scene.plan()), [mesh]);
    }
}
