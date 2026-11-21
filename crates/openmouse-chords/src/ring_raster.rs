//! Platform-neutral ring rasterisation.
//!
//! The result is a row-major, top-down list of premultiplied BGRA pixels ready
//! for a Windows 32-bit DIB (`0xAARRGGBB` on little-endian).

/// Renders a 1 px anti-aliased ring into a transparent square bitmap.
///
/// `radius` is the ring's inner edge and `thickness` its band width. The ring
/// midline is therefore `radius + thickness / 2`. Colours are premultiplied so
/// a pixel can be uploaded directly with `AC_SRC_ALPHA`.
pub fn ring_pixels(
    size: u32,
    radius: f32,
    thickness: f32,
    rgb: (u8, u8, u8),
    opacity: u8,
) -> Vec<u32> {
    let side = size as usize;
    let mut pixels = vec![0u32; side.saturating_mul(side)];
    if side == 0 {
        return pixels;
    }
    let centre = size as f32 / 2.0;
    let midline = radius + thickness / 2.0;
    let half = thickness / 2.0;
    let opacity = (opacity as f32 / 255.0).clamp(0.0, 1.0);

    for y in 0..side {
        let dy = (y as f32 + 0.5) - centre;
        for x in 0..side {
            let dx = (x as f32 + 0.5) - centre;
            let distance = (dx * dx + dy * dy).sqrt();
            let coverage = (0.5 - (distance - midline).abs() + half).clamp(0.0, 1.0);
            let alpha = (coverage * opacity * 255.0).round().clamp(0.0, 255.0) as u32;
            if alpha == 0 {
                continue;
            }
            let scale = |channel: u8| u32::from(channel) * alpha / 255;
            let red = scale(rgb.0);
            let green = scale(rgb.1);
            let blue = scale(rgb.2);
            pixels[y * side + x] = (alpha << 24) | (red << 16) | (green << 8) | blue;
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::ring_pixels;

    const SIZE: u32 = 100;
    const RADIUS: f32 = 40.0;
    const THICKNESS: f32 = 2.0;

    fn alpha(pixels: &[u32], x: usize, y: usize) -> u32 {
        pixels[y * SIZE as usize + x] >> 24
    }

    #[test]
    fn bitmap_has_the_requested_size() {
        let pixels = ring_pixels(SIZE, RADIUS, THICKNESS, (255, 0, 0), 255);
        assert_eq!(pixels.len(), SIZE as usize * SIZE as usize);
    }

    #[test]
    fn centre_and_the_outside_edge_are_transparent() {
        let pixels = ring_pixels(SIZE, RADIUS, THICKNESS, (255, 0, 0), 255);
        assert_eq!(alpha(&pixels, 50, 50), 0);
        // Pixel centre is ~43.5 px from the ring centre, i.e. radius +
        // thickness + 1.5.
        assert_eq!(alpha(&pixels, 93, 50), 0);
    }

    #[test]
    fn ring_midline_keeps_the_requested_opacity() {
        let pixels = ring_pixels(SIZE, RADIUS, THICKNESS, (255, 0, 0), 200);
        let midline = RADIUS + THICKNESS / 2.0;
        let x = (50.0 + midline).round() as usize;
        let alpha = alpha(&pixels, x, 50);
        assert!(alpha.abs_diff(200) <= 3, "alpha was {alpha}");
    }

    #[test]
    fn colour_channels_are_premultiplied() {
        let pixels = ring_pixels(SIZE, RADIUS, THICKNESS, (200, 100, 50), 128);
        for pixel in pixels {
            let alpha = pixel >> 24;
            assert!((pixel >> 16) & 0xFF <= alpha);
            assert!((pixel >> 8) & 0xFF <= alpha);
            assert!(pixel & 0xFF <= alpha);
        }
    }
}
