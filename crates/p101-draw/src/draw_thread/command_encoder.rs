mod buffer_locks;
mod object_table;

pub(super) use buffer_locks::LockRange;
pub(super) use object_table::ObjectTable;

use super::command_buffer::CommandBuffer;
use crate::{
    SharedDevice,
    commands::{Clear, Command, DeviceState, IndexData, ObjectAddress, Rect, VertexData},
    device::SharedObject,
    saved_state::SavedState,
};
use buffer_locks::BufferLocks;
use hashbrown::HashMap;
use p101_hooks::HookError;
use std::{
    ffi::c_void,
    mem::replace,
    panic::Location,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};
use windows::{
    Win32::Graphics::Direct3D9::{D3DCLEAR_STENCIL, D3DCLEAR_TARGET, D3DCLEAR_ZBUFFER},
    core::IUnknown,
};

#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    #[error("an argument is missing")]
    MissingArgument,
    #[error("it sets a state that the draw thread does not track")]
    UntrackedState,
    #[error("lock reads a buffer of {length} bytes: {range}")]
    LockReads { range: LockRange, length: u32 },
    #[error("lock may keep old contents of a buffer of {length} bytes: {range}")]
    LockKeepsContents { range: LockRange, length: u32 },
    #[error("cannot hook a buffer: {0}")]
    Hook(#[from] HookError),
    #[error("Direct3D: {source} (at {location})")]
    Direct3D {
        location: &'static Location<'static>,
        #[source]
        source: windows::core::Error,
    },
}

impl From<windows::core::Error> for EncodeError {
    #[track_caller]
    fn from(source: windows::core::Error) -> Self {
        let location = Location::caller();
        Self::Direct3D { location, source }
    }
}

pub struct CommandEncoder {
    pub loop_id: u32,
    /// The settings that the device will have once all encoded calls are played.
    pub state: Box<DeviceState>,
    pub commands: CommandBuffer,
    pub objects: ObjectTable,
    /// Those the game has created in this loop, by their elements without `D3DDECL_END`.
    pub declarations: HashMap<Vec<[u8; 8]>, SharedObject<IUnknown>>,
    pub buffer_locks: BufferLocks,
    target_size: [u32; 2],
}

impl CommandEncoder {
    pub fn new(device: &SharedDevice, target_size: [u32; 2]) -> Result<Self, EncodeError> {
        static NEXT_LOOP_ID: AtomicU32 = AtomicU32::new(1);
        let mut commands = CommandBuffer::default();
        commands.begin_frame();
        let mut objects = ObjectTable::new(device.clone());
        let bound = SavedState::read::<EncodeError>(device)?;
        for object in &bound.objects {
            objects.track(object, &mut commands.new_objects)?;
        }
        Ok(Self {
            loop_id: NEXT_LOOP_ID.fetch_add(1, Relaxed),
            state: bound.state,
            commands,
            objects,
            declarations: HashMap::new(),
            buffer_locks: BufferLocks::default(),
            target_size,
        })
    }

    #[inline]
    pub fn address_of(&mut self, object: Option<&IUnknown>) -> Result<ObjectAddress, EncodeError> {
        let Some(object) = object else {
            return Ok(ObjectAddress::NONE);
        };
        self.objects.track(object, &mut self.commands.new_objects)?;
        Ok(ObjectAddress::of(object))
    }

    #[inline(always)]
    pub fn encode(&mut self, command: &Command<'_>) -> Result<(), EncodeError> {
        let is_needed = match command {
            Command::BeginScene(_) | Command::EndScene(_) => true,
            Command::Clear(clear, rects) => {
                if self.is_full_clear(clear, rects) {
                    self.commands.starts_with_clear.get_or_insert(true);
                }
                true
            }
            draw if draw.is_draw() => {
                self.commands.starts_with_clear.get_or_insert(false);
                true
            }
            setting => (self.state.apply(setting)).ok_or(EncodeError::UntrackedState)?,
        };
        if is_needed {
            self.commands.push(command);
        }
        Ok(())
    }

    fn is_full_clear(&self, clear: &Clear, rects: &[Rect]) -> bool {
        const ALL_FLAGS: i32 = D3DCLEAR_TARGET | D3DCLEAR_ZBUFFER | D3DCLEAR_STENCIL;
        let [width, height] = self.target_size;
        let full_target = Rect {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        clear.flags == ALL_FLAGS as u32
            && (rects.is_empty() || rects == [full_target])
            && self.state.covers_target(width, height)
    }

    /// `None` leaves the lock to Direct3D. A lock that may need old bytes can end the loop.
    pub fn lock(
        &mut self,
        buffer: *mut c_void,
        range: LockRange,
    ) -> Result<Option<*mut u8>, EncodeError> {
        let Some((buffer, info)) = self.objects.buffer_mut(buffer) else {
            return Ok(None);
        };
        let played = info.record_lock(range)?;
        Ok(played.map(|range| self.buffer_locks.lock(buffer, range)))
    }

    pub fn unlock(&mut self, buffer: *mut c_void) -> bool {
        let Some((buffer, info)) = self.objects.buffer_mut(buffer) else {
            return false;
        };
        self.buffer_locks.unlock(buffer, |lock| {
            let LockRange { offset, flags, .. } = lock.range;
            let bytes = lock.bytes();
            if info.is_index_buffer {
                let data = IndexData {
                    buffer,
                    offset,
                    flags,
                };
                self.commands.push(&Command::IndexData(&data, bytes));
            } else {
                let data = VertexData {
                    buffer,
                    offset,
                    flags,
                };
                self.commands.push(&Command::VertexData(&data, bytes));
            }
        })
    }

    pub fn save(&self) -> SavedState {
        let bound = self.state.draw_state.bound_objects();
        SavedState {
            state: self.state.clone(),
            objects: bound
                .filter_map(|bound| self.objects.share(bound))
                .collect(),
        }
    }

    pub fn restore(&mut self, saved: &SavedState) -> Result<(), EncodeError> {
        let commands = &mut self.commands;
        for object in &saved.objects {
            self.objects.track(object, &mut commands.new_objects)?;
        }
        let push = |command: Command<'_>| commands.push(&command);
        self.state.change_to(&saved.state, push);
        Ok(())
    }

    pub fn finish_frame(&mut self, mut next: CommandBuffer) -> CommandBuffer {
        self.objects
            .release_unused(&self.state.draw_state, &mut self.commands);
        next.begin_frame();
        replace(&mut self.commands, next)
    }
}
