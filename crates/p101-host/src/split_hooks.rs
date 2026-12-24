//! The hooks that split the world of a frame between the engine and our draw thread. The first one is around the
//! others, and they run in this order:
//!
//! 1. `DrawView`: the scene is read, before the world's view draws.
//! 2. `CullView` of the world's root: the extraction says which units are ours, and the engine gets only the game
//!    subtrees. The sky is culled, drawn and finished before that.
//! 3. `DrawMesh`: a marker goes in among the engine's Direct3D calls before each of its meshes. Our draw thread plays
//!    those calls, and the markers tell it where our meshes come in.
//! 4. `FinishAccumulator`: the engine draws its blended meshes, each through `DrawMesh` with a marker, and a last
//!    marker lets the rest of ours follow, before the view draws its fog.

use crate::frame_log::FrameLog;
use p101_draw::{DrawThread, Marker};
use p101_engine::{
    Engine,
    abi::{
        Accumulator, Camera, Culler, Mesh, Node, Renderer, View, ViewCull, ViewDraw, VisibleArray,
    },
};
use p101_hooks::{Decision, Feature, Game, HookError, HookSet, Live, Scope, hook_site};
use p101_scene::{
    extract::{SceneExtraction, WorldViewCall},
    world_split::WorldFallback,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    sync::Once,
};

/// The hooks of the split. They stay open after a shutdown until the engine has drawn its part of a split
/// view, because the draw thread still draws the other part.
static FEATURE: Feature = Feature::new("world split").open_while(SplitHooks::is_split);

thread_local! {
    /// How far the engine has drawn the world's view. `None` if its draws do not concern us: outside of that
    /// view, in another view within it, after the last marker, or if the engine draws the whole world.
    static VIEW: Cell<Option<ViewState>> = const { Cell::new(None) };
    static LOGGED_FALLBACKS: RefCell<HashSet<WorldFallback>> = RefCell::default();
}

hook_site!(
    DrawView(view: *mut View, camera: *mut *mut Camera, scene: *mut *mut Node) -> u8,
    game before SplitHooks::before_draw_view,
    through SplitHooks::draw_view,
);
hook_site!(
    CullView(culler: *mut Culler, camera: *mut Camera, root: *mut Node, visible: *mut VisibleArray),
    game before SplitHooks::before_cull,
    through SplitHooks::cull,
);
hook_site!(
    DrawMesh(renderer: *mut Renderer, mesh: *mut Mesh),
    game before SplitHooks::before_draw_mesh,
);
hook_site!(
    FinishAccumulator(accumulator: *mut Accumulator),
    game before SplitHooks::before_finish,
    after SplitHooks::after_finish,
);

#[derive(Clone, Copy)]
enum ViewState {
    /// The world's root is not culled yet, but the sky may be drawn already.
    BeforeCull(WorldViewCall),
    /// The world is split. The engine culls the game subtrees and draws their opaque meshes.
    DrawingOpaque,
    /// The accumulator draws the blended ones.
    DrawingBlended(*mut Accumulator),
}

pub struct SplitHooks;

impl SplitHooks {
    /// Adds the hooks of the split, the cull last, because the split begins there and needs the others.
    pub fn add_hooks(engine: Live<Engine>, hooks: &mut HookSet) -> Result<(), HookError> {
        let mut hooks = hooks.for_feature(engine, &FEATURE);
        hooks.add(|e| &e.renderer.draw_mesh, DrawMesh::site())?;
        hooks.add(|e| &e.accumulator.finish, FinishAccumulator::site())?;
        hooks.add(|e| &e.view.draw, DrawView::site())?;
        hooks.add(|e| &e.view.cull, CullView::site())
    }

    fn before_draw_view(
        game: Game<'_>,
        view: *mut View,
        camera: *mut *mut Camera,
        scene: *mut *mut Node,
    ) -> Decision<Option<WorldViewCall>, u8> {
        let call = WorldViewCall::new(game, view, camera, scene).unwrap_or_else(|error| {
            static LOGGED: Once = Once::new();
            LOGGED.call_once(|| {
                tracing::warn!("world left to the game: its view cannot be read: {error}");
            });
            None
        });
        Decision::Forward(call)
    }

    /// Reads the scene if this is the world's view, then runs the game's drawing. After it, a split that the
    /// engine has not finished gets its last marker.
    ///
    /// # Safety
    /// Only `DrawView` may call this, with the game's own arguments.
    unsafe fn draw_view(
        call: Option<WorldViewCall>,
        original: ViewDraw,
        view: *mut View,
        camera: *mut *mut Camera,
        scene: *mut *mut Node,
    ) -> u8 {
        let _scope = Scope::enter(&VIEW, None);
        if let Some(call) = call {
            unsafe { Self::read_scene(call) };
            FEATURE.try_with_game(|game| {
                DrawThread::begin_view(game);
                VIEW.set(Some(ViewState::BeforeCull(call)));
            });
        }
        let result = unsafe { original(view, camera, scene) };
        FEATURE.try_with_game(|game| match VIEW.get() {
            None => {}
            Some(ViewState::BeforeCull(_)) => Self::log_fallback(WorldFallback::CullNotSeen),
            Some(_) => DrawThread::insert_marker(game, Marker::BlendedEnd),
        });
        result
    }

    /// Lets the engine complete the simulations of the particles in view, then reads the scene. Each step of ours is
    /// guarded by itself, because an exception of the game may leave through `complete`.
    ///
    /// # Safety
    /// `call` must be the draw that the game makes now on this thread. Never call this inside a panic barrier.
    unsafe fn read_scene(call: WorldViewCall) {
        FEATURE.try_with_game(|game| SceneExtraction::begin_particle_search(game, call));
        let next_simulation = SceneExtraction::next_simulation;
        while let Some(simulation) = FEATURE.try_with_game(next_simulation).flatten() {
            unsafe { simulation.complete() };
        }
        FEATURE.try_with_game(|game| SceneExtraction::update(game, call));
    }

    /// Hands the call that draws the world to [`Self::cull`] if the engine culls the world's root.
    fn before_cull(
        _: Game<'_>,
        _: *mut Culler,
        _: *mut Camera,
        root: *mut Node,
        _: *mut VisibleArray,
    ) -> Decision<Option<WorldViewCall>, ()> {
        Decision::Forward(match VIEW.get() {
            Some(ViewState::BeforeCull(call)) if call.root == root => Some(call),
            _ => None,
        })
    }

    /// Runs the game's cull. At the world's root it splits the world first, and culls only the game subtrees
    /// unless that fails.
    ///
    /// # Safety
    /// Only `CullView` may call this, with the game's own arguments.
    unsafe fn cull(
        call: Option<WorldViewCall>,
        original: ViewCull,
        culler: *mut Culler,
        camera: *mut Camera,
        root: *mut Node,
        visible: *mut VisibleArray,
    ) {
        let split = |call: WorldViewCall| {
            FEATURE.try_with_game(|game| match Self::split_world(game, call.camera) {
                Ok(game_subtrees) => {
                    VIEW.set(Some(ViewState::DrawingOpaque));
                    Some(game_subtrees)
                }
                Err(reason) => {
                    VIEW.set(None);
                    Self::log_fallback(reason);
                    None
                }
            })
        };
        let game_subtrees = call.and_then(split).flatten();
        for &subtree in game_subtrees.as_deref().unwrap_or(&[root]) {
            unsafe { original(culler, camera, subtree, visible) }
        }
    }

    /// Applies what the draw thread has found out about who can draw which unit, then hands that thread our units
    /// of this frame. Returns the game subtrees, or the reason why the game has to draw the whole world.
    fn split_world(game: Game<'_>, camera: *mut Camera) -> Result<Vec<*mut Node>, WorldFallback> {
        let loop_id = DrawThread::ready_loop_id(game)?;
        for ownership_changes in DrawThread::take_ownership_changes(game) {
            SceneExtraction::apply_ownership_changes(game, &ownership_changes);
        }
        let split = SceneExtraction::split_world(game, loop_id)?;
        let our_units = split.ours.len();
        DrawThread::assign_units(game, split.frame, split.ours, camera.addr())?;
        if p101_hooks::Log::DETAILED {
            FrameLog::count_split(game, our_units, split.game_subtrees.len());
        }
        Ok(split.game_subtrees)
    }

    fn before_draw_mesh(game: Game<'_>, _: *mut Renderer, mesh: *mut Mesh) -> Decision<(), ()> {
        let depth = match VIEW.get() {
            Some(ViewState::DrawingOpaque) => None,
            Some(ViewState::DrawingBlended(accumulator)) => {
                Some(Self::blended_depth(game, accumulator))
            }
            _ => return Decision::Forward(()),
        };
        let id = SceneExtraction::draw_id(game, mesh);
        DrawThread::insert_marker(game, Marker::GameDraw { id, depth });
        Decision::Forward(())
    }

    /// Returns the depth of the mesh that the accumulator draws now, or infinity if it is unknown.
    fn blended_depth(game: Game<'_>, accumulator: *mut Accumulator) -> f32 {
        let layout = &game.engine().accumulator;
        let read = || {
            let index = game.read_field(&layout.sorted_index, accumulator)?;
            let depths = game.read_field(&layout.sorted_depths, accumulator)?;
            game.read(depths.wrapping_add(index as usize))
        };
        read().unwrap_or_else(|error| {
            static LOGGED: Once = Once::new();
            LOGGED.call_once(|| {
                tracing::warn!(
                    "world split: depth of a blended mesh of the game unknown: {error}; the mesh is drawn before our remaining ones"
                );
            });
            f32::INFINITY
        })
    }

    fn before_finish(_: Game<'_>, accumulator: *mut Accumulator) -> Decision<(), ()> {
        if Self::is_split() {
            VIEW.set(Some(ViewState::DrawingBlended(accumulator)));
        }
        Decision::Forward(())
    }

    fn after_finish(game: Game<'_>, (): (), (): ()) {
        if Self::is_split() {
            VIEW.take();
            DrawThread::insert_marker(game, Marker::BlendedEnd);
        }
    }

    /// Logs each reason the first time.
    fn log_fallback(reason: WorldFallback) {
        if LOGGED_FALLBACKS.with_borrow_mut(|logged| logged.insert(reason)) {
            tracing::info!("world left to the game: {reason}");
        }
    }

    fn is_split() -> bool {
        matches!(
            VIEW.get(),
            Some(ViewState::DrawingOpaque | ViewState::DrawingBlended(_))
        )
    }
}
