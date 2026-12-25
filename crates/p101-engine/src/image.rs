//! The client image: its sections, and the functions to which its pointers lead.

#[cfg(any(test, feature = "testing"))]
mod saved;

use object::{
    LittleEndian as LE,
    pe::{self, ImageDosHeader, ImageNtHeaders64, ImageSectionHeader},
    read::pe::ImageNtHeaders,
};
use std::ops::Range;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ImageError {
    #[error("cannot read the header of the client's image: {0}")]
    Header(#[from] object::Error),
    #[error("the section at RVA {0:#x} does not fit the image")]
    Section(u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SectionKind {
    Code,
    ReadOnly,
    Writable,
}

struct Section {
    kind: SectionKind,
    rvas: Range<u32>,
}

impl Section {
    fn parse(header: &ImageSectionHeader, image_size: usize) -> Result<Self, ImageError> {
        let start = header.virtual_address.get(LE);
        let end = start
            .checked_add(header.virtual_size.get(LE))
            .filter(|&end| end as usize <= image_size)
            .ok_or(ImageError::Section(start))?;
        let flags = header.characteristics.get(LE);
        let kind = if flags.contains(pe::IMAGE_SCN_MEM_EXECUTE) {
            SectionKind::Code
        } else if flags.contains(pe::IMAGE_SCN_MEM_WRITE) {
            SectionKind::Writable
        } else {
            SectionKind::ReadOnly
        };
        Ok(Self {
            kind,
            rvas: start..end,
        })
    }
}

/// The bytes of a client as they lie in memory. An address relative to the start of the image is
/// called RVA.
pub struct Image {
    bytes: Vec<u8>,
    base: u64,
    sections: Vec<Section>,
    timestamp: u32,
    pub(crate) linker_version: (u8, u8),
}

impl Image {
    /// Makes an image from the memory of the running client, which was loaded at `base`. We
    /// do not rely on the base in the header, because we write to addresses that count from it.
    pub fn from_memory(base: u64, bytes: Vec<u8>) -> Result<Self, ImageError> {
        Ok(Self {
            base,
            ..Self::parse(bytes)?
        })
    }

    /// Takes the base from the header, where Windows writes it when it loads a program.
    fn parse(bytes: Vec<u8>) -> Result<Self, ImageError> {
        let data = bytes.as_slice();
        let mut offset = ImageDosHeader::parse(data)?.nt_headers_offset().into();
        let (headers, _) = ImageNtHeaders64::parse(data, &mut offset)?;
        let sections = headers.sections(data, offset)?.iter();
        let header = headers.optional_header;
        Ok(Self {
            base: header.image_base.get(LE),
            sections: sections
                .map(|header| Section::parse(header, data.len()))
                .collect::<Result<_, _>>()?,
            timestamp: headers.file_header.time_date_stamp.get(LE),
            linker_version: (header.major_linker_version, header.minor_linker_version),
            bytes,
        })
    }

    pub fn timestamp(&self) -> u32 {
        self.timestamp
    }

    pub fn size(&self) -> u32 {
        self.bytes.len() as u32
    }

    /// Returns the bytes at an RVA, or `None` if a part of them is outside the image.
    pub fn read(&self, rva: u32, size: usize) -> Option<&[u8]> {
        self.bytes.get(rva as usize..)?.get(..size)
    }

    /// Returns the RVA and the bytes of each section of this kind.
    pub fn sections(&self, kind: SectionKind) -> impl Iterator<Item = (u32, &[u8])> {
        let sections = self.sections.iter().filter(move |s| s.kind == kind);
        sections.map(|Section { rvas, .. }| {
            let bytes = &self.bytes[rvas.start as usize..rvas.end as usize];
            (rvas.start, bytes)
        })
    }

    pub(crate) fn kind_at(&self, rva: u32) -> Option<SectionKind> {
        let section = self.sections.iter().find(|s| s.rvas.contains(&rva));
        section.map(|section| section.kind)
    }

    /// Returns the function whose address the image holds here, or `None` if it holds none.
    pub(crate) fn function_at(&self, rva: u32) -> Option<u32> {
        let address = self.read(rva, 8)?.try_into().ok()?;
        let function = self.rva(u64::from_le_bytes(address))?;
        (self.kind_at(function) == Some(SectionKind::Code)).then_some(function)
    }

    pub fn address(&self, rva: u32) -> u64 {
        self.base + u64::from(rva)
    }

    /// Returns the RVA of an address, or `None` if it is outside the image.
    pub fn rva(&self, address: u64) -> Option<u32> {
        let rva = u32::try_from(address.checked_sub(self.base)?).ok()?;
        (rva < self.size()).then_some(rva)
    }
}
