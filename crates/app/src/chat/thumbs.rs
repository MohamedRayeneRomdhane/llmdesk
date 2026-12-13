//! Small versions of attached pictures.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions, Vec2};
use llmdesk_core::chat::image_type;

const LARGEST: f32 = 220.0;

enum Thumb {
    Loading(Receiver<Option<ColorImage>>),
    Ready(TextureHandle),
    /// Not readable.
    Broken,
}

#[derive(Default)]
pub struct Thumbs(HashMap<PathBuf, Thumb>);

impl Thumbs {
    /// The size to show a file at, if it is a picture.
    pub fn size(&mut self, ctx: &Context, path: &Path) -> Option<Vec2> {
        if image_type(path).is_none_or(|media| media == "image/gif") {
            return None;
        }
        let thumb = self.0.entry(path.to_owned()).or_insert_with(|| {
            let (sender, pending) = mpsc::channel();
            let (path, ctx) = (path.to_owned(), ctx.clone());
            std::thread::spawn(move || {
                let _ = sender.send(load(&path));
                ctx.request_repaint();
            });
            Thumb::Loading(pending)
        });
        if let Thumb::Loading(pending) = thumb {
            *thumb = match pending.try_recv() {
                Ok(Some(picture)) => {
                    let name = path.display().to_string();
                    Thumb::Ready(ctx.load_texture(name, picture, TextureOptions::LINEAR))
                }
                Err(TryRecvError::Empty) => return Some(Vec2::splat(LARGEST / 2.0)),
                _ => Thumb::Broken,
            };
        }
        match thumb {
            Thumb::Ready(texture) => {
                let size = texture.resolution_vec2();
                Some(size * (LARGEST / size.max_elem()).min(1.0))
            }
            _ => None,
        }
    }

    pub fn texture(&self, path: &Path) -> Option<TextureId> {
        match self.0.get(path) {
            Some(Thumb::Ready(texture)) => Some(texture.id()),
            _ => None,
        }
    }
}

fn load(path: &Path) -> Option<ColorImage> {
    // Twice the size, for sharp pictures on screens with small pixels.
    let side = LARGEST as u32 * 2;
    let picture = image::open(path).ok()?;
    let small = if picture.width().max(picture.height()) > side { picture.thumbnail(side, side) } else { picture };
    let pixels = small.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([pixels.width() as usize, pixels.height() as usize], pixels.as_raw()))
}
