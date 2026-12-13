//! Draws the icons of https://github.com/yusifaliyevpro/vscode-icons into one picture.
//!
//! Run from the project folder, with a copy of that repository:
//! `cargo run --manifest-path scripts/file-icons/Cargo.toml --target-dir target/file-icons -- COPY crates/app/file-icons`

use std::collections::BTreeMap;
use std::path::Path;
use std::{env, fs};

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};

/// Keep in step with `crates/app/src/file_icons.rs`.
const SIDE: u32 = 32;
const GAP: u32 = 2;
const COLUMNS: u32 = 28;
/// Folders are almost black, which is hard to see on a dark background. This works on both.
const FOLDER: (&str, &str) = ("#45403d", "#716964");

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let [source, out] = args.as_slice() else { panic!("file-icons COPY OUT") };
    let (source, out) = (Path::new(source), Path::new(out));
    let read = |name: &str| fs::read_to_string(source.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));

    // Each entry is `name: "id"` on a line of its own, and the media lists are only names.
    let mut entries: Vec<(char, String, String)> = Vec::new();
    for (letter, file) in [('e', "fileExtensions"), ('f', "fileNames"), ('d', "folderNames")] {
        for line in read(&format!("src/icons/{file}.ts")).lines() {
            let Some((name, icon)) = line.trim().trim_end_matches(',').split_once(": \"_f") else { continue };
            let icon = icon.trim_end_matches('"').trim_start_matches("d_").trim_start_matches('_');
            entries.push((letter, name.trim_matches('"').to_lowercase(), icon.to_owned()));
        }
    }
    let media = read("src/defaults/media.ts");
    for list in media.split("export const ").skip(1) {
        let icon = list.split([':', ' ']).next().unwrap_or_default();
        // Fonts are left out there too.
        if icon != "font" {
            let names = list.split('"').skip(1).step_by(2);
            entries.extend(names.map(|name| ('e', name.to_owned(), icon.to_owned())));
        }
    }

    // The logo of Claude needs permission from Anthropic. Its files and folders look like any other.
    entries.retain(|(_, _, icon)| !icon.contains("claude"));

    // The plain ones come first. An open folder follows its closed one.
    let mut places: BTreeMap<String, usize> = BTreeMap::new();
    let mut icons = vec!["file".to_owned(), "folder".into(), "folder_open".into()];
    let mut table = String::new();
    entries.sort();
    entries.dedup_by(|a, b| (a.0, &a.1) == (b.0, &b.1));
    for (letter, name, icon) in entries {
        let place = *places.entry(icon.clone()).or_insert_with(|| {
            icons.push(icon.clone());
            if letter == 'd' {
                icons.push(format!("{icon}_open"));
            }
            icons.len() - if letter == 'd' { 2 } else { 1 }
        });
        table += &format!("{letter}\t{name}\t{place}\n");
    }

    let cell = SIDE + GAP;
    let mut picture = Pixmap::new(COLUMNS * cell, (icons.len() as u32).div_ceil(COLUMNS) * cell).unwrap();
    for (index, icon) in icons.iter().enumerate() {
        let drawing = read(&format!("icons/{icon}.svg")).replace(FOLDER.0, FOLDER.1);
        let tree = Tree::from_str(&drawing, &Options::default()).expect(icon);
        let scale = SIDE as f32 / tree.size().width().max(tree.size().height());
        let mut drawn = Pixmap::new(SIDE, SIDE).unwrap();
        resvg::render(&tree, Transform::from_scale(scale, scale), &mut drawn.as_mut());
        let (column, row) = (index as u32 % COLUMNS, index as u32 / COLUMNS);
        for y in 0..SIDE {
            let from = (y * SIDE * 4) as usize;
            let to = (((row * cell + y) * COLUMNS * cell + column * cell) * 4) as usize;
            let line = (SIDE * 4) as usize;
            picture.data_mut()[to..to + line].copy_from_slice(&drawn.data()[from..from + line]);
        }
    }
    let colors = picture.pixels().iter().map(|pixel| pixel.demultiply());
    let bytes: Vec<u8> = colors.flat_map(|c| [c.red(), c.green(), c.blue(), c.alpha()]).collect();
    let file = fs::File::create(out.join("icons.png")).unwrap();
    let mut encoder = png::Encoder::new(file, picture.width(), picture.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::Best);
    encoder.set_adaptive_filter(png::AdaptiveFilterType::NonAdaptive);
    encoder.write_header().unwrap().write_image_data(&bytes).unwrap();
    fs::write(out.join("names.txt"), table).unwrap();
    fs::copy(source.join("LICENSE"), out.join("LICENSE")).unwrap();
    println!("{} icons, {} by {}", icons.len(), picture.width(), picture.height());
}
