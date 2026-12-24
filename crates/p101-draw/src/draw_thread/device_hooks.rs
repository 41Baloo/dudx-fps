//! What stands between the game and Direct3D: our vtable of the device, state blocks of ours, and
//! hooks on the buffers and on the back buffer.
//!
//! `device_creation` gives the game's device our vtable. `device_vtable` lists every method of the device
//! and what becomes of a call. `device_methods` has those that do more than hand their call on.

mod arguments;
mod back_buffer;
mod buffer_hooks;
mod device_creation;
mod device_methods;
mod device_vtable;
mod forward;
mod state_block;
#[cfg(feature = "testing")]
mod test_present;

pub(super) use back_buffer::BackBuffer;
pub(super) use buffer_hooks::hook_buffer_class;
#[cfg(feature = "testing")]
pub(crate) use device_creation::GAME_WINDOW_CLASS;
pub use device_creation::has_game_window_class;
pub(super) use device_creation::hook_device_creation;
#[cfg(test)]
pub(super) use device_methods::D3DERR_DEVICELOST;
pub(super) use device_vtable::DeviceVtable;
#[cfg(feature = "testing")]
pub use test_present::before_present;
