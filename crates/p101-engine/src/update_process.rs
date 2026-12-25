use crate::{abi::*, layout::*, symbols::*};

/// The game calls this method before a walk. Our own walks leave it out, because it only returns.
const BEFORE_WALK_SLOT: u32 = 0x18;
const START_JOBS_SLOT: u32 = 0x20;

layout! {
    /// An update process holds the settings and the job list of a walk through the scene.
    UpdateProcessLayout(code) {
        let [vtable] = code.function(START_JOBS).vtables::<UpdateProcess, 1>(START_JOBS_SLOT)?;
        let _ = vtable.function_at(BEFORE_WALK_SLOT)?.skip(0, "C2 00 00")?;

        /// The process that the game's own walks use.
        pub instance: Global<*mut UpdateProcess> = code.at(update_scene::INSTANCE).global()?,
        /// Starts the jobs that the walk has collected.
        pub start_jobs: Method<UpdateProcess, StartJobs> =
            code.function(START_JOBS).method(START_JOBS_SLOT)?,
        /// Initializes an empty job list in memory of the caller.
        pub make_job_list: Function<MakeJobList> = code.function(MAKE_JOB_LIST).address(),
    }
}

signatures! {
    UPDATE_SCENE = "
        40 57 48 83 EC 20"
        INSTANCE: "48 8B 05 ?? ?? ?? ?? 48 8B F9 48 85 C0 74 ?? F3 0F 11 48 18 48 8B D1 48 8B 05 ??
        ?? ?? ?? 48 89 5C 24 30 44 88 40 1C 48 8B 05 ?? ?? ?? ?? 44 88 40 1D";
    START_JOBS = "48 8B 49 10 BA 00 80 00";
    MAKE_JOB_LIST = "
        48 89 5C 24 ?? 48 89 74 24 ?? 48 89 7C 24 ?? 41 56 48 83 EC ?? 48 8D 05 ?? ?? ?? ?? 44 89 49
        08 48 89 01 0F B7 F2 42 8D 04 CD 00 00 00 00 C7 41 18 00 00 00 00 4C 8B F1 8B D8 8B C8 33 D2
        41 8B F8 E8 ?? ?? ?? ?? 44 8B C3 49 89 46 10 33 D2 48 8B C8 E8 ?? ?? ?? ?? 48 8B 5C 24 30 48
        8D 05 ?? ?? ?? ?? 49 89 06 49 8B C6 41 89 7E 20 48 8B 7C 24 40 66 41 89 76 24";
}
