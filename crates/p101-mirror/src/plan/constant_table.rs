use std::{ffi::CStr, ops::Range};
use windows::Win32::Graphics::Direct3D9::*;
use zerocopy::{
    FromBytes, Immutable, IntoBytes, KnownLayout, Unaligned,
    little_endian::{U16, U32},
};

/// The table of constants that the compiler of Direct3D writes into a comment of a shader.
pub(super) struct ConstantTable<'a> {
    pub is_pixel: bool,
    pub has_preshader: bool,
    /// Whether it has boolean or integer constants.
    pub has_other_constants: bool,
    /// The name and the registers of each float constant.
    pub floats: Vec<(&'a str, Range<u32>)>,
    /// The registers of the textures that the shader reads.
    pub samplers: Vec<u32>,
}

impl<'a> ConstantTable<'a> {
    const BOOLEAN: u16 = 0;
    const INTEGER: u16 = 1;
    const FLOAT: u16 = 2;
    const SAMPLER: u16 = 3;

    /// Returns `None` if this is no compiled shader or its table is missing or not valid.
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let words = <[U32]>::ref_from_bytes(bytes).ok()?;
        let (version, words) = words.split_first()?;
        let (end, words) = words.split_last()?;
        if end.get() != D3DSIO_END.0 as u32 {
            return None;
        }
        let (is_pixel, float_register_count) = match version.get() >> 16 {
            0xffff => (true, 224),
            0xfffe => (false, 256),
            _ => return None,
        };
        let (table, has_preshader) = Self::read_comments(words)?;
        let (header, _) = ConstantTableHeader::ref_from_prefix(table).ok()?;
        if header.version != *version
            || header.size.get() as usize != size_of::<ConstantTableHeader>()
        {
            return None;
        }
        let entries = table.get(header.constants_offset.get() as usize..)?;
        let count = header.constant_count.get() as usize;
        let (entries, _) = <[ConstantInfo]>::ref_from_prefix_with_elems(entries, count).ok()?;
        let (mut floats, mut samplers, mut has_other_constants) = (vec![], vec![], false);
        for entry in entries {
            let first = u32::from(entry.register.get());
            let registers = first..first + u32::from(entry.register_count.get());
            if registers.is_empty() {
                return None;
            }
            match entry.register_set.get() {
                Self::FLOAT if registers.end <= float_register_count => {
                    let name = table.get(entry.name.get() as usize..)?;
                    let name = CStr::from_bytes_until_nul(name).ok()?.to_str().ok()?;
                    floats.push((name, registers));
                }
                Self::SAMPLER if registers.end <= 16 => samplers.extend(registers),
                Self::BOOLEAN | Self::INTEGER => has_other_constants = true,
                _ => return None,
            }
        }
        Some(Self {
            is_pixel,
            has_preshader,
            has_other_constants,
            floats,
            samplers,
        })
    }

    /// Finds the table in the comments at the start of the code, and whether there is a preshader.
    fn read_comments(mut words: &[U32]) -> Option<(&[u8], bool)> {
        let (mut table, mut has_preshader) = (None, false);
        while let Some((token, rest)) = words.split_first() {
            if token.get() & D3DSI_OPCODE_MASK != D3DSIO_COMMENT.0 as u32 {
                break;
            }
            let length = (token.get() & D3DSI_COMMENTSIZE_MASK) >> D3DSI_COMMENTSIZE_SHIFT;
            let (comment, rest) = rest.split_at_checked(length as usize)?;
            let (tag, data) = comment.as_bytes().split_first_chunk::<4>()?;
            match tag {
                b"CTAB" if table.is_none() => table = Some(data),
                b"PRES" => has_preshader = true,
                _ => return None,
            }
            words = rest;
        }
        Some((table?, has_preshader))
    }
}

/// `D3DXSHADER_CONSTANTTABLE`. Its offsets count from its start.
#[derive(FromBytes, KnownLayout, Immutable, Unaligned)]
#[repr(C)]
struct ConstantTableHeader {
    size: U32,
    creator: U32,
    version: U32,
    constant_count: U32,
    constants_offset: U32,
    flags: U32,
    target: U32,
}

/// `D3DXSHADER_CONSTANTINFO`.
#[derive(FromBytes, KnownLayout, Immutable, Unaligned)]
#[repr(C)]
struct ConstantInfo {
    name: U32,
    /// `D3DXREGISTER_SET`.
    register_set: U16,
    register: U16,
    register_count: U16,
    reserved: U16,
    kind: U32,
    default: U32,
}
