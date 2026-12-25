use crate::{abi::*, layout::*, symbols::*};

const UPDATE_SLOT: u32 = 0x8;

layout! {
    /// The presenter updates the scene of the world and starts its drawing.
    PresenterLayout(code) {
        let [vtable] = code.function(UPDATE).vtables(UPDATE_SLOT)?;

        pub update: Method<Presenter, PresenterUpdate> =
            code.function(UPDATE).method(UPDATE_SLOT)?,
        pub add_to_scene: Method<Presenter, AddToScene> =
            vtable.method(0x60, msvc!(code,
                [14.29] "48 89 5C 24 08 48 89 6C 24 20 4C 89 44 24 18",
                [14.20] "4C 8B DC 4D 89 43 18 49 89 53 10 55 56 57 41 56 41 57",
            ))?,
        pub view: FieldOffset<Presenter, *mut View> = code.field(render::VIEW)?,
        pub world_root: FieldOffset<Presenter, *mut Node> = code.field(render::WORLD_ROOT)?,
    }
}

layout! {
    /// A view draws what a camera sees of the world, or of a 3D window of the interface. Its culler
    /// collects what is visible.
    ViewLayout(code) {
        /// Draws the scene below a root as a camera sees it. Takes over a reference to each.
        pub draw: Method<View, ViewDraw, 2> = code.function(DRAW_VIEW).method(0x40)?,
        pub cull: Method<Culler, ViewCull> = code.function(CULL).method(0x20)?,
    }
}

layout! {
    /// The camera of the engine, which a camera of the game moves.
    CameraLayout(code) {
        pub engine_camera: FieldOffset<GameCamera, *mut Camera> =
            code.field(render::ENGINE_CAMERA)?,
        pub frustum: FieldOffset<Camera, CameraFrustum> = FieldOffset::new(0x120),
        pub is_orthographic: FieldOffset<Camera, u8> = FieldOffset::new(0x138),
    }
}

signatures! {
    UPDATE = "
        48 89 5C 24 08 57 48 83 EC 20 F3 0F 10 89 ?? ?? 00 00 0F 57 C0 0F 2F C8 48 8B FA 48 8B D9";
    RENDER =
        [14.29] WORLD_ROOT: "48 8B 86 ?? ?? ?? ?? 48 89 45 ?? 48 85 C0 74 ?? F0 FF 40 ?? 48 8B 5D
        ??"
        ENGINE_CAMERA: "49 8B 87 ?? ?? ?? ?? 48 89 45 ?? 48 85 C0 74 ?? F0 FF 40 ?? 48 8B 5D ??"
        VIEW: "48 8B 4E ?? 48 8B 01 4C 8D 45 ?? 48 8D 55 ?? FF 50 ??"
        [14.20] WORLD_ROOT: "49 8B 86 ?? ?? ?? ?? 48 89 44 24 ?? 48 85 C0 74 ?? F0 FF 40 ?? 48 8B 5D
        ??"
        ENGINE_CAMERA: "49 8B 85 ?? ?? ?? ?? 48 89 44 24 ?? 48 85 C0 74 ?? F0 FF 40 ?? 48 8B 5D ??"
        VIEW: "49 8B 4E ?? 48 8B 01 4C 8D 44 24 ?? 48 8D 54 24 ?? FF 50 ??";
    DRAW_VIEW =
        [14.29] "4C 89 44 24 18 48 89 54 24 10 53 55 56 57 41 54 41 56 41 57 48 83 EC 20 4D 8B E0 4C
        8B FA"
        [14.20] "4C 89 44 24 18 48 89 54 24 10 53 55 56 57 41 54 41 56 41 57 48 83 EC 30 48 C7 44 24
        20 FE FF FF FF 4D 8B E0 4C 8B FA";
    CULL = "
        48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 57 48 83 EC 20 48 8B E9 49 8B D9
        48 81 C1 C0 00 00 00 49 8B F8 48 8B F2 E8";
}
