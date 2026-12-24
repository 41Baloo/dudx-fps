use crate::stream::{
    BillboardMode, BillboardModeSet, NodeId, NodeKind, NodeTransform, StreamSender, Transform,
    TransformsChanged, VisibilityChanged,
};
use p101_engine::abi::{Name, Node};
use p101_hooks::{GameMemory, MemoryError};
use thunderdome::Index;

/// What the game changes about a node without an edit of the scene.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct NodeValues {
    pub name: *mut Name,
    pub is_hidden: bool,
    /// The bound of a skin includes this bone ([`Node::SELECTIVE_UPDATE`]).
    pub is_in_skin_bounds: bool,
    /// `None` if the node is no billboard, or has a mode that does not turn.
    pub billboard_mode: Option<BillboardMode>,
    pub local: TransformBits,
}

/// Raw transform bits for exact comparisons.
pub(super) type TransformBits = [u32; 13];

impl NodeValues {
    #[inline]
    pub fn read(
        game: GameMemory<'_>,
        node: *mut Node,
        kind: NodeKind,
    ) -> Result<Self, MemoryError> {
        let layout = &game.engine().node;
        let billboard_mode = if kind == NodeKind::BillboardNode {
            let mode = game.read_field(&layout.billboard_mode, node)? & Node::BILLBOARD_MODE;
            BillboardMode::from_number(mode.into())
        } else {
            None
        };
        let flags = game.read_field(&layout.flags, node)?;
        Ok(Self {
            name: game.read_field(&layout.name, node)?,
            is_hidden: flags & Node::HIDDEN != 0,
            is_in_skin_bounds: flags & Node::SELECTIVE_UPDATE != 0,
            billboard_mode,
            local: game.read_field_as(&layout.local, node)?,
        })
    }

    pub fn prefetch(game: GameMemory<'_>, node: *mut Node) {
        let layout = &game.engine().node;
        game.prefetch_field(&layout.name, node);
        game.prefetch_field(&layout.flags, node);
        game.prefetch_field(&layout.local, node);
    }

    /// Sends what differs from the old values. Without old ones the node is new to the mirror, which takes
    /// it as shown and as no billboard, and has no transform for it.
    pub fn send_changes(&self, old: Option<&Self>, index: Index, stream: &mut StreamSender) {
        let node = NodeId::from(index);
        let (is_hidden, mode) = (self.is_hidden, self.billboard_mode);
        if is_hidden != old.is_some_and(|old| old.is_hidden) {
            stream.push(&VisibilityChanged { node, is_hidden });
        }
        if mode != old.and_then(|old| old.billboard_mode) {
            stream.push(&BillboardModeSet { node, mode });
        }
        if old.is_none_or(|old| old.local != self.local) {
            let local = Transform::from_array(self.local.map(f32::from_bits));
            let transforms = &[NodeTransform { node, local }];
            stream.push(&TransformsChanged { transforms });
        }
    }
}
