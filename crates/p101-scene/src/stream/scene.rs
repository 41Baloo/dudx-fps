use super::record::values;

macro_rules! ids {
    ($($(#[$attribute:meta])* $name:ident)+) => {$(
        values! {
            $(#[$attribute])*
            #[derive(Default, Eq, Hash, PartialOrd, Ord)]
            pub struct $name {
                pub slot: u32,
                pub generation: u32,
            }
        }

        impl From<thunderdome::Index> for $name {
            fn from(index: thunderdome::Index) -> Self {
                Self::new(index.slot(), index.generation())
            }
        }

        impl $name {
            pub const fn new(slot: u32, generation: u32) -> Self {
                Self { slot, generation }
            }

            pub const fn index(self) -> usize {
                self.slot as usize
            }
        }
    )+};
}

ids! {
    NodeId
    LightListId
}

values! {
    #[derive(Default, Eq)]
    pub struct Epoch {
        pub number: u32,
    }

    #[derive(Eq)]
    pub enum NodeKind {
        /// Drawn by the game alone, with all below it.
        Unsupported,
        /// Each node of another kind below it is a unit, unless it is inside of one.
        Node,
        BillboardNode,
        Mesh,
        ParticleSystem,
        QuadParticleSystem,
        /// Its blended meshes get `SortMode::Off` and an `adjust` that counts up from mesh to mesh.
        SortAdjustNode,
    }

    #[derive(Eq)]
    pub enum FigureVisibility {
        /// Not known, so the game draws the figure.
        DrawnByGame,
        Shown,
        Hidden,
    }

    /// Numbered as in the engine. A rigid mode takes the camera's up axis, the others keep the
    /// billboard's where possible.
    #[derive(Eq)]
    pub enum BillboardMode {
        ScreenAligned = 0,
        RotateAboutUp = 1,
        RigidScreenAligned = 2,
        FaceCamera = 3,
        RigidFaceCamera = 4,
    }

    #[derive(Default)]
    pub struct Transform {
        pub rotation: [[f32; 3]; 3],
        pub translation: [f32; 3],
        pub scale: f32,
    }

    pub struct NodeTransform {
        pub node: NodeId,
        pub local: Transform,
    }

    #[derive(Default)]
    pub struct BoundingSphere {
        pub center: [f32; 3],
        pub radius: f32,
    }

    #[derive(Default)]
    pub struct Camera {
        /// From the camera to the world. Its rotation's columns point forward, up and to the right.
        pub world: Transform,
        pub frustum: Frustum,
        pub is_orthographic: bool,
    }

    /// The edges of a perspective frustum are at the distance 1 from the camera.
    #[derive(Default)]
    pub struct Frustum {
        pub left: f32,
        pub right: f32,
        pub top: f32,
        pub bottom: f32,
        pub near: f32,
        pub far: f32,
    }
}

impl NodeKind {
    pub fn is_mesh(self) -> bool {
        matches!(self, Self::Mesh | Self::QuadParticleSystem)
    }

    pub fn has_particles(self) -> bool {
        matches!(self, Self::ParticleSystem | Self::QuadParticleSystem)
    }
}

impl Transform {
    pub(crate) fn from_array(values: [f32; 13]) -> Self {
        let [a, b, c, d, e, f, g, h, i, x, y, z, scale] = values;
        Self {
            rotation: [[a, b, c], [d, e, f], [g, h, i]],
            translation: [x, y, z],
            scale,
        }
    }
}

impl Camera {
    pub const MAX_PREDICTED_TURN: f32 = 3_f32.to_radians();
}

impl BoundingSphere {
    pub(crate) fn try_new([x, y, z, radius]: [f32; 4]) -> Option<Self> {
        let is_valid = [x, y, z, radius].iter().all(|v| v.is_finite()) && radius >= 0.0;
        is_valid.then_some(Self {
            center: [x, y, z],
            radius,
        })
    }
}
