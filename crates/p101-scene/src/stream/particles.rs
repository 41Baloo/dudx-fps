use super::record::values;

values! {
    /// A particle that repeats a master, one of the children of its system.
    pub struct Particle {
        /// Slot of the master.
        pub child_slot: u16,
        pub position: [f32; 3],
        /// Replaces the scale of the master.
        pub scale: f32,
        /// Radians about `axis`, clockwise when it points at the viewer.
        pub angle: f32,
        pub axis: [f32; 3],
        /// Seconds that the particle has lived.
        pub age: f32,
    }

    /// A square facing the camera.
    pub struct QuadParticle {
        pub position: [f32; 3],
        /// Half the side, where a negative value adds half a turn.
        pub size: f32,
        /// Radians about the view direction.
        pub angle: f32,
        /// `D3DCOLOR`.
        pub color: u32,
    }
}
