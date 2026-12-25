use crate::{
    extract::{ExtractError, edits::EditHooks},
    stream::NodeKind,
};
use p101_engine::abi::{Node, Vtable};
use p101_hooks::{Address, Class, ClassError, GameMemory};

#[derive(Clone, Copy)]
pub(crate) struct NodeClass {
    pub kind: NodeKind,
    pub can_have_children: bool,
}

impl NodeClass {
    pub fn from_class(
        game: GameMemory<'_>,
        vtable: *mut Vtable<Node>,
        class: Class<'_>,
    ) -> Result<Self, ExtractError> {
        let name = class.name()?;
        let is_ni_node = class.derives_from(&game.engine().node.class)?;
        let kind = match name.as_bytes() {
            b"NiBillboardNode" | b"BillboardNode" => NodeKind::BillboardNode,
            b"NiSortAdjustNode" => NodeKind::SortAdjustNode,
            b"NiMesh" => NodeKind::Mesh,
            b"NiPSMeshParticleSystem" => NodeKind::ParticleSystem,
            b"NiPSParticleSystem" => NodeKind::QuadParticleSystem,
            b"NiNode" => NodeKind::Node,
            _ if is_ni_node || Self::is_render_object(class)? => NodeKind::Unsupported,
            _ => NodeKind::Node,
        };
        if is_ni_node && !EditHooks::are_installed_in(game, vtable)? {
            return Err(ExtractError::UnhookedVtable {
                class: name,
                vtable: Address::from_ptr(vtable),
            });
        }
        Ok(Self {
            kind,
            can_have_children: is_ni_node || kind == NodeKind::ParticleSystem,
        })
    }

    fn is_render_object(class: Class<'_>) -> Result<bool, ClassError> {
        for base in class.with_bases() {
            if base?.name()?.as_bytes() == b"NiRenderObject" {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
