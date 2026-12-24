use std::{
    ptr::{null, null_mut},
    slice::from_raw_parts,
};
use windows::Win32::Graphics::Direct3D9::*;

/// The back buffer of a device, in the game's format.
#[derive(PartialEq)]
pub struct Screenshot {
    width: usize,
    /// Blue, green, red and an unused byte.
    pixels: Vec<[u8; 4]>,
}

impl Screenshot {
    /// Reads the back buffer, which the device presents next.
    pub fn read(device: &IDirect3DDevice9) -> Self {
        let (mut desc, mut resolved, mut copy) = (D3DSURFACE_DESC::default(), None, None);
        unsafe {
            let back_buffer = device.GetBackBuffer(0, 0, D3DBACKBUFFER_TYPE_MONO).unwrap();
            back_buffer.GetDesc(&mut desc).unwrap();
            let (width, height, format) = (desc.Width, desc.Height, desc.Format);
            assert_eq!(format, D3DFMT_X8R8G8B8);
            let samples = D3DMULTISAMPLE_NONE;
            let created = device.CreateRenderTarget(
                width,
                height,
                format,
                samples,
                0,
                false,
                &mut resolved,
                null_mut(),
            );
            created.unwrap();
            let pool = D3DPOOL_SYSTEMMEM;
            let created = device.CreateOffscreenPlainSurface(
                width,
                height,
                format,
                pool,
                &mut copy,
                null_mut(),
            );
            created.unwrap();
            let (resolved, copy) = (resolved.unwrap(), copy.unwrap());
            let stretched =
                device.StretchRect(&back_buffer, null(), &resolved, null(), D3DTEXF_NONE);
            stretched.unwrap();
            device.GetRenderTargetData(&resolved, &copy).unwrap();
            Self::copy_surface(&copy, width as usize, height as usize)
        }
    }

    /// # Safety
    /// The surface must have this size and 32 bits for a pixel.
    unsafe fn copy_surface(surface: &IDirect3DSurface9, width: usize, height: usize) -> Self {
        let mut locked = D3DLOCKED_RECT::default();
        let mut pixels = Vec::with_capacity(width * height);
        unsafe {
            surface
                .LockRect(&mut locked, null(), D3DLOCK_READONLY as u32)
                .unwrap();
            for row in 0..height {
                let row = locked.pBits.byte_add(row * locked.Pitch as usize);
                pixels.extend_from_slice(from_raw_parts(row.cast(), width));
            }
            surface.UnlockRect().unwrap();
        }
        Self { width, pixels }
    }

    /// Returns the RGB components of a pixel.
    pub fn color(&self, x: usize, y: usize) -> [u8; 3] {
        let [blue, green, red, _] = self.pixels[y * self.width + x];
        [red, green, blue]
    }

    /// Returns how many pixels differ by more than 2 in a component from those of `other`, a screenshot
    /// of the same size.
    pub fn count_different_pixels(&self, other: &Self) -> usize {
        let is_near = |(a, b): (&u8, &u8)| a.abs_diff(*b) <= 2;
        let pixels = self.pixels.iter().zip(&other.pixels);
        let different = pixels.filter(|(a, b)| !a[..3].iter().zip(&b[..3]).all(is_near));
        different.count()
    }
}
