use super::{MeshIndex, MeshTracker, SentMesh, inputs::InputValues};
use crate::{
    extract::{
        context::ExtractContext, error::ExtractError, fallback::MeshFallback, scene::SceneTracker,
    },
    stream::{MeshDrawnByGame, StreamSender},
};
use p101_engine::abi::Node;
use thunderdome::Index;

impl MeshTracker {
    pub(super) fn add_mesh(
        &mut self,
        node: Index,
        context: &mut ExtractContext<'_>,
        scene: &mut SceneTracker,
    ) -> Result<(), ExtractError> {
        if !scene.tree.contains(node) {
            return Ok(());
        }
        let game_mesh = scene.tree.check_place(context.game, node)?;
        if let Err(reason) = self.send_mesh(node, game_mesh, None, context, scene) {
            self.retry_later(node, reason, scene);
        }
        Ok(())
    }

    pub(super) fn reread_mesh(
        &mut self,
        mesh: MeshIndex,
        context: &mut ExtractContext<'_>,
        scene: &mut SceneTracker,
    ) -> Result<(), ExtractError> {
        let node = self.sent[mesh.0].node;
        let game_mesh = scene.tree.check_place(context.game, node)?;
        if let Err(reason) = self.send_mesh(node, game_mesh, Some(mesh), context, scene) {
            context.stream.push(&MeshDrawnByGame { mesh: node.into() });
            self.remove(mesh, context.stream);
            scene.invalidate_units(node);
            self.retry_later(node, reason, scene);
        }
        Ok(())
    }

    fn retry_later(&mut self, node: Index, reason: MeshFallback, scene: &mut SceneTracker) {
        match reason {
            MeshFallback::NoActiveShader => scene.tree.wait_for_shader(node),
            _ => {
                let failed_read = match &reason {
                    MeshFallback::ReadFailed(cause) => cause.failed_read(),
                    _ => None,
                };
                if self.logged_fallbacks.insert(&reason, failed_read) {
                    tracing::info!("scene: {reason}");
                }
                self.fallbacks.push_back((node, reason));
            }
        }
    }

    fn send_mesh(
        &mut self,
        node: Index,
        game_mesh: *mut Node,
        old_mesh: Option<MeshIndex>,
        context: &mut ExtractContext<'_>,
        scene: &mut SceneTracker,
    ) -> Result<(), MeshFallback> {
        if old_mesh.is_none() && self.sent.len() == Self::MAX_SENT {
            return Err(MeshFallback::TooManyMeshes);
        }
        let state = self.reader.read(node, game_mesh, context, scene)?;
        let values = state.input_pointers.read(&mut self.lights, context)?;

        let stream = &mut *context.stream;
        let old = old_mesh.map(|mesh| self.sent[mesh.0].version);
        let reader = &self.reader;
        let version = reader.send_records(node.into(), &state, old, stream);
        if old.is_some_and(|old| old != version) {
            scene.invalidate_units(node);
        }

        let mesh = old_mesh.unwrap_or_else(|| {
            let sent = SentMesh::new(node, version, state.shader);
            MeshIndex(self.sent.insert(sent))
        });
        let sent = &mut self.sent[mesh.0];
        sent.is_outdated = false;
        sent.version = version;
        sent.shader = state.shader;
        sent.detector.copy_from(&self.reader.detector);
        sent.inputs.pointers = state.input_pointers;
        self.send_inputs(mesh, values, stream, scene);
        Ok(())
    }

    pub(super) fn send_inputs(
        &mut self,
        mesh: MeshIndex,
        values: InputValues,
        stream: &mut StreamSender,
        scene: &mut SceneTracker,
    ) {
        let sent = &mut self.sent[mesh.0];
        if sent.inputs.loses_texture_transform(&values) {
            scene.invalidate_units(sent.node);
        }
        let id = sent.node.into();
        let has_changed = sent.inputs.send(values, id, &mut self.lights, stream);
        let may_be_animated = has_changed || sent.inputs.is_animated();
        if !sent.is_in_animated && may_be_animated && sent.is_animated(&scene.tree) {
            self.add_animated(mesh);
        }
    }

    pub(super) fn mark_outdated(&mut self, mesh: MeshIndex) {
        let sent = &mut self.sent[mesh.0];
        sent.is_outdated = true;
        if !sent.is_in_animated {
            self.add_animated(mesh);
        }
    }

    fn add_animated(&mut self, mesh: MeshIndex) {
        if self.animated.len() == Self::MAX_SENT {
            let sent = &self.sent;
            self.animated.retain(|(mesh, _)| sent.contains(mesh.0));
        }
        let sent = &mut self.sent[mesh.0];
        sent.is_in_animated = true;
        self.animated.push((mesh, sent));
    }

    pub(super) fn remove_animated(&mut self, position: usize) {
        let (mesh, _) = self.animated.swap_remove(position);
        if let Some(sent) = self.sent.get_mut(mesh.0) {
            sent.is_in_animated = false;
        }
    }

    /// Does not tell the mirror that the mesh is gone.
    pub(super) fn remove(&mut self, mesh: MeshIndex, stream: &mut StreamSender) {
        let mut sent = self.sent.remove(mesh.0).expect("the mesh was sent");
        sent.inputs.release_lights(&mut self.lights, stream);
    }
}
