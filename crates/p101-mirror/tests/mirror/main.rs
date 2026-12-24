#![forbid(unsafe_code)]

mod camera_registers;
mod constants;
mod culling;
mod edits;
mod extrapolation;
mod fallback;
mod live;
mod meshes;
mod order;
mod particles;
mod stream;
mod test_scene;
mod units;

use p101_mirror::plan::{FallbackReasons, FramePlan};
use p101_scene::stream::NodeId;

fn drawn_meshes(plan: &FramePlan) -> Vec<NodeId> {
    plan.draws().map(|draw| draw.mesh).collect()
}

/// Checks which meshes the plan draws, and which nodes it leaves to the game for which reasons.
#[track_caller]
fn assert_plan(plan: &FramePlan, meshes: &[NodeId], fallbacks: &[(NodeId, FallbackReasons)]) {
    assert_eq!(drawn_meshes(plan), meshes);
    let found = plan.lists.fallbacks.iter();
    let found: Vec<_> = found.map(|it| (it.node, it.reasons)).collect();
    assert_eq!(found, fallbacks);
}

/// Returns why a mesh is left to the game, or no reason if the plan draws it.
#[track_caller]
fn fallback_reasons(plan: &FramePlan, mesh: NodeId) -> FallbackReasons {
    let mut fallbacks = plan.lists.fallbacks.iter();
    let Some(fallback) = fallbacks.find(|fallback| fallback.node == mesh) else {
        assert!(drawn_meshes(plan).contains(&mesh));
        return FallbackReasons::empty();
    };
    fallback.reasons
}

fn x_of(plan: &FramePlan, mesh: NodeId) -> f32 {
    let draw = plan.draws().find(|draw| draw.mesh == mesh);
    draw.unwrap().world.translation[0]
}
