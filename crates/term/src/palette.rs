use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use egui::Color32;

pub const BACKGROUND: Color32 = Color32::from_rgb(0x15, 0x17, 0x1c);
const FOREGROUND: Color32 = Color32::from_rgb(0xd7, 0xda, 0xe0);
pub const CURSOR: Color32 = Color32::from_rgb(0xe6, 0xb4, 0x73);
pub const SELECTION: Color32 = Color32::from_rgb(0x2f, 0x3b, 0x52);

const ANSI: [Color32; 16] = [
    Color32::from_rgb(0x2a, 0x2e, 0x37),
    Color32::from_rgb(0xe0, 0x6c, 0x75),
    Color32::from_rgb(0x8f, 0xc3, 0x7a),
    Color32::from_rgb(0xe0, 0xb8, 0x6c),
    Color32::from_rgb(0x6c, 0xa8, 0xe8),
    Color32::from_rgb(0xc1, 0x83, 0xd9),
    Color32::from_rgb(0x5c, 0xb8, 0xc2),
    Color32::from_rgb(0xc3, 0xc8, 0xd1),
    Color32::from_rgb(0x6b, 0x72, 0x80),
    Color32::from_rgb(0xf0, 0x86, 0x8e),
    Color32::from_rgb(0xa9, 0xd8, 0x95),
    Color32::from_rgb(0xf0, 0xcd, 0x8a),
    Color32::from_rgb(0x8d, 0xbe, 0xf2),
    Color32::from_rgb(0xd5, 0xa0, 0xe8),
    Color32::from_rgb(0x7d, 0xd0, 0xd9),
    Color32::from_rgb(0xf2, 0xf4, 0xf8),
];

pub fn resolve(color: Color, overrides: &Colors) -> Color32 {
    let index = match color {
        Color::Spec(rgb) => return from_rgb(rgb),
        Color::Indexed(i) => i as usize,
        Color::Named(named) => named as usize,
    };
    overrides[index].map_or_else(|| indexed(index), from_rgb)
}

pub fn indexed_rgb(index: usize) -> Rgb {
    let c = indexed(index);
    Rgb { r: c.r(), g: c.g(), b: c.b() }
}

fn from_rgb(c: Rgb) -> Color32 {
    Color32::from_rgb(c.r, c.g, c.b)
}

fn dim(c: Color32) -> Color32 {
    let scale = |v: u8| (v as u16 * 2 / 3) as u8;
    Color32::from_rgb(scale(c.r()), scale(c.g()), scale(c.b()))
}

fn indexed(index: usize) -> Color32 {
    const DIM_FIRST: usize = NamedColor::DimBlack as usize;
    const DIM_LAST: usize = NamedColor::DimWhite as usize;
    match index {
        0..=15 => ANSI[index],
        // 6x6x6 colour cube.
        16..=231 => {
            let i = index - 16;
            let level = |v: usize| if v == 0 { 0 } else { (55 + v * 40) as u8 };
            Color32::from_rgb(level(i / 36), level(i / 6 % 6), level(i % 6))
        }
        232..=255 => Color32::from_gray((8 + (index - 232) * 10) as u8),
        DIM_FIRST..=DIM_LAST => dim(ANSI[index - DIM_FIRST]),
        i if i == NamedColor::Background as usize => BACKGROUND,
        i if i == NamedColor::Cursor as usize => CURSOR,
        i if i == NamedColor::DimForeground as usize => dim(FOREGROUND),
        _ => FOREGROUND,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_cube_matches_xterm() {
        assert_eq!(indexed(16), Color32::from_rgb(0, 0, 0));
        assert_eq!(indexed(208), Color32::from_rgb(255, 135, 0));
        assert_eq!(indexed(231), Color32::from_rgb(255, 255, 255));
        assert_eq!(indexed(255), Color32::from_gray(238));
    }
}
