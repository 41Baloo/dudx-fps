//! The encoding of the records in the stream.

use super::{Kind, Record};
use std::mem::take;
use zerocopy::{Immutable, IntoBytes, KnownLayout, TryFromBytes, Unaligned, little_endian::U16};

/// A value stored in its in-memory layout.
pub trait Value: TryFromBytes + IntoBytes + Immutable + KnownLayout + Copy + 'static {}

impl Value for bool {}
impl Value for u8 {}
impl Value for u16 {}
impl Value for u32 {}
impl Value for u64 {}
impl Value for f64 {}
impl Value for U16 {}

/// A field of a record: a value, a list of values, an optional field or a struct of fields. For a record it
/// stands for all of its fields, without the kind.
pub trait Field<'a>: Sized {
    fn encode(&self, sink: &mut impl FnMut(&[u8]));
    /// Takes the field from the front of the bytes. Returns `None` if they do not hold a valid one.
    fn decode(from: &mut &'a [u8]) -> Option<Self>;
}

impl<'a, T: Value> Field<'a> for T {
    fn encode(&self, sink: &mut impl FnMut(&[u8])) {
        sink(self.as_bytes());
    }

    fn decode(from: &mut &'a [u8]) -> Option<Self> {
        let (value, rest) = Self::try_read_from_prefix(from).ok()?;
        *from = rest;
        Some(value)
    }
}

impl<'a, T: Field<'a>> Field<'a> for Option<T> {
    fn encode(&self, sink: &mut impl FnMut(&[u8])) {
        self.is_some().encode(sink);
        if let Some(value) = self {
            value.encode(sink);
        }
    }

    fn decode(from: &mut &'a [u8]) -> Option<Self> {
        if bool::decode(from)? {
            T::decode(from).map(Some)
        } else {
            Some(None)
        }
    }
}

impl<'a, T: Value + Unaligned> Field<'a> for &'a [T] {
    fn encode(&self, sink: &mut impl FnMut(&[u8])) {
        (self.len() as u32).encode(sink);
        sink(self.as_bytes());
    }

    fn decode(from: &mut &'a [u8]) -> Option<Self> {
        let count = u32::decode(from)? as usize;
        let (items, rest) = <[T]>::try_ref_from_prefix_with_elems(from, count).ok()?;
        *from = rest;
        Some(items)
    }
}

/// A record that can be written to the stream.
pub trait Encode {
    /// Passes the kind and the fields to `sink` in several parts, to be written, counted or hashed.
    fn encode_with_kind(&self, sink: &mut impl FnMut(&[u8]));

    /// Appends the record with its length before it.
    fn write(&self, to: &mut Vec<u8>) {
        let mut length = 0;
        self.encode_with_kind(&mut |part| length += part.len() as u32);
        to.extend_from_slice(length.as_bytes());
        self.encode_with_kind(&mut |part| to.extend_from_slice(part));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the record at byte {offset} is invalid")]
pub struct ParseError {
    pub offset: usize,
}

/// Iterates over the records in a slice and ends after the first error.
pub struct RecordReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> RecordReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    /// Leaves out what follows the last whole frame. Without one, all records stay.
    pub fn up_to_last_frame(self) -> Self {
        let (mut rest, mut end) = (self.bytes, None);
        while let Some((record, after)) = Self::split_record(rest) {
            if record.first() == Some(&(Kind::Frame as u8)) {
                end = Some(self.bytes.len() - after.len());
            }
            rest = after;
        }
        Self {
            bytes: end.map_or(self.bytes, |end| &self.bytes[..end]),
            ..self
        }
    }

    /// Returns the byte offset of the next record.
    pub fn offset(&self) -> usize {
        self.offset
    }

    fn split_record(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
        let (length, rest) = u32::try_read_from_prefix(bytes).ok()?;
        rest.split_at_checked(length as usize)
    }
}

impl<'a> Iterator for RecordReader<'a> {
    type Item = Result<Record<'a>, ParseError>;

    fn next(&mut self) -> Option<Self::Item> {
        let bytes = take(&mut self.bytes);
        if bytes.is_empty() {
            return None;
        }
        let record = Self::split_record(bytes);
        let record = record.and_then(|(record, rest)| Some((Record::decode(record)?, rest)));
        let Some((record, rest)) = record else {
            let offset = self.offset;
            return Some(Err(ParseError { offset }));
        };
        self.offset += bytes.len() - rest.len();
        self.bytes = rest;
        Some(Ok(record))
    }
}

/// Declares one type per record, their [`Kind`] and the [`Record`] that any of them is read as. A record is
/// stored as its length, its kind and its fields in order.
macro_rules! records {
    ($(
        $(#[$note:meta])*
        $name:ident $(<$lifetime:lifetime>)? {
            $($(#[$field_note:meta])* $field:ident: $type:ty,)*
        }
    )+) => {
        $(
            $crate::stream::record::fields! {
                $(#[$note])*
                pub struct $name $(<$lifetime>)? { $($(#[$field_note])* pub $field: $type,)* }
            }

            impl $(<$lifetime>)? $crate::stream::record::Encode for $name $(<$lifetime>)? {
                fn encode_with_kind(&self, sink: &mut impl FnMut(&[u8])) {
                    $crate::stream::record::Field::encode(&Kind::$name, sink);
                    $crate::stream::record::Field::encode(self, sink);
                }
            }
        )+

        #[derive(Clone, Copy)]
        #[derive(zerocopy::TryFromBytes, zerocopy::IntoBytes)]
        #[derive(zerocopy::Immutable, zerocopy::KnownLayout)]
        #[repr(u8)]
        enum Kind { $($name,)+ }

        impl $crate::stream::record::Value for Kind {}

        /// A record as it is read from the stream.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub enum Record<'a> { $($name($name $(<$lifetime>)?),)+ }

        impl<'a> Record<'a> {
            fn decode(mut from: &'a [u8]) -> Option<Self> {
                let record = match <Kind as $crate::stream::record::Field>::decode(&mut from)? {
                    $(Kind::$name => Self::$name($crate::stream::record::Field::decode(&mut from)?),)+
                };
                from.is_empty().then_some(record)
            }
        }
    };
}
pub(super) use records;

/// Declares a struct that is stored field by field.
macro_rules! fields {
    (
        $(#[$note:meta])*
        pub struct $name:ident $(<$lifetime:lifetime>)? {
            $($(#[$field_note:meta])* pub $field:ident: $type:ty,)*
        }
    ) => {
        $(#[$note])*
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $name $(<$lifetime>)? { $($(#[$field_note])* pub $field: $type,)* }

        impl<'a> $crate::stream::record::Field<'a> for $name $(<$lifetime>)? {
            fn encode(&self, sink: &mut impl FnMut(&[u8])) {
                $($crate::stream::record::Field::encode(&self.$field, sink);)*
            }

            fn decode(from: &mut &'a [u8]) -> Option<Self> {
                Some(Self { $($field: $crate::stream::record::Field::decode(from)?,)* })
            }
        }
    };
}
pub(super) use fields;

/// Declares values that are stored as they are in memory. A struct is packed, so that it may lie at any
/// address, and an enum can be made from its number.
macro_rules! values {
    ($($(#[$note:meta])* pub $keyword:ident $name:ident $body:tt)+) => {$(
        $crate::stream::record::value! { $keyword $name:
            #[derive(Clone, Copy, Debug, PartialEq)]
            #[derive(zerocopy::TryFromBytes, zerocopy::IntoBytes)]
            #[derive(zerocopy::Immutable, zerocopy::KnownLayout, zerocopy::Unaligned)]
            $(#[$note])*
            pub $keyword $name $body
        }

        impl $crate::stream::record::Value for $name {}
    )+};
}
pub(super) use values;

/// The part of [`values!`] in which a struct and an enum differ.
macro_rules! value {
    (struct $name:ident: $($item:tt)+) => { #[repr(C, packed)] $($item)+ };
    (enum $name:ident: $($item:tt)+) => {
        #[repr(u8)] $($item)+

        impl $name {
            /// Returns the variant with this number, or `None` if there is none.
            pub fn from_number(number: u32) -> Option<Self> {
                let byte = u8::try_from(number).ok()?;
                zerocopy::TryFromBytes::try_read_from_bytes(&[byte]).ok()
            }
        }
    };
}
pub(super) use value;
