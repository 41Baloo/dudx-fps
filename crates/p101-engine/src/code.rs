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
use std::{
    collections::{BTreeSet, HashMap},
    marker::PhantomData,
    panic::Location,
    thread,
};
use thiserror::Error;

#[derive(Clone, Copy)]
pub(crate) enum Compiler {
    Msvc14_20,
    Msvc14_29,
}

impl Compiler {
    fn of(image: &Image) -> Result<Self, ResolveError> {
        match image.linker_version {
            (14, 20) => Ok(Self::Msvc14_20),
            (14, 29) => Ok(Self::Msvc14_29),
            (major, minor) => Err(ResolveError::OtherLinker { major, minor }),
        }
    }
}

#[derive(Debug, Error)]
pub enum ResolveError {
    #[error("no patterns for a client made by linker {major}.{minor}, only for 14.20 and 14.29")]
    OtherLinker { major: u8, minor: u8 },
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
    #[error("other code at RVA {0:#x}")]
    OtherCode(u32),
    #[error("the instruction at RVA {0:#x} does not use the next element of an array or a pair")]
    NotAdjacent(u32),
    #[error("the vtable slot at RVA {0:#x} holds no function of the client")]
    EmptySlot(u32),
    #[error("the function at RVA {function:#x} is not in the vtable at RVA {vtable:#x}")]
    NotInVtable { function: u32, vtable: u32 },
    #[error("the vtable entry at RVA {entry:#x} is not in slot {slot:#x}")]
    WrongSlot { entry: u32, slot: u32 },
    #[error("the vtable at RVA {vtable:#x} has {count} methods, expected {expected}")]
    MethodCount {
        vtable: u32,
        count: usize,
        expected: usize,
    },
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
    pub compiler: Compiler,
    /// Where each signature matches.
    signatures: HashMap<Signature, u32>,
    /// Where the read-only sections hold the address of a function, by the function.
    vtable_entries: HashMap<u32, Vec<u32>>,
    vtable_starts: BTreeSet<u32>,
}

impl<'a> Code<'a> {
    pub fn scan(image: &'a Image, signatures: &[Signature]) -> Result<Self, ResolveError> {
        let compiler = Compiler::of(image)?;
        thread::scope(|scope| {
            let vtable_entries = scope.spawn(|| Self::find_vtable_entries(image));
            let vtable_starts = scope.spawn(|| Self::find_vtable_starts(image));
            Ok(Self {
                image,
                compiler,
                signatures: Self::find_signatures(image, compiler, signatures)?,
                vtable_entries: vtable_entries.join().unwrap(),
                vtable_starts: vtable_starts.join().unwrap(),
            })
        })
    }

    fn find_signatures(
        image: &Image,
        compiler: Compiler,
        signatures: &[Signature],
    ) -> Result<HashMap<Signature, u32>, ResolveError> {
        let patterns = signatures.iter();
        let patterns = patterns.map(|it| Pattern::parse(it.pattern(compiler)));
        let patterns: Vec<_> = patterns.collect();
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
        Ok(starts)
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

    /// Constructors load the start of their vtable with a `lea`.
    fn find_vtable_starts(image: &Image) -> BTreeSet<u32> {
        let mut starts = BTreeSet::new();
        for (section, code) in image.sections(SectionKind::Code) {
            for (rva, bytes) in (section..).zip(code.array_windows::<7>()) {
                if let [0x48 | 0x4c, 0x8d, operands, distance @ ..] = *bytes
                    && operands & 0xc7 == 0x05
                {
                    let start = (rva + 7).wrapping_add_signed(i32::from_le_bytes(distance));
                    if image.function_at(start).is_some() {
                        starts.insert(start);
                    }
                }
            }
        }
        starts
    }

    fn check_slot(&self, entry: u32, slot: u32) -> Result<(), CodeError> {
        match self.vtable_starts.range(..=entry).next_back() {
            Some(start) if entry - start == slot => Ok(()),
            _ => Err(CodeError::WrongSlot { entry, slot }),
        }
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
            rva: self.signatures[&mark.signature] + mark.offset(self.compiler),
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

    /// In address order.
    pub fn vtables<T, const N: usize>(self, slot: u32) -> Result<[VtableRef<'a, T>; N], CodeError> {
        let entries = self.vtable_entries()?;
        for entry in entries {
            self.code.check_slot(entry, slot)?;
        }
        Ok(entries.map(|entry| VtableRef::new(self.code, entry - slot)))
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

    /// Where a signature reaches, a mark in it is better.
    pub fn skip(self, distance: u32, expected: &str) -> Result<InstructionRef<'a>, CodeError> {
        let (code, rva) = (self.code, self.rva + distance);
        let pattern = Pattern::parse(expected);
        let found = code.image.read(rva, pattern.bytes.len());
        if !found.is_some_and(|found| pattern.matches(found)) {
            return Err(CodeError::OtherCode(rva));
        }
        Ok(InstructionRef { code, rva })
    }

    fn check_beginning(self, expected: &str) -> Result<(), CodeError> {
        let jump = self.skip(0, "E9").and_then(InstructionRef::call_target);
        jump.unwrap_or(self).skip(0, expected).map(|_| ())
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

    pub fn with_method_count(self, expected: usize) -> Result<Self, CodeError> {
        let slots = (0..).step_by(8);
        let methods = slots.take_while(|&slot| self.function_at(slot).is_ok());
        let (vtable, count) = (self.rva, methods.count());
        if count != expected {
            return Err(CodeError::MethodCount {
                vtable,
                count,
                expected,
            });
        }
        Ok(self)
    }

    pub fn address(&self) -> Global<Vtable<T>> {
        Global::new(self.code.image.address(self.rva))
    }

    pub fn function_at(&self, slot: u32) -> Result<FunctionRef<'a>, CodeError> {
        let (code, entry) = (self.code, self.rva + slot);
        code.check_slot(entry, slot)?;
        let function = code.image.function_at(entry);
        function
            .map(|rva| FunctionRef { code, rva })
            .ok_or(CodeError::EmptySlot(entry))
    }

    /// For this vtable alone, unlike [`Self::shared_method`].
    pub fn method<F>(&self, slot: u32, beginning: &str) -> Result<Method<T, F>, CodeError> {
        Self::method_in([self], slot, beginning)
    }

    pub fn method_in<F, const N: usize>(
        vtables: [&Self; N],
        slot: u32,
        beginning: &str,
    ) -> Result<Method<T, F, N>, CodeError> {
        let function = vtables[0].function_at(slot)?;
        function.check_beginning(beginning)?;
        for vtable in &vtables[1..] {
            if vtable.function_at(slot)?.rva != function.rva {
                return Err(CodeError::NotInVtable {
                    function: function.rva,
                    vtable: vtable.rva,
                });
            }
        }
        Ok(Method {
            vtables: vtables.map(Self::address),
            target: function.address(),
            slot: MethodSlot::new(slot),
        })
    }

    /// Exactly `N` vtables must hold the function in this slot.
    pub fn shared_method<F, const N: usize>(
        &self,
        slot: u32,
        beginning: &str,
    ) -> Result<Method<T, F, N>, CodeError> {
        let function = self.function_at(slot)?;
        function.check_beginning(beginning)?;
        function.method(slot)
    }

    pub fn method_of<F>(&self, function: FunctionRef<'_>) -> Result<Method<T, F>, CodeError> {
        let [entry] = function.vtable_entries()?;
        function.method(entry.wrapping_sub(self.rva))
    }
}
