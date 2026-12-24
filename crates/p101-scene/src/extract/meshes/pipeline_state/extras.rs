use crate::extract::{
    fallback::MeshFallback,
    meshes::watched_reader::WatchedReader,
    names::{NameCopy, ShortName},
};
use arrayvec::ArrayVec;
use p101_engine::abi::{ExtraData, Name, Node};

struct Extra {
    name: *mut Name,
    data: *mut ExtraData,
}

/// The extra data of a node, by name. Read when it is first asked for.
pub(super) struct Extras {
    game_node: *mut Node,
    list: Option<ArrayVec<Extra, { Self::MAX }>>,
}

impl Extras {
    const MAX: usize = 64;
    const USER_PROPERTIES: &[u8] = b"UserPropBuffer";

    pub fn new(game_node: *mut Node) -> Self {
        Self {
            game_node,
            list: None,
        }
    }

    fn list(&mut self, reader: &mut WatchedReader<'_>) -> Result<&[Extra], MeshFallback> {
        Ok(match &mut self.list {
            Some(list) => list,
            list => list.insert(Self::read(reader, self.game_node)?),
        })
    }

    fn read(
        reader: &mut WatchedReader<'_>,
        game_node: *mut Node,
    ) -> Result<ArrayVec<Extra, { Self::MAX }>, MeshFallback> {
        let engine = reader.engine();
        let pointers = reader.read_field(&engine.node.extra_data, game_node)?;
        let mut extras = ArrayVec::new();
        for index in 0..usize::from(reader.read_field(&engine.node.extra_count, game_node)?) {
            let data = reader.read(pointers.wrapping_add(index))?;
            let name = reader.read_field(&engine.extra_data.name, data)?;
            let pushed = extras.try_push(Extra { name, data });
            pushed.map_err(|_| MeshFallback::TooManyExtraData)?;
        }
        Ok(extras)
    }

    pub fn find_interned(
        &mut self,
        reader: &mut WatchedReader<'_>,
        name: *mut Name,
    ) -> Result<Option<*mut ExtraData>, MeshFallback> {
        let extras = self.list(reader)?;
        let extra = extras.iter().find(|extra| extra.name == name);
        Ok(extra.map(|extra| extra.data))
    }

    pub fn find(
        &mut self,
        reader: &mut WatchedReader<'_>,
        name: &[u8],
    ) -> Result<Option<*mut ExtraData>, MeshFallback> {
        for extra in self.list(reader)? {
            let other = ShortName::read(reader.game, extra.name)?;
            if other.is_some_and(|other| other.as_bytes() == name) {
                return Ok(Some(extra.data));
            }
        }
        Ok(None)
    }

    /// Returns whether the user properties of this node, or else of its parent, contain `word`. Text
    /// that is too long to read counts as a match.
    pub fn has_user_property(
        &mut self,
        reader: &mut WatchedReader<'_>,
        word: &[u8],
    ) -> Result<bool, MeshFallback> {
        const MAX_LENGTH: usize = 512;
        let engine = reader.engine();
        let mut extra = self.find(reader, Self::USER_PROPERTIES)?;
        if extra.is_none() {
            let parent = reader.read_field(&engine.node.parent, self.game_node)?;
            extra = Self::new(parent).find(reader, Self::USER_PROPERTIES)?;
        }
        let Some(extra) = extra else {
            return Ok(false);
        };
        let address = reader.read_field(&engine.extra_data.text, extra)?;
        let text = NameCopy::<MAX_LENGTH>::read(reader.game, address)?;
        Ok(text.is_none_or(|text| text.as_bytes().windows(word.len()).any(|part| part == word)))
    }
}
