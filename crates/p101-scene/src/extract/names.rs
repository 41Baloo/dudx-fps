use arrayvec::ArrayVec;
use p101_engine::abi::{Name, NameHeader};
use p101_hooks::{GameMemory, MemoryError};

pub(crate) type ShortName = NameCopy<16>;

pub(crate) struct NameCopy<const MAX_LENGTH: usize>(ArrayVec<u8, MAX_LENGTH>);

impl<const MAX_LENGTH: usize> NameCopy<MAX_LENGTH> {
    #[track_caller]
    pub fn read(game: GameMemory<'_>, name: *mut Name) -> Result<Option<Self>, MemoryError> {
        let header = game.read(name.cast::<NameHeader>().wrapping_sub(1))?;
        let length = header.length.into();
        if length > MAX_LENGTH {
            return Ok(None);
        }
        let mut bytes = ArrayVec::from([0; MAX_LENGTH]);
        bytes.truncate(length);
        game.read_slice(name.cast(), &mut bytes)?;
        Ok(Some(Self(bytes)))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}
