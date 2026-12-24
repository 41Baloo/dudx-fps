use super::record::values;

macro_rules! ids {
    ($($(#[$attribute:meta])* $name:ident)+) => {$(
        values! {
            $(#[$attribute])*
            #[derive(Default, Eq, Hash, PartialOrd, Ord)]
            pub struct $name {
                /// Place of the entry in its list. Used again for another entry once this one is gone.
                pub slot: u32,
                /// Tells the entry from earlier ones in its slot.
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

            /// Returns the slot, as an index into a list with one entry per slot.
            pub const fn index(self) -> usize {
                self.slot as usize
            }
        }
    )+};
}

ids! {
    /// The id of a node of the scene.
    NodeId
    /// The id of a list of lights that meshes share.
    LightListId
}

values! {
    /// The number of a snapshot. Ids are valid only within one.
    #[derive(Default, Eq)]
    pub struct Epoch {
        pub number: u32,
    }

    #[derive(Eq)]
    pub enum NodeKind {
        /// Drawn by the game alone, with all below it.
        Unsupported,
        /// Draws nothing itself. Each node of another kind below it is a unit, unless it is inside of one.
        Node,
        BillboardNode,
        Mesh,
        /// Draws one of its children for each particle.
        ParticleSystem,
        /// A mesh made of one quad per particle.
        QuadParticleSystem,
        /// Keeps its blended meshes in order: the engine gives them [`SortMode::Off`](super::SortMode::Off)
        /// and a [`SortKey::adjust`](super::SortKey::adjust) that counts up from mesh to mesh.
        SortAdjustNode,
    }

    #[derive(Eq)]
    pub enum FigureVisibility {
        /// Not known, so the game draws the figure.
        DrawnByGame,
        /// Neither faded out nor hidden.
        Shown,
        Hidden,
    }

    /// How a billboard turns to the camera, numbered as in the engine.
    #[derive(Eq)]
    pub enum BillboardMode {
        /// Aligns with the screen while preserving the billboard's up direction where possible.
        ScreenAligned = 0,
        /// Rotates about its own up axis to face the camera.
        RotateAboutUp = 1,
        /// Aligns with the screen using the camera's up axis.
        RigidScreenAligned = 2,
        /// Faces the camera position while preserving the billboard's up direction where possible.
        FaceCamera = 3,
        /// Faces the camera position using the camera's up axis.
        RigidFaceCamera = 4,
    }

    #[derive(Default)]
    pub struct Transform {
        /// Rows of the matrix.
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
        /// From the camera to the world. The columns of the rotation point forward, up and to the right.
        pub world: Transform,
        pub frustum: Frustum,
        pub is_orthographic: bool,
    }

    /// The edges of a camera's frustum, and its near and far plane. The edges of a perspective one are at the
    /// distance 1 from the camera, those of an orthographic one are the same everywhere.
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
    /// Returns whether a node of this kind is a mesh, also one made of quads.
    pub fn is_mesh(self) -> bool {
        matches!(self, Self::Mesh | Self::QuadParticleSystem)
    }

    pub fn has_particles(self) -> bool {
        matches!(self, Self::ParticleSystem | Self::QuadParticleSystem)
    }
}

impl Transform {
    /// Returns the transform that the game stores as the rows of its rotation, its translation and its scale.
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
    /// The largest angle in radians by which the draw thread turns the camera away from the game's, to where it
    /// will be when the frame is shown. The sides of our frustums lean outwards by as much.
    pub const MAX_PREDICTED_TURN: f32 = 3_f32.to_radians();
}

impl BoundingSphere {
    /// Returns the sphere, or `None` if a value is not finite or the radius negative.
    pub(crate) fn try_new([x, y, z, radius]: [f32; 4]) -> Option<Self> {
        let is_valid = [x, y, z, radius].iter().all(|v| v.is_finite()) && radius >= 0.0;
        is_valid.then_some(Self {
            center: [x, y, z],
            radius,
        })
    }
}
