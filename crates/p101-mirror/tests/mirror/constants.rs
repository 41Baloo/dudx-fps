use crate::{
    fallback_reasons,
    test_scene::{QUARTER_TURN, TestScene, TestShader, translated_x},
};
use p101_mirror::plan::FallbackReasons;
use p101_scene::stream::*;

const LIGHT_LIST: LightListId = LightListId::new(2, 1);

fn light(kind: LightKind, dimmer: f32, color: [f32; 3], position_or_direction: [f32; 3]) -> Light {
    let (position, direction, attenuation) = match kind {
        LightKind::Directional => ([0.; 3], position_or_direction, [0.; 3]),
        _ => (position_or_direction, [0.; 3], [1., 0., 0.]),
    };
    Light {
        kind,
        dimmer,
        ambient: match kind {
            LightKind::Ambient => color.into(),
            _ => Color::default(),
        },
        diffuse: color.into(),
        specular: color.into(),
        position,
        direction,
        attenuation,
    }
}

struct ConstantFixture {
    scene: TestScene,
    mesh: NodeId,
    vertex_shader: BlobId,
    inputs: MeshInputs,
}

impl ConstantFixture {
    fn new(constants: &[(&str, u32)]) -> Self {
        let mut scene = TestScene::new();
        let mesh = scene.add_mesh(scene.world, 100.);
        let vertex_shader = scene.add_blob(TestShader::vertex(constants));
        scene.frustum.near = 15.;
        scene.frustum.far = 24500.;
        let mut fixture = Self {
            scene,
            mesh,
            vertex_shader,
            inputs: MeshInputs {
                mesh,
                lights: LIGHT_LIST,
                material: Material::default(),
                texture_transform: None,
                environment_projection: None,
            },
        };
        fixture.send_state(|_| {});
        fixture
    }

    fn send_state<'a>(&mut self, change: impl FnOnce(&mut MeshPipelineState<'a>)) {
        let vertex_shader = self.vertex_shader;
        self.scene.send_state(self.mesh, |state| {
            state.vertex_shader = vertex_shader;
            change(state);
        });
    }

    fn send_inputs(&mut self, change: impl FnOnce(&mut MeshInputs)) {
        change(&mut self.inputs);
        self.scene.send(self.inputs);
    }

    fn set_lights(&mut self, lights: &[Light]) {
        let list = LIGHT_LIST;
        self.scene.send(LightList { list, lights });
        self.send_inputs(|_| {});
    }

    fn constant_values(&mut self) -> Vec<[f32; 4]> {
        let plan = self.scene.plan();
        let draw = plan.draw(0).unwrap();
        let constants = &draw.pipeline_state().vertex_shader.constants;
        let values = constants.iter().flat_map(|it| draw.constant_values(it));
        values.collect()
    }

    fn fallback_reasons(&mut self) -> FallbackReasons {
        fallback_reasons(&self.scene.plan(), self.mesh)
    }
}

#[test]
fn matches_recorded_game_constants() {
    let sun = |dimmer, bytes: [u8; 3], direction| {
        let color = bytes.map(|byte| f32::from(byte) * (1. / 255.));
        light(LightKind::Directional, dimmer, color, direction)
    };
    let lights = [
        sun(0.8, [243, 233, 226], [-0.09175129, 0.91060585, -0.40296245]),
        sun(0.3, [248, 229, 216], [0.15609103, -0.9869384, 0.039850146]),
        sun(0.8, [229, 231, 171], [-0.8393376, -0.1695377, -0.51649725]),
    ];
    let expected = [
        ("g_FogNearFar", [6136.25, 24500., 0., 0.]),
        ("g_FogDensity", [1. / 18363.75; 4]),
        ("g_FogColor", [0.61960787, 0.5764706, 0.79607844, 0.]),
        ("g_AmbientLight", [0., 0., 0., 1.]),
        ("g_DirAmbient0", [0., 0., 0., 1.]),
        ("g_DirDiffuse0", [0.762353, 0.73098046, 0.70901966, 1.]),
        ("g_DirSpecular0", [0.762353, 0.73098046, 0.70901966, 1.]),
        (
            "g_DirWorldDirection0",
            [-0.09175129, 0.91060585, -0.40296245, 1.],
        ),
        ("g_DirDiffuse", [0.29176474, 0.2694118, 0.25411767, 1.]),
        ("g_DirDiffuse2", [0.7184314, 0.72470593, 0.5364706, 1.]),
        ("g_DirSpecular3", [0., 0., 0., 1.]),
        ("g_DirWorldDirection3", [1., 0., 0., 1.]),
    ];
    let mut fixture = ConstantFixture::new(&expected.map(|(name, _)| (name, 1)));
    fixture.send_state(|state| {
        state.render_state.fog.depth = 0.75;
        state.render_state.fog.color = [0.61960787, 0.5764706, 0.79607844].into();
    });
    assert_eq!(fixture.fallback_reasons(), FallbackReasons::MISSING_LIGHTS);
    fixture.set_lights(&lights);
    assert_eq!(fixture.constant_values(), expected.map(|(_, value)| value));
}

#[test]
fn file_shaders_skip_ambient_lights() {
    let sun = Light {
        ambient: [0.5; 3].into(),
        specular: [0.25; 3].into(),
        ..light(LightKind::Directional, 0.5, [1.; 3], [0., 1., 0.])
    };
    let lamp = light(LightKind::Point, 1., [0.5; 3], [100., 0., 30.]);
    let ambient = light(LightKind::Ambient, 0.5, [1.; 3], [0.; 3]);
    let quarter_turn = Transform {
        rotation: QUARTER_TURN,
        ..translated_x(100.)
    };
    let expected = [
        ("LightPos0", [0., -1048576., 0., 1.]),
        ("LightDir0", [1., 0., 0., 1.]),
        ("LightDiff0", [0.5, 0.5, 0.5, 1.]),
        ("LightAtten0", [1., 0., 0., 0.]),
        ("LightPos1", [100., 0., 30., 1.]),
        ("LightDir1", [0., 0., -1., 1.]),
        ("LightAtten1", [1., 0., 0., 0.]),
        ("LightPos2", [0., 0., 0., 1.]),
        ("LightDir2", [1., 0., 0., 1.]),
        ("g_DirAmbient0", [0.25, 0.25, 0.25, 1.]),
        ("g_DirSpecular0", [0.125, 0.125, 0.125, 1.]),
        ("g_AmbientLight", [1.; 4]),
    ];
    let mut fixture = ConstantFixture::new(&expected.map(|(name, _)| (name, 1)));
    fixture
        .scene
        .set_local_transform(fixture.mesh, quarter_turn);
    fixture.set_lights(&[ambient, sun, ambient, lamp]);
    assert_eq!(fixture.constant_values(), expected.map(|(_, value)| value));
}

#[test]
fn released_lights_are_missing() {
    let mut fixture = ConstantFixture::new(&[("g_AmbientLight", 1)]);
    fixture.set_lights(&[]);
    assert_eq!(fixture.constant_values(), [[0., 0., 0., 1.]]);
    fixture.scene.send(LightListReleased { list: LIGHT_LIST });
    assert_eq!(fixture.fallback_reasons(), FallbackReasons::MISSING_LIGHTS);
}

#[test]
fn environment_map_matches_recorded_game_values() {
    let names = [
        ("g_EnvironmentMapWorldProjectionTransform0", 4),
        ("g_BumpMatrix", 1),
    ];
    let mut fixture = ConstantFixture::new(&names);
    let (u, v) = ([0.377_703_13, 0.327_628_37, 0.], [0., 0., -0.5]);
    fixture.send_inputs(|it| it.environment_projection = Some(TextureTransform { u, v }));
    let expected = [
        [0.377_703_13, 0.327_628_37, 0., 0.5],
        [0., 0., -0.5, 0.5],
        [0.; 4],
        [0., 0., 0., 1.],
        [1., 0., 0., 1.],
    ];
    assert_eq!(fixture.constant_values(), expected);
    fixture.send_inputs(|it| it.environment_projection = None);
    let missing = FallbackReasons::MISSING_ENVIRONMENT;
    assert_eq!(fixture.fallback_reasons(), missing);
}

#[test]
fn excluded_mesh_loses_its_geometry() {
    let mut fixture = ConstantFixture::new(&[]);
    assert_eq!(fixture.fallback_reasons(), FallbackReasons::empty());
    let mesh = fixture.mesh;
    fixture.scene.send(MeshDrawnByGame { mesh });
    fixture.send_state(|_| {});
    assert_eq!(fixture.fallback_reasons(), FallbackReasons::EXCLUDED);
}
