use super::{
    group::NodeGroup,
    members::GroupMembers,
    mesh::Mesh,
    nodes::NodeTree,
    skins::{GroupSkin, Skins},
    transforms::GroupTransforms,
    visibility::ShownNode,
};
use crate::{
    frame::Frame,
    plan::{Draw, DrawLists, Fallback, FallbackReasons, Resources},
    transform::{BoundingSphere, Transform},
};
use p101_scene::{
    stream::{NodeId, NodeKind},
    world_split::DrawId,
};
use std::range::Range;

impl DrawLists {
    pub(super) fn clear(&mut self) {
        self.draws.clear();
        self.skin_matrices.clear();
        self.fallbacks.clear();
        self.partly_visible.clear();
    }

    /// Joins the lists of all groups: the opaque draws, then the blended ones from the highest depth to
    /// the lowest. Opaque draws, and those of equal depth, stay in the order of the groups.
    pub(super) fn merge(groups: &[NodeGroup]) -> Self {
        let parts = groups.iter().map(|group| &group.draw_lists);
        let draw_count = parts.clone().map(|part| part.draws.len()).sum();
        let matrix_count = parts.clone().map(|part| part.skin_matrices.len()).sum();
        let mut merged = Self {
            skin_matrices: Vec::with_capacity(matrix_count),
            ..Self::default()
        };
        let mut draws = Vec::with_capacity(draw_count);
        for part in parts {
            let first_matrix = merged.skin_matrices.len();
            draws.extend(part.draws.iter().map(|draw| (first_matrix, draw)));
            merged.skin_matrices.extend_from_slice(&part.skin_matrices);
            merged.fallbacks.extend_from_slice(&part.fallbacks);
            merged.partly_visible.extend(&part.partly_visible);
        }
        let depth_key = |draw: &Draw| draw.depth.map_or(f32::NEG_INFINITY, |depth| -depth);
        draws.sort_by(|(_, a), (_, b)| depth_key(a).total_cmp(&depth_key(b)));
        let draws = draws.into_iter().map(|(first_matrix, draw)| {
            let mut draw = *draw;
            draw.matrix_range.start += first_matrix;
            draw.matrix_range.end += first_matrix;
            draw
        });
        merged.draws = draws.collect();
        merged
    }
}

pub(super) struct CullContext<'a> {
    pub tree: &'a NodeTree,
    pub resources: &'a Resources,
    pub frame: &'a Frame,
}

/// Lists the draws of a group. Each `add_` function returns the reasons if the game has to draw the
/// unit.
pub(super) struct Culler<'a> {
    pub context: &'a CullContext<'a>,
    pub members: &'a GroupMembers,
    pub transforms: &'a GroupTransforms,
    pub skins: &'a Skins,
    pub lists: &'a mut DrawLists,
}

impl Culler<'_> {
    /// Adds the draws of what is shown of a unit, or leaves the whole unit to the game. Then its entry
    /// in `partly_visible` may stay, because nobody asks for a unit without draws.
    pub fn cull_unit(&mut self, shown: &[ShownNode]) {
        let (draw_count, matrix_count) = (self.lists.draws.len(), self.lists.skin_matrices.len());
        let mut reasons = FallbackReasons::empty();
        for node in shown {
            reasons |= if node.reasons.is_empty() {
                self.add_node(node.entry).err().unwrap_or_default()
            } else {
                node.reasons
            };
        }
        if !reasons.is_empty() {
            self.lists.draws.truncate(draw_count);
            self.lists.skin_matrices.truncate(matrix_count);
            let unit_entry = self.members[shown[0].entry].unit_entry;
            let node = self.members[unit_entry].id;
            self.lists.fallbacks.push(Fallback { node, reasons });
        }
    }

    fn add_node(&mut self, entry: usize) -> Result<(), FallbackReasons> {
        let node = &self.context.tree[self.members[entry].id];
        match (node.kind, &node.mesh) {
            (NodeKind::ParticleSystem, _) => self.add_particle_system(entry),
            (NodeKind::QuadParticleSystem, Some(mesh)) => self.add_quad_system(entry, mesh),
            (_, Some(mesh)) => {
                let world_bound = self.transforms.world_bounds[entry];
                self.add_mesh(entry, mesh, world_bound, |culler| {
                    culler.oriented_world_transform(entry)
                })
            }
            (_, None) => Ok(()),
        }
    }

    /// Adds the draw of a mesh if its world bound is in our view and its scale is not 0. Calls
    /// `world_transform` only for a mesh in view.
    ///
    /// The unit counts as partly visible if the engine leaves out this mesh, unless the mesh is the
    /// whole unit and we leave it out too.
    pub(super) fn add_mesh(
        &mut self,
        entry: usize,
        mesh: &Mesh,
        world_bound: BoundingSphere,
        world_transform: impl FnOnce(&Self) -> Transform,
    ) -> Result<(), FallbackReasons> {
        let member = &self.members[entry];
        let (mesh_id, unit) = (member.id, self.members[member.unit_entry].id);
        let frame = self.context.frame;
        let world = frame
            .is_in_our_view(world_bound)
            .then(|| world_transform(self));
        let Some(world) = world.filter(|world| world.scale != 0.) else {
            if member.unit_entry != entry {
                self.lists.partly_visible.insert(unit);
            }
            return Ok(());
        };
        if !frame.is_in_engine_view(world_bound) {
            self.lists.partly_visible.insert(unit);
        }
        let skin = self.skins.find(entry);
        let id = DrawId::of_mesh(unit, mesh_id);
        let draw = self.new_draw(id, mesh_id, mesh, world, world_bound, skin)?;
        self.lists.draws.push(draw);
        Ok(())
    }

    /// Returns the draw of a mesh and lists the matrices of its bones, or returns the reasons why the
    /// game has to draw it.
    pub(super) fn new_draw(
        &mut self,
        id: DrawId,
        mesh_id: NodeId,
        mesh: &Mesh,
        world: Transform,
        world_bound: BoundingSphere,
        skin: Option<&GroupSkin>,
    ) -> Result<Draw, FallbackReasons> {
        let state = mesh.drawable_state(world_bound, skin.is_some(), self.context.resources)?;
        if !world.is_finite() || !world_bound.is_finite() {
            return Err(FallbackReasons::NON_FINITE_TRANSFORM);
        }
        let world_transforms = &self.transforms.world_transforms;
        let matrix_range = match skin {
            Some(skin) => skin.append_matrices(world_transforms, &mut self.lists.skin_matrices)?,
            None => Range::default(),
        };
        let frame = self.context.frame;
        let [forward, ..] = frame.camera.axes();
        Ok(Draw {
            mesh: mesh_id,
            id,
            is_particle: false,
            pipeline_state_slot: state.slot(),
            world,
            center: world_bound.center,
            time: frame.time as f32,
            matrix_range,
            inputs: mesh.inputs,
            depth: state.sort_depth(forward.dot(world_bound.center), world_bound.radius),
        })
    }

    /// Returns the world transform that a node has once the billboards from the top of its unit down to
    /// it have turned to the camera. Bounds stay as they were before the turn, because the engine culls
    /// and sorts by those too.
    fn oriented_world_transform(&self, entry: usize) -> Transform {
        let member = &self.members[entry];
        let node = &self.context.tree[member.id];
        let world = match member.parent_entry {
            Some(parent) if member.unit_entry != entry => {
                let local = &self.transforms.local_transforms[entry];
                self.oriented_world_transform(parent).compose(local)
            }
            _ => self.transforms.world_transforms[entry],
        };
        node.billboard.map_or(world, |mode| {
            self.context.frame.camera.orient_billboard(mode, &world)
        })
    }
}
