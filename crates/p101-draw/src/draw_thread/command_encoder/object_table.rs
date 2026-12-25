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

/// Keeps each object alive, and so its address its own, until the game and all frames let go of it.
pub struct ObjectTable {
    device: SharedDevice,
    objects: HashMap<ObjectAddress, TrackedObject>,
    sweep: VecDeque<ObjectAddress>,
}

struct TrackedObject {
    /// State blocks share it: a `Release` of their own would wait for the device's lock.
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

    pub fn share(&self, object: ObjectAddress) -> Option<Arc<SharedObject<IUnknown>>> {
        Some(self.objects.get(&object)?.object.clone())
    }

    pub fn buffer_mut(&mut self, buffer: *mut c_void) -> Option<(ObjectAddress, &mut BufferInfo)> {
        let (address, tracked) = self.objects.get_key_value_mut(&buffer.addr())?;
        Some((*address, tracked.buffer.as_mut()?))
    }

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
    fn is_only_ours(&self, released_objects: &mut Vec<SharedObject<IUnknown>>) -> bool {
        /// The table's, the draw thread's or a command buffer's, and the new one.
        const OUR_REFERENCES: u32 = 3;
        let (object, count) = self.object.clone_and_count();
        released_objects.push(object);
        count == OUR_REFERENCES && Arc::strong_count(&self.object) == 1
    }
}
