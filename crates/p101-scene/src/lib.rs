//! The game's scene: reads it out of the engine, sends what changed to the mirror, and decides
//! which units we draw and which the game draws.

pub mod extract;
mod frustum;
mod simulation;
pub mod stream;
pub mod world_split;

pub use frustum::FrustumPlanes;
pub use simulation::Simulation;
