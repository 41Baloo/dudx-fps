use super::{DrawFallback, verifier::Mismatch};
use hashbrown::HashSet;

/// Logs why units are left to the game, each reason once.
#[derive(Default)]
pub struct FallbackLog {
    mismatches: Vec<Mismatch>,
    /// The `bool` says whether the unit was ours, so that its frame lacks it.
    fallbacks: HashSet<(DrawFallback, bool)>,
}

impl FallbackLog {
    pub fn log_mismatch(&mut self, mismatch: &Mismatch) {
        let mut known = self.mismatches.iter();
        if !known.any(|known| known.is_same_kind(mismatch)) {
            tracing::info!("renderer: unit left to the game: {mismatch}");
            self.mismatches.push(mismatch.clone());
        }
    }

    pub fn log_fallback(&mut self, fallback: DrawFallback, is_ours: bool) {
        if !self.fallbacks.insert((fallback, is_ours)) {
            return;
        }
        if is_ours {
            tracing::warn!(
                "renderer: unit missing from a frame: {fallback}; it goes back to the game"
            );
        } else {
            tracing::info!("renderer: unit left to the game: {fallback}");
        }
    }
}
