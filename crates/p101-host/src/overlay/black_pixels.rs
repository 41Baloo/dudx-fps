use glam::IVec2;

/// Which pixels of a picture are black instead of white, because the game is bright behind them.
pub struct BlackPixels {
    /// In row order.
    pub is_black: Vec<bool>,
    size: IVec2,
    blur_radius: usize,
}

impl BlackPixels {
    pub fn new(size: IVec2, scale: f32) -> Self {
        const BLUR_RADIUS: f32 = 6.0;
        Self {
            is_black: vec![false; size.element_product() as usize],
            size,
            blur_radius: (BLUR_RADIUS * scale) as usize,
        }
    }

    /// Adapts to the background, given as `0xRRGGBB` in row order. Where it is of medium brightness, a pixel
    /// keeps its color, so that it does not flicker. Returns whether any pixel has changed.
    pub fn update(&mut self, background: &[u32]) -> bool {
        const BLACK_FROM: u32 = 160;
        const WHITE_BELOW: u32 = 135;
        let brightness = |pixel: &u32| {
            let [blue, green, red, _] = pixel.to_le_bytes().map(u32::from);
            (2 * red + 5 * green + blue) / 8
        };
        let brightness: Vec<u32> = background.iter().map(brightness).collect();
        let columns = self.blur_rows(&brightness, self.size.x as usize);
        let blurred = self.blur_rows(&columns, self.size.y as usize);
        let mut has_changed = false;
        for (is_black, brightness) in self.is_black.iter_mut().zip(blurred) {
            let limit = if *is_black { WHITE_BELOW } else { BLACK_FROM };
            let is_bright = brightness >= limit;
            has_changed |= *is_black != is_bright;
            *is_black = is_bright;
        }
        has_changed
    }

    /// Averages each value with its neighbors in the row. Returns the result transposed, so that a second call blurs
    /// the columns.
    fn blur_rows(&self, values: &[u32], width: usize) -> Vec<u32> {
        let average = |neighbors: &[u32]| neighbors.iter().sum::<u32>() / neighbors.len() as u32;
        let near =
            |x: usize| x.saturating_sub(self.blur_radius)..width.min(x + self.blur_radius + 1);
        (0..width)
            .flat_map(|x| values.chunks(width).map(move |row| average(&row[near(x)])))
            .collect()
    }
}
