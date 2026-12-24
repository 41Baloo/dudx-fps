//! Reads from the instructions of the client where its functions, vtables and fields are.

mod signature;

pub use signature::SignatureError;
pub(crate) use signature::{Mark, Signature};

use crate::{
    abi::Vtable,
    image::{Image, SectionKind},
    symbols::{FieldOffset, Function, Global, Method, MethodSlot},
};
use aho_corasick::{AhoCorasick, AhoCorasickKind};
use iced_x86::{Code as Opcode, Decoder, DecoderOptions, Instruction, Register};
use signature::Pattern;
use std::{collections::HashMap, marker::PhantomData, panic::Location};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ResolveError {
    #[error(
        "client build {0:#x} is unknown: this performance_101 was made for another version of the game"
    )]
    UnknownBuild(u32),
    #[error("{}", .0.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))]
    Signatures(Vec<SignatureError>),
    #[error("{cause} (at {location})")]
    Code {
        location: &'static Location<'static>,
        cause: CodeError,
    },
}

/// Keeps the line of the layout that asked.
impl From<CodeError> for ResolveError {
    #[track_caller]
    fn from(cause: CodeError) -> Self {
        let location = Location::caller();
        Self::Code { location, cause }
    }
}

#[derive(Debug, Error)]
pub enum CodeError {
    #[error("unexpected instruction at RVA {0:#x}")]
    UnexpectedInstruction(u32),
    #[error("the instruction at RVA {0:#x} does not use the next element of an array or a pair")]
    NotAdjacent(u32),
    #[error("the vtable slot at RVA {0:#x} holds no function of the client")]
    EmptySlot(u32),
    #[error("the function at RVA {function:#x} is not in the vtable at RVA {vtable:#x}")]
    NotInVtable { function: u32, vtable: u32 },
    #[error("the function at RVA {function:#x} is in {count} vtables, expected {expected}")]
    VtableCount {
        function: u32,
        count: usize,
        expected: usize,
    },
}

/// A client image, searched for signatures and for the entries of its vtables.
pub(crate) struct Code<'a> {
    image: &'a Image,
    /// Where each signature matches.
    pub signatures: HashMap<Signature, u32>,
    /// Where the read-only sections hold the address of a function, by the function.
    vtable_entries: HashMap<u32, Vec<u32>>,
}

impl<'a> Code<'a> {
    /// Finds all signatures, or returns those that do not occur exactly once.
    pub fn scan(image: &'a Image, signatures: &[Signature]) -> Result<Self, ResolveError> {
        let patterns: Vec<_> = signatures.iter().map(Pattern::parse).collect();
        let anchors = AhoCorasick::builder()
            .kind(Some(AhoCorasickKind::DFA))
            .build(patterns.iter().map(|pattern| &pattern.anchor))
            .expect("the anchors of all signatures fit one automaton");
        let mut matches = vec![Vec::new(); signatures.len()];
        for (section, code) in image.sections(SectionKind::Code) {
            for anchor in anchors.find_overlapping_iter(code) {
                let index = anchor.pattern().as_usize();
                let start = patterns[index].match_around(code, anchor.start());
                matches[index].extend(start.map(|start| section + start as u32));
            }
        }
        let mut starts = HashMap::new();
        let mut errors = Vec::new();
        for (&signature, matches) in signatures.iter().zip(matches) {
            if let [rva] = matches[..] {
                starts.insert(signature, rva);
            } else {
                let count = matches.len();
                errors.push(SignatureError {
                    name: signature.name,
                    count,
                });
            }
        }
        if !errors.is_empty() {
            return Err(ResolveError::Signatures(errors));
        }
        Ok(Self {
            image,
            signatures: starts,
            vtable_entries: Self::find_vtable_entries(image),
        })
    }

    fn find_vtable_entries(image: &Image) -> HashMap<u32, Vec<u32>> {
        let mut entries = HashMap::<_, Vec<_>>::new();
        for (section, bytes) in image.sections(SectionKind::ReadOnly) {
            for entry in (section..).step_by(8).take(bytes.len() / 8) {
                if let Some(function) = image.function_at(entry) {
                    entries.entry(function).or_default().push(entry);
                }
            }
        }
        entries
    }

    /// Returns the function that begins with this signature. Panics if [`Self::scan`] did not look
    /// for it.
    pub fn function(&self, signature: Signature) -> FunctionRef<'_> {
        FunctionRef {
            code: self,
            rva: self.signatures[&signature],
        }
    }

    /// Returns the instruction at a mark in a signature, which can begin anywhere in a function.
    pub fn at(&self, mark: Mark) -> InstructionRef<'_> {
        InstructionRef {
            code: self,
            rva: self.signatures[&mark.signature] + mark.offset,
        }
    }

    /// Returns the field that the instruction with this mark reads or writes.
    pub fn field<T, V>(&self, mark: Mark) -> Result<FieldOffset<T, V>, CodeError> {
        self.at(mark).field_offset()
    }

    /// Returns the array of which the instructions with these marks use one element after the other.
    pub fn array<T, V, const N: usize>(
        &self,
        marks: [Mark; N],
    ) -> Result<FieldOffset<T, [V; N]>, CodeError> {
        let first = self.at(marks[0]).displacement()?;
        for (mark, offset) in marks.into_iter().zip((first..).step_by(size_of::<V>())) {
            let element = self.at(mark);
            if element.displacement()? != offset {
                return Err(CodeError::NotAdjacent(element.rva));
            }
        }
        Ok(FieldOffset::new(first))
    }
}

/// A function of the client.
#[derive(Clone, Copy)]
pub(crate) struct FunctionRef<'a> {
    code: &'a Code<'a>,
    rva: u32,
}

impl<'a> FunctionRef<'a> {
    pub fn address<F>(self) -> Function<F> {
        Function::new(self.code.image.address(self.rva))
    }

    /// Returns the method with this function. Exactly `N` vtables must hold it.
    pub fn method<T, F, const N: usize>(self, slot: u32) -> Result<Method<T, F, N>, CodeError> {
        Ok(Method {
            vtables: self.vtables(slot)?.map(|vtable| vtable.address()),
            target: self.address(),
            slot: MethodSlot::new(slot),
        })
    }

    /// Returns the vtables that hold this function, in address order. Fails unless there are
    /// exactly `N`. A wrong slot gives a wrong start, which only the tests notice.
    pub fn vtables<T, const N: usize>(self, slot: u32) -> Result<[VtableRef<'a, T>; N], CodeError> {
        let entries = self.vtable_entries()?;
        Ok(entries.map(|entry| VtableRef::new(self.code, entry.wrapping_sub(slot))))
    }

    /// Returns where in the vtables this function is. Fails unless there are exactly `N` places.
    fn vtable_entries<const N: usize>(self) -> Result<[u32; N], CodeError> {
        let entries = self.code.vtable_entries.get(&self.rva);
        let entries = entries.map_or(&[][..], Vec::as_slice);
        entries.try_into().map_err(|_| CodeError::VtableCount {
            function: self.rva,
            count: entries.len(),
            expected: N,
        })
    }

    /// Returns the instruction this many bytes behind the beginning of the function. Where a
    /// signature reaches, a mark in it is better.
    pub fn skip(self, distance: u32) -> InstructionRef<'a> {
        InstructionRef {
            code: self.code,
            rva: self.rva + distance,
        }
    }
}

/// An instruction of the client.
#[derive(Clone, Copy)]
pub(crate) struct InstructionRef<'a> {
    code: &'a Code<'a>,
    rva: u32,
}

impl<'a> InstructionRef<'a> {
    pub fn field_offset<T, V>(self) -> Result<FieldOffset<T, V>, CodeError> {
        self.displacement().map(FieldOffset::new)
    }

    /// Returns the offset of a field that begins with two pointers, of which this instruction uses
    /// the first and the other one the second.
    pub fn pair_offset<T, V>(self, other: Self) -> Result<FieldOffset<T, V>, CodeError> {
        let first = self.displacement()?;
        if other.displacement()? != first + size_of::<usize>() as u32 {
            return Err(CodeError::NotAdjacent(other.rva));
        }
        Ok(FieldOffset::new(first))
    }

    /// Returns how far from the address in its base register the instruction reads, writes or
    /// calls.
    pub fn displacement(self) -> Result<u32, CodeError> {
        self.decode(|instruction| match instruction.memory_base() {
            Register::None | Register::RIP => None,
            _ => instruction.memory_displacement64().try_into().ok(),
        })
    }

    pub fn global<T>(self) -> Result<Global<T>, CodeError> {
        Ok(Global::new(self.code.image.address(self.data_rva()?)))
    }

    pub fn vtable<T>(self) -> Result<VtableRef<'a, T>, CodeError> {
        Ok(VtableRef::new(self.code, self.data_rva()?))
    }

    /// Returns the function that the instruction calls or jumps to.
    pub fn call_target(self) -> Result<FunctionRef<'a>, CodeError> {
        let code = self.code;
        self.decode(|instruction| match instruction.code() {
            Opcode::Call_rel32_64 | Opcode::Jmp_rel32_64 => {
                let rva = instruction.near_branch_target().try_into().ok()?;
                let is_code = code.image.kind_at(rva)? == SectionKind::Code;
                is_code.then_some(FunctionRef { code, rva })
            }
            _ => None,
        })
    }

    /// Returns the RVA of the data that the instruction uses.
    fn data_rva(self) -> Result<u32, CodeError> {
        self.decode(|instruction| {
            if !instruction.is_ip_rel_memory_operand() {
                return None;
            }
            let rva = instruction.ip_rel_memory_address().try_into().ok()?;
            let is_data = self.code.image.kind_at(rva)? != SectionKind::Code;
            is_data.then_some(rva)
        })
    }

    /// Returns what `read` finds in the instruction. Fails if that is nothing, or if there is
    /// no valid instruction.
    fn decode<T>(self, read: impl FnOnce(Instruction) -> Option<T>) -> Result<T, CodeError> {
        const MAX_INSTRUCTION_LEN: usize = 15;
        let bytes = self.code.image.read(self.rva, MAX_INSTRUCTION_LEN);
        bytes
            .map(|bytes| Decoder::with_ip(64, bytes, self.rva.into(), DecoderOptions::NONE))
            .map(|mut decoder| decoder.decode())
            .filter(|instruction| !instruction.is_invalid())
            .and_then(read)
            .ok_or(CodeError::UnexpectedInstruction(self.rva))
    }
}

/// A vtable of the client. Its methods take a slot in bytes from the start, not as a number.
pub(crate) struct VtableRef<'a, T> {
    code: &'a Code<'a>,
    rva: u32,
    class: PhantomData<fn() -> T>,
}

impl<'a, T> VtableRef<'a, T> {
    fn new(code: &'a Code<'a>, rva: u32) -> Self {
        Self {
            code,
            rva,
            class: PhantomData,
        }
    }

    pub fn address(&self) -> Global<Vtable<T>> {
        Global::new(self.code.image.address(self.rva))
    }

    pub fn function_at(&self, slot: u32) -> Result<FunctionRef<'a>, CodeError> {
        let (code, entry) = (self.code, self.rva + slot);
        let function = code.image.function_at(entry);
        function
            .map(|rva| FunctionRef { code, rva })
            .ok_or(CodeError::EmptySlot(entry))
    }

    /// Returns the method in this slot, for this vtable alone. For a hook in every vtable that
    /// holds the function take [`Self::shared_method`].
    pub fn method<F>(&self, slot: u32) -> Result<Method<T, F>, CodeError> {
        Ok(Method {
            vtables: [self.address()],
            target: self.function_at(slot)?.address(),
            slot: MethodSlot::new(slot),
        })
    }

    /// Returns the method in this slot with all vtables that hold it there. Fails unless there are
    /// exactly `N`.
    pub fn shared_method<F, const N: usize>(
        &self,
        slot: u32,
    ) -> Result<Method<T, F, N>, CodeError> {
        self.function_at(slot)?.method(slot)
    }

    /// Returns the method with this function, which only one vtable may hold. If that is another one,
    /// behind this, the slot in the listing is too large.
    pub fn method_of<F>(&self, function: FunctionRef<'_>) -> Result<Method<T, F>, CodeError> {
        let [entry] = function.vtable_entries()?;
        let slot = entry.checked_sub(self.rva).ok_or(CodeError::NotInVtable {
            function: function.rva,
            vtable: self.rva,
        })?;
        self.method(slot)
    }
}
