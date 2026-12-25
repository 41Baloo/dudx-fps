use crate::commands::{Command, CommandKind};
use zerocopy::{Immutable, IntoBytes, KnownLayout, TryFromBytes, Unaligned};

#[derive(TryFromBytes, IntoBytes, KnownLayout, Immutable, Unaligned)]
#[repr(C, packed)]
struct CommandHeader {
    kind: CommandKind,
    /// In bytes, without this header.
    size: u32,
}

pub trait Encode: IntoBytes + Immutable + Copy {
    const KIND: CommandKind;
    /// `()` for a command without a list.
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
