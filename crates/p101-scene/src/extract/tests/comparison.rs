use super::*;
use crate::{extract::test_engine::SceneNodes, world_split::DrawId};
use glam::Mat4;
use p101_engine::abi::{CameraFrustum, mesh::EffectLink};
use p101_mirror::plan::{FramePlan, PlannedDraw};
use std::collections::HashSet;

/// How a plan differs from what the game draws.
#[derive(Debug, PartialEq)]
pub enum Mismatch {
    /// A mesh is not planned yet, is still planned although the game has to draw its group, or cannot be
    /// compared yet.
    Waiting,
    /// The newest plan is not that of the last frame.
    OldPlan,
    DuplicateDraw(DrawId),
    OurMeshMissing(Option<DrawId>),
    /// The plan has a mesh that only the game can draw.
    UnsupportedMesh(DrawId),
    /// The plan has meshes that the game does not show.
    UnexpectedDraws(Vec<DrawId>),
    /// The extractor takes the game's draw of a mesh for another one of ours.
    WrongDrawId {
        found: DrawId,
        expected: DrawId,
    },
    Vertices(DrawId),
    Indices(DrawId),
    Texture(DrawId),
    /// The blending, the alpha test or the writing of depth differs.
    RenderState(DrawId),
    Rank(DrawId),
    World(DrawId),
    Bones(DrawId),
    Registers(DrawId),
}

/// Returns the shader constants of a planned draw, with NaN in the registers between them.
fn planned_registers(draw: &PlannedDraw<'_>) -> Vec<f32> {
    let mut registers = vec![];
    for constant in &draw.pipeline_state().vertex_shader.constants {
        let values = draw.constant_values(constant);
        let start = constant.registers.start as usize;
        let end = start + values.len();
        registers.resize(end.max(registers.len()), [f32::NAN; 4]);
        registers[start..end].copy_from_slice(&values);
    }
    registers.concat()
}

impl Fixture {
    /// Computes the registers in the order in which `test_engine/shaders.rs` declares them, for at most
    /// one light of each kind.
    fn game_registers(&self, mesh: &TestMesh) -> Vec<f32> {
        let (game, engine) = (self.game, self.game.engine);
        let properties = mesh.properties.get();
        let (material, fog) = (properties.material.get(), properties.fog.get());
        let [red, green, blue] = material.diffuse;
        let camera = game.camera.get();
        let [x, y, z] = engine.node.world.get(camera.cast()).translation;
        let CameraFrustum { near, far, .. } = engine.camera.frustum.get(camera);
        let fog_span = fog.depth * (far - near);
        let black = [0., 0., 0., 1.];
        let mut registers = vec![
            [red, green, blue, material.alpha],
            black,
            black,
            [1., 0., 0., 1.],
            black,
            black,
            [1., 0., 0., 0.],
            [x, y, z, 1.],
            [far - fog_span, far, 0., 0.],
            black,
        ];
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
        if let Some(inputs) = mesh.file_inputs {
            let [u, v] = mesh.texture_transform.get().current_rows();
            registers.extend([u, v].map(|row| [row[0], row[1], 0., row[2]]));
            let opacity = engine.extra_data.float.get(inputs.opacity);
            let values = [inputs.time.get(), TestGame::WARP, opacity];
            registers.extend(values.map(|value| [value; 4]));
        }
        registers.concat()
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
        let palette = self.game.written_bytes(mesh.palette);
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

    /// Compares a planned draw with that of the game, which has this world matrix and these bones.
    fn compare_draw(
        &self,
        mesh: &TestMesh,
        world: Mat4,
        bones: &[f32],
        id: DrawId,
        draw: &PlannedDraw<'_>,
    ) -> Result<(), Mismatch> {
        const DEPTH_PER_RANK: f32 = 1e6;
        let are_near = |game: &[f32], plan: &[f32]| {
            let mut pairs = game.iter().zip(plan);
            let is_near =
                |(a, b): (&f32, &f32)| a == b || (a - b).abs() < 1e-3 * (1. + a.abs().min(b.abs()));
            game.len() == plan.len() && pairs.all(is_near)
        };
        let (game, geometry, state) = (self.game, draw.geometry(), draw.pipeline_state());
        let texture = TestGame::device_texture(mesh.texture());
        let properties = mesh.properties.get();
        let (alpha, depth) = (properties.alpha.get(), properties.depth.get());
        let is_set = |flags: u16, bit: u32| flags >> bit & 1 != 0;
        let reference = is_set(alpha.flags, 9).then_some(alpha.reference);
        let render_state = (is_set(alpha.flags, 0), reference, is_set(depth.flags, 1));
        let planned = &state.render_state;
        let planned_reference = planned.alpha_test.map(|test| test.reference);
        let planned_state = (
            planned.alpha_blend.is_enabled,
            planned_reference,
            planned.is_depth_written,
        );
        let planned_rank = draw
            .depth
            .map(|depth| (depth / DEPTH_PER_RANK).round() as i8);
        let planned_world = draw.world.matrix().to_cols_array();
        let planned_bones = draw.submeshes().flat_map(|(_, bones)| bones);
        let planned_bones: Vec<_> = planned_bones.flatten().flatten().copied().collect();
        let has_vertices = game.written_bytes(mesh.vertices) == geometry.streams[0].buffer.bytes;
        let planned_indices = geometry.indices.as_ref().unwrap();
        let has_indices = game.written_bytes(mesh.indices) == planned_indices.bytes;
        let has_registers = are_near(&self.game_registers(mesh), &planned_registers(draw));
        let checks = [
            (has_vertices, Mismatch::Vertices(id)),
            (has_indices, Mismatch::Indices(id)),
            (texture == state.textures[0].texture, Mismatch::Texture(id)),
            (render_state == planned_state, Mismatch::RenderState(id)),
            (game.rank(mesh) == planned_rank, Mismatch::Rank(id)),
            (
                are_near(&world.to_cols_array(), &planned_world),
                Mismatch::World(id),
            ),
            (are_near(bones, &planned_bones), Mismatch::Bones(id)),
            (has_registers, Mismatch::Registers(id)),
        ];
        let failed = checks.into_iter().find(|(is_equal, _)| !is_equal);
        failed.map_or(Ok(()), |(_, mismatch)| Err(mismatch))
    }

    pub fn planned_draws(&self) -> impl Iterator<Item = (DrawId, PlannedDraw<'_>)> {
        let draws = self.plan.iter().flat_map(FramePlan::draws);
        draws.map(|draw| {
            let (unit, member) = (draw.id.unit.into(), draw.id.member);
            (DrawId { unit, member }, draw)
        })
    }

    pub fn planned_draw(&self, mesh: &TestMesh) -> Option<PlannedDraw<'_>> {
        let id = self.id(mesh.node)?;
        let mut draws = self.planned_draws().map(|(_, draw)| draw);
        draws.find(|draw| NodeId::from(draw.mesh) == id)
    }

    pub fn is_planned(&self, mesh: &TestMesh) -> bool {
        self.planned_draw(mesh).is_some()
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

    /// Compares the plan of the last frame with what the game draws.
    pub fn compare_plan(&self) -> Result<(), Mismatch> {
        let last_frame = self.extractor.scene.units.last_frame();
        if self.plan.as_ref().map(|plan| plan.number) != Some(last_frame) {
            return Err(Mismatch::OldPlan);
        }
        let mut nodes = self.game.walk();
        let meshes = self.scene_meshes(&mut nodes);
        let game_groups = self.game_groups(&nodes);
        let mut planned = HashMap::new();
        for (id, draw) in self.planned_draws() {
            if planned.insert(id, draw).is_some() {
                return Err(Mismatch::DuplicateDraw(id));
            }
        }
        let mut is_waiting = false;
        for (mesh, unit, id) in meshes {
            let Some(node) = nodes.get(&mesh.node).filter(|node| node.is_shown) else {
                continue;
            };
            let draw = id.and_then(|id| planned.remove_entry(&id));
            let is_ours = self.is_ours(unit);
            if draw.is_none() && is_ours {
                return Err(Mismatch::OurMeshMissing(id));
            }
            let game_draw_id = self.extractor.scene.draw_id(mesh.node);
            if let Some((found, expected)) = game_draw_id.zip(id).filter(|(a, b)| a != b) {
                return Err(Mismatch::WrongDrawId { found, expected });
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
                    return Err(Mismatch::UnsupportedMesh(id));
                }
                (Some(_), None) | (None, Some(_)) => is_waiting = true,
                (None, None) => {}
            }
        }
        if !planned.is_empty() {
            return Err(Mismatch::UnexpectedDraws(planned.into_keys().collect()));
        }
        if is_waiting {
            return Err(Mismatch::Waiting);
        }
        Ok(())
    }

    /// Checks that each shown mesh and particle system is drawn once, by the game or by us, and that the
    /// game's subtrees are shown and in scene order.
    #[track_caller]
    pub fn check_split(&self, split: &WorldSplit) {
        let nodes = self.game.walk();
        let is_shown = |node: &*mut Node| nodes.get(node).is_some_and(|node| node.is_shown);
        let subtrees = &split.game_subtrees;
        assert!(subtrees.iter().all(is_shown), "the game draws hidden nodes");
        let position = |root| nodes.get_index_of(root);
        let are_in_order = subtrees.is_sorted_by(|a, b| position(a) < position(b));
        assert!(
            are_in_order,
            "the game draws a node twice or in another order"
        );
        let ours: HashSet<_> = split.ours.iter().collect();
        assert_eq!(ours.len(), split.ours.len(), "a unit is ours twice");
        let game_nodes = subtrees.iter().map(|root| self.game.subtree(*root));
        let game_nodes: Vec<_> = game_nodes.flatten().collect();
        let drawn_nodes = self.meshes.keys().chain(self.particle_systems.keys());
        for node in drawn_nodes.filter(|node| is_shown(node)) {
            let game_draws = game_nodes.iter().filter(|it| *it == node).count();
            let unit = self.id(nodes[node].group.unwrap_or(*node));
            let is_ours = unit.is_some_and(|unit| ours.contains(&unit));
            assert_eq!(
                game_draws + usize::from(is_ours),
                1,
                "the unit {unit:?} of {node:?} is drawn twice or not at all"
            );
        }
    }
}
