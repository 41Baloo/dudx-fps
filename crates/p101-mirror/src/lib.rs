//! The mirror: our copy of the game's scene. It applies the records of the stream and computes a
//! [`plan::FramePlan`] of the newest frame, on several threads.

#![forbid(unsafe_code)]

pub mod live;
pub mod plan;

mod blob_queue;
mod frame;
mod hierarchy;
mod mirror;
mod scene;
mod transform;

pub use mirror::Mirror;
