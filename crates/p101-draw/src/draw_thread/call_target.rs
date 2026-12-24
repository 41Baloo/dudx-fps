use p101_hooks::Scope;
use std::{cell::Cell, thread};
use windows::Win32::UI::WindowsAndMessaging::{MSG, PM_NOREMOVE, PM_QS_SENDMESSAGE, PeekMessageW};

thread_local! {
    static CURRENT: Cell<CallTarget> = const { Cell::new(CallTarget::Loop) };
}

/// Where the device calls of this thread go at the moment.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum CallTarget {
    /// To the running loop, or to Direct3D if there is none.
    #[default]
    Loop,
    /// To Direct3D. We make them, or Direct3D or an add-on does inside a call of ours.
    Direct3D,
    /// To Direct3D, but the device cannot be reset. A window procedure makes them while its thread
    /// waits for another one.
    Direct3DWithoutReset,
}

impl CallTarget {
    pub fn current() -> Self {
        CURRENT.get()
    }

    /// Makes this the target until the guard is dropped.
    pub fn enter(self) -> Scope<Self> {
        Scope::enter(&CURRENT, self)
    }

    /// Runs work whose device calls go to Direct3D. Where a reset is refused, it stays refused.
    pub fn run_direct<R>(work: impl FnOnce() -> R) -> R {
        let _target = (Self::current() == Self::Loop).then(|| Self::Direct3D.enter());
        work()
    }

    /// Lets the windows of this thread answer the messages that other threads have sent them, then
    /// lets another thread run. Direct3D on the draw thread may wait for such an answer.
    #[cold]
    pub fn answer_messages() {
        let _target = Self::Direct3DWithoutReset.enter();
        let mut message = MSG::default();
        let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE) };
        thread::yield_now();
    }
}
