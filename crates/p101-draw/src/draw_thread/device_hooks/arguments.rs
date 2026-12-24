use crate::{
    commands::ObjectAddress,
    draw_thread::command_encoder::{CommandEncoder, EncodeError},
};
use std::ffi::c_void;
use windows::{
    Win32::Graphics::Direct3D9::{
        D3DPRIMITIVETYPE, D3DRENDERSTATETYPE, D3DSAMPLERSTATETYPE, D3DTEXTURESTAGESTATETYPE,
        D3DTRANSFORMSTATETYPE,
    },
    core::{BOOL, IUnknown, Interface},
};
use zerocopy::FromBytes;

/// An argument of a device call that a command keeps as `Field`: a number as it is, the struct behind a
/// `*const` by its bytes, and the object behind a `*mut` by its address.
pub(super) trait Argument<Field> {
    /// # Safety
    /// A pointer must be null, or lead to a readable struct or a live object. As in Direct3D, nothing
    /// catches the fault if it does not.
    unsafe fn into_field(self, encoder: &mut CommandEncoder) -> Result<Field, EncodeError>;
}

impl<T, Field: FromBytes> Argument<Field> for *const T {
    #[inline]
    unsafe fn into_field(self, _: &mut CommandEncoder) -> Result<Field, EncodeError> {
        const { assert!(size_of::<T>() == size_of::<Field>()) }
        if self.is_null() {
            return Err(EncodeError::MissingArgument);
        }
        Ok(unsafe { self.cast::<Field>().read_unaligned() })
    }
}

impl Argument<ObjectAddress> for *mut c_void {
    #[inline]
    unsafe fn into_field(self, encoder: &mut CommandEncoder) -> Result<ObjectAddress, EncodeError> {
        encoder.address_of(unsafe { IUnknown::from_raw_borrowed(&self) })
    }
}

macro_rules! arguments {
    ($($ty:ty => $field:ty: |$value:pat_param| $result:expr;)+) => {
        $(impl Argument<$field> for $ty {
            #[inline(always)]
            unsafe fn into_field(self, _: &mut CommandEncoder) -> Result<$field, EncodeError> {
                let $value = self;
                Ok($result)
            }
        })+
    };
}

arguments! {
    u32 => u32: |value| value;
    i32 => i32: |value| value;
    BOOL => u32: |BOOL(value)| value as u32;
    D3DPRIMITIVETYPE => u32: |D3DPRIMITIVETYPE(value)| value as u32;
    D3DRENDERSTATETYPE => u32: |D3DRENDERSTATETYPE(value)| value as u32;
    D3DSAMPLERSTATETYPE => u32: |D3DSAMPLERSTATETYPE(value)| value as u32;
    D3DTEXTURESTAGESTATETYPE => u32: |D3DTEXTURESTAGESTATETYPE(value)| value as u32;
    D3DTRANSFORMSTATETYPE => u32: |D3DTRANSFORMSTATETYPE(value)| value as u32;
}
