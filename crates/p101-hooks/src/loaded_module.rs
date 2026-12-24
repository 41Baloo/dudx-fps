use crate::Address;
use std::{
    ffi::{CString, c_void},
    fmt::{Display, Formatter, Result as FmtResult},
    path::Path,
};
use windows::{
    Win32::{
        Foundation::HMODULE,
        System::{
            LibraryLoader::{GetModuleFileNameW, GetModuleHandleW, GetProcAddress, LoadLibraryW},
            Memory::MEM_IMAGE,
        },
    },
    core::{Error, HSTRING, PCSTR, Result},
};

/// A loaded library or program, by its base address. It does not keep the module loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadedModule(Address);

impl LoadedModule {
    /// Loads a library, by its path or as Windows finds its name, for the life of the process.
    pub fn load(name: &HSTRING) -> Result<Self> {
        unsafe { LoadLibraryW(name) }.map(Self::from_handle)
    }

    /// Returns the module that the address lies in, or `None` if it lies in none.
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

    /// Returns performance_101's own DLL.
    pub fn own() -> Self {
        unsafe extern "C" {
            safe static __ImageBase: c_void;
        }
        Self(Address::from_ptr(&raw const __ImageBase))
    }

    /// Returns the program of this process: the client, or a test.
    pub(crate) fn program() -> Self {
        Self::from_handle(unsafe { GetModuleHandleW(None) }.unwrap_or_default())
    }

    pub fn base(self) -> Address {
        self.0
    }

    /// Returns a function that the module exports.
    ///
    /// # Safety
    /// The type must be that of the function.
    pub unsafe fn function<F: Copy>(self, name: &str) -> Result<F> {
        let name = CString::new(name).unwrap_or_default();
        let function = unsafe { GetProcAddress(self.handle(), PCSTR(name.as_ptr().cast())) };
        let function = function.ok_or_else(Error::from_thread)?;
        Ok(unsafe { Address::from_function(function).to_function() })
    }
}

/// Writes the path of the module, but no more than its first 260 characters.
impl Display for LoadedModule {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> FmtResult {
        let mut path = [0; 260];
        let length = unsafe { GetModuleFileNameW(Some(self.handle()), &mut path) };
        formatter.write_str(&String::from_utf16_lossy(&path[..length as usize]))
    }
}

/// The address of a function, displayed with the file name of the module that it lies in. The folder is
/// left out, because it may hold the user's name and a player publishes the log.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn function_address_names_no_folder() {
        let address = Address::from_ptr(LoadedModule::own as *const ());
        let program = std::env::current_exe().unwrap();
        let name = program.file_name().unwrap().display();
        let text = FunctionAddress(address).to_string();
        assert_eq!(text, format!("{address} in {name}"));
    }
}
