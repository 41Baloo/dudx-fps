use thiserror::Error;

/// A piece of code that occurs exactly once in the client, in hex with `??` for any byte.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Signature {
    pub name: &'static str,
    pub bytes: &'static str,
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
    pub offset: u32,
}

impl Mark {
    pub const fn after(signature: Signature, prefix: &str) -> Self {
        let mut offset = 0;
        let mut bytes = prefix.as_bytes();
        let mut in_word = false;
        while let Some((&byte, rest)) = bytes.split_first() {
            if !in_word && !byte.is_ascii_whitespace() {
                offset += 1;
            }
            in_word = !byte.is_ascii_whitespace();
            bytes = rest;
        }
        Self { signature, offset }
    }
}

pub(super) struct Pattern {
    /// `None` stands for any byte.
    bytes: Vec<Option<u8>>,
    /// The longest run of fixed bytes.
    pub anchor: Vec<u8>,
    /// Where the anchor begins.
    anchor_offset: usize,
}

impl Pattern {
    pub fn parse(signature: &Signature) -> Self {
        let parse = |byte| {
            let fixed = u8::from_str_radix(byte, 16);
            fixed.unwrap_or_else(|_| panic!("{} has the byte {byte}", signature.name))
        };
        let words = signature.bytes.split_ascii_whitespace();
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
        let mut pairs = self.bytes.iter().zip(code);
        pairs
            .all(|(byte, actual)| byte.is_none_or(|byte| byte == *actual))
            .then_some(start)
    }
}
