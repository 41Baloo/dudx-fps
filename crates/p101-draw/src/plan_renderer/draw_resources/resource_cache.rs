use super::resource::Resource;
use crate::plan_renderer::DrawFallback;
use hashbrown::{HashMap, hash_map::Entry};
use std::hash::Hash;

/// Resources by key, each created once and shared.
pub struct ResourceCache<K>(HashMap<K, Resource>);

impl<K> Default for ResourceCache<K> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<K: Eq + Hash> ResourceCache<K> {
    pub fn get_or_try_insert_with(
        &mut self,
        key: K,
        create: impl FnOnce(&K) -> Result<Resource, DrawFallback>,
    ) -> Result<Resource, DrawFallback> {
        match self.0.entry(key) {
            Entry::Occupied(entry) => Ok(entry.get().clone()),
            Entry::Vacant(entry) => {
                let resource = create(entry.key())?;
                Ok(entry.insert(resource).clone())
            }
        }
    }

    /// Drops the resources that nothing else uses.
    pub fn remove_unused(&mut self) {
        self.0.retain(|_, resource| !resource.is_last_clone());
    }
}
