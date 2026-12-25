use super::{DrawEncoder, PlanRenderer, SplitPlan, verifier::Outcome};
use crate::{
    Marker,
    commands::{CommandReader, DeviceState},
    interleaver::{DeviceObjects, Interleaver},
    saved_state::SavedState,
    testing::{Quad, Screenshot, TestDevice, TestScene},
};
use hashbrown::HashSet;
use p101_scene::stream::{CullMode, NodeId, Primitive, TextureStage};
use std::time::Duration;
use windows::core::{Error, IUnknown, Interface};

const FLOOR: Quad = Quad {
    position: [-0.5, 0., 5.],
    half_size: [0.5, 1.],
    ..Quad::FULL_SCREEN
};
const FAR_BLENDED: Quad = Quad {
    position: [0., 0.5, 3.],
    half_size: [1., 0.3],
    color: [0, 0, 255],
    alpha: 0.5,
    is_blended: true,
};
const NEAR_BLENDED: Quad = Quad {
    position: [-0.5, 0.5, 1.],
    half_size: [0.5, 0.1],
    color: [255, 0, 0],
    ..FAR_BLENDED
};

impl TestScene {
    fn game_objects(&self) -> DeviceObjects {
        let mut objects = DeviceObjects::default();
        for texture in &self.textures {
            objects.insert(self.device.share(texture.clone().into()));
        }
        objects
    }
}

struct RendererTest {
    renderer: PlanRenderer,
    scene: TestScene,
    device: TestDevice,
}

impl RendererTest {
    fn new() -> Self {
        let device = TestDevice::new();
        Self {
            renderer: PlanRenderer::new(device.device.clone()),
            scene: TestScene::new(&device.device),
            device,
        }
    }

    fn prepare(&mut self) {
        let objects = self.scene.game_objects();
        let split = self.scene.split_plan();
        let fallbacks = self.renderer.prepare(&split, Duration::MAX, &objects);
        assert!(fallbacks.is_empty(), "{fallbacks:?}");
    }

    fn compare(&mut self, engine: &EngineDraws) -> Outcome {
        self.scene.our_units.clear();
        self.prepare();
        self.play(engine);
        self.renderer.verifier.take_outcome(&self.scene.plan)
    }

    fn screenshot(&mut self, engine: &EngineDraws) -> Screenshot {
        self.device.clear();
        self.play(engine);
        self.device.take_screenshot()
    }

    fn play(&mut self, engine: &EngineDraws) {
        let device = &self.device.device;
        let read_state = || SavedState::read::<Error>(device).unwrap();
        let before = read_state();
        let mut interleaver = Interleaver::new(device.clone(), before.state);
        for object in &engine.objects {
            interleaver.objects.insert(device.share(object.clone()));
        }
        let draws = engine.draws.iter();
        let parts = draws.map(|(marker, calls)| (Some(*marker), CommandReader(calls)));
        let split = self.scene.split_plan();
        unsafe { device.BeginScene() }.unwrap();
        self.renderer
            .play(&split, parts, Some(split.plan), &[], &mut interleaver);
        unsafe { device.EndScene() }.unwrap();
        assert_eq!(interleaver.finish(&read_state().state), 0);
    }
}

#[derive(Default)]
struct EngineDraws {
    draws: Vec<(Marker, Vec<u8>)>,
    objects: Vec<IUnknown>,
}

impl EngineDraws {
    fn new(scene: &TestScene, units: impl IntoIterator<Item = NodeId>) -> Self {
        let split = SplitPlan {
            plan: &scene.plan,
            our_units: &units.into_iter().collect(),
        };
        let mut renderer = PlanRenderer::new(scene.device.clone());
        renderer.prepare(&split, Duration::ZERO, &scene.game_objects());
        let mut encoder = DrawEncoder::new();
        let mut objects = Vec::new();
        let draws = split.our_draws().map(|draw| {
            let (state, gpu_mesh) = renderer.resources.find(&draw).unwrap();
            state.bind(&draw, &mut encoder);
            state.bind_constants(&draw, &mut encoder);
            gpu_mesh.draw(state, draw.skin_matrices(), &mut encoder);
            let marker = Marker::GameDraw {
                id: Some(draw.id),
                depth: draw.depth,
            };
            let calls = encoder.take_calls();
            let mut state = DeviceState::zeroed();
            CommandReader(&calls).for_each(|command| _ = state.apply(&command));
            for object in state.draw_state.bound_objects() {
                let object = object.raw();
                objects.extend(unsafe { IUnknown::from_raw_borrowed(&object) }.cloned());
            }
            (marker, calls)
        });
        Self {
            draws: draws.collect(),
            objects,
        }
    }
}

#[test]
fn any_split_gives_the_same_frame() {
    let mut test = RendererTest::new();
    let meshes = [
        test.scene.add_quad(FLOOR),
        test.scene.add_figure(),
        test.scene.add_quad(FAR_BLENDED),
        test.scene.add_quad(NEAR_BLENDED),
    ];
    let mut draw_split = |mask: usize| {
        let choose = |mask: usize| {
            let meshes = meshes.iter().enumerate();
            let chosen = meshes.filter(|(index, _)| mask >> index & 1 == 1);
            chosen.map(|(_, mesh)| *mesh).collect::<HashSet<_>>()
        };
        let engine = EngineDraws::new(&test.scene, choose(!mask));
        test.scene.our_units = choose(mask);
        test.prepare();
        test.screenshot(&engine)
    };
    let engine_only = draw_split(0);
    for (x, y, color) in [
        (16, 48, [0, 255, 0]),
        (8, 16, [191, 0, 64]),
        (48, 16, [0, 128, 127]),
    ] {
        assert_eq!(engine_only.color(x, y), color, "at {x}, {y}");
    }
    for mask in 1..1 << meshes.len() {
        assert!(draw_split(mask) == engine_only, "ours {mask:04b}");
    }
}

/// Edits the blended quad or the figure, which are one unit, after the engine has drawn them.
type SceneEdit = fn(&mut TestScene, NodeId, NodeId);

const HARMLESS_EDITS: &[SceneEdit] = &[
    |scene, blended, _| scene.shift(blended, 0.05),
    |scene, _, figure| scene.shift(figure, 0.05),
];
const FAULTY_EDITS: &[SceneEdit] = &[
    |scene, blended, _| scene.shift(blended, 0.2),
    |scene, _, figure| scene.shift(figure, 0.2),
    |scene, _, figure| scene.draw_mut(figure).id.unit = figure,
    |scene, blended, _| scene.draw_mut(blended).depth = Some(2.8),
    |scene, blended, _| scene.draw_mut(blended).inputs.material.alpha = 0.52,
    |scene, blended, _| {
        scene.edit_geometry(blended, |geometry| {
            geometry.submeshes = [&geometry.submeshes[..]; 2].concat();
        });
    },
    |scene, blended, _| {
        scene.edit_pipeline_state(blended, |state| {
            state.render_state.culling = CullMode::Clockwise;
        });
    },
    |scene, blended, _| {
        scene.edit_pipeline_state(blended, |state| {
            state.textures = vec![TextureStage::empty(0)]
        });
    },
];

#[test]
fn verifies_only_units_that_look_the_same() {
    /// We draw the submeshes of a list in one call, but those of a strip one by one, as the engine does.
    const SEPARATE_CALLS: Primitive = Primitive::TriangleStrip;
    for (edits, is_equal) in [(HARMLESS_EDITS, true), (FAULTY_EDITS, false)] {
        for (index, edit) in edits.iter().enumerate() {
            let mut test = RendererTest::new();
            let scene = &mut test.scene;
            let opaque = scene.add_quad(FLOOR);
            let blended = scene.add_quad(FAR_BLENDED);
            let figure = scene.add_figure();
            scene.draw_mut(figure).id.unit = blended;
            scene.edit_geometry(figure, |geometry| geometry.primitive = SEPARATE_CALLS);
            let engine = EngineDraws::new(scene, [opaque, blended]);
            edit(scene, blended, figure);
            let verified = test.compare(&engine).verified_units;
            assert!(verified.contains(&opaque));
            assert_eq!(verified.contains(&blended), is_equal, "edit {index}");
        }
    }
}
