use crate::{abi::*, layout::*, symbols::*};

layout! {
    PreviewLayout(code) {
        pub move_body: Method<Preview, MovePreviewBody, 3> =
            code.function(MOVE_BODY).method(0x48)?,
        pub yaw_step: FieldOffset<Preview, f32> = code.field(turn::YAW_STEP)?,
        pub bob_step: Global<f32> = code.at(bob::STEP).global()?,
        pub bob_phase: FieldOffset<Preview, f32> = code.field(bob::PHASE)?,
    }
}

signatures! {
    MOVE_BODY =
        [14.29] "48 8B C4 48 89 58 20 55 56 57 41 56 41 57 48 8D 68 A1 48 81 EC D0 00 00 00 0F 29 70
        C8"
        [14.20] "48 8B C4 55 53 56 57 41 56 48 8D 68 A1 48 81 EC D0 00 00 00 48 C7 45 97 FE FF FF FF
        0F 29 70 C8";
    TURN = "
        F3 0F 10 89 ?? ?? ?? ??"
        YAW_STEP: "F3 0F 10 81 ?? ?? ?? ?? 80 B9 ?? ?? ?? ?? 00 74 ?? F3 0F 58 C1 F3 0F 11 81
        ?? ?? ?? ?? EB ?? F3 0F 5C C8";
    BOB =
        STEP: "F3 0F 10 0D ?? ?? ?? ?? F3 0F 10 35 ?? ?? ?? ?? 0F 2F C8 76 03 0F 28 C6 F3 0F 5D F0"
        PHASE: "F3 0F 10 87 ?? ?? ?? ?? F3 0F 58 C1";
}
