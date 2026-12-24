use crate::{Address, Game, GameMemory, Live, LoadedModule, MemoryError};
use p101_engine::{Engine, Image, ImageError, ResolveError};
use std::sync::OnceLock;
use windows::Win32::System::Memory::{
    PAGE_EXECUTE_READ, PAGE_PROTECTION_FLAGS, PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY,
};

/// Why the engine was not found in the client.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("cannot query the client's pages: {0}")]
    Query(#[from] windows::core::Error),
    #[error("the page at {at} has the unexpected protection {protection:#x}")]
    PageProtection { at: Address, protection: u32 },
    #[error(transparent)]
    Memory(#[from] MemoryError),
    #[error(transparent)]
    Image(#[from] ImageError),
    #[error(transparent)]
    Resolve(#[from] ResolveError),
}

impl Live<Engine> {
    /// Finds the engine's functions and fields in the running client, and keeps them for the life of
    /// the process. Fails for a build that is not supported, or if anything is missing.
    ///
    /// # Safety
    /// Nothing may have hooked the client yet, and nobody may change its code or the protection of
    /// its pages while this runs. The client must use what is found as our types and hooks expect.
    pub unsafe fn find_in_client() -> Result<Self, EngineError> {
        let client = LoadedModule::program();
        tracing::info!("start: client at {}", client.base());
        let image = unsafe { client.read_image() }?;
        let (timestamp, size) = (image.timestamp(), image.size());
        tracing::info!("start: client build {timestamp:#x}, {size} bytes");
        let engine = Engine::resolve(&image)?;
        Ok(unsafe { Self::assume(Box::leak(Box::new(engine))) })
    }
}

/// The engine of this process.
static ENGINE: OnceLock<Live<Engine>> = OnceLock::new();

impl Game<'_> {
    /// Registers the engine, before any hook is installed. Only the first call has an effect.
    pub fn set_engine(engine: Live<Engine>) {
        let _ = ENGINE.set(engine);
    }
}

impl GameMemory<'_> {
    /// Returns the engine of this process.
    ///
    /// # Panics
    /// If [`Game::set_engine`] was not called.
    pub fn engine(self) -> &'static Live<Engine> {
        ENGINE.get().expect("the engine is set before the hooks")
    }
}

impl LoadedModule {
    /// Copies the image, with zeros in place of the pages that can be written.
    ///
    /// # Safety
    /// Nobody may change the other pages, or the protection of any page, while this runs.
    unsafe fn read_image(self) -> Result<Image, EngineError> {
        let base = self.base();
        let memory = unsafe { GameMemory::assume_unchanged() };
        let mut bytes = Vec::<u8>::new();
        loop {
            let at = Address::new(base.raw() + bytes.len());
            let region = at.query_region()?;
            if Address::from_ptr(region.AllocationBase) != base {
                return Ok(Image::from_memory(base.raw() as u64, bytes)?);
            }
            match region.Protect {
                PAGE_READONLY | PAGE_EXECUTE_READ => {
                    memory.read_to_vec(at.as_ptr(), region.RegionSize, &mut bytes)?;
                }
                PAGE_READWRITE | PAGE_WRITECOPY => {
                    bytes.resize(bytes.len() + region.RegionSize, 0);
                }
                PAGE_PROTECTION_FLAGS(protection) => {
                    return Err(EngineError::PageProtection { at, protection });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_holds_code_of_running_program() {
        let image = unsafe { LoadedModule::program().read_image() }.unwrap();
        let function = LoadedModule::read_image as *const [u8; 16];
        let rva = image.rva(function.addr() as u64).unwrap();
        assert_eq!(image.read(rva, 16).unwrap(), unsafe { *function });
    }
}
