// DTF Craft — Copyright (c) 2026 Stéphane Glacet. Licensed under MIT OR Apache-2.0.
//! Riso Effect (DTF Craft): the look of a risograph print, for DTF printing.
//!
//! 1. Separation: each colour of the visual is split into densities (0–1) of the inks, at most
//!    two inks per colour (a risograph overprints), by least squares in optical density
//!    (`-ln` of linear light), so the overprint of the inks gives back the colour. The colours are
//!    binned (5 bits a channel) and each bin is solved once.
//! 2. Screen, per ink: a clustered grain (stochastic, the default) or round dots at the ink's own
//!    angle. Densities under the minimum dot are dropped, so no isolated dot is too small to hold
//!    on the film.
//! 3. Registration: each ink is shifted and turned a little (drawn from the seed), as the drums
//!    of a risograph never print exactly in register.
//! 4. Texture: ink grain (lighter specks inside the solids), ink voids (patches where the drum
//!    starved) and roller marks (horizontal bands).
//! 5. Overprint: the inks, in their printing order, multiplied in linear light, each by its
//!    opacity over the inks under it. An ink printed alone keeps its colour.
//!
//! The result is for DTF: alpha is 0 or 1. The visual is the paper: where no ink lands on it, its
//! white stays (printed white); outside it the film stays clear. Colours are straight sRGB.

use photocraft_color::convert::{linear_to_srgb, srgb_to_linear};
use photocraft_geom::Rect;
use serde::{Deserialize, Serialize};

use crate::Ctx;
use crate::fxutil::{rgba, set_rgba, xy};
use crate::image::Image;

/// Inks of an effect.
pub const MIN_INKS: usize = 1;
pub const MAX_INKS: usize = 8;
/// Bits per channel of the colour bins solved for the separation.
const BITS: u32 = 5;
const LEVELS: usize = 1 << BITS;
/// Lowest linear transmittance (an optical density of about 6.9).
const FLOOR: f32 = 0.001;
/// Screen angles of the inks (degrees), in printing order: the classic 30° spacing first.
const ANGLES: [f32; MAX_INKS] = [15.0, 75.0, 0.0, 45.0, 30.0, 60.0, 7.5, 52.5];
/// Lightest an ink gets in its grain specks and roller bands (share of its strength lost).
const GRAIN_LOSS: f32 = 0.45;
const ROLLER_LOSS: f32 = 0.22;
/// Densities from this up print solid: a flat colour of the visual equal to an ink is not
/// screened (its colour bin is a little off the ink).
const SOLID: f32 = 0.9;
/// Share of an ink a 100 % "voids" setting removes.
const VOID_SHARE: f32 = 0.4;

/// One ink.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RisoInk {
    /// Straight sRGB, 0–1.
    pub rgb: [f32; 3],
    /// How much it darkens the inks printed under it (0–1).
    pub opacity: f32,
}

impl Default for RisoInk {
    fn default() -> Self {
        RisoInk { rgb: [0.0; 3], opacity: 0.92 }
    }
}

/// The screen an ink is printed with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RisoScreen {
    /// Clustered stochastic grain.
    #[default]
    Grain,
    /// Round dots at the ink's angle.
    Points,
}

/// Riso Effect settings (the filter's [`crate::FilterParams::DtfRiso`] fields). Lengths are in
/// pixels (the command converts them from lpi and millimetres at the document resolution).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RisoSpec {
    /// The inks, in printing order (1–8).
    pub inks: Vec<RisoInk>,
    pub screen: RisoScreen,
    /// Screen cell (px): one line of the linescreen.
    pub cell: f32,
    /// Densities under this (0–1) are not printed.
    pub min_dot: f32,
    /// Largest shift of an ink (px).
    pub offset: f32,
    /// Largest turn of an ink (degrees).
    pub rotation: f32,
    /// Ink grain (0–1).
    pub grain: f32,
    /// Ink voids (0–1).
    pub voids: f32,
    /// Roller marks.
    pub roller: bool,
    /// One millimetre in px (scale of the voids and roller marks).
    pub mm: f32,
    /// Draw of the registration and textures.
    pub seed: u32,
}

impl Default for RisoSpec {
    fn default() -> Self {
        // 300 ppi: 25 lpi, 0.3 mm, 0.2°.
        let mm = 300.0 / 25.4;
        RisoSpec {
            inks: Vec::new(),
            screen: RisoScreen::Grain,
            cell: 12.0,
            min_dot: 0.05,
            offset: 0.3 * mm,
            rotation: 0.2,
            grain: 0.3,
            voids: 0.15,
            roller: false,
            mm,
            seed: 1,
        }
    }
}

/// Where an ink lands: its shift and turn about the centre.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    dx: f32,
    dy: f32,
    cos: f32,
    sin: f32,
}

/// The separation and placements, prepared once for the whole area.
#[derive(Clone, Debug)]
pub struct RisoPlan {
    spec: RisoSpec,
    /// Per colour bin, the density of each ink (`inks.len()` values).
    lut: Vec<f32>,
    /// Linear transmittance of each ink.
    linear: Vec<[f32; 3]>,
    places: Vec<Placement>,
    center: (f32, f32),
}

fn finite(v: f32, d: f32) -> f32 {
    if v.is_finite() { v } else { d }
}

impl RisoSpec {
    /// The settings within range: non-finite values replaced, at most [`MAX_INKS`] inks.
    pub fn sanitized(&self) -> RisoSpec {
        let d = RisoSpec::default();
        let mm = finite(self.mm, d.mm).clamp(0.01, 1000.0);
        RisoSpec {
            inks: self
                .inks
                .iter()
                .take(MAX_INKS)
                .map(|i| RisoInk { rgb: i.rgb.map(|c| finite(c, 0.0).clamp(0.0, 1.0)), opacity: finite(i.opacity, 0.92).clamp(0.0, 1.0) })
                .collect(),
            screen: self.screen,
            cell: finite(self.cell, d.cell).clamp(2.0, 4096.0),
            min_dot: finite(self.min_dot, d.min_dot).clamp(0.0, 1.0),
            offset: finite(self.offset, d.offset).clamp(0.0, 1000.0),
            rotation: finite(self.rotation, d.rotation).clamp(0.0, 10.0),
            grain: finite(self.grain, d.grain).clamp(0.0, 1.0),
            voids: finite(self.voids, d.voids).clamp(0.0, 1.0),
            roller: self.roller,
            mm,
            seed: self.seed,
        }
    }
}

// ---- Noise (deterministic: the same pixel gets the same value whatever the tiling) ----

fn hash(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    h = h.wrapping_mul(0x27d4_eb2d);
    h ^ (h >> 16)
}

/// Uniform in 0..1.
fn unit(x: i32, y: i32, seed: u32) -> f32 {
    (hash(x, y, seed) >> 8) as f32 / (1u32 << 24) as f32
}

/// Smooth value noise in 0..1 with features about `scale` px wide.
fn value_noise(x: f32, y: f32, scale: f32, seed: u32) -> f32 {
    let (u, v) = (x / scale, y / scale);
    let (fx, fy) = (u.floor(), v.floor());
    let (ix, iy) = (fx as i32, fy as i32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty) = (s(u - fx), s(v - fy));
    let a = unit(ix, iy, seed) + (unit(ix + 1, iy, seed) - unit(ix, iy, seed)) * tx;
    let b = unit(ix, iy + 1, seed) + (unit(ix + 1, iy + 1, seed) - unit(ix, iy + 1, seed)) * tx;
    a + (b - a) * ty
}

/// Standard normal cumulative distribution (Abramowitz & Stegun 7.1.26 for erf).
fn phi(z: f32) -> f32 {
    let x = (z / std::f32::consts::SQRT_2).abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * x);
    let y = 1.0 - (((((1.061_405_4 * t - 1.453_152_1) * t) + 1.421_413_7) * t - 0.284_496_74) * t + 0.254_829_6) * t * (-x * x).exp();
    let erf = if z < 0.0 { -y } else { y };
    0.5 * (1.0 + erf)
}

/// Grain thresholds of `out` for one ink: white noise averaged over a (2r+1)² window (clusters
/// about r px wide), made uniform again through the normal distribution, so a density d covers
/// a share d of the pixels.
fn grain_thresholds(out: Rect, r: i32, seed: u32) -> Vec<f32> {
    let (w, h) = (out.width() as usize, out.height() as usize);
    let side = (2 * r + 1) as usize;
    let (ew, eh) = (w + side - 1, h + side - 1);
    // Summed-area table of the noise over `out` grown by r (one zero row and column first).
    let mut sat = vec![0.0f64; (ew + 1) * (eh + 1)];
    for j in 0..eh {
        let mut row = 0.0f64;
        for i in 0..ew {
            row += f64::from(unit(out.x0 - r + i as i32, out.y0 - r + j as i32, seed));
            let k = (j + 1) * (ew + 1) + i + 1;
            if let (Some(up), Some(cell)) = (sat.get(j * (ew + 1) + i + 1).copied(), sat.get_mut(k)) {
                *cell = up + row;
            }
        }
    }
    let n = (side * side) as f64;
    let sigma = (1.0 / (12.0 * n)).sqrt();
    let at = |i: usize, j: usize| sat.get(j * (ew + 1) + i).copied().unwrap_or(0.0);
    let mut t = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let sum = at(x + side, y + side) - at(x, y + side) - at(x + side, y) + at(x, y);
            t.push(phi(((sum / n - 0.5) / sigma) as f32));
        }
    }
    t
}

/// Whether a round dot of coverage `d` covers the point (`fx`, `fy`) of its cell (0..1 each):
/// a dot from the centre up to 50 %, then a hole at the corners, so coverage is exactly `d`.
fn dot(d: f32, fx: f32, fy: f32) -> bool {
    let pi = std::f32::consts::PI;
    if d <= 0.5 {
        let (cx, cy) = (fx - 0.5, fy - 0.5);
        cx * cx + cy * cy < d / pi
    } else {
        let (kx, ky) = (fx.min(1.0 - fx), fy.min(1.0 - fy));
        kx * kx + ky * ky >= (1.0 - d) / pi
    }
}

// ---- Separation ----

fn od(t: f32) -> f32 {
    -t.max(FLOOR).ln()
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn err(target: [f32; 3], terms: &[(f32, [f32; 3])]) -> f32 {
    let mut e = 0.0;
    for (c, t) in target.iter().enumerate() {
        let got: f32 = terms.iter().map(|(d, k)| d * k[c]).sum();
        e += (got - t) * (got - t);
    }
    e
}

/// Densities (one per ink) that best give the optical density `target`, with at most two inks.
fn separate(target: [f32; 3], inks: &[[f32; 3]]) -> Vec<f32> {
    let n = inks.len();
    let mut best = (err(target, &[]), Vec::<(usize, f32)>::new());
    let fit1 = |k: [f32; 3], rest: [f32; 3]| -> f32 {
        let kk = dot3(k, k);
        if kk <= 1e-9 { 0.0 } else { (dot3(k, rest) / kk).clamp(0.0, 1.0) }
    };
    for i in 0..n {
        let ki = inks.get(i).copied().unwrap_or([0.0; 3]);
        let d = fit1(ki, target);
        let e = err(target, &[(d, ki)]);
        if e < best.0 {
            best = (e, vec![(i, d)]);
        }
        for j in i + 1..n {
            let kj = inks.get(j).copied().unwrap_or([0.0; 3]);
            let (a, b, c) = (dot3(ki, ki), dot3(ki, kj), dot3(kj, kj));
            let (p, q) = (dot3(ki, target), dot3(kj, target));
            let det = a * c - b * b;
            let mut tries: Vec<(f32, f32)> = Vec::with_capacity(5);
            if det.abs() > 1e-9 {
                let (di, dj) = ((p * c - q * b) / det, (q * a - p * b) / det);
                tries.push((di.clamp(0.0, 1.0), dj.clamp(0.0, 1.0)));
            }
            // On the edges of the square: one ink fixed at 0 or 1, the other fitted.
            for fixed in [0.0f32, 1.0] {
                let rest_i = [0, 1, 2].map(|ch| target[ch] - fixed * kj[ch]);
                tries.push((fit1(ki, rest_i), fixed));
                let rest_j = [0, 1, 2].map(|ch| target[ch] - fixed * ki[ch]);
                tries.push((fixed, fit1(kj, rest_j)));
            }
            for (di, dj) in tries {
                let e = err(target, &[(di, ki), (dj, kj)]);
                if e < best.0 - 1e-7 {
                    best = (e, vec![(i, di), (j, dj)]);
                }
            }
        }
    }
    let mut out = vec![0.0f32; n];
    for (i, d) in best.1 {
        if let Some(o) = out.get_mut(i) {
            *o = d;
        }
    }
    out
}

fn bin(rgb: [f32; 3]) -> usize {
    let q = |v: f32| ((v.clamp(0.0, 1.0) * (LEVELS - 1) as f32).round() as usize).min(LEVELS - 1);
    (q(rgb[0]) * LEVELS + q(rgb[1])) * LEVELS + q(rgb[2])
}

fn unbin(k: usize) -> [f32; 3] {
    let l = (LEVELS - 1) as f32;
    [(k / (LEVELS * LEVELS)) as f32 / l, ((k / LEVELS) % LEVELS) as f32 / l, (k % LEVELS) as f32 / l]
}

impl RisoPlan {
    /// Prepares the effect for an area centred on `center` (px).
    pub fn new(spec: &RisoSpec, center: (f32, f32)) -> RisoPlan {
        let spec = spec.sanitized();
        let linear: Vec<[f32; 3]> = spec.inks.iter().map(|i| i.rgb.map(|c| srgb_to_linear(c).clamp(FLOOR, 1.0))).collect();
        let ods: Vec<[f32; 3]> = linear.iter().map(|l| l.map(od)).collect();
        let n = ods.len();
        let mut lut = vec![0.0f32; LEVELS * LEVELS * LEVELS * n];
        if n > 0 {
            for (k, chunk) in lut.chunks_mut(n).enumerate() {
                let target = unbin(k).map(|c| od(srgb_to_linear(c)));
                chunk.copy_from_slice(&separate(target, &ods));
            }
        }
        let places = (0..n)
            .map(|i| {
                let s = spec.seed.wrapping_add(i as u32 * 7919);
                let r = |k: i32| unit(k, 17, s) * 2.0 - 1.0;
                let angle = (r(2) * spec.rotation).to_radians();
                Placement { dx: r(0) * spec.offset, dy: r(1) * spec.offset, cos: angle.cos(), sin: angle.sin() }
            })
            .collect();
        RisoPlan { spec, lut, linear, places, center }
    }

    pub fn spec(&self) -> &RisoSpec {
        &self.spec
    }

    /// The densities of the inks for a straight sRGB RGBA colour (all 0 under half alpha).
    pub fn densities(&self, c: [f32; 4]) -> Vec<f32> {
        let n = self.linear.len();
        if c[3] < 0.5 || n == 0 {
            return vec![0.0; n];
        }
        let k = bin([c[0], c[1], c[2]]) * n;
        self.lut.get(k..k + n).map(<[f32]>::to_vec).unwrap_or_else(|| vec![0.0; n])
    }

    /// The density of ink `i` for a straight sRGB RGBA colour.
    fn density(&self, c: [f32; 4], i: usize) -> f32 {
        if c[3] < 0.5 {
            return 0.0;
        }
        let d = self.lut.get(bin([c[0], c[1], c[2]]) * self.linear.len() + i).copied().unwrap_or(0.0);
        if d >= SOLID { 1.0 } else { d }
    }

    /// The printed pixels of `out` (straight sRGB RGBA), `sample` giving the visual's straight
    /// sRGB RGBA at a pixel (transparent outside it).
    pub fn render(&self, out: Rect, sample: &dyn Fn(i32, i32) -> [f32; 4]) -> Vec<[f32; 4]> {
        let s = &self.spec;
        let (w, h) = (out.width() as usize, out.height() as usize);
        let mut res = vec![[0.0f32; 4]; w * h];
        if w == 0 || h == 0 {
            return res;
        }
        let n = self.linear.len();
        // Linear colour while printing; encoded at the end.
        let grain_r = ((s.cell / 4.0).round() as i32).clamp(1, 64);
        for i in 0..n {
            let (Some(lin), Some(place), Some(ink)) = (self.linear.get(i), self.places.get(i), s.inks.get(i)) else { continue };
            let seed = s.seed.wrapping_mul(31).wrapping_add(i as u32 * 104_729);
            let thresholds = (s.screen == RisoScreen::Grain).then(|| grain_thresholds(out, grain_r, seed));
            let angle = ANGLES.get(i).copied().unwrap_or(0.0).to_radians();
            let (ca, sa) = (angle.cos(), angle.sin());
            for (p, px) in res.iter_mut().enumerate() {
                let (x, y) = xy(out, p);
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                // Where this ink's pixel comes from: the shift and turn undone.
                let (rx, ry) = (fx - place.dx - self.center.0, fy - place.dy - self.center.1);
                let sx = rx * place.cos + ry * place.sin + self.center.0;
                let sy = -rx * place.sin + ry * place.cos + self.center.1;
                let d = self.density(sample(sx.floor() as i32, sy.floor() as i32), i);
                if d <= 0.0 || d < s.min_dot {
                    continue;
                }
                let on = match &thresholds {
                    Some(t) => d > t.get(p).copied().unwrap_or(1.0),
                    None => {
                        let u = (fx * ca + fy * sa) / s.cell;
                        let v = (-fx * sa + fy * ca) / s.cell;
                        dot(d, u - u.floor(), v - v.floor())
                    }
                };
                if !on {
                    continue;
                }
                if s.voids > 0.0 {
                    let blot = value_noise(fx, fy, 6.0 * s.mm, seed ^ 0x51ed) * 0.7 + value_noise(fx, fy, 1.2 * s.mm, seed ^ 0xa3c5) * 0.3;
                    if blot < s.voids * VOID_SHARE {
                        continue;
                    }
                }
                let mut strength = 1.0;
                if s.grain > 0.0 {
                    strength -= s.grain * GRAIN_LOSS * value_noise(fx, fy, 1.5, seed ^ 0x9e37);
                }
                if s.roller {
                    let band = value_noise(0.0, fy, 2.5 * s.mm, seed ^ 0x7f4a);
                    strength -= ROLLER_LOSS * (band - 0.35).max(0.0) / 0.65;
                }
                let strength = strength.clamp(0.0, 1.0);
                let tone = lin.map(|c| 1.0 - strength * (1.0 - c));
                if px[3] < 0.5 {
                    *px = [tone[0], tone[1], tone[2], 1.0];
                } else {
                    for c in 0..3 {
                        px[c] *= 1.0 - ink.opacity * (1.0 - tone[c]);
                    }
                }
            }
        }
        for (p, px) in res.iter_mut().enumerate() {
            if px[3] >= 0.5 {
                *px = [linear_to_srgb(px[0]), linear_to_srgb(px[1]), linear_to_srgb(px[2]), 1.0];
            } else {
                // The visual is the paper: where no ink lands on it, its white stays (printed
                // white in DTF); outside it the film stays clear.
                let (x, y) = xy(out, p);
                *px = if sample(x, y)[3] >= 0.5 { [1.0; 4] } else { [0.0; 4] };
            }
        }
        res
    }

    /// The filter's tile: `out` printed from `src` (native samples).
    pub fn apply(&self, src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
        let area = src.rect.intersect(&ctx.bounds);
        let sample = |x: i32, y: i32| if area.contains(x, y) { rgba(ctx, src.px(x, y)) } else { [0.0; 4] };
        let printed = self.render(out, &sample);
        let mut res = src.crop(out);
        let ch = src.ch.max(1);
        for (px, c) in res.chunks_mut(ch).zip(printed) {
            set_rgba(ctx, px, c);
        }
        res
    }
}

/// Without a prepared plan (a single tile, as the generic kernel runs it).
pub fn riso(src: &Image, out: Rect, ctx: &Ctx, spec: &RisoSpec) -> Vec<f32> {
    let b = ctx.bounds;
    let center = ((b.x0 + b.x1) as f32 / 2.0, (b.y0 + b.y1) as f32 / 2.0);
    RisoPlan::new(spec, center).apply(src, out, ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::ColorMode;

    fn ink(hex: u32) -> RisoInk {
        RisoInk { rgb: [(hex >> 16) as f32 / 255.0, ((hex >> 8) & 255) as f32 / 255.0, (hex & 255) as f32 / 255.0], opacity: 0.92 }
    }

    fn plain(spec: RisoSpec) -> RisoSpec {
        RisoSpec { offset: 0.0, rotation: 0.0, grain: 0.0, voids: 0.0, roller: false, min_dot: 0.0, ..spec }
    }

    #[test]
    fn a_colour_equal_to_an_ink_is_that_ink_alone() {
        let spec = plain(RisoSpec { inks: vec![ink(0xe8457c), ink(0x2f6fb5), ink(0xf2c230)], ..RisoSpec::default() });
        let plan = RisoPlan::new(&spec, (0.0, 0.0));
        let d = plan.densities([0x2f as f32 / 255.0, 0x6f as f32 / 255.0, 0xb5 as f32 / 255.0, 1.0]);
        assert!(d[1] > 0.9, "{d:?}");
        assert!(d[0] < 0.1 && d[2] < 0.1, "{d:?}");
        // White and transparent take no ink.
        assert!(plan.densities([1.0, 1.0, 1.0, 1.0]).iter().all(|v| *v < 0.05));
        assert!(plan.densities([0.2, 0.3, 0.4, 0.2]).iter().all(|v| *v == 0.0));
    }

    #[test]
    fn a_solid_prints_opaque_in_the_ink_colour_and_clear_elsewhere() {
        let spec = plain(RisoSpec { inks: vec![ink(0xe8457c)], ..RisoSpec::default() });
        let plan = RisoPlan::new(&spec, (16.0, 16.0));
        let out = Rect::new(0, 0, 32, 32);
        let px = plan.render(out, &|x, _| if x < 16 { [0xe8 as f32 / 255.0, 0x45 as f32 / 255.0, 0x7c as f32 / 255.0, 1.0] } else { [0.0; 4] });
        let left: Vec<_> = px.iter().enumerate().filter(|(i, _)| i % 32 < 16).map(|(_, p)| *p).collect();
        let covered = left.iter().filter(|p| p[3] == 1.0).count() as f32 / left.len() as f32;
        assert!(covered > 0.95, "{covered}");
        assert!((left[40][0] - 0xe8 as f32 / 255.0).abs() < 0.02);
        assert!(px.iter().enumerate().filter(|(i, _)| i % 32 >= 16).all(|(_, p)| *p == [0.0; 4]));
        // Alpha is 0 or 1 only.
        assert!(px.iter().all(|p| p[3] == 0.0 || p[3] == 1.0));
    }

    #[test]
    fn the_screens_cover_the_density() {
        for screen in [RisoScreen::Grain, RisoScreen::Points] {
            let spec = plain(RisoSpec { inks: vec![ink(0x000000)], screen, cell: 8.0, ..RisoSpec::default() });
            let plan = RisoPlan::new(&spec, (64.0, 64.0));
            // A mid grey: about half covered by black.
            let g = 0.5;
            let target = plan.densities([g, g, g, 1.0])[0];
            let px = plan.render(Rect::new(0, 0, 128, 128), &|_, _| [g, g, g, 1.0]);
            // Black ink over the paper's white.
            let cover = px.iter().filter(|p| p[0] < 0.5).count() as f32 / px.len() as f32;
            assert!(px.iter().all(|p| p[3] == 1.0));
            assert!((cover - target).abs() < 0.08, "{screen:?}: {cover} vs {target}");
        }
    }

    #[test]
    fn the_minimum_dot_drops_light_tints() {
        let spec = RisoSpec { min_dot: 0.3, ..plain(RisoSpec { inks: vec![ink(0x000000)], ..RisoSpec::default() }) };
        let plan = RisoPlan::new(&spec, (8.0, 8.0));
        let px = plan.render(Rect::new(0, 0, 16, 16), &|_, _| [0.95, 0.95, 0.95, 1.0]);
        // No ink: the paper's white.
        assert!(px.iter().all(|p| *p == [1.0; 4]));
    }

    #[test]
    fn overprint_darkens_and_order_matters_with_opacity() {
        let mut a = ink(0xe8457c);
        let b = ink(0x2f6fb5);
        a.opacity = 1.0;
        let both = |inks: Vec<RisoInk>| {
            let spec = plain(RisoSpec { inks, ..RisoSpec::default() });
            let plan = RisoPlan::new(&spec, (0.0, 0.0));
            // A colour only the two inks together give.
            let mix = [0x2f as f32 * 0xe8 as f32, 0x6f as f32 * 0x45 as f32, 0xb5 as f32 * 0x7c as f32].map(|v| v / 255.0 / 255.0);
            plan.render(Rect::new(0, 0, 8, 8), &|_, _| [mix[0], mix[1], mix[2], 1.0])
        };
        let px = both(vec![b, a]);
        let opaque: Vec<_> = px.iter().filter(|p| p[3] == 1.0).collect();
        assert!(!opaque.is_empty());
        // Darker than either ink alone somewhere.
        assert!(opaque.iter().any(|p| p[0] < 0.3 && p[2] < 0.5), "{opaque:?}");
    }

    #[test]
    fn registration_shifts_inks_differently_and_is_repeatable() {
        let spec = RisoSpec { offset: 4.0, ..plain(RisoSpec { inks: vec![ink(0xe8457c), ink(0x2f6fb5)], ..RisoSpec::default() }) };
        let a = RisoPlan::new(&spec, (0.0, 0.0));
        let b = RisoPlan::new(&spec, (0.0, 0.0));
        assert_eq!(a.places, b.places);
        assert_ne!(a.places[0], a.places[1]);
        let other = RisoPlan::new(&RisoSpec { seed: 99, ..spec }, (0.0, 0.0));
        assert_ne!(a.places, other.places);
    }

    #[test]
    fn tiles_match_the_whole() {
        let spec = RisoSpec { inks: vec![ink(0xe8457c), ink(0x2f6fb5)], voids: 0.5, roller: true, ..RisoSpec::default() };
        let plan = RisoPlan::new(&spec, (32.0, 32.0));
        let sample = |x: i32, y: i32| if (0..64).contains(&x) && (0..64).contains(&y) { [(x as f32) / 64.0, 0.3, (y as f32) / 64.0, 1.0] } else { [0.0; 4] };
        let whole = plan.render(Rect::new(0, 0, 64, 64), &sample);
        let tile = plan.render(Rect::new(20, 30, 50, 60), &sample);
        for y in 30..60 {
            for x in 20..50 {
                assert_eq!(whole[(y * 64 + x) as usize], tile[((y - 30) * 30 + (x - 20)) as usize]);
            }
        }
    }

    #[test]
    fn hostile_settings_do_not_panic() {
        let spec = RisoSpec {
            inks: vec![RisoInk { rgb: [f32::NAN, 2.0, -1.0], opacity: f32::INFINITY }; 20],
            cell: f32::NAN,
            min_dot: -3.0,
            offset: f32::INFINITY,
            rotation: f32::NEG_INFINITY,
            grain: 9.0,
            voids: f32::NAN,
            mm: 0.0,
            ..RisoSpec::default()
        };
        let plan = RisoPlan::new(&spec, (f32::NAN, 0.0));
        assert_eq!(plan.spec().inks.len(), MAX_INKS);
        let _ = plan.render(Rect::new(0, 0, 9, 7), &|_, _| [0.5, 0.2, 0.9, 1.0]);
        let _ = plan.render(Rect::new(5, 5, 5, 5), &|_, _| [0.5; 4]);
        // No ink: the paper alone, clear outside the visual.
        let none = RisoPlan::new(&RisoSpec::default(), (0.0, 0.0));
        assert!(none.render(Rect::new(0, 0, 4, 4), &|_, _| [0.0, 0.0, 0.0, 1.0]).iter().all(|p| *p == [1.0; 4]));
        assert!(none.render(Rect::new(0, 0, 4, 4), &|_, _| [0.0; 4]).iter().all(|p| *p == [0.0; 4]));
    }

    #[test]
    fn the_filter_writes_native_samples() {
        let (w, h) = (16, 16);
        let mut data = Vec::new();
        for _ in 0..w * h {
            data.extend_from_slice(&[0.0, 0.0, 0.0, 1.0]);
        }
        let src = Image { rect: Rect::new(0, 0, w, h), ch: 4, data };
        let ctx = Ctx { bounds: Rect::new(0, 0, w, h), mode: ColorMode::Rgb, alpha: true };
        let spec = plain(RisoSpec { inks: vec![ink(0x000000)], ..RisoSpec::default() });
        let out = riso(&src, Rect::new(0, 0, w, h), &ctx, &spec);
        assert_eq!(out.len(), (w * h * 4) as usize);
        assert!(out.chunks(4).filter(|p| p[3] == 1.0).count() > (w * h) as usize * 9 / 10);
    }
}
