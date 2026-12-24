use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::Path,
};

/// A hash of all that the code of a shader depends on.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct ShaderKey(pub u64);

/// The code of a shader, saved in a file that has the key as its name and begins with a checksum.
#[derive(Debug, PartialEq)]
pub struct CompiledShader {
    pub key: ShaderKey,
    pub code: Vec<u8>,
}

impl CompiledShader {
    /// Reads a file. Returns `None` if [`Self::save`] has not written it, or not to its end.
    pub fn read(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        let key = ShaderKey(u64::from_str_radix(name, 16).ok()?);
        let file = fs::read(path).ok()?;
        let (checksum, code) = file.split_first_chunk()?;
        let code = code.to_vec();
        let shader = Self { key, code };
        (*checksum == shader.checksum()).then_some(shader)
    }

    pub fn save(&self, folder: &Path) -> io::Result<()> {
        let path = folder.join(format!("{:016x}", self.key.0));
        fs::write(path, [&self.checksum(), &*self.code].concat())
    }

    fn checksum(&self) -> [u8; 8] {
        let mut hasher = DefaultHasher::new();
        (self.key, &self.code).hash(&mut hasher);
        hasher.finish().to_le_bytes()
    }
}
