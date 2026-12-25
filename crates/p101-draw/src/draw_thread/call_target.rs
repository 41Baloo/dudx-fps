use p101_hooks::Scope;
use std::{cell::Cell, thread};
use windows::Win32::UI::WindowsAndMessaging::{MSG, PM_NOREMOVE, PM_QS_SENDMESSAGE, PeekMessageW};

thread_local! {
    static CURRENT: Cell<CallTarget> = const { Cell::new(CallTarget::Loop) };
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum CallTarget {
    #[default]
    Loop,
    Direct3D,
    /// For calls of a window procedure while its thread waits for another one.
    Direct3DWithoutReset,
}

impl CallTarget {
    pub fn current() -> Self {
        CURRENT.get()
    }

    pub fn enter(self) -> Scope<Self> {
        Scope::enter(&CURRENT, self)
    }

    pub fn run_direct<R>(work: impl FnOnce() -> R) -> R {
        let _target = (Self::current() == Self::Loop).then(|| Self::Direct3D.enter());
        work()
    }

    /// Direct3D on the draw thread may wait for an answer of this thread's windows.
    #[cold]
    pub fn answer_messages() {
        let _target = Self::Direct3DWithoutReset.enter();
        let mut message = MSG::default();
        let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE) };
        thread::yield_now();
    }
}
