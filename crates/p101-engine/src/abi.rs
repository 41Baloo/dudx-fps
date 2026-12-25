//! The types of the engine and of the game itself as they lie in memory, and the types of their
//! functions.
//!
//! A struct here holds fields that we use together. A class of which we use single fields is only a
//! name here, and its layout, such as [`NodeLayout`](crate::NodeLayout), has their offsets.

mod cpp;
pub mod mesh;
mod structs;

pub use cpp::*;
pub use structs::Plain;
use structs::{dense_structs, structs};

use std::{
    ffi::{CStr, c_char, c_void},
    marker::{PhantomData, PhantomPinned},
    ptr::NonNull,
};

/// The vtable of a class `T`, used only behind pointers.
pub struct Vtable<T>(PhantomData<fn() -> T>);

/// Declares types that we use only behind pointers, in groups with the same doc. A `FieldOffset`
/// tells where a field of one lies.
macro_rules! opaque_types {
    ($($doc:literal: $($name:ident),+;)+) => {$($(
        #[doc = $doc]
        #[repr(C)]
        pub struct $name {
            _private: [u8; 0],
            _marker: PhantomData<(*mut u8, PhantomPinned)>,
        }
    )+)+};
}

opaque_types! {
    "A class of the engine. No update has moved its fields.":
        Accumulator, ActorManager, BoundUpdater, Camera, CollisionObject, Controller, Culler,
        ExtraData, Material, Mesh, MeshModifier, Node, ObjectPalette, ParticleInput, PoseBinding,
        PoseHandler, Property, PropertyLink, Renderer, SequenceNames, Simulator,
        SimulatorStep, Surface, TargetGroup, UploadLock, VisibleArray;
    "A class of the game itself. An update can move its fields.":
        Behavior, Body, CameraController, ChatBox, ChatLine, Client, ClientObject, Cursor, FileRequest,
        GameCamera, LoadCallback, MouseMessage, OverheadText, Presenter, Preview, RenderBehavior,
        ResourceManager, ScaleTimer, Timer, View, WindowManager;
    "An interned string, by the address of its first character. Equal names have the same address. \
     A [`NameHeader`] lies directly before it.":
        Name;
}

impl Node {
    /// The number of methods in the vtable.
    pub const METHOD_COUNT: usize = 41;
    /// Hides this node and its entire subtree.
    pub const HIDDEN: u16 = 1 << 0;
    /// An update of selected nodes goes through this one. The bound of a skin includes only bones with
    /// this flag, besides the first bone.
    pub const SELECTIVE_UPDATE: u16 = 1 << 1;
    /// How a billboard faces the camera, in flags of its own.
    pub const BILLBOARD_MODE: u16 = 0b111;
    /// The name of a figure's root.
    pub const FIGURE_ROOT_NAME: &CStr = c"BodyNode";
}

impl Mesh {
    pub const METHOD_COUNT: usize = 40;
}

impl ParticleInput {
    /// Bytes of the largest emitter, force or collider.
    pub const MAX_SIZE: usize = 0x120;
}

impl FileRequest {
    /// The state of a request whose file is still being downloaded.
    pub const DOWNLOADING: u32 = 1;
    /// The state of a request whose file is being loaded.
    pub const LOADING: u32 = 2;
    /// The state of a request whose file cannot be loaded, so that the default file counts.
    pub const FAILED: u32 = 4;
}

impl Controller {
    /// Set if a controller manager updates the controller, whose own update then does nothing.
    pub const MANAGED: u16 = 1 << 5;
}

dense_structs! {
    /// The children of a node. Slots below `len` may be null.
    ChildArray {
        pub items: *mut *mut Node,
        pub capacity: u16,
        pub len: u16,
        pub non_null_count: u16,
        pub grow_by: u16,
    }

    /// An array of pointers to objects without gaps, unlike [`ChildArray`].
    DenseArray<T> {
        pub items: *mut *mut T,
        pub capacity: u32,
        pub len: u32,
    }

    #[derive(Clone, Copy, PartialEq)]
    Transform {
        /// The rotation matrix, row by row.
        pub rotation: [f32; 9],
        pub translation: [f32; 3],
        pub scale: f32,
    }

    /// Where a body stands. Its update places the root of the model there.
    #[derive(Clone, Copy, PartialEq)]
    BodyPlacement {
        pub position: [f32; 3],
        /// Pitch, roll and yaw in radians.
        pub orientation: [f32; 3],
        pub scale: f32,
        /// Added to `orientation` before the root is placed.
        pub added_orientation: [f32; 3],
        /// How far the root is above `position`, at a scale of 1.
        pub lift: f32,
    }

    /// Identifies an animation target by name.
    TargetId {
        /// The first is the name of the node.
        pub names: [*const c_char; 5],
        pub unknown: [u32; 4],
    }

    /// A cached name lookup.
    PaletteEntry {
        pub next: *mut PaletteEntry,
        pub name: *const c_char,
        pub object: *mut Node,
    }

    /// The links at the start of an entry of an [`UploadList`]. The mesh or the texture is behind them.
    UploadItem {
        pub next: *mut UploadItem,
        pub previous: *mut UploadItem,
    }

    /// What a camera sees. `left` to `bottom` are distances from its axis, for a perspective camera at
    /// a depth of 1 and not at the near plane.
    CameraFrustum {
        pub left: f32,
        pub right: f32,
        pub top: f32,
        pub bottom: f32,
        pub near: f32,
        pub far: f32,
    }
}

impl Transform {
    pub const IDENTITY: Self = Self {
        rotation: [1., 0., 0., 0., 1., 0., 0., 0., 1.],
        translation: [0.; 3],
        scale: 1.,
    };
}

structs! {
    /// What the tick of the movement remembers. A comparison includes the bytes between the fields.
    ///
    /// The signature `STOP_MOVEMENT` contains the offsets of all known fields, so it no longer matches
    /// when one of them moves.
    #[derive(PartialEq)]
    MovementState {
        /// Movement and turn directions, or zero when idle.
        0x00 pub move_flags: u32,
        0x04 pub previous_move_flags: u32,
        /// Server messages waiting for their scheduled time.
        0x18 pub queued_messages: usize,
        0x28 pub arrival_callback: usize,
        0x64 pub mode: u32,
        /// Listed only to give a copy its full size.
        0x68 pub unknown: [u32; 6],
    }

    /// What one value of an animation moves: a node, or something that a controller changes.
    AnimationTarget {
        /// [`Self::NODE`] if `object` is a node, not a controller.
        0x02 pub index: u16,
        0x08 pub object: *mut c_void,
    }

    /// What lies directly before the characters of an interned string.
    NameHeader {
        0x04 pub length: u16,
    }

    /// The runtime type information of a class.
    Rtti {
        0x00 pub name: *mut u8,
        0x08 pub base: *mut Rtti,
    }

    /// New meshes or new textures, which the graphics card does not have yet.
    UploadList {
        0x08 pub first: *mut UploadItem,
        0x10 pub last: *mut UploadItem,
        0x18 pub len: u32,
    }

    /// The settings and the job list of one walk through the scene.
    #[derive(Default, PartialEq)]
    UpdateProcess {
        /// Collects the jobs of the walk.
        0x10 pub jobs: *mut JobList,
        /// Seconds on the game's clock.
        0x18 pub time: f32,
        0x1c pub runs_controllers: u8,
        0x1d pub submits_modifiers: u8,
        /// Listed only to give a copy the size of the engine's object.
        0x20 pub unknown: u64,
    }

    /// Jobs for skinning and particles that a walk has collected.
    #[derive(Default)]
    JobList {
        0x00 pub vtable: usize,
        0x08 pub bucket_count: u32,
        /// Meaning unknown. A list of ours gets the value of the game's.
        0x20 pub flag: u32,
        0x24 pub max_concurrent: u16,
    }

    /// A shape of the collision world. The bounds are the least and the greatest x, then those of y
    /// and z.
    Geom {
        0x0c pub flags: u32,
        0x38 pub next: Option<NonNull<Geom>>,
        0x50 pub bounds: [f32; 6],
        /// The categories of the shape, then those that it collides with.
        0x68 pub categories: [u32; 2],
    }

    /// A set of shapes. A shape that is added or changes goes to the front of the list.
    Space {
        0x70 pub count: u32,
        0x78 pub first: Option<NonNull<Geom>>,
    }
}

impl MovementState {
    /// The mode of a body that keeps walking without new server messages.
    pub const CONTINUES_WITHOUT_SERVER: u32 = 1;
}

impl AnimationTarget {
    pub const NODE: u16 = u16::MAX;
}

impl Geom {
    /// Added, moved or resized since the last cleaning of the space.
    pub const CHANGED: u32 = 1 << 0;
}

/// A method without arguments or a result.
pub type SimpleMethod<T> = unsafe extern "system-unwind" fn(*mut T);

/// Declares the types of the client's functions. An exception of the game may pass through them, hence
/// `system-unwind`.
macro_rules! fn_types {
    ($($name:ident = $parameters:tt $(-> $result:ty)?;)+) => {
        $(pub type $name = unsafe extern "system-unwind" fn $parameters $(-> $result)?;)+
    };
}

fn_types! {
    UpdateAvatar = (*mut Client, *mut SharedPtr<ClientObject>);
    ObjectUpdate = (*mut ClientObject, *mut Timer);
    UpdateCamera = (*mut CameraController, *mut Timer);
    PresenterUpdate = (*mut Presenter, *mut Timer) -> u8;
    AddToScene = (
        presenter: *mut Presenter,
        body: *mut SharedPtr<Body>,
        parent: *mut *mut Node,
        is_deferred: u8,
    ) -> u8;
    MovePreviewBody = (*mut Preview, *mut Timer, body: *mut SharedPtr<Body>) -> u8;
    ShowChat = (*mut ChatBox, *mut ChatLine) -> usize;
    HandleMouse = (*mut WindowManager, *mut MouseMessage);
    UpdateText = (*mut OverheadText, now: f32) -> u32;

    ViewDraw = (*mut View, *mut *mut Camera, *mut *mut Node) -> u8;
    ViewCull = (*mut Culler, *mut Camera, *mut Node, *mut VisibleArray);
    DrawMesh = (*mut Renderer, *mut Mesh);
    UploadAll = (*mut Renderer) -> u8;

    StartJobs = (process: *mut UpdateProcess, ignored_root: *mut Node);
    UpdateNode = (*mut Node, *mut UpdateProcess);
    UnlockStream = (stream: *mut mesh::DataStream, lock_flags: u8);
    MakeJobList = (
        memory: *mut JobList,
        max_concurrent: u16,
        flag: u32,
        bucket_count: u32,
    ) -> *mut JobList;
    UpdateEffectsDown = (*mut Node, *mut mesh::EffectState);
    CullNode = (*mut Node, *mut Culler);
    CompleteSimulation = (*mut Simulator, *mut Node, *mut c_void) -> u8;
    UpdateParticleBound = (*mut BoundUpdater, *mut Node);
    UpdateFlags = (node: *mut Node, needs_update: *mut u8, parent_moves: u8, is_rigid: *mut u8);
    UpdateControllers = (*mut Node, time: f32);
    ClassOf = (*const Node) -> *const Rtti;
    FindByName = (*mut Node, *const *mut Name) -> *mut Node;
    CollectByClass = (*mut Node, *const Rtti, list: *mut c_void);
    AttachChild = (parent: *mut Node, child: *mut Node, fills_hole: u8);
    DetachChild = (parent: *mut Node, out: *mut *mut Node, child: *mut Node) -> *mut *mut Node;
    DetachChildAt = (parent: *mut Node, out: *mut *mut Node, slot: u32) -> *mut *mut Node;
    SetChildAt = (
        parent: *mut Node,
        out: *mut *mut Node,
        slot: u32,
        child: *mut Node,
    ) -> *mut *mut Node;
    ReserveChildren = (parent: *mut Node, capacity: u32) -> u8;

    BodyUpdate = (*mut Body, delta: f64, forced: u8);
    TickBehavior = (*mut Behavior, delta: f64);
    InitializeAnimations = (*mut RenderBehavior) -> u8;
    CallbackType = (*mut LoadCallback) -> *const c_void;
    AddSequenceName = (*mut SequenceNames) -> *mut c_void;
    FindObject = (*mut ObjectPalette, *const c_char) -> *mut Node;
    InsertObject = (*mut ObjectPalette, *const c_char, *mut Node);
    DeletePalette = (*mut ObjectPalette, flags: u32) -> *mut ObjectPalette;

    CollideSpace = (space: *mut Space, data: *mut c_void, geom: *mut Geom, callback: *const c_void);
    TestPair = (*mut Geom, *mut Geom, data: *mut c_void, callback: *const c_void);
    GetBounds = (*mut Geom, *mut [f32; 6]);
}
