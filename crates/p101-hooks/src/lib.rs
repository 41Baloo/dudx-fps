//! What performance_101 needs inside the game: hooks, a reader of the game's memory, the log, our
//! threads and the shutdown. Begin with [`hook_site!`], which declares a hook, and [`HookSet`].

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

pub const PRODUCT: &str = "performance_101";
