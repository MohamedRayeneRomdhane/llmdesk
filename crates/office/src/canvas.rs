//! A small picture to paint pixel art on.

/// Red, green and blue as `0xRRGGBB`.
pub type Color = u32;

/// Marks pixels of a sprite that show what is behind it.
pub const CLEAR: Color = 0xff00_0000;

/// How bright each colour channel is, where 256 leaves it as it is.
pub type Light = [u16; 3];

pub const FULL: Light = [256; 3];

#[derive(Clone, Default)]
pub struct Canvas {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<Color>,
}

impl Canvas {
    pub fn new(width: i32, height: i32, color: Color) -> Self {
        Self { width, height, pixels: vec![color; (width * height) as usize] }
    }

    /// Nothing happens outside of the picture.
    pub fn dot(&mut self, x: i32, y: i32, color: Color) {
        if x >= 0 && y >= 0 && x < self.width && y < self.height {
            self.pixels[(y * self.width + x) as usize] = color;
        }
    }

    pub fn at(&self, x: i32, y: i32) -> Color {
        if x >= 0 && y >= 0 && x < self.width && y < self.height {
            self.pixels[(y * self.width + x) as usize]
        } else {
            CLEAR
        }
    }

    pub fn rect(&mut self, x: i32, y: i32, width: i32, height: i32, color: Color) {
        let (left, right) = (x.max(0), (x + width).min(self.width));
        for y in y.max(0)..(y + height).min(self.height) {
            if left < right {
                let row = (y * self.width) as usize;
                self.pixels[row + left as usize..row + right as usize].fill(color);
            }
        }
    }

    /// A box with an outline and cut corners.
    pub fn panel(&mut self, x: i32, y: i32, width: i32, height: i32, fill: Color, outline: Color) {
        self.rect(x + 1, y, width - 2, height, outline);
        self.rect(x, y + 1, width, height - 2, outline);
        self.rect(x + 1, y + 1, width - 2, height - 2, fill);
    }

    /// Lets what is behind shine through. `share` is out of 256.
    pub fn tint(&mut self, x: i32, y: i32, width: i32, height: i32, color: Color, share: u32) {
        for y in y.max(0)..(y + height).min(self.height) {
            for x in x.max(0)..(x + width).min(self.width) {
                let pixel = &mut self.pixels[(y * self.width + x) as usize];
                *pixel = mix(*pixel, color, share);
            }
        }
    }

    pub fn disc(&mut self, x: i32, y: i32, radius: i32, color: Color) {
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dy * dy <= radius * radius + radius / 2 {
                    self.dot(x + dx, y + dy, color);
                }
            }
        }
    }

    /// Paints `sprite` with its top left corner at `x`, `y`.
    pub fn blit(&mut self, sprite: &Canvas, x: i32, y: i32, mirrored: bool, light: Light) {
        for row in 0..sprite.height {
            let target = y + row;
            if target < 0 || target >= self.height {
                continue;
            }
            for column in 0..sprite.width {
                let from = if mirrored { sprite.width - 1 - column } else { column };
                let color = sprite.pixels[(row * sprite.width + from) as usize];
                let target_x = x + column;
                if color != CLEAR && target_x >= 0 && target_x < self.width {
                    self.pixels[(target * self.width + target_x) as usize] = lit(color, light);
                }
            }
        }
    }
}

/// `share` of `b` out of 256.
pub fn mix(a: Color, b: Color, share: u32) -> Color {
    let channel = |shift: u32| {
        let (a, b) = ((a >> shift) & 255, (b >> shift) & 255);
        ((a * (256 - share) + b * share) >> 8) << shift
    };
    channel(16) | channel(8) | channel(0)
}

pub fn lit(color: Color, light: Light) -> Color {
    let channel = |shift: u32, light: u16| ((((color >> shift) & 255) * u32::from(light)) >> 8).min(255) << shift;
    channel(16, light[0]) | channel(8, light[1]) | channel(0, light[2])
}

pub fn darker(color: Color, percent: u32) -> Color {
    mix(color, 0x0a0c18, percent * 256 / 100)
}

pub fn lighter(color: Color, percent: u32) -> Color {
    mix(color, 0xffffff, percent * 256 / 100)
}

/// The same number for the same input, and unrelated ones for neighbours.
pub fn noise(a: i32, b: i32) -> u32 {
    let mut n = (a as u32).wrapping_mul(0x9e37_79b1) ^ (b as u32).wrapping_mul(0x85eb_ca77);
    n = (n ^ (n >> 15)).wrapping_mul(0x2c1b_3c6d);
    n = (n ^ (n >> 12)).wrapping_mul(0x297a_2d39);
    n ^ (n >> 15)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn painting_outside_is_harmless() {
        let mut canvas = Canvas::new(4, 4, 0);
        canvas.rect(-5, -5, 7, 7, 1);
        canvas.disc(3, 3, 9, 2);
        canvas.tint(-1, 2, 99, 99, 0xffffff, 128);
        canvas.blit(&Canvas::new(3, 3, 7), 3, -1, true, FULL);
        assert_eq!(canvas.at(3, 0), 7);
        assert_eq!(canvas.at(9, 9), CLEAR);
    }

    #[test]
    fn light_and_mixing_keep_channels_apart() {
        assert_eq!(lit(0x80ff40, FULL), 0x80ff40);
        assert_eq!(lit(0x8040ff, [512, 128, 0]), 0xff2000);
        assert_eq!(mix(0x000000, 0xffffff, 256), 0xffffff);
        assert_eq!(mix(0x123456, 0xffffff, 0), 0x123456);
    }
}
