use crate::{
    abi::*,
    body::{UPDATE_CHARACTER, UPDATE_SLOT},
    layout::*,
    symbols::*,
};

layout! {
    /// The functions and fields of several classes with which the game builds a figure from its
    /// parts and its animations.
    FigureBuildingLayout(code) {
        let [character] = code.function(UPDATE_CHARACTER).vtables(UPDATE_SLOT)?;
        let request = code.field::<_, FileRequest>(request_file::REQUEST)?;
        let load_file = code.at(request_file::LOAD_FILE).call_target()?;
        let start_animations = code.at(complete_part::START_ANIMATIONS).call_target()?;
        let load_animations = start_animations.skip(0xe0).call_target()?;
        let load_list = load_animations.skip(0x2dc).call_target()?;
        let make_callback = code.at(make_callback::MAKE_CALLBACK).call_target()?;

        /// Selects the visible parts. The game calls it once for each rebuild of a figure.
        pub collect_options: Method<Body, SimpleMethod<Body>> = character.method(0x1a8)?,
        /// Requests the parts of a figure, or loads its animations if the body still shows the
        /// placeholder. A part whose file is cached is complete at once.
        pub load_parts: Method<Body, SimpleMethod<Body>> = character.method(0xc8)?,
        pub attach_weapons: Function<SimpleMethod<Body>> =
            code.at(complete_part::ATTACH_WEAPONS).call_target()?.address(),
        /// Resolves animation targets by name.
        pub bind_animations: Function<SimpleMethod<ActorManager>> =
            code.at(bind_animations::BIND_ANIMATIONS).call_target()?.address(),
        /// Puts the figure into the scene, in the place of what stood there until then.
        pub enter_scene: Method<Body, SimpleMethod<Body>> = character.method(0xd0)?,
        /// Ends one pending part. After the last one the game rebuilds the figure if
        /// [`Self::needs_rebuild`] is set, or else attaches the weapons and loads the animations.
        pub complete_part: Function<SimpleMethod<Body>> = code.function(COMPLETE_PART).address(),
        /// Copies the loaded animations, binds them to the figure and lets it enter the scene.
        pub initialize_animations: Function<InitializeAnimations> =
            code.at(animations_loaded::INITIALIZE_ANIMATIONS).call_target()?.address(),
        pub pending_parts: FieldOffset<Body, u32> = code.field(complete_part::PENDING_PARTS)?,
        /// Whether the game rebuilds the figure when the last pending part is complete.
        pub needs_rebuild: FieldOffset<Body, u8> = code.field(complete_part::NEEDS_REBUILD)?,
        /// The body's weak pointer to itself.
        pub weak_self: FieldOffset<Body, SharedPtr<Body>> = code.field(lock_body::WEAK_SELF)?,
        /// A weak pointer to the behavior that plays the animations.
        pub animation_behavior: FieldOffset<Body, SharedPtr<RenderBehavior>> =
            code.field(lock_animation::ANIMATION_BEHAVIOR)?,
        /// The requested animation file.
        pub animation_file: FieldOffset<RenderBehavior, CppString<u8>> =
            code.field(copy_file_name::ANIMATION_FILE)?,
        /// The path of the file that holds the current animations.
        pub resolved_path: FieldOffset<RenderBehavior, CppString<u8>> =
            request.then(load_file.skip(0x100).field_offset()?),
        /// The state of the request for that file, such as [`FileRequest::LOADING`].
        pub request_state: FieldOffset<RenderBehavior, u32> =
            request.then(code.field(animations_loaded::REQUEST_STATE)?),
        /// The animations of the requested file, and those of the default file. The second are
        /// there from the start of a request, and count if the first are missing and no file is on
        /// its way.
        pub loaded_animations: [FieldOffset<RenderBehavior, usize>; 2] = [
            code.field(animations_loaded::FIRST_ANIMATIONS)?,
            code.field(animations_loaded::SECOND_ANIMATIONS)?,
        ],
        /// A weak pointer to the behavior. The callback does nothing if it is null.
        pub callback_behavior: FieldOffset<LoadCallback, SharedPtr<RenderBehavior>> =
            make_callback.skip(0x95).pair_offset(make_callback.skip(0x99))?,
        /// Returns the type of the callback, which the callback checks before it uses the behavior.
        pub callback_type: Method<LoadCallback, CallbackType> =
            make_callback.skip(0x8b).vtable()?.method(0x8)?,
        pub resource_manager: Global<*mut ResourceManager> = load_list.skip(0x48).global()?,
        /// The lock that is held while a file is read, unpacked and parsed. Its last word is the
        /// thread that holds it, or zero.
        pub load_lock: FieldOffset<ResourceManager, [usize; 4]> =
            code.field(lock_loading::LOAD_LOCK)?,
    }
}

signatures! {
    COMPLETE_PART = "
        40 53 48 83 EC 20"
        PENDING_PARTS: "FF 89 ?? ?? ?? ?? 48 8B D9 83 B9 ?? ?? ?? ?? 00 7F 36"
        NEEDS_REBUILD: "80 B9 ?? ?? ?? ?? 00 74 11 C6 81 ?? ?? ?? ?? 00 48 83 C4 20 5B E9 ?? ?? ?? ??
        C7 81 ?? ?? ?? ?? 00 00 00 00"
        ATTACH_WEAPONS: "E8 ?? ?? ?? ?? 48 8B CB 48 83 C4 20 5B"
        START_ANIMATIONS: "E9";
    LOCK_ANIMATION = "
        49 8B BF ?? ?? ?? ?? 48 85 FF 74 42 8B 47 08 85 C0 74 11 8D 48 01 F0 0F B1 4F 08 74 17
        8B 47 08 85 C0 75 EF 49 8B FE 0F 57 C0 F3 0F 7F 45 D7 4D 8B E6 EB 25"
        ANIMATION_BEHAVIOR: "49 8B 9F";
    BIND_ANIMATIONS = "
        48 8B 9B ?? ?? ?? ?? 48 89 5D ?? 48 85 DB 74 08 F0 FF 43 08 48 8B 5D ?? 48 85 DB 74 09
        48 8B CB"
        BIND_ANIMATIONS: "E8";
    LOCK_BODY =
        WEAK_SELF: "49 8D 4D ?? 44 0F B6 44 24 50 48 8D 55 80 E8 ?? ?? ?? ?? 90 48 8D 45 80
        48 89 44 24 68 48 8D 4F";
    COPY_FILE_NAME =
        ANIMATION_FILE: "48 8D 97 ?? ?? ?? ?? 48 8D 4D 18 E8 ?? ?? ?? ?? 90 48 8D 45 18 48 8B 4D 18
        4C 8B 45 30 49 83 F8 10";
    REQUEST_FILE =
        REQUEST: "48 8D 8F ?? ?? ?? ?? 48 89 74 24 30 48 8D 45 C8 48 89 44 24 28 C6 44 24 20 01
        44 0F B6 8F ?? ?? ?? ?? 48 8D 55 18"
        LOAD_FILE: "E8";
    MAKE_CALLBACK =
        MAKE_CALLBACK: "E8 ?? ?? ?? ?? 48 8B F0 48 8D 87 ?? ?? ?? ?? 48 8B 08 48 85 C9 75 0A";
    ANIMATIONS_LOADED =
        REQUEST_STATE: "41 83 7E ?? 01 74 1D"
        FIRST_ANIMATIONS: "48 83 BE ?? ?? ?? ?? 00 75 0A"
        SECOND_ANIMATIONS: "48 83 BE ?? ?? ?? ?? 00 74 09 48 8B CE"
        INITIALIZE_ANIMATIONS: "E8";
    LOCK_LOADING =
        LOAD_LOCK: "49 8D 8D ?? ?? ?? ?? 48 89 4D ?? 80 39 00 75 04 32 C0 EB 0C 48 83 C1 08 FF 15";
}
