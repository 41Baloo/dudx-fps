use super::{members::GroupMembers, nodes::NodeTree};
use crate::{
    plan::FallbackReasons,
    transform::{BoundingSphere, SkinMatrix, Transform},
};
use p101_scene::stream::{self, BoneBound, NodeId};
use std::{range::Range, sync::Arc};

/// How a skinned mesh is bound to its bones.
pub(crate) struct SkinBinding {
    /// The root of its skeleton.
    pub(super) root: NodeId,
    pub(super) bones: Vec<NodeId>,
    /// A bound for each bone, if the mesh has none for the whole model.
    bone_bounds: Vec<BoneBound>,
    /// The palettes of all submeshes in a row: the index of each bone in `bones`, with its skin-to-bone
    /// transform.
    pub(super) palettes: Vec<(usize, Transform)>,
    root_to_skin: Transform,
}

impl SkinBinding {
    /// Returns `None` for a mesh that is no skin.
    pub fn new(mesh: &stream::Mesh<'_>) -> Option<Self> {
        let root = mesh.skin?;
        let palettes = mesh.palette_bones.iter().map(|bone| {
            let bone: usize = bone.get().into();
            (bone, mesh.bones[bone].skin_to_bone.into())
        });
        Some(Self {
            root: root.node,
            bones: mesh.bones.iter().map(|bone| bone.node).collect(),
            bone_bounds: mesh.bone_bounds.to_vec(),
            palettes: palettes.collect(),
            root_to_skin: root.root_to_skin.into(),
        })
    }
}

/// A skin with the entries of its bones in this group.
pub(super) struct GroupSkin {
    entry: usize,
    binding: Arc<SkinBinding>,
    root_entry: usize,
    bone_entries: Vec<usize>,
}

impl GroupSkin {
    /// Returns `None` if the node is no skin, or if its root or a bone is not in the group.
    fn new(entry: usize, members: &GroupMembers, tree: &NodeTree) -> Option<Self> {
        let binding = tree[members[entry].id].binding()?;
        let bones = binding.bones.iter().map(|&bone| members.find(tree, bone));
        Some(Self {
            entry,
            root_entry: members.find(tree, binding.root)?,
            bone_entries: bones.collect::<Option<_>>()?,
            binding: binding.clone(),
        })
    }

    fn world_to_skin(&self, world_transforms: &[Transform]) -> Transform {
        let world_to_root = world_transforms[self.root_entry].inverse();
        self.binding.root_to_skin.compose(&world_to_root)
    }

    /// Returns the world bound around those of its bones, or `None` if it has one for the whole
    /// model. Like the matrices, it is displaced from where the root places the skin to where its own
    /// node does, unless the scale of the root is 0.
    fn world_bound(&self, world_transforms: &[Transform]) -> Option<BoundingSphere> {
        if self.binding.bone_bounds.is_empty() {
            return None;
        }
        let bones = self.bone_entries.iter().zip(&self.binding.bone_bounds);
        let bones = bones.filter(|(_, bound)| bound.is_included);
        let spheres = bones
            .map(|(&bone, bound)| world_transforms[bone].transform_sphere(bound.sphere.into()));
        let sphere = spheres.reduce(BoundingSphere::enclose).unwrap_or_default();
        let world_to_skin = self.world_to_skin(world_transforms);
        Some(if world_to_skin.is_finite() {
            let skin_to_world = world_transforms[self.entry];
            skin_to_world.transform_sphere(world_to_skin.transform_sphere(sphere))
        } else {
            sphere
        })
    }

    /// Appends a matrix for each bone of its palettes and returns their range, or the reason if one is
    /// not finite. Those before it stay in the list then.
    ///
    /// The bones place the skin by its root, but the engine places it by its own node. So each matrix
    /// is displaced by the difference.
    pub fn append_matrices(
        &self,
        world_transforms: &[Transform],
        matrices: &mut Vec<SkinMatrix>,
    ) -> Result<Range<usize>, FallbackReasons> {
        let start = matrices.len();
        let skin_to_world = world_transforms[self.entry];
        let displacement = skin_to_world.compose(&self.world_to_skin(world_transforms));
        for (bone, skin_to_bone) in &self.binding.palettes {
            let bone_to_world = displacement.compose(&world_transforms[self.bone_entries[*bone]]);
            let matrix = bone_to_world.compose(skin_to_bone).matrix();
            if !matrix.is_finite() {
                return Err(FallbackReasons::NON_FINITE_TRANSFORM);
            }
            let [x, y, z, _] = matrix.transpose().to_cols_array_2d();
            matrices.push([x, y, z]);
        }
        Ok((start..matrices.len()).into())
    }
}

/// The skins of a group that we can draw, in the order of its members. Left out are those whose root or
/// a bone is not in the group, and those inside a larger unit, because we would not turn their bones
/// with a billboard above.
pub(super) struct Skins(Vec<GroupSkin>);

impl Skins {
    pub fn new(members: &GroupMembers, tree: &NodeTree) -> Self {
        let units = members.own_range();
        let units = units.filter(|&entry| members[entry].unit_entry == entry);
        let skins = units.filter_map(|entry| GroupSkin::new(entry, members, tree));
        Self(skins.collect())
    }

    pub fn find(&self, entry: usize) -> Option<&GroupSkin> {
        let index = self.0.binary_search_by_key(&entry, |skin| skin.entry);
        index.ok().map(|index| &self.0[index])
    }

    /// Returns the entries and world bounds of the skins that have a bound for each bone.
    pub fn world_bounds(
        &self,
        world_transforms: &[Transform],
    ) -> impl Iterator<Item = (usize, BoundingSphere)> {
        let skins = self.0.iter();
        skins.filter_map(|skin| Some((skin.entry, skin.world_bound(world_transforms)?)))
    }
}
