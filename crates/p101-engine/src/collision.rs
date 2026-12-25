use crate::{abi::*, layout::*, symbols::*};

layout! {
    /// The game's collision world, a space of the Open Dynamics Engine (ODE) 0.7.
    CollisionLayout(code) {
        /// Cleans the space and hands every shape of the list to [`Self::test_pair`].
        pub collide: Method<Space, CollideSpace> = code.function(COLLIDE).method(0x48)?,
        /// Updates the bounds of the changed shapes, which lead the list, and clears their marks.
        pub clean: Function<SimpleMethod<Space>> = code.function(CLEAN).address(),
        /// Calls back if the bounds of two shapes meet and one of them collides with a category of
        /// the other.
        pub test_pair: Function<TestPair> = code
            .function(COLLIDE)
            .skip(0x9c, "E8 ?? ?? ?? ?? 48 8B 5B 38 48 85 DB 75")?
            .call_target()?
            .address(),
        /// Updates the bounds of a shape if necessary and copies them.
        pub get_bounds: Function<GetBounds> = code.function(GET_BOUNDS).address(),
    }
}

signatures! {
    COLLIDE = "
        48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 48 89 7C 24 20 41 56 48 83 EC 20
        49 8B E9 49 8B F8 4C 8B F2 48 8B F1 4D 85 C0 74 05 4D 85 C9 75 1E 41 B9 63 02 00 00";
    CLEAN = "
        48 89 5C 24 08 57 48 83 EC 20 FF 81 90 00 00 00 48 8B F9 48 8B 59 78 48 85 DB 74 67 0F 1F 40
        00 8B 43 0C A8 01 74 4B 8B 4B 08 83 F9 0A 7C 11 83 F9 0C 7F 0C 48 8B 03 48 8B CB FF 50 38 8B
        43 0C A8 04 74 1F A8 02 74 0C 48 8B CB E8 ?? ?? ?? ?? 83 63 0C FD 48 8B 03 48 8B CB FF 50 08
        8B 43 0C 83 E0 FB 83 E0 FA 89 43 0C 48 8B 5B 38 48 85 DB 75 AE FF 8F 90 00 00 00 48 8B 5C 24
        30 48 83 C4 20 5F C3 FF 89 90 00 00 00 48 8B 5C 24 30 48 83 C4 20 5F C3";
    GET_BOUNDS = "48 89 5C 24 08 57 48 83 EC 20 48 8B FA 48 8B D9 48 85 C9 75 ?? 41 B9 53 02 00 00";
}
