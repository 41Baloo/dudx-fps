use crate::{abi::*, layout::*, symbols::*};

layout! {
    /// The chat box, which keeps the text of each of its tabs.
    ChatLayout(code) {
        let vtable = code.at(build_chat::VTABLE).vtable()?;

        /// Shows a new line.
        pub show: Method<ChatBox, ShowChat> = vtable.method_of(code.function(SHOW_CHAT))?,
        /// The text of each fixed tab but the team's.
        pub logs: [FieldOffset<ChatBox, CppString<u16>>; 4] = [
            code.field(log_of_tab::FIRST_LOG)?,
            code.field(log_of_tab::SECOND_LOG)?,
            code.field(log_of_tab::THIRD_LOG)?,
            code.field(log_of_tab::FOURTH_LOG)?,
        ],
        /// The text of each channel's tab.
        pub channel_logs: FieldOffset<ChatBox, Vector<CppString<u16>>> =
            code.field(log_of_tab::CHANNEL_LOGS)?,
    }
}

signatures! {
    BUILD_CHAT =
        VTABLE: "48 8D 05 ?? ?? ?? ?? 48 89 06 48 8D 05 ?? ?? ?? ?? 48 89 07 48 8D 8E ?? 02 00 00 E8";
    SHOW_CHAT =
        [14.29] "48 89 5C 24 18 55 56 57 41 54 41 55 41 56 41 57 48 8D AC 24 40 FE FF FF 48 81 EC C0
        02 00 00 48 8B 05 ?? ?? ?? ?? 48 33 C4 48 89 85 B0 01 00 00 48 8B FA 4C 8B F1 45 33 E4"
        [14.20] "40 55 56 57 41 54 41 55 41 56 41 57 48 8D AC 24 F0 F8 FF FF 48 81 EC 10 08 00 00 48
        C7 45 B0 FE FF FF FF 48 89 9C 24 60 08 00 00";
    LOG_OF_TAB =
        [14.29] "83 FA 05 7C 13 48 63 C2 48 83 E8 05 48 C1 E0 05"
        CHANNEL_LOGS: "48 03 81 ?? ?? ?? ?? C3 85 D2 74 34 83 EA 01 74 27 83 EA 01 74 1A 83 EA 01 74
        0D 83 FA 01 75 20 48 8D 81 ?? ?? ?? ?? C3"
        FOURTH_LOG: "48 8D 81 ?? ?? ?? ?? C3"
        THIRD_LOG: "48 8D 81 ?? ?? ?? ?? C3"
        SECOND_LOG: "48 8D 81 ?? ?? ?? ?? C3"
        FIRST_LOG: "48 8D 81 ?? ?? ?? ?? C3"
        [14.20] "83 FA 05 7C ?? 8D 42 FB 48 98 48 C1 E0 05"
        CHANNEL_LOGS: "48 03 81 ?? ?? ?? ?? C3 83 EA 01 74 ?? 83 EA 01 74 ?? 83 EA 01 74 ?? 83 FA 01
        74 ??"
        FIRST_LOG: "48 8D 81 ?? ?? ?? ?? C3 48 8D 81 ?? ?? ?? ?? C3"
        FOURTH_LOG: "48 8D 81 ?? ?? ?? ?? C3"
        THIRD_LOG: "48 8D 81 ?? ?? ?? ?? C3"
        SECOND_LOG: "48 8D 81 ?? ?? ?? ?? C3";
}
