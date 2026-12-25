use crate::{abi::*, client::object_position, layout::*, symbols::*};

const TICK_SLOT: u32 = 0x70;

layout! {
    /// A part of a game object with one job in every update, such as its movement or animations.
    BehaviorLayout(code) {
        let tick_movement = code.function(TICK_MOVEMENT);
        let get_owner = tick_movement
            .skip(msvc!(code, [14.29] 0x95, [14.20] 0x9d), "E8 ?? ?? ?? ?? 48 8B 30")?
            .call_target()?;

        pub tick_movement: Method<Behavior, TickBehavior, 2> = tick_movement.method(TICK_SLOT)?,
        pub tick_slope: Method<Behavior, TickBehavior> =
            code.function(TICK_SLOPE).method(TICK_SLOT)?,
        /// Advances the game effects on an object, such as a boost, and ends those that are over.
        pub tick_effects: Method<Behavior, TickBehavior, 2> =
            code.function(TICK_EFFECTS).method(TICK_SLOT)?,
        pub tick_states: Method<Behavior, TickBehavior> =
            code.function(TICK_STATES).method(TICK_SLOT)?,

        pub owner: FieldOffset<Behavior, *mut ClientObject> =
            msvc!(code,
                [14.29] get_owner.skip(0x52, "48 8B 42 ?? 48 89 07 48 89 5F 08"),
                [14.20] get_owner.skip(0x5b, "49 8B 50 ?? 48 89 17 48 89 5F 08"),
            )?.field_offset()?,
        /// Only a behavior of [`Self::tick_movement`] has the field.
        pub movement_state: FieldOffset<Behavior, MovementState> =
            code.field(stop_movement::MOVEMENT_STATE)?,
        /// How fast the body tilts about each axis. Only a behavior of [`Self::tick_slope`] has it.
        pub slope_speeds: FieldOffset<Behavior, [f32; 3]> =
            code.field(smooth_slope::SLOPE_SPEEDS)?,
    }
}

layout! {
    RenderBehaviorLayout(code) {
        /// Calls [`Self::tick_unanimated`], then sends the due events and starts animations.
        pub tick_animated: Method<RenderBehavior, TickBehavior, 2> =
            code.function(TICK_ANIMATED).method(TICK_SLOT)?,
        pub tick_unanimated: Method<RenderBehavior, TickBehavior> =
            code.at(tick_animated::TICK_UNANIMATED).call_target()?.method(TICK_SLOT)?,
        pub body: FieldOffset<RenderBehavior, *mut Body> = code.field(object_position::BODY)?,
        /// Null until the animations are initialized. Only with [`Self::tick_animated`].
        pub actor_manager: FieldOffset<RenderBehavior, *mut ActorManager> =
            code.field(tick_animated::ACTOR_MANAGER)?,
        pub controller_manager: FieldOffset<ActorManager, *mut Controller> = FieldOffset::new(0x28),
    }
}

signatures! {
    TICK_ANIMATED = "
        40 53 48 83 EC 20 48 8B D9"
        TICK_UNANIMATED: "E8 ?? ?? ?? ??"
        ACTOR_MANAGER: "48 8B 8B ?? ?? ?? ?? 48 85 C9 74 1B 80 BB ?? ?? ?? ?? 00 75 12";
    TICK_EFFECTS =
        [14.29] "48 8B C4 48 89 58 10 48 89 70 18 48 89 78 20 55 41 54 41 55 41 56 41 57 48 8D 68 A1
        48 81 EC 90 00 00 00 0F 29 70 C8 0F 28 F1 4C 8B F9 66 0F 6F 05 ?? ?? ?? ?? 0F 11 41 70"
        [14.20] "48 8B C4 55 56 57 41 54 41 55 41 56 41 57 48 8D 68 A1 48 81 EC B0 00 00 00 48 C7 45
        AF FE FF FF FF 48 89 58 10 0F 29 70 B8 0F 28 F1 4C 8B E1";
    TICK_STATES = "
        40 53 48 83 EC 30 0F 29 74 24 20 48 8B D9 0F 28 F1 E8 ?? ?? ?? ?? 0F 28 D6 48 8B D3";
    TICK_MOVEMENT =
        [14.29] "48 8B C4 48 89 58 18 55 56 57 41 54 41 55 41 56 41 57 48 8D A8 A8 FD FF FF 48 81 EC
        20 03 00 00 0F 29 70 B8 0F 29 78 A8 44 0F 29 40 98 44 0F 29 48 88 44 0F 29 90 78 FF FF FF 44
        0F 29 98 68 FF FF FF"
        [14.20] "48 8B C4 55 56 57 41 54 41 55 41 56 41 57 48 8D A8 98 FD FF FF 48 81 EC 30 03 00 00
        48 C7 45 70 FE FF FF FF 48 89 58 18 0F 29 70 B8 0F 29 78 A8";
    STOP_MOVEMENT = "
        83 BF D4 00 00 00 01 74 13 44 0F 2F ?? ?? ?? ?? ?? 77 09"
        MOVEMENT_STATE: "C7 47 70 00 00 00 00 EB 07 C7 47 70 01 00 00 00 8B 47 74 39 47 70 74 16
        48 8B 07 48 8B CF FF 90 ?? ?? ?? ?? 84 C0 74 06 8B 47 70 89 47 74 48 83 BF 98 00 00 00 00
        0F 84 ?? ?? ?? ?? 48 83 BF 88 00 00 00 00 0F 85";
    TICK_SLOPE =
        [14.29] "48 8B C4 48 89 58 18 55 56 57 41 56 41 57 48 8D A8 F8 FD FF FF 48 81 EC E0 02 00 00
        0F 29 70 C8 0F 29 78 B8 44 0F 29 40 A8 44 0F 29 48 98 44 0F 29 50 88"
        [14.20] "48 8B C4 55 56 57 41 56 41 57 48 8D A8 F8 FD FF FF 48 81 EC E0 02 00 00 48 C7 45 60
        FE FF FF FF 48 89 58 18 0F 29 70 C8 0F 29 78 B8";
    SMOOTH_SLOPE = SLOPE_SPEEDS: "49 8D 4F ?? E8 ?? ?? ?? ?? 48 8B C8 0F 28 D7 48 8D 55 C0";
}
