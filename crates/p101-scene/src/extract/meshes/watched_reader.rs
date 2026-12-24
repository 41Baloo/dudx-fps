use super::change_detector::ChangeDetector;
use crate::extract::fallback::MeshFallback;
use p101_engine::{
    Engine, FieldOffset,
    abi::{Node, Plain, Vtable, mesh::MeshDrawState},
};
use p101_hooks::{Class, ClassCache, ClassName, GameMemory};
use std::{
    ops::Deref,
    sync::atomic::{AtomicU64, Ordering::Acquire},
};

/// A value with the address that it was read at.
pub(super) struct ReadAt<T> {
    pub address: *mut T,
    pub value: T,
}

impl<T> ReadAt<T> {
    /// Returns where a field lies in the game, and what it holds.
    pub fn field<V: Copy>(&self, select: impl FnOnce(&T) -> &V) -> (*mut V, V) {
        let field = select(&self.value);
        let offset = (&raw const *field).addr() - (&raw const self.value).addr();
        (self.address.wrapping_byte_add(offset).cast(), *field)
    }
}

impl<T> Deref for ReadAt<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

/// Reads the game's memory and has a [`ChangeDetector`] watch what was read.
pub(super) struct WatchedReader<'a> {
    /// Reads without watching, for what never changes or is watched in another way.
    pub game: GameMemory<'a>,
    pub detector: &'a mut ChangeDetector,
    pub class_names: &'a mut ClassCache<ClassName>,
    /// Holds the bytes of blobs until all of them are read, because a fault would leak a blob.
    pub bytes: &'a mut Vec<u8>,
}

impl WatchedReader<'_> {
    pub fn engine(&self) -> &'static Engine {
        self.game.engine()
    }

    pub fn with_detector<'b>(&'b mut self, detector: &'b mut ChangeDetector) -> WatchedReader<'b> {
        WatchedReader {
            game: self.game,
            detector,
            class_names: self.class_names,
            bytes: self.bytes,
        }
    }

    /// Calls `read` with a reader whose reads nobody watches.
    pub fn unwatched<T>(&mut self, read: impl FnOnce(&mut WatchedReader<'_>) -> T) -> T {
        read(&mut self.with_detector(&mut ChangeDetector::default()))
    }

    #[track_caller]
    pub fn read<T: Plain>(&mut self, address: *mut T) -> Result<T, MeshFallback> {
        let value = self.game.read(address)?;
        self.detector.watch(address, &value)?;
        Ok(value)
    }

    #[track_caller]
    pub fn read_at<T: Plain>(&mut self, address: *mut T) -> Result<ReadAt<T>, MeshFallback> {
        let value = self.read(address)?;
        Ok(ReadAt { address, value })
    }

    #[track_caller]
    pub fn read_slice<T: Plain>(
        &mut self,
        address: *mut T,
        buffer: &mut [T],
    ) -> Result<(), MeshFallback> {
        self.game.read_slice(address, buffer)?;
        self.detector.watch_slice(address, buffer)
    }

    #[track_caller]
    pub fn read_field<T, V: Plain>(
        &mut self,
        field: &FieldOffset<T, V>,
        object: *mut T,
    ) -> Result<V, MeshFallback> {
        self.read(field.address_in(object).unwrap_or_default())
    }

    /// Returns one field of an `object` that was read without watching, and watches the field.
    pub fn watch_field<T, V: Plain + Copy>(
        &mut self,
        object: &ReadAt<T>,
        select: impl FnOnce(&T) -> &V,
    ) -> Result<V, MeshFallback> {
        let (address, value) = object.field(select);
        self.detector.watch(address, &value)?;
        Ok(value)
    }

    pub fn watch_counter(&mut self, counter: &'static AtomicU64) -> Result<u64, MeshFallback> {
        let value = counter.load(Acquire);
        self.detector.watch_counter(counter, value)?;
        Ok(value)
    }

    /// Returns whether a controller changes this property over time.
    #[track_caller]
    pub fn has_controller<T>(&mut self, property: *mut T) -> Result<bool, MeshFallback> {
        let controller = &self.engine().node.property_controller;
        Ok(!self.read_field(controller, property.cast())?.is_null())
    }

    /// Returns where the draw state of a mesh lies, or null for a null mesh.
    pub fn draw_state_address(&self, game_mesh: *mut Node) -> *mut MeshDrawState {
        let draw_state = &self.engine().mesh.draw_state;
        draw_state.address_in(game_mesh.cast()).unwrap_or_default()
    }

    #[track_caller]
    pub fn read_class_name<T>(&mut self, object: *mut T) -> Result<ClassName, MeshFallback> {
        let vtable: *mut Vtable<Node> = self.read(object.cast())?;
        let class_names = &mut self.class_names;
        Ok(class_names.get_or_classify(self.game, vtable, Class::name)?)
    }
}
