//! Pictures of install options. They come from strangers, so their size and the time spent on them
//! have limits, and a picture that cannot be read is simply not shown.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fablex_install::{OptionsPlan, UnpackProgress};
use image::{ImageReader, Limits};

const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SIDE: u32 = 8_192;
const MAX_DECODED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_PICTURES: usize = 64;
/// Pictures that are not ready by then are left out, because the player waits for them.
const MAX_TIME: Duration = Duration::from_secs(4);
/// Pictures are kept no larger than this, in pixels.
const KEPT: (u32, u32) = (960, 540);

/// A picture, on the graphics card from the first time it is drawn.
pub(crate) enum Picture {
    Read(egui::ColorImage),
    Loaded(egui::TextureHandle),
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Picture")
    }
}

impl Picture {
    pub(crate) fn texture(&mut self, ctx: &egui::Context) -> egui::TextureHandle {
        if let Self::Read(image) = self {
            let image = std::mem::take(image);
            let loaded = ctx.load_texture("install_option", image, egui::TextureOptions::LINEAR);
            *self = Self::Loaded(loaded);
        }
        match self {
            Self::Loaded(texture) => texture.clone(),
            Self::Read(_) => unreachable!("loaded above"),
        }
    }
}

/// Reads the pictures of every option, by their files.
pub(crate) fn load(plan: &OptionsPlan, progress: &UnpackProgress) -> BTreeMap<PathBuf, Picture> {
    let start = Instant::now();
    let mut pictures = BTreeMap::new();
    let options = plan.steps().iter().flat_map(|s| &s.groups).flat_map(|g| &g.options);
    for path in options.filter_map(|o| o.image.as_ref()) {
        if pictures.len() >= MAX_PICTURES || start.elapsed() > MAX_TIME || progress.is_cancelled() {
            break;
        }
        if !pictures.contains_key(path) {
            if let Some(image) = read(path) {
                pictures.insert(path.clone(), Picture::Read(image));
            }
        }
    }
    pictures
}

fn read(path: &Path) -> Option<egui::ColorImage> {
    if std::fs::metadata(path).ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    reader.limits(limits);
    let mut image = reader.decode().ok()?;
    if image.width() > KEPT.0 || image.height() > KEPT.1 {
        image = image.thumbnail(KEPT.0, KEPT.1);
    }
    let image = image.to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_made_smaller_and_broken_ones_are_left_out() {
        let dir = tempfile::TempDir::new().unwrap();
        let at = |name: &str| dir.path().join(name);
        for name in ["wide.png", "wide.jpg"] {
            image::RgbImage::new(1_920, 200).save(at(name)).unwrap();
            assert_eq!(read(&at(name)).unwrap().resolution(), [960, 100], "{name}");
        }
        // The contents decide, not the name.
        std::fs::copy(at("wide.png"), at("odd.txt")).unwrap();
        assert!(read(&at("odd.txt")).is_some());

        let whole = std::fs::read(at("wide.png")).unwrap();
        std::fs::write(at("half.png"), &whole[..whole.len() / 2]).unwrap();
        // A header that claims a picture of 100,000 x 100,000.
        let mut huge = whole;
        huge[16..24].copy_from_slice(&[0, 1, 0x86, 0xA0, 0, 1, 0x86, 0xA0]);
        std::fs::write(at("huge.png"), &huge).unwrap();
        std::fs::write(at("text.png"), "no picture").unwrap();
        for name in ["half.png", "huge.png", "text.png", "none.png"] {
            assert!(read(&at(name)).is_none(), "{name}");
        }
    }
}
