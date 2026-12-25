use std::{iter::once, ops::Range, ptr::NonNull};

/// Keeps [`Plain`] to the types of this crate.
pub trait Sealed: Sized {
    /// Returns which bytes belong to fields that we know, counted from the start of the value. A
    /// change of the others means nothing to us.
    fn known_bytes() -> impl Iterator<Item = Range<usize>> {
        once(0..size_of::<Self>())
    }
}

/// A type that can be copied out of the game's memory byte by byte: every bit pattern is valid, and
/// there is neither padding nor drop glue. Its `known_bytes` are those of the fields that we know.
pub trait Plain: Sealed {}

impl<T: Sealed> Plain for T {}

impl Sealed for u8 {}
impl Sealed for u16 {}
impl Sealed for u32 {}
impl Sealed for i32 {}
impl Sealed for u64 {}
impl Sealed for usize {}
impl Sealed for f32 {}
impl Sealed for f64 {}
impl<T: Plain, const N: usize> Sealed for [T; N] {}
impl<T> Sealed for *mut T {}
impl<T> Sealed for *const T {}
impl<T> Sealed for Option<NonNull<T>> {}

/// Where a struct begins in its object, and which bytes belong to the fields that we know. All offsets
/// count from the start of the object.
pub(super) struct KnownFields {
    pub start: usize,
    pub fields: &'static [Range<usize>],
}

impl KnownFields {
    pub const fn gap_before(&self, offset: usize) -> usize {
        let mut end = self.start;
        let mut index = 0;
        while self.fields[index].start < offset {
            end = self.fields[index].end;
            index += 1;
        }
        offset - end
    }

    /// Returns how many bytes fill the struct up to a multiple of 8, as the size of the engine's
    /// objects is.
    pub const fn gap_after(&self) -> usize {
        let size = self.fields[self.fields.len() - 1].end - self.start;
        size.next_multiple_of(align_of::<u64>()) - size
    }

    /// Joins the ranges of fields that follow each other without a gap.
    pub fn known_bytes(self) -> impl Iterator<Item = Range<usize>> {
        let runs = self.fields.chunk_by(|field, next| field.end == next.start);
        runs.map(move |run| run[0].start - self.start..run[run.len() - 1].end - self.start)
    }
}

/// Declares structs by the offsets of their known fields and fills the gaps with bytes. With `at`,
/// a struct is a part of a larger object: the offsets are those in that object, and `field_offset`
/// returns where the struct begins.
macro_rules! structs {
    ($($(#[$doc:meta])* $name:ident $(at $start:literal in $owner:ty)? {
        $($(#[$field_doc:meta])* $offset:literal pub $field:ident: $type:ty,)+
    })+) => {$(
        pastey::paste! {
            $(#[$doc])*
            #[derive(Clone, Copy, Debug)]
            #[repr(C)]
            pub struct $name {
                $(
                    [<_before_ $field>]: [u8; $name::KNOWN_FIELDS.gap_before($offset)],
                    $(#[$field_doc])*
                    pub $field: $type,
                )+
                _after: [u8; $name::KNOWN_FIELDS.gap_after()],
            }
        }

        impl $name {
            const KNOWN_FIELDS: $crate::abi::structs::KnownFields = $crate::abi::structs::KnownFields {
                start: 0 $(+ $start)?,
                fields: &[$($offset..$offset + size_of::<$type>()),+],
            };

            $(pub(crate) const fn field_offset() -> $crate::FieldOffset<$owner, Self> {
                $crate::FieldOffset::new($start)
            })?
        }

        impl $crate::abi::structs::Sealed for $name {
            fn known_bytes() -> impl Iterator<Item = std::ops::Range<usize>> {
                Self::KNOWN_FIELDS.known_bytes()
            }
        }

        const _: () = {
            const fn is_plain<T: $crate::abi::Plain>() {}
            $(
                is_plain::<$type>();
                assert!($name::KNOWN_FIELDS.start + std::mem::offset_of!($name, $field) == $offset);
            )+
        };
    )+};
}
pub(super) use structs;

/// Declares [`Plain`] structs without gaps. It does not compile if a field is not plain or if there is
/// padding. Other crates can write one as a literal, unlike one of [`structs!`].
macro_rules! dense_structs {
    ($($(#[$doc:meta])* $name:ident $(<$parameter:ident>)? {
        $($(#[$field_doc:meta])* pub $field:ident: $type:ty,)+
    })+) => {$(
        $(#[$doc])*
        #[derive(Debug)]
        #[repr(C)]
        pub struct $name $(<$parameter>)? {
            $($(#[$field_doc])* pub $field: $type,)+
        }

        impl $(<$parameter>)? $crate::abi::structs::Sealed for $name $(<$parameter>)? {}

        const _: () = {
            const fn size<F: $crate::abi::Plain>() -> usize {
                size_of::<F>()
            }
            const fn check $(<$parameter>)? () {
                assert!(size_of::<$name $(<$parameter>)?>() == 0 $(+ size::<$type>())+);
                assert!(!std::mem::needs_drop::<$name $(<$parameter>)?>());
            }
            $(type $parameter = u8;)?
            check $(::<$parameter>)? ();
        };
    )+};
}
pub(super) use dense_structs;
