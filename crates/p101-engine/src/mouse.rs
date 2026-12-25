use crate::{abi::*, layout::*, symbols::*};

layout! {
    MouseLayout(code) {
        let manager = code.at(build_manager::VTABLE).vtable()?;
        let slot = code.at(move_cursor::HANDLE).displacement()?;

        pub handle: Method<WindowManager, HandleMouse> = msvc!(code,
            [14.29] manager.method(slot, "40 55 53 56 57 41 54 41 55 41 56 41 57 48 8D AC 24")
                .or_else(|_| manager.method(slot, "48 89 5C 24 20 55 56 57 41 54 41 55 41 56 41 57 48 8D AC 24")),
            [14.20] manager.method(slot, "48 8B C4 55 56 57 41 54 41 55 41 56 41 57 48 8D A8"),
        )?,
        pub position: FieldOffset<MouseMessage, [i32; 2]> = code.array([compare::X, compare::Y])?,
        pub cursor: Global<*mut Cursor> = code.at(move_cursor::CURSOR).global()?,
        pub locked: FieldOffset<Cursor, u8> = code.field(move_cursor::LOCKED)?,
        pub pixels: FieldOffset<Cursor, [[i32; 2]; 2]> =
            code.array([store::LAST_PIXELS, move_cursor::LOCKED_PIXELS])?,
        pub rounded: FieldOffset<Cursor, [[i32; 2]; 2]> =
            code.array([compare::LAST_ROUNDED, store::LOCKED_ROUNDED])?,
    }
}

signatures! {
    BUILD_MANAGER =
        VTABLE: "48 8D 05 ?? ?? ?? ?? 48 89 07 48 89 AF ?? ?? ?? ?? 40 88 AF ?? ?? ?? ?? 48 89 AF";
    MOVE_CURSOR =
        HANDLE: "FF 50 ??"
        CURSOR: "48 8B 05 ?? ?? ?? ??"
        LOCKED: "80 78 2C 00 74 ?? 48 8B 8F ?? ?? ?? ?? 48 85 C9 74 ?? 48 8B 01 FF 90 ?? ?? ?? ??
        48 8B 05 ?? ?? ?? ??"
        LOCKED_PIXELS: "48 8B 40 ??";
    COMPARE =
        LAST_ROUNDED: "48 8B 50 18 48 8B CA 48 C1 E9 20 44 3B ?? 75 09 44 3B ?? 0F 84 ?? ?? ?? ??"
        Y: "45 8B ?? ??"
        X: "45 8B ?? ??";
    STORE = "80 78 2C 00 75 ??"
        LAST_PIXELS: "44 89 48 08 44 89 40 0C 44 89 ?? 18 44 89 ?? 1C 48 8B 05 ?? ?? ?? ??"
        LOCKED_ROUNDED: "48 8B 40 ??";
}
