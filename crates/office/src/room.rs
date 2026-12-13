//! The plan of the office: where things stand, and the ways between them.

use std::collections::VecDeque;

use crate::canvas::Canvas;
use crate::furniture;
use crate::people::{Facing, Pose};

pub const TILE: i32 = 16;
/// Height of the wall at the back.
pub const WALL: i32 = 3;
/// The first row with desks.
const DESKS_FROM: i32 = WALL + 3;
pub const LEAST: (i32, i32) = (26, 15);
pub const MOST: (i32, i32) = (60, 36);
/// Groups of lamps, each with its own switch.
pub const LAMPS: usize = 3;

pub type Cell = (i32, i32);

/// A place to be, with the exact point of the feet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub cell: Cell,
    pub x: f32,
    pub y: f32,
    pub facing: Facing,
    pub pose: Pose,
}

impl Spot {
    pub fn at(cell: Cell, facing: Facing) -> Self {
        let (x, y) = center(cell);
        Self { cell, x, y, facing, pose: Pose::Standing }
    }
}

/// Where feet stand on a tile.
pub fn center((x, y): Cell) -> (f32, f32) {
    ((x * TILE + TILE / 2) as f32, (y * TILE + 12) as f32)
}

pub struct Item {
    pub sprite: Canvas,
    pub x: i32,
    pub y: i32,
    /// People with their feet above this line are behind it.
    pub base: i32,
}

pub struct Room {
    pub columns: i32,
    pub rows: i32,
    blocked: Vec<bool>,
    pub items: Vec<Item>,
    /// Top left corners of the desks.
    pub desks: Vec<(i32, i32)>,
    pub seats: Vec<Spot>,
    pub shelves: Vec<Spot>,
    pub servers: Vec<Spot>,
    pub booths: Vec<Spot>,
    /// For those with nothing to do.
    pub lounge: Vec<Spot>,
    pub door: Spot,
    /// Left edges, all at the same height.
    pub windows: Vec<i32>,
    pub racks: Vec<(i32, i32)>,
    /// Left edges of the lamps on the ceiling.
    pub lamps: [i32; LAMPS],
    pub coffee: (i32, i32),
    pub rug: (i32, i32, i32, i32),
}

pub const WINDOW_TOP: i32 = 6;
pub const DOOR: (i32, i32) = (26, 8);
pub const CLOCK: (i32, i32) = (63, 6);

pub fn switch_at(index: usize) -> (i32, i32) {
    (58 + index as i32 * 10, 27)
}

impl Room {
    pub fn new(columns: i32, rows: i32) -> Self {
        let (columns, rows) = (columns.clamp(LEAST.0, MOST.0), rows.clamp(LEAST.1, MOST.1));
        let mut room = Self {
            columns,
            rows,
            blocked: vec![false; (columns * rows) as usize],
            items: Vec::new(),
            desks: Vec::new(),
            seats: Vec::new(),
            shelves: Vec::new(),
            servers: Vec::new(),
            booths: Vec::new(),
            lounge: Vec::new(),
            door: Spot::at((2, WALL), Facing::Down),
            windows: Vec::new(),
            racks: Vec::new(),
            lamps: [0; LAMPS],
            coffee: (0, 0),
            rug: (0, 0, 0, 0),
        };
        room.block(0, 0, columns, WALL);
        room.against_the_wall();
        room.desks();
        room.below();
        room.items.sort_by_key(|item| item.base);
        room
    }

    fn block(&mut self, x: i32, y: i32, width: i32, height: i32) {
        for y in y..y + height {
            for x in x..x + width {
                if self.is_inside((x, y)) {
                    self.blocked[(y * self.columns + x) as usize] = true;
                }
            }
        }
    }

    fn put(&mut self, sprite: Canvas, x: i32, base: i32) {
        let y = base - sprite.height;
        self.items.push(Item { sprite, x, y, base });
    }

    fn against_the_wall(&mut self) {
        let base = WALL * TILE + 9;
        for number in 0..2 {
            let x = 6 + number * 2;
            self.put(furniture::bookshelf(number), x * TILE, base);
            self.shelves.extend([Spot::at((x, WALL + 1), Facing::Up), Spot::at((x + 1, WALL + 1), Facing::Up)]);
        }
        self.block(6, WALL, 4, 1);
        let first = self.columns - 6;
        for number in 0..3 {
            let x = first * TILE + number * 23;
            self.put(furniture::server(), x, base);
            self.racks.push((x, base - 46));
            self.servers.push(Spot::at((first + number + i32::from(number == 2), WALL + 1), Facing::Up));
        }
        self.block(first, WALL, 5, 1);
        // Windows fill the space between, evenly.
        let (left, right) = (10 * TILE + 8, first * TILE - 8);
        let count = ((right - left) / 62).max(1);
        let gap = (right - left - count * furniture::WINDOW.0) / (count + 1);
        for index in 0..count {
            let x = left + gap + index * (furniture::WINDOW.0 + gap);
            if count > 3 && index == count / 2 {
                self.items.push(Item { sprite: furniture::whiteboard(), x, y: 10, base: 0 });
                continue;
            }
            self.windows.push(x);
            let mut spot = Spot::at(((x + 22) / TILE, WALL), Facing::Up);
            spot.x = (x + 22) as f32;
            self.lounge.push(spot);
        }
        // Where they hide nothing: beside the shelves and the servers, and between two windows.
        let between = left + (count + 1) / 2 * (furniture::WINDOW.0 + gap) + gap / 2;
        self.lamps = [left - 14, between - 11, right - 4];
        for (number, x) in [0, self.columns - 1].into_iter().enumerate() {
            self.put(furniture::plant(number as i32), x * TILE - 1, base + 4);
            self.block(x, WALL, 1, 1);
        }
    }

    /// How many desks stand side by side, and in how many rows.
    fn grid(columns: i32, rows: i32) -> (i32, i32) {
        ((columns - 4) / 4, (rows - 5 - 2 - DESKS_FROM) / 4 + 1)
    }

    /// The number of desks in a room of this size.
    pub fn desks_in(columns: i32, rows: i32) -> usize {
        let (count, lines) = Self::grid(columns.clamp(LEAST.0, MOST.0), rows.clamp(LEAST.1, MOST.1));
        (count * lines) as usize
    }

    fn desks(&mut self) {
        let (count, lines) = Self::grid(self.columns, self.rows);
        let left = (self.columns - (count * 4 - 2)) / 2;
        for line in 0..lines {
            let y = DESKS_FROM + line * 4;
            for column in 0..count {
                let x = left + column * 4;
                let number = self.desks.len() as i32;
                let corner = (x * TILE - 1, y * TILE - 17);
                self.put(furniture::desk(number), corner.0, corner.1 + furniture::DESK.1);
                self.put(furniture::chair(), x * TILE + 9, (y + 2) * TILE + 1);
                self.desks.push(corner);
                let mut seat = Spot::at((x, y + 1), Facing::Up);
                (seat.x, seat.y, seat.pose) =
                    ((x * TILE + 16) as f32, ((y + 2) * TILE - 5) as f32, Pose::Typing(false));
                self.seats.push(seat);
                self.block(x, y, 2, 2);
            }
        }
    }

    fn below(&mut self) {
        let top = self.rows - 4;
        self.rug = (2 * TILE - 4, top * TILE + 2, 5 * TILE + 10, 3 * TILE + 8);
        self.put(furniture::sofa(), 2 * TILE + 12, (top + 1) * TILE + 8);
        self.block(3, top, 3, 1);
        for seat in 0..3 {
            let mut spot = Spot::at((3 + seat, top + 1), Facing::Down);
            (spot.x, spot.y, spot.pose) = ((2 * TILE + 25 + seat * 15) as f32, (top * TILE + 25) as f32, Pose::Seated);
            self.lounge.push(spot);
        }
        self.put(furniture::low_table(), 3 * TILE + 4, (top + 2) * TILE + 15);
        self.block(3, top + 2, 3, 1);
        self.put(furniture::plant(5), TILE - 8, (top + 1) * TILE + 2);
        self.block(1, top, 1, 1);

        self.coffee = (9 * TILE - 1, (top + 1) * TILE - 34);
        self.put(furniture::coffee(), self.coffee.0, (top + 1) * TILE);
        self.block(9, top, 3, 1);
        self.lounge.extend([Spot::at((9, top + 1), Facing::Up), Spot::at((11, top + 1), Facing::Up)]);

        let middle = (self.columns - 8 + 12) / 2;
        self.put(furniture::round_table(), middle * TILE - 2, (top + 2) * TILE - 2);
        self.block(middle, top + 1, 2, 1);
        self.lounge.extend([
            Spot::at((middle - 1, top + 1), Facing::Right),
            Spot::at((middle + 2, top + 1), Facing::Left),
            Spot::at((middle, top), Facing::Down),
            Spot::at((middle + 1, top + 2), Facing::Up),
        ]);

        for x in [self.columns - 6, self.columns - 3] {
            let (back, front) = furniture::booth();
            let base = (top + 2) * TILE;
            self.items.push(Item { sprite: back, x: x * TILE - 7, y: base - 50, base: base - 14 });
            self.items.push(Item { sprite: front, x: x * TILE - 7, y: base - 50, base });
            self.block(x - 1, top, 3, 2);
            let mut spot = Spot::at((x, top + 1), Facing::Down);
            (spot.y, spot.pose) = (spot.y - 1.0, Pose::OnThePhone);
            self.booths.push(spot);
        }
    }

    pub fn is_inside(&self, (x, y): Cell) -> bool {
        x >= 0 && y >= 0 && x < self.columns && y < self.rows
    }

    pub fn is_free(&self, cell: Cell) -> bool {
        self.is_inside(cell) && !self.blocked[(cell.1 * self.columns + cell.0) as usize]
    }

    pub fn cell_at(&self, x: f32, y: f32) -> Cell {
        let cell = ((x as i32).div_euclid(TILE), (y as i32).div_euclid(TILE));
        (cell.0.clamp(0, self.columns - 1), cell.1.clamp(WALL, self.rows - 1))
    }

    /// The shortest way, without the first tile. Start and end may be on furniture, such as a chair.
    pub fn way(&self, from: Cell, to: Cell) -> Vec<Cell> {
        let index = |(x, y): Cell| (y * self.columns + x) as usize;
        if from == to || !self.is_inside(from) || !self.is_inside(to) {
            return Vec::new();
        }
        let mut before: Vec<Option<Cell>> = vec![None; self.blocked.len()];
        before[index(from)] = Some(from);
        let mut open = VecDeque::from([from]);
        while let Some(cell) = open.pop_front() {
            if cell == to {
                let mut way = Vec::new();
                let mut at = to;
                while at != from {
                    way.push(at);
                    at = before[index(at)].unwrap_or(from);
                }
                way.reverse();
                return way;
            }
            for (x, y) in [(0, 1), (1, 0), (0, -1), (-1, 0)] {
                let next = (cell.0 + x, cell.1 + y);
                if (self.is_free(next) || next == to) && before[index(next)].is_none() {
                    before[index(next)] = Some(cell);
                    open.push_back(next);
                }
            }
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyone_can_reach_everything_in_rooms_of_any_size() {
        for (columns, rows) in [LEAST, (28, 16), (33, 21), (40, 24), MOST, (1, 1), (999, 999)] {
            let room = Room::new(columns, rows);
            assert!(!room.seats.is_empty() && !room.windows.is_empty(), "{columns}x{rows}");
            assert_eq!(room.seats.len(), Room::desks_in(columns, rows));
            let spots = [&room.seats, &room.shelves, &room.servers, &room.booths, &room.lounge];
            for spot in spots.into_iter().flatten() {
                let way = room.way(room.door.cell, spot.cell);
                assert_eq!(way.last(), Some(&spot.cell), "{columns}x{rows} {spot:?}");
                assert!(way[..way.len() - 1].iter().all(|cell| room.is_free(*cell)));
            }
        }
    }

    #[test]
    fn there_is_no_way_into_the_wall() {
        let room = Room::new(30, 18);
        assert!(room.way((5, 5), (5, 5)).is_empty());
        assert!(room.way((5, 5), (5, -1)).is_empty());
        assert_eq!(room.way((0, 4), (1, 4)), [(1, 4)]);
    }
}
