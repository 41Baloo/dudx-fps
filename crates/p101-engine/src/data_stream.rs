use crate::{
    abi::{SimpleMethod, UnlockStream, mesh::DataStream},
    code::VtableRef,
    layout::*,
    symbols::*,
};

const UNLOCK_SLOT: u32 = 0xb0;

layout! {
    /// The three kinds of streams: mutable ones, static ones, which are written once, and those
    /// that count their locks. Each ends a lock in a method of its own.
    DataStreamLayout(code) {
        let [mutable] = code.function(UNLOCK_MUTABLE).vtables(UNLOCK_SLOT)?;
        let [fixed] = code.function(UNLOCK_STATIC).vtables(UNLOCK_SLOT)?;
        let [counted] = code.function(UNLOCK_COUNTED).vtables(UNLOCK_SLOT)?;

        pub unlock_mutable: Method<DataStream, UnlockStream> =
            code.function(UNLOCK_MUTABLE).method(UNLOCK_SLOT)?,
        pub unlock_static: Method<DataStream, UnlockStream> =
            code.function(UNLOCK_STATIC).method(UNLOCK_SLOT)?,
        pub unlock_counted: Method<DataStream, UnlockStream> =
            code.function(UNLOCK_COUNTED).method(UNLOCK_SLOT)?,
        /// Deletes a stream. The three kinds share the function with many other classes, so it does
        /// not lead to their vtables.
        pub delete: Method<DataStream, SimpleMethod<DataStream>, 3> = VtableRef::method_in(
            [&mutable, &fixed, &counted],
            0x8,
            "48 85 C9 74 0B 48 8B 01",
        )?,
    }
}

signatures! {
    UNLOCK_MUTABLE = "40 53 48 83 EC 20 44 0F B6 CA 41 80 E1 04 F6 C2 01 75 2F 45 84 C9 75 2A";
    UNLOCK_STATIC = "44 0F B6 C2 41 80 E0 04 F6 C2 01 75 52 45 84 C0 75 4D 8B 41 78 85 C0 74 12";
    UNLOCK_COUNTED = "
        F6 C2 05 75 40 F0 83 41 78 FF 0F 95 C0 80 E2 08 F6 41 50 10 88 41 52 74 2B";
}
