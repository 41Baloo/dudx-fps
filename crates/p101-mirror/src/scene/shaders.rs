use crate::plan::{FallbackReasons, Shader};
use hashbrown::HashMap;
use p101_scene::stream::{Blob, BlobId};
use std::sync::Arc;

/// The shaders of the scene so far, or why the game has to draw with them.
#[derive(Default)]
pub(super) struct Shaders(HashMap<BlobId, Result<Arc<Shader>, FallbackReasons>>);

impl Shaders {
    pub fn get_or_parse(&mut self, code: Arc<Blob>) -> Result<Arc<Shader>, FallbackReasons> {
        let shader = self.0.entry(code.id).or_insert_with(|| {
            let shader = Shader::parse(code);
            shader
                .map(Arc::new)
                .inspect_err(|reason| tracing::info!("mirror: shader left to the game: {reason}"))
        });
        shader.clone()
    }
}
