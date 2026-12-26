//! Walks can skip hidden, unused skeletons while their figure's scan is current.

mod skeleton_scan;
mod skipped_skeletons;
mod used_nodes;

use crate::{
    cut::{Cut, CutError},
    engine_tree::EngineTree,
};
use p101_engine::{
    Engine,
    abi::{Name, Node, Rtti, UpdateProcess, Vtable},
};
use p101_hooks::{Decision, Game, HookError, Live, Override, VtableCopy, Walker, hook_site};
use p101_scene::extract::SceneExtraction;
use skeleton_scan::SkeletonScan;
use skipped_skeletons::SkippedSkeletons;
use std::{cell::RefCell, ffi::c_void, sync::OnceLock};

static CUT: Cut = Cut::new("unused skeletons");
static VTABLES: OnceLock<SkeletonVtables> = OnceLock::new();

thread_local! {
    static SCANNER: RefCell<FigureScanner> = RefCell::default();
}

hook_site!(
    WalkSkeleton(root: *mut Node, process: *mut UpdateProcess),
    walker before UnusedSkeletons::before_walk
);
hook_site!(
    UpdateSkeletonModelBound(root: *mut Node),
    walker before UnusedSkeletons::skip_if_unused
);
hook_site!(
    FindInSkeleton(root: *mut Node, name: *const *mut Name) -> *mut Node,
    walker before UnusedSkeletons::before_find, after UnusedSkeletons::after_find
);
hook_site!(
    CollectFromSkeleton(root: *mut Node, class: *const Rtti, list: *mut c_void),
    walker before UnusedSkeletons::before_collect
);

struct SkeletonVtables {
    /// Stays on the root when its skeleton is resumed, unless the game has found the root by name.
    skipped: &'static VtableCopy,
    /// For nodes the game found by name. They and what it finds below them are never unused again.
    requested: &'static VtableCopy,
}

pub(crate) struct UnusedSkeletons;

impl UnusedSkeletons {
    pub fn start(engine: Live<Engine>) -> Result<(), HookError> {
        let feature = &CUT.feature;
        let overrides = [
            Override::hook(engine, |e| &e.node.update, WalkSkeleton::site(), feature)?,
            Override::hook(
                engine,
                |e| &e.node.update_model_bound,
                UpdateSkeletonModelBound::site(),
                feature,
            )?,
            Override::hook(
                engine,
                |e| &e.node.find_by_name,
                FindInSkeleton::site(),
                feature,
            )?,
            Override::hook(
                engine,
                |e| &e.node.collect_by_class,
                CollectFromSkeleton::site(),
                feature,
            )?,
        ];
        let find = engine.map(|e| &e.node.find_by_name);
        let find = unsafe { Override::new(find, FindInSkeleton::site().replacement) }?;
        let vtables = SkeletonVtables {
            skipped: VtableCopy::new(engine, overrides)?,
            requested: VtableCopy::new(engine, [find])?,
        };
        SceneExtraction::set_edit_listener(Self::before_edit);
        let _ = VTABLES.set(vtables);
        Ok(())
    }

    pub fn skipped_vtable() -> Option<*mut Vtable<Node>> {
        VTABLES.get().map(|vtables| vtables.skipped.vtable())
    }

    pub fn is_search_hooked(vtable: *mut Vtable<Node>) -> bool {
        VTABLES.get().is_some_and(|vtables| {
            vtable == vtables.skipped.vtable() || vtable == vtables.requested.vtable()
        })
    }

    fn may_be_unused(game: Game<'_>, vtable: *mut Vtable<Node>) -> bool {
        vtable == game.engine().node.vtable.address() || Self::skipped_vtable() == Some(vtable)
    }

    /// Call it once per frame, before the scene's walk.
    pub fn scan(game: Game<'_>, world_root: *mut Node) {
        let Some(vtables) = VTABLES.get() else {
            return;
        };
        SCANNER.with_borrow_mut(|scanner| {
            CUT.run(|| scanner.scan_next(game, vtables, world_root));
        });
    }

    fn before_walk(walker: Walker<'_>, root: *mut Node, _: *mut UpdateProcess) -> Decision<(), ()> {
        Self::skip_if_unused(walker, root)
    }

    fn skip_if_unused(walker: Walker<'_>, root: *mut Node) -> Decision<(), ()> {
        let is_skipped = || SkippedSkeletons::is_skipped(walker, root);
        Decision::skip_if(CUT.run(is_skipped))
    }

    /// If the parent is the world's root, the child is the figure.
    fn before_edit(walker: Walker<'_>, parent: *mut Node, child: *mut Node) {
        let figure = EngineTree::top_level_ancestor(walker, parent).unwrap_or(child);
        SkippedSkeletons::lock().resume_skeletons_of(figure);
    }

    fn before_find(
        _: Walker<'_>,
        root: *mut Node,
        _: *const *mut Name,
    ) -> Decision<*mut Node, *mut Node> {
        Decision::Forward(root)
    }

    /// The game may keep a pointer to the node it found, which can be the root.
    fn after_find(_: Walker<'_>, root: *mut Node, found: *mut Node) {
        if let Some(vtables) = VTABLES.get()
            && !CUT.feature.is_closed()
            && !found.is_null()
        {
            SkippedSkeletons::lock().resume(root);
            unsafe {
                vtables.skipped.remove_from(found);
                vtables.requested.install_on(found);
            }
        }
    }

    /// The next scan may skip these nodes again because the known caller keeps no pointers.
    fn before_collect(
        _: Walker<'_>,
        root: *mut Node,
        _: *const Rtti,
        _: *mut c_void,
    ) -> Decision<(), ()> {
        SkippedSkeletons::lock().resume(root);
        Decision::Forward(())
    }
}

#[derive(Default)]
struct FigureScanner {
    children: Vec<*mut Node>,
    next_child: usize,
    scan: SkeletonScan,
}

impl FigureScanner {
    /// Resumes the scanned nodes even after an error: another thread can have moved one in.
    fn scan_next(
        &mut self,
        game: Game<'_>,
        vtables: &SkeletonVtables,
        world_root: *mut Node,
    ) -> Result<(), CutError> {
        let Some(figure) = self.next_figure(game, world_root)? else {
            return Ok(());
        };
        let result = self.scan.run(game, world_root, figure);
        let mut skipped = SkippedSkeletons::lock();
        skipped.resume_skeletons_of(figure);
        self.scan.nodes().for_each(|node| skipped.resume(node));
        result?;
        for skeleton in self.scan.unused_skeletons() {
            unsafe { vtables.skipped.install_on(skeleton.root) };
        }
        skipped.skip(figure, self.scan.unused_skeletons());
        Ok(())
    }

    fn next_figure(
        &mut self,
        game: Game<'_>,
        world_root: *mut Node,
    ) -> Result<Option<*mut Node>, CutError> {
        const CHILDREN_PER_FRAME: usize = 64;
        EngineTree::read_children(game, world_root, &mut self.children)?;
        if self.next_child >= self.children.len() {
            self.next_child = 0;
        }
        let next_children = self.children.iter().skip(self.next_child);
        for &child in next_children.take(CHILDREN_PER_FRAME) {
            self.next_child += 1;
            if Self::is_figure(game, child) {
                return Ok(Some(child));
            }
        }
        Ok(None)
    }

    fn is_figure(game: Game<'_>, node: *mut Node) -> bool {
        const NAME: &[u8] = Node::FIGURE_ROOT_NAME.to_bytes_with_nul();
        let name = game.read_field(&game.engine().node.name, node);
        let name = name.and_then(|name| game.read::<[u8; NAME.len()]>(name.cast()));
        name.is_ok_and(|name| name == NAME)
    }
}
