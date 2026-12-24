use crate::commands::{Command, CommandKind};
use zerocopy::{Immutable, IntoBytes, KnownLayout, TryFromBytes, Unaligned};

/// Stands before each command.
#[derive(TryFromBytes, IntoBytes, KnownLayout, Immutable, Unaligned)]
#[repr(C, packed)]
struct CommandHeader {
    kind: CommandKind,
    /// Bytes of the fields and the list.
    size: u32,
}

/// A command of fixed size, followed by a list if it has one.
pub trait Encode: IntoBytes + Immutable + Copy {
    const KIND: CommandKind;
    /// An entry of the list, `()` for a command without one.
    type Item: IntoBytes + Immutable;

    #[inline]
    fn write(&self, list: &[Self::Item], sink: &mut Vec<u8>) {
        let list = list.as_bytes();
        let header = CommandHeader {
            kind: Self::KIND,
            size: (size_of::<Self>() + list.len()) as u32,
        };
        sink.extend_from_slice(header.as_bytes());
        sink.extend_from_slice(self.as_bytes());
        sink.extend_from_slice(list);
    }
}

/// Reads the commands of a buffer one by one.
#[derive(Clone)]
pub struct CommandReader<'a>(pub &'a [u8]);

impl<'a> Iterator for CommandReader<'a> {
    type Item = Command<'a>;

    #[inline]
    fn next(&mut self) -> Option<Command<'a>> {
        let (header, rest) = CommandHeader::try_ref_from_prefix(self.0).ok()?;
        let (body, rest) = rest.split_at_checked(header.size as usize)?;
        self.0 = rest;
        Command::decode(header.kind, body)
    }
}
