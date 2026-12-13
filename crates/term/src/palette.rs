use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use egui::Color32;

/// Terminal colours. The app picks one to match its own theme.
#[derive(Debug, PartialEq)]
pub struct Scheme {
    pub background: Color32,
    pub foreground: Color32,
    pub cursor: Color32,
    pub selection: Color32,
    pub ansi: [Color32; 16],
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub static DARK: Scheme = Scheme {
    background: hex(0x14161b),
    foreground: hex(0xd7dae0),
    cursor: hex(0xe9b872),
    selection: hex(0x2f3b52),
    ansi: [
        hex(0x2a2e37),
        hex(0xe06c75),
        hex(0x8fc37a),
        hex(0xe0b86c),
        hex(0x6ca8e8),
        hex(0xc183d9),
        hex(0x5cb8c2),
        hex(0xc3c8d1),
        hex(0x6b7280),
        hex(0xf0868e),
        hex(0xa9d895),
        hex(0xf0cd8a),
        hex(0x8dbef2),
        hex(0xd5a0e8),
        hex(0x7dd0d9),
        hex(0xf2f4f8),
    ],
};

pub static LIGHT: Scheme = Scheme {
    background: hex(0xfbfaf7),
    foreground: hex(0x2b2e36),
    cursor: hex(0xb4690e),
    selection: hex(0xd9e2f2),
    ansi: [
        hex(0x2b2e36),
        hex(0xb3303b),
        hex(0x3f7d2a),
        hex(0x8f6200),
        hex(0x1f62ab),
        hex(0x8a3fa6),
        hex(0x11707c),
        hex(0x6a6f7a),
        hex(0x7d828d),
        hex(0xcc3d49),
        hex(0x4c9334),
        hex(0xa87400),
        hex(0x2b78cc),
        hex(0xa24fc0),
        hex(0x178896),
        hex(0x14161b),
    ],
};

impl Scheme {
    pub fn resolve(&self, color: Color, overrides: &Colors) -> Color32 {
        let index = match color {
            Color::Spec(rgb) => return from_rgb(rgb),
            Color::Indexed(i) => i as usize,
            Color::Named(named) => named as usize,
        };
        overrides[index].map_or_else(|| self.indexed(index), from_rgb)
    }

    pub fn indexed_rgb(&self, index: usize) -> Rgb {
        let c = self.indexed(index);
        Rgb { r: c.r(), g: c.g(), b: c.b() }
    }

    fn indexed(&self, index: usize) -> Color32 {
        const DIM_FIRST: usize = NamedColor::DimBlack as usize;
        const DIM_LAST: usize = NamedColor::DimWhite as usize;
        match index {
            0..=15 => self.ansi[index],
            // 6x6x6 colour cube.
            16..=231 => {
                let i = index - 16;
                let level = |v: usize| if v == 0 { 0 } else { (55 + v * 40) as u8 };
                Color32::from_rgb(level(i / 36), level(i / 6 % 6), level(i % 6))
            }
            232..=255 => Color32::from_gray((8 + (index - 232) * 10) as u8),
            DIM_FIRST..=DIM_LAST => self.ansi[index - DIM_FIRST].lerp_to_gamma(self.background, 0.35),
            i if i == NamedColor::Background as usize => self.background,
            i if i == NamedColor::Cursor as usize => self.cursor,
            i if i == NamedColor::DimForeground as usize => self.foreground.lerp_to_gamma(self.background, 0.35),
            _ => self.foreground,
        }
    }
}

fn from_rgb(c: Rgb) -> Color32 {
    Color32::from_rgb(c.r, c.g, c.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_cube_matches_xterm() {
        assert_eq!(DARK.indexed(16), Color32::from_rgb(0, 0, 0));
        assert_eq!(DARK.indexed(208), Color32::from_rgb(255, 135, 0));
        assert_eq!(DARK.indexed(231), Color32::from_rgb(255, 255, 255));
        assert_eq!(DARK.indexed(255), Color32::from_gray(238));
    }

    /// WCAG contrast of every text colour against its background.
    #[test]
    fn text_colours_are_readable() {
        let luminance = |c: Color32| {
            let [r, g, b, _] = egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let contrast = |a, b| {
            let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
            f32::max(a / b, b / a)
        };
        for scheme in [&DARK, &LIGHT] {
            assert!(contrast(scheme.foreground, scheme.background) > 7.0);
            assert!(contrast(scheme.foreground, scheme.selection) > 4.5);
            // Black on dark and white on light are backgrounds in practice.
            let text = if scheme == &DARK { &scheme.ansi[1..] } else { &scheme.ansi[..] };
            for (index, color) in text.iter().enumerate() {
                let c = contrast(*color, scheme.background);
                assert!(c > 3.0, "colour {index} of {:?}: {c}", scheme.background);
            }
        }
    }
}
