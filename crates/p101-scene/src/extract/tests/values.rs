use super::*;
use crate::extract::test_engine::compile_shader;
use p101_engine::abi::mesh::{ShaderMaps, TextureEffect};
use p101_mirror::plan::Submesh;
use p101_scene::stream::*;
use std::{f32::consts::FRAC_PI_2, ops::Range};
use windows::core::s;

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn sends_every_value_of_a_mesh() {
    const MAX_EXTRA_DATA: usize = 64;
    let (mut fixture, game, root) = Fixture::new();
    let mesh = fixture.add_mesh(root);
    let sort_key = &game.engine.extra_data.integer;
    sort_key.set(mesh.sort_key, 0xfe04_0304);
    let figure = fixture.add_figure(root, game.mesh_with_file_shader());
    let skinned = figure.mesh;
    let float = &game.engine.extra_data.float;
    let other = game.extra_data("Other", float, 7.);
    let mut extra_data = [other; MAX_EXTRA_DATA];
    game.set_extra_data(figure.root, &extra_data);
    extra_data[..2].copy_from_slice(&[skinned.sort_key, skinned.file_inputs.unwrap().opacity]);
    game.set_extra_data(skinned.node, &extra_data);
    let texture_data = skinned.texture().get().data;
    texture_data.edit(|data| data.levels = 2);
    fixture.run_until_synced();

    let element = |semantic, semantic_index, format, offset| VertexElement {
        stream: 0,
        semantic,
        semantic_index,
        is_bind_pose: false,
        format,
        offset,
    };
    let submesh = |offset, vertex_count, first_index, primitive_count, bones: Range<_>| Submesh {
        stream_offsets: vec![offset],
        vertex_count,
        first_index,
        primitive_count,
        matrix_range: bones.into(),
    };
    for (mesh, blend_index_format, [first, second]) in [
        (mesh, VertexFormat::UByte4, [0..0, 0..0]),
        (skinned, VertexFormat::D3dColor, [0..2, 2..5]),
    ] {
        let geometry = fixture.planned_draw(&mesh).unwrap().geometry();
        let elements = [
            element(Semantic::Position, 0, VertexFormat::Float3, 0),
            element(Semantic::BlendIndices, 0, blend_index_format, 12),
            element(Semantic::TexCoord, 1, VertexFormat::Float2, 16),
        ];
        let submeshes = [submesh(0, 4, 6, 1, first), submesh(96, 2, 0, 2, second)];
        assert_eq!(geometry.elements, elements);
        assert_eq!(geometry.submeshes, submeshes);
    }

    let draw = fixture.planned_draw(&mesh).unwrap();
    let state = draw.pipeline_state();
    let render = RenderState {
        alpha_blend: AlphaBlend {
            is_enabled: true,
            source: BlendFactor::SourceAlpha,
            destination: BlendFactor::InverseSourceAlpha,
        },
        sort_key: Some(SortKey {
            rank: -2,
            mode: SortMode::First,
            adjust: 0x0304,
        }),
        alpha_test: Some(AlphaTest {
            comparison: CompareFunction::Greater,
            reference: 77,
        }),
        depth_test: Some(CompareFunction::LessOrEqual),
        is_depth_written: true,
        culling: CullMode::CounterClockwise,
        fog: Fog {
            is_enabled: true,
            depth: 0.25,
            color: [0.1, 0.2, 0.3].into(),
        },
    };
    let material = Material {
        ambient: [0.1, 0.2, 0.3].into(),
        diffuse: [0.5, 0.6, 0.7].into(),
        specular: [0.2, 0.3, 0.4].into(),
        emissive: [0.3, 0.4, 0.5].into(),
        power: 8.,
        alpha: 0.75,
    };
    let generated_stage = TextureStage {
        stage: 0,
        texture: TestGame::device_texture(mesh.texture()),
        minify: TextureFilter::Anisotropic,
        magnify: TextureFilter::Linear,
        mip: MipFilter::Off,
        anisotropy: 4,
        is_u_clamped: true,
        is_v_clamped: false,
    };
    assert_eq!(state.render_state, render);
    assert_eq!(draw.inputs.material, material);
    let empty_stage = TextureStage {
        stage: 1,
        ..Default::default()
    };
    assert_eq!(state.textures, [generated_stage, empty_stage]);
    let state = fixture.planned_draw(&skinned).unwrap().pipeline_state();
    let file_stage = TextureStage {
        texture: TestGame::device_texture(skinned.texture()),
        minify: TextureFilter::Point,
        magnify: TextureFilter::Linear,
        mip: MipFilter::Linear,
        is_u_clamped: false,
        is_v_clamped: true,
        ..generated_stage
    };
    assert_eq!(state.textures[0], file_stage);
    assert_eq!(state.render_state.culling, CullMode::Clockwise);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn sends_mesh_of_many_submeshes_and_streams() {
    const SUBMESHES: u16 = 127;
    let (mut fixture, game, root) = Fixture::new();
    let mut mesh = game.mesh();
    let regions = (0..SUBMESHES.into()).map(|index| [3 * index, 3]);
    let regions: Vec<_> = regions.collect();
    let (kind, access) = (TestGame::VERTEX_BUFFER, TestGame::STATIC_ACCESS);
    let vertices = vec![0; regions.len() * 3 * 12];
    let elements = [[0, TestGame::FLOAT3]];
    mesh.vertices = game.stream(kind, access, &vertices, 12, &regions, &elements);
    mesh.indices = game.index_stream(&vec![0; regions.len() * 3], &regions);
    let unknown = game.stream(kind, access, &vertices, 12, &regions, &[[0, 1]]);
    let in_order: Vec<_> = (0..SUBMESHES).collect();
    let reversed: Vec<_> = (0..SUBMESHES).rev().collect();
    game.set_streams(
        &mesh,
        &[
            (mesh.vertices, &reversed, &[("POSITION", 0)]),
            (mesh.indices, &reversed, &[]),
            (unknown, &reversed, &[("UNKNOWN", 0)]),
            (mesh.vertices, &in_order, &[("TEXCOORD", 1)]),
        ],
    );
    mesh.draw_state
        .edit(|state| state.submesh_count = SUBMESHES);
    fixture.attach_mesh(root, mesh);
    fixture.run_until_synced();
    let submeshes = &fixture.planned_draw(&mesh).unwrap().geometry().submeshes;
    let sent = submeshes
        .iter()
        .map(|it| (it.first_index, it.stream_offsets.clone()));
    let expected = (0_u32..).zip(&reversed).map(|(index, &region)| {
        let vertex = 3 * u32::from(region);
        (vertex, vec![12 * vertex, 12 * vertex, 36 * index])
    });
    assert!(sent.eq(expected), "{submeshes:?}");
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn environment_map_follows_its_effect() {
    const SHADER: &str = "
        row_major float4x4 g_EnvironmentMapWorldProjectionTransform0;
        float4 main(float4 position : POSITION) : POSITION {
            return mul(g_EnvironmentMapWorldProjectionTransform0, position);
        }";
    let (mut fixture, game, root) = Fixture::new();
    let mesh = fixture.add_mesh(root);
    let effects = mesh.draw_state.get().effects;
    let [effect, other_effect] = [(); 2].map(|()| {
        TestGame::zeroed(|effect: &mut TextureEffect| {
            effect.is_on = 1;
            effect.texture = TestGame::texture();
            effect.filter = 2;
            effect.coordinates = 2;
        })
    });
    mesh.stage.edit(|stage| stage.effect = 0x800);
    let program = TestGame::program(&compile_shader(SHADER, s!("main"), s!("vs_2_0")));
    mesh.pass.edit(|pass| pass.vertex_program = program);
    let projection = &game.engine.shading.environment_projection;
    for (effect, x) in [(effect, 0.25), (effect, 0.125), (other_effect, 0.5)] {
        projection.set(effect, [[x, 0., 0.], [0., 0., -0.5]]);
        effects.edit(|effects| effects.environment_map = effect);
        fixture.run_until(|fixture| fixture.is_planned(&mesh));
        fixture.run_frame();
        let draw = fixture.planned_draw(&mesh).unwrap();
        let state = draw.pipeline_state();
        let values = draw.constant_values(&state.vertex_shader.constants[0]);
        assert_eq!(values[..2], [[x, 0., 0., 0.5], [0., 0., -0.5, 0.5]]);
        let texture = state.textures[0].texture;
        assert_eq!(texture, TestGame::device_texture(effect.get().texture));
    }
    other_effect.edit(|effect| effect.coordinates = 3);
    fixture.run_until(|fixture| !fixture.is_planned(&mesh));
    let reason = Fallback::Mesh(MeshFallback::UnsupportedEnvironmentMap);
    assert_eq!(fixture.fallbacks(), [reason]);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn game_draws_mesh_while_its_texture_transforms_differ() {
    let (mut fixture, game, root) = Fixture::new();
    let mesh = game.mesh_with_file_shader();
    let transform = TestGame::copy(mesh.texture_transform);
    let map = TestGame::copy(mesh.map);
    map.edit(|map| map.transform = transform);
    let texturing = mesh.properties.get().texturing.get();
    texturing.maps.wrapping_add(1).edit(|other| *other = map);
    let stage = mesh.pass.get().stages.wrapping_add(1).get();
    stage.edit(|stage| stage.map_selector = 0x1030_0000);
    let node = fixture.attach_mesh(root, mesh).node;
    fixture.run_until_synced();
    fixture.give_to_us(node);
    for (offset, is_planned) in [(0.5, false), (0., true)] {
        transform.edit(|transform| transform.rows[0][2] = offset);
        assert_eq!(fixture.next_game_subtrees(), [node]);
        assert_eq!(fixture.is_planned(&mesh), is_planned);
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn animated_meshes_are_current_every_frame() {
    const FIRST_SHADER_MAP: u32 = 0x0200_0000;
    let (mut fixture, game, root) = Fixture::new();
    let meshes = [(); 6].map(|()| fixture.add_mesh(root));
    let [
        colored,
        fades_by_controller,
        flipped,
        fades,
        turns_opaque,
        listed,
    ] = meshes;
    let turned = fixture
        .attach_mesh(root, game.mesh_with_file_shader())
        .texture_transform;
    game.animate_property(fades_by_controller.properties.get().material);
    for mesh in meshes {
        mesh.remove_texture_transform();
    }
    let alpha = turns_opaque.properties.get().alpha;
    alpha.edit(|alpha| alpha.flags ^= 1);
    let texturing = listed.properties.get().texturing;
    game.animate_property(texturing);
    texturing.get().maps.set(null_mut());
    listed.map.edit(|map| map.texture = null_mut());
    (listed.stage).edit(|stage| stage.map_selector = FIRST_SHADER_MAP);
    fixture.run_until_synced();
    game.animate_property(flipped.properties.get().texturing);
    let material = colored.properties.get().material;
    let set_red = |red| material.edit(|material| material.diffuse = [red, 0., 0.]);
    let fade = |mesh: TestMesh, alpha: f32| {
        mesh.set_alpha(alpha);
        let test = mesh.properties.get().alpha;
        test.edit(|test| test.reference = (alpha * 255.) as u8);
    };
    set_red(0.1);
    turned.edit(|transform| transform.center = [0.5, 0.25]);
    fade(fades, 0.9);
    fade(turns_opaque, 0.9);
    fixture.run_until_synced();
    fixture.run_frames(Fixture::IDLE_FRAMES);
    let maps = TestGame::leak_array(&[listed.map]);
    let list = TestGame::zeroed(|list: &mut ShaderMaps| {
        list.maps = maps;
        list.count = 1;
    });
    texturing.edit(|texturing| texturing.shader_maps = list);
    let new_texture = TestGame::texture;
    let textures = [new_texture(), new_texture(), null_mut(), new_texture()];
    for (value, texture) in [0.2, 0.3, 0.4, 0.5].into_iter().zip(textures) {
        set_red(value);
        fade(fades_by_controller, value);
        fade(fades, value);
        fade(turns_opaque, if value == 0.3 { 1. } else { value });
        for mesh in [flipped, listed] {
            mesh.map.edit(|map| map.texture = texture);
        }
        turned.edit(|transform| {
            transform.angle = value;
            transform.is_dirty = 1;
        });
        fixture.check_next_frame();
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn draws_nothing_outside_the_view() {
    const SPHERE: [f32; 4] = [0., 0., 0., 1.];
    /// The flags of a shown node that does not count in the bounds of a skin.
    const IGNORED_BY_SKINS: u16 = 0b1100;
    let [ahead, behind] = [Vec3::X * 50., Vec3::X * -50.];
    let (mut fixture, game, root) = Fixture::new();
    let mesh = fixture.add_mesh(root);
    let figure = fixture.add_figure(root, game.mesh());
    let (bones, skinned) = (figure.bones, figure.mesh);
    game.engine.mesh.local_bound.set(mesh.node.cast(), SPHERE);
    let bounds = TestGame::leak_array(&[SPHERE; 3]);
    skinned
        .modifier
        .edit(|modifier| modifier.bone_bounds = bounds);
    for node in [mesh.node, bones[1]] {
        game.move_node(node, ahead);
    }
    for bone in [bones[0], bones[2]] {
        game.move_node(bone, behind);
    }
    fixture.run_until_synced();
    let flags = &game.engine.node.flags;
    flags.set(bones[1], IGNORED_BY_SKINS);
    fixture.run_until(|fixture| !fixture.is_planned(&skinned));
    game.move_node(mesh.node, behind);
    fixture.run_until(|fixture| !fixture.is_planned(&mesh));
    assert_eq!(fixture.extractor.meshes.counts(), [0, 2]);
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn texture_transform_follows_its_method() {
    const FIRST_REGISTER: u32 = 10;
    /// The turn that was recorded in the game.
    const RECORDED_ANGLE: f32 = 4.004_890_4;
    let recorded_turn = (RECORDED_ANGLE, 0., [1.; 2]);
    let recorded_rows = [
        [-0.649_934_7, -0.759_990_04, 0., 1.204_962_4],
        [0.759_990_04, -0.649_934_7, 0., 0.444_972_34],
    ];
    let quarter = (FRAC_PI_2, 0.25, [2., 3.]);
    let turns = [
        (0, quarter, [[0., -3., 0., 1.], [2., 0., 0., 0.25]]),
        (1, recorded_turn, recorded_rows),
        (2, quarter, [[0., -3., 0., 1.], [-2., 0., 0., 0.75]]),
    ];
    let (mut fixture, game, root) = Fixture::new();
    let mesh = fixture.attach_mesh(root, game.mesh_with_file_shader());
    fixture.run_until_synced();
    for (method, (angle, x, scale), expected) in turns {
        mesh.texture_transform.edit(|transform| {
            transform.method = method;
            transform.angle = angle;
            transform.translation = [x, 0.];
            transform.scale = scale;
            transform.center = [0.5; 2];
            transform.is_dirty = 1;
        });
        fixture.run_frame();
        let draw = fixture.planned_draw(&mesh).unwrap();
        let mut constants = draw.pipeline_state().vertex_shader.constants.iter();
        let rows = constants.find(|constant| constant.registers.start == FIRST_REGISTER);
        let rows = draw.constant_values(rows.unwrap());
        assert_eq!(rows.len(), expected.len());
        let mut pairs = rows.as_flattened().iter().zip(expected.as_flattened());
        let are_near = pairs.all(|(value, expected)| (value - expected).abs() < 1e-6);
        assert!(are_near, "method {method}: {rows:?}");
    }
}
