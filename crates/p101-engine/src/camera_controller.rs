use crate::{abi::*, layout::*, symbols::*};

layout! {
    CameraControllerLayout(code) {
        pub update: Method<CameraController, UpdateCamera> =
            code.function(UPDATE_CAMERA).method(0x80)?,
        pub is_turned_by_mouse: FieldOffset<CameraController, u8> =
            code.field(update_camera::IS_TURNED_BY_MOUSE)?,
        /// In radians.
        pub angles: FieldOffset<CameraController, [f32; 3]> =
            code.array([rotate::PITCH, rotate::ROLL, rotate::YAW])?,
    }
}

signatures! {
    UPDATE_CAMERA = "
        48 89 5C 24 08 57 48 83 EC 20 80 B9 ?? ?? 00 00 00 48 8B FA 48 8B D9 74 ?? 41 B0 01
        E8 ?? ?? ?? ?? EB ??"
        IS_TURNED_BY_MOUSE: "80 B9 ?? ?? 00 00 00 74 ?? 80 B9 ?? ?? 00 00 00 74";
    ROTATE = "
        4C 8D 44 24 30 49 8B ?? 48 8B ?? E8 ?? ?? ?? ??"
        YAW: "F3 0F 10 ?? ?? ?? ?? ??"
        ROLL: "F3 0F 10 ?? ??"
        PITCH: "F3 0F 10 ?? ?? 48 8B ?? E8";
}
