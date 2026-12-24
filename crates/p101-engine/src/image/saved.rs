use super::{Image, SectionKind};
use std::{env, fs};

/// Client images for tests, from the files that the environment variable `WIZ_DUMP_IMAGES` lists.
impl Image {
    /// Loads the saved image of the supported build. Panics if there is none.
    pub fn supported() -> Self {
        let mut images = Self::load();
        let supported = images.find(|image| image.timestamp == Self::SUPPORTED_BUILD);
        supported.expect("WIZ_DUMP_IMAGES has no image of the supported build")
    }

    /// Loads all images, the oldest first. They have the base zero, so that addresses in them are
    /// RVAs.
    #[cfg(test)]
    pub(crate) fn all_saved() -> Vec<Self> {
        let mut images: Vec<_> = Self::load().collect();
        assert!(images.len() > 1, "WIZ_DUMP_IMAGES has no older image");
        images.sort_by_key(Self::timestamp);
        images.iter_mut().for_each(|image| image.rebase(0));
        images
    }

    fn load() -> impl Iterator<Item = Self> {
        let paths = env::var_os("WIZ_DUMP_IMAGES")
            .expect("WIZ_DUMP_IMAGES is not set; it lists the saved client images");
        let paths: Vec<_> = env::split_paths(&paths).collect();
        let images = paths.into_iter();
        images.map(|path| {
            let bytes = fs::read(&path);
            let bytes = bytes.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            Self::parse(bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        })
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
