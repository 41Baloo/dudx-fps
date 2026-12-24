use crate::{
    extract::fallback::MeshFallback,
    stream::{self, LightKind, LightListReleased, StreamSender},
};
use arrayvec::ArrayVec;
use hashbrown::HashMap;
use p101_engine::abi::mesh::{EffectState, Light};
use p101_hooks::GameMemory;
use thunderdome::{Arena, Index};

/// Lights that shine on the same meshes.
struct LightList {
    addresses: ArrayVec<*mut Light, { LightTracker::MAX_LIGHTS }>,
    /// Values of those that are on, as the mirror has them.
    enabled: ArrayVec<stream::Light, { LightTracker::MAX_LIGHTS }>,
    /// How many sent meshes have it.
    user_count: usize,
    /// The update in which its lights were last read.
    last_read: u64,
}

/// The lists of lights that were sent, each of them once for all meshes that it shines on.
pub(in crate::extract::meshes) struct LightTracker {
    lists: Arena<LightList>,
    /// The list of each effect state, for this update only, because the game reuses the addresses.
    by_effects: HashMap<*mut EffectState, Index>,
    update_count: u64,
}

impl LightTracker {
    const MAX_LISTS: usize = 256;
    const MAX_LIGHTS: usize = 32;
    const MAX_CACHED_EFFECTS: usize = 1024;

    pub fn new() -> Self {
        Self {
            lists: Arena::with_capacity(Self::MAX_LISTS),
            by_effects: HashMap::with_capacity(Self::MAX_CACHED_EFFECTS),
            update_count: 0,
        }
    }

    pub fn clear(&mut self) {
        self.lists.clear();
    }

    pub fn begin_update(&mut self) {
        self.update_count += 1;
        self.by_effects.clear();
    }

    /// Returns the list of the lights in these effects, and sends it first if it is new or has changed. The
    /// caller has to give it a user with [`Self::move_user`], or a new list is never released.
    pub fn get_or_send(
        &mut self,
        effects: *mut EffectState,
        game: GameMemory<'_>,
        stream: &mut StreamSender,
    ) -> Result<Index, MeshFallback> {
        let list = self.by_effects.get(&effects).copied();
        if let Some(list) = list.filter(|list| self.lists.contains(*list)) {
            return Ok(list);
        }
        let list = self.get_or_send_uncached(effects, game, stream)?;
        if self.by_effects.len() == Self::MAX_CACHED_EFFECTS {
            self.by_effects.clear();
        }
        self.by_effects.insert(effects, list);
        Ok(list)
    }

    fn get_or_send_uncached(
        &mut self,
        effects: *mut EffectState,
        game: GameMemory<'_>,
        stream: &mut StreamSender,
    ) -> Result<Index, MeshFallback> {
        let addresses = Self::read_addresses(effects, game)?;
        let mut lists = self.lists.iter();
        let known = lists.find_map(|(index, list)| (list.addresses == addresses).then_some(index));
        if let Some(index) = known
            && self.lists[index].last_read == self.update_count
        {
            return Ok(index);
        }
        let mut enabled = ArrayVec::new();
        for light in &addresses {
            enabled.extend(Self::read_light(*light, game)?);
        }
        let index = match known {
            Some(index) => index,
            None if self.lists.len() == Self::MAX_LISTS => {
                return Err(MeshFallback::TooManyLightLists);
            }
            None => self.lists.insert(LightList {
                addresses,
                enabled: ArrayVec::new(),
                user_count: 0,
                last_read: 0,
            }),
        };
        let list = &mut self.lists[index];
        list.last_read = self.update_count;
        if known.is_none() || list.enabled != enabled {
            list.enabled = enabled;
            stream.push(&stream::LightList {
                list: index.into(),
                lights: &list.enabled,
            });
        }
        Ok(index)
    }

    fn read_addresses(
        effects: *mut EffectState,
        game: GameMemory<'_>,
    ) -> Result<ArrayVec<*mut Light, { Self::MAX_LIGHTS }>, MeshFallback> {
        let mut addresses = ArrayVec::new();
        if effects.is_null() {
            return Ok(addresses);
        }
        let mut next = game.read(effects)?.lights;
        while !next.is_null() {
            let link = game.read(next)?;
            let pushed = addresses.try_push(link.light);
            pushed.map_err(|_| MeshFallback::TooManyLights)?;
            next = link.next;
        }
        Ok(addresses)
    }

    /// Moves a mesh from the `old` list to the `new` one. A list is released with its last user.
    pub fn move_user(&mut self, old: Option<Index>, new: Option<Index>, stream: &mut StreamSender) {
        if old == new {
            return;
        }
        if let Some(new) = new {
            self.lists[new].user_count += 1;
        }
        let Some(old) = old else {
            return;
        };
        self.lists[old].user_count -= 1;
        if self.lists[old].user_count == 0 {
            self.lists.remove(old);
            stream.push(&LightListReleased { list: old.into() });
        }
    }

    /// Returns the light, or `None` if it is off.
    fn read_light(
        address: *mut Light,
        game: GameMemory<'_>,
    ) -> Result<Option<stream::Light>, MeshFallback> {
        let light = game.read(address)?;
        if light.is_on == 0 {
            return Ok(None);
        }
        let field = &game.engine().shading.light_attenuation_or_direction;
        let (kind, direction, attenuation) = match light.kind {
            Light::AMBIENT => (LightKind::Ambient, [0.; 3], [0.; 3]),
            Light::POINT => (LightKind::Point, [0.; 3], game.read_field(field, address)?),
            Light::DIRECTIONAL => {
                let direction = game.read_field(field, address)?;
                (LightKind::Directional, direction, [0.; 3])
            }
            _ => return Err(MeshFallback::UnsupportedLight),
        };
        Ok(Some(stream::Light {
            kind,
            dimmer: light.dimmer,
            ambient: light.ambient.into(),
            diffuse: light.diffuse.into(),
            specular: light.specular.into(),
            position: light.position,
            direction,
            attenuation,
        }))
    }
}
