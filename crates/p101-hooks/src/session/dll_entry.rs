use super::Session;
use crate::{ClientChanges, Log, Shutdown};
use windows::{
    Win32::{
        Foundation::HMODULE,
        System::{
            LibraryLoader::{
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN,
                GetModuleHandleExW,
            },
            SystemServices::{DLL_PROCESS_ATTACH, DLL_PROCESS_DETACH},
        },
    },
    core::{BOOL, PCWSTR},
};

/// Starts our main thread when the game loads this DLL.
pub struct DllEntry;

impl DllEntry {
    /// The name of the game's program.
    pub const GAME: &str = "WizardGraphicalClient.exe";

    /// Handles `DllMain`: starts our main thread with `setup` in the game. In any other process
    /// performance_101 is shut down from the beginning.
    ///
    /// # Safety
    /// Call only from `DllMain`, with its module and reason.
    pub unsafe fn dll_main(module: HMODULE, reason: u32, setup: fn(&mut Session)) -> BOOL {
        if reason == DLL_PROCESS_ATTACH {
            let has_started = Self::runs_in(Self::GAME)
                && Self::pin_module(module)
                && Session::start(setup).is_ok();
            if !has_started {
                Shutdown::request("not started");
                ClientChanges::publish();
            }
        } else if reason == DLL_PROCESS_DETACH {
            Log::write_process_exit();
        }
        true.into()
    }

    /// Returns whether this process runs the program of that name.
    pub fn runs_in(program: &str) -> bool {
        let path = std::env::current_exe().unwrap_or_default();
        let name = path.file_name();
        name.is_some_and(|name| name.eq_ignore_ascii_case(program))
    }

    /// Keeps the DLL loaded until the process ends.
    fn pin_module(module: HMODULE) -> bool {
        let flags = GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS;
        let mut pinned = HMODULE::default();
        unsafe { GetModuleHandleExW(flags, PCWSTR(module.0.cast()), &mut pinned) }.is_ok()
    }
}
