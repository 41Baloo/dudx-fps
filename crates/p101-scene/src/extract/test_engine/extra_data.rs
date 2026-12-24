use super::{FieldAccess, StructAccess, TestGame, TestMesh};
use p101_engine::{
    FieldOffset,
    abi::{ExtraData, Node},
};

impl TestGame {
    pub(super) const SORT_KEY_NAME: &str = "A";

    pub fn extra_data<T>(
        &self,
        name: &str,
        field: &FieldOffset<ExtraData, T>,
        value: T,
    ) -> *mut ExtraData {
        let extra = Self::allocate(0, 0x20);
        self.engine.extra_data.name.set(extra, self.intern(name));
        field.set(extra, value);
        extra
    }

    pub fn set_extra_data(&self, node: *mut Node, extra_data: &[*mut ExtraData]) {
        let layout = &self.engine.node;
        layout.extra_data.set(node, Self::leak_array(extra_data));
        layout.extra_count.set(node, extra_data.len() as u16);
    }

    /// Returns whether the game sorts the mesh, as it does with every blended one.
    fn is_sorted(mesh: &TestMesh) -> bool {
        let properties = mesh.properties.get();
        properties.alpha.get().flags & 1 != 0 || properties.material.get().alpha < 1.
    }

    /// Gives a sorted mesh its rank as the game does before it first draws the mesh, and lowers the
    /// rank of one that has become see-through.
    pub fn assign_rank(&self, mesh: &TestMesh) {
        let layout = &self.engine.extra_data;
        let (name, sort_key) = (&layout.name, &layout.integer);
        if Self::is_sorted(mesh) && self.rank(mesh).is_none() {
            let depth_write = mesh.properties.get().depth.get().flags >> 1 & 1;
            name.set(mesh.sort_key, self.intern(Self::SORT_KEY_NAME));
            sort_key.set(mesh.sort_key, u32::from(depth_write) << 24);
        }
        if self.rank(mesh) == Some(0) {
            sort_key.set(mesh.sort_key, sort_key.get(mesh.sort_key) & 0xff_ffff);
        }
    }

    /// Removes the rank, as the game does when it writes new sort settings to the mesh.
    pub fn remove_rank(&self, mesh: &TestMesh) {
        let name = &self.engine.extra_data.name;
        name.set(mesh.sort_key, self.intern("Other"));
    }

    /// Returns the rank with which the game draws the mesh, if it sorts it and has given it one.
    pub fn rank(&self, mesh: &TestMesh) -> Option<i8> {
        let layout = &self.engine.extra_data;
        let is_see_through = mesh.properties.get().material.get().alpha < 1.;
        let rank = (layout.integer.get(mesh.sort_key) >> 24) as i8;
        let has_rank = layout.name.get(mesh.sort_key) == self.intern(Self::SORT_KEY_NAME);
        (has_rank && Self::is_sorted(mesh)).then_some(match rank {
            1 if is_see_through => 0,
            rank => rank,
        })
    }
}
