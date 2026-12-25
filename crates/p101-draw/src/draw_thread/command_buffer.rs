use crate::{
    commands::{Command, CommandReader, ObjectAddress},
    device::SharedObject,
};
use p101_scene::{
    extract::MonotonicClock,
    stream::NodeId,
    world_split::{DrawId, FrameId},
};
use std::{
    iter,
    sync::mpsc::Sender,
    time::{Duration, Instant},
};
use windows::core::IUnknown;

/// A place between the game's calls at which our draws come in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Marker {
    /// The start of the world's view. What the engine draws from here to its first marked draw is the
    /// sky, which it centers on the camera.
    ViewBegin,
    /// Before a draw of the engine.
    GameDraw {
        /// The mesh, if the scene knows it.
        id: Option<DrawId>,
        /// `None` for an opaque draw, infinite for a blended one whose depth is unknown.
        depth: Option<f32>,
    },
    /// The end of the world's view, after the engine's last blended draw. Our remaining draws come
    /// before it.
    BlendedEnd,
}

impl Marker {
    /// Returns whether the game's draw at this marker comes after a draw of ours with this depth.
    pub(crate) fn comes_after(self, depth: Option<f32>) -> bool {
        match self {
            Self::ViewBegin => false,
            Self::GameDraw { depth: game, .. } => {
                game.is_some_and(|game| depth.is_none_or(|ours| ours > game))
            }
            Self::BlendedEnd => true,
        }
    }
}

/// The device calls of one frame.
#[derive(Default)]
pub(super) struct CommandBuffer {
    bytes: Vec<u8>,
    /// The markers and where they stand in `bytes`.
    markers: Vec<(usize, Marker)>,
    /// Where the world's view begins in `bytes`.
    view_start: usize,
    /// The objects that no earlier frame has named.
    pub new_objects: Vec<SharedObject<IUnknown>>,
    /// The objects that no later frame names. Extra frames of this one still do, so the draw thread
    /// releases them when the next one begins, before its new objects come.
    pub unused_objects: Vec<ObjectAddress>,
    /// References that the draw thread gives back, because `Release` waits for the device's lock.
    pub released_objects: Vec<SharedObject<IUnknown>>,
    /// Whether the frame clears the whole target before it draws anything. `None` until it does one of
    /// the two.
    pub starts_with_clear: Option<bool>,
    /// The time on the [`MonotonicClock`] at which the game began the frame, to compare with the
    /// timestamp of a plan.
    pub frame_start: Duration,
    pub split_draws: Option<SplitDraws>,
    /// The draw thread drops the sender as soon as Present returns.
    pub expected_present_end: Option<Sender<Instant>>,
}

/// Our part of a split frame.
pub(super) struct SplitDraws {
    pub frame: FrameId,
    /// The address of the game's camera, only to see whether two frames have the same one.
    pub camera_id: usize,
    pub units: Vec<NodeId>,
}

impl CommandBuffer {
    /// Empties the buffer for a frame that begins now.
    pub fn begin_frame(&mut self) {
        self.bytes.clear();
        self.markers.clear();
        self.view_start = 0;
        self.new_objects.clear();
        self.unused_objects.clear();
        self.released_objects.clear();
        self.starts_with_clear = None;
        self.frame_start = MonotonicClock::now();
        self.split_draws = None;
    }

    #[inline(always)]
    pub fn push(&mut self, command: &Command<'_>) {
        command.write(&mut self.bytes);
    }

    pub fn begin_view(&mut self) {
        self.view_start = self.bytes.len();
    }

    /// Splits the world's view, of which the engine has drawn only the sky.
    pub fn split(&mut self, draws: SplitDraws) {
        self.split_draws = Some(draws);
        self.markers.push((self.view_start, Marker::ViewBegin));
    }

    pub fn insert_marker(&mut self, marker: Marker) {
        if self.split_draws.is_some() {
            self.markers.push((self.bytes.len(), marker));
        }
    }

    pub fn commands(&self) -> CommandReader<'_> {
        CommandReader(&self.bytes)
    }

    /// Returns the calls between two markers each, with the marker before them. The first part has
    /// none.
    pub fn commands_by_marker(
        &self,
    ) -> impl Iterator<Item = (Option<Marker>, CommandReader<'_>)> + Clone {
        let starts = self.markers.iter().map(|&(at, marker)| (at, Some(marker)));
        let ends = self.markers.iter().map(|&(at, _)| at);
        let ends = ends.chain([self.bytes.len()]);
        let parts = iter::once((0, None)).chain(starts).zip(ends);
        parts.map(|((start, marker), end)| (marker, CommandReader(&self.bytes[start..end])))
    }
}
