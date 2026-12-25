use super::{Image, SectionKind};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

/// Saved images of the client for tests, from the files and folders that the environment variable
/// `WIZ_DUMP_IMAGES` names. `cargo xtask check-client` sets it.
impl Image {
    /// Loads the saved image of the supported build. Panics if there is none.
    pub fn supported() -> Self {
        let build = Self::SUPPORTED_BUILD;
        let supported = Self::load().find(|image| image.timestamp == build);
        supported.unwrap_or_else(|| panic!("no saved image is of the supported build {build:#x}"))
    }

    /// Loads all images, the oldest first. They have the base zero, so that addresses in them are
    /// RVAs.
    #[cfg(test)]
    pub(crate) fn all_saved() -> Vec<Self> {
        let mut images: Vec<_> = Self::load().collect();
        images.sort_by_key(Self::timestamp);
        images.iter_mut().for_each(|image| image.rebase(0));
        images
    }

    #[cfg(test)]
    pub(crate) fn linker_version(&self) -> [u8; 2] {
        let file = object::read::pe::PeFile64::parse(self.bytes.as_slice()).unwrap();
        let header = file.nt_headers().optional_header;
        [header.major_linker_version, header.minor_linker_version]
    }

    fn load() -> impl Iterator<Item = Self> {
        let paths = env::var_os("WIZ_DUMP_IMAGES");
        let paths = paths.expect("run this test with `cargo xtask check-client FOLDER`");
        let paths: Vec<_> = env::split_paths(&paths).collect();
        let files = paths.into_iter().flat_map(|path| Self::find_files(&path));
        files.map(|path| {
            let bytes = fs::read(&path);
            let bytes = bytes.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            Self::parse(bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        })
    }

    /// Returns the path itself, or for a folder all images of the client in it and below it.
    fn find_files(path: &Path) -> Vec<PathBuf> {
        let Ok(entries) = path.read_dir() else {
            return vec![path.to_owned()];
        };
        let paths = entries.map(|entry| entry.unwrap().path());
        let is_client = |path: &Path| {
            let name = path.to_string_lossy();
            name.contains("WizardGraphicalClient.exe") && name.ends_with(".exe")
        };
        let wanted = paths.filter(|path| path.is_dir() || is_client(path));
        wanted.flat_map(|path| Self::find_files(&path)).collect()
    }

    /// Moves the image to where its bytes are, so that a test can call its code.
    pub fn rebase_and_leak(mut self) -> &'static Self {
        let base = self.bytes.as_mut_ptr().expose_provenance() as u64;
        self.rebase(base);
        Box::leak(Box::new(self))
    }

    /// Changes the base and all pointers in the image that count from it.
    pub fn rebase(&mut self, base: u64) {
        let old_addresses = self.base..self.address(self.size());
        for section in self.sections.iter().filter(|s| s.kind != SectionKind::Code) {
            let bytes = &mut self.bytes[section.rvas.start as usize..section.rvas.end as usize];
            for word in bytes.as_chunks_mut().0 {
                let value = u64::from_le_bytes(*word);
                if old_addresses.contains(&value) {
                    *word = (value - self.base + base).to_le_bytes();
                }
            }
        }
        self.base = base;
    }
}
