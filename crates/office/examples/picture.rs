//! Paints the office to a file, and says how long that takes:
//! `picture OUT.png HOUR LAMPS SECONDS [COLUMNS ROWS]`

use std::collections::HashMap;
use std::time::Instant;

use llmdesk_office::{Doing, Guest, Office, Sim, Switches, TILE, Team};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let number = |at: usize, usual: f32| args.get(at).and_then(|text| text.parse().ok()).unwrap_or(usual);
    let (hour, lamps, seconds) = (number(2, 14.0), number(3, 0.0) > 0.0, number(4, 10.0));
    let (columns, rows) = (number(5, 33.0) as i32, number(6, 21.0) as i32);
    let switches = Switches { lamps: [lamps; 3], open: vec![false, true] };
    let mut office = Office::new(columns * TILE, rows * TILE, Sim::new(HashMap::new()), switches);
    use Doing::*;
    let doing = [Writing, Thinking, Running, Reading, Browsing, Waiting, Failed, Asleep, Idle, Idle, Idle, Writing];
    let teams = [Team::Claude, Team::Gemini, Team::Local];
    let mut guests: Vec<Guest> = (0..14)
        .map(|n| Guest { id: format!("guest {n}"), parent: None, team: teams[n % 3], doing: doing[n % doing.len()] })
        .collect();
    guests.extend((0..6).map(|n| Guest {
        id: format!("helper {n}"),
        parent: Some(format!("guest {}", n / 3)),
        team: teams[n / 3],
        doing: doing[n],
    }));
    office.update(&guests[..1]);
    office.update(&guests);
    let start = Instant::now();
    let frames = (seconds * 30.0) as u32;
    for _ in 0..frames {
        office.tick(1.0 / 30.0, hour);
        office.paint();
    }
    println!(
        "{:.3} ms for each of {frames} pictures",
        start.elapsed().as_secs_f64() * 1000.0 / f64::from(frames.max(1))
    );
    let picture = office.paint();
    const SCALE: i32 = 3;
    let (width, height) = (picture.width * SCALE, picture.height * SCALE);
    let mut bytes = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            let pixel = picture.at(x / SCALE, y / SCALE);
            bytes.extend([(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
    }
    let file = std::fs::File::create(args.get(1).expect("a file name")).expect("the file can be written");
    let mut encoder = png::Encoder::new(file, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header().and_then(|mut writer| writer.write_image_data(&bytes)).expect("the picture can be written");
}
