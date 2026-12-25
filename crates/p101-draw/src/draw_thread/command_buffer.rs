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
    /// From here to its first marked draw the engine draws the sky, which it centers on the camera.
    ViewBegin,
    GameDraw {
        id: Option<DrawId>,
        /// `None` for an opaque draw, infinite for a blended one whose depth is unknown.
        depth: Option<f32>,
    },
    BlendedEnd,
}

impl Marker {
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

#[derive(Default)]
pub(super) struct CommandBuffer {
    bytes: Vec<u8>,
    markers: Vec<(usize, Marker)>,
    view_start: usize,
    pub new_objects: Vec<SharedObject<IUnknown>>,
    /// Released when the next frame begins, before its new objects: extra frames still use them.
    pub unused_objects: Vec<ObjectAddress>,
    /// References that the draw thread gives back, because `Release` waits for the device's lock.
    pub released_objects: Vec<SharedObject<IUnknown>>,
    /// `None` until the frame clears the whole target or draws.
    pub starts_with_clear: Option<bool>,
    /// On the [`MonotonicClock`].
    pub frame_start: Duration,
    pub split_draws: Option<SplitDraws>,
    /// The draw thread drops the sender as soon as Present returns.
    pub expected_present_end: Option<Sender<Instant>>,
}

pub(super) struct SplitDraws {
    pub frame: FrameId,
    /// The address of the game's camera, only compared.
    pub camera_id: usize,
    pub units: Vec<NodeId>,
}

impl CommandBuffer {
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

    /// `None` comes with the calls before the first marker.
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
