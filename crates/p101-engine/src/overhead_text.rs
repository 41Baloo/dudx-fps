use crate::{abi::*, layout::*, symbols::*};

layout! {
    OverheadTextLayout(code) {
        pub update: Method<OverheadText, UpdateText> = code.function(UPDATE_TEXT).method(0x148)?,
        pub height: FieldOffset<OverheadText, f32> = code.field(raise::HEIGHT)?,
    }
}

signatures! {
    UPDATE_TEXT = "
        40 53 48 83 EC 50 F3 0F 10 81 ?? ?? ?? ?? 48 8B D9 0F 29 74 24 40 0F 29 7C 24 30 0F 28 F9
        0F 57 C9 0F 2F C8 76 0B";
    RAISE =
        HEIGHT: "8B 43 ?? 41 B0 01 F3 0F 59 B3 ?? ?? ?? ?? 0F 28 CF";
}
