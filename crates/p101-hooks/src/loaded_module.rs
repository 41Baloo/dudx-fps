use crate::Address;
use std::{
    ffi::{CString, c_void},
    fmt::{Display, Formatter, Result as FmtResult},
    path::Path,
    sync::LazyLock,
};
use windows::{
    Win32::{
        Foundation::HMODULE,
        System::{
            LibraryLoader::{GetModuleFileNameW, GetModuleHandleW, GetProcAddress, LoadLibraryW},
            Memory::MEM_IMAGE,
        },
    },
    core::{Error, HSTRING, PCSTR, Result, s, w},
};

/// It does not keep the module loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadedModule(Address);

impl LoadedModule {
    pub fn is_wine() -> bool {
        static WINE: LazyLock<bool> = LazyLock::new(|| unsafe {
            GetModuleHandleW(w!("ntdll.dll"))
                .is_ok_and(|module| GetProcAddress(module, s!("wine_get_version")).is_some())
        });
        *WINE
    }

    /// The library stays loaded for the life of the process.
    pub fn load(name: &HSTRING) -> Result<Self> {
        unsafe { LoadLibraryW(name) }.map(Self::from_handle)
    }

    pub fn containing(address: Address) -> Option<Self> {
        let region = address.query_region().ok()?;
        (region.Type == MEM_IMAGE).then(|| Self(Address::from_ptr(region.AllocationBase)))
    }

    pub fn contains(self, address: Address) -> bool {
        Self::containing(address) == Some(self)
    }

    fn from_handle(handle: HMODULE) -> Self {
        Self(Address::from_ptr(handle.0))
    }

    fn handle(self) -> HMODULE {
        HMODULE(self.0.as_mut_ptr())
    }

    pub fn own() -> Self {
        unsafe extern "C" {
            safe static __ImageBase: c_void;
        }
        Self(Address::from_ptr(&raw const __ImageBase))
    }

    pub(crate) fn program() -> Self {
        Self::from_handle(unsafe { GetModuleHandleW(None) }.unwrap_or_default())
    }

    pub fn base(self) -> Address {
        self.0
    }

    /// # Safety
    /// The type must be that of the function.
    pub unsafe fn function<F: Copy>(self, name: &str) -> Result<F> {
        let name = CString::new(name).unwrap_or_default();
        let function = unsafe { GetProcAddress(self.handle(), PCSTR(name.as_ptr().cast())) };
        let function = function.ok_or_else(Error::from_thread)?;
        Ok(unsafe { Address::from_function(function).to_function() })
    }
}

impl Display for LoadedModule {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> FmtResult {
        let mut path = [0; 260];
        let length = unsafe { GetModuleFileNameW(Some(self.handle()), &mut path) };
        formatter.write_str(&String::from_utf16_lossy(&path[..length as usize]))
    }
}

/// The folder is left out, because it may hold the user's name and a player publishes the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FunctionAddress(pub Address);

impl Display for FunctionAddress {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> FmtResult {
        match LoadedModule::containing(self.0) {
            Some(module) => {
                let path = module.to_string();
                let name = Path::new(&path).file_name().unwrap_or_default();
                write!(formatter, "{} in {}", self.0, name.display())
            }
            None => write!(formatter, "{} in no library", self.0),
        }
    }
}
