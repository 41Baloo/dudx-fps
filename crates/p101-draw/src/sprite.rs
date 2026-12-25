use crate::{SHOWS_NOTICE_IN_GAME, SharedDevice, device::SharedObject};
use std::{
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{Foundation::E_FAIL, Graphics::Direct3D9::*},
    core::{Interface, Result},
};

static ARE_IN_USE: AtomicBool = AtomicBool::new(false);
static SPRITES: Mutex<Sprites> = Mutex::new(Sprites {
    slots: [Sprite::EMPTY; 3],
    saved_state: None,
});

#[derive(Clone, Copy)]
pub enum SpriteSlot {
    Fps,
    Watermark,
    Notice,
}

/// Only the presenting thread and the game's device hooks may release Direct3D objects.
pub(crate) struct Sprites {
    slots: [Sprite; 3],
    saved_state: Option<(usize, SharedObject<IDirect3DStateBlock9>)>,
}

struct Sprite {
    picture: Option<Picture>,
    texture: Option<([u32; 2], SharedObject<IDirect3DTexture9>)>,
}

struct Picture {
    pixels: Arc<[u32]>,
    size: [u32; 2],
    area: [f32; 4],
    is_uploaded: bool,
    drawn_at: Option<Instant>,
}

impl SpriteSlot {
    /// Premultiplied ARGB pixels, with left, top, right and bottom as fractions of the frame.
    pub fn show(self, pixels: &[u32], width: u32, area: [f32; 4]) {
        let index = self as usize;
        let previous = Sprites::lock().slots[index]
            .picture
            .as_ref()
            .map(|old| old.pixels.clone());
        if previous.as_deref() == Some(pixels)
            && let Some(old) = &mut Sprites::lock().slots[index].picture
            && old.size[0] == width
        {
            old.area = area;
            return;
        }
        let picture = Picture {
            pixels: Arc::from(pixels),
            size: [width, pixels.len() as u32 / width],
            area,
            is_uploaded: false,
            drawn_at: None,
        };
        let _old = Sprites::lock().slots[index].picture.replace(picture);
        ARE_IN_USE.store(true, Relaxed);
    }

    pub fn hide(self) {
        let _old = Sprites::lock().slots[self as usize].picture.take();
    }

    pub fn is_drawn(self) -> bool {
        const MAX_FRAME_TIME: Duration = Duration::from_millis(250);
        let picture = &Sprites::lock().slots[self as usize].picture;
        let drawn_at = picture.as_ref().and_then(|picture| picture.drawn_at);
        drawn_at.is_some_and(|time| time.elapsed() < MAX_FRAME_TIME)
    }
}

impl Sprites {
    const RENDER_STATES: [(D3DRENDERSTATETYPE, u32); 20] = [
        (D3DRS_ZENABLE, 0),
        (D3DRS_ZWRITEENABLE, 0),
        (D3DRS_STENCILENABLE, 0),
        (D3DRS_ALPHATESTENABLE, 0),
        (D3DRS_SCISSORTESTENABLE, 0),
        (D3DRS_CLIPPLANEENABLE, 0),
        (D3DRS_FOGENABLE, 0),
        (D3DRS_SPECULARENABLE, 0),
        (D3DRS_LIGHTING, 0),
        (D3DRS_SRGBWRITEENABLE, 0),
        (D3DRS_WRAP0, 0),
        (D3DRS_MULTISAMPLEMASK, u32::MAX),
        (D3DRS_FILLMODE, D3DFILL_SOLID.0 as u32),
        (D3DRS_CULLMODE, D3DCULL_NONE.0 as u32),
        (D3DRS_COLORWRITEENABLE, 15),
        (D3DRS_ALPHABLENDENABLE, 1),
        (D3DRS_SEPARATEALPHABLENDENABLE, 0),
        (D3DRS_BLENDOP, D3DBLENDOP_ADD.0 as u32),
        (D3DRS_SRCBLEND, D3DBLEND_ONE.0 as u32),
        (D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32),
    ];
    const STAGE_STATES: [(u32, D3DTEXTURESTAGESTATETYPE, u32); 8] = [
        (0, D3DTSS_COLOROP, D3DTOP_SELECTARG1.0 as u32),
        (0, D3DTSS_ALPHAOP, D3DTOP_SELECTARG1.0 as u32),
        (0, D3DTSS_COLORARG1, D3DTA_TEXTURE),
        (0, D3DTSS_ALPHAARG1, D3DTA_TEXTURE),
        (0, D3DTSS_RESULTARG, D3DTA_CURRENT),
        (0, D3DTSS_TEXCOORDINDEX, 0),
        (0, D3DTSS_TEXTURETRANSFORMFLAGS, 0),
        (1, D3DTSS_COLOROP, D3DTOP_DISABLE.0 as u32),
    ];
    const SAMPLER_STATES: [(D3DSAMPLERSTATETYPE, u32); 6] = [
        (D3DSAMP_ADDRESSU, D3DTADDRESS_CLAMP.0 as u32),
        (D3DSAMP_ADDRESSV, D3DTADDRESS_CLAMP.0 as u32),
        (D3DSAMP_MAGFILTER, D3DTEXF_LINEAR.0 as u32),
        (D3DSAMP_MINFILTER, D3DTEXF_LINEAR.0 as u32),
        (D3DSAMP_MIPFILTER, D3DTEXF_NONE.0 as u32),
        (D3DSAMP_SRGBTEXTURE, 0),
    ];

    fn lock() -> MutexGuard<'static, Self> {
        SPRITES.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn are_in_use() -> bool {
        ARE_IN_USE.load(Relaxed) || SHOWS_NOTICE_IN_GAME.load(Relaxed)
    }

    pub(crate) fn release_objects() {
        Self::lock().clear_device();
    }

    fn clear_device(&mut self) {
        let visible = self.slots.iter().any(|sprite| sprite.picture.is_some());
        ARE_IN_USE.store(visible, Relaxed);
        self.saved_state = None;
        for sprite in &mut self.slots {
            sprite.texture = None;
        }
    }

    pub(crate) fn draw(device: &SharedDevice) {
        static WARNED: std::sync::Once = std::sync::Once::new();
        let mut sprites = Self::lock();
        if sprites.slots.iter().all(|sprite| sprite.picture.is_none()) {
            return sprites.clear_device();
        }
        let result = sprites.draw_in_scene(device);
        drop(sprites);
        if let Err(error) = result {
            WARNED.call_once(|| tracing::warn!("overlay not drawn: {error}"));
        }
    }

    fn draw_in_scene(&mut self, device: &SharedDevice) -> Result<()> {
        let (methods, this) = (device.methods(), device.as_raw());
        let state = match &self.saved_state {
            Some((owner, state)) if *owner == this.addr() => {
                unsafe { state.Capture()? };
                state
            }
            _ => {
                self.clear_device();
                let block = device.get_object(|methods, device, block| unsafe {
                    (methods.CreateStateBlock)(device, D3DSBT_ALL, block)
                })?;
                let state = device.share(block.ok_or(E_FAIL)?.cast()?);
                &self.saved_state.insert((this.addr(), state)).1
            }
        };
        unsafe {
            (methods.BeginScene)(this).ok()?;
            let drawn = Self::draw_slots(&mut self.slots, device);
            let restored = state.Apply();
            drawn.and(restored).and((methods.EndScene)(this).ok())
        }
    }

    fn draw_slots(slots: &mut [Sprite], device: &SharedDevice) -> Result<()> {
        let (methods, this) = (device.methods(), device.as_raw());
        let target = device.get_object(|methods, device, target| unsafe {
            (methods.GetRenderTarget)(device, 0, target)
        })?;
        let mut desc = D3DSURFACE_DESC::default();
        unsafe {
            let target: IDirect3DSurface9 = target.ok_or(E_FAIL)?.cast()?;
            target.GetDesc(&mut desc)?;
            let viewport = D3DVIEWPORT9 {
                Width: desc.Width,
                Height: desc.Height,
                MaxZ: 1.0,
                ..Default::default()
            };
            (methods.SetViewport)(this, &viewport).ok()?;
            (methods.SetVertexShader)(this, null_mut()).ok()?;
            (methods.SetPixelShader)(this, null_mut()).ok()?;
            (methods.SetFVF)(this, D3DFVF_XYZRHW | D3DFVF_TEX1).ok()?;
            for (state, value) in Self::RENDER_STATES {
                (methods.SetRenderState)(this, state, value).ok()?;
            }
            for (stage, state, value) in Self::STAGE_STATES {
                (methods.SetTextureStageState)(this, stage, state, value).ok()?;
            }
            for (state, value) in Self::SAMPLER_STATES {
                (methods.SetSamplerState)(this, 0, state, value).ok()?;
            }
        }
        let size = [desc.Width, desc.Height].map(|side| side as f32);
        slots
            .iter_mut()
            .try_for_each(|sprite| sprite.draw(device, size))
    }
}

impl Sprite {
    const EMPTY: Self = Self {
        picture: None,
        texture: None,
    };

    fn draw(&mut self, device: &SharedDevice, [width, height]: [f32; 2]) -> Result<()> {
        let Some(picture) = &mut self.picture else {
            self.texture = None;
            return Ok(());
        };
        let texture = match &self.texture {
            Some((size, texture)) if *size == picture.size => texture,
            _ => {
                picture.is_uploaded = false;
                let texture = picture.create_texture(device)?;
                &self.texture.insert((picture.size, texture)).1
            }
        };
        if !picture.is_uploaded {
            picture.upload(texture)?;
            picture.is_uploaded = true;
        }
        let [left, top, right, bottom] = picture.area;
        let corner = |x, y, u, v| [x * width - 0.5, y * height - 0.5, 0., 1., u, v];
        let strip: [[f32; 6]; 4] = [
            corner(left, top, 0., 0.),
            corner(right, top, 1., 0.),
            corner(left, bottom, 0., 1.),
            corner(right, bottom, 1., 1.),
        ];
        let (methods, this) = (device.methods(), device.as_raw());
        let (vertices, stride) = (strip.as_ptr().cast(), size_of::<[f32; 6]>() as u32);
        unsafe {
            (methods.SetTexture)(this, 0, texture.as_raw()).ok()?;
            (methods.DrawPrimitiveUP)(this, D3DPT_TRIANGLESTRIP, 2, vertices, stride).ok()?;
        }
        picture.drawn_at = Some(Instant::now());
        Ok(())
    }
}

impl Picture {
    fn create_texture(&self, device: &SharedDevice) -> Result<SharedObject<IDirect3DTexture9>> {
        let ([width, height], pool) = (self.size, D3DPOOL_MANAGED);
        let texture = device.get_object(|methods, device, texture| unsafe {
            let create = methods.CreateTexture;
            create(
                device,
                width,
                height,
                1,
                0,
                D3DFMT_A8R8G8B8,
                pool,
                texture,
                null_mut(),
            )
        })?;
        Ok(device.share(texture.ok_or(E_FAIL)?.cast()?))
    }

    fn upload(&self, texture: &IDirect3DTexture9) -> Result<()> {
        let mut locked = D3DLOCKED_RECT::default();
        unsafe {
            texture.LockRect(0, &mut locked, null(), 0)?;
            let rows = self.pixels.chunks_exact(self.size[0] as usize);
            for (y, row) in rows.take(self.size[1] as usize).enumerate() {
                let start = locked.pBits.byte_add(y * locked.Pitch as usize).cast();
                row.as_ptr().copy_to_nonoverlapping(start, row.len());
            }
            texture.UnlockRect(0)
        }
    }
}
