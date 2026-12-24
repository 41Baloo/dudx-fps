use crate::{abi::*, layout::*, symbols::*};

layout! {
    /// The game's collision world, a space of the Open Dynamics Engine (ODE) 0.7.
    CollisionLayout(code) {
        let [space] = code.function(COLLIDE).vtables(0x48)?;

        /// Cleans the space and hands every shape of the list to [`Self::test_pair`].
        pub collide: Method<Space, CollideSpace> = space.method(0x48)?,
        /// Updates the bounds of the changed shapes, which lead the list, and clears their marks.
        pub clean: Function<SimpleMethod<Space>> = space.function_at(0x38)?.address(),
        /// Calls back if the bounds of two shapes meet and one of them collides with a category of
        /// the other.
        pub test_pair: Function<TestPair> =
            code.function(COLLIDE).skip(0x9c).call_target()?.address(),
        /// Updates the bounds of a shape if necessary and copies them.
        pub get_bounds: Function<GetBounds> = code.function(GET_BOUNDS).address(),
    }
}

signatures! {
    COLLIDE = "
        48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 48 89 7C 24 20 41 56 48 83 EC 20
        49 8B E9 49 8B F8 4C 8B F2 48 8B F1 4D 85 C0 74 05 4D 85 C9 75 1E 41 B9 63 02 00 00";
    GET_BOUNDS = "48 89 5C 24 08 57 48 83 EC 20 48 8B FA 48 8B D9 48 85 C9 75 ?? 41 B9 53 02 00 00";
}
