use super::*;
use crate::world_split::DrawId;
use p101_engine::abi::CameraFrustum;
use p101_mirror::plan::{FramePlan, PlannedDraw};
use std::{collections::HashSet, fmt::Debug};

#[derive(Debug)]
pub enum Mismatch {
    /// A mesh is not planned yet, is still planned although the game has to draw its group, or cannot be
    /// compared yet.
    Waiting,
    Wrong(String),
}

fn wrong<T>(what: &str, which: impl Debug) -> Result<T, Mismatch> {
    Err(Mismatch::Wrong(format!("{what}: {which:?}")))
}

fn are_near(game: &[f32], plan: &[f32]) -> bool {
    let is_near = |(a, b): (&f32, &f32)| (a - b).abs() < 1e-3 * (1. + a.abs().min(b.abs()));
    game.len() == plan.len() && game.iter().zip(plan).all(is_near)
}

impl Fixture {
    /// Computes the registers of the vertex shader, for at most one light of each kind.
    fn game_registers(&self, mesh: &TestMesh) -> [[f32; 4]; 15] {
        let (game, engine) = (self.game, self.game.engine);
        let properties = mesh.properties.get();
        let material = properties.material.get();
        let CameraFrustum { near, far, .. } = engine.camera.frustum.get(game.camera);
        let fog_span = properties.fog.get().depth * (far - near);
        let extend = |[x, y, z]: [f32; 3], w| [x, y, z, w];
        let mut registers = [[0., 0., 0., 1.]; 15];
        registers[0] = extend(material.diffuse, material.alpha);
        registers[3] = [1., 0., 0., 1.];
        registers[6] = [1., 0., 0., 0.];
        registers[7] = extend(engine.node.world.get(game.camera.cast()).translation, 1.);
        registers[8] = [far - fog_span, far, 0., 0.];
        let mut link = mesh.draw_state.get().effects.get().lights;
        while !link.is_null() {
            let EffectLink { next, light, .. } = link.get();
            link = next;
            let vector = engine.shading.light_attenuation_or_direction.get(light);
            let light = light.get();
            let dimmed = |color: [f32; 3]| color.map(|part| part * light.dimmer);
            let (diffuse, specular) = (dimmed(light.diffuse), dimmed(light.specular));
            let values = match light.kind {
                _ if light.is_on == 0 => vec![],
                TestGame::AMBIENT_LIGHT => vec![(1, dimmed(light.ambient))],
                TestGame::DIRECTIONAL_LIGHT => vec![(2, diffuse), (3, vector), (9, specular)],
                _ => vec![(4, diffuse), (5, light.position), (6, vector)],
            };
            for (register, value) in values {
                registers[register][..3].copy_from_slice(&value);
            }
        }
        let [u, v] = mesh.map.get().transform.get().current_rows();
        registers[10] = [u[0], u[1], 0., u[2]];
        registers[11] = [v[0], v[1], 0., v[2]];
        registers[12] = [mesh.time.get(); 4];
        registers[13] = [TestGame::WARP; 4];
        registers[14] = [engine.extra_data.float.get(mesh.opacity); 4];
        registers
    }

    /// Computes three rows for each bone of the palette. Returns `None` if a bone is not in the scene.
    fn game_bones(&self, mesh: &TestMesh, nodes: &SceneNodes) -> Option<Vec<f32>> {
        if mesh.modifier.is_null() {
            return Some(vec![]);
        }
        let matrix = |values: *mut [f32; 13]| TestGame::matrix(&values.cast::<Transform>().get());
        let mut modifier = mesh.modifier.get();
        let root = nodes.get(&modifier.root_parent)?.world;
        let to_root = matrix(&raw mut modifier.root_parent_to_skin) * root.inverse();
        let to_mesh = nodes[&mesh.node].world * to_root;
        let palette = self.game.written_bytes.borrow()[&mesh.palette].clone();
        let mut rows = vec![];
        for bone in palette.as_chunks().0 {
            let bone = u16::from_le_bytes(*bone).into();
            let node = modifier.bones.wrapping_add(bone).get();
            let to_bone = matrix(modifier.skin_to_bone.wrapping_add(bone));
            let bone = to_mesh * nodes.get(&node)?.world * to_bone;
            rows.extend_from_slice(&bone.transpose().to_cols_array()[..12]);
        }
        Some(rows)
    }

    fn compare_draw(
        &self,
        mesh: &TestMesh,
        world: Mat4,
        bones: &[f32],
        id: DrawId,
        draw: &PlannedDraw<'_>,
    ) -> Result<(), Mismatch> {
        const DEPTH_PER_RANK: f32 = 1e6;
        let (geometry, state) = (draw.geometry(), draw.pipeline_state());
        let planned = &state.render_state;
        let written_bytes = self.game.written_bytes.borrow();
        let has_vertices = written_bytes[&mesh.vertices] == geometry.streams[0].buffer.bytes;
        let indices = geometry.indices.as_ref().unwrap();
        let texture = mesh.map.get().texture.get().data.get().device_texture;
        let properties = mesh.properties.get();
        let is_blended = properties.alpha.get().flags & 1 != 0;
        let is_depth_written = properties.depth.get().flags >> 1 & 1 != 0;
        let depth = draw.depth.map(|depth| depth / DEPTH_PER_RANK);
        let planned_world = draw.world.matrix().to_cols_array();
        let planned_bones = draw.submeshes().flat_map(|(_, bones)| bones);
        let planned_bones: Vec<_> = planned_bones.flatten().flatten().copied().collect();
        let registers = self.game_registers(mesh);
        let mut constants = state.vertex_shader.constants.iter();
        let has_registers = constants.all(|constant| {
            let values = draw.constant_values(constant);
            let expected = &registers[constant.registers.start as usize..][..values.len()];
            are_near(expected.as_flattened(), values.as_flattened())
        });
        let checks = [
            ("vertices", has_vertices),
            ("indices", written_bytes[&mesh.indices] == indices.bytes),
            (
                "texture",
                texture.addr() as u64 == state.textures[0].texture,
            ),
            ("blending", is_blended == planned.alpha_blend.is_enabled),
            ("depth writes", is_depth_written == planned.is_depth_written),
            (
                "rank",
                self.game.rank(mesh) == depth.map(|it| it.round() as i8),
            ),
            ("world", are_near(&world.to_cols_array(), &planned_world)),
            ("bones", are_near(bones, &planned_bones)),
            ("registers", has_registers),
        ];
        match checks.into_iter().find(|(_, is_equal)| !is_equal) {
            Some((what, _)) => wrong(what, id),
            None => Ok(()),
        }
    }

    pub fn planned_draws(&self) -> impl Iterator<Item = (DrawId, PlannedDraw<'_>)> {
        let draws = self.plan.iter().flat_map(FramePlan::draws);
        draws.map(|draw| {
            let (unit, member) = (to_node_id(draw.id.unit), draw.id.member);
            (DrawId { unit, member }, draw)
        })
    }

    /// Returns each mesh of the scene and of the particles with its unit and the id of its draw. Adds
    /// the nodes of the particles to the others.
    fn scene_meshes(&self, nodes: &mut SceneNodes) -> Vec<(TestMesh, *mut Node, Option<DrawId>)> {
        let mut meshes = vec![];
        for (address, mesh) in &self.meshes {
            if let Some(node) = nodes.get(address) {
                let unit = node.group.unwrap_or(*address);
                let ids = self.id(*address).zip(self.id(unit));
                let id = ids.map(|(mesh, unit)| DrawId::of_mesh(unit, mesh));
                meshes.push((*mesh, unit, id));
            }
        }
        for (system, particles) in &self.particle_systems {
            if let Some(node) = nodes.get(system).copied() {
                let tree_parent = particles.arrays.tree_parent;
                self.game.walk_subtree(tree_parent, node, nodes);
                for (index, copy) in particles.particles.iter().enumerate() {
                    let master = particles.masters[copy.master_index].mesh.node;
                    let ids = self.id(*system).zip(self.id(master));
                    let id = ids.map(|(system, mesh)| DrawId::of_particle(system, index, mesh));
                    meshes.push((copy.mesh, *system, id));
                }
            }
        }
        meshes
    }

    /// Returns the groups that the game has to draw as a whole, because they show a skinned mesh or
    /// something else that only the game can draw.
    fn game_groups(&self, nodes: &SceneNodes) -> HashSet<*mut Node> {
        let groups = nodes.iter().filter_map(|(address, node)| {
            let mesh = self.meshes.get(address);
            let is_skinned = mesh.is_some_and(|mesh| !mesh.modifier.is_null());
            let needs_game = node.is_shown && (is_skinned || !node.is_supported);
            node.group.filter(|_| needs_game)
        });
        groups.collect()
    }

    pub fn compare_plan(&self) -> Result<(), Mismatch> {
        let last_frame = self.extractor.scene.units.last_frame();
        if self.plan.as_ref().map(|plan| plan.number) != Some(last_frame) {
            return wrong("no plan of the frame", last_frame);
        }
        let mut nodes = self.game.walk();
        let meshes = self.scene_meshes(&mut nodes);
        let game_groups = self.game_groups(&nodes);
        let mut planned: HashMap<_, _> = self.planned_draws().collect();
        if planned.len() != self.planned_draws().count() {
            return wrong("planned twice, one of", planned.keys());
        }
        let mut is_waiting = false;
        for (mesh, unit, id) in meshes {
            let Some(node) = nodes.get(&mesh.node).filter(|node| node.is_shown) else {
                continue;
            };
            let draw = id.and_then(|id| planned.remove_entry(&id));
            let is_ours = self.is_ours(unit);
            if draw.is_none() && is_ours {
                return wrong("our mesh is missing", id);
            }
            let game_draw_id = self.extractor.scene.draw_id(mesh.node);
            if game_draw_id.is_some() && id.is_some() && game_draw_id != id {
                return wrong("the game's draw counts for another mesh", id);
            }
            is_waiting |= draw.is_some() && !is_ours && game_draw_id.is_none();
            let is_in_game_group = node.group.is_some_and(|it| game_groups.contains(&it));
            let can_be_ours = node.is_supported && !is_in_game_group;
            let bones = self.game_bones(&mesh, &nodes).filter(|_| can_be_ours);
            match (bones, draw) {
                (Some(bones), Some((id, draw))) => {
                    self.compare_draw(&mesh, node.world, &bones, id, &draw)?;
                }
                (None, Some((id, _))) if is_ours || node.group.is_none() => {
                    return wrong("only the game can draw it", id);
                }
                (Some(_), None) | (None, Some(_)) => is_waiting = true,
                (None, None) => {}
            }
        }
        if !planned.is_empty() {
            return wrong("the game does not show it", planned.keys());
        }
        if is_waiting {
            return Err(Mismatch::Waiting);
        }
        Ok(())
    }

    /// Checks that each shown mesh and particle system is drawn once, by the game or by us, and that the
    /// game's subtrees are in scene order.
    pub fn check_split(&self, split: &WorldSplit) {
        let nodes = self.game.walk();
        let is_shown = |node: &*mut Node| nodes.get(node).is_some_and(|node| node.is_shown);
        let subtrees = &split.game_subtrees;
        assert!(subtrees.iter().all(is_shown), "the game draws hidden nodes");
        assert!(subtrees.is_sorted_by_key(|root| nodes.get_index_of(root)));
        let ours: HashSet<_> = split.ours.iter().collect();
        assert_eq!(ours.len(), split.ours.len(), "a unit is ours twice");
        let game_nodes = subtrees.iter().flat_map(|root| self.game.subtree(*root));
        let game_nodes: Vec<_> = game_nodes.collect();
        let drawn_nodes = self.meshes.keys().chain(self.particle_systems.keys());
        for node in drawn_nodes.filter(|node| is_shown(node)) {
            let game_draws = game_nodes.iter().filter(|it| *it == node).count();
            let unit = self.id(nodes[node].group.unwrap_or(*node));
            let is_ours = unit.is_some_and(|unit| ours.contains(&unit));
            assert_eq!(game_draws + usize::from(is_ours), 1, "draws of {unit:?}");
        }
    }
}
