use super::{members::GroupMembers, nodes::NodeTree};
use crate::{
    plan::FallbackReasons,
    transform::{BoundingSphere, SkinMatrix, Transform},
};
use p101_scene::stream::{self, BoneBound, NodeId};
use std::{range::Range, sync::Arc};

pub(crate) struct SkinBinding {
    pub(super) root: NodeId,
    pub(super) bones: Vec<NodeId>,
    bone_bounds: Vec<BoneBound>,
    /// For all submeshes in a row: each bone's index in `bones`, and its skin-to-bone transform.
    pub(super) palettes: Vec<(usize, Transform)>,
    root_to_skin: Transform,
}

impl SkinBinding {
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

pub(super) struct GroupSkin {
    entry: usize,
    binding: Arc<SkinBinding>,
    root_entry: usize,
    bone_entries: Vec<usize>,
}

impl GroupSkin {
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

    /// Returns `None` if the skin has a bound for the whole model.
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

    /// Fails if a matrix is not finite, and those before it stay in the list.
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

    pub fn world_bounds(
        &self,
        world_transforms: &[Transform],
    ) -> impl Iterator<Item = (usize, BoundingSphere)> {
        let skins = self.0.iter();
        skins.filter_map(|skin| Some((skin.entry, skin.world_bound(world_transforms)?)))
    }
}
