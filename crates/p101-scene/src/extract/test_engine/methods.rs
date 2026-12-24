use super::{FieldAccess, StructAccess, TestGame};
use p101_engine::{
    Engine, Function, Method, NodeLayout,
    abi::{ChildArray, Node, Vtable, mesh::DataStream},
};
use p101_hooks::GameMemory;
use std::{ptr::null_mut, sync::atomic::AtomicPtr, thread};

/// Calls the engine's methods that edit children and buffers as the game does, through the vtable of the
/// object, so that our hooks run. The ones `without_hook` call the engine directly.
impl TestGame {
    /// Replaces the methods that edit child lists and buffers by ours, which run without the client.
    pub fn replace_edits(engine: &mut Engine) {
        let nodes = &mut engine.node;
        Self::replace(&mut nodes.attach_child, Self::attach_child);
        Self::replace(&mut nodes.set_child_at, Self::set_child_at);
        Self::replace(&mut nodes.detach_child, Self::detach_child);
        Self::replace(&mut nodes.detach_child_at, Self::detach_child_at);
        Self::replace(&mut nodes.switch_detach, Self::detach_child);
        Self::replace(&mut nodes.switch_detach_at, Self::detach_child_at);
        Self::replace(&mut nodes.reserve_children, Self::reserve_children);
        let streams = &mut engine.data_stream;
        Self::replace(&mut streams.delete, Self::delete_stream);
        Self::replace(&mut streams.unlock_mutable, Self::unlock_stream);
        Self::replace(&mut streams.unlock_static, Self::unlock_stream);
        Self::replace(&mut streams.unlock_counted, Self::unlock_stream);
    }

    /// Puts our function in place of the client's method in all its vtables, before a hook is installed.
    pub fn replace<T, F: Copy, const N: usize>(method: &mut Method<T, F, N>, function: F) {
        method.target = fake_function(function);
        for vtable in &method.vtables {
            method.slot.set(vtable.address(), Some(function));
        }
    }

    fn method_of<T: 'static, F, const N: usize>(method: &Method<T, F, N>, object: *mut T) -> F {
        method
            .slot
            .get(object.cast::<*mut Vtable<T>>().get())
            .unwrap()
    }

    pub fn delete_buffer(&self, stream: *mut DataStream) {
        let delete = Self::method_of(&self.engine.data_stream.delete, stream);
        unsafe { delete(stream) };
    }

    /// Ends a write as the game does, with its plain write lock.
    pub fn unlock(&self, stream: *mut DataStream) {
        const WRITE_LOCK: u8 = 1 << 1;
        let unlock = Self::method_of(&self.engine.data_stream.unlock_mutable, stream);
        unsafe { unlock(stream, WRITE_LOCK) };
    }

    /// Adds the child at the end.
    pub fn attach(&self, parent: *mut Node, child: *mut Node) {
        let attach = Self::method_of(&self.engine.node.attach_child, parent);
        unsafe { attach(parent, child, 0) }
    }

    /// Puts the child into the first empty slot, or at the end if there is none.
    pub fn attach_in_hole(&self, parent: *mut Node, child: *mut Node) {
        let attach = Self::method_of(&self.engine.node.attach_child, parent);
        unsafe { attach(parent, child, 1) }
    }

    pub fn detach(&self, parent: *mut Node, child: *mut Node) {
        let detach = Self::method_of(&self.engine.node.detach_child, parent);
        unsafe { detach(parent, null_mut(), child) };
    }

    pub fn detach_at(&self, parent: *mut Node, slot: u16) {
        let detach = Self::method_of(&self.engine.node.detach_child_at, parent);
        unsafe { detach(parent, null_mut(), slot.into()) };
    }

    pub fn set_at(&self, parent: *mut Node, slot: u16, child: *mut Node) {
        let set_at = Self::method_of(&self.engine.node.set_child_at, parent);
        unsafe { set_at(parent, null_mut(), slot.into(), child) };
    }

    pub fn reserve(parent: *mut Node, capacity: u16) {
        let reserve = Self::method_of(&Self::node_layout().reserve_children, parent);
        unsafe { reserve(parent, capacity.into()) };
    }

    pub fn attach_on_other_thread(&self, parent: *mut Node, child: *mut Node) {
        let attach = Self::method_of(&self.engine.node.attach_child, parent);
        let [parent, child] = [parent, child].map(AtomicPtr::new);
        thread::scope(|scope| {
            scope.spawn(move || unsafe { attach(parent.into_inner(), child.into_inner(), 0) });
        });
    }

    pub fn attach_without_hook(&self, parent: *mut Node, child: *mut Node) {
        unsafe { Self::attach_child(parent, child, 0) }
    }

    pub fn detach_without_hook(&self, parent: *mut Node, child: *mut Node) {
        unsafe { Self::detach_child(parent, null_mut(), child) };
    }

    pub fn child_array(parent: *mut Node) -> ChildArray {
        Self::node_layout().children.get(parent)
    }

    pub fn child(parent: *mut Node, slot: u16) -> *mut Node {
        let children = Self::child_array(parent);
        if slot < children.len {
            unsafe { children.items.add(slot.into()).read() }
        } else {
            null_mut()
        }
    }

    fn node_layout() -> &'static NodeLayout {
        &unsafe { GameMemory::assume_unchanged() }.engine().node
    }

    fn slot_of(parent: *mut Node, child: *mut Node) -> Option<u16> {
        (0..Self::child_array(parent).len).find(|&slot| Self::child(parent, slot) == child)
    }

    fn leave_parent(child: *mut Node) {
        if !child.is_null() {
            let layout = Self::node_layout();
            let parent = layout.parent.get(child);
            if !parent.is_null() {
                let detach = Self::method_of(&layout.detach_child, parent);
                unsafe { detach(parent, null_mut(), child) };
            }
        }
    }

    fn set_child(parent: *mut Node, slot: u16, child: *mut Node) {
        let layout = Self::node_layout();
        if slot >= Self::child_array(parent).capacity {
            let capacity = slot.saturating_mul(2).max(8);
            unsafe { Self::reserve_children(parent, capacity.into()) };
        }
        let mut children = Self::child_array(parent);
        assert!(slot < children.capacity);
        let old = unsafe { children.items.add(slot.into()).replace(child) };
        if !old.is_null() {
            layout.parent.set(old, null_mut());
            children.non_null_count -= 1;
        }
        if !child.is_null() {
            layout.parent.set(child, parent);
            children.non_null_count += 1;
            children.len = children.len.max(slot + 1);
        }
        layout.children.set(parent, children);
    }

    unsafe extern "system-unwind" fn delete_stream(_: *mut DataStream) {}

    unsafe extern "system-unwind" fn unlock_stream(stream: *mut DataStream, _: u8) {
        unsafe { (*stream).is_locked = 0 };
    }

    unsafe extern "system-unwind" fn attach_child(
        parent: *mut Node,
        child: *mut Node,
        fills_hole: u8,
    ) {
        if child.is_null() {
            return;
        }
        Self::leave_parent(child);
        let hole = (fills_hole != 0).then(|| Self::slot_of(parent, null_mut()));
        let slot = hole.flatten().unwrap_or(Self::child_array(parent).len);
        Self::set_child(parent, slot, child);
    }

    unsafe extern "system-unwind" fn set_child_at(
        parent: *mut Node,
        out: *mut *mut Node,
        slot: u32,
        child: *mut Node,
    ) -> *mut *mut Node {
        Self::leave_parent(child);
        Self::set_child(parent, slot as u16, child);
        out
    }

    unsafe extern "system-unwind" fn detach_child(
        parent: *mut Node,
        out: *mut *mut Node,
        child: *mut Node,
    ) -> *mut *mut Node {
        match Self::slot_of(parent, child) {
            Some(slot) => unsafe { Self::detach_child_at(parent, out, slot.into()) },
            None => out,
        }
    }

    unsafe extern "system-unwind" fn detach_child_at(
        parent: *mut Node,
        out: *mut *mut Node,
        slot: u32,
    ) -> *mut *mut Node {
        let slot = slot as u16;
        Self::set_child(parent, slot, null_mut());
        let mut children = Self::child_array(parent);
        if slot + 1 == children.len {
            children.len = slot;
            Self::node_layout().children.set(parent, children);
        }
        out
    }

    unsafe extern "system-unwind" fn reserve_children(parent: *mut Node, capacity: u32) -> u8 {
        let old = Self::child_array(parent);
        let capacity = capacity as u16;
        if capacity <= old.capacity {
            return 0;
        }
        let mut items = vec![null_mut(); capacity.into()];
        let used = usize::from(old.len);
        items[..used].copy_from_slice(unsafe { std::slice::from_raw_parts(old.items, used) });
        unsafe { old.items.write_bytes(0xdd, old.capacity.into()) };
        let children = ChildArray {
            items: items.leak().as_mut_ptr(),
            capacity,
            ..old
        };
        Self::node_layout().children.set(parent, children);
        1
    }
}

/// Returns a function of ours as one of the client.
pub fn fake_function<F: Copy>(function: F) -> Function<F> {
    const { assert!(size_of::<F>() == size_of::<Function<F>>()) }
    unsafe { std::mem::transmute_copy(&function) }
}
