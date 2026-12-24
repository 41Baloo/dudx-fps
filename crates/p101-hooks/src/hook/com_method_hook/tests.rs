use super::*;
use std::{
    mem::transmute,
    ptr::null_mut,
    sync::atomic::{AtomicPtr, Ordering::SeqCst},
};

type Method = unsafe extern "system-unwind" fn(*mut c_void, u32) -> u32;

static HOOK: ComMethodHook<Method, 2> =
    unsafe { ComMethodHook::new(size_of::<usize>(), [negate::<0>, negate::<1>]) };

unsafe extern "system-unwind" fn negate<const INDEX: usize>(this: *mut c_void, value: u32) -> u32 {
    !unsafe { HOOK.original::<INDEX>()(this, value) }
}

unsafe extern "system-unwind" fn add<const N: u32>(_: *mut c_void, value: u32) -> u32 {
    value + N
}

/// The hook is on the second method.
struct Vtable([AtomicPtr<c_void>; 2]);

impl Vtable {
    const fn new(method: Method) -> Self {
        Self([
            AtomicPtr::new(null_mut()),
            AtomicPtr::new(method as *mut c_void),
        ])
    }

    fn method(&self) -> Method {
        unsafe { transmute(self.0[1].load(SeqCst)) }
    }

    fn call(&self, value: u32) -> u32 {
        unsafe { self.method()(null_mut(), value) }
    }

    /// Hooks the class of an object that has this vtable.
    fn install(&self) -> Result<(), HookError> {
        let mut object: *const Self = self;
        unsafe { HOOK.install((&raw mut object).cast()) }
    }
}

#[test]
fn replacements_find_methods_of_their_classes() {
    static CLASSES: [Vtable; 3] = [
        Vtable::new(add::<1>),
        Vtable::new(add::<2>),
        Vtable::new(add::<3>),
    ];
    let [first, second, third] = &CLASSES;
    for class in [first, second, second] {
        class.install().unwrap();
    }
    let copy = Vtable::new(first.method());
    assert_eq!(
        [first, second, &copy].map(|class| class.call(5)),
        [!6, !7, !6]
    );
    assert!(matches!(
        third.install(),
        Err(HookError::TooManyOriginals(_))
    ));
    assert_eq!(third.call(5), 8);
}

#[test]
fn leaves_vtables_of_other_programs_alone() {
    static CLASS: Vtable = Vtable::new(add::<1>);
    let on_heap = Box::new(Vtable::new(add::<1>));
    assert!(matches!(
        on_heap.install(),
        Err(HookError::ForeignVtable(_))
    ));
    assert_eq!(on_heap.call(5), 6);

    let foreign_method = (&raw const *on_heap).cast_mut().cast();
    CLASS.0[1].store(foreign_method, SeqCst);
    let result = CLASS.install();
    assert!(matches!(
        result,
        Err(HookError::ForeignFunction { index: 1, .. })
    ));
    assert_eq!(CLASS.0[1].load(SeqCst), foreign_method);
}
