use crate::{LoadedModule, Shutdown};
use std::{ffi::c_void, sync::OnceLock};
use windows::{
    Win32::System::SystemInformation::GetSystemDirectoryW,
    core::{Error, HSTRING, Result},
};

/// The Direct3D 9 library of Windows, to which our exports forward.
pub struct SystemD3d9 {
    pub module: LoadedModule,
    /// `Direct3DCreate9`: takes the SDK version and returns an `IDirect3D9`, or null.
    pub create: extern "system" fn(u32) -> *mut c_void,
}

impl SystemD3d9 {
    /// Returns the library, or `None` and requests shutdown if it cannot be loaded.
    pub fn get() -> Option<&'static Self> {
        static SYSTEM: OnceLock<Option<SystemD3d9>> = OnceLock::new();
        let request_shutdown = |error: &Error| {
            Shutdown::request(format_args!("cannot load the system's d3d9.dll: {error}"));
        };
        Self::get_or_find(&SYSTEM, || Self::load().inspect_err(request_shutdown).ok()).as_ref()
    }

    /// Returns a function of the library, or `None` if it has none of that name or cannot be loaded.
    /// `cached` keeps the answer.
    ///
    /// # Safety
    /// The type must be that of the function.
    pub unsafe fn function<F: Copy>(cached: &OnceLock<Option<F>>, name: &str) -> Option<F> {
        *Self::get_or_find(cached, || {
            unsafe { Self::get()?.module.function(name) }.ok()
        })
    }

    /// Returns what the cache holds, and fills it first if it is empty. Two threads may both call
    /// `find`, because one that waits here might hold the loader's lock, which the other needs.
    fn get_or_find<T>(cached: &OnceLock<T>, find: impl FnOnce() -> T) -> &T {
        cached.get().unwrap_or_else(|| {
            let found = find();
            cached.get_or_init(|| found)
        })
    }

    fn load() -> Result<Self> {
        let module = LoadedModule::load(&Self::system_path()?)?;
        let create = unsafe { module.function("Direct3DCreate9") }?;
        Ok(Self { module, create })
    }

    /// Returns the full path of the library, because its bare name would find our own DLL.
    fn system_path() -> Result<HSTRING> {
        let mut folder = [0; 1024];
        let length = unsafe { GetSystemDirectoryW(Some(&mut folder)) } as usize;
        let folder = folder.get(..length).filter(|folder| !folder.is_empty());
        let folder = String::from_utf16_lossy(folder.ok_or_else(Error::from_thread)?);
        Ok(HSTRING::from(format!(r"{folder}\d3d9.dll")))
    }
}
