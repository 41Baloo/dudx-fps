use super::{EncodeError, buffer_locks::BufferInfo};
use crate::{
    SharedDevice,
    commands::{DrawState, ObjectAddress},
    device::SharedObject,
    draw_thread::{command_buffer::CommandBuffer, device_hooks::hook_buffer_class},
};
use hashbrown::{HashMap, hash_map::Entry};
use std::{collections::VecDeque, ffi::c_void, sync::Arc};
use windows::core::{IUnknown, Interface};

/// The objects that the device has bound at the start of the loop or that a call of the game names.
///
/// The table and the draw thread hold a reference each, so an object lives and keeps its address until
/// the game has let go of it and no frame names it any more.
pub struct ObjectTable {
    device: SharedDevice,
    objects: HashMap<ObjectAddress, TrackedObject>,
    /// The order in which [`release_unused`](Self::release_unused) looks at the objects.
    sweep: VecDeque<ObjectAddress>,
}

struct TrackedObject {
    /// State blocks share this reference. To give back one of their own, the game's thread would wait for
    /// the device's lock.
    object: Arc<SharedObject<IUnknown>>,
    buffer: Option<BufferInfo>,
}

impl ObjectTable {
    const FRAMES_PER_SWEEP: usize = 128;

    pub fn new(device: SharedDevice) -> Self {
        Self {
            device,
            objects: HashMap::new(),
            sweep: VecDeque::new(),
        }
    }

    #[inline]
    pub fn contains(&self, object: *mut c_void) -> bool {
        self.objects.contains_key(&object.addr())
    }

    /// Returns an object of the table, for a state block.
    pub fn share(&self, object: ObjectAddress) -> Option<Arc<SharedObject<IUnknown>>> {
        Some(self.objects.get(&object)?.object.clone())
    }

    /// Returns a buffer and its address in commands, or `None` if no call has named it.
    pub fn buffer_mut(&mut self, buffer: *mut c_void) -> Option<(ObjectAddress, &mut BufferInfo)> {
        let (address, tracked) = self.objects.get_key_value_mut(&buffer.addr())?;
        Some((*address, tracked.buffer.as_mut()?))
    }

    /// Keeps an object that a call names. A new one is added to `new_objects`.
    #[inline]
    pub fn track(
        &mut self,
        object: &IUnknown,
        new_objects: &mut Vec<SharedObject<IUnknown>>,
    ) -> Result<(), EncodeError> {
        if self.contains(object.as_raw()) {
            return Ok(());
        }
        self.insert(object, new_objects)
    }

    /// Adds an object. The class of a new buffer is hooked, so that the loop learns of its locks.
    #[cold]
    #[inline(never)]
    fn insert(
        &mut self,
        object: &IUnknown,
        new_objects: &mut Vec<SharedObject<IUnknown>>,
    ) -> Result<(), EncodeError> {
        let buffer = BufferInfo::from_object(object)?;
        if buffer.is_some() {
            unsafe { hook_buffer_class(object.as_raw()) }?;
        }
        let address = ObjectAddress::of(object);
        let object = self.device.share(object.clone());
        new_objects.push(object.clone());
        let object = Arc::new(object);
        self.objects
            .insert(address, TrackedObject { object, buffer });
        self.sweep.push_back(address);
        Ok(())
    }

    /// Looks at a part of the table in each frame and gives up the objects that nothing binds and
    /// nobody else owns.
    pub fn release_unused(&mut self, state: &DrawState, commands: &mut CommandBuffer) {
        for _ in 0..self.sweep.len().div_ceil(Self::FRAMES_PER_SWEEP) {
            let Some(address) = self.sweep.pop_front() else {
                return;
            };
            let mut is_unused = |tracked: &TrackedObject| {
                state.bound_objects().all(|bound| bound != address)
                    && tracked.is_only_ours(&mut commands.released_objects)
            };
            match self.objects.entry(address) {
                Entry::Occupied(entry) if is_unused(entry.get()) => {
                    let object = entry.remove().object;
                    commands.unused_objects.push(address);
                    commands.released_objects.extend(Arc::into_inner(object));
                }
                _ => self.sweep.push_back(address),
            }
        }
    }
}

impl TrackedObject {
    /// Returns whether nobody else holds a reference to the object. That takes a new one, which goes to
    /// `released_objects`.
    fn is_only_ours(&self, released_objects: &mut Vec<SharedObject<IUnknown>>) -> bool {
        /// That of the table, that of the draw thread or of a command buffer on its way there, and the
        /// new one.
        const OUR_REFERENCES: u32 = 3;
        let (object, count) = self.object.clone_and_count();
        released_objects.push(object);
        count == OUR_REFERENCES && Arc::strong_count(&self.object) == 1
    }
}
