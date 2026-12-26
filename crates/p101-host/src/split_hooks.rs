//! `CullView` splits the world inside `DrawView`. `DrawMesh` marks opaque draws and the
//! blended draws made during `FinishAccumulator`.

use crate::frame_log::FrameLog;
use p101_draw::{DrawMarker, DrawThread};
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

static FEATURE: Feature = Feature::new("world split").delay_shutdown_while(SplitHooks::is_split);

thread_local! {
    /// Tracks the world's view from before culling until the split fails or drawing finishes.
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
    BeforeCull(WorldViewCall),
    DrawingOpaque,
    DrawingBlended(*mut Accumulator),
}

pub struct SplitHooks;

impl SplitHooks {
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
            Some(_) => DrawThread::insert_marker(game, DrawMarker::BlendedEnd),
        });
        result
    }

    /// # Safety
    /// `call` must be the game's current draw on this thread. Never call this in a panic barrier.
    unsafe fn read_scene(call: WorldViewCall) {
        FEATURE.try_with_game(|game| SceneExtraction::begin_particle_search(game, call));
        let next_simulation = SceneExtraction::next_simulation;
        while let Some(simulation) = FEATURE.try_with_game(next_simulation).flatten() {
            unsafe { simulation.complete() };
        }
        FEATURE.try_with_game(|game| SceneExtraction::update(game, call));
    }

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
        DrawThread::insert_marker(game, DrawMarker::GameDraw { id, depth });
        Decision::Forward(())
    }

    /// Returns infinity if the depth is unknown.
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
            DrawThread::insert_marker(game, DrawMarker::BlendedEnd);
        }
    }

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
