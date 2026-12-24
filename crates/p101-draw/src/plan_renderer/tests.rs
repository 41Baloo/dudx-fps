pub mod scene;

use super::{
    DrawEncoder, DrawFallback, PlanRenderer, SplitPlan,
    draw_resources::{primitive_type, quad_buffers::QuadBuffers},
    verifier::{Mismatch, Outcome, Verifier},
};
use crate::{
    Marker,
    commands::{CommandReader, DeviceState, DrawPrimitive, Encode},
    interleaver::{DeviceObjects, Interleaver},
    saved_state::SavedState,
    testing::{Screenshot, TestDevice},
};
use DrawFallback::*;
use hashbrown::{HashMap, HashSet};
use p101_mirror::plan::{Fallback, FallbackReasons};
use p101_scene::{
    stream::{CullMode, NodeId, Primitive, TextureStage},
    world_split::OwnershipChange,
};
use scene::{Color, Quad, TestScene};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};
use windows::core::{Error, IUnknown, Interface};

const RED: Color = [255, 0, 0];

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
    color: RED,
    ..FAR_BLENDED
};

impl TestScene {
    /// Returns the textures as the game's objects.
    pub(crate) fn game_objects(&self) -> DeviceObjects {
        let mut objects = DeviceObjects::default();
        for texture in &self.textures {
            objects.insert(self.device.share(texture.clone().into()));
        }
        objects
    }
}

/// A renderer and a scene for it to draw.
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

    /// Prepares a frame after the game has used every texture.
    fn prepare(&mut self, creation_budget: Duration) -> HashMap<NodeId, DrawFallback> {
        let objects = self.scene.game_objects();
        let split = self.scene.split_plan();
        self.renderer.prepare(&split, creation_budget, &objects)
    }

    /// Creates what the draws lack until the clock was read this often. Returns the units that
    /// still lack something.
    fn create_missing(
        &mut self,
        clock_reads: usize,
        objects: &DeviceObjects,
    ) -> HashMap<NodeId, DrawFallback> {
        let split = self.scene.split_plan();
        let pending_draws = self.renderer.find_pending_draws(&split);
        let reads_left = Cell::new(clock_reads);
        let has_time = || reads_left.replace(reads_left.get().saturating_sub(1)) > 0;
        let resources = &mut self.renderer.resources;
        resources.create_missing(&pending_draws, objects, has_time);
        self.renderer.find_fallbacks(&pending_draws)
    }

    /// Lets the renderer sweep with the next frame.
    fn make_sweep_due(&mut self) {
        self.renderer.last_sweep -= 2 * PlanRenderer::SWEEP_INTERVAL;
    }

    /// Draws a frame, and returns the units that we could not draw and the ownership changes.
    fn draw_frame(
        &mut self,
        creation_budget: Duration,
        engine: &EngineDraws,
    ) -> (HashMap<NodeId, DrawFallback>, Vec<OwnershipChange>) {
        let fallbacks = self.prepare(creation_budget);
        self.play(engine);
        let split = self.scene.split_plan();
        let changes = self.renderer.take_ownership_changes(&split, &fallbacks);
        (fallbacks, changes)
    }

    /// Compares every unit with the draws of the engine.
    fn compare(&mut self, engine: &EngineDraws) -> Outcome {
        self.scene.our_units.clear();
        self.prepare(Duration::MAX);
        self.play(engine);
        self.renderer.verifier.take_outcome(&self.scene.plan)
    }

    fn screenshot(&mut self, engine: &EngineDraws) -> Screenshot {
        self.device.clear();
        self.play(engine);
        self.device.take_screenshot()
    }

    /// Plays the draws of the engine with ours among them.
    fn play(&mut self, engine: &EngineDraws) {
        let device = &self.device.device;
        let before = SavedState::read::<Error>(device).unwrap();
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
        assert_eq!(interleaver.finish(&TestDevice::read_state(device)), 0);
    }
}

#[test]
fn creation_for_the_game_ends_with_its_time() {
    let mut test = RendererTest::new();
    let quads = [FLOOR, FAR_BLENDED, NEAR_BLENDED].map(|quad| test.scene.add_quad(quad));
    for particles in &quads[1..] {
        test.scene.turn_into_particles(*particles, 0.1, 1);
    }
    let objects = test.scene.game_objects();
    let assert_waiting = |test: &mut RendererTest, clock_reads, waiting: &[NodeId]| {
        let expected = waiting.iter().map(|unit| (*unit, NotCreatedYet));
        let fallbacks = test.create_missing(clock_reads, &objects);
        assert_eq!(fallbacks, expected.collect());
    };
    assert_waiting(&mut test, 0, &quads);
    assert_waiting(&mut test, 1, &quads);
    assert_waiting(&mut test, 1, &quads[1..]);
    assert_waiting(&mut test, 1, &quads[2..]);
    assert_waiting(&mut test, 1, &[]);
    assert_waiting(&mut test, 0, &[]);
}

#[test]
fn sweep_keeps_only_what_the_scene_has() {
    type SceneEdit = fn(&mut TestScene, NodeId);
    let edits: [(SceneEdit, _); 4] = [
        (|scene, mesh| scene.edit_geometry(mesh, |_| ()), None),
        (
            |scene, mesh| scene.plan.resources.geometries.set(mesh.index(), None),
            None,
        ),
        (
            |scene, mesh| scene.edit_pipeline_state(mesh, |_| ()),
            Some(MissingTexture),
        ),
        (
            |scene, mesh| {
                let states = &mut scene.plan.resources.pipeline_states;
                states.set(mesh.index(), None);
            },
            Some(MissingTexture),
        ),
    ];
    let mut test = RendererTest::new();
    let [_other, mesh] = [FLOOR, NEAR_BLENDED].map(|quad| test.scene.add_quad(quad));
    for (edit, fallback) in edits {
        assert_eq!(test.prepare(Duration::MAX), HashMap::new());
        let scene = test.scene.clone();
        edit(&mut test.scene, mesh);
        test.scene.plan.lists.draws.clear();
        test.make_sweep_due();
        test.prepare(Duration::ZERO);
        test.scene = scene;
        for (clock_reads, expected) in [Some(NotCreatedYet), fallback].into_iter().enumerate() {
            let fallbacks = test.create_missing(clock_reads, &DeviceObjects::default());
            let expected = expected.map(|fallback| (mesh, fallback));
            assert_eq!(fallbacks, expected.into_iter().collect());
        }
    }
}

#[test]
fn uploads_again_after_new_version_or_epoch() {
    let mut test = RendererTest::new();
    let floor = test.scene.add_quad(FLOOR);
    let assert_uploads = |test: &mut RendererTest| {
        let budgets = [Duration::ZERO, Duration::MAX, Duration::ZERO];
        let fallbacks = budgets.map(|budget| test.prepare(budget));
        let missing = HashMap::from([(floor, NotCreatedYet)]);
        assert_eq!(fallbacks, [missing, HashMap::new(), HashMap::new()]);
    };
    assert_uploads(&mut test);
    test.scene.edit_geometry(floor, |_| ());
    assert_uploads(&mut test);
    test.scene.plan.epoch.number += 1;
    assert_uploads(&mut test);
}

/// The draws of the engine in a frame.
#[derive(Default)]
struct EngineDraws {
    draws: Vec<(Marker, Vec<u8>)>,
    /// The objects that the calls name.
    objects: Vec<IUnknown>,
}

impl EngineDraws {
    /// Encodes the draws of these units, with objects of their own on the device.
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
        test.prepare(Duration::ZERO);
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

#[test]
fn particles_replace_the_engine_draws() {
    let mut test = RendererTest::new();
    let squares = [(FLOOR, 0.4), (FAR_BLENDED, 0.6), (NEAR_BLENDED, 0.2)];
    let quads = squares.map(|(quad, size)| {
        let half_size = [size; 2];
        test.scene.add_quad(Quad { half_size, ..quad })
    });
    let engine = EngineDraws::new(&test.scene, quads);
    for quad in quads {
        test.scene.turn_into_particles(quad, 0.1, 1);
    }
    test.scene.our_units.extend(quads);
    test.prepare(Duration::ZERO);
    for (quad, (_, size)) in quads.into_iter().zip(squares) {
        test.scene.set_particles(quad, size, 1);
    }
    assert_eq!(test.compare(&engine).verified_units.len(), quads.len());
    let engine_only = test.screenshot(&engine);
    assert_eq!(engine_only.color(16, 41), RED);
    test.scene.our_units.extend(quads);
    test.prepare(Duration::ZERO);
    assert!(test.screenshot(&EngineDraws::default()) == engine_only);
}

#[test]
fn finds_mismatches_and_allows_small_differences() {
    type SceneEdit = fn(&mut TestScene, NodeId, NodeId);
    let find_mismatch = |edit: SceneEdit| {
        let mut test = RendererTest::new();
        let scene = &mut test.scene;
        let opaque = scene.add_quad(FLOOR);
        let blended = scene.add_quad(FAR_BLENDED);
        let figure = scene.add_figure();
        let stages = scene.pipeline_state(opaque).textures.clone();
        scene.edit_pipeline_state(blended, |state| state.textures = stages);
        scene.edit_geometry(figure, |geometry| {
            geometry.primitive = Primitive::TriangleStrip;
        });
        scene.draw_mut(figure).id.unit = blended;
        let engine = EngineDraws::new(scene, [opaque, blended]);

        edit(scene, blended, figure);
        let mut outcome = test.compare(&engine);
        assert_eq!(outcome.verified_units.len() + outcome.mismatches.len(), 2);
        outcome.mismatches.pop()
    };
    let harmless: [SceneEdit; 4] = [
        |_, _, _| (),
        |scene, blended, _| {
            scene.edit_pipeline_state(blended, |state| {
                state.textures.push(TextureStage::empty(1));
            });
        },
        |scene, blended, _| scene.shift(blended, 0.05),
        |scene, _, figure| scene.shift(figure, 0.05),
    ];
    for edit in harmless {
        assert_eq!(find_mismatch(edit), None);
    }
    macro_rules! assert_finds {
        ($mismatch:pat, $change:expr) => {
            let found = find_mismatch($change);
            assert!(matches!(found, Some($mismatch)), "{found:?}");
        };
    }
    assert_finds!(Mismatch::Unplanned, |scene, _, figure| {
        scene.draw_mut(figure).id.unit = figure;
    });
    assert_finds!(
        Mismatch::CallCount { engine: 1, ours: 2 },
        |scene, blended, _| {
            scene.edit_geometry(blended, |geometry| {
                let submesh = geometry.submeshes[0].clone();
                geometry.submeshes.push(submesh);
            });
        }
    );
    assert_finds!(Mismatch::RenderState { .. }, |scene, blended, _| {
        scene.edit_pipeline_state(blended, |state| {
            state.render_state.culling = CullMode::Clockwise
        });
    });
    assert_finds!(Mismatch::Texture { .. }, |scene, blended, _| {
        scene.edit_pipeline_state(blended, |state| {
            state.textures = vec![TextureStage::empty(0)];
        });
    });
    assert_finds!(Mismatch::Depth { .. }, |scene, blended, _| {
        scene.draw_mut(blended).depth = Some(FAR_BLENDED.position[2] - 0.2);
    });
    assert_finds!(Mismatch::Depth { .. }, |scene, blended, _| {
        scene.draw_mut(blended).depth = Some(f32::INFINITY);
    });
    assert_finds!(Mismatch::Depth { engine: None, .. }, |scene, _, figure| {
        scene.draw_mut(figure).depth = Some(4.);
    });
    assert_finds!(Mismatch::Constant { .. }, |scene, blended, _| {
        scene.draw_mut(blended).inputs.material.alpha = 0.52;
    });
    assert_finds!(Mismatch::Constant { .. }, |scene, blended, _| {
        scene.draw_mut(blended).inputs.material.alpha = f32::INFINITY;
    });
    assert_finds!(Mismatch::Constant { .. }, |scene, blended, _| scene
        .shift(blended, 0.2));
    assert_finds!(Mismatch::Bones { .. }, |scene, _, figure| scene
        .shift(figure, 0.2));
}

#[test]
fn failed_units_make_room_and_are_compared_again() {
    let mut test = RendererTest::new();
    let units = [FLOOR; Verifier::MAX_UNITS + 1].map(|quad| test.scene.add_quad(quad));
    let [undrawn, wrong @ .., right] = &units;
    let engine = EngineDraws::new(&test.scene, units.into_iter().filter(|it| it != undrawn));
    let mut compare_shifted = |distance| {
        for unit in wrong {
            test.scene.shift(*unit, distance);
        }
        test.make_sweep_due();
        [(); 2].map(|()| {
            let outcome = test.compare(&engine);
            test.renderer.last_sweep = Instant::now();
            (outcome.mismatches.len(), outcome.verified_units)
        })
    };
    let [first, second] = compare_shifted(0.2);
    assert_eq!(first, (wrong.len(), vec![]));
    assert_eq!(second, (0, vec![*right]));
    let verified = compare_shifted(-0.2).map(|(_, verified)| verified.len());
    assert_eq!(verified, [wrong.len(), 1]);
}

/// Makes a draw of the mesh impossible.
fn break_geometry(scene: &mut TestScene, mesh: NodeId) {
    scene.edit_geometry(mesh, |geometry| geometry.submeshes[0].vertex_count = 3);
}

#[test]
fn our_particles_get_room_first() {
    let mut test = RendererTest::new();
    let [theirs, ours] = [FLOOR; 2].map(|quad| test.scene.add_quad(quad));
    test.scene
        .turn_into_particles(theirs, 0.1, QuadBuffers::MAX_QUADS);
    test.scene.turn_into_particles(ours, 0.1, 1);
    test.scene.our_units.insert(ours);
    let expected = HashMap::from([(theirs, TooManyQuads)]);
    assert_eq!(test.prepare(Duration::MAX), expected);
}

#[test]
fn verifies_meshes_before_their_unit_and_only_together() {
    let mut test = RendererTest::new();
    let [unit, mesh] = [FLOOR, NEAR_BLENDED].map(|quad| test.scene.add_quad(quad));
    test.scene.draw_mut(mesh).id.unit = unit;
    let mut engine = EngineDraws::new(&test.scene, [unit]);
    let (_, changes) = test.draw_frame(Duration::MAX, &engine);
    let expected = [
        OwnershipChange::MeshVerified(mesh),
        OwnershipChange::UnitVerified(unit),
    ];
    assert_eq!(changes, expected);

    let unindexed = DrawPrimitive {
        primitive_type: primitive_type(Primitive::TriangleList),
        start_vertex: 0,
        primitive_count: 1,
    };
    unindexed.write(&[], &mut engine.draws[0].1);
    test.make_sweep_due();
    assert_eq!(test.draw_frame(Duration::MAX, &engine).1, []);

    test.make_sweep_due();
    break_geometry(&mut test.scene, mesh);
    let outcome = test.compare(&engine);
    assert!(outcome.verified_units.is_empty() && outcome.mismatches.is_empty());
}

#[test]
fn ownership_changes_repeat_until_applied() {
    let mut test = RendererTest::new();
    let quads = [FLOOR, FAR_BLENDED, NEAR_BLENDED].map(|quad| test.scene.add_quad(quad));
    let [_, far, near] = quads;
    let verified = quads.map(OwnershipChange::UnitVerified);
    let engine = EngineDraws::new(&test.scene, quads);
    for count in [2, 3, 3] {
        test.scene.plan.lists.partly_visible = quads[count..].iter().copied().collect();
        test.make_sweep_due();
        let (fallbacks, mut changes) = test.draw_frame(Duration::MAX, &engine);
        assert_eq!(fallbacks, HashMap::new());
        changes.sort_by_key(|change| verified.iter().position(|it| it == change));
        assert_eq!(changes, verified[..count]);
    }

    test.scene.our_units.extend(quads);
    let engine = EngineDraws::default();
    let nothing = (HashMap::new(), vec![]);
    assert_eq!(test.draw_frame(Duration::ZERO, &engine), nothing);
    break_geometry(&mut test.scene, far);
    let lists = &mut test.scene.plan.lists;
    lists.draws.retain(|draw| draw.mesh != near);
    lists.fallbacks.push(Fallback {
        node: near,
        reasons: FallbackReasons::EXCLUDED,
    });
    let returned = [far, near].map(OwnershipChange::Returned);
    for (is_sweep_due, expected) in [(true, 2), (false, 1), (true, 2)] {
        test.renderer.last_sweep = Instant::now();
        if is_sweep_due {
            test.make_sweep_due();
        }
        let (fallbacks, changes) = test.draw_frame(Duration::ZERO, &engine);
        assert_eq!(fallbacks, HashMap::from([(far, OutOfBounds)]));
        assert_eq!(changes, returned[..expected]);
    }
}
