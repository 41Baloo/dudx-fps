use super::{HookError, HookSite, Patch, PointerSlot, site::Original};
use crate::{Address, Feature, LoadedModule};
use windows::Win32::System::{
    Diagnostics::Debug::{IMAGE_DIRECTORY_ENTRY_IAT, IMAGE_NT_HEADERS64},
    SystemServices::IMAGE_DOS_HEADER,
};

impl<F: Copy> HookSite<F> {
    /// Hooks a function that the client imports from a library.
    ///
    /// # Panics
    /// If the site is already bound.
    pub fn hook_import(
        &'static self,
        function: F,
        feature: &'static Feature,
    ) -> Result<(), HookError> {
        self.set_binding(Original::Function(function), feature);
        let client = LoadedModule::program().base().raw();
        let at = |offset| Address::new(client + offset as usize);
        let table = unsafe {
            let dos_header = &*at(0).as_ptr::<IMAGE_DOS_HEADER>();
            let headers = &*at(dos_header.e_lfanew as u32).as_ptr::<IMAGE_NT_HEADERS64>();
            headers.OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IAT.0 as usize]
        };
        for offset in (0..table.Size).step_by(size_of::<F>()) {
            let slot = unsafe { PointerSlot::new(at(table.VirtualAddress + offset)) }?;
            let patch = unsafe { Patch::new(slot, function, self.replacement) };
            if patch.check().is_ok() {
                return patch.install();
            }
        }
        Err(HookError::NotImported)
    }
}
