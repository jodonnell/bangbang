//! The room's surfaces: one texture array made at load, a layer a [`Surface`] (varnished planks,
//! wallpaper with a cog pattern, panelling), which `look::baked`'s shader lays over the baked
//! light. A texel holds the surface's slope along and across (red and green, for relief), its
//! brightness (blue, multiplied into the room's colours) and how much it shines (alpha). Worked
//! out from a height in metres, so the relief is the right depth for the size it is drawn at.

use godot::classes::image::Format;
use godot::classes::{Image, Texture2DArray};
use godot::prelude::*;

/// The textures' side (px).
pub(crate) const SIZE: usize = 1024;
/// Planks across the plank layer.
const PLANKS: usize = 8;
/// The steepest slope a texel holds (the shader multiplies by it).
pub(crate) const STEEPEST: f32 = 0.8;

/// A layer of the texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Surface {
    Planks,
    Wallpaper,
    Panels,
}

impl Surface {
    const ALL: [Self; 3] = [Self::Planks, Self::Wallpaper, Self::Panels];

    /// Its layer in the texture.
    pub(crate) fn layer(self) -> f32 {
        match self {
            Self::Planks => 0.0,
            Self::Wallpaper => 1.0,
            Self::Panels => 2.0,
        }
    }

    /// The metres the texture spans along (its x) and across.
    pub(crate) fn span(self) -> (f32, f32) {
        match self {
            Self::Planks => (1.6, 1.0),
            Self::Wallpaper | Self::Panels => (1.0, 1.0),
        }
    }

    fn texel(self, x: usize, y: usize) -> Texel {
        match self {
            Self::Planks => planks(x, y),
            Self::Wallpaper => wallpaper(x, y),
            Self::Panels => panels(x, y),
        }
    }

    /// The layer's pixels, RGBA.
    fn pixels(self) -> Vec<u8> {
        pixels(SIZE, self.span(), STEEPEST, |x, y| self.texel(x, y))
    }
}

/// The RGBA pixels of a repeating texture `size` px a side that spans `span` metres: the slope of
/// `texel`'s heights (as a part of `steepest`), its shade and its gloss.
pub(crate) fn pixels(
    size: usize,
    span: (f32, f32),
    steepest: f32,
    texel: impl Fn(usize, usize) -> Texel,
) -> Vec<u8> {
    let texels: Vec<Texel> = (0..size * size)
        .map(|i| texel(i % size, i / size))
        .collect();
    let height = |x: usize, y: usize| texels[(y % size) * size + x % size].height;
    #[allow(clippy::cast_precision_loss)] // A texture's side.
    let per_metre = |span: f32| size as f32 / span / 2.0;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 255.
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let slope = |rise: f32, per_metre: f32| byte(rise * per_metre / steepest * 0.5 + 0.5);
    let mut data = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let t = &texels[y * size + x];
            data.extend([
                slope(
                    height(x + 1, y) - height(x + size - 1, y),
                    per_metre(span.0),
                ),
                slope(
                    height(x, y + 1) - height(x, y + size - 1),
                    per_metre(span.1),
                ),
                byte(t.shade),
                byte(t.gloss),
            ]);
        }
    }
    data
}

/// A point of a surface: its height (m), brightness and gloss (0 to 1).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Texel {
    pub(crate) height: f32,
    pub(crate) shade: f32,
    pub(crate) gloss: f32,
}

/// A repeatable pseudo-random value, 0 to 1, for a lattice point.
pub(crate) fn noise(x: usize, y: usize, seed: u32) -> f32 {
    #[allow(clippy::cast_possible_truncation)] // A texture's pixels.
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ seed.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    #[allow(clippy::cast_precision_loss)] // 16 bits.
    let v = ((h ^ (h >> 15)) & 0xFFFF) as f32 / 65_535.0;
    v
}

/// Noise over the texture (repeating), `cell` pixels between its values along and across.
pub(crate) fn smooth_noise(x: usize, y: usize, cell: (usize, usize), seed: u32) -> f32 {
    let along = |v: usize, cell: usize| {
        #[allow(clippy::cast_precision_loss)] // A texture's pixels.
        let t = (v % cell) as f32 / cell as f32;
        let n = SIZE / cell;
        (v / cell % n, (v / cell + 1) % n, t * t * (3.0 - 2.0 * t))
    };
    let ((x0, x1, tx), (y0, y1, ty)) = (along(x, cell.0), along(y, cell.1));
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(
        mix(noise(x0, y0, seed), noise(x1, y0, seed), tx),
        mix(noise(x0, y1, seed), noise(x1, y1, seed), tx),
        ty,
    )
}

/// 0 below `from`, 1 above `to`, smooth between.
pub(crate) fn step(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The grain of a board running along x: (-0.5 to 0.5) broad figure and fine pores.
pub(crate) fn grain(x: usize, y: usize, seed: u32) -> (f32, f32) {
    let broad = smooth_noise(x, y, (256, 8), 11 + seed) * 0.6
        + smooth_noise(x, y, (256, 32), 51 + seed) * 0.4
        - 0.5;
    let fine = smooth_noise(x, y, (64, 2), 31 + seed) - 0.5;
    (broad, fine)
}

/// How worn the varnish is at a pixel, 0 to 1: what breaks the lamps' reflections up.
fn wear(x: usize, y: usize) -> f32 {
    smooth_noise(x, y, (128, 64), 71) * 0.6 + smooth_noise(x, y, (32, 16), 72) * 0.4
}

/// Planks along x, [`PLANKS`] across y, each of its own shade and a hair higher or lower than the
/// next, rounded down to the seams between them, with one joint along each.
fn planks(x: usize, y: usize) -> Texel {
    let width = SIZE / PLANKS;
    let (plank, across) = (y / width, y % width);
    #[allow(clippy::cast_possible_truncation)] // A few planks.
    let seed = plank as u32;
    let joint = (plank * 397 + 122) % SIZE;
    let seam = across.min(width - 1 - across).min(x.abs_diff(joint));
    #[allow(clippy::cast_precision_loss)] // Under a plank's width.
    let edge = step(0.0, 5.0, seam as f32);
    let (broad, fine) = grain(x, y, seed);
    Texel {
        height: 0.0014 * edge + 0.00025 * broad + 0.00012 * fine,
        shade: (0.74 + 0.24 * noise(plank, 7, 1) + 0.20 * broad + 0.12 * fine)
            * (0.35 + 0.65 * edge),
        gloss: edge * (0.95 - 0.55 * wear(x, y) + 0.5 * fine),
    }
}

/// Wallpaper: cogs in gold leaf in every other place of a grid, small diamonds between, on paper
/// with a faint upright stripe. Up is along x.
fn wallpaper(x: usize, y: usize) -> Texel {
    const CELL: usize = SIZE / 8;
    let (column, row) = (x / CELL, y / CELL);
    #[allow(clippy::cast_precision_loss)] // Pixels of a cell.
    let part = |v: usize| ((v % CELL) as f32 + 0.5) / CELL as f32 * 2.0 - 1.0;
    let (u, v) = (part(x), part(y));
    let leaf = if (column + row) % 2 == 0 {
        let r = u.hypot(v);
        // Ten teeth, square-ish.
        let teeth = step(-0.35, 0.35, (v.atan2(u) * 10.0).cos());
        let rim = 0.56 + 0.12 * teeth;
        let wheel = (1.0 - step(rim - 0.03, rim + 0.03, r)) * step(0.37, 0.43, r);
        let hub = (1.0 - step(0.17, 0.23, r)) * step(0.05, 0.11, r);
        // Three spokes.
        let spoke = step(0.90, 0.97, (v.atan2(u) * 1.5).cos().abs())
            * step(0.17, 0.23, r)
            * (1.0 - step(0.37, 0.43, r));
        wheel.max(hub).max(spoke)
    } else {
        1.0 - step(0.15, 0.21, u.abs() + v.abs())
    };
    let stripe = step(-0.2, 0.2, (v * std::f32::consts::PI).cos());
    let fibre = smooth_noise(x, y, (8, 2), 91) - 0.5;
    let rubbed = wear(x, y);
    Texel {
        height: 0.0003 * leaf + 0.00006 * fibre,
        shade: 0.60
            + 0.05 * stripe
            + 0.06 * fibre
            + 0.08 * (rubbed - 0.5)
            + leaf * (0.34 - 0.16 * rubbed),
        gloss: 0.06 + leaf * (0.95 - 0.5 * rubbed),
    }
}

/// Panelling a metre high (up is along x), two raised panels across, the rail's and the skirting's
/// heights left plain.
fn panels(x: usize, y: usize) -> Texel {
    const HALF: usize = SIZE / 2;
    #[allow(clippy::cast_precision_loss)] // Pixels of a metre.
    let metres = |v: usize| (v as f32 + 0.5) / SIZE as f32;
    let (up, across) = (metres(x), metres(y % HALF));
    // How far inside the panel's edge.
    let inside = (up - 0.20)
        .min(0.90 - up)
        .min(across - 0.07)
        .min(0.43 - across);
    // A groove round it, then a bevel up to its raised middle.
    let groove = 1.0 - step(0.0, 0.008, inside.abs());
    let raised = step(0.012, 0.045, inside);
    #[allow(clippy::cast_possible_truncation)] // Two panels, in and out.
    let seed = 100 + (y / HALF * 2 + usize::from(inside > 0.0)) as u32;
    let (broad, fine) = grain(x, y, seed);
    Texel {
        height: 0.008 * raised - 0.004 * groove + 0.0002 * broad + 0.0001 * fine,
        shade: (0.80 + 0.06 * raised + 0.18 * broad + 0.10 * fine) * (1.0 - 0.6 * groove),
        gloss: (1.0 - groove) * (0.85 - 0.5 * wear(x, y) + 0.3 * fine),
    }
}

/// The texture array, with mipmaps. Load time only: each layer is worked out on its own thread.
pub(crate) fn texture() -> Option<Gd<Texture2DArray>> {
    let layers: Vec<Vec<u8>> = std::thread::scope(|s| {
        let jobs = Surface::ALL.map(|surface| s.spawn(move || surface.pixels()));
        jobs.into_iter().filter_map(|job| job.join().ok()).collect()
    });
    array(SIZE, layers)
}

/// A texture array of `layers` (RGBA, `size` px a side), with mipmaps. Load time only.
pub(crate) fn array(size: usize, layers: Vec<Vec<u8>>) -> Option<Gd<Texture2DArray>> {
    let side = i32::try_from(size).ok()?;
    let mut images: Array<Gd<Image>> = Array::new();
    for pixels in layers {
        let bytes = PackedByteArray::from(pixels);
        let mut image = Image::create_from_data(side, side, false, Format::RGBA8, &bytes)?;
        image.generate_mipmaps();
        images.push(&image);
    }
    let mut texture = Texture2DArray::new_gd();
    (texture.create_from_images(&images) == godot::global::Error::OK).then_some(texture)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layers_are_numbered_in_order() {
        for (i, surface) in Surface::ALL.iter().enumerate() {
            #[allow(clippy::cast_precision_loss)] // Three.
            let layer = i as f32;
            assert!((surface.layer() - layer).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn a_planks_seam_is_lower_darker_and_duller_than_its_middle() {
        let (seam, middle) = (planks(300, 0), planks(300, SIZE / PLANKS / 2));
        assert!(seam.height < middle.height);
        assert!(seam.shade < middle.shade * 0.6);
        assert!(seam.gloss < middle.gloss);
    }

    #[test]
    fn the_wallpapers_cogs_shine_and_its_paper_does_not() {
        let cell = SIZE / 8;
        // On a cog's rim (half a cell out from its middle), and in the open corner of its cell.
        let rim = wallpaper(cell / 2 + cell / 4, cell / 2);
        let paper = wallpaper(2, 2);
        assert!(rim.gloss > paper.gloss + 0.3);
        assert!(rim.shade > paper.shade);
    }

    #[test]
    fn a_panels_middle_stands_proud_of_its_frame() {
        let at = |metres: f32| {
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            let px = (metres * SIZE as f32) as usize;
            px
        };
        assert!(panels(at(0.5), at(0.25)).height > panels(at(0.5), at(0.02)).height + 0.006);
    }
}
