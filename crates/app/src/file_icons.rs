//! Coloured icons for files and folders, from https://github.com/yusifaliyevpro/vscode-icons
//! (see `file-icons/LICENSE`). `scripts/file-icons` draws them into one picture.

use std::collections::HashMap;

use egui::{Color32, ColorImage, Context, Id, Painter, Pos2, Rect, TextureHandle, TextureOptions, pos2, vec2};

/// Keep in step with `scripts/file-icons`.
const SIDE: f32 = 32.0;
const GAP: f32 = 2.0;
const COLUMNS: usize = 28;
const FILE: usize = 0;
const FOLDER: usize = 1;

/// Which icon belongs to a name. All lower case.
struct Names {
    files: HashMap<&'static str, usize>,
    endings: HashMap<&'static str, usize>,
    folders: HashMap<&'static str, usize>,
}

static NAMES: std::sync::LazyLock<Names> = std::sync::LazyLock::new(|| {
    let mut names = Names { files: HashMap::new(), endings: HashMap::new(), folders: HashMap::new() };
    for line in include_str!("../file-icons/names.txt").lines() {
        let mut parts = line.split('\t');
        let (Some(what), Some(name), Some(place)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let list = match what {
            "f" => &mut names.files,
            "e" => &mut names.endings,
            _ => &mut names.folders,
        };
        list.insert(name, place.parse().unwrap_or(FILE));
    }
    names
});

/// The icon of a file: by its whole name, then by its longest known ending.
fn of_file(name: &str) -> usize {
    let name = name.to_lowercase();
    let endings = || name.match_indices('.').find_map(|(at, _)| NAMES.endings.get(&name[at + 1..]));
    NAMES.files.get(name.as_str()).or_else(endings).copied().unwrap_or(FILE)
}

/// The icon of an open folder follows that of the closed one.
fn of_folder(name: &str, open: bool) -> usize {
    NAMES.folders.get(name.to_lowercase().as_str()).copied().unwrap_or(FOLDER) + usize::from(open)
}

pub fn file(painter: &Painter, center: Pos2, name: &str, size: f32) {
    paint(painter, center, of_file(name), size);
}

pub fn folder(painter: &Painter, center: Pos2, name: &str, open: bool, size: f32) {
    paint(painter, center, of_folder(name, open), size);
}

fn paint(painter: &Painter, center: Pos2, place: usize, size: f32) {
    let texture = texture(painter.ctx());
    let [width, height] = texture.resolution().map(|side| side as f32);
    let corner = vec2((place % COLUMNS) as f32, (place / COLUMNS) as f32) * (SIDE + GAP);
    let part = Rect::from_min_size(corner.to_pos2(), vec2(SIDE, SIDE));
    let uv = Rect::from_min_max(
        pos2(part.left() / width, part.top() / height),
        pos2(part.right() / width, part.bottom() / height),
    );
    // On whole pixels, so that edges stay sharp.
    let density = painter.pixels_per_point();
    let size = (size * density).round() / density;
    let corner = ((center - vec2(size, size) / 2.0).to_vec2() * density).round() / density;
    painter.image(texture.id(), Rect::from_min_size(corner.to_pos2(), vec2(size, size)), uv, Color32::WHITE);
}

/// Unpacked when the first file is shown.
fn texture(ctx: &Context) -> TextureHandle {
    let id = Id::unique("file-icons");
    if let Some(texture) = ctx.data(|data| data.get_temp(id)) {
        return texture;
    }
    let picture = match eframe::icon_data::from_png_bytes(include_bytes!("../file-icons/icons.png")) {
        Ok(icons) => ColorImage::from_rgba_unmultiplied([icons.width as usize, icons.height as usize], &icons.rgba),
        Err(_) => ColorImage::filled([1, 1], Color32::TRANSPARENT),
    };
    let texture = ctx.load_texture("file-icons", picture, TextureOptions::LINEAR);
    ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
    texture
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_go_before_endings_and_long_endings_before_short_ones() {
        let toml = of_file("settings.toml");
        assert_ne!(of_file("Cargo.toml"), toml);
        assert_eq!(of_file("a.b.TOML"), toml);
        assert_ne!(of_file("app.d.ts"), of_file("app.ts"));
        assert_eq!(of_file("what"), FILE);
        assert_eq!(of_file("what.is.this-ending"), FILE);
    }

    #[test]
    fn folders_open() {
        assert_eq!((of_folder("something", false), of_folder("something", true)), (FOLDER, FOLDER + 1));
        assert_ne!(of_folder("src", false), FOLDER);
        assert_eq!(of_folder("SRC", true), of_folder("src", false) + 1);
    }

    #[test]
    fn every_icon_is_in_the_picture() {
        let icons = eframe::icon_data::from_png_bytes(include_bytes!("../file-icons/icons.png")).unwrap();
        let cell = (SIDE + GAP) as usize;
        assert_eq!(icons.width as usize, COLUMNS * cell);
        let places = icons.height as usize / cell * COLUMNS;
        let names = &*NAMES;
        // An open folder has the next place.
        let last = names.files.values().chain(names.endings.values()).chain(names.folders.values()).max().unwrap();
        assert!(last + 1 < places, "{last} of {places}");
    }
}
