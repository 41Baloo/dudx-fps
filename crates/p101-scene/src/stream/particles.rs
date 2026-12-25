use super::record::values;

values! {
    pub struct Particle {
        pub child_slot: u16,
        pub position: [f32; 3],
        pub scale: f32,
        /// Radians about `axis`, clockwise when it points at the viewer.
        pub angle: f32,
        pub axis: [f32; 3],
        /// In seconds.
        pub age: f32,
    }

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
