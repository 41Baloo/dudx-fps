#![forbid(unsafe_code)]

mod command_types;
mod device_state;
mod encoding;
mod object_address;

pub use command_types::*;
pub use device_state::{DeviceState, DrawState, ShaderStage};
pub use encoding::{CommandReader, Encode};
pub use object_address::ObjectAddress;
/// An `f32` that may lie at any address.
pub use zerocopy::little_endian::F32;
