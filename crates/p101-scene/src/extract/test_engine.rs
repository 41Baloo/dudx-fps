//! The test engine: a scene in memory in the layouts of the game, the engine's methods that edit it, and
//! a walk that works out where each node is.

#![expect(
    clippy::not_unsafe_ptr_arg_deref,
    reason = "what a test makes stays until its process ends"
)]

mod extra_data;
mod game;
mod memory;
mod meshes;
mod methods;
mod nodes;
mod objects;
mod shaders;
mod streams;
mod walk;

pub use game::TestGame;
pub use meshes::TestMesh;
pub use methods::fake_function;
pub use objects::TestObject;
pub use shaders::compile_shader;
pub use walk::SceneNodes;

use p101_engine::{FieldOffset, abi::Plain};

/// Reads and writes a field of an object that a test has made. Panics if the object is null.
pub trait FieldAccess<T, V> {
    fn get(&self, owner: *mut T) -> V;
    fn set(&self, owner: *mut T, value: V);
}

impl<T, V> FieldAccess<T, V> for FieldOffset<T, V> {
    fn get(&self, owner: *mut T) -> V {
        unsafe { self.address_in(owner).unwrap().read_unaligned() }
    }

    fn set(&self, owner: *mut T, value: V) {
        unsafe { self.address_in(owner).unwrap().write_unaligned(value) }
    }
}

/// Reads and writes a value of the game through a pointer. Panics if the pointer is null.
pub trait StructAccess<T> {
    fn get(self) -> T;
    fn set(self, value: T);
    /// Changes a copy of the value and writes that back whole.
    fn edit(self, change: impl FnOnce(&mut T));
}

impl<T: Plain> StructAccess<T> for *mut T {
    fn get(self) -> T {
        assert!(!self.is_null());
        unsafe { self.read_unaligned() }
    }

    fn set(self, value: T) {
        assert!(!self.is_null());
        unsafe { self.write_unaligned(value) }
    }

    fn edit(self, change: impl FnOnce(&mut T)) {
        let mut value = self.get();
        change(&mut value);
        self.set(value);
    }
}
