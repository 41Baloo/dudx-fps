use crate::cut::CutError;
use p101_engine::abi::Node;
use p101_hooks::{Game, Walker};

pub(crate) struct EngineTree;

impl EngineTree {
    pub fn read_children(
        game: Game<'_>,
        node: *mut Node,
        into: &mut Vec<*mut Node>,
    ) -> Result<(), CutError> {
        into.clear();
        let children = game.read_field(&game.engine().node.children, node)?;
        if children.len > children.capacity {
            return Err(CutError::InvalidLength);
        }
        game.read_to_vec(children.items, children.len.into(), into)?;
        into.retain(|child| !child.is_null());
        Ok(())
    }

    pub fn top_level_ancestor(walker: Walker<'_>, mut node: *mut Node) -> Option<*mut Node> {
        const MAX_DEPTH: usize = 256;
        let field = &walker.engine().node.parent;
        let mut child = None;
        for _ in 0..MAX_DEPTH {
            let parent = walker.read_field(field, node).ok()?;
            if parent.is_null() {
                return child;
            }
            child = Some(node);
            node = parent;
        }
        None
    }
}
