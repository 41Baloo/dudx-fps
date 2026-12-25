use crate::{Address, Game, GameMemory, Live, LoadedModule, MemoryError};
use p101_engine::{Engine, Image, ImageError, ResolveError};
use std::sync::OnceLock;
use windows::Win32::System::Memory::{
    PAGE_EXECUTE_READ, PAGE_PROTECTION_FLAGS, PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY,
};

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
    #[error("client build {build:#x} does not fit: {cause}")]
    Resolve { build: u32, cause: ResolveError },
}

impl Live<Engine> {
    /// # Safety
    /// The client must be unhooked and match our types and calling conventions.
    /// Keep its code, read-only data and page protections unchanged during the scan.
    pub unsafe fn find_in_client() -> Result<Self, EngineError> {
        let client = LoadedModule::program();
        tracing::info!("start: client at {}", client.base());
        let image = unsafe { client.read_image() }?;
        let (build, size) = (image.timestamp(), image.size());
        tracing::info!("start: client build {build:#x}, {size} bytes");
        let engine = Engine::resolve(&image);
        let engine = engine.map_err(|cause| EngineError::Resolve { build, cause })?;
        Ok(unsafe { Self::assume(Box::leak(Box::new(engine))) })
    }
}

static ENGINE: OnceLock<Live<Engine>> = OnceLock::new();

impl Game<'_> {
    /// Call it before any hook is installed.
    pub fn set_engine(engine: Live<Engine>) {
        let _ = ENGINE.set(engine);
    }
}

impl GameMemory<'_> {
    pub fn engine(self) -> &'static Live<Engine> {
        ENGINE.get().expect("the engine is set before the hooks")
    }
}

impl LoadedModule {
    /// Pages that can be written are copied as zeros.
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
