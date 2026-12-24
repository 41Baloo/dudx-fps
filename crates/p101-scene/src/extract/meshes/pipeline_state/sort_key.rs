use super::{PipelineState, extras::Extras};
use crate::{
    extract::{fallback::MeshFallback, meshes::watched_reader::WatchedReader},
    stream::{BlendFactor, SortKey, SortMode},
};
use p101_engine::abi::Node;

impl SortKey {
    /// Name of the extra data with the key.
    const EXTRA: &[u8] = b"A";
    /// Word in the user properties of a mesh that only a certain camera sees.
    const CAMERA_WORD: &[u8] = b"reqcam";
    /// Word in the user properties that sets the rank.
    const RANK_WORD: &[u8] = b"sortgroup";
    /// Rank of meshes that write depth and are not additive, until the game lowers it for a fade.
    const DEPTH_WRITER_RANK: i8 = 1;

    /// Reads the sort key of a blended mesh. Fails with `Unsorted` if the game has not set it yet, or
    /// has not yet lowered the rank of a mesh that fades.
    pub(super) fn from_extras(
        reader: &mut WatchedReader<'_>,
        extras: &mut Extras,
        is_see_through: bool,
    ) -> Result<Self, MeshFallback> {
        if extras.has_user_property(reader, Self::CAMERA_WORD)? {
            return Err(MeshFallback::RequiresCamera);
        }
        let extra = extras.find(reader, Self::EXTRA)?;
        let extra = extra.ok_or(MeshFallback::Unsorted)?;
        let packed = reader.read_field(&reader.engine().extra_data.integer, extra)?;
        let [low, high, mode, rank] = packed.to_le_bytes();
        let key = Self {
            rank: rank.cast_signed(),
            mode: SortMode::from_number(mode.into()).ok_or(MeshFallback::UnsupportedSortMode)?,
            adjust: u16::from_le_bytes([low, high]),
        };
        if key.rank == Self::DEPTH_WRITER_RANK && is_see_through {
            return Err(MeshFallback::Unsorted);
        }
        Ok(key)
    }

    /// Reads the sort key that all particles of a master share, from one of them. Fails with
    /// `UnsupportedSortMode` or `MixedSortRanks` if theirs may differ.
    pub(super) fn from_particle(
        reader: &mut WatchedReader<'_>,
        particle: *mut Node,
        state: &PipelineState,
        shares_system_material: bool,
    ) -> Result<Self, MeshFallback> {
        let is_see_through = state.input_pointers.is_see_through;
        let extras = &mut Extras::new(particle);
        let key = Self::from_extras(reader, extras, is_see_through)?;
        if key.mode == SortMode::Off {
            return Err(MeshFallback::UnsupportedSortMode);
        }
        if shares_system_material && !is_see_through {
            let is_additive = state.render_state.alpha_blend.destination == BlendFactor::One;
            if state.render_state.is_depth_written && !is_additive
                || extras.has_user_property(reader, Self::RANK_WORD)?
            {
                return Err(MeshFallback::MixedSortRanks);
            }
        }
        Ok(key)
    }
}
