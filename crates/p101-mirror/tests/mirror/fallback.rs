use crate::{
    assert_plan,
    test_scene::{TestScene, TestShader, translated_x},
};
use p101_mirror::plan::FallbackReasons;
use p101_scene::stream::*;

#[test]
fn reports_fallback_reasons() {
    let mut scene = TestScene::new();
    let constants = [
        ("viewInverse", 3, FallbackReasons::empty()),
        ("g_World", 5, FallbackReasons::UNKNOWN_SHADER_CONSTANT),
        ("g_SkinBoneMatrix3", 9, FallbackReasons::MISSING_BONES),
        ("g_SkinBoneMatrix3", 258, FallbackReasons::INVALID_SHADER),
        ("Fresnel_Power", 1, FallbackReasons::UNKNOWN_SHADER_CONSTANT),
        (
            "UVSet1_TexTransform",
            2,
            FallbackReasons::MISSING_TEXTURE_TRANSFORM,
        ),
    ];
    let shaders =
        constants.map(|(name, count, reason)| (TestShader::vertex(&[(name, count)]), reason));
    let other_shaders = [
        (
            TestShader::with_integer(),
            FallbackReasons::UNKNOWN_SHADER_CONSTANT,
        ),
        (
            TestShader::with_texture(TestShader::VERTEX),
            FallbackReasons::VERTEX_TEXTURE,
        ),
        (vec![0; 8], FallbackReasons::INVALID_SHADER),
    ];
    let mut expected = vec![];
    for (code, reason) in shaders.into_iter().chain(other_shaders) {
        let (mesh, vertex_shader) = (scene.add_mesh(scene.world, 10.), scene.add_blob(code));
        scene.send_state(mesh, |state| state.vertex_shader = vertex_shader);
        expected.push((mesh, reason));
    }
    let empty_mesh = scene.add_node(NodeKind::Mesh, Some(scene.world), translated_x(10.));
    expected.push((
        empty_mesh,
        FallbackReasons::MISSING_GEOMETRY | FallbackReasons::MISSING_PIPELINE_STATE,
    ));
    let pixel_shaders = [
        (
            TestShader::with_texture(TestShader::PIXEL),
            FallbackReasons::MISSING_TEXTURE,
        ),
        (
            TestShader::pixel(&[("Fresnel_Power", 1)]),
            FallbackReasons::UNKNOWN_SHADER_CONSTANT,
        ),
        (
            TestShader::pixel(&[("g_SkinBoneMatrix3", 3)]),
            FallbackReasons::UNKNOWN_SHADER_CONSTANT,
        ),
    ];
    for (code, reason) in pixel_shaders {
        let (mesh, pixel_shader) = (scene.add_mesh(scene.world, 10.), scene.add_blob(code));
        scene.send_state(mesh, |state| state.pixel_shader = pixel_shader);
        expected.push((mesh, reason));
    }
    let zero_radius_mesh = scene.add_mesh(scene.world, 10.);
    scene.send(TestScene::point_mesh(zero_radius_mesh, 0.));
    expected.push((zero_radius_mesh, FallbackReasons::EMPTY_BOUND));
    let unsupported = scene.add_node(NodeKind::Unsupported, Some(scene.world), translated_x(10.));
    scene.add_mesh(unsupported, 0.);
    scene.set_hidden(unsupported, true);
    expected.push((unsupported, FallbackReasons::UNSUPPORTED_NODE));

    assert_plan(&scene.plan(), &[expected[0].0], &expected[1..]);
}

#[test]
fn figure_without_visibility_is_drawn_by_game() {
    for is_large in [false, true] {
        let mut scene = TestScene::new();
        let figure = scene.add_child(scene.world, 10.);
        let bones = [(); 2].map(|()| scene.add_child(figure, 0.));
        if is_large {
            scene.add_filler_nodes(figure);
        }
        let mesh = scene.add_mesh(figure, 0.);
        let cloak = scene.add_skinned_mesh(scene.world, &bones);
        let scenery = scene.add_mesh(scene.world, 10.);
        assert_plan(&scene.plan(), &[mesh, cloak, scenery], &[]);
        let fallbacks = [figure, cloak].map(|it| (it, FallbackReasons::MISSING_FIGURE_VISIBILITY));
        for _ in 0..2 {
            scene.set_figure_visibility(figure, FigureVisibility::DrawnByGame);
            assert_plan(&scene.plan(), &[scenery], &fallbacks);
            scene.set_figure_visibility(figure, FigureVisibility::Shown);
            for _ in 0..2 {
                assert_plan(&scene.plan(), &[mesh, cloak, scenery], &[]);
            }
        }
        scene.set_hidden(cloak, true);
        scene.send(NodeDestroyed { node: bones[1] });
        scene.set_figure_visibility(figure, FigureVisibility::DrawnByGame);
        assert_plan(&scene.plan(), &[scenery], &fallbacks);
    }
}

#[test]
fn hidden_figures_hide_their_nodes() {
    let mut scene = TestScene::new();
    let figure = scene.add_child(scene.world, 10.);
    let tag = scene.add_node(NodeKind::BillboardNode, Some(figure), translated_x(0.));
    let mesh = scene.add_mesh(figure, 0.);
    let fallbacks = [(tag, FallbackReasons::UNSUPPORTED_NODE)];
    for _ in 0..2 {
        scene.set_figure_visibility(figure, FigureVisibility::Hidden);
        assert_plan(&scene.plan(), &[], &[]);
        scene.set_figure_visibility(figure, FigureVisibility::Shown);
        assert_plan(&scene.plan(), &[mesh], &fallbacks);
    }
}
