// The app's logo and how it is made smaller. `build.rs` includes this file too, so it uses only the
// standard library.
//
// `assets/logo_256.rgba` is `docs/assets/logo.svg` drawn at 256x256: plain RGBA bytes, not
// premultiplied. Draw it again when the SVG changes.

/// Width and height of [`LOGO_RGBA`].
pub(crate) const LOGO_SIZE: usize = 256;
pub(crate) const LOGO_RGBA: &[u8] = include_bytes!("assets/logo_256.rgba");

/// The logo at `size`x`size` pixels, at most [`LOGO_SIZE`], as RGBA bytes. Every pixel is the
/// average of the area it covers, so small sizes stay sharp and do not flicker.
pub(crate) fn logo_rgba(size: usize) -> Vec<u8> {
    let size = size.clamp(1, LOGO_SIZE);
    if size == LOGO_SIZE {
        return LOGO_RGBA.to_vec();
    }
    let scale = LOGO_SIZE as f32 / size as f32;
    // The source pixels under one target pixel, and how much of each it covers.
    let covered = |at: usize| {
        let (from, to) = (at as f32 * scale, (at + 1) as f32 * scale);
        (from as usize..(to.ceil() as usize).min(LOGO_SIZE))
            .map(move |s| (s, (s as f32 + 1.0).min(to) - (s as f32).max(from)))
    };
    let mut out = Vec::with_capacity(size * size * 4);
    for row in 0..size {
        for col in 0..size {
            let mut rgb = [0.0f32; 3];
            let mut alpha = 0.0f32;
            for (y, height) in covered(row) {
                for (x, width) in covered(col) {
                    let pixel = &LOGO_RGBA[(y * LOGO_SIZE + x) * 4..][..4];
                    // Clear pixels must not add their colour.
                    let weight = width * height * f32::from(pixel[3]);
                    for (sum, value) in rgb.iter_mut().zip(pixel) {
                        *sum += weight * f32::from(*value);
                    }
                    alpha += weight;
                }
            }
            out.extend(rgb.map(|sum| if alpha > 0.0 { (sum / alpha).round() as u8 } else { 0 }));
            out.push((alpha / (scale * scale)).round() as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_size_keeps_clear_corners_and_a_solid_middle() {
        assert_eq!(LOGO_RGBA.len(), LOGO_SIZE * LOGO_SIZE * 4);
        for size in [16, 24, 28, 42, 48, 64, 128, 256] {
            let pixels = logo_rgba(size);
            assert_eq!(pixels.len(), size * size * 4);
            assert!(pixels[3] < 128, "corner at {size}");
            let middle = (size / 2 * size + size / 2) * 4;
            assert_eq!(pixels[middle + 3], 255, "middle at {size}");
        }
    }
}
