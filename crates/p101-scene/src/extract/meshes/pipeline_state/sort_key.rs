use super::{PipelineState, extras::Extras};
use crate::{
    extract::{fallback::MeshFallback, meshes::watched_reader::WatchedReader},
    stream::{BlendFactor, SortKey, SortMode},
};
use p101_engine::abi::Node;

impl SortKey {
    const EXTRA_DATA_NAME: &[u8] = b"A";
    const REQUIRED_CAMERA_PROPERTY: &[u8] = b"reqcam";
    const SORT_GROUP_PROPERTY: &[u8] = b"sortgroup";
    /// Rank of meshes that write depth and are not additive, until the game lowers it for a fade.
    const DEPTH_WRITER_RANK: i8 = 1;

    /// Fails with `Unsorted` if the game has not set the key yet, or has not yet lowered the rank
    /// of a mesh that fades.
    pub(super) fn from_extras(
        reader: &mut WatchedReader<'_>,
        extras: &mut Extras,
        is_translucent: bool,
    ) -> Result<Self, MeshFallback> {
        if extras.has_user_property(reader, Self::REQUIRED_CAMERA_PROPERTY)? {
            return Err(MeshFallback::RequiresCamera);
        }
        let extra = extras.find(reader, Self::EXTRA_DATA_NAME)?;
        let extra = extra.ok_or(MeshFallback::Unsorted)?;
        let packed = reader.read_field(&reader.engine().extra_data.integer, extra)?;
        let [low, high, mode, rank] = packed.to_le_bytes();
        let key = Self {
            rank: rank.cast_signed(),
            mode: SortMode::from_number(mode.into()).ok_or(MeshFallback::UnsupportedSortMode)?,
            adjust: u16::from_le_bytes([low, high]),
        };
        if key.rank == Self::DEPTH_WRITER_RANK && is_translucent {
            return Err(MeshFallback::Unsorted);
        }
        Ok(key)
    }

    /// Fails with `UnsupportedSortMode` or `MixedSortRanks` if the particles' keys may differ.
    pub(super) fn from_particle(
        reader: &mut WatchedReader<'_>,
        particle: *mut Node,
        state: &PipelineState,
        shares_system_material: bool,
    ) -> Result<Self, MeshFallback> {
        let is_translucent = state.input_pointers.is_translucent;
        let extras = &mut Extras::new(particle);
        let key = Self::from_extras(reader, extras, is_translucent)?;
        if key.mode == SortMode::Off {
            return Err(MeshFallback::UnsupportedSortMode);
        }
        if shares_system_material && !is_translucent {
            let is_additive = state.render_state.alpha_blend.destination == BlendFactor::One;
            if state.render_state.is_depth_written && !is_additive
                || extras.has_user_property(reader, Self::SORT_GROUP_PROPERTY)?
            {
                return Err(MeshFallback::MixedSortRanks);
            }
        }
        Ok(key)
    }
}
