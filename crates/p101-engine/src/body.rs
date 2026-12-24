use crate::{
    abi::*, client::object_position, figure_building::complete_part, layout::*, symbols::*,
};

pub(crate) const UPDATE_SLOT: u32 = 0x90;

layout! {
    /// A body shows an object of the game in the scene. An actor is a body with a shadow, and a
    /// character is an actor that also tracks liquids.
    BodyLayout(code) {
        let place_body = code.at(place_node::PLACE_BODY).call_target()?;
        let start_animations = code.at(complete_part::START_ANIMATIONS).call_target()?;
        let get_owner = start_animations.skip(0x1c).call_target()?;

        pub update: Method<Body, BodyUpdate> = code.function(UPDATE_BODY).method(UPDATE_SLOT)?,
        pub update_actor: Method<Body, BodyUpdate> =
            code.function(UPDATE_ACTOR).method(UPDATE_SLOT)?,
        pub update_character: Method<Body, BodyUpdate> =
            code.function(UPDATE_CHARACTER).method(UPDATE_SLOT)?,
        /// The update of a static object. While the object stands still, it looks up the lights
        /// that shine on it and runs the controllers of its nodes, then runs [`Self::update`].
        pub update_static: Method<Body, BodyUpdate> =
            code.function(UPDATE_STATIC).method(UPDATE_SLOT)?,

        /// A weak pointer to the object that the body shows.
        pub owner: FieldOffset<Body, SharedPtr<ClientObject>> =
            get_owner.skip(0x52).field_offset()?,
        pub placement: FieldOffset<Body, BodyPlacement> = code.field(object_position::PLACEMENT)?,
        /// Set while the model does not stand at the placement.
        pub is_dirty: FieldOffset<Body, u8> = code.field(place_node::IS_DIRTY)?,
        /// Stands in the scene until the model takes its place, null from then on.
        pub placeholder: FieldOffset<Body, *mut Node> = code.field(place_node::PLACEHOLDER)?,
        /// The root of the body's model, null until the game has loaded it.
        pub model: FieldOffset<Body, *mut Node> = code.field(place_node::MODEL)?,
        /// The node that the body hangs below, null outside of the scene.
        pub parent_node: FieldOffset<Body, *mut Node> = code.field(place_node::PARENT_NODE)?,
        /// The combined opacity of the body, from 0 to 1, which a fade gives to its meshes.
        pub fade_alpha: FieldOffset<Body, f32> = code.field(fade::FADE_ALPHA)?,
        /// Whether the model keeps its rotation when it is placed.
        pub preserves_rotation: FieldOffset<Body, u8> = place_body.skip(0x22).field_offset()?,
        pub scale_timer: FieldOffset<Body, *mut ScaleTimer> =
            code.field(update_body::SCALE_TIMER)?,
        /// Zero if the actor casts no shadow.
        pub shadow_kind: FieldOffset<Body, u32> = code.field(update_actor::SHADOW_KIND)?,
        pub shadow: FieldOffset<Body, *mut Node> = code.field(update_actor::SHADOW)?,
        /// Not all zero while the character is in a liquid.
        pub liquids: FieldOffset<Body, [u8; 4]> =
            code.array([
                update_liquids::FIRST, update_liquids::SECOND,
                update_liquids::THIRD, update_liquids::FOURTH,
            ])?,
    }
}

signatures! {
    UPDATE_BODY = "
        48 8B C4 48 89 58 10 48 89 70 18 55 57 41 54 41 56 41 57 48 8D 68 A1 48 81 EC A0 00 00 00
        0F 29 70 C8 0F 29 78 B8 44 0F 29 40 A8 44 0F 29 48 98 45 0F B6 E0 44 0F 28 C9 48 8B F1
        48 83 B9 ?? ?? ?? ?? 00 0F 84 ?? ?? ?? ??"
        SCALE_TIMER: "48 8B 99 ?? ?? ?? ??";
    FADE = "
        48 8B 86 ?? ?? ?? ??"
        FADE_ALPHA: "F3 0F 10 B8 ?? ?? ?? ?? F3 0F 10 8E ?? ?? ?? ?? 0F 2F F9 76 09 0F 28 C7 F3";
    PLACE_NODE =
        MODEL: "48 8B BE ?? ?? ?? ?? 48 85 FF 75 ??"
        PLACEHOLDER: "48 8B BE ?? ?? ?? ?? 48 85 FF 0F 84 ?? ?? ?? ??"
        IS_DIRTY: "80 BE ?? ?? ?? ?? 00 75 09 45 84 E4 0F 84 ?? ?? ?? ?? 48 8B D7 48 8B CE"
        PLACE_BODY: "E8 ?? ?? ?? ??"
        PARENT_NODE: "48 83 BE ?? ?? ?? ??";
    UPDATE_ACTOR = "
        48 8B C4 48 89 58 20 55 56 57 48 8D A8 C8 FE FF FF 48 81 EC 20 02 00 00 0F 29 70 D8
        0F 29 78 C8 44 0F 29 40 B8 44 0F 29 48 A8 44 0F 29 50 98 44 0F 29 58 88
        44 0F 29 A0 78 FF FF FF 44 0F 29 A8 68 FF FF FF 44 0F 29 B0 58 FF FF FF
        44 0F 29 B8 48 FF FF FF 48 8B 05 ?? ?? ?? ?? 48 33 C4 48 89 45 70 44 0F 28 D9 48 8B F9
        E8 ?? ?? ?? ??"
        SHADOW_KIND: "83 BF ?? ?? ?? ?? 00 0F 84 ?? ?? ?? ??"
        SHADOW: "48 83 BF ?? ?? ?? ?? 00";
    UPDATE_CHARACTER = "
        40 53 48 83 EC 30 0F 29 74 24 20 48 8B D9 0F 28 F1 E8 ?? ?? ?? ?? 66 0F 2F 35 ?? ?? ?? ??";
    UPDATE_STATIC = "
        48 89 5C 24 08 57 48 83 EC 30 48 8B D9 0F 29 74 24 20 48 8B 89 ?? ?? ?? ?? 41 0F B6 F8
        0F 28 F1 48 85 C9 74 ?? 80 BB ?? ?? ?? ?? 00 75 ??"
        UPDATE_EFFECTS: "E8";
    UPDATE_LIQUIDS =
        FIRST: "44 88 A3 ?? ?? ?? ??"
        SECOND: "40 88 BB ?? ?? ?? ??"
        THIRD: "44 88 BB ?? ?? ?? ??"
        FOURTH: "40 88 B3 ?? ?? ?? ?? 48 8B 83";
}
