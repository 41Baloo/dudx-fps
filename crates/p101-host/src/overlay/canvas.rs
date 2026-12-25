use super::black_pixels::BlackPixels;
use glam::{IVec2, Vec2};
use p101_draw::SpriteSlot;
use std::ptr::{null_mut, slice_from_raw_parts_mut};
use windows::{
    Win32::{
        Foundation::{COLORREF, POINT},
        Graphics::Gdi::*,
    },
    core::{Error, Owned, Result},
};

/// Lengths are in pixels at a scale of one.
pub struct CanvasStyle {
    pub is_animated: bool,
    pub size: Vec2,
    pub font: &'static str,
    pub font_weight: FONT_WEIGHT,
    pub slot: SpriteSlot,
    pub text_size: f32,
    pub letter_spacing: f32,
}

/// What is drawn on it is given in pixels at a scale of one.
pub struct Canvas {
    dc: HDC,
    bitmap: Bitmap,
    _font: Owned<HFONT>,
    scale: f32,
    black_pixels: Option<BlackPixels>,
}

struct Bitmap {
    handle: Owned<HBITMAP>,
    /// Memory of the bitmap, freed with it.
    pixels: *mut [u32],
    size: IVec2,
}

impl Bitmap {
    fn new(size: IVec2) -> Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.x,
                biHeight: -size.y,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = null_mut();
        let handle =
            unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut pixels, None, 0)? };
        Ok(Self {
            handle: unsafe { Owned::new(handle) },
            pixels: slice_from_raw_parts_mut(pixels.cast(), size.element_product() as usize),
            size,
        })
    }

    fn pixels(&mut self) -> &mut [u32] {
        unsafe {
            let _ = GdiFlush();
            &mut *self.pixels
        }
    }
}

impl Canvas {
    pub fn new(style: &CanvasStyle, scale: f32, is_sprite: bool) -> Result<Self> {
        let bitmap = Bitmap::new((style.size * scale).round().as_ivec2())?;
        let to_pixels = |length: f32| (length * scale).round() as i32;
        let font = Self::font(style, to_pixels(style.text_size), is_sprite);
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return Err(Error::from_thread());
        }
        unsafe {
            SelectObject(dc, (*bitmap.handle).into());
            SelectObject(dc, (*font).into());
            SetTextAlign(dc, TA_BASELINE | TA_UPDATECP);
            SetBkMode(dc, TRANSPARENT);
            SetTextCharacterExtra(dc, to_pixels(style.letter_spacing));
        }
        Ok(Self {
            dc,
            black_pixels: (!is_sprite).then(|| BlackPixels::new(bitmap.size, scale)),
            bitmap,
            _font: font,
            scale,
        })
    }

    fn font(style: &CanvasStyle, height: i32, is_sprite: bool) -> Owned<HFONT> {
        let mut font = LOGFONTW {
            lfHeight: -height,
            lfQuality: ANTIALIASED_QUALITY,
            ..Default::default()
        };
        if is_sprite {
            font.lfWeight = style.font_weight.0 as i32;
            font.lfPitchAndFamily = FF_SWISS.0;
        }
        for (target, unit) in font.lfFaceName.iter_mut().zip(style.font.encode_utf16()) {
            *target = unit;
        }
        unsafe { Owned::new(CreateFontIndirectW(&font)) }
    }

    pub fn dc(&self) -> HDC {
        self.dc
    }

    /// The scaled size, in pixels of the screen.
    pub fn size(&self) -> IVec2 {
        self.bitmap.size
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn show_sprite(&mut self, slot: SpriteSlot, area: [f32; 4]) {
        let width = self.size().x as u32;
        slot.show(self.bitmap.pixels(), width, area);
    }

    /// Returns whether the picture changes. Until the next [`Self::redraw`] the canvas holds a copy of the background.
    pub fn adapt_to_background(&mut self, background: HDC, corner: IVec2) -> bool {
        let [width, height] = self.size().to_array();
        let Some(black_pixels) = &mut self.black_pixels else {
            return false;
        };
        let IVec2 { x, y } = corner;
        let source = Some(background);
        let copied = unsafe { BitBlt(self.dc, 0, 0, width, height, source, x, y, SRCCOPY) };
        copied.is_ok() && black_pixels.update(self.bitmap.pixels())
    }

    pub fn redraw(&mut self, draw: impl FnOnce(&mut Self)) {
        self.bitmap.pixels().fill(0);
        draw(self);
        let Some(black_pixels) = &self.black_pixels else {
            return self.add_edge();
        };
        let pixels = self.bitmap.pixels().iter_mut();
        for (pixel, &is_black) in pixels.zip(&black_pixels.is_black) {
            let [opacity, ..] = pixel.to_le_bytes();
            let color = if is_black { 0 } else { opacity };
            *pixel = u32::from_le_bytes([color, color, color, opacity]);
        }
    }

    fn add_edge(&mut self) {
        const EDGE_OPACITY: u32 = 190;
        let [width, height] = self.size().to_array().map(|side| side as usize);
        let radius = self.scale.round() as usize;
        let pixels = self.bitmap.pixels();
        for pixel in &mut *pixels {
            *pixel = (*pixel & 255) * 0x0101_0101;
        }
        for index in 0..pixels.len() {
            let white = pixels[index] & 255;
            if white == 0 {
                continue;
            }
            let edge = (white * EDGE_OPACITY / 255) << 24;
            let (x, y) = (index % width, index / width);
            let left = x.saturating_sub(radius);
            let right = width.min(x + radius + 1);
            for row in y.saturating_sub(radius)..height.min(y + radius + 1) {
                for pixel in &mut pixels[row * width + left..row * width + right] {
                    if *pixel < edge {
                        *pixel = edge | (*pixel & 0x00ff_ffff);
                    }
                }
            }
        }
    }

    /// Starts the next text here, on its baseline.
    pub fn move_to(&mut self, start: Vec2) {
        let IVec2 { x, y } = (start * self.scale).round().as_ivec2();
        let _ = unsafe { MoveToEx(self.dc, x, y, None) };
    }

    pub fn position(&self) -> Vec2 {
        let mut position = POINT::default();
        let _ = unsafe { GetCurrentPositionEx(self.dc, &mut position) };
        IVec2::new(position.x, position.y).as_vec2() / self.scale
    }

    pub fn draw_text(&mut self, text: &str, opacity: u8) {
        let gray = COLORREF(u32::from_le_bytes([opacity, opacity, opacity, 0]));
        let text: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            SetTextColor(self.dc, gray);
            let _ = TextOutW(self.dc, 0, 0, &text);
        }
    }

    /// The rectangle may touch others but not overlap them.
    pub fn fill_rect(&mut self, left_top: Vec2, right_bottom: Vec2, opacity: u8) {
        let [left, top] = (left_top * self.scale).to_array();
        let [right, bottom] = (right_bottom * self.scale).to_array();
        let columns = left as usize..right.ceil() as usize;
        let rows = top.round() as usize..bottom.round() as usize;
        let width = self.size().x as usize;
        let picture = self.bitmap.pixels().chunks_mut(width);
        for row in picture.take(rows.end).skip(rows.start) {
            let pixels = row.iter_mut().enumerate();
            for (x, pixel) in pixels.take(columns.end).skip(columns.start) {
                let covered = right.min(x as f32 + 1.0) - left.max(x as f32);
                *pixel += (covered * f32::from(opacity)) as u32;
            }
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        let _ = unsafe { DeleteDC(self.dc) };
    }
}
