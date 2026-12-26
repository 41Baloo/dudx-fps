use super::{DrawFallback, verifier::Mismatch};
use hashbrown::HashSet;

#[derive(Default)]
pub struct FallbackLog {
    mismatches: Vec<Mismatch>,
    fallbacks: HashSet<LoggedFallback>,
}

#[derive(PartialEq, Eq, Hash)]
struct LoggedFallback {
    fallback: DrawFallback,
    was_ours: bool,
}

impl FallbackLog {
    pub fn log_mismatch(&mut self, mismatch: &Mismatch) {
        let mut known = self.mismatches.iter();
        if !known.any(|known| known.is_same_kind(mismatch)) {
            tracing::info!("renderer: unit left to the game: {mismatch}");
            self.mismatches.push(mismatch.clone());
        }
    }

    pub fn log_fallback(&mut self, fallback: DrawFallback, was_ours: bool) {
        if !self.fallbacks.insert(LoggedFallback { fallback, was_ours }) {
            return;
        }
        if was_ours {
            tracing::warn!(
                "renderer: unit missing from a frame: {fallback}; it goes back to the game"
            );
        } else {
            tracing::info!("renderer: unit left to the game: {fallback}");
        }
    }
}
