//! The Direct3D calls of a frame as bytes, for the draw thread.
//!
//! Each [`Command`] is a header, its fields and, if it has one, its list. [`CommandReader`] reads
//! them back, and `DeviceState` holds the settings that they leave the device with. The structs
//! are packed, so that a command can be read where it lies.

#![forbid(unsafe_code)]

mod command_types;
mod device_state;
mod encoding;
mod object_address;

pub use command_types::*;
pub use device_state::{DeviceState, DrawState, ShaderStage};
pub use encoding::{CommandReader, Encode};
pub use object_address::ObjectAddress;
/// The `f32` for the lists of a command, which may lie at any address.
pub use zerocopy::little_endian::F32;
