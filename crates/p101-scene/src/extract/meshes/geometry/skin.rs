use super::Geometry;
use crate::{
    extract::{
        fallback::MeshFallback,
        meshes::{buffer::MeshBuffer, watched_reader::WatchedReader},
        scene::{SceneTracker, SceneTree},
    },
    stream::{Bone, BoneBound, BoundingSphere, NodeId, SkinRoot, SubmeshRange, Transform, U16},
};
use arrayvec::ArrayVec;
use p101_engine::abi::{
    Node,
    mesh::{MeshDrawState, SkinningModifier},
};
use p101_hooks::GameMemory;
use std::ptr::null_mut;
use thunderdome::Index;
use zerocopy::FromBytes;

/// The skin of the mesh that was read last. The palette of a submesh turns the bone indices of its
/// vertices into indices of `bones`.
#[derive(Default)]
pub(super) struct Skin {
    /// `None` for a mesh without a skin.
    pub root: Option<SkinRoot>,
    pub bones: ArrayVec<Bone, { Self::MAX_BONES }>,
    /// Empty if the mesh has a single bound.
    pub bone_bounds: ArrayVec<BoneBound, { Self::MAX_BONES }>,
    pub palette_ranges: ArrayVec<SubmeshRange, { Geometry::MAX_SUBMESHES }>,
    pub palette_bones: ArrayVec<U16, { Self::MAX_PALETTE_BONES }>,
}

impl Skin {
    const MAX_BONES: usize = 256;
    const MAX_PALETTE_BONES: usize = 1 << 11;

    pub fn clear(&mut self) {
        self.root = None;
        self.bones.clear();
        self.bone_bounds.clear();
        self.palette_ranges.clear();
        self.palette_bones.clear();
    }

    /// Reads the skin, if the mesh has one, and `palettes`, the buffer with the bone indices of each
    /// submesh.
    pub fn read(
        &mut self,
        reader: &mut WatchedReader<'_>,
        scene: &mut SceneTracker,
        draw_state: &MeshDrawState,
        palettes: Option<MeshBuffer>,
    ) -> Result<(), MeshFallback> {
        let modifiers = draw_state.active_modifiers();
        let mut modifiers = modifiers.ok_or(MeshFallback::MultipleModifiers)?;
        let Some(modifier) = modifiers.next() else {
            return Ok(());
        };
        if modifiers.next().is_some() {
            return Err(MeshFallback::MultipleModifiers);
        }
        let class = reader.read_class_name(modifier)?;
        if class.as_bytes() != b"NiSkinningMeshModifier" {
            return Err(MeshFallback::UnknownModifier(class));
        }
        let modifier: SkinningModifier = reader.read(modifier.cast())?;
        if modifier.is_skinned_on_cpu() {
            return Err(MeshFallback::CpuSkinning);
        }
        let palettes = palettes.ok_or(MeshFallback::MissingPalette)?;
        self.read_bones(reader, scene, &modifier)?;
        self.read_palettes(reader, draw_state.submesh_count.into(), &palettes)
    }

    /// Reads the bones with their bounds, and watches them. A change of a bone also advances the counter
    /// of its first skin root, so only a bone with another root is watched by itself.
    fn read_bones(
        &mut self,
        reader: &mut WatchedReader<'_>,
        scene: &mut SceneTracker,
        modifier: &SkinningModifier,
    ) -> Result<(), MeshFallback> {
        let count = modifier.bone_count as usize;
        if count == 0 {
            return Err(MeshFallback::SkinWithoutBones);
        }
        if count > Self::MAX_BONES {
            return Err(MeshFallback::TooManyBones);
        }
        let game = reader.game;
        let root = Self::find_bone(game, &mut scene.tree, modifier.root_parent)?;
        let mut game_nodes = [null_mut(); Self::MAX_BONES];
        let game_nodes = &mut game_nodes[..count];
        reader.read_slice(modifier.bones, game_nodes)?;
        for (index, game_node) in game_nodes.iter().enumerate() {
            let bone = Self::find_bone(game, &mut scene.tree, *game_node)?;
            let has_this_root = scene.assign_skin_root(bone, root);
            if !has_this_root {
                reader.watch_counter(SceneTree::bone_change_counter(bone))?;
            }
            let skin_to_bone = game.read(modifier.skin_to_bone.wrapping_add(index))?;
            self.bones.push(Bone {
                node: NodeId::from(bone),
                skin_to_bone: Transform::from_array(skin_to_bone),
            });
            if modifier.has_bone_bounds() {
                let sphere = game.read(modifier.bone_bounds.wrapping_add(index))?;
                let flags = game.read_field(&reader.engine().node.flags, *game_node)?;
                self.bone_bounds.push(BoneBound {
                    sphere: BoundingSphere::try_new(sphere).ok_or(MeshFallback::InvalidBound)?,
                    is_included: index == 0 || flags & Node::SELECTIVE_UPDATE != 0,
                });
            }
        }
        reader.watch_counter(SceneTree::bone_change_counter(root))?;
        self.root = Some(SkinRoot {
            node: root.into(),
            root_to_skin: Transform::from_array(modifier.root_parent_to_skin),
        });
        Ok(())
    }

    fn find_bone(
        game: GameMemory<'_>,
        tree: &mut SceneTree,
        game_node: *mut Node,
    ) -> Result<Index, MeshFallback> {
        let bone = tree.find_complete(game_node);
        let bone = bone.ok_or(MeshFallback::BoneNotInScene)?;
        tree.check_place(game, bone)?;
        Ok(bone)
    }

    fn read_palettes(
        &mut self,
        reader: &mut WatchedReader<'_>,
        submesh_count: usize,
        palettes: &MeshBuffer,
    ) -> Result<(), MeshFallback> {
        let stride = palettes.stream.stride;
        if stride != 2 {
            return Err(MeshFallback::UnsupportedIndexSize(stride));
        }
        let ranges = palettes.read_ranges(reader, submesh_count)?;
        let blob = palettes.read_blob(reader)?;
        for SubmeshRange { start, count } in ranges {
            let bytes = &blob.bytes[start as usize * size_of::<U16>()..];
            let palette = <[U16]>::ref_from_prefix_with_elems(bytes, count as usize);
            let (palette, _) = palette.map_err(|_| MeshFallback::InvalidPalette)?;
            if palette
                .iter()
                .any(|bone| usize::from(*bone) >= self.bones.len())
            {
                return Err(MeshFallback::InvalidPalette);
            }
            let start = self.palette_bones.len() as u32;
            self.palette_ranges.push(SubmeshRange { start, count });
            let added = self.palette_bones.try_extend_from_slice(palette);
            added.map_err(|_| MeshFallback::TooManyBones)?;
        }
        Ok(())
    }
}
