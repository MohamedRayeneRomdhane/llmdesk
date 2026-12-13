//! Everyone's looks, drawn in code. People stand for conversations, small robots for their helpers.

use crate::canvas::{CLEAR, Canvas, Color, darker, lighter, noise};

pub const WIDTH: i32 = 16;
pub const HEIGHT: i32 = 23;

const OUTLINE: Color = 0x2a2233;

/// One letter per pixel: `o` outline, `h` hair and `H` its shine, `s` skin, `e` eyes, `m` cheeks,
/// `t` shirt and `T` its shade, `p` trousers, `b` shoes.
const FRONT: [&str; 17] = [
    "................",
    ".....oooooo.....",
    "....ohhhhhho....",
    "...ohhHHhhhho...",
    "...ohHhhhhhho...",
    "...ohhhhhhhho...",
    "...ohhsssshho...",
    "...ohssssssso...",
    "...osesssseso...",
    "...osesssseso...",
    "...osmssssmso...",
    "....osssssso....",
    "....oottttoo....",
    "...otttttttto...",
    "..otottttttoto..",
    "..otottttttoto..",
    "..osoTTTTTToso..",
];
const BACK: [&str; 17] = [
    "................",
    ".....oooooo.....",
    "....ohhhhhho....",
    "...ohhHHhhhho...",
    "...ohHhhhhhho...",
    "...ohhhhhhhho...",
    "...ohhhhhhhho...",
    "...ohhhhhhhho...",
    "...ohhhhhhhho...",
    "...ohhhhhhhho...",
    "...oshhhhhhso...",
    "....ohhhhhho....",
    "....oottttoo....",
    "...otttttttto...",
    "..otottttttoto..",
    "..otottttttoto..",
    "..osoTTTTTToso..",
];
/// Looks to the left.
const SIDE: [&str; 17] = [
    "................",
    ".....oooooo.....",
    "....ohhhhhho....",
    "...ohhHHhhhho...",
    "...ohhhhhhhho...",
    "...ohhhhhhhho...",
    "...osshhhhhho...",
    "...osssshhhho...",
    "...osessshhho...",
    "...osesshhhho...",
    "...osmssshho....",
    "....ossssso.....",
    ".....otttto.....",
    "....otttttto....",
    "....ottooTto....",
    "....ottotTto....",
    "....oTTosoTo....",
];
const STAND: [&str; 6] = [
    "...ooppppppoo...",
    "....oppppppo....",
    "....oppooppo....",
    "....oppooppo....",
    "....obboobbo....",
    ".....oo..oo.....",
];
const STEP: [&str; 6] = [
    "...ooppppppoo...",
    "....oppppppo....",
    "....oppoobbo....",
    "....oppo.oo.....",
    "....obbo........",
    ".....oo.........",
];
const SIDE_STAND: [&str; 6] = [
    "....oppppppo....",
    ".....oppppo.....",
    ".....oppppo.....",
    ".....oppppo.....",
    ".....obbbbo.....",
    "......oooo......",
];
const SIDE_STEP: [&str; 6] = [
    "....oppppppo....",
    "....opppoppo....",
    "...oppo..oppo...",
    "...oppo..oppo...",
    "...obbo..obbo...",
    "....oo....oo....",
];
/// Sitting, seen from the front.
const SEATED: [&str; 4] = ["...ooppppppoo...", "...opppooppo....", "...obbo.obbo....", "....oo...oo....."];
const ROBOT: [&str; 12] = [
    "......ee......",
    "......oo......",
    "...oooooooo...",
    "..otttttttto..",
    ".otTooooooTto.",
    ".otokkkkkkoto.",
    ".otokekkekoto.",
    ".otokekkekoto.",
    ".otokkkkkkoto.",
    ".ottooooootto.",
    "..oTTTTTTTTo..",
    "...oooooooo...",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Team {
    #[default]
    Claude,
    Gemini,
    Local,
}

impl Team {
    pub fn color(self) -> Color {
        match self {
            Self::Claude => 0xd97757,
            Self::Gemini => 0x5b8def,
            Self::Local => 0x4fae8b,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Facing {
    #[default]
    Down,
    Up,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pose {
    #[default]
    Standing,
    /// Which half of a step.
    Walking(bool),
    /// On the sofa.
    Seated,
    /// At a desk, seen from behind, with this hand moving.
    Typing(bool),
    /// Head on the desk.
    Asleep,
    /// Hand up, to be noticed.
    Calling(bool),
    OnThePhone,
    /// Held by the user.
    Carried,
}

pub struct Look {
    /// Front, back and side, each standing and with one foot forward.
    views: [[Canvas; 2]; 3],
    seated: Canvas,
    calling: [Canvas; 2],
    phone: Canvas,
    typing: [Canvas; 2],
    robot: Option<Canvas>,
}

impl Look {
    /// The same number always gives the same person.
    pub fn person(team: Team, number: u32) -> Self {
        const SKIN: [Color; 5] = [0xf6d2b3, 0xe8b58e, 0xcb8f65, 0x9c6543, 0x6f4630];
        const HAIR: [Color; 7] = [0x2d2230, 0x4a2f27, 0x7a4a2b, 0xb5733c, 0xe0b563, 0x8c8fa3, 0xa8434b];
        const TROUSERS: [Color; 4] = [0x39435c, 0x4d4a5e, 0x5c4a42, 0x2f4d4f];
        let pick = |salt: i32, count: usize| noise(number as i32, salt) as usize % count;
        let shirt = match pick(4, 3) {
            0 => team.color(),
            1 => lighter(team.color(), 18),
            _ => darker(team.color(), 16),
        };
        let skin = SKIN[pick(1, SKIN.len())];
        let palette = Palette { skin, hair: HAIR[pick(2, HAIR.len())], shirt, trousers: TROUSERS[pick(3, 4)] };
        let style = pick(5, 5);
        let top = |rows: &[&str], view: usize| {
            let mut canvas = Canvas::new(WIDTH, HEIGHT, CLEAR);
            palette.draw(&mut canvas, rows, 0);
            palette.style(&mut canvas, style, view);
            canvas
        };
        let whole = |rows: &[&str], view: usize, legs: &[&str]| {
            let mut canvas = top(rows, view);
            palette.draw(&mut canvas, legs, rows.len() as i32);
            canvas
        };
        let views = [
            [whole(&FRONT, 0, &STAND), whole(&FRONT, 0, &STEP)],
            [whole(&BACK, 1, &STAND), whole(&BACK, 1, &STEP)],
            [whole(&SIDE, 2, &SIDE_STAND), whole(&SIDE, 2, &SIDE_STEP)],
        ];
        let calling = [0, 1].map(|wave| {
            let mut canvas = views[0][0].clone();
            // The arm that hung down is up in the air now.
            canvas.rect(11, 14, 3, 3, CLEAR);
            canvas.rect(11, 14, 1, 3, OUTLINE);
            canvas.rect(12, 5, 3, 9, OUTLINE);
            canvas.rect(13, 7, 1, 6, shirt);
            canvas.dot(12, 13, shirt);
            canvas.rect(12 + wave, 3, 3, 4, OUTLINE);
            canvas.rect(13, 4, 1, 3, skin);
            canvas.dot(13 + wave, 4, skin);
            canvas
        });
        let mut phone = views[0][0].clone();
        phone.rect(11, 8, 3, 8, OUTLINE);
        phone.rect(12, 9, 1, 5, shirt);
        phone.rect(12, 7, 2, 3, skin);
        phone.rect(13, 6, 1, 5, 0x1c2030);
        let typing = [0, 1].map(|hand| {
            let mut canvas = top(&BACK, 1);
            // Both arms reach forward, and one hand is a little higher.
            for (index, x) in [2, 11].into_iter().enumerate() {
                let up = i32::from(index == hand);
                canvas.rect(x, 13, 3, 4, CLEAR);
                canvas.rect(x, 12 - up, 3, 5, OUTLINE);
                canvas.rect(x + 1, 13 - up, 1, 3, shirt);
                canvas.dot(x + 1, 12 - up, skin);
            }
            canvas
        });
        Self { seated: whole(&FRONT, 0, &SEATED), calling, phone, typing, views, robot: None }
    }

    pub fn robot(team: Team, number: u32) -> Self {
        let shirt = if noise(number as i32, 1).is_multiple_of(2) { 0xd7dbe6 } else { 0xb9c0d2 };
        let palette = Palette { skin: 0xffffff, hair: 0, shirt, trousers: 0 };
        let mut canvas = Canvas::new(14, 12, CLEAR);
        for (y, row) in ROBOT.iter().enumerate() {
            for (x, letter) in row.chars().enumerate() {
                let color = match letter {
                    'e' => lighter(team.color(), 25),
                    'k' => 0x1d2233,
                    letter => palette.color(letter),
                };
                if color != CLEAR {
                    canvas.dot(x as i32, y as i32, color);
                }
            }
        }
        // A stripe in the colour of its team.
        canvas.rect(3, 10, 8, 1, team.color());
        let mut look = Self::person(team, number);
        look.robot = Some(canvas);
        look
    }

    /// The picture to show, and whether to mirror it.
    pub fn sprite(&self, facing: Facing, pose: Pose) -> (&Canvas, bool) {
        if let Some(robot) = &self.robot {
            return (robot, false);
        }
        let view = match facing {
            Facing::Down => 0,
            Facing::Up => 1,
            Facing::Left | Facing::Right => 2,
        };
        match pose {
            Pose::Standing => (&self.views[view][0], facing == Facing::Right),
            Pose::Walking(step) if view == 2 => (&self.views[2][usize::from(step)], facing == Facing::Right),
            // The other foot is the same picture mirrored.
            Pose::Walking(step) => (&self.views[view][1], step),
            Pose::Seated => (&self.seated, false),
            Pose::Typing(hand) => (&self.typing[usize::from(hand)], false),
            Pose::Asleep => (&self.typing[0], false),
            Pose::Calling(wave) => (&self.calling[usize::from(wave)], false),
            Pose::OnThePhone => (&self.phone, false),
            Pose::Carried => (&self.calling[0], false),
        }
    }
}

struct Palette {
    skin: Color,
    hair: Color,
    shirt: Color,
    trousers: Color,
}

impl Palette {
    fn color(&self, letter: char) -> Color {
        match letter {
            'o' => OUTLINE,
            'h' => self.hair,
            'H' => lighter(self.hair, 28),
            's' => self.skin,
            'e' => 0x2b2735,
            'm' => crate::canvas::mix(self.skin, 0xe8686b, 90),
            't' => self.shirt,
            'T' => darker(self.shirt, 20),
            'p' => self.trousers,
            'b' => 0x3b2f36,
            _ => CLEAR,
        }
    }

    fn draw(&self, canvas: &mut Canvas, rows: &[&str], top: i32) {
        for (y, row) in rows.iter().enumerate() {
            for (x, letter) in row.chars().enumerate() {
                let color = self.color(letter);
                if color != CLEAR {
                    canvas.dot(x as i32, top + y as i32, color);
                }
            }
        }
    }

    /// Different hair on the same head.
    fn style(&self, canvas: &mut Canvas, style: usize, view: usize) {
        let hair = self.hair;
        match style {
            // Long.
            1 => match view {
                0 => {
                    for x in [3, 12] {
                        canvas.rect(x, 6, 1, 8, hair);
                        canvas.rect(if x == 3 { 2 } else { 13 }, 6, 1, 7, OUTLINE);
                    }
                }
                1 => canvas.rect(4, 9, 8, 3, hair),
                _ => canvas.rect(8, 8, 4, 6, hair),
            },
            // A bun on top.
            2 => {
                canvas.rect(6, 0, 4, 2, hair);
                canvas.dot(5, 0, OUTLINE);
                canvas.dot(10, 0, OUTLINE);
                canvas.dot(7, 0, lighter(hair, 28));
            }
            // A woollen hat.
            3 => {
                let wool = darker(self.shirt, 35);
                canvas.rect(4, 2, 8, 3, wool);
                canvas.rect(3, 4, 10, 2, lighter(wool, 22));
                canvas.rect(7, 0, 2, 2, lighter(wool, 40));
            }
            // Wild.
            4 => {
                for x in [4, 6, 9, 11] {
                    canvas.dot(x, 1, hair);
                    canvas.dot(x, 0, OUTLINE);
                }
                canvas.dot(3, 3, hair);
                canvas.dot(12, 3, hair);
            }
            _ => {}
        }
    }
}
