use crate::extract::fallback::MeshFallback;
use arrayvec::ArrayVec;
use p101_engine::abi::Plain;
use p101_hooks::{GameMemory, MemoryError};
use std::{
    slice::{from_raw_parts, from_ref},
    sync::atomic::{AtomicU64, Ordering::Acquire},
};

/// A piece of the game's memory, or one of our counters, with what it held when it was read.
#[derive(Clone, Copy)]
enum WatchedValue {
    OneByte(*const [u8; 1], [u8; 1]),
    TwoBytes(*const [u8; 2], [u8; 2]),
    FourBytes(*const [u8; 4], [u8; 4]),
    EightBytes(*const [u8; 8], [u8; 8]),
    HashedWords {
        first: *const [u8; 8],
        count: u32,
        hash: u64,
    },
    Counter(&'static AtomicU64, u64),
}

impl WatchedValue {
    /// Returns a value for as many of the first bytes as one can hold, and the rest of them, or `None` if
    /// there are none.
    fn split_first(address: *const u8, bytes: &[u8]) -> Option<(Self, &[u8])> {
        let (words, after_words) = bytes.as_chunks::<8>();
        if words.len() > 1 {
            let value = Self::HashedWords {
                first: address.cast(),
                count: words.len() as u32,
                hash: words.iter().copied().fold(0, Self::hash),
            };
            Some((value, after_words))
        } else if let Some((value, rest)) = bytes.split_first_chunk::<8>() {
            Some((Self::EightBytes(address.cast(), *value), rest))
        } else if let Some((value, rest)) = bytes.split_first_chunk::<4>() {
            Some((Self::FourBytes(address.cast(), *value), rest))
        } else if let Some((value, rest)) = bytes.split_first_chunk::<2>() {
            Some((Self::TwoBytes(address.cast(), *value), rest))
        } else {
            let (value, rest) = bytes.split_first_chunk::<1>()?;
            Some((Self::OneByte(address.cast(), *value), rest))
        }
    }

    fn hash(previous: u64, word: [u8; 8]) -> u64 {
        const MULTIPLIER: u64 = 0x9e37_79b9_7f4a_7c15;
        (previous ^ u64::from_le_bytes(word))
            .wrapping_mul(MULTIPLIER)
            .rotate_left(29)
    }

    fn is_unchanged(self, game: GameMemory<'_>) -> Result<bool, MemoryError> {
        Ok(match self {
            Self::OneByte(address, value) => game.read(address)? == value,
            Self::TwoBytes(address, value) => game.read(address)? == value,
            Self::FourBytes(address, value) => game.read(address)? == value,
            Self::EightBytes(address, value) => game.read(address)? == value,
            Self::HashedWords { first, count, hash } => {
                let mut words = (0..count as usize).map(|index| first.wrapping_add(index));
                let add = |hash, word| Ok(Self::hash(hash, game.read(word)?));
                words.try_fold(0, add)? == hash
            }
            Self::Counter(counter, value) => counter.load(Acquire) == value,
        })
    }
}

/// Remembers what was read of the game's memory for a mesh or a shader, to tell later whether any
/// of it changed.
#[derive(Default)]
pub(super) struct ChangeDetector(ArrayVec<WatchedValue, { Self::MAX_VALUES }>);

impl ChangeDetector {
    /// Every sent mesh has room for all of them, 12 KB. The limit also ends a loop over a count that comes
    /// from the game's memory.
    const MAX_VALUES: usize = 512;

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn copy_from(&mut self, other: &Self) {
        self.0.clone_from(&other.0);
    }

    /// Watches the known fields of `value`, which was read at `address`.
    pub fn watch<T: Plain>(&mut self, address: *const T, value: &T) -> Result<(), MeshFallback> {
        let bytes = Self::as_bytes(from_ref(value));
        for range in T::known_bytes() {
            let start = address.cast::<u8>().wrapping_add(range.start);
            self.push_bytes(start, &bytes[range])?;
        }
        Ok(())
    }

    /// Watches every byte of `values`, also those between the known fields.
    pub fn watch_slice<T: Plain>(
        &mut self,
        address: *const T,
        values: &[T],
    ) -> Result<(), MeshFallback> {
        self.push_bytes(address.cast(), Self::as_bytes(values))
    }

    pub fn watch_counter(
        &mut self,
        counter: &'static AtomicU64,
        value: u64,
    ) -> Result<(), MeshFallback> {
        self.push(WatchedValue::Counter(counter, value))
    }

    fn as_bytes<T: Plain>(values: &[T]) -> &[u8] {
        unsafe { from_raw_parts(values.as_ptr().cast(), size_of_val(values)) }
    }

    /// Returns whether everything watched is as it was; a failed read counts as a change. Reads in
    /// the same order as before, so that a changed pointer is never followed.
    pub fn is_unchanged(&self, game: GameMemory<'_>) -> bool {
        let is_unchanged = game.batch(|game| {
            for value in &self.0 {
                if !value.is_unchanged(game)? {
                    return Ok(false);
                }
            }
            Ok::<_, MemoryError>(true)
        });
        is_unchanged.unwrap_or(false)
    }

    fn push_bytes(&mut self, mut address: *const u8, mut bytes: &[u8]) -> Result<(), MeshFallback> {
        while let Some((value, rest)) = WatchedValue::split_first(address, bytes) {
            self.push(value)?;
            address = address.wrapping_add(bytes.len() - rest.len());
            bytes = rest;
        }
        Ok(())
    }

    fn push(&mut self, value: WatchedValue) -> Result<(), MeshFallback> {
        let pushed = self.0.try_push(value);
        pushed.map_err(|_| MeshFallback::TooManyWatchedValues)
    }
}
