use std::{
    ptr::{null, null_mut},
    slice::from_raw_parts,
};
use windows::Win32::Graphics::Direct3D9::*;

#[derive(PartialEq)]
pub struct Screenshot {
    width: usize,
    /// Blue, green, red and an unused byte.
    pixels: Vec<[u8; 4]>,
}

impl Screenshot {
    pub fn read(device: &IDirect3DDevice9) -> Self {
        let (mut desc, mut copy) = (D3DSURFACE_DESC::default(), None);
        let (mut locked, mut pixels) = (D3DLOCKED_RECT::default(), vec![]);
        unsafe {
            let back_buffer = device.GetBackBuffer(0, 0, D3DBACKBUFFER_TYPE_MONO).unwrap();
            back_buffer.GetDesc(&mut desc).unwrap();
            let (width, height, pool) = (desc.Width, desc.Height, D3DPOOL_SYSTEMMEM);
            assert_eq!(desc.Format, D3DFMT_X8R8G8B8);
            (device.CreateOffscreenPlainSurface(
                width,
                height,
                desc.Format,
                pool,
                &mut copy,
                null_mut(),
            ))
            .unwrap();
            let copy = copy.unwrap();
            device.GetRenderTargetData(&back_buffer, &copy).unwrap();
            copy.LockRect(&mut locked, null(), D3DLOCK_READONLY as u32)
                .unwrap();
            let width = width as usize;
            for row in 0..height as usize {
                let row = locked.pBits.byte_add(row * locked.Pitch as usize);
                pixels.extend_from_slice(from_raw_parts(row.cast(), width));
            }
            copy.UnlockRect().unwrap();
            Self { width, pixels }
        }
    }

    pub fn color(&self, x: usize, y: usize) -> [u8; 3] {
        let [blue, green, red, _] = self.pixels[y * self.width + x];
        [red, green, blue]
    }
}
