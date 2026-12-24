use std::ops::{Deref, DerefMut};
use thunderdome::{Arena, Index};

/// A list that is visited in turn, a few entries in each update.
pub(crate) struct RoundRobin<T> {
    entries: Vec<T>,
    next: usize,
}

impl<T> RoundRobin<T> {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            entries: Vec::with_capacity(capacity),
            next: 0,
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.next = 0;
    }

    pub fn push(&mut self, entry: T) {
        self.entries.push(entry);
    }

    /// Returns the next index in turn, or `None` if the list is empty.
    pub fn next_index(&mut self) -> Option<usize> {
        if self.next >= self.entries.len() {
            self.next = 0;
        }
        let index = self.next;
        self.next += 1;
        (index < self.entries.len()).then_some(index)
    }

    /// Removes an entry and returns it. The last entry takes its place, and is next in turn if the removed one
    /// was just visited.
    pub fn remove(&mut self, index: usize) -> T {
        if index + 1 == self.next {
            self.next = index;
        }
        self.entries.swap_remove(index)
    }
}

impl<T> Deref for RoundRobin<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.entries
    }
}

impl<T> DerefMut for RoundRobin<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.entries
    }
}

/// An arena whose slots are visited in turn like [`RoundRobin`].
pub(crate) struct RoundRobinArena<T> {
    entries: Arena<T>,
    /// How many slots have had an entry since [`Self::clear`].
    slot_count: u32,
    next: u32,
}

impl<T> RoundRobinArena<T> {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            entries: Arena::with_capacity(capacity),
            slot_count: 0,
            next: 0,
        }
    }

    /// Frees the slots so that the next entries take them from the first on.
    pub fn clear(&mut self) {
        for slot in (0..self.slot_count).rev() {
            self.entries.remove_by_slot(slot);
        }
        self.slot_count = 0;
        self.next = 0;
    }

    pub fn slot_count(&self) -> u32 {
        self.slot_count
    }

    pub fn insert(&mut self, entry: T) -> Index {
        let index = self.entries.insert(entry);
        self.slot_count = self.slot_count.max(index.slot() + 1);
        index
    }

    /// Returns the index of the next slot in turn, or `None` if the slot is vacant.
    pub fn next_index(&mut self) -> Option<Index> {
        if self.next >= self.slot_count {
            self.next = 0;
        }
        let slot = self.next;
        self.next += 1;
        self.entries.get_by_slot(slot).map(|(index, _)| index)
    }
}

impl<T> Deref for RoundRobinArena<T> {
    type Target = Arena<T>;

    fn deref(&self) -> &Arena<T> {
        &self.entries
    }
}

impl<T> DerefMut for RoundRobinArena<T> {
    fn deref_mut(&mut self) -> &mut Arena<T> {
        &mut self.entries
    }
}
