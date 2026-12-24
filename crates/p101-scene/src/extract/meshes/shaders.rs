mod info;

use super::{change_detector::ChangeDetector, watched_reader::WatchedReader};
use crate::extract::fallback::MeshFallback;
use hashbrown::HashMap;
pub(super) use info::{ShaderInfo, StageInfo, WantedAttribute};
use p101_engine::abi::mesh::Shader;
use p101_hooks::GameMemory;
use thunderdome::{Arena, Index};

/// The index of a shader in the [`ShaderCache`].
#[derive(Clone, Copy)]
pub(super) struct ShaderIndex(Index);

struct CachedShader {
    detector: ChangeDetector,
    info: ShaderInfo,
    /// The update in which it was read or last found unchanged.
    last_checked: u32,
}

/// The shaders read so far, by address, each with a detector that tells when the game changed it.
pub(super) struct ShaderCache {
    shaders: Arena<CachedShader>,
    by_address: HashMap<*mut Shader, ShaderIndex>,
    update_count: u32,
}

impl ShaderCache {
    const MAX_SHADERS: usize = 1 << 8;

    pub fn new() -> Self {
        Self {
            shaders: Arena::with_capacity(Self::MAX_SHADERS),
            by_address: HashMap::with_capacity(2 * Self::MAX_SHADERS),
            update_count: 0,
        }
    }

    pub fn begin_update(&mut self) {
        self.update_count = self.update_count.wrapping_add(1);
    }

    pub fn clear(&mut self) {
        self.shaders.clear();
        self.by_address.clear();
    }

    /// Returns whether the shader is still as it was read. One that the cache no longer has counts as
    /// changed.
    pub fn is_unchanged(&mut self, game: GameMemory<'_>, shader: ShaderIndex) -> bool {
        let Some(cached) = self.shaders.get_mut(shader.0) else {
            return false;
        };
        let is_unchanged =
            cached.last_checked == self.update_count || cached.detector.is_unchanged(game);
        if is_unchanged {
            cached.last_checked = self.update_count;
        }
        is_unchanged
    }

    pub fn get_or_read(
        &mut self,
        reader: &mut WatchedReader<'_>,
        address: *mut Shader,
    ) -> Result<ShaderIndex, MeshFallback> {
        match self.by_address.get(&address).copied() {
            Some(cached) if self.is_unchanged(reader.game, cached) => Ok(cached),
            _ => self.read(reader, address),
        }
    }

    /// Returns what was read of a shader.
    ///
    /// # Panics
    ///
    /// If the cache no longer has it. It keeps all that were used in this update.
    pub fn info(&self, shader: ShaderIndex) -> &ShaderInfo {
        &self.shaders[shader.0].info
    }

    /// Reads a shader and puts it in the place of an outdated one, or of one that this update has not used
    /// if the cache is full.
    fn read(
        &mut self,
        reader: &mut WatchedReader<'_>,
        address: *mut Shader,
    ) -> Result<ShaderIndex, MeshFallback> {
        let mut detector = ChangeDetector::default();
        let info = ShaderInfo::read(&mut reader.with_detector(&mut detector), address)?;
        if let Some(outdated) = self.by_address.remove(&address) {
            self.shaders.remove(outdated.0);
        } else if self.shaders.len() == Self::MAX_SHADERS {
            let mut shaders = self.shaders.iter();
            let unused = shaders.find(|(_, cached)| cached.last_checked != self.update_count);
            let (unused, cached) = unused.ok_or(MeshFallback::TooManyShaders)?;
            self.by_address.remove(&cached.info.address);
            self.shaders.remove(unused);
        }
        let shader = ShaderIndex(self.shaders.insert(CachedShader {
            detector,
            info,
            last_checked: self.update_count,
        }));
        self.by_address.insert(address, shader);
        Ok(shader)
    }
}
