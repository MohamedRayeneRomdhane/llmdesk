//! Everything that stands around, drawn in code.

use crate::canvas::{CLEAR, Canvas, Color, darker, lighter, mix, noise};

const OUTLINE: Color = 0x2a2233;
const WOOD: Color = 0xc08a5a;
const LIGHT_WOOD: Color = 0xdcae7c;
const METAL: Color = 0x8f96a8;

pub fn floor(canvas: &mut Canvas, top: i32) {
    const PLANK: i32 = 8;
    for row in 0..(canvas.height - top) / PLANK + 1 {
        let y = top + row * PLANK;
        let mut x = -((noise(row, 7) % 40) as i32);
        while x < canvas.width {
            let length = 34 + (noise(row, x) % 26) as i32;
            let wood = mix(0xbf9268, 0xcda27a, noise(x, row) % 256);
            canvas.rect(x, y, length, PLANK, wood);
            canvas.rect(x, y, length, 1, lighter(wood, 7));
            canvas.rect(x, y + PLANK - 1, length, 1, darker(wood, 10));
            canvas.rect(x + length - 1, y, 1, PLANK, darker(wood, 13));
            for knot in 0..2 {
                let at = (noise(x + knot, row * 31) % length.max(1) as u32) as i32;
                canvas.rect(x + at, y + 3 + knot, 5, 1, darker(wood, 4));
            }
            x += length;
        }
    }
}

pub fn wall(canvas: &mut Canvas, height: i32) {
    let paint = 0x5f7f8c;
    canvas.rect(0, 0, canvas.width, height, paint);
    for x in (0..canvas.width).step_by(12) {
        canvas.rect(x, 4, 6, height - 12, lighter(paint, 4));
    }
    canvas.rect(0, 0, canvas.width, 3, 0x39414f);
    canvas.rect(0, 3, canvas.width, 1, lighter(paint, 22));
    canvas.rect(0, height - 9, canvas.width, 9, 0xe9dfcf);
    canvas.rect(0, height - 9, canvas.width, 1, 0xffffff);
    canvas.rect(0, height - 2, canvas.width, 2, 0xb7a893);
    // Where the wall meets the floor it is darker.
    canvas.tint(0, height, canvas.width, 3, 0x1a1420, 70);
}

pub fn rug(canvas: &mut Canvas, x: i32, y: i32, width: i32, height: i32, color: Color) {
    canvas.panel(x, y, width, height, color, darker(color, 30));
    canvas.panel(x + 3, y + 3, width - 6, height - 6, lighter(color, 10), lighter(color, 45));
    for at in (x + 10..x + width - 10).step_by(12) {
        for row in (y + 10..y + height - 8).step_by(10) {
            canvas.rect(at, row, 3, 1, lighter(color, 40));
            canvas.rect(at + 1, row - 1, 1, 3, lighter(color, 40));
        }
    }
    for at in (y + 2..y + height - 2).step_by(2) {
        canvas.rect(x - 2, at, 2, 1, 0xe9dfcf);
        canvas.rect(x + width, at, 2, 1, 0xe9dfcf);
    }
}

pub const DESK: (i32, i32) = (34, 32);
/// The part of a monitor that shows something, inside the picture of a desk.
pub const SCREEN: (i32, i32, i32, i32) = (10, 3, 14, 9);

pub fn desk(number: i32) -> Canvas {
    let mut canvas = Canvas::new(DESK.0, DESK.1, CLEAR);
    // Legs and front, then the top.
    canvas.rect(1, 25, 3, 7, darker(WOOD, 35));
    canvas.rect(30, 25, 3, 7, darker(WOOD, 35));
    canvas.panel(0, 14, 34, 14, LIGHT_WOOD, OUTLINE);
    canvas.rect(1, 15, 32, 1, lighter(LIGHT_WOOD, 35));
    canvas.rect(1, 24, 32, 3, darker(WOOD, 12));
    canvas.rect(1, 23, 32, 1, darker(LIGHT_WOOD, 14));
    // The monitor.
    canvas.rect(15, 13, 4, 4, darker(METAL, 30));
    canvas.rect(12, 16, 10, 2, METAL);
    canvas.panel(SCREEN.0 - 2, SCREEN.1 - 2, SCREEN.2 + 4, SCREEN.3 + 4, 0x3a4052, OUTLINE);
    canvas.rect(SCREEN.0, SCREEN.1, SCREEN.2, SCREEN.3, 0x161a28);
    canvas.rect(SCREEN.0 + 1, SCREEN.1 + 1, 4, 1, 0x2c3348);
    // Keyboard, and something personal.
    canvas.rect(11, 20, 12, 3, 0xd9dce6);
    canvas.rect(12, 21, 10, 1, 0xa9afc0);
    match noise(number, 3) % 5 {
        0 => {
            canvas.panel(26, 17, 5, 5, 0xe8e4da, OUTLINE);
            canvas.rect(27, 17, 3, 1, 0x5a3a28);
        }
        1 => {
            canvas.rect(26, 18, 5, 4, 0xc8694e);
            canvas.rect(26, 14, 5, 4, 0x4f9d63);
            canvas.rect(27, 12, 1, 3, 0x6fbf7d);
            canvas.rect(29, 13, 1, 3, 0x6fbf7d);
        }
        2 => {
            canvas.rect(25, 19, 7, 3, 0x7a6fd0);
            canvas.rect(25, 17, 6, 2, 0xe0b563);
            canvas.rect(26, 16, 6, 1, 0xc8694e);
        }
        3 => {
            canvas.rect(27, 14, 1, 7, METAL);
            canvas.rect(25, 13, 5, 2, 0xe0b563);
            canvas.rect(26, 21, 3, 1, darker(METAL, 20));
        }
        _ => canvas.panel(25, 17, 6, 5, 0xf6f1e4, 0xcabfa6),
    }
    if noise(number, 9).is_multiple_of(2) {
        canvas.rect(3, 18, 6, 5, 0xf6f1e4);
        canvas.rect(4, 19, 4, 1, 0x9aa1b5);
        canvas.rect(4, 21, 3, 1, 0x9aa1b5);
    } else {
        canvas.panel(3, 17, 4, 5, 0x5b8def, OUTLINE);
    }
    canvas
}

pub fn chair() -> Canvas {
    let mut canvas = Canvas::new(14, 13, CLEAR);
    let cloth = 0x47506b;
    canvas.rect(6, 8, 2, 4, darker(METAL, 35));
    canvas.rect(3, 11, 8, 1, darker(METAL, 45));
    canvas.rect(2, 12, 2, 1, OUTLINE);
    canvas.rect(10, 12, 2, 1, OUTLINE);
    canvas.panel(1, 0, 12, 8, cloth, OUTLINE);
    canvas.rect(3, 1, 8, 1, lighter(cloth, 25));
    canvas.rect(3, 6, 8, 1, darker(cloth, 25));
    canvas
}

pub fn bookshelf(number: i32) -> Canvas {
    const BOOKS: [Color; 7] = [0xc8694e, 0x5b8def, 0xe0b563, 0x4f9d63, 0x7a6fd0, 0xe9dfcf, 0xa8434b];
    let mut canvas = Canvas::new(32, 46, CLEAR);
    canvas.panel(0, 0, 32, 46, WOOD, OUTLINE);
    canvas.rect(1, 1, 30, 1, lighter(WOOD, 25));
    for shelf in 0..4 {
        let y = 3 + shelf * 10;
        canvas.rect(3, y, 26, 8, darker(WOOD, 55));
        let mut x = 3;
        while x < 28 {
            let pick = noise(x + shelf * 40, number);
            let (width, height) = (2 + (pick % 3) as i32, 5 + (pick / 7 % 3) as i32);
            if !pick.is_multiple_of(6) && x + width <= 29 {
                let color = BOOKS[(pick / 64) as usize % BOOKS.len()];
                canvas.rect(x, y + 8 - height, width, height, color);
                canvas.rect(x, y + 8 - height, 1, height, lighter(color, 22));
                canvas.rect(x, y + 10 - height, width, 1, darker(color, 25));
            }
            x += width;
        }
        canvas.rect(3, y + 8, 26, 1, lighter(WOOD, 12));
    }
    canvas.rect(3, 43, 26, 2, darker(WOOD, 25));
    canvas
}

/// Where the small lamps of a server blink, inside its picture.
pub fn server_lamps() -> impl Iterator<Item = (i32, i32)> {
    (0..6).flat_map(|row| (0..3).map(move |lamp| (4 + lamp * 3, 7 + row * 6)))
}

pub fn server() -> Canvas {
    let mut canvas = Canvas::new(22, 46, CLEAR);
    canvas.panel(0, 0, 22, 46, 0x2b3145, OUTLINE);
    canvas.rect(1, 1, 20, 1, 0x566080);
    for row in 0..6 {
        let y = 4 + row * 6;
        canvas.rect(2, y, 18, 5, 0x1a1f30);
        canvas.rect(2, y, 18, 1, 0x3a4260);
        for slot in 0..4 {
            canvas.rect(13 + slot * 2 - 1, y + 2, 1, 2, 0x3a4260);
        }
    }
    canvas.rect(2, 41, 18, 3, 0x20263a);
    canvas
}

pub fn sofa() -> Canvas {
    let mut canvas = Canvas::new(56, 28, CLEAR);
    let cloth = 0x6c8f7e;
    canvas.panel(2, 0, 52, 18, cloth, OUTLINE);
    canvas.rect(4, 1, 48, 2, lighter(cloth, 20));
    for seat in 0..3 {
        canvas.panel(5 + seat * 15, 12, 16, 10, lighter(cloth, 10), darker(cloth, 32));
        canvas.rect(7 + seat * 15, 13, 12, 1, lighter(cloth, 28));
    }
    canvas.rect(3, 21, 50, 4, darker(cloth, 25));
    canvas.panel(0, 7, 7, 19, cloth, OUTLINE);
    canvas.panel(49, 7, 7, 19, cloth, OUTLINE);
    canvas.rect(1, 8, 5, 2, lighter(cloth, 22));
    canvas.rect(50, 8, 5, 2, lighter(cloth, 22));
    canvas.panel(9, 7, 8, 8, 0xe0b563, darker(0xe0b563, 35));
    canvas
}

pub fn low_table() -> Canvas {
    let mut canvas = Canvas::new(40, 17, CLEAR);
    canvas.rect(3, 11, 3, 6, darker(WOOD, 40));
    canvas.rect(34, 11, 3, 6, darker(WOOD, 40));
    canvas.panel(0, 2, 40, 12, WOOD, OUTLINE);
    canvas.rect(1, 3, 38, 1, lighter(WOOD, 30));
    canvas.rect(1, 11, 38, 2, darker(WOOD, 20));
    canvas.rect(6, 5, 9, 5, 0xf6f1e4);
    canvas.rect(7, 6, 5, 1, 0xc8694e);
    canvas.rect(7, 8, 7, 1, 0x9aa1b5);
    canvas.panel(26, 4, 5, 5, 0xe8e4da, OUTLINE);
    canvas.rect(27, 4, 3, 1, 0x5a3a28);
    canvas
}

/// Where the coffee steams, inside the picture of the counter.
pub const STEAM: (i32, i32) = (12, 9);

pub fn coffee() -> Canvas {
    let mut canvas = Canvas::new(50, 34, CLEAR);
    canvas.panel(0, 13, 50, 21, 0xe9dfcf, OUTLINE);
    canvas.rect(1, 14, 48, 5, lighter(LIGHT_WOOD, 15));
    canvas.rect(1, 19, 48, 1, darker(LIGHT_WOOD, 30));
    for door in 0..3 {
        canvas.panel(2 + door * 16, 21, 14, 11, 0xdccfba, 0xb7a893);
        canvas.rect(13 + door * 16, 26, 1, 2, darker(METAL, 20));
    }
    // The machine.
    canvas.panel(4, 1, 17, 16, 0x4a5167, OUTLINE);
    canvas.rect(5, 2, 15, 2, 0x707a96);
    canvas.rect(8, 8, 9, 7, 0x1c2030);
    canvas.rect(11, 8, 3, 2, METAL);
    canvas.rect(10, 12, 5, 3, 0xe8e4da);
    canvas.dot(6, 5, 0xd97757);
    canvas.dot(8, 5, 0x6fbf7d);
    for cup in 0..3 {
        canvas.rect(25 + cup * 5, 13, 4, 4, [0xc8694e, 0xe8e4da, 0x5b8def][cup as usize]);
        canvas.rect(25 + cup * 5, 13, 4, 1, OUTLINE);
    }
    canvas.rect(42, 12, 5, 5, 0xc8694e);
    canvas.rect(41, 5, 3, 7, 0x4f9d63);
    canvas.rect(45, 4, 2, 8, 0x6fbf7d);
    canvas.rect(43, 2, 2, 10, 0x5fae70);
    canvas
}

pub fn round_table() -> Canvas {
    let mut canvas = Canvas::new(36, 24, CLEAR);
    canvas.rect(16, 14, 4, 8, darker(WOOD, 40));
    canvas.rect(11, 21, 14, 2, darker(WOOD, 50));
    for (inset, y, height, color) in [(0, 4, 8, OUTLINE), (1, 5, 6, LIGHT_WOOD)] {
        canvas.rect(3 + inset, y - 3, 30 - 2 * inset, height + 6, color);
        canvas.rect(inset, y, 36 - 2 * inset, height, color);
        canvas.rect(1 + inset, y - 2, 34 - 2 * inset, height + 4, color);
    }
    canvas.rect(5, 3, 26, 1, lighter(LIGHT_WOOD, 30));
    canvas.rect(3, 13, 30, 1, darker(WOOD, 15));
    canvas.panel(9, 5, 11, 6, 0x2b3145, OUTLINE);
    canvas.rect(10, 6, 9, 4, 0x7ec8f2);
    canvas.rect(24, 6, 4, 4, 0xc8694e);
    canvas
}

/// What stands behind someone on the phone, and what stands in front.
pub fn booth() -> (Canvas, Canvas) {
    let red = 0xb5483f;
    let mut back = Canvas::new(30, 50, CLEAR);
    back.panel(0, 0, 30, 49, red, OUTLINE);
    back.rect(3, 9, 24, 37, 0x37405a);
    back.rect(4, 10, 22, 12, 0x4d5a7c);
    back.panel(20, 18, 6, 9, 0x1c2030, OUTLINE);
    back.rect(3, 45, 24, 3, darker(red, 45));
    let mut front = Canvas::new(30, 50, CLEAR);
    front.rect(0, 1, 3, 48, red);
    front.rect(27, 1, 3, 48, red);
    front.rect(0, 1, 1, 48, OUTLINE);
    front.rect(29, 1, 1, 48, OUTLINE);
    front.rect(1, 0, 28, 9, red);
    front.rect(1, 0, 28, 1, OUTLINE);
    front.rect(1, 1, 28, 1, lighter(red, 30));
    front.rect(4, 3, 22, 4, 0xfbe9c6);
    for letter in 0..5 {
        front.rect(6 + letter * 4, 4, 2, 2, 0x8a3a33);
    }
    for glint in 0..5 {
        front.dot(5 + glint, 17 - glint, 0xc4d4f0);
        front.dot(5 + glint, 20 - glint, 0xc4d4f0);
    }
    (back, front)
}

pub fn plant(number: i32) -> Canvas {
    let mut canvas = Canvas::new(18, 30, CLEAR);
    canvas.panel(4, 20, 10, 10, 0xc8694e, OUTLINE);
    canvas.rect(5, 21, 8, 2, lighter(0xc8694e, 20));
    let leaf = [0x4f9d63, 0x5fae70, 0x3f8a5c][noise(number, 2) as usize % 3];
    for (x, y, radius) in [(9, 13, 5), (5, 10, 4), (13, 9, 4), (9, 5, 4), (4, 15, 3), (14, 15, 3)] {
        canvas.disc(x, y, radius, darker(leaf, 30));
    }
    for (x, y, radius) in [(9, 12, 4), (5, 9, 3), (13, 8, 3), (9, 4, 3)] {
        canvas.disc(x, y, radius, leaf);
        canvas.rect(x - 1, y - radius + 1, 2, 2, lighter(leaf, 30));
    }
    canvas.rect(8, 16, 2, 4, 0x5a3a28);
    canvas
}

pub fn whiteboard() -> Canvas {
    let mut canvas = Canvas::new(44, 26, CLEAR);
    canvas.panel(0, 0, 44, 25, 0xf4f6fa, METAL);
    let line = |canvas: &mut Canvas, x, y, width, color| canvas.rect(x, y, width, 1, color);
    line(&mut canvas, 4, 4, 14, 0xc8694e);
    for row in 0..4 {
        line(&mut canvas, 4, 8 + row * 4, 9 + (noise(row, 5) % 9) as i32, 0x8f96a8);
    }
    canvas.panel(25, 5, 7, 5, 0xf4f6fa, 0x5b8def);
    canvas.panel(34, 14, 7, 5, 0xf4f6fa, 0x4f9d63);
    canvas.rect(28, 10, 1, 7, 0x5a6072);
    canvas.rect(28, 16, 6, 1, 0x5a6072);
    canvas.rect(6, 24, 12, 2, METAL);
    canvas.rect(8, 23, 4, 1, 0xc8694e);
    canvas
}

/// The frame of a door, and how far its leaf is open from 0 to 1.
pub fn door(open: f32) -> Canvas {
    let mut canvas = Canvas::new(28, 43, CLEAR);
    canvas.rect(0, 0, 28, 43, 0xe9dfcf);
    canvas.rect(0, 0, 28, 1, 0xffffff);
    canvas.rect(3, 3, 22, 40, 0x231d2c);
    let width = 22 - (open * 17.0) as i32;
    let wood = 0x9a6a45;
    canvas.rect(3, 3, width, 40, wood);
    if width > 12 {
        canvas.panel(6, 6, width - 6, 14, 0x9ec4d8, darker(wood, 35));
        canvas.panel(6, 23, width - 6, 16, lighter(wood, 10), darker(wood, 35));
    }
    canvas.rect(width, 22, 2, 3, 0xe0b563);
    canvas
}

/// A lamp that hangs from the ceiling.
pub fn lamp(on: bool) -> Canvas {
    let mut canvas = Canvas::new(22, 16, CLEAR);
    canvas.rect(10, 0, 2, 7, 0x2a2233);
    let shade = 0xd08a3e;
    for row in 0..5 {
        canvas.rect(8 - row * 2, 6 + row, 6 + row * 4, 1, if row == 0 { lighter(shade, 25) } else { shade });
    }
    canvas.rect(0, 11, 22, 1, darker(shade, 35));
    canvas.rect(7, 12, 8, 2, if on { 0xfff3c4 } else { 0x6b6670 });
    canvas.rect(8, 14, 6, 1, if on { 0xffe08a } else { 0x55505c });
    canvas
}

pub fn switch(on: bool) -> Canvas {
    let mut canvas = Canvas::new(8, 10, CLEAR);
    canvas.panel(0, 0, 8, 10, 0xf6f1e4, 0xa89c88);
    canvas.rect(3, if on { 2 } else { 5 }, 2, 3, if on { 0xe0a13c } else { 0x7a7486 });
    canvas
}

pub const WINDOW: (i32, i32) = (44, 34);
/// The glass, inside the picture of a window.
pub const GLASS: (i32, i32, i32, i32) = (3, 3, 38, 26);

/// The frame without the glass. An open one shows its lower half pushed up.
pub fn window(open: f32) -> Canvas {
    let mut canvas = Canvas::new(WINDOW.0, WINDOW.1, CLEAR);
    let paint = 0xf1e9da;
    canvas.rect(0, 0, 44, 31, paint);
    canvas.rect(0, 0, 44, 1, 0xffffff);
    canvas.rect(GLASS.0, GLASS.1, GLASS.2, GLASS.3, CLEAR);
    canvas.rect(21, 3, 2, 13, paint);
    let sash = 16 - (open * 11.0) as i32;
    canvas.rect(3, sash, 38, 2, paint);
    if open < 0.5 {
        canvas.rect(21, sash, 2, 29 - sash, paint);
    }
    canvas.rect(0, 29, 44, 3, darker(paint, 8));
    canvas.rect(0, 32, 44, 2, darker(paint, 30));
    canvas
}

/// One side of a curtain. `sway` is how far the wind moves its lower end.
pub fn curtain(sway: f32) -> Canvas {
    let mut canvas = Canvas::new(20, 36, CLEAR);
    let cloth = 0xc9705c;
    for y in 0..34 {
        let drop = y as f32 / 33.0;
        let shift = (sway * drop * drop * 9.0) as i32;
        for x in 0..9 {
            let fold = if (x + shift / 2) % 4 == 0 { darker(cloth, 22) } else { cloth };
            let fold = if (x + shift / 2) % 4 == 2 { lighter(cloth, 12) } else { fold };
            canvas.dot(x + shift, y + 1, fold);
        }
        canvas.dot(shift + 9, y + 1, darker(cloth, 35));
    }
    canvas.rect(0, 0, 11, 2, 0x8a6a3c);
    canvas
}

/// Round, with the hands at this time.
pub fn clock(hours: f32) -> Canvas {
    let mut canvas = Canvas::new(17, 17, CLEAR);
    canvas.disc(8, 8, 8, OUTLINE);
    canvas.disc(8, 8, 7, 0xe0b563);
    canvas.disc(8, 8, 6, 0xfdfaf2);
    for (x, y) in [(8, 3), (13, 8), (8, 13), (3, 8)] {
        canvas.dot(x, y, 0x8f96a8);
    }
    let mut hand = |turn: f32, length: f32, color: Color| {
        let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
        for step in 0..=(length * 2.0) as i32 {
            let at = step as f32 / 2.0;
            canvas.dot((8.5 + sin * at) as i32, (8.5 - cos * at) as i32, color);
        }
    };
    hand(hours / 12.0, 3.0, OUTLINE);
    hand(hours, 5.0, 0xb5483f);
    canvas
}
