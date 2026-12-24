//! The errors of the extraction. An [`ExtractError`] loses the snapshot, an [`Interrupt`] ends a part of the
//! update early and a [`FrameError`] leaves the frame to the game. The last two carry the first if the snapshot
//! is lost too. While a mesh is read, an error leaves only that mesh to the game.

use crate::{
    stream::{MirrorFailed, QueueFull},
    world_split::{UpdatePart, WorldFallback},
};
use hashbrown::HashSet;
use p101_engine::abi::Node;
use p101_hooks::{Address, ClassError, ClassName, FunctionAddress, MemoryError};
use std::{
    mem::{Discriminant, discriminant},
    panic::Location,
};

/// The reason why a snapshot is lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ExtractError {
    #[error(transparent)]
    Memory(#[from] MemoryError),
    #[error(transparent)]
    Class(#[from] ClassError),
    #[error(
        "the vtable at {vtable} of a {class} lacks our hooks, so edits of its nodes could be missed"
    )]
    UnhookedVtable { class: ClassName, vtable: Address },
    #[error("the vtable of the {class} at {node} changed from {old} to {new}")]
    VtableChanged {
        class: ClassName,
        node: Address,
        old: Address,
        new: Address,
    },
    #[error("the queue of edits is full, so one may be missing")]
    EditsMissed,
    #[error("another thread edited the node at {0}")]
    EditOnOtherThread(Address),
    #[error("the node at {0} or its children changed and no hook saw it")]
    ChangedWithoutEdit(Address),
    #[error("one of our hooks was replaced by {0}")]
    HookReplaced(FunctionAddress),
    #[error("too many nodes")]
    TooManyNodes,
    #[error("too many units to draw")]
    TooManyUnits,
    #[error("too many moving nodes")]
    TooManyMovingNodes,
    #[error("too many nodes with edited children")]
    TooManyEditedParents,
    #[error("the scene tree is too deep")]
    TreeTooDeep,
    #[error("the game object at {0} has an invalid child list")]
    InvalidChildList(Address),
    #[error("too many game objects")]
    TooManyObjects,
    #[error(transparent)]
    QueueFull(#[from] QueueFull),
    #[error(transparent)]
    MirrorFailed(#[from] MirrorFailed),
}

impl ExtractError {
    pub fn changed_without_edit(node: *mut Node) -> Self {
        Self::ChangedWithoutEdit(Address::from_ptr(node))
    }

    /// Returns the place in our code whose read failed, if one did.
    pub fn failed_read(&self) -> Option<&'static Location<'static>> {
        match self {
            Self::Memory(error) | Self::Class(ClassError::Memory(error)) => Some(error.caller),
            _ => None,
        }
    }
}

/// The reason why a part of the update ends early.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Interrupt {
    #[error("out of time")]
    OutOfTime,
    #[error(transparent)]
    Failed(#[from] ExtractError),
}

impl Interrupt {
    pub fn ignore_timeout(self) -> Result<(), ExtractError> {
        match self {
            Self::OutOfTime => Ok(()),
            Self::Failed(error) => Err(error),
        }
    }
}

impl From<MemoryError> for Interrupt {
    fn from(cause: MemoryError) -> Self {
        Self::Failed(cause.into())
    }
}

/// The reason why a frame cannot be split.
#[derive(Clone, Copy, Debug, thiserror::Error)]
pub(crate) enum FrameError {
    #[error(transparent)]
    DrawnByGame(#[from] WorldFallback),
    #[error(transparent)]
    Failed(#[from] ExtractError),
}

impl From<MemoryError> for FrameError {
    fn from(cause: MemoryError) -> Self {
        Self::Failed(cause.into())
    }
}

impl UpdatePart {
    /// Returns why the game has to draw the frame if this part of the update ran out of time or failed.
    pub(crate) fn check(self, result: Result<(), Interrupt>) -> Result<(), FrameError> {
        result.map_err(|interrupt| match interrupt {
            Interrupt::OutOfTime => WorldFallback::OutOfTime(self).into(),
            Interrupt::Failed(error) => error.into(),
        })
    }
}

/// Room for every variant of an error or a fallback, because the game's thread must not allocate.
pub(crate) const MAX_KINDS: usize = 96;

/// The kinds of an error or a fallback that the log has named, so that each is logged once. A failed read is another
/// kind at each place in our code.
pub(crate) struct LoggedKinds<T>(HashSet<(Discriminant<T>, Option<&'static Location<'static>>)>);

impl<T> LoggedKinds<T> {
    pub fn new() -> Self {
        Self(HashSet::with_capacity(2 * MAX_KINDS))
    }

    /// Adds the kind and returns whether it is new. Failed reads leave room for all other kinds.
    pub fn insert(&mut self, reason: &T, failed_read: Option<&'static Location<'static>>) -> bool {
        let has_room = failed_read.is_none() || self.0.len() < MAX_KINDS;
        has_room && self.0.insert((discriminant(reason), failed_read))
    }
}
