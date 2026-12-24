use crate::test_scene::{TestScene, translated, translated_x};
use hashbrown::HashSet;
use p101_mirror::{
    Mirror,
    plan::{Draw, Fallback, FramePlan, Geometry, PipelineState, SkinMatrix},
};
use p101_scene::stream::*;
use std::sync::Arc;
use thunderdome::{Arena, Index};

/// A draw without its places in the plan, and what lies there.
#[derive(Debug, PartialEq)]
struct DrawContents {
    draw: Draw,
    geometry: Geometry,
    state: Arc<PipelineState>,
    bones: Vec<SkinMatrix>,
}

fn plan_contents(plan: &FramePlan) -> (Vec<DrawContents>, &[Fallback], &HashSet<NodeId>) {
    let draws = plan.draws().map(|draw| DrawContents {
        draw: Draw {
            pipeline_state_slot: 0,
            matrix_range: Default::default(),
            ..*draw
        },
        geometry: Geometry {
            version: 0,
            ..draw.geometry().clone()
        },
        state: draw.pipeline_state().clone(),
        bones: draw.skin_matrices().to_vec(),
    });
    (
        draws.collect(),
        &plan.lists.fallbacks,
        &plan.lists.partly_visible,
    )
}

struct ModelNode {
    kind: NodeKind,
    /// With the slot among its children. `None` for the world.
    parent: Option<(Index, u16)>,
    is_attached: bool,
    local: Transform,
    /// Some may be destroyed.
    bones: Vec<NodeId>,
    sort_key: Option<SortKey>,
    is_hidden: bool,
}

/// A mutable scene that can be replayed as a fresh snapshot.
struct SceneModel {
    rng: fastrand::Rng,
    nodes: Arena<ModelNode>,
    world: Index,
    areas: Vec<Index>,
    child_count: u16,
}

impl SceneModel {
    fn new(seed: u64) -> Self {
        let mut nodes = Arena::new();
        let world = nodes.insert(ModelNode::new(NodeKind::Node, translated_x(0.)));
        let mut model = Self {
            rng: fastrand::Rng::with_seed(seed),
            nodes,
            world,
            areas: vec![],
            child_count: 0,
        };
        for _ in 0..3 {
            let area = model.add(NodeKind::Node, world);
            model.nodes[area].local = translated_x(30.);
            model.areas.push(area);
        }
        for _ in 0..120 {
            let area = model.random_area();
            model.add_object(area);
        }
        model
    }

    fn random_area(&mut self) -> Index {
        self.rng.choice(self.areas.iter().copied()).unwrap()
    }

    fn random_node(&mut self) -> Index {
        if self.rng.u8(..3) == 0 {
            return self.random_area();
        }
        let nodes = self.nodes.iter().map(|(node, _)| node);
        let nodes: Vec<_> = nodes.filter(|&node| node != self.world).collect();
        self.rng.choice(nodes).unwrap()
    }

    fn random_mesh(&mut self) -> Index {
        let nodes = self.nodes.iter();
        let meshes = nodes.filter(|(_, node)| node.kind == NodeKind::Mesh);
        let meshes: Vec<_> = meshes.map(|(mesh, _)| mesh).collect();
        self.rng.choice(meshes).unwrap()
    }

    /// Adds a node at a random place among the children of its parent. The factor is odd, so each child
    /// gets a slot of its own.
    fn add(&mut self, kind: NodeKind, parent: Index) -> Index {
        let [x, y, z] = std::array::from_fn(|_| self.rng.f32() * 4. - 2.);
        let (s, c) = x.sin_cos();
        let local = Transform {
            rotation: [[c, -s, 0.], [s, c, 0.], [0., 0., 1.]],
            translation: [x, y, z],
            scale: 1.1,
        };
        self.child_count += 1;
        self.nodes.insert(ModelNode {
            parent: Some((parent, self.child_count.wrapping_mul(40503))),
            sort_key: self.rng.bool().then_some(TestScene::CENTER),
            ..ModelNode::new(kind, local)
        })
    }

    /// Adds a unit of three meshes, or a skeleton with a skin, a mesh and a node for the game.
    /// Returns its top node first.
    fn add_object(&mut self, parent: Index) -> Vec<Index> {
        let is_unit = self.rng.u8(..4) == 0;
        let (top, kinds) = if is_unit {
            (NodeKind::SortAdjustNode, [NodeKind::Mesh; 3])
        } else {
            let kinds = [NodeKind::Mesh, NodeKind::Mesh, NodeKind::Unsupported];
            (NodeKind::Node, kinds)
        };
        let mut skeleton = vec![self.add(top, parent)];
        for _ in 0..self.rng.usize(3..23) {
            let parent = *self.rng.choice(&skeleton).unwrap();
            skeleton.push(self.add(NodeKind::Node, parent));
        }
        let mut object = skeleton.clone();
        for kind in kinds {
            let parent = *self.rng.choice(&skeleton).unwrap();
            object.push(self.add(kind, parent));
        }
        if !is_unit {
            let skin = object[skeleton.len()];
            self.nodes[skin].bones = skeleton.into_iter().map(NodeId::from).collect();
        }
        object
    }

    fn destroy(&mut self, node: Index, scene: &mut TestScene) {
        let children = self.nodes.iter().filter(|(_, child)| {
            let parent = child.parent;
            parent.is_some_and(|(parent, _)| parent == node)
        });
        for child in children.map(|(child, _)| child).collect::<Vec<_>>() {
            self.destroy(child, scene);
        }
        self.nodes.remove(node);
        scene.send(NodeDestroyed { node: node.into() });
    }

    fn snapshot(&self) -> TestScene {
        let mut scene = TestScene::empty(1);
        scene.world = self.world.into();
        (scene.frustum.left, scene.frustum.right) = (-0.1, 0.1);
        let nodes: Vec<_> = self.nodes.iter().map(|(node, _)| node).collect();
        self.send_nodes(&mut scene, &nodes);
        scene
    }

    fn send_nodes(&self, scene: &mut TestScene, nodes: &[Index]) {
        for &index in nodes {
            let (id, node) = (index.into(), &self.nodes[index]);
            scene.send(NodeCreated {
                node: id,
                kind: node.kind,
            });
            scene.set_local_transform(id, node.local);
            scene.set_hidden(id, node.is_hidden);
        }
        for &index in nodes {
            let (id, node) = (index.into(), &self.nodes[index]);
            if let Some((parent, slot)) = node.parent.filter(|_| node.is_attached) {
                scene.attach(id, parent.into(), slot);
            }
            if node.kind == NodeKind::Mesh {
                node.send_geometry(id, scene);
                node.send_state(id, scene);
            }
        }
    }

    fn random_edit(&mut self, scene: &mut TestScene) {
        let (index, edit) = (self.random_node(), self.rng.u8(..6));
        let (id, is_area) = (index.into(), self.areas.contains(&index));
        match edit {
            0 if self.rng.bool() => {
                let area = self.random_area();
                let object = self.add_object(area);
                self.nodes[object[0]].is_attached = false;
                self.send_nodes(scene, &object);
            }
            0 => {
                let object = self.add_object(index);
                self.send_nodes(scene, &object);
            }
            1 if !is_area => self.destroy(index, scene),
            2 => {
                let node = &mut self.nodes[index];
                node.is_hidden = !node.is_hidden;
                scene.set_hidden(id, node.is_hidden);
            }
            3 => {
                let mesh = self.random_mesh();
                if self.rng.bool() {
                    let other = self.random_mesh();
                    self.nodes[mesh].bones = self.nodes[other].bones.clone();
                    self.nodes[mesh].send_geometry(mesh.into(), scene);
                }
                self.nodes[mesh].sort_key = Some(SortKey {
                    rank: self.rng.i8(..),
                    ..TestScene::CENTER
                });
                self.nodes[mesh].send_state(mesh.into(), scene);
            }
            4 => {
                let mut nodes = self.nodes.iter_mut();
                if let Some((top, node)) = nodes.find(|(_, node)| !node.is_attached) {
                    node.is_attached = true;
                    let (parent, slot) = node.parent.unwrap();
                    scene.attach(top.into(), parent.into(), slot);
                }
            }
            _ => {
                let x = if is_area { 30. } else { 0. };
                let local = translated([x + self.rng.f32(), 0., 1.]);
                self.nodes[index].local = local;
                scene.set_local_transform(id, local);
            }
        }
    }
}

impl ModelNode {
    fn new(kind: NodeKind, local: Transform) -> Self {
        Self {
            kind,
            parent: None,
            is_attached: true,
            local,
            bones: vec![],
            sort_key: None,
            is_hidden: false,
        }
    }

    fn send_geometry(&self, mesh: NodeId, scene: &mut TestScene) {
        let Some(&node) = self.bones.first() else {
            return scene.send(TestScene::point_mesh(mesh, 1.));
        };
        let root = SkinRoot {
            node,
            ..scene.skin_root()
        };
        let bones: Vec<_> = self.bones.iter().map(|&bone| (bone, Some(1.))).collect();
        scene.send_skin(mesh, root, &bones);
    }

    fn send_state(&self, mesh: NodeId, scene: &mut TestScene) {
        scene.send_state(mesh, |state| {
            state.render_state.sort_key = self.sort_key;
            if !self.bones.is_empty() {
                state.vertex_shader = TestScene::skinned_shader();
            }
        });
    }
}

#[test]
fn random_edits_match_new_snapshot() {
    for seed in [1, 101] {
        let mut model = SceneModel::new(seed);
        let mut edited = model.snapshot();
        let mut mirrors = [1, 3, 8].map(Mirror::new);
        let (mut draw_count, mut partly_visible_count) = (0, 0);
        for number in 1..=40 {
            for _ in 0..model.rng.usize(..8) {
                model.random_edit(&mut edited);
            }
            let mut snapshot = model.snapshot();
            snapshot.frame_count = edited.frame_count;
            let (records, expected) = (edited.finish_frame(), snapshot.plan());
            let expected = plan_contents(&expected);
            draw_count += expected.0.len();
            partly_visible_count += expected.2.len();
            for mirror in &mut mirrors {
                mirror.receive_blobs(edited.blobs_of(&records));
                mirror.receive(&records);
                let plan = mirror.advance().unwrap().unwrap();
                assert_eq!(
                    plan_contents(&plan),
                    expected,
                    "seed {seed}, frame {number}"
                );
            }
        }
        assert!(draw_count > 2_000, "{draw_count}");
        assert!(partly_visible_count > 200, "{partly_visible_count}");
    }
}
