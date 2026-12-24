use super::{HookSet, HookSite, PointerSlot};
use crate::{Feature, testing::TestPages};

pub type TestMethod = unsafe extern "system-unwind" fn(u32) -> u32;

pub static FEATURE: Feature = Feature::new("test");

pub extern "system-unwind" fn add_one(value: u32) -> u32 {
    value + 1
}

/// A vtable of test functions.
pub struct TestVtable {
    pub pages: TestPages,
}

impl TestVtable {
    pub fn new(methods: &[TestMethod]) -> Self {
        let pages = TestPages::allocate(1);
        for (index, &method) in methods.iter().enumerate() {
            pages.write(index * 8, &(method as usize).to_ne_bytes());
        }
        Self { pages }
    }

    pub(super) fn slot(&self, index: usize) -> PointerSlot<TestMethod> {
        unsafe { PointerSlot::new(self.pages.at(index * 8)) }.unwrap()
    }

    /// Binds the site to [`add_one`], and returns the hooks for these slots.
    pub fn bind(&self, site: &'static HookSite<TestMethod>, slots: &[usize]) -> HookSet {
        let slots = slots.iter().map(|&index| self.slot(index)).collect();
        HookSet(site.bind(slots, add_one, &FEATURE))
    }

    pub fn call(&self, index: usize, value: u32) -> u32 {
        unsafe { self.slot(index).load()(value) }
    }
}
