use super::{DrawEncoder, DrawResources, SplitPlan};
use crate::{Marker, commands::CommandReader, interleaver::Interleaver};
use p101_mirror::plan::PlannedDraw;
use std::{
    iter::from_fn,
    ptr,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

/// Our draws of a frame in chunks that helper threads encode ahead of the draw thread.
pub struct OurDraws<'a> {
    pub chunks: Vec<DrawChunk<'a>>,
    /// Index of the first chunk that no thread has taken ahead.
    next: AtomicUsize,
}

/// Draws of ours without one of the game between them.
pub struct DrawChunk<'a> {
    /// Index of the part of the game's frame that it goes before, or the number of parts if it goes
    /// last.
    pub part_index: usize,
    resources: &'a DrawResources,
    draws: Vec<PlannedDraw<'a>>,
    calls: OnceLock<Vec<u8>>,
}

impl<'a> OurDraws<'a> {
    /// Splits our draws at the parts of the game's frame. `markers` has the marker that each part
    /// starts with, `None` for the first one. Draws that no marker comes after go last, as when the
    /// draw loop ends inside the world's view.
    pub fn new(
        split: &SplitPlan<'a>,
        resources: &'a DrawResources,
        markers: impl Iterator<Item = Option<Marker>>,
    ) -> Self {
        let mut draws = split.our_draws().peekable();
        let mut chunks = Vec::new();
        for (part_index, marker) in markers.chain([Some(Marker::BlendedEnd)]).enumerate() {
            let is_due = |draw: &PlannedDraw<'_>| {
                marker.is_some_and(|marker| marker.comes_after(draw.depth))
            };
            let mut due = from_fn(|| draws.next_if(is_due)).peekable();
            while due.peek().is_some() {
                chunks.push(DrawChunk {
                    part_index,
                    resources,
                    draws: due.by_ref().take(DrawChunk::MAX_DRAWS).collect(),
                    calls: OnceLock::new(),
                });
            }
        }
        let next = AtomicUsize::new(0);
        Self { chunks, next }
    }

    /// Encodes one chunk after another until each has been begun, here or on another thread.
    pub fn encode_ahead(&self) {
        let mut encoder = DrawEncoder::new();
        while let Some(chunk) = self.chunks.get(self.next.fetch_add(1, Relaxed)) {
            chunk.encode(&mut encoder);
        }
    }
}

impl DrawChunk<'_> {
    const MAX_DRAWS: usize = 32;

    /// Plays the chunk, and encodes it with `encoder` if no helper has begun to.
    pub fn play(&self, encoder: &mut DrawEncoder, interleaver: &mut Interleaver) {
        interleaver.play_ours(CommandReader(self.encode(encoder)));
    }

    /// Returns the calls of the chunk. Encodes them here, or waits for the thread that has begun
    /// to. Draws that lack something are left out: [`prepare`](super::PlanRenderer::prepare) has
    /// returned their units.
    fn encode(&self, encoder: &mut DrawEncoder) -> &[u8] {
        self.calls.get_or_init(|| {
            let mut last_state = None;
            for draw in &self.draws {
                let Ok((state, gpu_mesh)) = self.resources.find(draw) else {
                    continue;
                };
                if last_state.is_none_or(|last_state| !ptr::eq(last_state, state)) {
                    state.bind(draw, encoder);
                    last_state = Some(state);
                }
                state.bind_constants(draw, encoder);
                gpu_mesh.draw(state, draw.skin_matrices(), encoder);
            }
            encoder.take_calls()
        })
    }
}
