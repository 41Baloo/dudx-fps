//! The lights that reach a figure or another body, looked up once when the presenter adds it to the
//! scene. The engine counts lights among its *effects*, which are not those of `effect_ticks`.

#[cfg(test)]
mod tests;

use crate::cut::Cut;
use p101_engine::abi::{self, Body, Node, Presenter, SharedPtr, SimpleMethod, mesh::EffectState};
use p101_hooks::{Decision, Game, Scope, hook_site};
use std::cell::Cell;

pub(crate) static CUT: Cut = Cut::new("figure lights").with_hooks(|hooks| {
    hooks.add(|e| &e.presenter.add_to_scene, AddToScene::site())?;
    hooks.add(|e| &e.node.update_effects_down, UpdateEffectsDown::site())
});

thread_local! {
    static ENTERING_FIGURE: Cell<Option<EnteringFigure>> = const { Cell::new(None) };
}

hook_site!(
    AddToScene(
        presenter: *mut Presenter,
        body: *mut SharedPtr<Body>,
        parent: *mut *mut Node,
        is_deferred: u8,
    ) -> u8,
    game before FigureLights::before_add_to_scene, through FigureLights::add_to_scene
);
hook_site!(
    UpdateEffectsDown(node: *mut Node, effects: *mut EffectState),
    game before FigureLights::before_update_effects_down
);

#[derive(Clone, Copy)]
struct EnteringFigure {
    root: *mut Node,
    /// The engine's walk that looks up the lights, once it has been put off. No vtable holds it, so
    /// our hook is on `update_effects_down`, which it calls.
    walk: Option<SimpleMethod<Node>>,
}

pub(crate) struct FigureLights;

impl FigureLights {
    /// Ends the entry of a figure that a processor exception has cut short.
    pub fn on_frame_end() {
        ENTERING_FIGURE.set(None);
    }

    fn before_add_to_scene(
        game: Game<'_>,
        _: *mut Presenter,
        body: *mut SharedPtr<Body>,
        _: *mut *mut Node,
        _: u8,
    ) -> Decision<Option<EnteringFigure>, u8> {
        Decision::Forward(CUT.run(|| {
            let root = game.root_node(game.read(body)?.object)?;
            Ok((!root.is_null()).then_some(EnteringFigure { root, walk: None }))
        }))
    }

    /// Makes the game's call, then does the walk that looks up the lights if it has been put off.
    ///
    /// # Safety
    /// Only [`AddToScene`] may call this, with the game's own arguments.
    unsafe fn add_to_scene(
        figure: Option<EnteringFigure>,
        original: abi::AddToScene,
        presenter: *mut Presenter,
        body: *mut SharedPtr<Body>,
        parent: *mut *mut Node,
        is_deferred: u8,
    ) -> u8 {
        let scope = figure.map(|figure| Scope::enter(&ENTERING_FIGURE, Some(figure)));
        let result = unsafe { original(presenter, body, parent, is_deferred) };
        if let Some(EnteringFigure {
            root,
            walk: Some(walk),
        }) = scope.and_then(Scope::leave)
        {
            unsafe { walk(root) };
        }
        result
    }

    /// Puts off the walk that looks up the lights of the entering figure. Does so only once the
    /// figure has a parent, which then keeps it alive until we do the walk.
    fn before_update_effects_down(
        game: Game<'_>,
        node: *mut Node,
        _: *mut EffectState,
    ) -> Decision<(), ()> {
        let figure = ENTERING_FIGURE.get().filter(|figure| figure.root == node);
        let Some(figure) = figure else {
            return Decision::Forward(());
        };
        let engine = game.engine();
        let is_in_scene = CUT.run(|| Ok(!game.read_field(&engine.node.parent, node)?.is_null()));
        if is_in_scene {
            let walk = Some(engine.map(|e| &e.node.update_effects).function());
            ENTERING_FIGURE.set(Some(EnteringFigure { walk, ..figure }));
        }
        Decision::skip_if(is_in_scene)
    }
}
