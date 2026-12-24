use crate::{extract::clock::Budget, stream::StreamSender};
use p101_hooks::GameMemory;

/// What every part of an update needs.
pub(crate) struct ExtractContext<'a> {
    pub game: GameMemory<'a>,
    pub stream: &'a mut StreamSender,
    pub budget: Budget,
}

impl<'a> ExtractContext<'a> {
    pub fn new(game: GameMemory<'a>, stream: &'a mut StreamSender, budget: Budget) -> Self {
        Self {
            game,
            stream,
            budget,
        }
    }

    /// Returns the same context with a budget of its own, for one piece of the work.
    pub fn with_budget(&mut self, budget: Budget) -> ExtractContext<'_> {
        ExtractContext::new(self.game, self.stream, budget)
    }
}
