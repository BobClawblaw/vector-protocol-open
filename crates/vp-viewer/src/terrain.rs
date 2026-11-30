//! The planet's ground, painted the way the source game paints it: a planet
//! spec (`terrain/<planet>.json`) lists biomes, each with the temperature,
//! elevation and distance-to-water it belongs at; each biome spec
//! (`terrain/<biome>/<biome>.json`) gives its seamless tile, its decals (with
//! their size, noise band, elevation and water ranges) and its features
//! (trees, rocks, crystals). The source bakes all of that into
//! virtual-texture pages; here it is baked once, at start-up, into a colour
//! and a normal map per cube face, with mipmaps.
//!
//! The simulation's planet is a smooth sphere; the drawn ground adds gentle
//! relief ([`relief`]) that fades out at every shore, and everything that
//! stands on the ground ([`crate::planet::on_surface`]) stands on it. Relief
//! is built mirror-symmetric, like the map, so both bases look alike.
//!
//! Approximations: the source's planet temperature comes from its solar
//! system; here each planet type has an equator temperature and it falls
//! toward the poles. Biomes blend by how far each of the three values falls
//! outside the biome's range, weighted by the range's third number, as the
//! specs' layout suggests. Decal `biome_distance_range` is read as "inside the
//! biome" only.

use crate::planet::{HALF_X, HALF_Z, SKIRT};
use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use std::sync::OnceLock;

/// The planet types the viewer can paint, in the order seeds pick them.
pub const PLANETS: [&str; 6] = ["earth", "desert", "lava", "tropical", "moon", "ice_boss"];
/// How tall the drawn rolling hills are, in world units.
pub const RELIEF: f32 = 10.0;
/// World units per repeat of a biome's base tile.
const TILE: f32 = 40.0;

// ---- noise ---------------------------------------------------------------

fn hash3(x: i32, y: i32, z: i32, salt: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f)
        ^ salt.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
}

/// Smooth value noise in [-1, 1].
fn vnoise(p: Vec3, salt: u32) -> f32 {
    let f = p.floor();
    let (x, y, z) = (f.x as i32, f.y as i32, f.z as i32);
    let t = p - f;
    let s = t * t * (Vec3::splat(3.0) - 2.0 * t);
    let c = |dx, dy, dz| hash3(x + dx, y + dy, z + dz, salt);
    let lerp = |a: f32, b: f32, k: f32| a + (b - a) * k;
    let x00 = lerp(c(0, 0, 0), c(1, 0, 0), s.x);
    let x10 = lerp(c(0, 1, 0), c(1, 1, 0), s.x);
    let x01 = lerp(c(0, 0, 1), c(1, 0, 1), s.x);
    let x11 = lerp(c(0, 1, 1), c(1, 1, 1), s.x);
    lerp(lerp(x00, x10, s.y), lerp(x01, x11, s.y), s.z)
}

/// Fractal noise, roughly in [-1, 1]; `scale` world units per feature.
pub fn fbm(p: Vec3, scale: f32, octaves: u32, salt: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut q) = (0.0, 1.0, 0.0, p / scale);
    for o in 0..octaves {
        sum += vnoise(q, salt + o * 101) * amp;
        norm += amp;
        amp *= 0.5;
        q *= 2.03;
    }
    sum / norm * 1.6
}

/// The map's mirror (a half-turn about the pole) in Bevy's axes.
pub fn mirror(p: Vec3) -> Vec3 {
    Vec3::new(-p.x, p.y, -p.z)
}

/// Mirror-symmetric fractal noise in about [-1, 1].
fn sym(p: Vec3, scale: f32, octaves: u32, salt: u32) -> f32 {
    ((fbm(p, scale, octaves, salt) + fbm(mirror(p), scale, octaves, salt)) * 0.7).clamp(-1.0, 1.0)
}

/// Ridged multifractal noise in [0, 1] for razor-sharp alpine mountain spines and spur ridges.
fn ridged_fbm(p: Vec3, scale: f32, octaves: u32, salt: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut weight, mut q) = (0.0f32, 1.0f32, 0.0f32, 1.0f32, p / scale);
    for o in 0..octaves {
        let mut n = 1.0 - vnoise(q, salt + o * 137).abs();
        n = n * n * weight;
        weight = (n * 1.8).clamp(0.25, 1.0);
        sum += n * amp;
        norm += amp;
        amp *= 0.48;
        q *= 2.08;
    }
    (sum / norm.max(1e-4)).clamp(0.0, 1.0)
}

/// Mirror-symmetric ridged multifractal in [0, 1].
fn sym_ridged(p: Vec3, scale: f32, octaves: u32, salt: u32) -> f32 {
    0.5 * (ridged_fbm(p, scale, octaves, salt) + ridged_fbm(mirror(p), scale, octaves, salt))
}

/// A noise value in [0, 1] for spec `noise_range` bands.
pub fn band(p: Vec3, salt: u32) -> f32 {
    (0.5 + 0.5 * sym(p, 140.0, 3, salt)).clamp(0.0, 1.0)
}

// ---- the ground's shape --------------------------------------------------

/// Where the water, rock, bases, and Uplinks are, for relief, road trails, and biome fields.
pub struct Shape {
    lakes: Vec<(Vec3, f32)>,
    rocks: Vec<(Vec3, f32)>,
    starts: Vec<Vec3>,
    uplinks: Vec<Vec3>,
}

static SHAPE: OnceLock<Shape> = OnceLock::new();

/// Record the map's shape; call once before anything stands on the ground.
pub fn init(map: &vp_sim::map::Map) {
    let shapes = crate::planet::shapes(map);
    let pick = |k| {
        shapes
            .iter()
            .filter(|s| s.kind == k)
            .map(|s| (s.centre, s.radius))
            .collect()
    };
    let _ = SHAPE.set(Shape {
        lakes: pick(vp_sim::map::Terrain::Water),
        rocks: pick(vp_sim::map::Terrain::Cliff),
        starts: map
            .starts
            .iter()
            .map(|&s| crate::planet::to_bevy(s))
            .collect(),
        uplinks: map
            .uplinks
            .iter()
            .map(|&u| crate::planet::to_bevy(u))
            .collect(),
    });
}

fn seg_dist_xz(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let l2 = ab.length_squared().max(1e-4);
    let t = ((p - a).dot(ab) / l2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// Natural worn battlefield logistics trail weight in [0, 1] linking bases and Uplinks.
fn road_trail(p: Vec3, sd: f32) -> f32 {
    let Some(s) = SHAPE.get() else { return 0.0 };
    if sd < 10.0 || mountain_height(p) > 6.0 {
        return 0.0;
    }
    let q = Vec2::new(p.x, p.z);
    // Subtle organic road wobble so trails wind naturally instead of looking laser-straight
    let wob = Vec2::new(sym(p, 95.0, 2, 521) * 16.0, sym(p, 95.0, 2, 587) * 16.0);
    let qw = q + wob;
    let mut best = f32::INFINITY;
    for &st in &s.starts {
        let a = Vec2::new(st.x, st.z);
        for &up in &s.uplinks {
            let b = Vec2::new(up.x, up.z);
            // Connect each base to center & its 3 nearest Uplinks
            if a.distance(b) < 760.0 {
                best = best.min(seg_dist_xz(qw, a, b));
            }
        }
    }
    if s.uplinks.len() >= 3 {
        let c0 = Vec2::new(s.uplinks[0].x, s.uplinks[0].z);
        for &up in s.uplinks.iter().skip(1) {
            let b = Vec2::new(up.x, up.z);
            if c0.distance(b) < 420.0 {
                best = best.min(seg_dist_xz(qw, c0, b));
            }
        }
    }
    let core = 1.0 - smooth(8.0, 26.0, best);
    let grit = 0.65 + 0.35 * sym(p, 28.0, 2, 641);
    (core * grit * smooth(10.0, 26.0, sd)).clamp(0.0, 0.72)
}

/// Signed distance on the flat XZ plane from `p` to the nearest shore: negative
/// inside water.
pub fn shore(p: Vec3) -> f32 {
    let q = Vec3::new(p.x, 0.0, p.z);
    SHAPE.get().map_or(f32::INFINITY, |s| {
        s.lakes
            .iter()
            .map(|(c, r)| q.distance(Vec3::new(c.x, 0.0, c.z)) - r)
            .fold(f32::INFINITY, f32::min)
    })
}

fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Drawn ground elevation at flat world point `p`, away from water: gentle
/// mirror-symmetric hills, flat at every shore and on both starter base plateaus.
pub fn relief(p: Vec3) -> f32 {
    let Some(s) = SHAPE.get() else { return 0.0 };
    let q = Vec3::new(p.x, 0.0, p.z);
    let fade = smooth(8.0, 65.0, shore(q));
    if fade <= 0.0 {
        return 0.0;
    }
    let base = s
        .starts
        .iter()
        .map(|c| smooth(90.0, 210.0, q.distance(Vec3::new(c.x, 0.0, c.z))))
        .fold(1.0, f32::min);
    let h = sym(q, 240.0, 4, 11) + 0.25 * sym(q, 55.0, 2, 23);
    RELIEF * h.clamp(-1.0, 1.0) * fade * (0.2 + 0.8 * base)
}

/// Monumental 3D sculpted multi-spur alpine mountain ranges rising smoothly out of
/// the heightfield wherever `Terrain::Cliff` massifs sit on the map.
pub fn mountain_height(p: Vec3) -> f32 {
    let Some(s) = SHAPE.get() else { return 0.0 };
    let q = Vec3::new(p.x, 0.0, p.z);
    // Domain-warp XZ coordinates with mirror-symmetric fBm for organic radiating spurs
    let warp = Vec3::new(
        sym(q, 48.0, 3, 411) * 11.5,
        0.0,
        sym(q, 48.0, 3, 613) * 11.5,
    );
    let qw = q + warp;

    let mut mask = 0.0f32;
    let mut peak_h = 0.0f32;
    for &(c, r) in &s.rocks {
        // Quick bounding reject before evaluating 3 asymmetric mountain spurs
        let d0 = q.distance(Vec3::new(c.x, 0.0, c.z));
        if d0 > r * 1.95 + 16.0 {
            continue;
        }
        // Deterministic mirror-symmetric orientation angle from |c.x|, |c.z|
        let ang = hash3(c.x.abs().round() as i32, 0, c.z.abs().round() as i32, 733)
            * std::f32::consts::PI;
        // Mirror rotation preserves half-turn symmetry: negate offset for x > 0 half
        let sgn = if c.x < 0.0 { 1.0 } else { -1.0 };
        let dir = Vec3::new(ang.cos() * sgn, 0.0, ang.sin() * sgn);
        let perp = Vec3::new(-dir.z, 0.0, dir.x);

        let base_h = (16.0 + r * 0.46).clamp(19.0, 36.0);
        // 3 overlapping asymmetric ridge peaks form a true alpine massif (zero round cones!)
        let spurs: [(Vec3, f32, f32); 3] = [
            (Vec3::new(c.x, 0.0, c.z) + dir * (r * 0.16), r * 1.28, base_h),
            (Vec3::new(c.x, 0.0, c.z) - dir * (r * 0.36) + perp * (r * 0.22), r * 0.96, base_h * 0.74),
            (Vec3::new(c.x, 0.0, c.z) + dir * (r * 0.08) - perp * (r * 0.40), r * 0.86, base_h * 0.62),
        ];
        for (sc, sr, sh) in spurs {
            let d = qw.distance(sc);
            if d < sr {
                let t = (d / sr).clamp(0.0, 1.0);
                // Natural broad-shouldered alpine profile: wide talus foot + sculpted crest
                let env = (1.0 - t * t * (3.0 - 2.0 * t)).powf(1.35);
                let h = sh * env;
                // Smooth-max welds spurs & nearby cliffs into continuous mountain ranges
                let k = 6.5;
                let diff = (peak_h - h).abs();
                let blend = (k - diff).max(0.0) / k;
                peak_h = peak_h.max(h) + blend * blend * k * 0.25;
                mask = mask.max(env);
            }
        }
    }
    if peak_h <= 0.05 {
        return 0.0;
    }

    // Multi-octave ridged multifractal spines + sharp hydraulic erosion couloirs
    let ridge_macro = sym_ridged(qw, 40.0, 4, 821);
    let ridge_mid = sym_ridged(qw, 18.0, 3, 947);
    let ridge_fine = sym_ridged(qw, 9.5, 2, 1087);
    // Steep hydraulic erosion gullies carved down upper flanks (sharp Dolomites/Rockies silhouette)
    let crag = 0.36 + 0.66 * ridge_macro + 0.24 * ridge_mid + 0.10 * ridge_fine;
    let raw = peak_h * crag;
    raw * smooth(0.0, 0.12, mask)
}

/// Combined sculpted land height (rolling hills + 3D mountains) for fog drape and air floor.
pub fn surface_height(p: Vec3) -> f32 {
    relief(p) + mountain_height(p)
}

/// How high aircraft must lift above their cruising height at `p` to clear
/// the drawn 3D mountain peaks.
pub fn flight_floor(p: Vec3) -> f32 {
    let mh = mountain_height(p);
    if mh > 1.0 { mh + 12.0 } else { 0.0 }
}

/// How tall each rock massif (in `Shape::rocks` order) is drawn.
static ROCK_TOPS: OnceLock<Vec<f32>> = OnceLock::new();

/// Each rock massif's look, in `Shape::rocks` order; records their heights
/// for [`flight_floor`]. Call once, after [`init`].
pub fn rocks(style: &Style) -> Vec<(Vec3, f32, Option<RockLook>)> {
    let Some(s) = SHAPE.get() else {
        return Vec::new();
    };
    let out: Vec<_> = s
        .rocks
        .iter()
        .map(|&(c, r)| (c, r, style.rock(c, r)))
        .collect();
    let _ = ROCK_TOPS.set(
        out.iter()
            .map(|(_, r, look)| {
                look.as_ref()
                    .map_or(crate::planet::massif_height(*r), |l| l.height)
            })
            .collect(),
    );
    out
}

/// Height of the ground in `[-1, 1]` as the specs' `elevation` reads it: the
/// relief on land, below zero under water.
fn elevation(p: Vec3, shore_d: f32) -> f32 {
    if shore_d < 0.0 {
        (-0.15 + shore_d / 200.0).max(-1.0)
    } else {
        relief(p) / RELIEF
    }
}

// ---- specs ---------------------------------------------------------------

/// A range from a spec: `[low, high, weight]`, `null` for open ends.
#[derive(Clone, Copy, Debug)]
struct Range {
    lo: f32,
    hi: f32,
    weight: f32,
}

impl Range {
    fn read(v: &serde_json::Value, open_lo: f32, open_hi: f32) -> Range {
        let n = |i: usize, d: f32| v[i].as_f64().map(|x| x as f32).unwrap_or(d);
        Range {
            lo: n(0, open_lo),
            hi: n(1, open_hi),
            weight: n(2, 1.0),
        }
    }

    fn pair(v: &serde_json::Value) -> Option<(f32, f32)> {
        let a = v.as_array()?;
        let n = |i: usize, d: f32| {
            a.get(i)
                .and_then(|x| x.as_f64())
                .map(|x| x as f32)
                .unwrap_or(d)
        };
        Some((n(0, f32::NEG_INFINITY), n(1, f32::INFINITY)))
    }

    /// How far `x` lies outside the range, in units of `scale`.
    fn outside(&self, x: f32, scale: f32) -> f32 {
        ((self.lo - x).max(0.0) + (x - self.hi).max(0.0)) / scale * self.weight
    }
}

#[derive(Clone)]
pub struct Decal {
    diffuse: String,
    normal: Option<String>,
    size: f32,
    variation: f32,
    jitter: f32,
    noise: (f32, f32),
    elevation: (f32, f32),
    water: (f32, f32),
}

#[derive(Clone)]
pub struct Feature {
    pub model: String,
    pub noise: (f32, f32),
    pub cluster: (u32, u32),
    pub spread: f32,
}

/// A rock brush a biome adds to its ground (`BO_Add` in its `brushes`): the
/// shipped mountains, plateaus, volcanoes and cliffs. They stand in for the
/// map's rock massifs.
pub struct Brush {
    pub model: String,
    /// The smaller of the model's two horizontal half-extents.
    half: f32,
    /// How far the model rises above its origin.
    height: f32,
}

/// One rock massif drawn as a brush model.
pub struct RockLook {
    pub model: String,
    pub scale: f32,
    /// Turn about the local up axis, in radians, in the massif's own frame.
    pub yaw: f32,
    pub height: f32,
}

/// Horizontal half-extents and top of a GLB's meshes, from its accessors'
/// bounds (the source models are Z-up).
fn glb_bounds(rel: &str) -> Option<(f32, f32)> {
    let bytes = std::fs::read(format!("{}/{rel}", crate::skin::assets_root())).ok()?;
    let len = u32::from_le_bytes(bytes.get(12..16)?.try_into().ok()?) as usize;
    let json: serde_json::Value = serde_json::from_slice(bytes.get(20..20 + len)?).ok()?;
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for mesh in json["meshes"].as_array()? {
        for prim in mesh["primitives"].as_array()? {
            let acc = &json["accessors"][prim["attributes"]["POSITION"].as_u64()? as usize];
            for k in 0..3 {
                lo[k] = lo[k].min(acc["min"][k].as_f64()? as f32);
                hi[k] = hi[k].max(acc["max"][k].as_f64()? as f32);
            }
        }
    }
    let half = (hi[0] - lo[0]).min(hi[1] - lo[1]) * 0.5;
    Some((half, hi[2]))
}

pub struct Biome {
    temperature: Range,
    elevation: Range,
    water: Range,
    color: [f32; 3],
    tile: String,
    tile_normal: String,
    decals: Vec<Decal>,
    pub features: Vec<Feature>,
    brushes: Vec<Brush>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Liquid {
    Water,
    Lava,
    Murk,
}

pub struct Style {
    pub name: String,
    pub biomes: Vec<Biome>,
    /// Temperature at the equator, in the specs' [-1, 1].
    equator: f32,
    pub liquid: Liquid,
    /// The spec's atmosphere colour and strength, if it has one.
    pub atmosphere: Option<[f32; 4]>,
    pub sun: [f32; 3],
    pub sky: [f32; 3],
    /// Massifs for a planet whose biomes have no mountains (the moon): the
    /// mountain biome's bare rock peaks.
    spare_brushes: Vec<Brush>,
}

impl Style {
    /// Load one of Vector Protocol's 6 original procedural planet styles (`PLANETS`).
    pub fn load(name: &str) -> Style {
        let mk_brush = |model: &str, half: f32, height: f32| Brush {
            model: format!("generated/models/props/{model}.glb"),
            half,
            height,
        };
        let mk_feat = |model: &str, n0: f32, n1: f32, c0: u32, c1: u32, spread: f32| Feature {
            model: format!("generated/models/props/{model}.glb"),
            noise: (n0, n1),
            cluster: (c0, c1),
            spread,
        };
        let mk_biome = |tile: &str, color: [f32; 3], temp: (f32, f32), elev: (f32, f32), brushes: Vec<Brush>, features: Vec<Feature>| Biome {
            temperature: Range { lo: temp.0, hi: temp.1, weight: 1.0 },
            elevation: Range { lo: elev.0, hi: elev.1, weight: 1.0 },
            water: Range { lo: -1e6, hi: 1e6, weight: 1.0 },
            color,
            brushes,
            tile: format!("generated/textures/terrain/{tile}_diffuse.png"),
            tile_normal: format!("generated/textures/terrain/{tile}_normal.png"),
            decals: Vec::new(),
            features,
        };

        match name {
            "desert" => Style {
                name: name.to_string(),
                biomes: vec![
                    mk_biome(
                        "desert",
                        [0.72, 0.56, 0.36],
                        (-2.0, 2.0),
                        (-2.0, 2.0),
                        vec![mk_brush("rock_massif_b", 14.0, 17.5)],
                        vec![mk_feat("desert_cactus", 0.30, 0.85, 1, 3, 22.0)],
                    ),
                ],
                spare_brushes: vec![mk_brush("rock_massif_b", 14.0, 17.5)],
                equator: 0.9,
                liquid: Liquid::Water,
                atmosphere: Some([0.92, 0.72, 0.45, 0.35]),
                sun: [1.0, 0.86, 0.62],
                sky: [0.85, 0.72, 0.56],
            },
            "lava" => Style {
                name: name.to_string(),
                biomes: vec![
                    mk_biome(
                        "lava",
                        [0.24, 0.16, 0.16],
                        (-2.0, 2.0),
                        (-2.0, 2.0),
                        vec![mk_brush("rock_massif_lava", 14.0, 15.0)],
                        vec![mk_feat("basalt_spire", 0.35, 0.88, 1, 3, 24.0)],
                    ),
                ],
                spare_brushes: vec![mk_brush("rock_massif_lava", 14.0, 15.0)],
                equator: 0.8,
                liquid: Liquid::Lava,
                atmosphere: Some([0.95, 0.38, 0.14, 0.38]),
                sun: [1.0, 0.62, 0.36],
                sky: [0.65, 0.32, 0.24],
            },
            "tropical" => Style {
                name: name.to_string(),
                biomes: vec![
                    mk_biome(
                        "tropical",
                        [0.22, 0.46, 0.26],
                        (-2.0, 2.0),
                        (-2.0, 2.0),
                        vec![mk_brush("rock_massif_a", 14.0, 16.5)],
                        vec![mk_feat("tropical_palm", 0.25, 0.85, 2, 4, 20.0)],
                    ),
                ],
                spare_brushes: vec![mk_brush("rock_massif_a", 14.0, 16.5)],
                equator: 0.8,
                liquid: Liquid::Water,
                atmosphere: Some([0.36, 0.78, 0.96, 0.40]),
                sun: [0.96, 0.92, 0.76],
                sky: [0.52, 0.78, 0.95],
            },
            "moon" => Style {
                name: name.to_string(),
                biomes: vec![
                    mk_biome(
                        "moon",
                        [0.48, 0.50, 0.54],
                        (-2.0, 2.0),
                        (-2.0, 2.0),
                        vec![mk_brush("rock_massif_a", 14.0, 16.5)],
                        vec![mk_feat("lunar_boulder", 0.30, 0.90, 1, 3, 24.0)],
                    ),
                ],
                spare_brushes: vec![mk_brush("rock_massif_a", 14.0, 16.5)],
                equator: 0.0,
                liquid: Liquid::Murk,
                atmosphere: None,
                sun: [0.92, 0.94, 0.98],
                sky: [0.42, 0.46, 0.54],
            },
            "ice_boss" => Style {
                name: name.to_string(),
                biomes: vec![
                    mk_biome(
                        "ice",
                        [0.74, 0.86, 0.95],
                        (-2.0, 2.0),
                        (-2.0, 2.0),
                        vec![mk_brush("rock_massif_ice", 14.0, 16.0)],
                        vec![mk_feat("cryo_crystal", 0.30, 0.88, 1, 3, 22.0)],
                    ),
                ],
                spare_brushes: vec![mk_brush("rock_massif_ice", 14.0, 16.0)],
                equator: -0.6,
                liquid: Liquid::Water,
                atmosphere: Some([0.55, 0.82, 1.0, 0.36]),
                sun: [0.84, 0.92, 1.0],
                sky: [0.62, 0.78, 0.96],
            },
            _ => Style {
                name: name.to_string(),
                biomes: vec![
                    mk_biome(
                        "grass",
                        [0.24, 0.40, 0.20],
                        (-2.0, 2.0),
                        (-2.0, 0.65),
                        vec![mk_brush("rock_massif_a", 14.0, 16.5)],
                        vec![mk_feat("pine_tree", 0.28, 0.85, 2, 4, 20.0)],
                    ),
                    mk_biome(
                        "rock_layers",
                        [0.38, 0.36, 0.34],
                        (-2.0, 2.0),
                        (0.65, 2.0),
                        vec![mk_brush("rock_massif_a", 14.0, 16.5)],
                        vec![],
                    ),
                ],
                spare_brushes: vec![mk_brush("rock_massif_a", 14.0, 16.5)],
                equator: 0.55,
                liquid: Liquid::Water,
                atmosphere: Some([0.38, 0.70, 0.98, 0.40]),
                sun: [0.95, 0.90, 0.78],
                sky: [0.55, 0.74, 0.96],
            },
        }
    }

    /// Each biome's share at flat world point `p`, given its shore distance.
    fn weights(&self, p: Vec3, shore_d: f32, out: &mut Vec<f32>) {
        out.clear();
        let lat = (p.z / HALF_Z).clamp(-1.0, 1.0) * 0.72;
        let temp = self.equator - 1.6 * lat.abs().powf(1.4) + 0.18 * sym(p, 300.0, 3, 41);
        let elev = elevation(p, shore_d);
        let mut total = 0.0;
        for (i, b) in self.biomes.iter().enumerate() {
            let score = b.temperature.outside(temp, 1.0)
                + b.elevation.outside(elev, 1.0)
                + b.water.outside(shore_d, 100.0)
                + 0.05 * sym(p, 90.0, 2, 60 + i as u32);
            let w = (-score.max(0.0) / 0.05).exp();
            out.push(w);
            total += w;
        }
        if total > 0.0 {
            for w in out.iter_mut() {
                *w /= total;
            }
        }
    }

    /// The biome that dominates at `p`, and its share.
    /// How the rock massif at `centre` (on the sphere) of this radius is
    /// drawn: one of the dominant biome's brushes (any biome's, if it has
    /// none, the mountain biome's if no biome has any), scaled so its foot
    /// covers the rock. A massif and its mirror image get the same brush and
    /// turn. None if no brush is found.
    pub fn rock(&self, centre: Vec3, radius: f32) -> Option<RockLook> {
        let own = self.dominant(centre).map(|(b, _)| &self.biomes[b].brushes);
        let all: Vec<&Brush> = self
            .biomes
            .iter()
            .flat_map(|b| &b.brushes)
            .chain(&self.spare_brushes)
            .collect();
        let pool: Vec<&Brush> = match own {
            Some(b) if !b.is_empty() => b.iter().collect(),
            _ => all,
        };
        if pool.is_empty() {
            return None;
        }
        // the half-turn about the poles maps (x, y, z) to (-x, y, -z)
        let (x, y, z) = (
            centre.x.abs().round() as i32,
            centre.y.round() as i32,
            centre.z.abs().round() as i32,
        );
        let unit = |salt| (hash3(x, y, z, salt) + 1.0) * 0.5;
        let brush = pool[(unit(71) * pool.len() as f32) as usize % pool.len()];
        let scale = radius * 1.05 / brush.half;
        Some(RockLook {
            model: brush.model.clone(),
            scale,
            yaw: unit(72) * std::f32::consts::TAU,
            height: brush.height * scale,
        })
    }

    pub fn dominant(&self, p: Vec3) -> Option<(usize, f32)> {
        let mut w = Vec::new();
        self.weights(p, shore(p), &mut w);
        w.iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
    }
}

/// The planet type for a match: `--planet NAME`, else by seed.
pub fn planet_for(seed: u64, choice: Option<&str>) -> String {
    match choice {
        Some(c) => c.to_string(),
        None => PLANETS[(seed as usize) % PLANETS.len()].to_string(),
    }
}

// ---- texels --------------------------------------------------------------

struct Tex {
    w: usize,
    h: usize,
    data: Vec<u8>,
}

impl Tex {
    fn load(rel: &str) -> Option<Tex> {
        let bytes = std::fs::read(format!("{}/{rel}", crate::skin::assets_root())).ok()?;
        let img = Image::from_buffer(
            &bytes,
            bevy::image::ImageType::Extension("png"),
            bevy::image::CompressedImageFormats::NONE,
            false,
            ImageSampler::Default,
            RenderAssetUsages::MAIN_WORLD,
        )
        .ok()?;
        let (w, h) = (img.width() as usize, img.height() as usize);
        let data = img.data?;
        (data.len() == w * h * 4).then_some(Tex { w, h, data })
    }

    /// Bilinear, wrapping; `u`, `v` in texture repeats.
    fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let x = u * self.w as f32 - 0.5;
        let y = v * self.h as f32 - 0.5;
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let at = |xi: i64, yi: i64| -> [f32; 4] {
            let xi = xi.rem_euclid(self.w as i64) as usize;
            let yi = yi.rem_euclid(self.h as i64) as usize;
            let k = (yi * self.w + xi) * 4;
            std::array::from_fn(|c| self.data[k + c] as f32 / 255.0)
        };
        let (x0, y0) = (x0 as i64, y0 as i64);
        let (a, b, c, d) = (
            at(x0, y0),
            at(x0 + 1, y0),
            at(x0, y0 + 1),
            at(x0 + 1, y0 + 1),
        );
        std::array::from_fn(|k| {
            let top = a[k] + (b[k] - a[k]) * fx;
            let bot = c[k] + (d[k] - c[k]) * fx;
            top + (bot - top) * fy
        })
    }

    /// A packed normal (X in alpha, Y in green) as a tangent-space (x, y).
    fn normal(&self, u: f32, v: f32) -> (f32, f32) {
        let s = self.sample(u, v);
        (s[3] * 2.0 - 1.0, s[1] * 2.0 - 1.0)
    }
}

// ---- the bake ------------------------------------------------------------

/// One face's baked maps, row-major `res` x `res` RGBA8: colour (sRGB) and a
/// tangent-space normal map (x along the face's u axis, y along v).
pub struct FaceMaps {
    pub color: Vec<u8>,
    pub normal: Vec<u8>,
}

struct Placed {
    centre: Vec3,
    u: Vec3,
    v: Vec3,
    size: f32,
    alpha: f32,
    decal: usize,
}

/// Bake the flat 2.5D battlefield albedo and normal map at `res × res`.
pub fn bake(style: &Style, res: usize) -> Vec<FaceMaps> {
    let started = std::time::Instant::now();
    let tiles: Vec<(Option<Tex>, Option<Tex>)> = style
        .biomes
        .iter()
        .map(|b| (Tex::load(&b.tile), Tex::load(&b.tile_normal)))
        .collect();
    let mut decal_tex: Vec<(Option<Tex>, Option<Tex>)> = Vec::new();
    let mut decal_index = Vec::new();
    for b in &style.biomes {
        let mut ids = Vec::new();
        for d in &b.decals {
            ids.push(decal_tex.len());
            decal_tex.push((
                Tex::load(&d.diffuse),
                d.normal.as_deref().and_then(Tex::load),
            ));
        }
        decal_index.push(ids);
    }
    let placed = place_decals(style, &decal_index);
    let map = bake_flat(style, res, &tiles, &decal_tex, &placed);
    info!(
        "terrain: baked flat {} ({} biomes, {} decals) at {res}x{res} in {:.1}s",
        style.name,
        style.biomes.len(),
        placed.len(),
        started.elapsed().as_secs_f32()
    );
    vec![map]
}

/// Lay each biome's decals over the flat battlefield rectangle.
fn place_decals(style: &Style, index: &[Vec<usize>]) -> Vec<Placed> {
    let mut out = Vec::new();
    let mut w = Vec::new();
    let hx = HALF_X + SKIRT;
    let hz = HALF_Z + SKIRT;
    for (bi, b) in style.biomes.iter().enumerate() {
        for (di, d) in b.decals.iter().enumerate() {
            let spacing = (d.size * 0.45).max(14.0);
            let nx = ((2.0 * hx) / spacing).ceil() as i32;
            let nz = ((2.0 * hz) / spacing).ceil() as i32;
            let salt = (bi * 31 + di * 7 + 1) as u32;
            for j in 0..nz {
                for i in 0..nx {
                    let h = |k: u32| hash3(i, j, k as i32, salt) * 0.5;
                    let jitter = if d.jitter > 1.0 {
                        d.jitter
                    } else {
                        d.jitter * d.size
                    }
                    .max(spacing * 0.5);
                    let px = -hx + (i as f32 + 0.5) * spacing + h(1) * 2.0 * jitter;
                    let pz = -hz + (j as f32 + 0.5) * spacing + h(2) * 2.0 * jitter;
                    if px.abs() > hx || pz.abs() > hz {
                        continue;
                    }
                    let p = Vec3::new(px, 0.0, pz);
                    if !(d.noise.0..=d.noise.1).contains(&band(p, 70 + bi as u32)) {
                        continue;
                    }
                    let sd = shore(p);
                    if !(d.water.0..=d.water.1).contains(&sd) {
                        continue;
                    }
                    if !(d.elevation.0..=d.elevation.1).contains(&elevation(p, sd)) {
                        continue;
                    }
                    style.weights(p, sd, &mut w);
                    let share = w.get(bi).copied().unwrap_or(0.0);
                    if share < 0.05 {
                        continue;
                    }
                    let size = d.size * (1.0 + d.variation.max(0.3) * h(3) * 2.0);
                    let turn = (h(4) + 0.5) * std::f32::consts::TAU;
                    let (s, c) = turn.sin_cos();
                    let e = Vec3::X;
                    let nn = Vec3::Z;
                    out.push(Placed {
                        centre: p,
                        u: e * c + nn * s,
                        v: nn * c - e * s,
                        size,
                        alpha: smooth(0.05, 0.6, share),
                        decal: index[bi][di],
                    });
                }
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn bake_flat(
    style: &Style,
    res: usize,
    tiles: &[(Option<Tex>, Option<Tex>)],
    decal_tex: &[(Option<Tex>, Option<Tex>)],
    placed: &[Placed],
) -> FaceMaps {
    let hx = HALF_X + SKIRT;
    let hz = HALF_Z + SKIRT;
    let rep_x = (2.0 * hx) / TILE;
    let rep_z = (2.0 * hz) / TILE;
    let mut color = vec![0f32; res * res * 3];
    let mut nxy = vec![0f32; res * res * 2];
    let nb = style.biomes.len();
    let g = 256usize;
    let lava = style.liquid == Liquid::Lava;
    let mut grid = vec![0f32; (g + 1) * (g + 1) * (nb + 3)];
    let mut w = Vec::new();
    for j in 0..=g {
        let pz = (j as f32 / g as f32 * 2.0 - 1.0) * hz;
        for i in 0..=g {
            let px = (i as f32 / g as f32 * 2.0 - 1.0) * hx;
            let p = Vec3::new(px, 0.0, pz);
            let sd = shore(p);
            style.weights(p, sd, &mut w);
            let k = (j * (g + 1) + i) * (nb + 3);
            grid[k..k + nb].copy_from_slice(&w);
            let edge_x = smooth(HALF_X, HALF_X + SKIRT * 0.85, px.abs());
            let edge_z = smooth(HALF_Z, HALF_Z + SKIRT * 0.85, pz.abs());
            let rim_dark = 1.0 - 0.62 * edge_x.max(edge_z);
            let hill = sym(p, 165.0, 4, 90);
            let fine = sym(p, 42.0, 2, 131);
            grid[k + nb] = (1.0 + 0.20 * hill + 0.08 * fine) * rim_dark;
            grid[k + nb + 1] = if lava {
                1.0 - smooth(-2.0, 16.0, sd)
            } else {
                0.0
            };
            // Coastal beach / wet shoreline band + worn strategic dirt logistics trails
            let beach = if !lava && style.liquid == Liquid::Water {
                (1.0 - smooth(2.0, 18.0, sd)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let trail = if !lava { road_trail(p, sd) * 0.58 } else { 0.0 };
            grid[k + nb + 2] = beach.max(trail);
        }
    }
    let field_at = |u: f32, v: f32, out: &mut Vec<f32>| {
        let x = u * g as f32;
        let y = v * g as f32;
        let (i, j) = ((x as usize).min(g - 1), (y as usize).min(g - 1));
        let (fx, fy) = (x - i as f32, y - j as f32);
        out.clear();
        for c in 0..nb + 3 {
            let at = |i: usize, j: usize| grid[(j * (g + 1) + i) * (nb + 3) + c];
            let top = at(i, j) + (at(i + 1, j) - at(i, j)) * fx;
            let bot = at(i, j + 1) + (at(i + 1, j + 1) - at(i, j + 1)) * fx;
            out.push(top + (bot - top) * fy);
        }
    };
    for y in 0..res {
        let v = (y as f32 + 0.5) / res as f32;
        for x in 0..res {
            let u = (x as f32 + 0.5) / res as f32;
            field_at(u, v, &mut w);
            let beach = w.pop().unwrap_or(0.0);
            let scorch = w.pop().unwrap_or(0.0);
            let tone = w.pop().unwrap_or(1.0) * (1.0 - 0.85 * scorch);
            let (tu, tv) = (u * rep_x, v * rep_z);
            let (mut c, mut n) = ([0f32; 3], [0f32; 2]);
            for (bi, &wb) in w.iter().enumerate() {
                if wb < 0.004 {
                    continue;
                }
                let (tile, tile_n) = &tiles[bi];
                let col = match tile {
                    Some(t) => {
                        let s1 = t.sample(tu, tv);
                        let s2 = t.sample(tu * 0.31 + 0.37, tv * 0.31 + 0.11);
                        std::array::from_fn(|k| s1[k] * 0.7 + s2[k] * 0.3)
                    }
                    None => {
                        let c = style.biomes[bi].color;
                        [c[0], c[1], c[2], 1.0]
                    }
                };
                for k in 0..3 {
                    c[k] += col[k] * wb;
                }
                if let Some(t) = tile_n {
                    let (nx, ny) = t.normal(tu, tv);
                    n[0] += nx * wb;
                    n[1] += ny * wb;
                }
            }
            if beach > 0.01 {
                // Warm coastal sand tapering to darker damp shoreline pebbles near water
                let wet = ((beach - 0.55) / 0.45).clamp(0.0, 1.0);
                let sand = [0.46 - 0.16 * wet, 0.40 - 0.14 * wet, 0.28 - 0.09 * wet];
                let blend = beach * 0.82;
                for i in 0..3 {
                    c[i] = c[i] * (1.0 - blend) + sand[i] * blend;
                }
            }
            let k = (y * res + x) * 3;
            for i in 0..3 {
                color[k + i] = c[i] * tone;
            }
            nxy[(y * res + x) * 2] = n[0];
            nxy[(y * res + x) * 2 + 1] = n[1];
        }
    }
    // Stamp decals directly onto the flat map
    for d in placed {
        let (Some(tex), tex_n) = (&decal_tex[d.decal].0, &decal_tex[d.decal].1) else {
            continue;
        };
        let half = d.size * 0.72;
        let to_x = |px: f32| (((px / hx + 1.0) * 0.5 * res as f32) as i64).clamp(0, res as i64 - 1) as usize;
        let to_y = |pz: f32| (((pz / hz + 1.0) * 0.5 * res as f32) as i64).clamp(0, res as i64 - 1) as usize;
        let (x0, x1) = (to_x(d.centre.x - half), to_x(d.centre.x + half));
        let (y0, y1) = (to_y(d.centre.z - half), to_y(d.centre.z + half));
        let (du, dv) = ((d.u.x, d.u.z), (d.v.x, d.v.z));
        for y in y0..=y1 {
            let pz = ((y as f32 + 0.5) / res as f32 * 2.0 - 1.0) * hz;
            for x in x0..=x1 {
                let px = ((x as f32 + 0.5) / res as f32 * 2.0 - 1.0) * hx;
                let rel = Vec3::new(px - d.centre.x, 0.0, pz - d.centre.z);
                let su = rel.dot(d.u) / d.size + 0.5;
                let sv = rel.dot(d.v) / d.size + 0.5;
                if !(0.0..1.0).contains(&su) || !(0.0..1.0).contains(&sv) {
                    continue;
                }
                let s = tex.sample(su, sv);
                let r = ((su - 0.5).powi(2) + (sv - 0.5).powi(2)).sqrt() * 2.0;
                let al = s[3] * d.alpha * (1.0 - smooth(0.45, 0.95, r));
                if al <= 0.002 {
                    continue;
                }
                let k = (y * res + x) * 3;
                for i in 0..3 {
                    color[k + i] += (s[i] - color[k + i]) * al;
                }
                if let Some(t) = tex_n {
                    let (nx, ny) = t.normal(su, sv);
                    let fx = nx * du.0 + ny * dv.0;
                    let fy = nx * du.1 + ny * dv.1;
                    let kn = (y * res + x) * 2;
                    nxy[kn] += (fx - nxy[kn]) * al;
                    nxy[kn + 1] += (fy - nxy[kn + 1]) * al;
                }
            }
        }
    }
    let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let mut out_c = Vec::with_capacity(res * res * 4);
    let mut out_n = Vec::with_capacity(res * res * 4);
    for i in 0..res * res {
        out_c.extend_from_slice(&[
            to8(color[i * 3]),
            to8(color[i * 3 + 1]),
            to8(color[i * 3 + 2]),
            255,
        ]);
        let (nx, ny) = (nxy[i * 2], nxy[i * 2 + 1]);
        let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
        let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-6);
        out_n.extend_from_slice(&[
            to8((nx / len + 1.0) * 0.5),
            to8((ny / len + 1.0) * 0.5),
            to8((nz / len + 1.0) * 0.5),
            255,
        ]);
    }
    FaceMaps {
        color: out_c,
        normal: out_n,
    }
}

/// Fine detail for the ground shader (`ground.wesl`): the brightness of the
/// dominant biome tile divided by its own blur, returning `(image, repeats)`.
pub fn detail(style: &Style) -> Option<(Image, f32)> {
    let mut count = vec![0u32; style.biomes.len()];
    for j in 0..40 {
        let pz = (j as f32 / 39.0 * 2.0 - 1.0) * HALF_Z;
        for i in 0..60 {
            let px = (i as f32 / 59.0 * 2.0 - 1.0) * HALF_X;
            if let Some((b, _)) = style.dominant(Vec3::new(px, 0.0, pz)) {
                count[b] += 1;
            }
        }
    }
    let main = (0..count.len()).max_by_key(|&b| count[b])?;
    let tile = Tex::load(&style.biomes[main].tile)?;
    let res = 512;
    let lum = |u: f32, v: f32| {
        let s = tile.sample(u, v);
        0.3 * s[0] + 0.59 * s[1] + 0.11 * s[2]
    };
    let full: Vec<f32> = (0..res * res)
        .map(|i| lum((i % res) as f32 / res as f32, (i / res) as f32 / res as f32))
        .collect();
    let k = (res / 16) as i64;
    let at = |x: i64, y: i64| {
        full[(y.rem_euclid(res as i64) as usize) * res + x.rem_euclid(res as i64) as usize]
    };
    let mut rows = vec![0f32; res * res];
    for y in 0..res as i64 {
        for x in 0..res as i64 {
            rows[y as usize * res + x as usize] =
                (-k..=k).map(|d| at(x + d, y)).sum::<f32>() / (2 * k + 1) as f32;
        }
    }
    let mut data = vec![0u8; res * res * 4];
    for y in 0..res as i64 {
        for x in 0..res as i64 {
            let blur = (-k..=k)
                .map(|d| rows[(y + d).rem_euclid(res as i64) as usize * res + x as usize])
                .sum::<f32>()
                / (2 * k + 1) as f32;
            let i = y as usize * res + x as usize;
            let v = (0.5 * full[i] / blur.max(0.02)).clamp(0.0, 1.0);
            let b = (v * 255.0).round() as u8;
            data[i * 4..i * 4 + 4].copy_from_slice(&[b, b, b, 255]);
        }
    }
    let mut img = mipmapped(res, data, false);
    if let ImageSampler::Descriptor(d) = &mut img.sampler {
        d.address_mode_u = ImageAddressMode::Repeat;
        d.address_mode_v = ImageAddressMode::Repeat;
    }
    Some((img, (2.0 * (HALF_X + SKIRT)) / TILE))
}

/// A square RGBA8 image with a full box-filtered mip chain.
/// The lava planet's pools: crusted plates glowing dull red between molten
/// cracks, from the lava biome's own strata texture (grey plates, yellow
/// cracks). Each repeat holds two of the strata, so a pool shows plates about
/// 60 units across. Used as the pools' colour and emissive map.
pub fn molten() -> Option<Image> {
    let strata = Tex::load("generated/textures/terrain/lava_diffuse.png")?;
    let res = 512;
    let mut data = vec![0u8; res * res * 4];
    for y in 0..res {
        for x in 0..res {
            let (u, v) = (x as f32 / res as f32 * 2.0, y as f32 / res as f32 * 2.0);
            let s = strata.sample(u, v);
            // cracks are yellow, plates neutral grey
            let crack = ((s[0] - s[2]) * 2.5).clamp(0.0, 1.0);
            // slow hot and cool swells across the plates
            let swell = 0.5 + 0.5 * strata.sample(u * 0.5 + 0.3, v * 0.5 + 0.7)[1];
            let plate = [0.32 * swell + 0.06, 0.04 * swell, 0.01];
            let hot = [1.0, 0.5 + 0.25 * crack, 0.1];
            let k = (y * res + x) * 4;
            for c in 0..3 {
                let lin = plate[c] + (hot[c] - plate[c]) * crack;
                data[k + c] = (lin.max(0.0).powf(1.0 / 2.2) * 255.0).round().min(255.0) as u8;
            }
            data[k + 3] = 255;
        }
    }
    let mut img = mipmapped(res, data, true);
    if let ImageSampler::Descriptor(d) = &mut img.sampler {
        d.address_mode_u = ImageAddressMode::Repeat;
        d.address_mode_v = ImageAddressMode::Repeat;
    }
    Some(img)
}

pub fn mipmapped(res: usize, level0: Vec<u8>, srgb: bool) -> Image {
    let mut all = level0.clone();
    let mut prev = level0;
    let mut size = res;
    let mut levels = 1;
    while size > 1 {
        let half = size / 2;
        let mut next = vec![0u8; half * half * 4];
        for y in 0..half {
            for x in 0..half {
                for c in 0..4 {
                    let at = |xx: usize, yy: usize| prev[(yy * size + xx) * 4 + c] as u32;
                    let s = at(2 * x, 2 * y)
                        + at(2 * x + 1, 2 * y)
                        + at(2 * x, 2 * y + 1)
                        + at(2 * x + 1, 2 * y + 1);
                    next[(y * half + x) * 4 + c] = ((s + 2) / 4) as u8;
                }
            }
        }
        all.extend_from_slice(&next);
        prev = next;
        size = half;
        levels += 1;
    }
    let mut img = Image::new_uninit(
        Extent3d {
            width: res as u32,
            height: res as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        if srgb {
            TextureFormat::Rgba8UnormSrgb
        } else {
            TextureFormat::Rgba8Unorm
        },
        RenderAssetUsages::RENDER_WORLD,
    );
    img.texture_descriptor.mip_level_count = levels;
    img.data = Some(all);
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 16,
        ..default()
    });
    img
}
