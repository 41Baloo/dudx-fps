use std::{cmp::Reverse, sync::OnceLock, thread};
use windows::{
    Win32::System::{
        SystemInformation::{
            CpuSetInformation, GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION,
        },
        Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadSelectedCpuSets},
    },
    core::Error,
};

struct Core {
    cpu_set: u32,
    /// Processor group and number of the core.
    location: (u16, u8),
    /// Higher for faster cores.
    efficiency_class: u8,
    /// Higher for those that Windows favors among equally fast ones.
    scheduling_class: u8,
}

impl Core {
    /// Returns the first logical processor of each core of the PC, or none if Windows does not tell.
    fn all() -> Vec<Self> {
        const SIZE: usize = size_of::<SYSTEM_CPU_SET_INFORMATION>();
        let mut length = 0;
        let _ = unsafe { GetSystemCpuSetInformation(None, 0, &mut length, None, None) };
        let mut sets =
            vec![SYSTEM_CPU_SET_INFORMATION::default(); (length as usize).div_ceil(SIZE)];
        let capacity = (sets.len() * SIZE) as u32;
        let first = sets.as_mut_ptr();
        let is_read =
            unsafe { GetSystemCpuSetInformation(Some(first), capacity, &mut length, None, None) };
        if !is_read.as_bool() {
            return Vec::new();
        }
        let mut cores: Vec<Self> = Vec::new();
        let mut offset = 0;
        while offset + SIZE <= length as usize {
            let set = unsafe { first.byte_add(offset).read_unaligned() };
            let size = set.Size as usize;
            if !(1..=length as usize - offset).contains(&size) {
                return Vec::new();
            }
            offset += size;
            if set.Type != CpuSetInformation || size < SIZE {
                continue;
            }
            let set = unsafe { set.Anonymous.CpuSet };
            let location = (set.Group, set.CoreIndex);
            if cores.iter().all(|core| core.location != location) {
                cores.push(Self {
                    cpu_set: set.Id,
                    location,
                    efficiency_class: set.EfficiencyClass,
                    scheduling_class: unsafe { set.Anonymous2.SchedulingClass },
                });
            }
        }
        cores
    }
}

/// The processor cores for the mirror and the draw helpers, by the IDs of their CPU sets. The two
/// best cores stay free for the game.
pub struct WorkerCores(Vec<u32>);

impl WorkerCores {
    const RESERVED_FOR_GAME: usize = 2;
    const MAX: usize = 6;

    /// Returns the cores, which the first call chooses.
    pub fn get() -> &'static Self {
        static CORES: OnceLock<WorkerCores> = OnceLock::new();
        CORES.get_or_init(|| {
            let cores = Core::all();
            let core_count = cores.len();
            let chosen = Self::choose(cores);
            let count = chosen.count();
            tracing::info!(
                "start: {count} of {core_count} processor cores for the mirror and the draw helpers"
            );
            chosen
        })
    }

    fn choose(mut cores: Vec<Core>) -> Self {
        cores.sort_by_key(|core| Reverse((core.efficiency_class, core.scheduling_class)));
        let chosen = cores.iter().skip(Self::RESERVED_FOR_GAME).take(Self::MAX);
        Self(chosen.map(|core| core.cpu_set).collect())
    }

    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// Asks Windows to run the calling thread on these cores, if there are any.
    pub fn assign_current_thread(&self) {
        if self.0.is_empty() {
            return;
        }
        let is_assigned = unsafe { SetThreadSelectedCpuSets(GetCurrentThread(), &self.0) };
        if !is_assigned.as_bool() {
            let (error, thread) = (Error::from_thread(), thread::current());
            let (name, id) = (thread.name().unwrap_or_default(), unsafe {
                GetCurrentThreadId()
            });
            tracing::warn!("thread {name} ({id}) not kept on its processor cores: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_keeps_the_two_best_cores() {
        let (small, fast, favored) = ((0, 0), (1, 0), (1, 9));
        let choose = |cores: &[(u8, u8)]| {
            let core = |(cpu_set, &(efficiency_class, scheduling_class))| Core {
                cpu_set,
                location: (0, 0),
                efficiency_class,
                scheduling_class,
            };
            WorkerCores::choose((0..).zip(cores).map(core).collect()).0
        };
        let many = [
            small, fast, fast, favored, small, small, small, small, small,
        ];
        assert_eq!(choose(&many), [2, 0, 4, 5, 6, 7]);
        assert_eq!(choose(&[fast, small, small]), [2]);
        assert!(choose(&[fast]).is_empty());
    }
}
