use crate::plan_renderer::DrawFallback;

/// An entry counts only for the `S` it was made from: the plan's slot may hold another by now.
pub struct SlotTable<S, T> {
    entries: Vec<Option<Box<Entry<S, T>>>>,
}

struct Entry<S, T> {
    source: S,
    result: Result<T, DrawFallback>,
}

impl<S, T> Default for SlotTable<S, T> {
    fn default() -> Self {
        let entries = Vec::new();
        Self { entries }
    }
}

impl<S, T> SlotTable<S, T> {
    pub fn get(&self, slot: usize, is_source: impl Fn(&S) -> bool) -> Result<&T, DrawFallback> {
        match self.entries.get(slot) {
            Some(Some(entry)) if is_source(&entry.source) => {
                entry.result.as_ref().map_err(|fallback| *fallback)
            }
            _ => Err(DrawFallback::NotCreatedYet),
        }
    }

    pub fn set(&mut self, slot: usize, source: S, result: Result<T, DrawFallback>) {
        if self.entries.len() <= slot {
            self.entries.resize_with(slot + 1, || None);
        }
        let entry = Entry { source, result };
        match &mut self.entries[slot] {
            Some(old) => **old = entry,
            empty => *empty = Some(Box::new(entry)),
        }
    }

    pub fn remove(&mut self, slot: usize) {
        self.entries[slot] = None;
    }

    pub fn retain(&mut self, keep: impl Fn(usize, &S, &Result<T, DrawFallback>) -> bool) {
        for (slot, entry) in self.entries.iter_mut().enumerate() {
            entry.take_if(|entry| !keep(slot, &entry.source, &entry.result));
        }
    }
}
