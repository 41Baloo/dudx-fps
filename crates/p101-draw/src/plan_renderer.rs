mod draw_encoder;
mod draw_fallback;
mod draw_resources;
mod fallback_log;
mod our_draws;
#[cfg(test)]
mod tests;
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

pub(crate) static FAILED_COMPARISONS: AtomicU64 = AtomicU64::new(0);

pub struct SplitPlan<'a> {
    pub plan: &'a FramePlan,
    pub our_units: &'a HashSet<NodeId>,
}

impl<'a> SplitPlan<'a> {
    pub fn our_draws(&self) -> impl Iterator<Item = PlannedDraw<'a>> {
        let draws = self.plan.draws();
        draws.filter(|draw| self.our_units.contains(&draw.id.unit))
    }
}

/// Waits for its resources or, if its unit is still the game's, to be compared.
pub struct PendingDraw<'a> {
    draw: PlannedDraw<'a>,
    index: usize,
    is_ours: bool,
    is_ready: bool,
}

/// Call `prepare`, then `play`, then `take_ownership_changes` if the loop continues.
/// Extra frames only repeat `play`.
pub struct PlanRenderer {
    resources: DrawResources,
    epoch: Option<Epoch>,
    verifier: Verifier,
    plan_fallbacks: HashSet<NodeId>,
    fallback_log: FallbackLog,
    last_sweep: Instant,
    helpers: WorkerPool,
}

impl PlanRenderer {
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

    /// Returns the units that we cannot draw in this frame, each with the first reason.
    /// `creation_budget` limits only what the game's units need.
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

    /// `engine_plan` is the plan of the frame that the engine drew, or `None` to compare nothing.
    /// `camera_draws` replace the engine's draws in the world's view, in order; empty if it stays.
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

    /// `fallbacks` are those that [`prepare`](Self::prepare) returned.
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
