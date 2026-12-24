//! What performance_101 needs inside the game: hooks, a reader for the game's memory, the log, our
//! threads and the shutdown.
//!
//! [`hook_site!`] declares a hook on a method of the engine: a [`HookSet`] puts it into the vtables that
//! the engine's `Method` lists, a [`VtableCopy`] into a copy of the node class's vtable for chosen nodes.
//! Each of these hooks belongs to a [`Feature`]. A [`ComMethodHook`] is for a method of Direct3D,
//! and [`HookSite::hook_import`] for a function that the client imports.
//! [`ClientChanges`] tells another add-on what is hooked in the client. [`Live`] holds what was found
//! of the engine in this process. [`Game`] and [`Walker`] prove that their thread may read the game's
//! memory, and deref to the reader, [`GameMemory`]. A [`Session`] stops our threads at the shutdown.

mod address;
mod class;
mod cores;
mod engine;
mod feature;
mod game;
mod hook;
mod live;
mod loaded_module;
mod log;
mod memory;
mod private_heap;
mod scope;
mod session;
mod system_d3d9;
#[cfg(feature = "testing")]
pub mod testing;
mod worker_pool;

pub use address::Address;
pub use class::{Class, ClassCache, ClassError, ClassName};
pub use cores::WorkerCores;
pub use engine::EngineError;
pub use feature::Feature;
pub use game::{Game, Walker};
pub use hook::{
    ClientChanges, ComMethodHook, Decision, FeatureHooks, HookError, HookSet, HookSite, MethodHook,
    Override, TableCopy, VtableCopy,
};
pub use live::Live;
pub use loaded_module::{FunctionAddress, LoadedModule};
pub use log::Log;
pub use memory::{GameMemory, MemoryError};
pub use private_heap::PrivateHeap;
pub use scope::Scope;
pub use session::{DllEntry, Session, Shutdown, StopSignal};
pub use system_d3d9::SystemD3d9;
pub use worker_pool::WorkerPool;

/// Our name in the log, and the name of the folder that holds it.
pub const PRODUCT: &str = "performance_101";
