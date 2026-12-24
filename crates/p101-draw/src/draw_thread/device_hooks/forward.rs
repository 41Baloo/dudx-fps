use super::device_vtable::{DeviceVtable, METHOD_NAMES};
use crate::draw_thread::{call_target::CallTarget, draw_loop::DrawLoop};
use std::ffi::c_void;

/// Implemented for the type of each method that only hands its call on to Direct3D, so that the
/// compiler writes a function for each slot of the vtable.
///
/// If `ENDS_LOOP`, the call depends on what the draw thread still has to play, so it ends the loop
/// first. Each function asks of its caller what Direct3D's does.
pub trait Forward<const SLOT: usize, const ENDS_LOOP: bool>: Sized {
    const METHOD: Self;
}

macro_rules! forward {
    ($(($($argument:ident: $type:ident),*))+) => {$(
        impl<const SLOT: usize, const ENDS_LOOP: bool, R, $($type),*> Forward<SLOT, ENDS_LOOP>
            for unsafe extern "system" fn(*mut c_void $(, $type)*) -> R
        {
            const METHOD: Self = {
                unsafe extern "system" fn method<
                    const SLOT: usize,
                    const ENDS_LOOP: bool,
                    R,
                    $($type),*
                >(
                    this: *mut c_void $(, $argument: $type)*
                ) -> R {
                    type Method<R, $($type),*> =
                        unsafe extern "system" fn(*mut c_void $(, $type)*) -> R;
                    let call_original = || unsafe {
                        let original: Method<R, $($type),*> = DeviceVtable::original_at::<SLOT, _>();
                        original(this $(, $argument)*)
                    };
                    if ENDS_LOOP {
                        DrawLoop::stop_and_call_original(this, METHOD_NAMES[SLOT], call_original)
                    } else {
                        CallTarget::run_direct(call_original)
                    }
                }
                method::<SLOT, ENDS_LOOP, R, $($type),*>
            };
        }
    )+};
}

forward! {
    ()
    (a: A)
    (a: A, b: B)
    (a: A, b: B, c: C)
    (a: A, b: B, c: C, d: D)
    (a: A, b: B, c: C, d: D, e: E)
    (a: A, b: B, c: C, d: D, e: E, f: F)
    (a: A, b: B, c: C, d: D, e: E, f: F, g: G)
    (a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H)
    (a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I)
}
