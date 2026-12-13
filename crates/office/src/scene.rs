//! Light, weather outside, and putting the picture together.

use std::time::Duration;

use crate::canvas::{Canvas, Color, FULL, Light, lit, mix, noise};
use crate::furniture::{self, DESK, GLASS, SCREEN, STEAM, WINDOW};
use crate::people::{HEIGHT, Pose, WIDTH};
use crate::room::{self, CLOCK, DOOR, Item, LAMPS, Room, TILE, WALL, WINDOW_TOP};
use crate::sim::{Bubble, Doing, Guest, Person, Sim};

/// Light is worked out for blocks of this size and blended between them.
const BLOCK: i32 = 8;

/// What the user changed in the room, to bring back the next time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Switches {
    pub lamps: [bool; LAMPS],
    /// Windows that are open, by their number.
    pub open: Vec<bool>,
}

/// Left, top, width and height in pixels of the picture.
pub type Area = (i32, i32, i32, i32);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Thing {
    Person(String),
    /// The lamps of one part of the room, and what turns them on.
    Lamp(usize),
    Switch(usize),
    Window(usize),
    Door,
}

/// Something written over the picture.
pub struct Label<'a> {
    pub person: &'a Person,
    /// Above the head.
    pub x: f32,
    pub y: f32,
    pub bubble: Option<Bubble>,
}

pub struct Office {
    pub room: Room,
    pub sim: Sim,
    pub switches: Switches,
    /// Everyone is where they belong at once, for those who do not like movement.
    pub calm: bool,
    /// Local time in hours, such as 13.5.
    hours: f32,
    /// Everything that never moves, in full light.
    plain: Canvas,
    /// The same as it looks in the current light.
    background: Canvas,
    light: Vec<Light>,
    lamp_levels: [f32; LAMPS],
    open_levels: Vec<f32>,
    /// For what the light was worked out.
    lit_for: Option<(i32, [i32; LAMPS])>,
    frame: Canvas,
    moving: bool,
    /// Who was here at the last update, to notice changes.
    guests: Vec<Guest>,
    changed: bool,
}

impl Office {
    /// The size is in pixels of the picture. The room has the nearest size that makes sense.
    pub fn new(width: i32, height: i32, sim: Sim, switches: Switches) -> Self {
        let room = Room::new(width / TILE, height / TILE);
        let mut office = Self {
            plain: Canvas::default(),
            background: Canvas::default(),
            light: Vec::new(),
            lamp_levels: switches.lamps.map(|on| f32::from(u8::from(on))),
            open_levels: Vec::new(),
            lit_for: None,
            frame: Canvas::default(),
            moving: false,
            guests: Vec::new(),
            changed: true,
            calm: false,
            hours: 12.0,
            switches,
            sim,
            room,
        };
        office.furnish();
        office
    }

    /// The number of desks in an office of this size.
    pub fn desks_in(width: i32, height: i32) -> usize {
        Room::desks_in(width / TILE, height / TILE)
    }

    pub fn resize(&mut self, width: i32, height: i32) {
        let room = Room::new(width / TILE, height / TILE);
        if (room.columns, room.rows) != (self.room.columns, self.room.rows) {
            self.room = room;
            self.furnish();
            self.sim.moved(&self.room);
        }
    }

    pub fn size(&self) -> (i32, i32) {
        (self.frame.width, self.frame.height)
    }

    fn furnish(&mut self) {
        let (width, height) = (self.room.columns * TILE, self.room.rows * TILE);
        let mut plain = Canvas::new(width, height, 0);
        furniture::floor(&mut plain, WALL * TILE);
        furniture::wall(&mut plain, WALL * TILE);
        let (x, y, rug_width, rug_height) = self.room.rug;
        furniture::rug(&mut plain, x, y, rug_width, rug_height, 0x6b5b95);
        for item in &self.room.items {
            if item.base > 0 {
                plain.tint(item.x + 1, item.base - 2, item.sprite.width, 4, 0x1a1420, 64);
            }
            plain.blit(&item.sprite, item.x, item.y, false, FULL);
        }
        self.background = plain.clone();
        self.frame = plain.clone();
        self.plain = plain;
        self.switches.open.resize(self.room.windows.len(), false);
        self.open_levels = self.switches.open.iter().map(|open| f32::from(u8::from(*open))).collect();
        self.lit_for = None;
    }

    pub fn update(&mut self, guests: &[Guest]) {
        self.sim.update(guests, &self.room);
        if self.guests != guests {
            (self.guests, self.changed) = (guests.to_vec(), true);
        }
    }

    /// Moves everything on and says when the next picture is worth painting.
    pub fn tick(&mut self, seconds: f32, hours: f32) -> Duration {
        self.hours = hours;
        // After a pause, nobody jumps ahead by the whole time.
        let step = seconds.min(if self.moving { 0.1 } else { 0.04 });
        self.sim.now += f64::from(seconds - step);
        if seconds > 3.0 && !self.calm {
            self.sim.settle(&self.room);
        }
        let carried = self.sim.people.iter().any(Person::is_carried);
        let walking = if self.calm {
            if self.changed {
                self.sim.arrange(&self.room);
            }
            // Whoever is carried gets a new place once let go.
            self.changed = carried;
            self.sim.now += f64::from(step);
            false
        } else {
            self.sim.tick(step, &self.room)
        };
        let mut fading = false;
        let lamps = self.lamp_levels.iter_mut().zip(self.switches.lamps.iter());
        let windows = self.open_levels.iter_mut().zip(self.switches.open.iter());
        for (level, on) in lamps.chain(windows) {
            let wanted = f32::from(u8::from(*on));
            if *level != wanted {
                fading = true;
                let step = if self.calm { 1.0 } else { seconds.min(0.1) * 4.0 };
                *level =
                    if (wanted - *level).abs() <= step { wanted } else { *level + step * (wanted - *level).signum() };
            }
        }
        self.moving = walking || fading || carried;
        let busy = self.sim.people.iter().any(|person| person.doing != Doing::Idle);
        let wind = self.switches.open.contains(&true);
        match () {
            () if self.moving => Duration::from_millis(33),
            () if self.calm => Duration::from_secs(1),
            () if busy || wind => Duration::from_millis(125),
            () => Duration::from_secs(1),
        }
    }

    // ---- light ----

    /// How bright it is outside, from 0 to 1, and how red.
    fn daylight(&self) -> (f32, f32) {
        let rise = smooth((self.hours - 5.5) / 2.5);
        let fall = smooth((20.5 - self.hours) / 2.5);
        let day = rise.min(fall);
        let near = |hour: f32| (1.0 - (self.hours - hour).abs() / 1.6).max(0.0);
        (day, near(7.0).max(near(19.2)))
    }

    fn shine(&mut self) {
        let levels = self.lamp_levels.map(|level| (level * 32.0) as i32);
        let wanted = Some(((self.hours * 20.0) as i32, levels));
        if self.lit_for == wanted {
            return;
        }
        self.lit_for = wanted;
        let (width, height) = (self.plain.width, self.plain.height);
        let (day, red) = self.daylight();
        let blend = |night: f32, light: f32| night + (light - night) * day;
        let around = [blend(0.30, 0.86) + red * 0.10, blend(0.32, 0.87), blend(0.52, 0.92) - red * 0.06];
        let (columns, rows) = (width / BLOCK + 2, height / BLOCK + 2);
        let mut blocks = Vec::with_capacity((columns * rows) as usize);
        for row in 0..rows {
            for column in 0..columns {
                let (x, y) = ((column * BLOCK) as f32, (row * BLOCK) as f32);
                let mut light = around;
                // Cones that melt into each other instead of adding up to a hard edge.
                let mut dark = 1.0;
                for (index, level) in self.lamp_levels.iter().enumerate() {
                    let center = width as f32 * (index as f32 * 2.0 + 1.0) / (LAMPS as f32 * 2.0);
                    let across = (x - center) / (width as f32 * 0.30);
                    let down = (y - height as f32 * 0.45) / (height as f32 * 0.75);
                    dark *= 1.0 - smooth(1.0 - (across * across + down * down).sqrt()) * level * 0.92;
                }
                let glow = (1.0 - dark) * (0.80 - day * 0.60);
                for (channel, share) in light.iter_mut().zip([1.0, 0.87, 0.56]) {
                    *channel += glow * share;
                }
                let below = (y - (WALL * TILE) as f32) / 88.0;
                for window in &self.room.windows {
                    // The sun comes in at an angle that follows the hour.
                    let slant = (self.hours - 13.0) * -5.0 * below;
                    let middle = (window + WINDOW.0 / 2) as f32 + slant;
                    let side = 1.0 - ((x - middle).abs() / 26.0).powi(4);
                    if (0.0..1.0).contains(&below) && side > 0.0 {
                        let glow = side * (1.0 - below) * day * 0.24;
                        for (channel, share) in light.iter_mut().zip([1.0, 0.97 - red * 0.3, 0.88 - red * 0.5]) {
                            *channel += glow * share;
                        }
                    }
                }
                blocks.push(light.map(|channel| channel.min(1.16) * 256.0));
            }
        }
        self.light.clear();
        for y in 0..height {
            let (row, down) = (y / BLOCK, (y % BLOCK) as f32 / BLOCK as f32);
            for x in 0..width {
                let (column, right) = (x / BLOCK, (x % BLOCK) as f32 / BLOCK as f32);
                let block = |dx: i32, dy: i32| &blocks[((row + dy) * columns + column + dx) as usize];
                let (a, b, c, d) = (block(0, 0), block(1, 0), block(0, 1), block(1, 1));
                self.light.push(std::array::from_fn(|channel| {
                    let top = a[channel] + (b[channel] - a[channel]) * right;
                    let bottom = c[channel] + (d[channel] - c[channel]) * right;
                    (top + (bottom - top) * down) as u16
                }));
            }
        }
        for ((shown, plain), light) in self.background.pixels.iter_mut().zip(&self.plain.pixels).zip(&self.light) {
            *shown = lit(*plain, *light);
        }
    }

    fn light_at(&self, x: i32, y: i32) -> Light {
        let (x, y) = (x.clamp(0, self.plain.width - 1), y.clamp(0, self.plain.height - 1));
        self.light[(y * self.plain.width + x) as usize]
    }

    // ---- painting ----

    pub fn paint(&mut self) -> &Canvas {
        self.shine();
        let mut frame = std::mem::take(&mut self.frame);
        frame.pixels.copy_from_slice(&self.background.pixels);
        self.paint_wall(&mut frame);
        self.paint_screens(&mut frame);
        self.paint_people(&mut frame);
        self.frame = frame;
        &self.frame
    }

    fn paint_wall(&self, frame: &mut Canvas) {
        let now = self.sim.now as f32;
        for (index, (&x, &open)) in self.room.windows.iter().zip(&self.open_levels).enumerate() {
            self.paint_sky(frame, x + GLASS.0, WINDOW_TOP + GLASS.1, index as i32);
            let light = self.light_at(x + WINDOW.0 / 2, 40);
            frame.blit(&furniture::window(open), x, WINDOW_TOP, false, light);
            let wind = |phase: f32| open * (0.55 + 0.45 * (now * 1.7 + phase).sin() * (now * 0.6 + phase).cos());
            let phase = index as f32 * 1.9;
            frame.blit(&furniture::curtain(wind(phase)), x - 5, WINDOW_TOP - 3, false, light);
            frame.blit(&furniture::curtain(wind(phase + 0.8)), x + WINDOW.0 - 15, WINDOW_TOP - 3, true, light);
        }
        let near_door =
            |person: &Person| (person.x - self.room.door.x).abs() < 18.0 && (person.y - self.room.door.y).abs() < 22.0;
        let passing =
            self.sim.people.iter().any(|person| near_door(person) && (person.is_walking() || person.is_carried()));
        frame.blit(&furniture::door(if passing { 1.0 } else { 0.0 }), DOOR.0, DOOR.1, false, self.light_at(40, 40));
        frame.blit(&furniture::clock(self.hours), CLOCK.0, CLOCK.1, false, self.light_at(CLOCK.0, 20));
        for (index, on) in self.switches.lamps.into_iter().enumerate() {
            let (x, y) = room::switch_at(index);
            frame.blit(&furniture::switch(on), x, y, false, self.light_at(x, y));
            let x = self.room.lamps[index];
            frame.blit(&furniture::lamp(on), x, 0, false, if on { FULL } else { self.light_at(x, 10) });
        }
    }

    fn paint_sky(&self, frame: &mut Canvas, left: i32, top: i32, index: i32) {
        const HOURS: [(f32, Color, Color); 9] = [
            (0.0, 0x0b1030, 0x1d2350),
            (5.0, 0x10163c, 0x2c2f66),
            (6.6, 0x4a5a9c, 0xf0a27a),
            (8.5, 0x6fb7ea, 0xd8ecf8),
            (16.5, 0x5fb0ea, 0xcfe8f8),
            (18.8, 0x5c6bb0, 0xffb070),
            (20.0, 0x3a3a78, 0xd87a6a),
            (21.5, 0x121842, 0x2c2f66),
            (24.0, 0x0b1030, 0x1d2350),
        ];
        let at = HOURS.iter().position(|(hour, ..)| *hour > self.hours).unwrap_or(HOURS.len() - 1).max(1);
        let ((from, high, low), (to, next_high, next_low)) = (HOURS[at - 1], HOURS[at]);
        let share = ((self.hours - from) / (to - from) * 256.0) as u32;
        let (high, low) = (mix(high, next_high, share.min(256)), mix(low, next_low, share.min(256)));
        let (width, height) = (GLASS.2, GLASS.3);
        let (day, red) = self.daylight();
        for row in 0..height {
            // Bands with a worn edge, as in old games.
            for column in 0..width {
                let step = row * 8 + ((column + row) % 2) * 4;
                frame.dot(left + column, top + row, mix(high, low, (step * 256 / (height * 8)) as u32 / 24 * 24));
            }
        }
        let wide = self.room.windows.len() as i32 * 60;
        // All windows show the same sky, so the sun and the moon pass from one to the next.
        let mut body = |hours: f32, length: f32, radius: i32, color: Color| {
            if (0.0..length).contains(&hours) {
                let x = (hours / length * wide as f32) as i32 - index * 60;
                let y = 20 - ((hours / length * std::f32::consts::PI).sin() * 15.0) as i32;
                for (dx, dy) in (-radius..=radius).flat_map(|dy| (-radius..=radius).map(move |dx| (dx, dy))) {
                    let inside = (0..width).contains(&(x + dx)) && (0..height).contains(&(y + dy));
                    if inside && dx * dx + dy * dy <= radius * radius + 1 {
                        frame.dot(left + x + dx, top + y + dy, color);
                    }
                }
            }
        };
        body(self.hours - 6.0, 14.0, 3, mix(0xfff6cf, 0xffb25e, (red * 256.0) as u32));
        body((self.hours + 4.0) % 24.0 + 0.0, 10.0, 2, 0xf2efdc);
        if day < 0.3 {
            for star in 0..14 {
                let (x, y) = ((noise(star, index) % width as u32) as i32, (noise(star, index + 50) % 17) as i32);
                let blinks = (self.sim.now as i32 + star) % 9 == 0;
                frame.dot(left + x, top + y, if blinks { 0x8f96b8 } else { 0xe8ecff });
            }
        }
        let cloud = mix(0x2c3358, mix(0xffffff, 0xffc9a8, (red * 200.0) as u32), (day * 256.0) as u32);
        for number in 0..3 {
            let drift = (self.sim.now / 4.0) as i32 + self.hours as i32 * 37;
            let x = (noise(number, 77) as i32 & 0x3ff) + drift;
            let (x, y) = (x.rem_euclid(wide + 40) - index * 60 - 20, 4 + number * 5);
            for (dx, dy, length) in [(3, 0, 8), (1, 1, 13), (0, 2, 16)] {
                for column in (x + dx).max(0)..(x + dx + length).min(width) {
                    let pixel = frame.at(left + column, top + y + dy);
                    frame.dot(left + column, top + y + dy, mix(pixel, cloud, 190));
                }
            }
        }
        // The town.
        let wall = mix(0x151a36, mix(0x8fa9bd, 0x8a6a86, (red * 220.0) as u32), (day * 256.0) as u32);
        let mut x = 0;
        while x < width {
            let pick = noise(x, index + 9);
            let (size, rise) = (5 + (pick % 5) as i32, 4 + (pick / 8 % 8) as i32);
            for column in x..(x + size).min(width) {
                for row in height - rise..height {
                    let inner = (column - x) % 2 == 1 && (height - row) % 2 == 0 && column < x + size - 1;
                    let someone = inner && day < 0.5 && noise(column * 31 + row, index).is_multiple_of(3);
                    frame.dot(left + column, top + row, if someone { 0xffd98a } else { wall });
                }
            }
            x += size;
        }
    }

    /// Everything that glows by itself.
    fn paint_screens(&self, frame: &mut Canvas) {
        let now = self.sim.now;
        for (index, &(x, y)) in self.room.desks.iter().enumerate() {
            let person = self.sim.people.iter().find(|person| person.desk == Some(index) && person.sits_at_desk());
            let Some(person) = person.filter(|person| !matches!(person.doing, Doing::Idle | Doing::Asleep)) else {
                continue;
            };
            let (left, top) = (x + SCREEN.0, y + SCREEN.1);
            frame.rect(left, top, SCREEN.2, SCREEN.3, 0x1d2740);
            let scroll = match person.doing {
                Doing::Writing | Doing::Running => (now * 2.5) as i32,
                Doing::Reading | Doing::Browsing => (now * 0.8) as i32,
                _ => 0,
            };
            for row in 0..4 {
                let line = noise(row + scroll, index as i32);
                let indent = (line % 3) as i32 * 2;
                let length = 3 + (line / 4 % 8) as i32;
                let color = [0x8fd3ff, 0xf0b27a, 0x9ee6b0, 0xd7dbe6][(line / 64 % 4) as usize];
                frame.rect(left + 1 + indent, top + 1 + row * 2, length.min(SCREEN.2 - 2 - indent), 1, color);
            }
            // A little of it falls on the desk.
            frame.tint(x + 6, y + 18, DESK.0 - 12, 5, 0x8fc7ff, 40);
        }
        let busy = self.sim.people.iter().any(|person| person.doing == Doing::Running);
        for (rack, &(x, y)) in self.room.racks.iter().enumerate() {
            for (number, (dx, dy)) in furniture::server_lamps().enumerate() {
                let beat = (now * if busy { 6.0 } else { 0.5 }) as i32;
                let on = noise(number as i32 + rack as i32 * 40, beat) % 5;
                let color = match on {
                    0 => continue,
                    1 if busy => 0xf0b27a,
                    _ => 0x6fe0a0,
                };
                frame.dot(x + dx, y + dy, color);
            }
        }
        for puff in 0..3 {
            let life = (now * 0.9 + f64::from(puff) / 3.0).fract() as f32;
            let (x, y) = (self.room.coffee.0 + STEAM.0, self.room.coffee.1 + STEAM.1);
            let drift = ((life * 7.0 + puff as f32).sin() * 1.6) as i32;
            frame.tint(x + drift, y - (life * 12.0) as i32, 2, 2, 0xffffff, ((1.0 - life) * 90.0) as u32);
        }
    }

    fn paint_people(&self, frame: &mut Canvas) {
        enum Layer<'a> {
            Person(&'a Person),
            Item(&'a Item),
        }
        let mut layers: Vec<(i32, Layer<'_>)> = Vec::new();
        for person in &self.sim.people {
            // Whoever calls the user gets up in front of the chair.
            let feet = match person.pose {
                Pose::Carried => i32::MAX,
                Pose::Calling(_) => person.y as i32 + 8,
                _ => person.y as i32,
            };
            layers.push((feet, Layer::Person(person)));
        }
        for item in &self.room.items {
            let hides = |person: &Person| {
                let (x, y) = (person.x as i32, person.y as i32);
                let beside = x + WIDTH / 2 > item.x && x - WIDTH / 2 < item.x + item.sprite.width;
                beside && y < item.base && y > item.y
            };
            if self.sim.people.iter().any(hides) {
                layers.push((item.base, Layer::Item(item)));
            }
        }
        layers.sort_by_key(|(base, _)| *base);
        for (_, layer) in layers {
            match layer {
                Layer::Person(person) => self.paint_person(frame, person),
                Layer::Item(item) => self.paint_lit(frame, item),
            }
        }
    }

    /// Like the background, so that nobody notices it is painted again.
    fn paint_lit(&self, frame: &mut Canvas, item: &Item) {
        let sprite = &item.sprite;
        for y in item.y.max(0)..(item.y + sprite.height).min(frame.height) {
            for x in item.x.max(0)..(item.x + sprite.width).min(frame.width) {
                if sprite.at(x - item.x, y - item.y) != crate::canvas::CLEAR {
                    frame.dot(x, y, self.background.at(x, y));
                }
            }
        }
        let desk = self.room.desks.iter().position(|desk| *desk == (item.x, item.y));
        if desk.is_some() {
            self.paint_screens(frame);
        }
    }

    fn paint_person(&self, frame: &mut Canvas, person: &Person) {
        let (x, y) = (person.x as i32, person.y as i32);
        let (sprite, mirrored) = person.look.sprite(person.facing, person.pose);
        let light = self.light_at(x, y - 8);
        let now = self.sim.now as f32;
        let age = (self.sim.now - person.since) as f32;
        if person.is_helper() {
            // Floats, and pops up when it is called.
            let float = ((now * 3.0 + person.x * 0.2).sin() * 1.5) as i32 + (8.0 * (1.0 - age * 3.0).max(0.0)) as i32;
            let lift = if person.is_carried() { 10 } else { 4 };
            frame.tint(x - 4, y - 2, 8, 2, 0x1a1420, 90);
            frame.blit(sprite, x - 7, y - sprite.height - lift - float, mirrored, light);
            return;
        }
        let (lift, down) = match person.pose {
            Pose::Carried => (9, 0),
            Pose::Walking(true) => (1, 0),
            Pose::Asleep => (0, 2),
            Pose::Calling(_) if person.sits_at_desk() => (0, 6),
            _ => (0, 0),
        };
        if !matches!(person.pose, Pose::Typing(_) | Pose::Asleep | Pose::Seated) {
            frame.tint(x - 5, y - 1, 10, 3, 0x1a1420, 90);
        }
        frame.blit(sprite, x - WIDTH / 2, y - HEIGHT + 1 - lift + down, mirrored, light);
        if person.doing == Doing::Failed && (now * 6.0) as i32 % 3 != 0 {
            for spark in 0..4 {
                let at = noise(spark, (now * 6.0) as i32);
                frame.dot(
                    x - 8 + (at % 17) as i32,
                    y - 26 + (at / 32 % 9) as i32,
                    if spark % 2 == 0 { 0xff6b5e } else { 0xffd166 },
                );
            }
        }
    }

    // ---- for the window around it ----

    pub fn labels(&self) -> impl Iterator<Item = Label<'_>> {
        self.sim.people.iter().map(|person| {
            let height = match (person.is_helper(), person.is_carried()) {
                (true, _) => 20.0,
                (_, true) => 34.0,
                _ => 25.0,
            };
            Label { person, x: person.x, y: person.y - height, bubble: self.sim.bubble(person) }
        })
    }

    /// What one can point at, those in front last.
    pub fn things(&self) -> Vec<(Thing, Area)> {
        let mut things = vec![(Thing::Door, (DOOR.0, DOOR.1, 28, 43))];
        for (window, left) in self.room.windows.iter().enumerate() {
            things.push((Thing::Window(window), (*left, WINDOW_TOP, WINDOW.0, WINDOW.1)));
        }
        for (lamp, hangs) in self.room.lamps.into_iter().enumerate() {
            let (left, top) = room::switch_at(lamp);
            things.push((Thing::Switch(lamp), (left - 1, top - 2, 10, 14)));
            things.push((Thing::Lamp(lamp), (hangs, 0, 22, 16)));
        }
        let mut people: Vec<&Person> = self.sim.people.iter().collect();
        people.sort_by(|a, b| a.y.total_cmp(&b.y));
        for person in people {
            let (width, height) = if person.is_helper() { (14, 18) } else { (16, 25) };
            let (x, y) = (person.x as i32, person.y as i32);
            things.push((Thing::Person(person.id.clone()), (x - width / 2, y - height, width, height + 2)));
        }
        things
    }

    /// Where a desk and its chair stand.
    pub fn desk_area(&self, desk: usize) -> Area {
        let (x, y) = self.room.desks.get(desk).copied().unwrap_or_default();
        (x - 1, y, DESK.0 + 2, DESK.1 + 18)
    }

    pub fn press(&mut self, thing: &Thing) {
        match thing {
            Thing::Lamp(index) | Thing::Switch(index) => self.switches.lamps[*index] ^= true,
            Thing::Window(index) => self.switches.open[*index] ^= true,
            Thing::Person(_) | Thing::Door => {}
        }
    }
}

fn smooth(share: f32) -> f32 {
    let share = share.clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn office() -> Office {
        Office::new(33 * TILE, 21 * TILE, Sim::new(HashMap::new()), Switches::default())
    }

    fn brightness(canvas: &Canvas) -> u64 {
        canvas.pixels.iter().map(|pixel| u64::from((pixel >> 8) & 255)).sum::<u64>() / canvas.pixels.len() as u64
    }

    #[test]
    fn night_is_dark_until_someone_turns_on_the_light() {
        let mut office = office();
        office.tick(0.1, 13.0);
        let day = brightness(office.paint());
        office.tick(0.1, 1.0);
        let night = brightness(office.paint());
        for lamp in 0..LAMPS {
            office.press(&Thing::Lamp(lamp));
        }
        assert_eq!(office.tick(0.1, 1.0), Duration::from_millis(33));
        for _ in 0..10 {
            office.tick(0.1, 1.0);
        }
        let lamps = brightness(office.paint());
        assert!(night * 3 < day * 2 && lamps * 4 > night * 5, "{day} {night} {lamps}");
    }

    #[test]
    fn people_are_in_front_of_things_and_inside_the_room() {
        let mut office = office();
        office.update(&[Guest { id: "a".into(), doing: Doing::Writing, ..Guest::default() }]);
        let things = office.things();
        let (thing, (x, y, width, height)) = things.last().unwrap();
        let seat = office.room.seats[0];
        assert_eq!(*thing, Thing::Person("a".into()));
        assert!((*x..x + width).contains(&(seat.x as i32)) && (*y..y + height).contains(&(seat.y as i32)));
        let (width, height) = office.size();
        assert!(things.iter().all(|(_, area)| area.0 >= 0 && area.0 + area.2 <= width && area.1 + area.3 <= height));
    }

    #[test]
    fn after_a_pause_everyone_is_already_there() {
        let mut office = office();
        office.update(&[]);
        office.update(&[Guest { id: "a".into(), doing: Doing::Writing, ..Guest::default() }]);
        office.tick(60.0, 12.0);
        assert!(office.sim.people[0].sits_at_desk());
    }

    #[test]
    fn without_animations_people_only_move_when_something_changes() {
        let mut office = office();
        office.calm = true;
        let guest = |id: &str, doing| Guest { id: id.into(), doing, ..Guest::default() };
        office.update(&[guest("a", Doing::Waiting), guest("b", Doing::Idle)]);
        office.tick(0.1, 12.0);
        let places = |office: &Office| office.sim.people.iter().map(|one| (one.x, one.y, one.pose)).collect::<Vec<_>>();
        let before = places(&office);
        assert!(matches!(before[0].2, Pose::Calling(_)));
        for _ in 0..200 {
            assert_eq!(office.tick(1.0, 12.0), Duration::from_secs(1));
        }
        assert_eq!(places(&office), before);
        office.update(&[guest("a", Doing::Running)]);
        office.tick(1.0, 12.0);
        assert!(office.sim.people.len() == 1 && office.sim.people[0].y < before[0].1);
    }

    #[test]
    fn nothing_to_see_means_nearly_no_work() {
        let mut office = office();
        assert_eq!(office.tick(0.1, 12.0), Duration::from_secs(1));
        office.update(&[Guest { id: "a".into(), doing: Doing::Writing, ..Guest::default() }]);
        assert_eq!(office.tick(0.1, 12.0), Duration::from_millis(125));
    }
}
