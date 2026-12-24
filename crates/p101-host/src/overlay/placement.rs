use super::game_window::GameWindow;
use glam::{IVec2, Vec2};
use std::{fs, path::Path};

/// Where a window lies in the game's window, and how much the player has enlarged it.
#[derive(Clone, Copy)]
pub struct Placement {
    /// As a share of the free space: 0 is at the left or top edge, 1 at the right or bottom one.
    position: Vec2,
    pub scale: f32,
}

impl Placement {
    const SCALES: [f32; 3] = [1.0, 1.5, 2.0];

    pub const TOP_CENTER: Self = Self {
        position: Vec2::new(0.5, 0.0),
        scale: 1.0,
    };
    pub const BELOW_GAME_BUTTONS: Self = Self {
        position: Vec2::new(1.0, 0.119),
        scale: 1.0,
    };

    /// Returns the placement in the file, or `None` if there is no such file or it holds none.
    pub fn load(file: &Path) -> Option<Self> {
        let text = fs::read_to_string(file).ok()?;
        let numbers: Result<Vec<f32>, _> = text.split_whitespace().map(str::parse).collect();
        let [x, y, scale] = numbers.ok()?.try_into().ok()?;
        Self::SCALES.contains(&scale).then_some(Self {
            position: Vec2::new(x, y).clamp(Vec2::ZERO, Vec2::ONE),
            scale,
        })
    }

    pub fn save(self, file: &Path) {
        let (Vec2 { x, y }, scale) = (self.position, self.scale);
        if let Err(error) = fs::write(file, format!("{x} {y} {scale}")) {
            let name = file.file_name().unwrap_or_default().display();
            tracing::warn!("overlay: {name} not saved: {error}");
        }
    }

    /// Takes the next larger scale, or the smallest after the largest.
    pub fn use_next_scale(&mut self) {
        let larger = Self::SCALES.into_iter().find(|&scale| scale > self.scale);
        self.scale = larger.unwrap_or(Self::SCALES[0]);
    }

    /// Moves a window of this size to the place in the game's window that is nearest to this corner.
    pub fn move_to(&mut self, corner: IVec2, game_window: &GameWindow, size: IVec2) {
        let free = (game_window.area_size - size).max(IVec2::ONE);
        let position = (corner - game_window.area_corner).as_vec2() / free.as_vec2();
        self.position = position.clamp(Vec2::ZERO, Vec2::ONE);
    }

    /// Returns the upper left corner of a window of this size on the screen.
    pub fn corner(self, game_window: &GameWindow, size: IVec2) -> IVec2 {
        let free = (game_window.area_size - size).max(IVec2::ZERO);
        game_window.area_corner + (self.position * free.as_vec2()).round().as_ivec2()
    }
}
