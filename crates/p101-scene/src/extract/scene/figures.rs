//! The figures of the scene: their roots, what the game's objects say of them and whether they show.

use super::{SceneTracker, SceneTree};
use crate::{
    extract::{
        ExtractError,
        context::ExtractContext,
        error::{Interrupt, LoggedKinds},
        fallback::FigureFallback,
        names::ShortName,
    },
    stream::{FigureVisibility, FigureVisibilitySet, NodeId, StreamSender},
};
use p101_engine::{
    Global,
    abi::{Body, ClientObject, Controller, Node, RenderBehavior, SharedPtr},
};
use p101_hooks::{Address, GameMemory, MemoryError};
use std::ptr::null_mut;
use thunderdome::Index;

/// What is known of a figure, kept at its root.
pub(super) struct FigureState {
    pub last_update: u32,
    /// The figure has a game object or once had one.
    pub had_object: bool,
    pub fade: Fade,
    /// As last sent.
    pub visibility: FigureVisibility,
}

/// How opaque a figure is, or why the game has to draw it.
type Fade = Result<f32, FigureFallback>;

/// Where the last update read a figure of a game object. The next one prefetches it.
struct FigureAddresses {
    root: Index,
    behavior: *mut RenderBehavior,
    body: *mut Body,
    controller_manager: *mut Controller,
}

impl FigureAddresses {
    fn prefetch(&self, game: GameMemory<'_>, tree: &SceneTree) {
        let engine = game.engine();
        game.prefetch_vtable(self.behavior);
        game.prefetch_field(&engine.render_behavior.body, self.behavior);
        game.prefetch_field(&engine.render_behavior.actor_manager, self.behavior);
        game.prefetch_field(&engine.body.model, self.body);
        game.prefetch_field(&engine.body.fade_alpha, self.body);
        game.prefetch_vtable(self.controller_manager);
        game.prefetch_field(&engine.controller_manager.handler, self.controller_manager);
        tree.prefetch(game, self.root);
    }
}

/// Walks the game's objects in every update to find the figures and what animates them.
pub(crate) struct FigureTracker {
    /// All objects of the game, each before those below it.
    objects: Vec<*mut ClientObject>,
    last_read: Vec<FigureAddresses>,
    logged_fallbacks: LoggedKinds<FigureFallback>,
}

impl FigureTracker {
    /// Figures of game objects after these are updated too, but not prefetched.
    const MAX_PREFETCHED: usize = 1 << 11;
    /// Limits the objects of the game and also the slots of one object's list, of which many may be
    /// empty.
    const MAX_OBJECTS: usize = 1 << 16;
    const PREFETCH_DISTANCE: usize = 8;

    pub fn new() -> Self {
        Self {
            objects: Vec::with_capacity(Self::MAX_OBJECTS),
            last_read: Vec::with_capacity(Self::MAX_PREFETCHED),
            logged_fallbacks: LoggedKinds::new(),
        }
    }

    /// Updates the figures of the game's objects first and then those without one. A figure that the time
    /// limit leaves out keeps its last state.
    pub fn update(
        &mut self,
        context: &mut ExtractContext<'_>,
        scene: &mut SceneTracker,
    ) -> Result<(), Interrupt> {
        for figure in &self.last_read {
            figure.prefetch(context.game, &scene.tree);
        }
        self.last_read.clear();
        self.update_with_object(context, scene)?;
        self.update_without_object(context, scene)
    }

    fn update_with_object(
        &mut self,
        context: &mut ExtractContext<'_>,
        scene: &mut SceneTracker,
    ) -> Result<(), Interrupt> {
        let game = context.game;
        let engine = game.engine();
        let client = game.client()?;
        let root = game.read_field(&engine.client.root_object, client)?;
        if root.is_null() {
            return Ok(());
        }
        self.objects.clear();
        self.objects.push(root);
        let mut position = 0;
        while let Some(&object) = self.objects.get(position) {
            context.budget.step()?;
            position += 1;
            self.add_children(context, object)?;
            let behavior = game.read_field(&engine.object.render_behavior, object)?;
            if !behavior.is_null() {
                self.update_figure(context, scene, behavior)?;
            }
        }
        Ok(())
    }

    fn add_children(
        &mut self,
        context: &mut ExtractContext<'_>,
        parent: *mut ClientObject,
    ) -> Result<(), Interrupt> {
        const STRIDE: usize = size_of::<SharedPtr<ClientObject>>();
        const CHILDREN_PER_CHECK: usize = 256;
        let game = context.game;
        let layout = &game.engine().object;
        let children = game.read_field(&layout.children, parent)?;
        let bytes = children.end.addr().checked_sub(children.begin.addr());
        let is_valid = |it: &usize| it.is_multiple_of(STRIDE) && it / STRIDE <= Self::MAX_OBJECTS;
        let Some(bytes) = bytes.filter(is_valid) else {
            return Err(ExtractError::InvalidChildList(Address::from_ptr(parent)).into());
        };
        for index in 0..bytes / STRIDE {
            if (index + 1).is_multiple_of(CHILDREN_PER_CHECK) {
                context.budget.check()?;
            }
            let object = game.read(children.begin.wrapping_add(index))?.object;
            if object.is_null() {
                continue;
            }
            if self.objects.len() == Self::MAX_OBJECTS {
                return Err(ExtractError::TooManyObjects.into());
            }
            game.prefetch_field(&layout.children, object);
            game.prefetch_field(&layout.render_behavior, object);
            self.objects.push(object);
        }
        Ok(())
    }

    /// Updates the figure that the behavior belongs to, once its root is in the tree.
    fn update_figure(
        &mut self,
        context: &mut ExtractContext<'_>,
        scene: &mut SceneTracker,
        behavior: *mut RenderBehavior,
    ) -> Result<(), Interrupt> {
        let game = context.game;
        let engine = game.engine();
        let layout = &engine.render_behavior;
        let body = game.read_field(&layout.body, behavior)?;
        if body.is_null() {
            return Ok(());
        }
        let Some(root) = scene.tree.find_complete(game.root_node(body)?) else {
            return Ok(());
        };
        scene.tree.add_figure(root, context.stream).had_object = true;
        scene.update_node(context, root)?;
        let is_hidden = scene.tree.nodes[root].values.is_hidden;
        let vtable = game.read_vtable(behavior)?;
        let is_one_of = |known: &[Global<_>]| known.iter().any(|known| known.address() == vtable);
        let is_animated = is_one_of(&layout.tick_animated.vtables);
        let controller_manager = if is_animated && !is_hidden {
            Self::controller_manager(game, behavior)?
        } else {
            null_mut()
        };
        let skeleton_fallback = scene.update_skeleton(context, root, controller_manager)?;
        let fade_alpha = game.read_field(&engine.body.fade_alpha, body)?;
        let fade = if !is_animated && !is_one_of(&layout.tick_unanimated.vtables) {
            Err(FigureFallback::UnknownBehavior(Address::from_ptr(vtable)))
        } else if let Some(reason) = skeleton_fallback {
            Err(reason)
        } else if !fade_alpha.is_finite() {
            Err(FigureFallback::InvalidFade)
        } else {
            Ok(fade_alpha)
        };
        self.finish_figure(scene, root, fade, context.stream);
        if self.last_read.len() < Self::MAX_PREFETCHED {
            self.last_read.push(FigureAddresses {
                root,
                behavior,
                body,
                controller_manager,
            });
        }
        Ok(())
    }

    /// Returns what plays the animations of the figure, or null if there is none.
    fn controller_manager(
        game: GameMemory<'_>,
        behavior: *mut RenderBehavior,
    ) -> Result<*mut Controller, MemoryError> {
        let layout = &game.engine().render_behavior;
        let actor_manager = game.read_field(&layout.actor_manager, behavior)?;
        if actor_manager.is_null() {
            return Ok(null_mut());
        }
        game.read_field(&layout.controller_manager, actor_manager)
    }

    /// Updates the figures without a game object, such as the rings round wading players, and those whose
    /// object is gone.
    fn update_without_object(
        &mut self,
        context: &mut ExtractContext<'_>,
        scene: &mut SceneTracker,
    ) -> Result<(), Interrupt> {
        for position in 0..scene.tree.figures.len() {
            context.budget.step()?;
            if let Some(ahead) = scene.tree.figures.get(position + Self::PREFETCH_DISTANCE) {
                scene.tree.prefetch(context.game, *ahead);
            }
            let root = scene.tree.figures[position];
            if scene.tree.is_figure_pending(root) {
                let fade = scene.update_figure_without_object(context, root)?;
                self.finish_figure(scene, root, fade, context.stream);
            }
        }
        Ok(())
    }

    /// Ends the update of a figure. Its units go back to the game if its fade changed or if it shows up
    /// again, because nodes move unread while they are hidden.
    fn finish_figure(
        &mut self,
        scene: &mut SceneTracker,
        root: Index,
        fade: Fade,
        stream: &mut StreamSender,
    ) {
        if let Err(reason) = fade
            && self.logged_fallbacks.insert(&reason, None)
        {
            tracing::info!("scene: {reason}");
        }
        let node = &mut scene.tree.nodes[root];
        let Some(state) = &mut node.figure else {
            return;
        };
        let visibility = match fade {
            Ok(alpha) if alpha > 0. && !node.values.is_hidden => FigureVisibility::Shown,
            Ok(_) => FigureVisibility::Hidden,
            Err(_) => FigureVisibility::DrawnByGame,
        };
        state.last_update = scene.tree.update_count;
        let old_visibility = std::mem::replace(&mut state.visibility, visibility);
        let has_new_fade = std::mem::replace(&mut state.fade, fade) != fade;
        if old_visibility != visibility {
            stream.push(&FigureVisibilitySet {
                figure: NodeId::from(root),
                visibility,
            });
        }
        let changes = (old_visibility, visibility);
        if has_new_fade || changes == (FigureVisibility::Hidden, FigureVisibility::Shown) {
            scene.invalidate_units(root);
        }
    }
}

impl SceneTracker {
    /// Updates a figure without a game object. It is opaque as a whole, since the game fades its meshes one
    /// by one. A controller of its root would be a manager, which moves bones that we do not know.
    fn update_figure_without_object(
        &mut self,
        context: &mut ExtractContext<'_>,
        root: Index,
    ) -> Result<Fade, ExtractError> {
        let node = &self.tree.nodes[root];
        if node.figure.as_ref().is_some_and(|it| it.had_object) {
            return Ok(Err(FigureFallback::ObjectGone));
        }
        let game_node = node.game_node;
        self.update_node(context, root)?;
        let first_controller = &context.game.engine().node.first_controller;
        let controller = context.game.read_field(first_controller, game_node)?;
        let is_animated = !controller.is_null();
        Ok(if is_animated {
            Err(FigureFallback::AnimatedWithoutObject)
        } else {
            Ok(1.)
        })
    }
}

impl SceneTree {
    /// Adds a figure if the node has the name of a figure's root.
    pub(super) fn detect_figure(
        &mut self,
        context: &mut ExtractContext<'_>,
        index: Index,
    ) -> Result<(), ExtractError> {
        let name = self.nodes[index].values.name;
        if name.is_null() {
            return Ok(());
        }
        let name = ShortName::read(context.game, name)?;
        if name.is_some_and(|name| name.as_bytes() == Node::FIGURE_ROOT_NAME.to_bytes()) {
            self.add_figure(index, context.stream);
        }
        Ok(())
    }

    /// Makes the node the root of a figure if it is not one yet. The figure is left to the game until
    /// an update says otherwise.
    fn add_figure(&mut self, index: Index, stream: &mut StreamSender) -> &mut FigureState {
        self.nodes[index].figure.get_or_insert_with(|| {
            self.figures.push(index);
            stream.push(&FigureVisibilitySet {
                figure: NodeId::from(index),
                visibility: FigureVisibility::DrawnByGame,
            });
            FigureState {
                last_update: self.update_count,
                had_object: false,
                fade: Ok(1.),
                visibility: FigureVisibility::DrawnByGame,
            }
        })
    }

    /// Returns whether a complete figure still waits for this update.
    fn is_figure_pending(&self, figure: Index) -> bool {
        let node = &self.nodes[figure];
        let is_pending = |it: &FigureState| it.last_update != self.update_count;
        node.is_complete() && node.figure.as_ref().is_some_and(is_pending)
    }

    /// Yields the figures that the node belongs to, from the inside out.
    fn enclosing_figures(&self, index: Index) -> impl Iterator<Item = &FigureState> {
        self.with_ancestors(index)
            .filter_map(|ancestor| self.nodes[ancestor].figure.as_ref())
    }

    /// Returns whether a node belongs to a figure that never had a game object.
    pub fn is_in_figure_without_object(&self, index: Index) -> bool {
        self.contains(index) && self.enclosing_figures(index).any(|it| !it.had_object)
    }

    /// Returns whether the node belongs to a figure that is left to the game.
    pub(super) fn has_figure_fallback(&self, index: Index) -> bool {
        self.enclosing_figures(index).any(|it| it.fade.is_err())
    }

    /// Yields the reason of each figure that is left to the game.
    #[cfg(test)]
    pub fn figure_fallbacks(&self) -> impl Iterator<Item = FigureFallback> {
        let fallback = |&root: &Index| self.nodes[root].figure.as_ref()?.fade.err();
        self.figures.iter().filter_map(fallback)
    }
}
