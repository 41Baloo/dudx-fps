use super::{Geometry, LightList, PipelineState};
use p101_scene::stream::LightListId;
use rpds::VectorSync;
use std::sync::Arc;

/// What the draws of a plan refer to. Plans share what stays the same.
#[derive(Clone, Debug, Default)]
pub struct Resources {
    /// Indexed by mesh.
    pub geometries: PersistentTable<Geometry>,
    pub pipeline_states: PersistentTable<Arc<PipelineState>>,
    pub(crate) light_lists: PersistentTable<LightList>,
}

impl Resources {
    /// Returns `None` if the list was released, also if another one has its slot now.
    pub(crate) fn light_list(&self, id: LightListId) -> Option<&LightList> {
        self.light_lists.get(id.index()).filter(|it| it.id == id)
    }
}

/// A table by slot. Clones share the entries that did not change.
#[derive(Clone, Debug)]
pub struct PersistentTable<T>(VectorSync<Option<T>>);

impl<T> Default for PersistentTable<T> {
    fn default() -> Self {
        Self(VectorSync::new_sync())
    }
}

impl<T> PersistentTable<T> {
    pub fn get(&self, slot: usize) -> Option<&T> {
        self.0.get(slot)?.as_ref()
    }

    pub fn set(&mut self, slot: usize, value: Option<T>) {
        if value.is_none() && self.get(slot).is_none() {
            return;
        }
        while self.0.len() <= slot {
            self.0.push_back_mut(None);
        }
        self.0.set_mut(slot, value);
    }
}
