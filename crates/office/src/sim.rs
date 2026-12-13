//! Who is in the office and what they do. Everything here follows from something that really
//! happened. Only strolling is made up, and it never looks like work.

use std::collections::HashMap;

use crate::canvas::noise;
use crate::people::{Facing, Look, Pose, Team};
use crate::room::{Cell, Room, Spot, center};

/// Pixels per second.
const SPEED: f32 = 52.0;
/// Short uses of a tool happen at the desk. Walking for each would only be confusing.
const WORTH_WALKING: f64 = 1.5;
/// Nobody turns around right after arriving.
const LEAST_STAY: f64 = 2.5;
const REST_AFTER: f64 = 5.0;
const SPEECH: f64 = 4.5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Doing {
    #[default]
    Idle,
    Thinking,
    Writing,
    Running,
    Reading,
    Browsing,
    /// Needs the user.
    Waiting,
    Failed,
    /// Stopped by a limit.
    Asleep,
}

/// A conversation, a session, or one of its helpers, as it is right now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guest {
    pub id: String,
    pub parent: Option<String>,
    pub team: Team,
    pub doing: Doing,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Bubble {
    Thinking,
    Calling,
    Failed,
    Asleep,
    Says(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Desk,
    Shelf(usize),
    Server(usize),
    Booth(usize),
    Lounge(usize),
    /// Near its boss. The number keeps several apart.
    Beside(usize),
    Door,
    /// Wherever it is.
    Here,
}

enum Errand {
    /// Tell this to someone, and go back.
    Tell(String, String),
    /// A helper is done: report, then go.
    Report(String),
    Leave,
}

pub struct Person {
    pub id: String,
    pub parent: Option<String>,
    pub look: Look,
    pub doing: Doing,
    pub x: f32,
    pub y: f32,
    pub facing: Facing,
    pub pose: Pose,
    pub desk: Option<usize>,
    /// When it came in.
    pub since: f64,
    number: u32,
    doing_since: f64,
    place: Place,
    /// Next points to walk to, the nearest last.
    path: Vec<(f32, f32)>,
    /// Where the way leads, to notice when that moves.
    target: Cell,
    arrived: f64,
    walked: f32,
    stroll_at: f64,
    errand: Option<Errand>,
    says: Option<(String, f64)>,
    carried: bool,
}

impl Person {
    pub fn is_walking(&self) -> bool {
        !self.path.is_empty() && !self.carried
    }

    pub fn is_helper(&self) -> bool {
        self.parent.is_some()
    }

    pub fn is_carried(&self) -> bool {
        self.carried
    }

    fn is_leaving(&self) -> bool {
        matches!(self.errand, Some(Errand::Leave))
    }

    pub fn sits_at_desk(&self) -> bool {
        self.place == Place::Desk && !self.is_walking() && !self.carried
    }
}

pub struct Sim {
    pub people: Vec<Person>,
    /// Seconds since the office opened.
    pub now: f64,
    /// Desks the user gave to someone.
    pub assigned: HashMap<String, usize>,
    started: bool,
}

/// What something was dropped on.
#[derive(Clone, Debug, PartialEq)]
pub enum Dropped {
    Desk(usize),
    On(String),
    Door,
    Nowhere,
}

impl Sim {
    pub fn new(assigned: HashMap<String, usize>) -> Self {
        Self { people: Vec::new(), now: 0.0, assigned, started: false }
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.people.iter().position(|person| person.id == id)
    }

    /// Takes over what is true now. Who is new comes in, and who is gone leaves.
    pub fn update(&mut self, guests: &[Guest], room: &Room) {
        for guest in guests {
            match self.index(&guest.id) {
                Some(at) => {
                    let now = self.now;
                    let person = &mut self.people[at];
                    if person.doing != guest.doing {
                        (person.doing, person.doing_since) = (guest.doing, now);
                    }
                    if matches!(person.errand, Some(Errand::Leave | Errand::Report(_))) {
                        // Back at work before it was out of the door.
                        person.errand = None;
                    }
                }
                None => self.enter(guest, room),
            }
        }
        for person in &mut self.people {
            let gone = !guests.iter().any(|guest| guest.id == person.id);
            if gone && !matches!(person.errand, Some(Errand::Leave | Errand::Report(_))) {
                person.errand = Some(person.parent.clone().map_or(Errand::Leave, Errand::Report));
                person.doing = Doing::Idle;
            }
        }
        if !self.started {
            self.started = true;
            self.settle(room);
        }
    }

    fn enter(&mut self, guest: &Guest, room: &Room) {
        let number =
            guest.id.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
        let helper = guest.parent.is_some();
        let look = if helper { Look::robot(guest.team, number) } else { Look::person(guest.team, number) };
        let boss = guest.parent.as_deref().and_then(|id| self.index(id)).map(|at| &self.people[at]);
        // Helpers appear where they were called, everyone else comes in through the door.
        let (x, y) = boss.map_or((room.door.x, room.door.y), |boss| (boss.x, boss.y));
        let desk = if helper { None } else { self.free_desk(&guest.id, room) };
        let (now, parent) = (self.now, guest.parent.clone());
        self.people.push(Person {
            id: guest.id.clone(),
            parent,
            look,
            doing: guest.doing,
            x,
            y,
            facing: Facing::Down,
            pose: Pose::Standing,
            desk,
            since: now,
            number,
            // What it does has gone on for a while already.
            doing_since: now - REST_AFTER,
            place: Place::Here,
            path: Vec::new(),
            target: (-1, -1),
            arrived: now - LEAST_STAY,
            walked: 0.0,
            stroll_at: 0.0,
            errand: None,
            says: None,
            carried: false,
        });
    }

    fn free_desk(&self, id: &str, room: &Room) -> Option<usize> {
        let free = |desk: &usize| !self.people.iter().any(|person| person.desk == Some(*desk) && person.id != id);
        let wanted = self.assigned.get(id).copied().filter(|desk| *desk < room.seats.len());
        // Leaves the desks the user gave to others for them, if there are enough.
        let reserved = |desk: &usize| self.assigned.values().any(|taken| taken == desk);
        wanted
            .filter(free)
            .or_else(|| (0..room.seats.len()).find(|desk| free(desk) && !reserved(desk)))
            .or_else(|| (0..room.seats.len()).find(free))
    }

    /// The room has another size now.
    pub fn moved(&mut self, room: &Room) {
        for at in 0..self.people.len() {
            if self.people[at].parent.is_none() {
                self.people[at].desk = None;
                self.people[at].desk = self.free_desk(&self.people[at].id, room);
            }
        }
        self.settle(room);
    }

    /// Puts everyone where they belong at once, after nobody looked for a while.
    pub fn settle(&mut self, room: &Room) {
        let gone = |person: &Person| matches!(person.errand, Some(Errand::Leave | Errand::Report(_)));
        self.people.retain(|person| person.carried || !gone(person));
        for at in 0..self.people.len() {
            if self.people[at].carried {
                continue;
            }
            let person = &mut self.people[at];
            (person.errand, person.says, person.doing_since) = (None, None, self.now - REST_AFTER);
            (person.arrived, person.place) = (self.now - LEAST_STAY, Place::Here);
            let wanted = self.wish(at, room);
            let place = if wanted == Place::Here { self.own_place(at) } else { wanted };
            let spot = self.spot(at, place, room);
            let person = &mut self.people[at];
            (person.place, person.x, person.y, person.target) = (place, spot.x, spot.y, spot.cell);
            (person.facing, person.pose) = (spot.facing, spot.pose);
            person.path.clear();
        }
    }

    /// Like [`Self::settle`], with everyone in the pose that fits what they do.
    pub fn arrange(&mut self, room: &Room) {
        self.settle(room);
        (0..self.people.len()).for_each(|at| self.walk(at, 0.0, room));
    }

    pub fn tell(&mut self, from: &str, to: &str, text: &str) {
        if let (Some(at), Some(_)) = (self.index(from), self.index(to))
            && self.people[at].errand.is_none()
            && from != to
        {
            self.people[at].errand = Some(Errand::Tell(to.to_owned(), text.to_owned()));
        }
    }

    fn own_place(&self, at: usize) -> Place {
        let person = &self.people[at];
        if person.is_helper() {
            let before = self.people[..at].iter().filter(|other| other.parent == person.parent).count();
            return Place::Beside(before);
        }
        person.desk.map_or(Place::Lounge(person.number as usize), |_| Place::Desk)
    }

    /// Where someone should be, given what they do.
    fn wish(&self, at: usize, room: &Room) -> Place {
        let person = &self.people[at];
        let lasted = self.now - person.doing_since;
        let nearest = |spots: &[Spot], make: fn(usize) -> Place| {
            if let Some(mine) = (0..spots.len()).find(|index| person.place == make(*index)) {
                return Some(make(mine));
            }
            let free = (0..spots.len())
                .filter(|index| !self.people.iter().any(|other| other.id != person.id && other.place == make(*index)));
            let distance = |index: &usize| {
                let spot = &spots[*index];
                ((spot.x - person.x).abs() + (spot.y - person.y).abs()) as i32
            };
            free.min_by_key(distance).map(make)
        };
        let station = match person.doing {
            Doing::Running => nearest(&room.servers, Place::Server),
            Doing::Reading => nearest(&room.shelves, Place::Shelf),
            Doing::Browsing => nearest(&room.booths, Place::Booth),
            // Stays where the question came up.
            Doing::Waiting => return if person.place == Place::Here { self.own_place(at) } else { person.place },
            Doing::Idle if lasted < REST_AFTER => return person.place,
            Doing::Idle if person.is_helper() => None,
            Doing::Idle => return self.rest(at, room),
            _ => None,
        };
        match station {
            Some(place) if lasted >= WORTH_WALKING => place,
            // Fast changes of tools do not send anyone back and forth.
            _ if self.now - person.arrived < LEAST_STAY && person.place != Place::Here => person.place,
            Some(_) if !matches!(person.place, Place::Here | Place::Lounge(_)) => person.place,
            _ => self.own_place(at),
        }
    }

    /// Somewhere to relax, and now and then somewhere else.
    fn rest(&self, at: usize, room: &Room) -> Place {
        let person = &self.people[at];
        if matches!(person.place, Place::Lounge(_)) && self.now < person.stroll_at {
            return person.place;
        }
        let count = room.lounge.len();
        let start = noise(person.number as i32, (self.now / 10.0) as i32) as usize;
        let free = |spot: &usize| {
            let taken = |other: &Person| matches!(other.place, Place::Lounge(taken) if taken % count == *spot);
            !self.people.iter().any(|other| other.id != person.id && taken(other))
        };
        let place = (0..count).map(|step| (start + step) % count).find(free);
        // The lounge is full: stay at the desk.
        place.map_or_else(|| self.own_place(at), Place::Lounge)
    }

    fn spot(&self, at: usize, place: Place, room: &Room) -> Spot {
        let person = &self.people[at];
        match place {
            Place::Desk => person.desk.and_then(|desk| room.seats.get(desk)).copied().unwrap_or(room.door),
            Place::Shelf(index) => room.shelves[index % room.shelves.len()],
            Place::Server(index) => room.servers[index % room.servers.len()],
            Place::Booth(index) => room.booths[index % room.booths.len()],
            Place::Lounge(index) => room.lounge[index % room.lounge.len()],
            Place::Door => room.door,
            Place::Here => Spot {
                cell: room.cell_at(person.x, person.y),
                x: person.x,
                y: person.y,
                facing: person.facing,
                pose: Pose::Standing,
            },
            Place::Beside(number) => {
                let boss = person.parent.as_deref().and_then(|id| self.index(id)).map(|at| &self.people[at]);
                let Some(boss) = boss else { return room.door };
                // Around the desk, so that the boss can come and go.
                let seat = boss.desk.and_then(|desk| room.seats.get(desk));
                let (x, y) = seat.map_or_else(|| room.cell_at(boss.x, boss.y), |seat| seat.cell);
                let around = [(2, 0), (-1, 0), (2, 1), (-1, 1), (0, 1), (1, 1), (2, -1), (-1, -1), (0, 2), (1, 2)];
                let free: Vec<Cell> =
                    around.iter().map(|(dx, dy)| (x + dx, y + dy)).filter(|cell| room.is_free(*cell)).collect();
                let cell = free.get(number % free.len().max(1)).copied().unwrap_or((x, y));
                let mut spot = Spot::at(cell, if cell.0 < x { Facing::Right } else { Facing::Left });
                // More helpers than places stand a little apart.
                spot.x += (number / free.len().max(1)) as f32 * 4.0;
                spot
            }
        }
    }

    /// Moves everything on. Returns whether anything moves.
    pub fn tick(&mut self, seconds: f32, room: &Room) -> bool {
        self.now += f64::from(seconds);
        for at in 0..self.people.len() {
            self.decide(at, room);
            self.walk(at, seconds, room);
        }
        self.people.retain(|person| {
            !(person.is_leaving() && person.place == Place::Door && person.path.is_empty() && !person.carried)
        });
        self.people.iter().any(Person::is_walking)
    }

    fn decide(&mut self, at: usize, room: &Room) {
        let now = self.now;
        let person = &mut self.people[at];
        if person.says.as_ref().is_some_and(|(_, until)| *until < now) {
            person.says = None;
            if !person.is_leaving() {
                // It told what it had to tell.
                person.errand = matches!(person.errand, Some(Errand::Report(_))).then_some(Errand::Leave);
            }
        }
        if person.carried {
            return;
        }
        let other = match &person.errand {
            Some(Errand::Leave) => return self.go(at, Place::Door, None, room),
            Some(Errand::Tell(to, _) | Errand::Report(to)) => Some(to.clone()),
            None => None,
        };
        if let Some(other) = other {
            let Some(to) = self.index(&other).map(|at| &self.people[at]).filter(|to| !to.is_leaving()) else {
                let person = &mut self.people[at];
                person.errand = matches!(person.errand, Some(Errand::Report(_))).then_some(Errand::Leave);
                return;
            };
            if self.people[at].says.is_some() {
                return;
            }
            let cell = beside(to, room);
            let (facing, here) = (
                if cell.0 < room.cell_at(to.x, to.y).0 { Facing::Right } else { Facing::Left },
                room.cell_at(self.people[at].x, self.people[at].y),
            );
            if here == cell && self.people[at].path.is_empty() {
                let person = &mut self.people[at];
                let text = match &person.errand {
                    Some(Errand::Tell(_, text)) => text.clone(),
                    _ => "Done".to_owned(),
                };
                let time = if text.len() < 12 { 1.8 } else { SPEECH };
                (person.facing, person.pose, person.place) = (facing, Pose::Standing, Place::Here);
                person.says = Some((text, now + time));
                return;
            }
            return self.go(at, Place::Here, Some(Spot::at(cell, facing)), room);
        }
        let place = self.wish(at, room);
        self.go(at, place, None, room);
    }

    fn go(&mut self, at: usize, place: Place, exact: Option<Spot>, room: &Room) {
        let spot = exact.unwrap_or_else(|| self.spot(at, place, room));
        let now = self.now;
        let person = &mut self.people[at];
        let same = person.place == place && person.target == spot.cell;
        if same || (place == Place::Here && exact.is_none()) {
            return;
        }
        if matches!(place, Place::Lounge(_)) {
            person.stroll_at = now + 25.0 + f64::from(noise(person.number as i32, now as i32) % 50);
        }
        let from = room.cell_at(person.x, person.y);
        let way = room.way(from, spot.cell);
        (person.place, person.target) = (place, spot.cell);
        person.path = way.into_iter().map(center).collect();
        // The last step leads to the exact point, such as the middle of a chair.
        person.path.pop();
        person.path.push((spot.x, spot.y));
        person.path.reverse();
    }

    fn walk(&mut self, at: usize, seconds: f32, room: &Room) {
        let person = &self.people[at];
        if person.carried {
            return;
        }
        if person.path.is_empty() {
            let spot = if person.place == Place::Here { None } else { Some(self.spot(at, person.place, room)) };
            let beat = (self.now * 5.0 + f64::from(person.number % 7)) as i64;
            let person = &mut self.people[at];
            if let Some(spot) = spot {
                (person.facing, person.pose) = (spot.facing, spot.pose);
            }
            match person.doing {
                Doing::Waiting if person.errand.is_none() => {
                    (person.facing, person.pose) = (Facing::Down, Pose::Calling(beat / 2 % 2 == 0));
                }
                Doing::Asleep if person.place == Place::Desk => person.pose = Pose::Asleep,
                Doing::Writing if person.place == Place::Desk => person.pose = Pose::Typing(beat % 2 == 0),
                Doing::Running | Doing::Reading | Doing::Browsing if person.place == Place::Desk => {
                    person.pose = Pose::Typing(beat / 2 % 2 == 0);
                }
                _ => {}
            }
            return;
        }
        let person = &mut self.people[at];
        // Helpers are quick on their feet, and everyone hurries a little over long distances.
        let speed =
            if person.parent.is_some() { SPEED * 1.35 } else { SPEED * (1.0 + person.path.len() as f32 / 40.0) };
        let mut left = speed * seconds;
        while let Some(&(x, y)) = person.path.last() {
            let (dx, dy) = (x - person.x, y - person.y);
            let distance = dx.hypot(dy);
            if distance > 0.5 {
                person.facing = match (dx.abs() > dy.abs(), dx > 0.0, dy > 0.0) {
                    (true, true, _) => Facing::Right,
                    (true, false, _) => Facing::Left,
                    (false, _, true) => Facing::Down,
                    (false, _, false) => Facing::Up,
                };
            }
            if distance > left {
                person.x += dx / distance * left;
                person.y += dy / distance * left;
                person.walked += left;
                break;
            }
            left -= distance;
            person.walked += distance;
            (person.x, person.y) = (x, y);
            person.path.pop();
            person.arrived = self.now;
        }
        person.pose = if (person.walked / 7.0) as i32 % 2 == 0 { Pose::Walking(false) } else { Pose::Walking(true) };
    }

    pub fn bubble(&self, person: &Person) -> Option<Bubble> {
        if let Some((text, _)) = &person.says {
            return Some(Bubble::Says(text.clone()));
        }
        if person.carried || person.errand.is_some() {
            return None;
        }
        match person.doing {
            Doing::Waiting => Some(Bubble::Calling),
            Doing::Failed => Some(Bubble::Failed),
            Doing::Asleep => Some(Bubble::Asleep),
            Doing::Thinking => Some(Bubble::Thinking),
            _ => None,
        }
    }

    // ---- what the user does with them ----

    pub fn grab(&mut self, id: &str) {
        if let Some(at) = self.index(id) {
            let person = &mut self.people[at];
            (person.carried, person.pose) = (true, Pose::Carried);
            person.path.clear();
        }
    }

    pub fn carry(&mut self, x: f32, y: f32) {
        if let Some(person) = self.people.iter_mut().find(|person| person.carried) {
            (person.x, person.y, person.facing) = (x, y, Facing::Down);
        }
    }

    /// Who is in the air, and what is below.
    pub fn carried(&self, room: &Room) -> Option<(&Person, Dropped)> {
        let person = self.people.iter().find(|person| person.carried)?;
        let (x, y) = (person.x, person.y);
        let near = |spot: &Spot, reach: f32| (spot.x - x).abs() < reach && (spot.y - y).abs() < reach + 6.0;
        if near(&room.door, 18.0) || (y < room.door.y && (x - room.door.x).abs() < 16.0) {
            return Some((person, Dropped::Door));
        }
        let hit = |other: &&Person| !other.carried && (other.x - x).abs() < 10.0 && (other.y - y).abs() < 16.0;
        if let Some(other) = self.people.iter().find(hit) {
            return Some((person, Dropped::On(other.id.clone())));
        }
        let desk = room.seats.iter().position(|seat| near(seat, 18.0)).filter(|_| !person.is_helper());
        Some((person, desk.map_or(Dropped::Nowhere, Dropped::Desk)))
    }

    /// Lets go. Whoever was carried walks back, or to the new desk.
    pub fn drop(&mut self, room: &Room) -> Option<(String, Dropped)> {
        let (id, below) = self.carried(room).map(|(person, below)| (person.id.clone(), below))?;
        let at = self.index(&id)?;
        let person = &mut self.people[at];
        (person.carried, person.pose, person.place, person.target) = (false, Pose::Standing, Place::Here, (-1, -1));
        // Stays for a moment, so that one sees where it landed.
        person.arrived = self.now;
        person.y = person.y.max((crate::room::WALL * crate::room::TILE + 12) as f32);
        if let Dropped::Desk(desk) = below {
            self.give_desk(&id, desk);
        }
        Some((id, below))
    }

    /// Whoever sat there takes the desk that becomes free.
    fn give_desk(&mut self, id: &str, desk: usize) {
        let Some(at) = self.index(id) else { return };
        let old = self.people[at].desk;
        if old == Some(desk) {
            return;
        }
        if let Some(other) = self.people.iter_mut().find(|other| other.desk == Some(desk)) {
            other.desk = old;
            other.target = (-1, -1);
            if let (Some(old), true) = (old, self.assigned.contains_key(&other.id)) {
                self.assigned.insert(other.id.clone(), old);
            }
        }
        self.people[at].desk = Some(desk);
        self.assigned.insert(id.to_owned(), desk);
    }
}

/// A free tile next to someone.
fn beside(to: &Person, room: &Room) -> Cell {
    let (x, y) = room.cell_at(to.x, to.y);
    let around = [(1, 0), (-1, 0), (2, 0), (-1, 1), (1, 1), (0, 1), (2, 1), (-2, 0), (0, -1)];
    around.iter().map(|(dx, dy)| (x + dx, y + dy)).find(|cell| room.is_free(*cell)).unwrap_or((x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guest(id: &str, doing: Doing) -> Guest {
        Guest { id: id.into(), doing, ..Guest::default() }
    }

    fn helper(id: &str, parent: &str, doing: Doing) -> Guest {
        Guest { parent: Some(parent.into()), ..guest(id, doing) }
    }

    fn run(sim: &mut Sim, room: &Room, seconds: f32) {
        for _ in 0..(seconds * 30.0) as i32 {
            sim.tick(1.0 / 30.0, room);
        }
    }

    fn office() -> (Sim, Room) {
        let (mut sim, room) = (Sim::new(HashMap::new()), Room::new(32, 21));
        sim.update(&[], &room);
        (sim, room)
    }

    #[test]
    fn a_session_comes_in_works_and_leaves() {
        let (mut sim, room) = office();
        sim.update(&[guest("a", Doing::Writing)], &room);
        assert_eq!((sim.people[0].x, sim.people[0].y), (room.door.x, room.door.y));
        run(&mut sim, &room, 20.0);
        assert!(sim.people[0].sits_at_desk());
        assert!(matches!(sim.people[0].pose, Pose::Typing(_)));
        sim.update(&[], &room);
        run(&mut sim, &room, 20.0);
        assert!(sim.people.is_empty());
    }

    #[test]
    fn who_was_there_before_does_not_come_in_again() {
        let (mut sim, room) = (Sim::new(HashMap::new()), Room::new(32, 21));
        sim.update(&[guest("a", Doing::Writing), helper("b", "a", Doing::Thinking)], &room);
        assert!(sim.people[0].sits_at_desk());
        assert!(!sim.tick(0.1, &room));
    }

    #[test]
    fn long_tools_lead_to_their_place_and_short_ones_do_not() {
        let (mut sim, room) = office();
        sim.update(&[guest("a", Doing::Writing)], &room);
        run(&mut sim, &room, 20.0);
        for _ in 0..10 {
            sim.update(&[guest("a", Doing::Running)], &room);
            run(&mut sim, &room, 0.5);
            sim.update(&[guest("a", Doing::Reading)], &room);
            run(&mut sim, &room, 0.5);
        }
        assert!(sim.people[0].sits_at_desk());
        for (doing, spots) in
            [(Doing::Running, &room.servers), (Doing::Reading, &room.shelves), (Doing::Browsing, &room.booths)]
        {
            sim.update(&[guest("a", doing)], &room);
            run(&mut sim, &room, 25.0);
            let person = &sim.people[0];
            assert!(spots.iter().any(|spot| (spot.x, spot.y) == (person.x, person.y)), "{doing:?}");
        }
        sim.update(&[guest("a", Doing::Writing)], &room);
        run(&mut sim, &room, 25.0);
        assert!(sim.people[0].sits_at_desk());
    }

    #[test]
    fn waiting_shows_at_once_and_idle_rests() {
        let (mut sim, room) = office();
        sim.update(&[guest("a", Doing::Writing)], &room);
        run(&mut sim, &room, 20.0);
        sim.update(&[guest("a", Doing::Waiting)], &room);
        run(&mut sim, &room, 0.1);
        assert!(matches!(sim.people[0].pose, Pose::Calling(_)));
        assert_eq!(sim.bubble(&sim.people[0]), Some(Bubble::Calling));
        sim.update(&[guest("a", Doing::Idle)], &room);
        run(&mut sim, &room, 22.0);
        assert!(!sim.people[0].sits_at_desk());
        assert_eq!(sim.bubble(&sim.people[0]), None);
    }

    #[test]
    fn helpers_appear_at_their_boss_and_report_before_they_leave() {
        let (mut sim, room) = office();
        sim.update(&[guest("a", Doing::Writing)], &room);
        run(&mut sim, &room, 20.0);
        let both = [guest("a", Doing::Writing), helper("b", "a", Doing::Writing)];
        sim.update(&both, &room);
        assert_eq!((sim.people[1].x, sim.people[1].y), (sim.people[0].x, sim.people[0].y));
        run(&mut sim, &room, 5.0);
        sim.update(&both[..1], &room);
        let mut reported = false;
        for _ in 0..900 {
            sim.tick(1.0 / 30.0, &room);
            reported |= sim.people.iter().any(|person| sim.bubble(person) == Some(Bubble::Says("Done".into())));
        }
        assert!(reported);
        assert_eq!(sim.people.len(), 1);
    }

    #[test]
    fn messages_are_delivered_in_person() {
        let (mut sim, room) = office();
        let all = [guest("a", Doing::Writing), guest("b", Doing::Writing)];
        sim.update(&all, &room);
        run(&mut sim, &room, 25.0);
        sim.tell("a", "b", "The tests are green");
        sim.tell("a", "nobody", "x");
        let mut spoke_at = None;
        for _ in 0..1200 {
            sim.tick(1.0 / 30.0, &room);
            if matches!(sim.bubble(&sim.people[0]), Some(Bubble::Says(_))) && spoke_at.is_none() {
                spoke_at = Some((sim.people[0].x - sim.people[1].x).hypot(sim.people[0].y - sim.people[1].y));
            }
        }
        assert!(spoke_at.unwrap() < 48.0, "{spoke_at:?}");
        assert!(sim.people[0].sits_at_desk());
    }

    #[test]
    fn dragging_gives_desks_and_swaps_them() {
        let (mut sim, room) = office();
        let all = [guest("a", Doing::Writing), guest("b", Doing::Writing), helper("h", "a", Doing::Thinking)];
        sim.update(&all, &room);
        run(&mut sim, &room, 25.0);
        let (first, second) = (sim.people[0].desk.unwrap(), sim.people[1].desk.unwrap());
        sim.grab("a");
        let seat = room.seats[second];
        sim.carry(seat.x + 13.0, seat.y);
        assert_eq!(sim.drop(&room), Some(("a".into(), Dropped::Desk(second))));
        assert_eq!((sim.people[0].desk, sim.people[1].desk), (Some(second), Some(first)));
        run(&mut sim, &room, 25.0);
        assert!(sim.people[0].sits_at_desk() && sim.people[1].sits_at_desk());
        sim.grab("a");
        sim.carry(sim.people[1].x, sim.people[1].y);
        assert_eq!(sim.drop(&room), Some(("a".into(), Dropped::On("b".into()))));
        sim.grab("h");
        sim.carry(room.door.x, room.door.y);
        assert_eq!(sim.drop(&room), Some(("h".into(), Dropped::Door)));
        assert_eq!(sim.drop(&room), None);
        // Remembered for the next time.
        assert_eq!(sim.assigned.get("a"), Some(&second));
    }

    #[test]
    fn a_crowd_fits_and_survives_a_smaller_room() {
        let (mut sim, room) = office();
        let mut all: Vec<Guest> = (0..60)
            .map(|n| guest(&format!("g{n}"), [Doing::Writing, Doing::Idle, Doing::Running, Doing::Browsing][n % 4]))
            .collect();
        all.extend((0..30).map(|n| helper(&format!("h{n}"), "g0", Doing::Reading)));
        sim.update(&all, &room);
        run(&mut sim, &room, 30.0);
        let small = Room::new(26, 15);
        sim.moved(&small);
        run(&mut sim, &small, 30.0);
        sim.update(&[], &small);
        run(&mut sim, &small, 60.0);
        assert!(sim.people.is_empty());
    }
}
