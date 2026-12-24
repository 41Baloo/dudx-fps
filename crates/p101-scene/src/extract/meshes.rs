//! The meshes of the scene: each is sent whole once, then only what changes.
//!
//! What notices a change of a sent mesh:
//!
//! | What changed | Noticed by | When | Then |
//! |---|---|---|---|
//! | an [input](inputs): material, lights, texture transform, environment projection | [`SentInputs`] | at once if animated, else in turn | the inputs are sent |
//! | a pointer to an input, or an alpha that the pipeline state depends on | [`InputPointers`](inputs::InputPointers) | at once if animated, else in turn | the mesh is read again |
//! | what the shader holds | the detector in the [`ShaderCache`](shaders::ShaderCache) | in turn | the mesh is read again |
//! | what a buffer holds, or a bone of the skin | the [`ChangeDetector`], by a counter of the hooks or of the [`SceneTree`] | in turn | the mesh is read again |
//! | anything else that is watched | the [`ChangeDetector`], by the value | in turn | the mesh is read again |
//!
//! A mesh is *animated* if the game may change its inputs in every update; moving bones do not count.
//! One whose [`path`](inputs::InputPointers::path) to the inputs is unknown is compared whole each time.
//! *In turn* is within [`MeshTracker::UPDATES_PER_SWEEP`] updates, if the time suffices. A mesh is *read
//! again* once it is visible and the stream has room, and its geometry and its pipeline state are sent if
//! they differ in the [`MeshVersion`]. From the update that notices the change until then the game draws it.
//!
//! What the engine writes only once is not watched: the transforms and spheres of a skin, the code of a
//! program, names and the tables of sampler states.

mod buffer;
mod change_detector;
mod geometry;
mod inputs;
mod pipeline_state;
mod reader;
mod send;
mod shaders;
mod watched_reader;

use crate::extract::{
    clock::Budget,
    context::ExtractContext,
    error::{ExtractError, Interrupt, LoggedKinds},
    fallback::MeshFallback,
    round_robin::RoundRobinArena,
    scene::{SceneTracker, SceneTree},
};
use change_detector::ChangeDetector;
use inputs::{InputValues, LightTracker, SentInputs};
use p101_hooks::GameMemory;
use reader::{MeshReader, MeshVersion};
use shaders::ShaderIndex;
use std::{collections::VecDeque, mem::offset_of};
use thunderdome::Index;

/// A mesh as the mirror has it, and what it was read from.
///
/// What is read in every update comes first, to lie in few cache lines.
#[repr(C)]
struct SentMesh {
    node: Index,
    /// Whether [`MeshTracker::animated`] has it.
    is_in_animated: bool,
    /// Whether it changed in more than its inputs and could not be read again yet.
    is_outdated: bool,
    inputs: SentInputs,
    version: MeshVersion,
    shader: ShaderIndex,
    detector: ChangeDetector,
}

impl SentMesh {
    const HOT_BYTES: usize = offset_of!(Self, version);

    fn new(node: Index, version: MeshVersion, shader: ShaderIndex) -> Self {
        Self {
            node,
            is_in_animated: false,
            is_outdated: false,
            inputs: SentInputs::default(),
            version,
            shader,
            detector: ChangeDetector::default(),
        }
    }

    /// Returns whether every update has to look at the mesh: because it is outdated, or because the game may
    /// change its inputs at any time. The fade of a figure without a game object shows only in the materials
    /// of its meshes.
    fn is_animated(&self, tree: &SceneTree) -> bool {
        self.is_outdated || self.inputs.is_animated() || tree.is_in_figure_without_object(self.node)
    }
}

/// The index of a mesh in [`MeshTracker::sent`]. That of its node in the [`SceneTree`] is another.
#[derive(Clone, Copy)]
struct MeshIndex(Index);

/// Sends the meshes to the mirror and keeps them current. A particle system of quads counts as a mesh.
///
/// A mesh that is neither sent nor left to the game waits in [`SceneTracker::waiting_meshes`] to be read,
/// or in the [`SceneTree`] until the engine has picked a shader for it.
pub(crate) struct MeshTracker {
    sent: RoundRobinArena<SentMesh>,
    /// The animated and the outdated meshes among the sent ones. The addresses are only prefetched.
    animated: Vec<(MeshIndex, *const SentMesh)>,
    /// The nodes of the meshes left to the game, with the one to try again next in front.
    fallbacks: VecDeque<(Index, MeshFallback)>,
    logged_fallbacks: LoggedKinds<MeshFallback>,
    reader: MeshReader,
    lights: LightTracker,
}

impl MeshTracker {
    const MAX_SENT: usize = 1 << 13;
    /// Updates until each sent mesh is compared and each fallback tried again.
    const UPDATES_PER_SWEEP: u32 = 20;
    const MIN_COMPARED: u32 = 128;
    const MIN_RETRIED: usize = 8;
    const PREFETCH_DISTANCE: usize = 4;

    pub fn new() -> Self {
        Self {
            sent: RoundRobinArena::with_capacity(Self::MAX_SENT),
            animated: Vec::with_capacity(Self::MAX_SENT),
            fallbacks: VecDeque::with_capacity(SceneTree::MAX_NODES),
            logged_fallbacks: LoggedKinds::new(),
            reader: MeshReader::new(),
            lights: LightTracker::new(),
        }
    }

    pub fn clear(&mut self) {
        self.sent.clear();
        self.animated.clear();
        self.fallbacks.clear();
        self.reader.shaders.clear();
        self.lights.clear();
    }

    #[cfg(test)]
    pub fn fallbacks(&self) -> impl Iterator<Item = MeshFallback> {
        self.fallbacks.iter().map(|(_, reason)| *reason)
    }

    /// Returns the number of fallbacks and of sent meshes.
    #[cfg(test)]
    pub fn counts(&self) -> [usize; 2] {
        [self.fallbacks.len(), self.sent.len()]
    }

    /// Returns whether a sent mesh changed in more than its inputs and could not be read again yet.
    #[cfg(test)]
    pub fn has_outdated(&self) -> bool {
        self.sent.iter().any(|(_, mesh)| mesh.is_outdated)
    }

    /// Starts a new update. Call it before any other method.
    pub fn begin_update(&mut self) {
        self.lights.begin_update();
        self.reader.shaders.begin_update();
    }

    /// Sends the changed inputs of every animated mesh that is not hidden. A visible one that changed in
    /// more than its inputs is read again while `reread_budget` lasts and the stream has room, else its
    /// unit goes back to the game.
    pub fn update_animated(
        &mut self,
        context: &mut ExtractContext<'_>,
        scene: &mut SceneTracker,
        mut reread_budget: Budget,
    ) -> Result<(), Interrupt> {
        let mut position = 0;
        while let Some((mesh, _)) = self.animated.get(position).copied() {
            context.budget.step()?;
            self.prefetch_ahead(position, context.game, &scene.tree);
            let sent = self.sent.get(mesh.0);
            if sent.is_some_and(|sent| sent.is_animated(&scene.tree)) {
                self.update_animated_mesh(mesh, context, scene, &mut reread_budget)?;
                position += 1;
            } else {
                self.remove_animated(position);
            }
        }
        Ok(())
    }

    fn prefetch_ahead(&self, position: usize, game: GameMemory<'_>, tree: &SceneTree) {
        let entry_ahead = |distance| self.animated.get(position + distance).copied();
        if let Some((_, address)) = entry_ahead(3 * Self::PREFETCH_DISTANCE) {
            game.prefetch(address.cast::<[u8; SentMesh::HOT_BYTES]>());
        }
        let mesh_ahead = |distance| self.sent.get(entry_ahead(distance)?.0.0);
        if let Some(mesh) = mesh_ahead(Self::PREFETCH_DISTANCE) {
            mesh.inputs.pointers.prefetch(game);
            tree.prefetch_tracked_node(game, mesh.node);
        }
        if let Some(mesh) = mesh_ahead(Self::PREFETCH_DISTANCE / 2) {
            tree.prefetch_parent(game, mesh.node);
        }
    }

    fn update_animated_mesh(
        &mut self,
        mesh: MeshIndex,
        context: &mut ExtractContext<'_>,
        scene: &mut SceneTracker,
        reread_budget: &mut Budget,
    ) -> Result<(), ExtractError> {
        let node = self.sent[mesh.0].node;
        if !scene.tree.contains(node) {
            self.remove(mesh, context.stream);
            return Ok(());
        }
        if scene.tree.is_self_or_parent_hidden(node) {
            return Ok(());
        }
        if let Some(values) = self.read_animated_inputs(mesh, context) {
            self.send_inputs(mesh, values, context.stream, scene);
            return Ok(());
        }
        self.mark_outdated(mesh);
        if !scene.tree.is_shown(node) {
            return Ok(());
        }
        if context.stream.can_send_meshes() && reread_budget.check().is_ok() {
            return self.reread_mesh(mesh, &mut context.with_budget(*reread_budget), scene);
        }
        scene.invalidate_units(node);
        Ok(())
    }

    pub fn send_waiting(
        &mut self,
        context: &mut ExtractContext<'_>,
        scene: &mut SceneTracker,
    ) -> Result<(), Interrupt> {
        for _ in 0..scene.waiting_meshes.len() {
            context.budget.check()?;
            if !context.stream.can_send_meshes() {
                break;
            }
            let Some(node) = scene.waiting_meshes.pop_front() else {
                break;
            };
            if scene.tree.is_in_incomplete_subtree(node) {
                scene.waiting_meshes.push_back(node);
            } else {
                self.add_mesh(node, context, scene)?;
            }
        }
        Ok(())
    }

    /// Compares the next sent meshes in turn with the game and sends what changed. One that changed in more
    /// than its inputs and is hidden, or for which the stream has no room, is left to
    /// [`Self::update_animated`]. The unit of a visible one goes back to the game at once.
    pub fn compare_sent(
        &mut self,
        context: &mut ExtractContext<'_>,
        scene: &mut SceneTracker,
    ) -> Result<(), Interrupt> {
        let slots = self.sent.slot_count();
        let check_count = slots.div_ceil(Self::UPDATES_PER_SWEEP);
        for _ in 0..check_count.max(Self::MIN_COMPARED).min(slots) {
            context.budget.step()?;
            let Some(mesh) = self.sent.next_index().map(MeshIndex) else {
                continue;
            };
            let node = self.sent[mesh.0].node;
            if !scene.tree.contains(node) {
                self.remove(mesh, context.stream);
            } else if let Some(values) = self.read_inputs_if_unchanged(mesh, context) {
                self.sent[mesh.0].is_outdated = false;
                self.send_inputs(mesh, values, context.stream, scene);
            } else if !scene.tree.is_shown(node) {
                self.mark_outdated(mesh);
            } else if context.stream.can_send_meshes() {
                self.reread_mesh(mesh, context, scene)?;
                context.budget.check()?;
            } else {
                self.mark_outdated(mesh);
                scene.invalidate_units(node);
            }
        }
        Ok(())
    }

    pub fn retry_fallbacks(
        &mut self,
        context: &mut ExtractContext<'_>,
        scene: &mut SceneTracker,
    ) -> Result<(), Interrupt> {
        let fallback_count = self.fallbacks.len();
        let check_count = fallback_count.div_ceil(Self::UPDATES_PER_SWEEP as usize);
        for _ in 0..check_count.max(Self::MIN_RETRIED).min(fallback_count) {
            context.budget.check()?;
            if !context.stream.can_send_meshes() {
                break;
            }
            if let Some((node, _)) = self.fallbacks.pop_front() {
                self.add_mesh(node, context, scene)?;
            }
        }
        Ok(())
    }

    /// Returns the inputs of an animated mesh, or `None` if it must be read again.
    fn read_animated_inputs(
        &mut self,
        mesh: MeshIndex,
        context: &mut ExtractContext<'_>,
    ) -> Option<InputValues> {
        let sent = &self.sent[mesh.0];
        if sent.is_outdated {
            return None;
        }
        if sent.inputs.pointers.path.is_none() {
            return self.read_inputs_if_unchanged(mesh, context);
        }
        sent.inputs.pointers.read(&mut self.lights, context).ok()
    }

    /// Returns the inputs of a mesh, or `None` if it must be read again, because anything else that was
    /// read of it has changed or cannot be read.
    fn read_inputs_if_unchanged(
        &mut self,
        mesh: MeshIndex,
        context: &mut ExtractContext<'_>,
    ) -> Option<InputValues> {
        let sent = &self.sent[mesh.0];
        let shaders = &mut self.reader.shaders;
        let is_unchanged = sent.detector.is_unchanged(context.game)
            && shaders.is_unchanged(context.game, sent.shader);
        if !is_unchanged {
            return None;
        }
        sent.inputs.pointers.read(&mut self.lights, context).ok()
    }
}
