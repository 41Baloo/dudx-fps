use crate::{Address, GameMemory, MemoryError};
use hashbrown::HashMap;
use p101_engine::{
    Global,
    abi::{Node, Rtti, Vtable},
};
use std::fmt::{Display, Formatter, Result as FmtResult};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ClassError {
    #[error(transparent)]
    Memory(#[from] MemoryError),
    #[error("unexpected code in the class getter at {0}")]
    UnexpectedGetter(Address),
    #[error("the class at {0} has too many base classes")]
    TooManyBases(Address),
}

/// The engine's runtime type information for a class.
#[derive(Clone, Copy)]
pub struct Class<'a> {
    game: GameMemory<'a>,
    rtti: *mut Rtti,
}

impl<'a> Class<'a> {
    const MAX_BASES: usize = 16;

    /// Returns the class that a vtable of the engine belongs to. One without type information of its
    /// own counts as its base. The method that returns the class is in the same slot for all. Fails if
    /// its code is not `lea rax, [class]` and `ret`.
    pub fn from_vtable<T>(
        game: GameMemory<'a>,
        vtable: *mut Vtable<T>,
    ) -> Result<Self, ClassError> {
        let getter =
            game.read_method(&game.engine().node.class_of, vtable.cast::<Vtable<Node>>())?;
        let code: [u8; 8] = game.read(getter.as_ptr())?;
        let [0x48, 0x8d, 0x05, a, b, c, d, 0xc3] = code else {
            return Err(ClassError::UnexpectedGetter(getter));
        };
        let next_instruction = getter.as_mut_ptr::<u8>().wrapping_add(7);
        let distance = i32::from_le_bytes([a, b, c, d]) as isize;
        Ok(Self {
            game,
            rtti: next_instruction.wrapping_offset(distance).cast(),
        })
    }

    pub fn name(self) -> Result<ClassName, ClassError> {
        let name = self.game.read(self.rtti)?.name;
        Ok(ClassName(self.game.read(name.cast())?))
    }

    /// Iterates from this class through its base classes.
    pub fn with_bases(self) -> impl Iterator<Item = Result<Self, ClassError>> {
        let mut bases = 0;
        std::iter::successors(Some(Ok(self)), move |class| {
            let class = class.ok()?;
            bases += 1;
            if bases > Self::MAX_BASES {
                return Some(Err(ClassError::TooManyBases(Address::from_ptr(self.rtti))));
            }
            class.base().transpose()
        })
    }

    /// Returns whether this is the class or one that derives from it.
    pub fn derives_from(self, class: &Global<Rtti>) -> Result<bool, ClassError> {
        for base in self.with_bases() {
            if base?.rtti == class.address() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn base(self) -> Result<Option<Self>, ClassError> {
        let rtti = self.game.read(self.rtti)?.base;
        Ok((!rtti.is_null()).then_some(Self { rtti, ..self }))
    }
}

/// The name of a class, cut off after 32 bytes, which still tell all classes apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClassName([u8; Self::MAX_LEN]);

impl ClassName {
    const MAX_LEN: usize = 32;

    pub fn as_bytes(&self) -> &[u8] {
        let end = self.0.iter().position(|byte| *byte == 0);
        &self.0[..end.unwrap_or(Self::MAX_LEN)]
    }
}

impl Display for ClassName {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> FmtResult {
        self.as_bytes().escape_ascii().fmt(formatter)
    }
}

/// What a caller has found out about each class, by its vtable. Starts over when it is full.
pub struct ClassCache<V>(HashMap<usize, V>);

impl<V> Default for ClassCache<V> {
    fn default() -> Self {
        Self(HashMap::with_capacity(512))
    }
}

impl<V: Copy> ClassCache<V> {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Returns what is known about the class, or else asks `classify` and keeps the answer.
    pub fn get_or_classify<'a, T, E: From<ClassError>>(
        &mut self,
        game: GameMemory<'a>,
        vtable: *mut Vtable<T>,
        classify: impl FnOnce(Class<'a>) -> Result<V, E>,
    ) -> Result<V, E> {
        if let Some(cached) = self.0.get(&vtable.addr()) {
            return Ok(*cached);
        }
        let classified = classify(Class::from_vtable(game, vtable)?)?;
        if self.0.len() == self.0.capacity() {
            self.0.clear();
        }
        self.0.insert(vtable.addr(), classified);
        Ok(classified)
    }
}
