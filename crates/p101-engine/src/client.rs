use crate::{abi::*, layout::*, symbols::*};
use std::ffi::c_void;

const LIMIT_FRAME_RATE_SLOT: u32 = 0xc8;

layout! {
    /// The game's main object, of which there is one.
    ClientLayout(code) {
        let pre_render_slot = code.at(frame_steps::PRE_RENDER).displacement()?;
        let [vtable] = code.function(PRE_RENDER).vtables(pre_render_slot)?;

        pub instance: Global<*mut Client> = code.at(local_player::INSTANCE).global()?,
        pub timer: FieldOffset<Client, Timer> = code.field(update_root::TIMER)?,
        /// Seconds that the frame took, part of the timer.
        pub frame_length: FieldOffset<Client, f32> = code.field(update_root::FRAME_LENGTH)?,
        /// Seconds of all frames together, part of the timer.
        pub total_time: FieldOffset<Client, f64> = code.field(store_total_time::TOTAL_TIME)?,
        /// The total time as the engine reads it.
        pub global_time: Global<f32> = code.at(store_total_time::GLOBAL_TIME).global()?,
        /// The object of the game that holds all others.
        pub root_object: FieldOffset<Client, *mut ClientObject> =
            code.field(update_root::ROOT_OBJECT)?,
        /// The [`ObjectLayout::id`] of the player's object.
        pub player_id: FieldOffset<Client, u64> = code.field(local_player::PLAYER_ID)?,
        pub presenter: FieldOffset<Client, *mut Presenter> =
            code.field(update_presenter::PRESENTER)?,
        /// Null unless a cutscene runs.
        pub cutscene_camera: FieldOffset<Client, *mut GameCamera> =
            code.field(render_camera::CUTSCENE_CAMERA)?,
        pub camera_controller: FieldOffset<Client, *mut CameraController> =
            code.field(render_camera::CAMERA_CONTROLLER)?,
        pub active_camera: FieldOffset<CameraController, *mut GameCamera> =
            code.field(render_camera::ACTIVE_CAMERA)?,
        /// The `HWND` of the game.
        pub window: FieldOffset<Client, *mut c_void> = vtable
            .function_at(LIMIT_FRAME_RATE_SLOT)?
            .skip(0x13, "48 8B 89 ?? ?? ?? ?? 48 8D 54 24 20 C7 44 24 20 3C 00 00 00")?
            .field_offset()?,
        /// Sleeps after a frame, for longer while the window is not active.
        pub limit_frame_rate: Method<Client, SimpleMethod<Client>> =
            vtable.method(LIMIT_FRAME_RATE_SLOT, "48 83 EC 78")?,
        /// Rebuilds the figure of an object whose gear has changed. The game passes the pointer by
        /// value, so this function releases it.
        pub update_avatar: Method<Client, UpdateAvatar> =
            vtable.method_of(code.function(UPDATE_AVATAR))?,
    }
}

layout! {
    /// An object of the game, such as a wizard. Its behaviors do its work.
    ObjectLayout(code) {
        let update = code.function(UPDATE_OBJECT);
        let update_slot = code.at(update_children::UPDATE).displacement()?;
        let [vtable, ..] = update.vtables::<ClientObject, 8>(update_slot)?;
        let get_id = vtable.function_at(0xd8)?;

        /// The number that the server gave the object.
        pub id: FieldOffset<ClientObject, u64> =
            get_id.skip(0x30, "48 8B 47 ?? 48 89 03 48 8B C3")?.field_offset()?,
        /// Updates the object, then its children through the same slot.
        pub update: Method<ClientObject, ObjectUpdate, 8> = update.method(update_slot)?,
        pub children: FieldOffset<ClientObject, Vector<SharedPtr<ClientObject>>> =
            code.at(update_children::START).pair_offset(code.at(update_children::END))?,
        /// The behavior that holds the object's body, null if it has none.
        pub render_behavior: FieldOffset<ClientObject, *mut RenderBehavior> =
            code.field(object_position::RENDER_BEHAVIOR)?,
    }
}

signatures! {
    LOCAL_PLAYER = "
        40 53 48 83 EC 20"
        INSTANCE: "48 8B 15 ?? ?? ?? ?? 48 8B D9 48 85 D2 74 15"
        PLAYER_ID: "48 8B 92 ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 8B C3 48 83 C4 20 5B C3 33 C0 48 89 01 48";
    RENDER_CAMERA =
        CUTSCENE_CAMERA: "48 8B 81 ?? ?? ?? ?? 48 85 C0 74 ?? 80 B9 ?? ?? ?? ?? 00 74 ??"
        CAMERA_CONTROLLER: "48 8B 81 ?? ?? ?? ??"
        ACTIVE_CAMERA: "48 8B 80 ?? ?? ?? ?? C3";
    UPDATE_ROOT =
        ROOT_OBJECT: "48 8B 8B ?? ?? ?? ?? 48 89 4C 24 ?? 48 8B 83 ?? ?? ?? ?? 48 89 44 24 ??
        48 85 C0 74 09 F0 FF 40 08 48 8B 4C 24 ?? 48 8D 44 24 ?? 48 89 44 24 ?? 48 8B 93 ?? ?? ?? ??
        48 85 D2 74 1C 48 8B 02"
        FRAME_LENGTH: "F3 0F 10 8B ?? ?? ?? ?? 0F 5A C9 48 8B CA FF 90 ?? ?? ?? ?? 48 8B 4C 24 ??
        48 8B 01"
        TIMER: "48 8D 93 ?? ?? ?? ?? FF 90 ?? ?? ?? ??";
    UPDATE_PRESENTER = "
        48 8B 8B ?? ?? ?? ?? 48 8D BB ?? ?? ?? ?? 48 8B 01 48 8B D7 FF 90 ?? ?? ?? ??"
        PRESENTER: "48 8B 8B ?? ?? ?? ?? 48 8B 01 48 8B D7 FF 50 ?? 84 C0 0F 84";
    STORE_TOTAL_TIME =
        TOTAL_TIME: "F2 0F 10 8B ?? ?? ?? ?? 66 0F 5A C9"
        GLOBAL_TIME: "F3 0F 11 0D ?? ?? ?? ?? 45 33 C0 33 D2 48 8B 8B ?? ?? ?? ?? E8";
    FRAME_STEPS = "
        48 8B 03 48 8B CB"
        PRE_RENDER: "FF 90 ?? ?? ?? ?? 80 BB ?? ?? ?? ?? 00 75 ?? 48 8B 03 48 8B CB
        FF 90";
    PRE_RENDER =
        [14.29] "48 8B C4 48 89 58 10 48 89 70 18 48 89 78 20 55 41 54 41 55 41 56 41 57 48 8D A8 D8
        FD FF FF 48"
        [14.20] "48 8B C4 55 41 54 41 55 41 56 41 57 48 8D A8 C8 FD FF FF 48 81 EC 10 03 00 00 48 C7
        45 00 FE FF FF FF 48 89 58 10 48 89 70 18 48 89 78 20 0F 29 70 C8 0F 29 78 B8";
    UPDATE_AVATAR =
        [14.29] "48 89 5C 24 08 48 89 54 24 10 56 57 41 56 48 83 EC 60 48 8B F2 48 8B 02"
        [14.20] "4C 8B DC 49 89 53 10 56 57 41 56 48 83 EC 70 49 C7 43 98 FE FF FF FF 49 89 5B 08 48
        8B F2 48 8B 02";
    UPDATE_OBJECT = "48 89 5C 24 18 55 48 83 EC 20 48 8B EA 48 89 74 24 30";
    UPDATE_CHILDREN =
        START: "48 8B 8B ?? ?? ?? ?? 33 F6"
        END: "48 8B 83 ?? ?? ?? ?? 48 2B C1 48 C1 F8 04 48 85 C0 74 38 33 FF 48 8B 0C 0F
        48 85 C9 74 0C 48 8B 01 48 8B D5"
        UPDATE: "FF 90";
    OBJECT_POSITION =
        RENDER_BEHAVIOR: "48 8B 99 ?? ?? ?? ?? 48 85 DB 74 ??"
        BODY: "48 8B 43 ?? 48 8B 5B ?? 48 85 DB 74 ?? F0 FF 43 08 48 85 C0 74 ??"
        PLACEMENT: "F2 0F 10 40 ??";
}
