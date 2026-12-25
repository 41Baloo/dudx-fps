use super::Compiler;
use thiserror::Error;

/// A piece of code that occurs exactly once in the client, in hex with `??` for any byte.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Signature {
    pub name: &'static str,
    pub msvc_14_29: &'static str,
    pub msvc_14_20: &'static str,
}

impl Signature {
    pub fn pattern(&self, compiler: Compiler) -> &'static str {
        match compiler {
            Compiler::Msvc14_29 => self.msvc_14_29,
            Compiler::Msvc14_20 => self.msvc_14_20,
        }
    }
}

#[derive(Debug, Error)]
#[error("signature {name} matches {count} times, expected once")]
pub struct SignatureError {
    pub name: &'static str,
    pub count: usize,
}

/// The instruction after a label in a signature.
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    pub signature: Signature,
    pub label: &'static str,
}

impl Mark {
    pub fn offset(&self, compiler: Compiler) -> u32 {
        let pattern = self.signature.pattern(compiler);
        let before = pattern.split_once(self.label).map(|(before, _)| before);
        let before = before.unwrap_or_else(|| panic!("no{} in {pattern}", self.label));
        Pattern::parse(before).bytes.len() as u32
    }
}

pub(super) struct Pattern {
    /// `None` stands for any byte.
    pub bytes: Vec<Option<u8>>,
    /// The longest run of fixed bytes.
    pub anchor: Vec<u8>,
    /// Where the anchor begins.
    anchor_offset: usize,
}

impl Pattern {
    pub fn parse(bytes: &str) -> Self {
        let parse = |byte| {
            let fixed = u8::from_str_radix(byte, 16);
            fixed.unwrap_or_else(|_| panic!("the byte {byte} in {bytes}"))
        };
        let words = bytes.split_ascii_whitespace();
        let words = words.filter(|word| !word.ends_with(':'));
        let bytes: Vec<_> = words
            .map(|byte| (byte != "??").then(|| parse(byte)))
            .collect();
        let runs = bytes.split(Option::is_none);
        let anchor = runs.max_by_key(|run| run.len()).unwrap_or_default();
        Self {
            anchor_offset: anchor
                .first()
                .and_then(|byte| bytes.element_offset(byte))
                .unwrap_or_default(),
            anchor: anchor.iter().copied().flatten().collect(),
            bytes,
        }
    }

    /// Returns where the pattern begins if it is around this anchor.
    pub fn match_around(&self, code: &[u8], anchor: usize) -> Option<usize> {
        let start = anchor.checked_sub(self.anchor_offset)?;
        let code = code.get(start..)?.get(..self.bytes.len())?;
        self.matches(code).then_some(start)
    }

    pub fn matches(&self, code: &[u8]) -> bool {
        let mut pairs = self.bytes.iter().zip(code);
        pairs.all(|(byte, actual)| byte.is_none_or(|byte| byte == *actual))
    }
}
