//! Changes the scene of a saved client at random and compares what the mirror makes of it with what the game
//! would draw.

mod comparison;
mod fixture;
mod game;
mod mesh;
mod particle_system;
mod random_changes;

use crate::{
    stream::NodeId,
    world_split::{OwnershipChange, OwnershipChanges, WorldSplit},
};
use fixture::{Fixture, TestClock, TestFigure};
use game::{SceneNodes, StructAccess, TestGame};
use glam::{Mat3, Mat4, Vec3};
use indexmap::IndexMap;
use mesh::TestMesh;
use p101_engine::abi::{Node, Transform, mesh::*};
use p101_hooks::testing::{FieldAccess, new_object, on_game_thread};
use particle_system::TestParticleSystem;
use std::{cell::Cell, collections::HashMap, ptr::null_mut, time::Duration};

/// The mirror links this crate as a library, whose types are others than those of a test.
fn to_node_id(id: p101_scene::stream::NodeId) -> NodeId {
    NodeId::new(id.slot, id.generation)
}
