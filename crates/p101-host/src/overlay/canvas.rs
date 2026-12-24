use super::black_pixels::BlackPixels;
use glam::{IVec2, Vec2};
use std::ptr::{null_mut, slice_from_raw_parts_mut};
use windows::{
    Win32::{Foundation::COLORREF, Graphics::Gdi::*},
    core::{Error, Owned, Result},
};

/// How the picture of a window looks. Lengths are in pixels at a scale of one.
pub struct CanvasStyle {
    /// Whether the picture changes all the time, so that the window is drawn again at each update.
    pub is_animated: bool,
    pub size: Vec2,
    pub font: &'static str,
    pub text_size: f32,
    pub letter_spacing: f32,
}

/// The picture of a window. What is drawn on it is given in pixels at a scale of one.
pub struct Canvas {
    dc: HDC,
    bitmap: Bitmap,
    _font: Owned<HFONT>,
    scale: f32,
    black_pixels: BlackPixels,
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

    /// Returns the pixels in row order.
    fn pixels(&mut self) -> &mut [u32] {
        unsafe {
            let _ = GdiFlush();
            &mut *self.pixels
        }
    }
}

impl Canvas {
    pub fn new(style: &CanvasStyle, scale: f32) -> Result<Self> {
        let bitmap = Bitmap::new((style.size * scale).round().as_ivec2())?;
        let to_pixels = |length: f32| (length * scale).round() as i32;
        let font = Self::font(style.font, to_pixels(style.text_size));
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
            black_pixels: BlackPixels::new(bitmap.size, scale),
            bitmap,
            _font: font,
            scale,
        })
    }

    fn font(name: &str, height: i32) -> Owned<HFONT> {
        let mut font = LOGFONTW {
            lfHeight: -height,
            lfQuality: ANTIALIASED_QUALITY,
            ..Default::default()
        };
        for (target, unit) in font.lfFaceName.iter_mut().zip(name.encode_utf16()) {
            *target = unit;
        }
        unsafe { Owned::new(CreateFontIndirectW(&font)) }
    }

    pub fn dc(&self) -> HDC {
        self.dc
    }

    /// Returns the scaled width and height, in pixels of the screen.
    pub fn size(&self) -> IVec2 {
        self.bitmap.size
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Returns the pixels in row order as `0xAARRGGBB`.
    #[cfg(test)]
    pub fn pixels(&mut self) -> &[u32] {
        self.bitmap.pixels()
    }

    /// Makes the next picture black where the background is bright, and white where it is dark. `corner` is where
    /// the window's upper left corner lies on the background, in pixels. Returns whether that changes any pixel.
    /// Until the next [`Self::redraw`] the canvas holds a copy of the background.
    pub fn adapt_to_background(&mut self, background: HDC, corner: IVec2) -> bool {
        let [width, height] = self.size().to_array();
        let IVec2 { x, y } = corner;
        let source = Some(background);
        let copied = unsafe { BitBlt(self.dc, 0, 0, width, height, source, x, y, SRCCOPY) };
        copied.is_ok() && self.black_pixels.update(self.bitmap.pixels())
    }

    /// Replaces the picture. While `draw` runs, the lowest byte of a pixel is its opacity.
    pub fn redraw(&mut self, draw: impl FnOnce(&mut Self)) {
        self.bitmap.pixels().fill(0);
        draw(self);
        let pixels = self.bitmap.pixels().iter_mut();
        for (pixel, &is_black) in pixels.zip(&self.black_pixels.is_black) {
            let [opacity, ..] = pixel.to_le_bytes();
            let color = if is_black { 0 } else { opacity };
            *pixel = u32::from_le_bytes([color, color, color, opacity]);
        }
    }

    /// Starts the next text here, on its baseline.
    pub fn move_to(&mut self, start: Vec2) {
        let IVec2 { x, y } = (start * self.scale).round().as_ivec2();
        let _ = unsafe { MoveToEx(self.dc, x, y, None) };
    }

    /// Draws the text from the current position on, and moves to its end.
    pub fn draw_text(&mut self, text: &str, opacity: u8) {
        let gray = COLORREF(u32::from_le_bytes([opacity, opacity, opacity, 0]));
        let text: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            SetTextColor(self.dc, gray);
            let _ = TextOutW(self.dc, 0, 0, &text);
        }
    }

    /// Adds a rectangle, which may touch others but not overlap them. Its top and bottom are rounded to whole
    /// pixels, its left and right are not.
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
    /// Deletes the device context before the bitmap and the font that are selected into it.
    fn drop(&mut self) {
        let _ = unsafe { DeleteDC(self.dc) };
    }
}
