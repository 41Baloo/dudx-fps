//! Tests that read the scene of the test engine and compare what a mirror makes of it with what the game
//! would draw. `fixture` runs the frames, `comparison` tells how a plan differs from the game's draws and
//! `particle_system` makes the mesh particles. The other modules hold the tests.
//!
//! The mirror links this crate as a library, whose `p101_scene::stream` has other types than
//! `crate::stream` in a test.

mod comparison;
mod data;
mod edits;
mod errors;
mod fallbacks;
mod figures;
mod fixture;
mod guarded_memory;
mod mirror_thread;
mod moving_nodes;
mod particle_system;
mod particles;
mod random_changes;
mod units;
mod values;

use crate::{
    extract::{
        SceneExtraction,
        error::ExtractError,
        extractor::Extractor,
        fallback::{FigureFallback, MeshFallback},
        test_engine::{FieldAccess, StructAccess, TestGame, TestMesh},
    },
    stream::NodeId,
    world_split::{FrameId, OwnershipChange, OwnershipChanges, WorldFallback, WorldSplit},
};
use fixture::{Fallback, Fixture, TestClock, TestFigure};
use glam::Vec3;
use p101_engine::abi::{Node, Transform};
use particle_system::TestParticleSystem;
use std::{
    assert_matches,
    collections::HashMap,
    ptr::{dangling_mut, null_mut},
    time::Duration,
};

impl From<p101_scene::stream::NodeId> for crate::stream::NodeId {
    fn from(id: p101_scene::stream::NodeId) -> Self {
        Self::new(id.slot, id.generation)
    }
}
