mod draw_encoder;
mod draw_fallback;
mod draw_resources;
mod fallback_log;
mod our_draws;
#[cfg(test)]
pub mod tests;
mod verifier;

use crate::{
    Marker, SharedDevice,
    commands::CommandReader,
    interleaver::{DeviceObjects, Interleaver},
};
use draw_encoder::DrawEncoder;
use draw_fallback::DrawFallback;
use draw_resources::DrawResources;
use fallback_log::FallbackLog;
use hashbrown::{HashMap, HashSet};
use our_draws::OurDraws;
use p101_hooks::WorkerPool;
use p101_mirror::plan::{FramePlan, PlannedDraw};
use p101_scene::{
    stream::{Epoch, NodeId},
    world_split::OwnershipChange,
};
use std::{
    mem::replace,
    sync::{
        Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use verifier::{EngineDraw, Verifier};

/// How often the engine has drawn a unit in another way than our plan.
pub(crate) static FAILED_COMPARISONS: AtomicU64 = AtomicU64::new(0);

/// A frame plan and the units of it that are ours.
pub struct SplitPlan<'a> {
    pub plan: &'a FramePlan,
    pub our_units: &'a HashSet<NodeId>,
}

impl<'a> SplitPlan<'a> {
    /// Returns the draws of our units in order.
    pub fn our_draws(&self) -> impl Iterator<Item = PlannedDraw<'a>> {
        let draws = self.plan.draws();
        draws.filter(|draw| self.our_units.contains(&draw.id.unit))
    }
}

/// A draw that [`PlanRenderer::prepare`] has to look at: the device lacks something for it, or its
/// unit is still the game's and may be compared.
pub struct PendingDraw<'a> {
    draw: PlannedDraw<'a>,
    /// Position of the draw in the plan.
    index: usize,
    is_ours: bool,
    /// Whether the device had all that the draw needs before this frame.
    is_ready: bool,
}

/// Draws our units of a frame plan, and compares the engine's draws of the other units with the
/// plan until they can be ours as well.
///
/// A frame takes one call each of [`prepare`](Self::prepare), [`play`](Self::play) and
/// [`take_ownership_changes`](Self::take_ownership_changes). An extra frame only plays again.
pub struct PlanRenderer {
    resources: DrawResources,
    epoch: Option<Epoch>,
    verifier: Verifier,
    /// What the last plan left to the game, or nothing after a sweep, so that only new ones are
    /// reported.
    plan_fallbacks: HashSet<NodeId>,
    fallback_log: FallbackLog,
    last_sweep: Instant,
    /// Threads that help to check the draws of a plan and to encode ours.
    helpers: WorkerPool,
}

impl PlanRenderer {
    /// Time after which unused objects go, what failed in Direct3D is tried again, and units are
    /// compared again.
    const SWEEP_INTERVAL: Duration = Duration::from_secs(1);
    const MAX_HELPERS: usize = 2;

    pub fn new(device: SharedDevice) -> Self {
        Self {
            resources: DrawResources::new(device),
            epoch: None,
            verifier: Verifier::default(),
            plan_fallbacks: HashSet::new(),
            fallback_log: FallbackLog::default(),
            last_sweep: Instant::now(),
            helpers: WorkerPool::new("draw helper", Self::MAX_HELPERS),
        }
    }

    /// Creates what the draws of a frame need, and queues those of the game's units for comparison
    /// with the engine's. Returns the units with a mesh that we cannot draw in this frame, each
    /// with the first reason.
    ///
    /// `creation_budget` is the time for what the game's units need. What ours need is always
    /// created. `game_objects` has the game's textures.
    pub fn prepare(
        &mut self,
        split: &SplitPlan<'_>,
        creation_budget: Duration,
        game_objects: &DeviceObjects,
    ) -> HashMap<NodeId, DrawFallback> {
        let epoch = Some(split.plan.epoch);
        if replace(&mut self.epoch, epoch) != epoch {
            self.resources.forget_scene();
            self.verifier = Verifier::default();
            self.plan_fallbacks.clear();
        }
        let start = Instant::now();
        if start - self.last_sweep > Self::SWEEP_INTERVAL {
            self.last_sweep = start;
            self.verifier.compared_units.clear();
            self.plan_fallbacks.clear();
            self.resources.sweep(split.plan);
        }
        let pending_draws = self.find_pending_draws(split);
        let has_time = || start.elapsed() < creation_budget;
        self.resources
            .create_missing(&pending_draws, game_objects, has_time);
        let fallbacks = self.find_fallbacks(&pending_draws);
        self.queue_verification(split, &pending_draws, &fallbacks);
        fallbacks
    }

    /// Returns the pending draws, those of our units first, and otherwise in the order of the plan.
    fn find_pending_draws<'a>(&self, split: &SplitPlan<'a>) -> Vec<PendingDraw<'a>> {
        const CHUNK: usize = 128;
        let count = split.plan.draws().len();
        let next = AtomicUsize::new(0);
        let next_start = || Some(next.fetch_add(CHUNK, Relaxed)).filter(|start| *start < count);
        let pending_draws = Mutex::new(Vec::new());
        self.helpers.run_on_all(|| {
            let mut found = Vec::new();
            while let Some(start) = next_start() {
                for index in start..count.min(start + CHUNK) {
                    let draw = split.plan.draw(index).unwrap();
                    let is_ours = split.our_units.contains(&draw.id.unit);
                    let is_ready = self.resources.is_ready(&draw);
                    if !(is_ours && is_ready) {
                        found.push(PendingDraw {
                            draw,
                            index,
                            is_ours,
                            is_ready,
                        });
                    }
                }
            }
            pending_draws.lock().unwrap().append(&mut found);
        });
        let mut pending_draws = pending_draws.into_inner().unwrap();
        pending_draws.sort_unstable_by_key(|pending| (!pending.is_ours, pending.index));
        pending_draws
    }

    /// Returns what [`prepare`](Self::prepare) returns, and logs each reason once.
    fn find_fallbacks(
        &mut self,
        pending_draws: &[PendingDraw<'_>],
    ) -> HashMap<NodeId, DrawFallback> {
        let mut fallbacks = HashMap::new();
        for pending in pending_draws.iter().filter(|it| !it.is_ready) {
            if let Err(fallback) = self.resources.find(&pending.draw) {
                self.fallback_log.log_fallback(fallback, pending.is_ours);
                fallbacks.entry(pending.draw.id.unit).or_insert(fallback);
            }
        }
        fallbacks
    }

    /// Queues the units of the game that we could draw as well, except for those that the engine
    /// draws only in part.
    fn queue_verification(
        &mut self,
        split: &SplitPlan<'_>,
        pending_draws: &[PendingDraw<'_>],
        fallbacks: &HashMap<NodeId, DrawFallback>,
    ) {
        for pending in pending_draws.iter().filter(|pending| !pending.is_ours) {
            let unit = pending.draw.id.unit;
            if !fallbacks.contains_key(&unit) && !split.plan.lists.partly_visible.contains(&unit) {
                self.verifier.add(pending.draw.id, pending.index);
            }
        }
    }

    /// Plays the game's calls of a frame with our draws at their places among them. `parts` are
    /// those calls, cut at the markers, each with the marker before it.
    ///
    /// `engine_plan` is the plan of the frame that the engine drew, to compare its draws with, or
    /// `None` to compare nothing. The plan of `split` may be the same one moved to another time.
    /// `camera_draws` has the calls that replace each of the engine's draws in the world's view, in
    /// order, or nothing if the camera stays.
    pub fn play<'c>(
        &mut self,
        split: &SplitPlan<'_>,
        parts: impl Iterator<Item = (Option<Marker>, CommandReader<'c>)> + Clone,
        engine_plan: Option<&FramePlan>,
        camera_draws: &[Vec<u8>],
        interleaver: &mut Interleaver,
    ) {
        let markers = parts.clone().map(|(marker, _)| marker);
        let our_draws = OurDraws::new(split, &self.resources, markers);
        let verifier = &mut self.verifier;
        self.helpers.run_beside(
            || our_draws.encode_ahead(),
            || {
                let mut encoder = DrawEncoder::new();
                let mut chunks = our_draws.chunks.iter().peekable();
                let mut camera_draws = camera_draws.iter();
                for (part_index, (marker, calls)) in parts.enumerate() {
                    while let Some(chunk) = chunks.next_if(|chunk| chunk.part_index == part_index) {
                        chunk.play(&mut encoder, interleaver);
                    }
                    for command in calls {
                        if let Some(plan) = engine_plan
                            && let Some(draw) = EngineDraw::new(marker, &command, interleaver)
                        {
                            verifier.compare(plan, &self.resources, &draw);
                        }
                        if marker.is_some()
                            && command.is_draw()
                            && let Some(draw) = camera_draws.next()
                        {
                            CommandReader(draw).for_each(|command| interleaver.play(&command));
                        } else {
                            interleaver.play(&command);
                        }
                    }
                }
                chunks.for_each(|chunk| chunk.play(&mut encoder, interleaver));
                interleaver.restore_game_state();
            },
        );
    }

    /// Ends the comparison of a frame that was played, and returns what has changed about who draws
    /// which unit. `fallbacks` are those of [`prepare`](Self::prepare).
    ///
    /// First come the verified meshes, then the verified units, then what the game has to draw from
    /// now on: our units with a fallback, and the plan's own fallbacks that the last frame did not
    /// have, or all of them after a sweep.
    pub fn take_ownership_changes(
        &mut self,
        split: &SplitPlan<'_>,
        fallbacks: &HashMap<NodeId, DrawFallback>,
    ) -> Vec<OwnershipChange> {
        let outcome = self.verifier.take_outcome(split.plan);
        for mismatch in &outcome.mismatches {
            self.fallback_log.log_mismatch(mismatch);
        }
        FAILED_COMPARISONS.fetch_add(outcome.mismatches.len() as u64, Relaxed);
        let mut changes = Vec::new();
        for mesh in outcome.verified_meshes {
            changes.push(OwnershipChange::MeshVerified(mesh));
        }
        for unit in outcome.verified_units {
            changes.push(OwnershipChange::UnitVerified(unit));
        }
        for unit in fallbacks.keys() {
            if split.our_units.contains(unit) {
                changes.push(OwnershipChange::Returned(*unit));
            }
        }
        let plan_fallbacks = split.plan.lists.fallbacks.iter().map(|it| it.node);
        let known_fallbacks = replace(&mut self.plan_fallbacks, plan_fallbacks.collect());
        for node in self.plan_fallbacks.difference(&known_fallbacks) {
            changes.push(OwnershipChange::Returned(*node));
        }
        changes
    }
}
