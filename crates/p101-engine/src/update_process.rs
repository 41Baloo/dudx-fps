use crate::{abi::*, layout::*, symbols::*};

layout! {
    /// An update process holds the settings and the job list of a walk through the scene.
    UpdateProcessLayout(code) {
        /// The process that the game's own walks use.
        pub instance: Global<*mut UpdateProcess> = code.at(update_scene::INSTANCE).global()?,
        /// Starts the jobs that the walk has collected.
        pub start_jobs: Method<UpdateProcess, StartJobs> =
            code.function(START_JOBS).method(0x20)?,
        /// Initializes an empty job list in memory of the caller.
        pub make_job_list: Function<MakeJobList> = code.function(MAKE_JOB_LIST).address(),
    }
}

signatures! {
    UPDATE_SCENE = "
        40 57 48 83 EC 20"
        INSTANCE: "48 8B 05 ?? ?? ?? ?? 48 8B F9 48 85 C0 74 ?? F3 0F 11 48 18";
    START_JOBS = "48 8B 49 10 BA 00 80 00";
    MAKE_JOB_LIST = "
        48 89 5C 24 ?? 48 89 74 24 ?? 48 89 7C 24 ?? 41 56 48 83 EC ?? 48 8D 05 ?? ?? ?? ?? 44 89 49
        08 48 89 01 0F B7 F2";
}
