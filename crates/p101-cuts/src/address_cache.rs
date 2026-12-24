use hashbrown::HashMap;
use std::mem::swap;

/// What a cut remembers about objects of the game, by their address. The game does not tell us when
/// it deletes one, so an entry can be that of an earlier object at the same address. It is dropped
/// once many others have been used since.
pub(crate) struct AddressCache<T, V> {
    recent: HashMap<*mut T, V>,
    older: HashMap<*mut T, V>,
}

impl<T, V> Default for AddressCache<T, V> {
    fn default() -> Self {
        Self {
            recent: HashMap::new(),
            older: HashMap::new(),
        }
    }
}

impl<T, V> AddressCache<T, V> {
    const MAX_RECENT: usize = 4096;

    pub fn get_mut(&mut self, object: *mut T) -> Option<&mut V> {
        if let Some(value) = self.older.remove(&object) {
            self.insert(object, value);
        }
        self.recent.get_mut(&object)
    }

    pub fn insert(&mut self, object: *mut T, value: V) {
        if self.recent.len() >= Self::MAX_RECENT {
            swap(&mut self.recent, &mut self.older);
            self.recent.clear();
        }
        self.older.remove(&object);
        self.recent.insert(object, value);
    }

    pub fn remove(&mut self, object: *mut T) -> Option<V> {
        let recent = self.recent.remove(&object);
        recent.or_else(|| self.older.remove(&object))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::without_provenance_mut;

    #[test]
    fn forgets_only_unused_entries() {
        type Cache = AddressCache<u8, usize>;
        const COUNT: usize = 5 * Cache::MAX_RECENT;
        let mut cache = Cache::default();
        for address in 0..COUNT {
            cache.insert(without_provenance_mut(address), address);
            assert_eq!(cache.get_mut(without_provenance_mut(0)), Some(&mut 0));
        }
        let mut remove = |address| cache.remove(without_provenance_mut(address)).is_some();
        assert!(!remove(1) && remove(COUNT - Cache::MAX_RECENT));
        assert!((0..COUNT).filter(|&address| remove(address)).count() < 2 * Cache::MAX_RECENT);
    }
}
