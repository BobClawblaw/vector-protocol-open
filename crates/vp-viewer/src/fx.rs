//! Particle effects from the shipped `.pfx` specs: muzzle flashes, death
//! explosions, fabricator spray, aircraft jets and structure glows.
//!
//! An effect is a list of emitters. Each emitter's curves come in three
//! shapes (a number, `{"keys": [[t, v], ...]}`, or a bare `[[t, v], ...]`);
//! the spec-level ones (colour, alpha, `size`) run over a particle's life
//! (0..1), the emitter-level ones (`sizeX`, `velocity`, `emissionRate`,
//! `lifetime`, ...) over the emitter's own seconds. Vectors are in the source
//! frame (Z up, -Y forward) of the bone, socket or unit they hang on.
//!
//! Particles are simulated on the CPU in game time (pausing freezes them) and
//! drawn as camera-facing (or velocity- or axis-aligned) quads, one mesh per
//! texture and blend, rebuilt every frame. What is approximated: every
//! particle lives in world space, `meshParticle` emitters and point lights
//! are skipped, ramp textures are ignored, `_lit` and `_clip` shaders are
//! drawn unlit and blended.

use crate::anim::{Bones, read_json};
use crate::{Playback, Tracking};
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use vp_sim::sim::Order;

// ---- curves --------------------------------------------------------------

#[derive(Clone, Debug)]
enum Curve {
    Const(f32),
    Keys(Vec<(f32, f32)>, bool),
}

impl Curve {
    fn parse(v: &Value) -> Option<Curve> {
        if let Some(x) = v.as_f64() {
            return Some(Curve::Const(x as f32));
        }
        let (keys, stepped) = match v {
            Value::Object(o) => (
                o.get("keys")?,
                o.get("stepped").and_then(Value::as_bool).unwrap_or(false),
            ),
            Value::Array(_) => (v, false),
            _ => return None,
        };
        let keys: Vec<(f32, f32)> = keys
            .as_array()?
            .iter()
            .filter_map(|k| Some((k[0].as_f64()? as f32, k[1].as_f64()? as f32)))
            .collect();
        (!keys.is_empty()).then_some(Curve::Keys(keys, stepped))
    }

    fn or(v: &Value, default: f32) -> Curve {
        Curve::parse(v).unwrap_or(Curve::Const(default))
    }

    fn at(&self, t: f32) -> f32 {
        match self {
            Curve::Const(x) => *x,
            Curve::Keys(k, stepped) => {
                if t <= k[0].0 {
                    return k[0].1;
                }
                for w in k.windows(2) {
                    let ((t0, v0), (t1, v1)) = (w[0], w[1]);
                    if t < t1 {
                        if *stepped || t1 <= t0 {
                            return v0;
                        }
                        return v0 + (v1 - v0) * (t - t0) / (t1 - t0);
                    }
                }
                k[k.len() - 1].1
            }
        }
    }
}

/// The `rgb` form: `[[t, intensity, [r, g, b, a]], ...]`, bytes times intensity.
fn rgb_keys(v: &Value) -> Option<Vec<(f32, Vec4)>> {
    let keys: Vec<(f32, Vec4)> = v
        .as_array()?
        .iter()
        .filter_map(|k| {
            let c = k[2].as_array()?;
            let b = |i: usize| c.get(i).and_then(Value::as_f64).unwrap_or(255.0) as f32 / 255.0;
            let s = k[1].as_f64()? as f32;
            Some((
                k[0].as_f64()? as f32,
                Vec4::new(b(0) * s, b(1) * s, b(2) * s, b(3)),
            ))
        })
        .collect();
    (!keys.is_empty()).then_some(keys)
}

fn rgb_at(k: &[(f32, Vec4)], t: f32) -> Vec4 {
    if t <= k[0].0 {
        return k[0].1;
    }
    for w in k.windows(2) {
        if t < w[1].0 {
            let f = (t - w[0].0) / (w[1].0 - w[0].0).max(1e-6);
            return w[0].1.lerp(w[1].1, f);
        }
    }
    k[k.len() - 1].1
}

// ---- specs ---------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Blend {
    Add,
    Alpha,
    /// Alpha as a dissolve threshold (the `_clip` shaders).
    Clip,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Facing {
    Camera,
    /// Long side along the particle's velocity.
    Velocity,
    /// Long side along the emitter's Y axis, turned to face the camera.
    AxialY,
    /// Long side along the emitter's Z axis (surface up), turned to face the camera.
    AxialZ,
    /// Flat in the emitter's XZ plane, facing along its Y axis.
    EmitterY,
    /// Flat in the emitter's XY plane (parallel to ground), facing along its Z axis.
    EmitterZ,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum SpawnShape {
    Box,
    Spheroid,
    Shell,
    CylinderZ,
}

struct Burst {
    time: f32,
    count: f32,
    range: f32,
    chance: f32,
}

struct Emitter {
    blend: Blend,
    /// Shaded by the sun (smoke and debris).
    lit: bool,
    texture: String,
    /// Optional 1D colour ramp sampled over particle life (0..1).
    ramp: Option<Vec<Vec4>>,
    flip: (u32, u32, bool),
    facing: Facing,
    shape: SpawnShape,
    allow_neg_z: bool,
    red: Curve,
    green: Curve,
    blue: Curve,
    alpha: Curve,
    rgb: Option<Vec<(f32, Vec4)>>,
    size_x_life: Curve,
    size_y_life: Curve,
    size_x: Curve,
    size_y: Option<Curve>,
    size_range: Vec2,
    offset: [Curve; 3],
    offset_range: Vec3,
    dir: [Curve; 3],
    dir_range: Vec3,
    speed: Curve,
    speed_range: f32,
    radial: bool,
    gravity: f32,
    drag: Curve,
    rate: Option<Curve>,
    bursts: Vec<Burst>,
    lifetime: Curve,
    lifetime_range: f32,
    emitter_life: f32,
    looping: Option<bool>,
    delay: f32,
    rotation_range: f32,
    rotation_rate_range: f32,
    max: usize,
    army: bool,
    link: Option<usize>,
    kill_on_deactivate: bool,
    end_distance: f32,
    /// Drawn nearer the camera by this share of the particle's size, so it
    /// is not cut by the ground or water it sits in.
    camera_push: f32,
}

pub struct Effect {
    emitters: Vec<Emitter>,
}

/// Resolve a procedural texture path in `assets/generated/textures/`.
fn texture_path(path: &str) -> Option<String> {
    let rel = path.trim_start_matches('/');
    let (dir, file) = rel.rsplit_once('/')?;
    let stem = file.strip_suffix(".png").unwrap_or(file);
    let generated = format!("generated/textures/{dir}");
    let full = format!("{}/{generated}", crate::skin::assets_root());
    let mut names: Vec<String> = std::fs::read_dir(&full)
        .ok()?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with(stem) && n.ends_with(".png"))
        .collect();
    names.sort();
    names.first().map(|n| format!("{generated}/{n}"))
}

/// Sample one horizontal row of a ramp texture as linear RGBA stops.
fn load_ramp(path: &str, v_frac: f32) -> Option<Vec<Vec4>> {
    if path.contains("no_ramp") {
        return None;
    }
    let rel = texture_path(path)?;
    let full = format!("{}/{rel}", crate::skin::assets_root());
    let bytes = std::fs::read(full).ok()?;
    let img = Image::from_buffer(
        &bytes,
        bevy::image::ImageType::Extension("png"),
        bevy::image::CompressedImageFormats::NONE,
        false,
        bevy::image::ImageSampler::Default,
        RenderAssetUsages::MAIN_WORLD,
    )
    .ok()?;
    let (w, h) = (img.width() as usize, img.height() as usize);
    let data = img.data.as_ref()?;
    if w == 0 || h == 0 || data.len() < w * h * 4 {
        return None;
    }
    let row = ((v_frac.clamp(0.0, 1.0) * (h as f32 - 1.0)).round() as usize).min(h - 1);
    let lin = |u: u8| Color::srgb_u8(u, 0, 0).to_linear().red;
    let out: Vec<Vec4> = (0..w)
        .map(|x| {
            let i = (row * w + x) * 4;
            Vec4::new(
                lin(data[i]),
                lin(data[i + 1]),
                lin(data[i + 2]),
                data[i + 3] as f32 / 255.0,
            )
        })
        .collect();
    Some(out)
}

fn sample_ramp(ramp: &[Vec4], t: f32) -> Vec4 {
    let x = t.clamp(0.0, 1.0) * (ramp.len() - 1) as f32;
    let i = x.floor() as usize;
    let f = x.fract();
    ramp[i].lerp(ramp[(i + 1).min(ramp.len() - 1)], f)
}

impl Effect {
    fn load(path: &str) -> Option<Effect> {
        let v = read_json(path)?;
        let mut emitters = Vec::new();
        for e in v["emitters"].as_array().into_iter().flatten() {
            let s = &e["spec"];
            let shader = s["shader"].as_str().unwrap_or("");
            // point lights and mesh particles are not drawn
            if shader.is_empty() || shader.starts_with("meshParticle") {
                continue;
            }
            let Some(texture) = s["baseTexture"].as_str().and_then(texture_path) else {
                continue;
            };
            let num = |v: &Value, d: f32| v.as_f64().map_or(d, |x| x as f32);
            let parse_burst = |b: &Value| Burst {
                time: num(&b["time"], 0.0),
                count: num(&b["count"], 1.0),
                range: num(&b["countRange"], 0.0),
                chance: num(&b["chance"], 1.0),
            };
            let bursts = match &e["emissionBursts"] {
                Value::Array(list) => list.iter().map(parse_burst).collect(),
                Value::Object(_) => vec![parse_burst(&e["emissionBursts"])],
                v => match v.as_f64() {
                    Some(n) => vec![Burst {
                        time: 0.0,
                        count: n as f32,
                        range: 0.0,
                        chance: 1.0,
                    }],
                    None => Vec::new(),
                },
            };
            let facing = match s["facing"].as_str().unwrap_or("").to_ascii_lowercase().as_str() {
                "velocity" => Facing::Velocity,
                "axialy" => Facing::AxialY,
                "axialz" => Facing::AxialZ,
                "emittery" => Facing::EmitterY,
                "emitterz" => Facing::EmitterZ,
                _ => Facing::Camera,
            };
            let shape = match e["type"]
                .as_str()
                .or_else(|| e["shape"].as_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str()
            {
                "spheroid" => SpawnShape::Spheroid,
                "shell" => SpawnShape::Shell,
                "cylinder_z" => SpawnShape::CylinderZ,
                _ => SpawnShape::Box,
            };
            let ramp_v = Curve::parse(&e["rampV"])
                .map(|c| c.at(0.0))
                .unwrap_or(0.5);
            let ramp = if shader.contains("ramp") {
                s["rampTexture"].as_str().and_then(|p| load_ramp(p, ramp_v))
            } else {
                None
            };
            let size_x_life = Curve::parse(&s["size"])
                .or_else(|| Curve::parse(&s["sizeX"]))
                .unwrap_or(Curve::Const(1.0));
            let size_y_life = Curve::parse(&s["size"])
                .or_else(|| Curve::parse(&s["sizeY"]))
                .or_else(|| Curve::parse(&s["sizeX"]))
                .unwrap_or(Curve::Const(1.0));
            let size_x = Curve::or(&e["sizeX"], 1.0);
            let raw_end = num(&e["endDistance"], 3000.0);
            emitters.push(Emitter {
                blend: if shader.contains("add") {
                    Blend::Add
                } else if shader.contains("clip") {
                    Blend::Clip
                } else {
                    Blend::Alpha
                },
                lit: shader.contains("_lit"),
                texture,
                ramp,
                flip: (
                    num(&s["flipBookColumns"], 1.0).max(1.0) as u32,
                    num(&s["flipBookRows"], 1.0).max(1.0) as u32,
                    s["flipBookRandomStart"].as_bool().unwrap_or(false),
                ),
                facing,
                shape,
                allow_neg_z: e["offsetAllowNegZ"].as_bool().unwrap_or(true),
                red: Curve::or(&s["red"], 1.0),
                green: Curve::or(&s["green"], 1.0),
                blue: Curve::or(&s["blue"], 1.0),
                alpha: Curve::or(&s["alpha"], 1.0),
                rgb: rgb_keys(&s["rgb"]),
                size_x_life,
                size_y_life,
                size_y: Curve::parse(&e["sizeY"]),
                size_x,
                size_range: Vec2::new(num(&e["sizeRangeX"], 0.0), num(&e["sizeRangeY"], 0.0)),
                offset: [&e["offsetX"], &e["offsetY"], &e["offsetZ"]].map(|v| Curve::or(v, 0.0)),
                offset_range: Vec3::new(
                    num(&e["offsetRangeX"], 0.0),
                    num(&e["offsetRangeY"], 0.0),
                    num(&e["offsetRangeZ"], 0.0),
                ),
                dir: [&e["velocityX"], &e["velocityY"], &e["velocityZ"]].map(|v| Curve::or(v, 0.0)),
                dir_range: Vec3::new(
                    num(&e["velocityRangeX"], 0.0),
                    num(&e["velocityRangeY"], 0.0),
                    num(&e["velocityRangeZ"], 0.0),
                ),
                speed: Curve::or(&e["velocity"], 0.0),
                speed_range: num(&e["velocityRange"], 0.0),
                radial: e["useRadialVelocityDir"].as_bool().unwrap_or(false),
                gravity: num(&e["gravity"], 0.0),
                drag: Curve::or(&e["drag"], 1.0),
                rate: Curve::parse(&e["emissionRate"]),
                bursts,
                lifetime: Curve::or(&e["lifetime"], 1.0),
                lifetime_range: num(&e["lifetimeRange"], 0.0),
                emitter_life: num(&e["emitterLifetime"], 1.0).max(0.01),
                looping: e["bLoop"].as_bool(),
                delay: num(&e["delay"], 0.0),
                rotation_range: num(&e["rotationRange"], 0.0),
                rotation_rate_range: num(&e["rotationRateRange"], 0.0),
                max: e["maxParticles"]
                    .as_u64()
                    .map_or(400, |m| m as usize)
                    .min(2000),
                army: num(&e["useArmyColor"], 0.0) > 0.0
                    || e["useArmyColor"].as_bool() == Some(true),
                link: e["linkIndex"].as_u64().map(|i| i as usize),
                kill_on_deactivate: e["killOnDeactivate"].as_bool().unwrap_or(false),
                end_distance: if raw_end <= 0.0 {
                    f32::INFINITY
                } else {
                    raw_end
                },
                camera_push: num(&s["cameraPush"], 0.0),
            });
        }
        // a linked emitter names its parent by its index in the file, which
        // skipped emitters shift: drop links that no longer resolve
        let n = emitters.len();
        for em in &mut emitters {
            if em.link.is_some_and(|l| l >= n) {
                em.link = None;
            }
        }
        (!emitters.is_empty()).then_some(Effect { emitters })
    }
}

// ---- unit hooks ----------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum When {
    Building,
    Moving,
    Alive,
}

struct Attached {
    when: When,
    effect: String,
    bone: Option<String>,
    offset: Vec3,
}

/// What effects one unit def carries.
#[derive(Default)]
struct UnitFx {
    attached: Vec<Attached>,
    /// Per weapon index (`fired0`, ...), else for every weapon (`fired`):
    /// (effect, socket) pairs.
    fired: HashMap<Option<usize>, Vec<(String, Option<String>)>>,
    died: Option<String>,
}

/// `"/fx/a.pfx socket_x /fx/b.pfx socket_y"`: each path with the sockets after it.
fn effect_list(s: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let mut current: Option<&str> = None;
    let mut used = true;
    for tok in s.split_whitespace() {
        if tok.ends_with(".pfx") {
            if let (Some(p), false) = (current, used) {
                out.push((p.to_string(), None));
            }
            current = Some(tok);
            used = false;
        } else if let Some(p) = current {
            out.push((p.to_string(), Some(tok.to_string())));
            used = true;
        }
    }
    if let (Some(p), false) = (current, used) {
        out.push((p.to_string(), None));
    }
    out
}

impl UnitFx {
    fn load(id: &str) -> UnitFx {
        let Some(spec) = crate::anim::spec_for(id) else {
            return UnitFx::default();
        };
        let mut fx = UnitFx::default();
        for o in spec["fx_offsets"].as_array().into_iter().flatten() {
            let when = match o["type"].as_str().unwrap_or("") {
                "build" => When::Building,
                "moving" | "moving_forward" => When::Moving,
                "idle" | "energy" | "enabled" => When::Alive,
                _ => continue,
            };
            let Some(effect) = o["filename"].as_str() else {
                continue;
            };
            let off = |i: usize| o["offset"][i].as_f64().unwrap_or(0.0) as f32;
            fx.attached.push(Attached {
                when,
                effect: effect.to_string(),
                bone: o["bone"].as_str().map(str::to_string),
                offset: Vec3::new(off(0), off(1), off(2)),
            });
        }
        for (k, v) in spec["events"].as_object().into_iter().flatten() {
            let Some(s) = v["effect_spec"].as_str() else {
                continue;
            };
            if k == "died" {
                fx.died = effect_list(s).into_iter().next().map(|(p, _)| p);
            } else if let Some(n) = k.strip_prefix("fired") {
                let weapon = if n.is_empty() {
                    None
                } else {
                    n.parse().ok().map(Some).unwrap_or(None)
                };
                fx.fired.insert(weapon, effect_list(s));
            }
        }
        fx
    }
}

// ---- instances -----------------------------------------------------------

struct Particle {
    pos: Vec3,
    vel: Vec3,
    age: f32,
    life: f32,
    size: Vec2,
    rot: f32,
    spin: f32,
    cell: u32,
    /// The emitter's Y and Z axes at birth, for axis-facing quads.
    axis: (Vec3, Vec3),
    /// Fractional emission owed by linked emitters riding on this particle.
    owed: f32,
}

/// Where an effect hangs: a position and the source frame's axes in world
/// space (columns X, Y, Z of `rot`).
#[derive(Clone, Copy)]
struct Frame {
    pos: Vec3,
    rot: Mat3,
}

/// Smooth tracking state for active construction beams: keeps the beam origin
/// glued to the post-animation nozzle bone and slews the weld point smoothly
/// onto the structure's active build plane.
#[derive(Clone, Copy)]
struct BeamState {
    nozzle: Option<Entity>,
    offset: Vec3,
    origin: Vec3,
    prev_origin: Vec3,
    aim: Vec3,
    phase: f32,
}

struct Instance {
    effect: Arc<Effect>,
    frame: Frame,
    team: usize,
    scale: f32,
    /// Persistent effects loop while active; one-shots run once.
    persistent: bool,
    active: bool,
    beam: Option<BeamState>,
    age: f32,
    owed: Vec<f32>,
    bursts: Vec<usize>,
    cycle: Vec<u32>,
    parts: Vec<Vec<Particle>>,
}

impl Instance {
    fn new(effect: Arc<Effect>, frame: Frame, team: usize, persistent: bool) -> Instance {
        Self::scaled(effect, frame, team, persistent, 1.0)
    }

    fn scaled(
        effect: Arc<Effect>,
        frame: Frame,
        team: usize,
        persistent: bool,
        scale: f32,
    ) -> Instance {
        let n = effect.emitters.len();
        Instance {
            effect,
            frame,
            team,
            scale,
            persistent,
            active: true,
            beam: None,
            age: 0.0,
            owed: vec![0.0; n],
            bursts: vec![0; n],
            cycle: vec![0; n],
            parts: (0..n).map(|_| Vec::new()).collect(),
        }
    }

    fn finished(&self) -> bool {
        if self.parts.iter().any(|p| !p.is_empty()) {
            return false;
        }
        if self.persistent {
            return !self.active;
        }
        self.effect
            .emitters
            .iter()
            .all(|e| self.age > e.delay + e.emitter_life)
    }
}

/// A small xorshift: particle scatter needs no more, and none of it reaches
/// the simulation.
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
    /// Uniform in -1..1.
    fn signed(&mut self) -> f32 {
        self.next() * 2.0 - 1.0
    }
    fn unit(&mut self) -> Vec3 {
        loop {
            let v = Vec3::new(self.signed(), self.signed(), self.signed());
            let l = v.length_squared();
            if l > 1e-3 && l <= 1.0 {
                return v / l.sqrt();
            }
        }
    }
}

const MAX_PARTICLES: usize = 60_000;

#[allow(clippy::too_many_arguments)]
fn spawn(
    em: &Emitter,
    frame: &Frame,
    origin: Vec3,
    et: f32,
    scale: f32,
    beam_dist: Option<f32>,
    pre_age: f32,
    rng: &mut Rng,
    out: &mut Vec<Particle>,
) {
    if out.len() >= em.max {
        return;
    }
    let base_off = Vec3::new(em.offset[0].at(et), em.offset[1].at(et), em.offset[2].at(et));
    let mut local = match em.shape {
        SpawnShape::Box => {
            base_off
                + Vec3::new(
                    rng.signed() * em.offset_range.x,
                    rng.signed() * em.offset_range.y,
                    rng.signed() * em.offset_range.z,
                )
        }
        SpawnShape::Spheroid => {
            let u = rng.unit() * rng.next().cbrt();
            base_off + u * em.offset_range
        }
        SpawnShape::Shell => base_off + rng.unit() * em.offset_range,
        SpawnShape::CylinderZ => {
            let a = rng.next() * std::f32::consts::TAU;
            let (s, c) = a.sin_cos();
            let rx = (base_off.x + rng.signed() * em.offset_range.x).max(0.0);
            let ry = (base_off.y + rng.signed() * em.offset_range.y).max(0.0);
            Vec3::new(c * rx, s * ry, base_off.z + rng.signed() * em.offset_range.z)
        }
    };
    if !em.allow_neg_z && local.z < 0.0 {
        local.z = -local.z;
    }
    local *= scale;
    let mut dir = Vec3::new(
        em.dir[0].at(et) + rng.signed() * em.dir_range.x,
        em.dir[1].at(et) + rng.signed() * em.dir_range.y,
        em.dir[2].at(et) + rng.signed() * em.dir_range.z,
    );
    // Keep build beam sprays tightly focused along the smoothly aimed beam
    // instead of wobbling wide around the muzzle.
    if beam_dist.is_some() && em.facing == Facing::Velocity {
        dir = Vec3::new(
            rng.signed() * 0.014,
            -1.0,
            rng.signed() * 0.014,
        );
    }
    if em.radial {
        dir += local.try_normalize().unwrap_or_else(|| rng.unit());
    }
    let speed = (em.speed.at(et) + rng.signed() * em.speed_range) * scale;
    let dir = dir.try_normalize().unwrap_or_else(|| rng.unit());
    let sx = (em.size_x.at(et) + rng.signed() * em.size_range.x).max(0.0) * scale;
    let sy = em
        .size_y
        .as_ref()
        .map_or(sx, |c| (c.at(et) + rng.signed() * em.size_range.y).max(0.0) * scale);
    let cells = em.flip.0 * em.flip.1;
    let mut life = (em.lifetime.at(et) + rng.signed() * em.lifetime_range).max(0.02);
    if let Some(dist) = beam_dist
        && em.facing == Facing::Velocity
        && speed > 1.0
    {
        life = (dist / speed).clamp(0.08, 2.2);
    }
    let vel = frame.rot * dir * speed;
    let pos = origin + frame.rot * local + vel * pre_age;
    if pre_age >= life {
        return;
    }
    out.push(Particle {
        pos,
        vel,
        age: pre_age,
        life,
        size: Vec2::new(sx, sy),
        rot: rng.signed() * em.rotation_range,
        spin: rng.signed() * em.rotation_rate_range,
        cell: if em.flip.2 {
            (rng.next() * cells as f32) as u32 % cells
        } else {
            0
        },
        axis: (frame.rot.y_axis, frame.rot.z_axis),
        owed: 0.0,
    });
}

impl Instance {
    fn step(&mut self, dt: f32, rng: &mut Rng, budget: &mut usize) {
        self.age += dt;
        let up = Vec3::Y;
        let effect = self.effect.clone();
        let beam_dist = self
            .beam
            .map(|b| (b.aim - self.frame.pos).length().max(1.5));
        let prev_origin = self.beam.map_or(self.frame.pos, |b| b.prev_origin);
        for (i, em) in effect.emitters.iter().enumerate() {
            // age and move what is alive
            let parts = &mut self.parts[i];
            parts.retain_mut(|p| {
                p.age += dt;
                let l = (p.age / p.life).clamp(0.0, 1.0);
                let drag = em.drag.at(l).clamp(0.0, 1.0).powf(dt * 60.0);
                p.vel = p.vel * drag + up * em.gravity * dt;
                p.pos += p.vel * dt;
                p.rot += p.spin * dt;
                p.age < p.life
            });
            if self.persistent && !self.active && em.kill_on_deactivate {
                parts.clear();
            }

            let emitting = if self.persistent { self.active } else { true };
            if !emitting || *budget == 0 {
                continue;
            }
            let looping = em.looping.unwrap_or(self.persistent);
            let t = self.age - em.delay;
            if t < 0.0 || (!looping && t - dt > em.emitter_life) {
                continue;
            }
            let cycle = if looping {
                (t / em.emitter_life) as u32
            } else {
                0
            };
            let et = if looping {
                t % em.emitter_life
            } else {
                t.min(em.emitter_life)
            };
            if cycle != self.cycle[i] {
                self.cycle[i] = cycle;
                self.bursts[i] = 0;
            }

            // linked emitters ride on their parent's particles
            if let Some(parent) = em.link {
                let (a, b) = if parent < i {
                    let (l, r) = self.parts.split_at_mut(i);
                    (&mut l[parent], &mut r[0])
                } else if parent > i {
                    let (l, r) = self.parts.split_at_mut(parent);
                    (&mut r[0], &mut l[i])
                } else {
                    continue;
                };
                for p in a.iter_mut() {
                    // the rate runs over the parent particle's age
                    p.owed += em.rate.as_ref().map_or(0.0, |r| r.at(p.age).max(0.0)) * dt;
                    while p.owed >= 1.0 && *budget > 0 {
                        p.owed -= 1.0;
                        *budget -= 1;
                        spawn(em, &self.frame, p.pos, p.age, self.scale, None, 0.0, rng, b);
                    }
                }
                continue;
            }

            let mut count = 0usize;
            while let Some(b) = em.bursts.get(self.bursts[i]) {
                if b.time > et && !(t - dt > em.emitter_life) {
                    break;
                }
                self.bursts[i] += 1;
                if rng.next() <= b.chance {
                    count += (b.count + rng.signed() * b.range).round().max(0.0) as usize;
                }
            }
            if let Some(r) = &em.rate
                && (looping || t <= em.emitter_life)
            {
                self.owed[i] += r.at(et).max(0.0) * dt;
                let whole = self.owed[i].floor();
                self.owed[i] -= whole;
                count += whole as usize;
            }
            let n = count.min(*budget);
            for k in 0..n {
                *budget -= 1;
                let sub = if n > 1 && self.beam.is_some() {
                    (k as f32 + 0.5) / n as f32
                } else {
                    1.0
                };
                let origin = prev_origin.lerp(self.frame.pos, sub);
                let pre_age = if self.beam.is_some() {
                    (1.0 - sub) * dt
                } else {
                    0.0
                };
                spawn(
                    em,
                    &self.frame,
                    origin,
                    et,
                    self.scale,
                    beam_dist,
                    pre_age,
                    rng,
                    &mut self.parts[i],
                );
            }
        }
        if let Some(beam) = &mut self.beam {
            beam.prev_origin = self.frame.pos;
        }
    }
}

// ---- resources -----------------------------------------------------------

/// A dynamic point light emitted by an active explosion, impact, or weld beam.
pub struct FxLight {
    pub pos: Vec3,
    pub color: Color,
    pub intensity: f32,
    pub range: f32,
}

/// A volumetric projectile ribbon trail (missile contrail, plasma bolt streak,
/// or glowing artillery arc) rendered as tapered camera-facing quads in `draw`.
pub struct Ribbon {
    pub points: Vec<Vec3>,
    pub flight: crate::fire::Flight,
    pub team: usize,
    pub width: f32,
}

/// Volumetric fluid smoke stream archetypes (zero discrete circles or dots).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FluidKind {
    /// Crisp sunlit propellant exhaust curling behind homing missiles.
    Missile,
    /// Warm pale cordite wake trailing heavy artillery shells.
    Artillery,
    /// Translucent wingtip / jet vapour contrail behind fast aircraft.
    Contrail,
    /// Dense oily charcoal smoke rising from burning damaged units (<45% HP).
    FirePlume,
    /// Smoldering atmospheric smoke column rising from charred battlefield wrecks.
    WreckPlume,
    /// One-shot rising swirling explosion mushroom/thermal column.
    ExplosionPlume,
    /// Tan earth dust kicked up behind fast moving heavy ground vehicles.
    DustWake,
    /// Subtle pale hydraulic steam / solder smoke venting from active extractors & factories.
    SteamVent,
    /// Crisp whitewater spray plume when shells or units hit lakes.
    WaterSplash,
}

impl FluidKind {
    fn is_anchored_plume(self) -> bool {
        matches!(self, Self::FirePlume | Self::WreckPlume | Self::SteamVent)
    }

    fn params(self) -> (f32, f32, f32, f32, f32, f32, [f32; 3], f32, f32) {
        // (max_age, base_width, expand, buoyancy, curl_strength, drag, base_rgb, peak_alpha, base_heat)
        match self {
            Self::Missile => (2.6, 1.55, 2.65, 2.0, 28.0, 2.4, [0.92, 0.93, 0.96], 0.76, 1.45),
            Self::Artillery => (2.1, 1.35, 2.35, 1.7, 24.0, 2.2, [0.82, 0.79, 0.74], 0.60, 0.65),
            Self::Contrail => (1.85, 0.95, 2.05, 0.4, 16.0, 1.8, [0.88, 0.92, 0.97], 0.40, 0.0),
            Self::FirePlume => (3.0, 1.85, 2.65, 9.2, 38.0, 1.5, [0.16, 0.15, 0.16], 0.82, 1.45),
            Self::WreckPlume => (3.6, 1.95, 2.75, 7.2, 34.0, 1.3, [0.21, 0.21, 0.23], 0.66, 0.50),
            Self::ExplosionPlume => (3.5, 3.05, 2.85, 11.5, 44.0, 1.8, [0.18, 0.17, 0.18], 0.88, 2.05),
            Self::DustWake => (1.35, 1.35, 2.10, 1.9, 18.0, 2.6, [0.64, 0.56, 0.44], 0.34, 0.0),
            Self::SteamVent => (1.85, 1.15, 2.15, 6.2, 22.0, 1.8, [0.84, 0.88, 0.92], 0.34, 0.0),
            Self::WaterSplash => (1.45, 2.05, 2.20, 9.5, 26.0, 2.2, [0.86, 0.94, 1.00], 0.66, 0.0),
        }
    }
}

/// Persistent scorched battlefield blast crater stamped onto terrain where heavy shells or units explode.
#[derive(Clone, Debug)]
struct BlastCrater {
    pos: Vec3,
    radius: f32,
    yaw: f32,
    age: f32,
    max_age: f32,
    ember: f32,
}

const MAX_BLAST_CRATERS: usize = 160;

#[derive(Clone, Debug)]
struct FluidNode {
    pos: Vec3,
    vel: Vec3,
    age: f32,
    max_age: f32,
    width: f32,
    arc: f32,
    heat: f32,
}

#[derive(Clone, Debug)]
struct FluidStream {
    kind: FluidKind,
    nodes: Vec<FluidNode>,
    total_arc: f32,
    last_pos: Vec3,
    idle_age: f32,
    scale: f32,
}

const MAX_FLUID_STREAMS: usize = 240;
const MAX_FLUID_NODES: usize = 44;

/// 2-octave smooth 3D vector potential for divergence-free curl turbulence.
#[inline]
fn fluid_potential(p: Vec3, t: f32) -> Vec3 {
    let q1 = p * 0.042 + Vec3::new(t * 0.34, -t * 0.22, t * 0.18);
    let q2 = p * 0.112 + Vec3::new(-t * 0.56, t * 0.42, -t * 0.29);
    let psi1 = Vec3::new(
        (q1.y * 1.13 + q1.z * 0.79).sin() + (q1.z * 1.37 - q1.x * 0.61).cos() * 0.65,
        (q1.z * 1.21 + q1.x * 0.83).sin() + (q1.x * 1.29 - q1.y * 0.67).cos() * 0.65,
        (q1.x * 1.07 + q1.y * 0.91).sin() + (q1.y * 1.41 - q1.z * 0.59).cos() * 0.65,
    );
    let psi2 = Vec3::new(
        (q2.y * 1.31 - q2.z * 0.97).sin() * 0.38,
        (q2.z * 1.19 - q2.x * 1.03).sin() * 0.38,
        (q2.x * 1.27 - q2.y * 0.89).sin() * 0.38,
    );
    psi1 + psi2
}

/// Strictly divergence-free 3D curl-noise velocity field (Bridson 2007).
#[inline]
fn curl_velocity(pos: Vec3, t: f32) -> Vec3 {
    const E: f32 = 0.25;
    let inv2e = 1.0 / (2.0 * E);
    let dx = (fluid_potential(pos + Vec3::X * E, t) - fluid_potential(pos - Vec3::X * E, t)) * inv2e;
    let dy = (fluid_potential(pos + Vec3::Y * E, t) - fluid_potential(pos - Vec3::Y * E, t)) * inv2e;
    let dz = (fluid_potential(pos + Vec3::Z * E, t) - fluid_potential(pos - Vec3::Z * E, t)) * inv2e;
    Vec3::new(dy.z - dz.y, dz.x - dx.z, dx.y - dy.x)
}

#[derive(Resource, Default)]
pub struct Effects {
    specs: HashMap<String, Option<Arc<Effect>>>,
    units: HashMap<String, Arc<UnitFx>>,
    live: Vec<Instance>,
    /// Persistent effects by (sim entity, attachment index), as indices in `live`.
    attached: HashMap<(u32, usize), usize>,
    /// Each unit's def, team and frame as last seen, for its death.
    seen: HashMap<u32, (usize, usize, Frame)>,
    /// The units whose death has a shipped effect.
    explodes: std::collections::HashSet<u32>,
    /// Short-lived dynamic light flashes (explosions / impacts): (pos, color, peak_intensity, range, age, life).
    flashes: Vec<(Vec3, Color, f32, f32, f32, f32)>,
    /// Lightweight additive sparks, fireballs & bouncing debris shards.
    trails: Vec<Particle>,
    /// Continuous 3D curl-noise advected volumetric fluid smoke streams.
    fluid_streams: HashMap<u64, FluidStream>,
    fluid_time: f32,
    next_plume_id: u64,
    /// Persistent scorched battlefield blast craters with brief cooling embers.
    craters: Vec<BlastCrater>,
    craters_dirty: bool,
    /// Live projectile ribbon trails populated each frame by `fire::fly`.
    pub ribbons: Vec<Ribbon>,
    /// Live volumetric HDR energy beams (nano-lathe construction, factory gantry,
    /// repair & reclaim arcs): `(from, to, linear_rgb, width)`.
    pub beams: Vec<(Vec3, Vec3, [f32; 3], f32)>,
    tick: u32,
    rng: Option<Rng>,
}

impl Effects {
    /// Whether a unit seen last frame dies with a shipped effect (so the
    /// viewer's own explosion can stand aside).
    pub fn explodes(&self, id: u32) -> bool {
        self.explodes.contains(&id)
    }

    /// Whether a unit def's shots have a shipped muzzle flash (so the
    /// viewer's own flash can stand aside).
    pub fn flashes(&mut self, id: &str) -> bool {
        !self.unit(id).fired.is_empty()
    }

    fn effect(&mut self, path: &str) -> Option<Arc<Effect>> {
        self.specs
            .entry(path.to_string())
            .or_insert_with(|| Effect::load(path).map(Arc::new))
            .clone()
    }

    fn unit(&mut self, id: &str) -> Arc<UnitFx> {
        self.units
            .entry(id.to_string())
            .or_insert_with(|| Arc::new(UnitFx::load(id)))
            .clone()
    }

    fn fire(&mut self, path: &str, frame: Frame, team: usize) {
        self.fire_scaled(path, frame, team, 1.0);
    }

    fn fire_scaled(&mut self, path: &str, frame: Frame, team: usize, scale: f32) {
        if let Some(e) = self.effect(path) {
            self.live
                .push(Instance::scaled(e, frame, team, false, scale));
        }
    }

    /// Feed a continuous 3D curl-noise fluid smoke stream (`key` uniquely identifies
    /// the missile, aircraft, burning unit, or smoldering wreck). Automatically
    /// subdivides fast-moving segments so trails stay 100% continuous even at 8x speed.
    pub fn push_fluid_point(&mut self, key: u64, pos: Vec3, kind: FluidKind, scale: f32) {
        let scale = scale.clamp(0.45, 2.5);
        let (max_age, base_w, _, buoyancy, _, _, _, _, base_heat) = kind.params();
        let width = base_w * scale;

        if !self.fluid_streams.contains_key(&key) {
            if self.fluid_streams.len() >= MAX_FLUID_STREAMS {
                // Evict the oldest idle stream so fresh missiles/plumes always appear
                if let Some((&evict_key, _)) = self
                    .fluid_streams
                    .iter()
                    .max_by(|a, b| a.1.idle_age.total_cmp(&b.1.idle_age))
                {
                    if self.fluid_streams[&evict_key].idle_age > 0.05 {
                        self.fluid_streams.remove(&evict_key);
                    } else {
                        return;
                    }
                }
            }
            let mut nodes = Vec::with_capacity(16);
            if kind.is_anchored_plume() {
                // Seed 3 rising starter nodes so anchored plumes immediately have smooth length
                for k in (0..3).rev() {
                    let h = k as f32 * 2.4 * scale;
                    nodes.push(FluidNode {
                        pos: pos + Vec3::new(0.0, h, 0.0),
                        vel: Vec3::new(0.0, buoyancy * 0.4, 0.0),
                        age: k as f32 * 0.28,
                        max_age,
                        width,
                        arc: (2 - k) as f32 * 2.4 * scale,
                        heat: if k == 0 { base_heat } else { base_heat * 0.35 },
                    });
                }
            } else {
                nodes.push(FluidNode {
                    pos,
                    vel: Vec3::ZERO,
                    age: 0.0,
                    max_age,
                    width,
                    arc: 0.0,
                    heat: base_heat,
                });
            }
            self.fluid_streams.insert(
                key,
                FluidStream {
                    kind,
                    nodes,
                    total_arc: if kind.is_anchored_plume() { 4.8 * scale } else { 0.0 },
                    last_pos: pos,
                    idle_age: 0.0,
                    scale,
                },
            );
            return;
        }

        let stream = self.fluid_streams.get_mut(&key).unwrap();
        stream.idle_age = 0.0;
        stream.scale = scale;

        if kind.is_anchored_plume() {
            // Keep newest node pinned on the fire/wreck; release a new rising segment
            // whenever buoyancy lifts the previous node >= 2.6 units above the source.
            let step_h = (2.6 * scale).clamp(1.8, 5.5);
            if let Some(head) = stream.nodes.last_mut() {
                head.pos = pos;
                head.vel = Vec3::ZERO;
                head.age = 0.0;
                head.heat = base_heat;
                head.width = width;
            }
            let need_new = stream.nodes.len() < 2
                || stream.nodes[stream.nodes.len() - 2].pos.distance(pos) >= step_h;
            if need_new {
                stream.total_arc += step_h;
                let released_vel = Vec3::new(0.0, buoyancy * 0.55, 0.0);
                if let Some(prev) = stream.nodes.last_mut() {
                    prev.vel = released_vel;
                }
                stream.nodes.push(FluidNode {
                    pos,
                    vel: Vec3::ZERO,
                    age: 0.0,
                    max_age,
                    width,
                    arc: stream.total_arc,
                    heat: base_heat,
                });
                if stream.nodes.len() > MAX_FLUID_NODES {
                    stream.nodes.remove(0);
                }
            }
            stream.last_pos = pos;
            return;
        }

        // Moving trail (Missile / Artillery / Contrail): subdivide fast jumps smoothly
        let prev = stream.last_pos;
        let dist = pos.distance(prev);
        if dist > 140.0 {
            // Discontinuous teleport or recycled ID: start a fresh spine
            stream.nodes.clear();
            stream.total_arc = 0.0;
            stream.nodes.push(FluidNode {
                pos,
                vel: Vec3::ZERO,
                age: 0.0,
                max_age,
                width,
                arc: 0.0,
                heat: base_heat,
            });
            stream.last_pos = pos;
            return;
        }

        let step_len = match kind {
            FluidKind::Missile => 2.8,
            FluidKind::Artillery => 3.2,
            _ => 3.6,
        };
        if dist >= step_len * 0.7 {
            let steps = ((dist / step_len).ceil() as usize).clamp(1, 14);
            let dir = (pos - prev) / dist.max(1e-4);
            // Small wake momentum pushes exhaust slightly back/outward before curl takes over
            let wake_vel = -dir * 2.2;
            for s in 1..=steps {
                let frac = s as f32 / steps as f32;
                let p = prev.lerp(pos, frac);
                stream.total_arc += dist / steps as f32;
                let sub_age = (1.0 - frac) * 0.05;
                stream.nodes.push(FluidNode {
                    pos: p,
                    vel: wake_vel,
                    age: sub_age,
                    max_age,
                    width,
                    arc: stream.total_arc,
                    heat: if s == steps { base_heat } else { base_heat * (0.4 + 0.6 * frac) },
                });
                if stream.nodes.len() > MAX_FLUID_NODES {
                    stream.nodes.remove(0);
                }
            }
            stream.last_pos = pos;
        } else if let Some(head) = stream.nodes.last_mut() {
            // Keep tip glued to engine nozzle between steps
            head.pos = pos;
            head.age = 0.0;
            head.heat = base_heat;
        }
    }

    /// Launch a one-shot swirling volumetric rising explosion smoke column at `pos`.
    pub fn spawn_explosion_plume(&mut self, pos: Vec3, scale: f32) {
        if self.fluid_streams.len() >= MAX_FLUID_STREAMS {
            return;
        }
        let scale = scale.clamp(0.45, 2.6);
        let (max_age, base_w, _, buoyancy, _, _, _, _, base_heat) =
            FluidKind::ExplosionPlume.params();
        let max_age = (max_age * (0.75 + 0.35 * scale)).clamp(2.0, 4.6);
        let width = base_w * scale;
        let id = self.next_plume_id;
        self.next_plume_id = self.next_plume_id.wrapping_add(1);
        let key = (5u64 << 44) | id;
        let angle = (id as f32 * 2.39996 + pos.x * 0.31) % std::f32::consts::TAU;
        let lean = Vec3::new(angle.cos(), 0.0, angle.sin()) * (1.4 * scale);

        let mut nodes = Vec::with_capacity(7);
        let count = 6usize;
        for i in 0..count {
            let f = i as f32 / (count - 1) as f32;
            // Seed a curved rising column from crater floor (i=count-1) up to billowing crown (i=0)
            let up_h = (1.0 - f) * (5.5 * scale);
            let spread = (1.0 - f) * lean;
            let vel_up = buoyancy * (0.55 + 0.75 * (1.0 - f));
            nodes.push(FluidNode {
                pos: pos + Vec3::new(0.0, 0.7 + up_h, 0.0) + spread,
                vel: Vec3::new(spread.x * 1.4, vel_up, spread.z * 1.4),
                age: (1.0 - f) * 0.22,
                max_age,
                width: width * (0.75 + 0.55 * (1.0 - f)),
                arc: f * 6.0 * scale,
                heat: base_heat * (0.25 + 0.75 * f),
            });
        }
        self.fluid_streams.insert(
            key,
            FluidStream {
                kind: FluidKind::ExplosionPlume,
                nodes,
                total_arc: 6.0 * scale,
                last_pos: pos,
                idle_age: 0.1,
                scale,
            },
        );
    }

    /// Stamp a persistent terrain-conforming scorched blast crater at `pos` (skipped over open water).
    pub fn spawn_crater(&mut self, pos: Vec3, radius: f32, ember: f32) {
        if crate::terrain::shore(pos) < 3.0 {
            return;
        }
        let r = radius.clamp(2.5, 28.0);
        // Avoid stacking redundant tiny craters on the exact same spot
        if self
            .craters
            .iter()
            .rev()
            .take(18)
            .any(|c| c.pos.distance_squared(pos) < (r * 0.45).powi(2) && c.radius >= r * 0.85)
        {
            return;
        }
        if self.craters.len() >= MAX_BLAST_CRATERS {
            self.craters.remove(0);
        }
        let yaw = (pos.x * 13.7 + pos.z * 7.9).abs() % std::f32::consts::TAU;
        self.craters.push(BlastCrater {
            pos: Vec3::new(pos.x, 0.0, pos.z),
            radius: r,
            yaw,
            age: 0.0,
            max_age: (140.0 + r * 8.0).min(360.0),
            ember,
        });
        self.craters_dirty = true;
    }

    /// Spawn a procedural projectile impact flash, armor sparks, blast crater, and volumetric smoke/water plume at `pos`.
    pub fn impact(&mut self, pos: Vec3, splash: f32, team: usize) {
        let (up, _, _) = crate::planet::frame(pos);
        let in_water = crate::terrain::shore(pos) < 1.0;
        if splash > 0.5 {
            let scale = (splash / 14.0).clamp(0.48, 1.55);
            if in_water {
                let id = self.next_plume_id;
                self.next_plume_id = self.next_plume_id.wrapping_add(1);
                let key = (6u64 << 44) | id;
                self.push_fluid_point(key, pos + up * 0.4, FluidKind::WaterSplash, scale * 1.15);
                self.push_fluid_point(key, pos + up * (5.2 * scale), FluidKind::WaterSplash, scale * 1.15);
            } else {
                self.fireball_puff(pos + up * 0.8, 0.85 * scale);
                self.spawn_explosion_plume(pos + up * 0.5, scale * 0.85);
                self.spawn_crater(pos, 3.6 + scale * 3.8, 0.75);
            }
            for _ in 0..3 {
                self.debris_shard(pos + up * 0.8, 12.0 * scale, team);
            }
            self.push_flash(
                pos + up * 2.0,
                Color::srgb(1.0, 0.65, 0.25),
                480_000.0 * scale,
                52.0 * scale,
                0.35,
            );
        } else {
            self.weld_spark(pos + up * 0.5, team);
            self.push_flash(
                pos + up * 1.2,
                Color::srgb(1.0, 0.72, 0.35),
                140_000.0,
                24.0,
                0.16,
            );
        }
    }

    /// Spawn a multi-stage volumetric fireball, billowing curl-noise smoke columns, persistent
    /// blast crater, and bouncing molten armor debris shards when a unit or structure explodes!
    pub fn death_fallback(
        &mut self,
        pos: Vec3,
        big_structure: bool,
        is_commander: bool,
        team: usize,
    ) {
        let (up, _, _) = crate::planet::frame(pos);
        let (plumes, shards, fireballs, spread, peak, range, life) = if is_commander {
            (4, 30, 8, 9.5, 4_200_000.0, 220.0, 1.8)
        } else if big_structure {
            (2, 16, 4, 4.4, 1_450_000.0, 110.0, 0.85)
        } else {
            (1, 7, 2, 1.8, 480_000.0, 52.0, 0.45)
        };
        let crater_r = if is_commander { 22.0 } else if big_structure { 11.5 } else { 5.2 };
        self.spawn_crater(pos, crater_r, if is_commander { 1.8 } else { 1.0 });
        // Stage 1: Blazing multi-core expanding fireballs
        for k in 0..fireballs {
            let a = k as f32 * (std::f32::consts::TAU / fireballs as f32) + pos.x * 0.17;
            let r = if k == 0 { 0.0 } else { spread * 0.45 };
            let f_scale = if is_commander { 2.4 } else if big_structure { 1.45 } else { 0.9 };
            self.fireball_puff(pos + Vec3::new(a.cos() * r, 0.8 + k as f32 * 0.65, a.sin() * r), f_scale);
        }
        // Stage 2: Rising volumetric 3D curl-noise explosion smoke columns (zero dots!)
        let p_scale = if is_commander { 2.35 } else if big_structure { 1.45 } else { 0.92 };
        for k in 0..plumes {
            let a = k as f32 * (std::f32::consts::TAU / plumes as f32) + pos.z * 0.25;
            let r = if k == 0 { 0.0 } else { spread * 0.52 };
            let off = Vec3::new(a.cos() * r, 0.4, a.sin() * r);
            self.spawn_explosion_plume(pos + off, p_scale * if k == 0 { 1.0 } else { 0.78 });
        }
        // Stage 3: Arcing molten armor debris shards that bounce off the terrain!
        let v_spd = if is_commander { 32.0 } else if big_structure { 22.0 } else { 14.0 };
        for _ in 0..shards {
            self.debris_shard(pos + up * 1.4, v_spd, team);
        }
        self.push_flash(pos + up * 3.5, Color::srgb(1.0, 0.66, 0.24), peak, range, life);
    }

    /// Emit a blazing multi-stage expanding fireball puff (white-hot -> molten orange -> ember).
    pub fn fireball_puff(&mut self, pos: Vec3, scale: f32) {
        if self.trails.len() >= 3600 {
            return;
        }
        let seed = pos.x * 3.7 + pos.z * 6.1 + self.trails.len() as f32 * 1.3;
        self.trails.push(Particle {
            pos,
            vel: Vec3::new((seed * 2.1).sin() * 1.5, 4.2 * scale, (seed * 1.7).cos() * 1.5),
            age: 0.0,
            life: 0.62 * scale.clamp(0.7, 1.8),
            size: Vec2::splat(3.4 * scale),
            rot: seed % std::f32::consts::TAU,
            spin: 1.4,
            cell: 0,
            // axis.0 = (1.0, 1.0, 0.0) tags a volumetric additive multi-stage fireball!
            axis: (Vec3::new(1.0, 1.0, 0.0), Vec3::Y),
            owed: 0.0,
        });
    }

    /// Emit a gravity-arcing, ground-bouncing molten armor debris shard.
    pub fn debris_shard(&mut self, pos: Vec3, speed: f32, team: usize) {
        if self.trails.len() >= 3600 {
            return;
        }
        let seed = pos.x * 17.3 + pos.z * 11.7 + self.trails.len() as f32 * 4.31;
        let a = seed % std::f32::consts::TAU;
        let h_spd = speed * (0.35 + (seed * 2.7).sin().abs() * 0.75);
        let v_spd = speed * (0.55 + (seed * 1.9).cos().abs() * 0.65);
        self.trails.push(Particle {
            pos,
            vel: Vec3::new(a.cos() * h_spd, v_spd, a.sin() * h_spd),
            age: 0.0,
            life: 0.85 + (seed * 3.3).sin().abs() * 0.55,
            size: Vec2::splat(0.95),
            rot: a,
            spin: 7.0,
            cell: team as u32,
            // axis.0.z > 0.5 tags a ballistic gravity-arcing bouncing debris shard!
            axis: (Vec3::new(0.0, 0.0, 1.0), Vec3::Y),
            owed: 0.0,
        });
    }

    /// Emit bright incandescent welding sparks for nano-lathe construction & heavy explosions.
    pub fn weld_spark(&mut self, pos: Vec3, team: usize) {
        if self.trails.len() >= 3200 {
            return;
        }
        let seed = pos.x * 13.7 + pos.z * 9.3 + self.trails.len() as f32 * 1.9;
        let a = seed % std::f32::consts::TAU;
        let spd = 5.0 + (seed * 3.1).sin().abs() * 8.5;
        let vel = Vec3::new(a.cos() * spd, 4.5 + (seed * 2.3).cos().abs() * 6.5, a.sin() * spd);
        self.trails.push(Particle {
            pos,
            vel,
            age: 0.0,
            life: 0.34,
            size: Vec2::splat(0.75),
            rot: a,
            spin: 4.5,
            cell: team as u32,
            axis: (Vec3::ZERO, Vec3::Y),
            owed: 0.0,
        });
    }

    /// Push a volumetric additive HDR energy beam (rendered with glowing sheath + white-hot core).
    pub fn push_beam(&mut self, from: Vec3, to: Vec3, rgb: [f32; 3], width: f32) {
        if self.beams.len() < 256 {
            self.beams.push((from, to, rgb, width));
        }
    }

    pub fn push_flash(&mut self, pos: Vec3, color: Color, intensity: f32, range: f32, life: f32) {
        if self.flashes.len() < 48 {
            self.flashes.push((pos, color, intensity, range, 0.0, life));
        }
    }

    /// Active dynamic lights near `focus` for the pooled PointLight system.
    pub fn active_lights(&self, focus: Vec3, radius: f32) -> Vec<FxLight> {
        let r2 = radius * radius;
        let mut out = Vec::new();
        for &(pos, color, peak, range, age, life) in &self.flashes {
            if pos.distance_squared(focus) <= r2 {
                let k = (1.0 - (age / life).clamp(0.0, 1.0)).powi(2);
                out.push(FxLight {
                    pos,
                    color,
                    intensity: peak * k,
                    range,
                });
            }
        }
        for inst in &self.live {
            if inst.active
                && let Some(beam) = inst.beam
                && beam.aim.distance_squared(focus) <= r2
            {
                let pulse = 0.85 + 0.15 * (inst.age * 7.0 + beam.phase).sin();
                out.push(FxLight {
                    pos: beam.aim + Vec3::Y * 1.5,
                    color: crate::TEAM[inst.team % 2],
                    intensity: 75_000.0 * pulse,
                    range: 26.0,
                });
            }
        }
        out
    }
}

/// The source frame of a unit's model root: the GLB turns source (x, y, z)
/// into (x, z, -y) under the root.
fn root_frame(t: &Transform) -> Frame {
    let r = t.rotation;
    Frame {
        pos: t.translation,
        rot: Mat3::from_cols(r * Vec3::X, r * Vec3::NEG_Z, r * Vec3::Y),
    }
}

fn bone_frame(g: &GlobalTransform) -> Frame {
    let (_, r, p) = g.to_scale_rotation_translation();
    Frame {
        pos: p,
        rot: Mat3::from_quat(r),
    }
}

/// A frame at `pos` whose source -Y points along `dir`, with Z kept as near
/// the surface's up as it can be.
fn aimed(pos: Vec3, dir: Vec3) -> Frame {
    let fwd = dir.normalize_or_zero();
    let up = Vec3::Y;
    let z = (up - fwd * up.dot(fwd))
        .try_normalize()
        .unwrap_or_else(|| fwd.any_orthonormal_vector());
    let y = -fwd;
    Frame {
        pos,
        rot: Mat3::from_cols(y.cross(z), y, z),
    }
}

/// Start and steer the effects units carry, from what the replay says they
/// are doing.
#[allow(clippy::too_many_arguments)]
fn hooks(
    time: Res<Time>,
    rate: Res<crate::skin::AnimationRate>,
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    fog: Res<crate::fog::Fog>,
    mut fx: ResMut<Effects>,
    roots: Query<(&Transform, Option<&Bones>)>,
    globals: Query<&GlobalTransform>,
) {
    let world = &pb.replayer.world;
    // seeking back starts over
    if world.tick < fx.tick {
        fx.live.clear();
        fx.attached.clear();
        fx.seen.clear();
        fx.explodes.clear();
        fx.flashes.clear();
        fx.trails.clear();
    }
    let new_tick = world.tick != fx.tick;
    fx.tick = world.tick;
    let frac = pb.acc.clamp(0.0, 1.0);
    let dt = (time.delta_secs() * rate.0).clamp(0.0, 0.1);
    let wt = world.tick as f32 / vp_sim::TICKS_PER_SECOND as f32
        + frac / vp_sim::TICKS_PER_SECOND as f32;

    let frame_of = |root: Entity, bone: Option<&str>, offset: Vec3| -> Option<Frame> {
        let (t, bones) = roots.get(root).ok()?;
        let mut f = match bone.and_then(|b| bones?.get(b)) {
            Some(b) => bone_frame(globals.get(b).ok()?),
            None if bone.is_some() => return None,
            None => root_frame(t),
        };
        f.pos += f.rot * offset;
        Some(f)
    };

    let mut alive = std::collections::HashSet::new();
    for e in &world.entities {
        let Some(t) = tracking.0.get(&e.id) else {
            continue;
        };
        alive.insert(e.id);
        let def = &world.roster.units[e.def];
        let unit = fx.unit(&def.id);
        let hidden = fog.hidden.contains(&e.id);
        if let Ok((tr, _)) = roots.get(t.entity) {
            fx.seen.insert(e.id, (e.def, t.owner, root_frame(tr)));
        }
        if !fx.explodes.contains(&e.id) && unit.died.as_deref().and_then(|p| fx.effect(p)).is_some()
        {
            fx.explodes.insert(e.id);
        }

        // what it is building, if in reach: (centre, sweep radius, active build height)
        let build_target = match e.order {
            Order::Build(id) => world
                .entity(id)
                .filter(|b| b.under_construction && world.in_build_range(e, b))
                .and_then(|b| {
                    let tb = tracking.0.get(&b.id)?;
                    let c = crate::place(tb, frac);
                    let prog = (b.build_progress.to_f64() as f32).clamp(0.08, 1.0);
                    Some((c, tb.size * 0.28, (tb.size * 0.65 * prog).max(1.2)))
                }),
            _ if def.is_factory && !e.queue.is_empty() && !e.under_construction => {
                // Aim factory beams smoothly down onto the materializing hologram
                // on the central build pad so gantry nozzles angle cleanly onto it.
                let c = crate::place(t, frac);
                let pad_h = if def.id.contains("naval") { 2.0 } else { 3.2 };
                Some((c, t.size * 0.12, pad_h))
            }
            _ => None,
        };
        let moving = t.to.distance(t.from) > 1e-3;
        for (i, a) in unit.attached.iter().enumerate() {
            let on = !hidden
                && !e.under_construction
                && match a.when {
                    When::Building => build_target.is_some(),
                    When::Moving => moving || def.is_air,
                    When::Alive => true,
                };
            let key = (e.id, i);
            let slot = fx.attached.get(&key).copied();
            if !on {
                if let Some(s) = slot {
                    fx.live[s].active = false;
                }
                continue;
            }
            let nozzle_ent = a
                .bone
                .as_deref()
                .and_then(|b| roots.get(t.entity).ok()?.1?.get(b));
            let Some(mut frame) = frame_of(t.entity, a.bone.as_deref(), a.offset) else {
                continue;
            };
            let mut sweep_goal = None;
            let phase = ((e.id.wrapping_mul(31) ^ i as u32) as f32 * 1.13) % std::f32::consts::TAU;
            if let (When::Building, Some((center, radius, build_h))) = (a.when, build_target) {
                let (up, east, north) = crate::planet::frame(center);
                // Slow, steady horizontal sweep along the active construction
                // seam — no vertical bobbing/flutter.
                let sweep = (east * (wt * 0.42 + phase).sin()
                    + north * (wt * 0.31 + phase * 1.6).cos())
                    * radius
                    + up * build_h;
                sweep_goal = Some(center + sweep);
            }
            match slot {
                Some(s) => {
                    let inst = &mut fx.live[s];
                    if let Some(goal) = sweep_goal {
                        let was_active = inst.active;
                        let beam = inst.beam.get_or_insert(BeamState {
                            nozzle: nozzle_ent,
                            offset: a.offset,
                            origin: frame.pos,
                            prev_origin: frame.pos,
                            aim: goal,
                            phase,
                        });
                        beam.nozzle = nozzle_ent;
                        beam.offset = a.offset;
                        if !was_active
                            || beam.aim.distance_squared(goal) > 120.0 * 120.0
                        {
                            beam.origin = frame.pos;
                            beam.prev_origin = frame.pos;
                            beam.aim = goal;
                        } else if dt > 0.0 {
                            let slew_aim = (dt * 6.0).min(1.0);
                            beam.aim = beam.aim.lerp(goal, slew_aim);
                            beam.origin = frame.pos;
                        }
                        frame = aimed(beam.origin, beam.aim - beam.origin);
                    }
                    inst.frame = frame;
                    inst.active = true;
                }
                None => {
                    if let Some(effect) = fx.effect(&a.effect) {
                        if let Some(goal) = sweep_goal {
                            frame = aimed(frame.pos, goal - frame.pos);
                        }
                        let mut inst = Instance::new(effect, frame, t.owner, true);
                        if let Some(goal) = sweep_goal {
                            inst.beam = Some(BeamState {
                                nozzle: nozzle_ent,
                                offset: a.offset,
                                origin: frame.pos,
                                prev_origin: frame.pos,
                                aim: goal,
                                phase,
                            });
                        }
                        fx.live.push(inst);
                        let s = fx.live.len() - 1;
                        fx.attached.insert(key, s);
                    }
                }
            }
        }
    }

    // muzzle flashes, once per stepped shot
    if new_tick {
        let mut shots = 0;
        for s in &pb.shots {
            if shots > 300 || fog.hidden.contains(&s.attacker) {
                continue;
            }
            let (Some(e), Some(t)) = (world.entity(s.attacker), tracking.0.get(&s.attacker)) else {
                continue;
            };
            let unit = fx.unit(&world.roster.units[e.def].id);
            let Some(list) = unit.fired.get(&Some(s.weapon)).or(unit.fired.get(&None)) else {
                continue;
            };
            for (path, socket) in list {
                if let Some(f) = frame_of(t.entity, socket.as_deref(), Vec3::ZERO) {
                    shots += 1;
                    fx.fire(path, f, t.owner);
                }
            }
        }
    }

    // deaths: whatever was seen and is gone
    let gone: Vec<u32> = fx
        .seen
        .keys()
        .filter(|id| !alive.contains(id))
        .copied()
        .collect();
    for id in gone {
        let (def, team, frame) = fx.seen.remove(&id).unwrap();
        fx.explodes.remove(&id);
        for i in 0.. {
            match fx.attached.remove(&(id, i)) {
                Some(s) => fx.live[s].active = false,
                None if i > 8 => break,
                None => {}
            }
        }
        if fog.hidden.contains(&id) {
            continue;
        }
        let unit = fx.unit(&world.roster.units[def].id);
        if let Some(path) = &unit.died {
            fx.fire(path, frame, team);
            let udef = &world.roster.units[def];
            let (peak, range, life) = if udef.is_commander {
                (2_400_000.0, 160.0, 1.2)
            } else if udef.is_structure {
                (950_000.0, 85.0, 0.65)
            } else {
                (360_000.0, 42.0, 0.38)
            };
            fx.push_flash(
                frame.pos + Vec3::Y * 3.0,
                Color::srgb(1.0, 0.62, 0.22),
                peak,
                range,
                life,
            );
        }
    }
}

/// Diagnostic (VP_FX_TEST=/fx/x.pfx): fire one effect at the
/// camera's focus every two seconds of game time, facing along the view.
fn test_effect(
    time: Res<Time>,
    rate: Res<crate::skin::AnimationRate>,
    rig: Res<crate::CameraRig>,
    mut fx: ResMut<Effects>,
    mut clock: Local<Option<f32>>,
) {
    let Ok(path) = std::env::var("VP_FX_TEST") else {
        return;
    };
    let t = clock.get_or_insert(2.0);
    *t += time.delta_secs() * rate.0;
    if *t >= 2.0 {
        *t = 0.0;
        fx.fire(&path, aimed(rig.focus, rig.forward), 0);
    }
}

/// Step every live effect in game time and drop the finished ones.
fn simulate(time: Res<Time>, rate: Res<crate::skin::AnimationRate>, mut fx: ResMut<Effects>) {
    let dt = (time.delta_secs() * rate.0).min(0.25);
    if dt <= 0.0 {
        return;
    }
    let mut rng = fx.rng.take().unwrap_or(Rng(0x9e37_79b9));
    let count: usize = fx
        .live
        .iter()
        .map(|i| i.parts.iter().map(Vec::len).sum::<usize>())
        .sum();
    let mut budget = MAX_PARTICLES.saturating_sub(count);
    for inst in &mut fx.live {
        inst.step(dt, &mut rng, &mut budget);
    }
    fx.flashes.retain_mut(|f| {
        f.4 += dt;
        f.4 < f.5
    });
    fx.trails.retain_mut(|p| {
        p.age += dt;
        if p.axis.0.z > 0.5 {
            // Ballistic gravity & terrain bounce for molten explosion debris shards!
            p.vel.y -= 28.0 * dt;
            p.pos += p.vel * dt;
            let floor = crate::terrain::relief(p.pos) + 0.35;
            if p.pos.y < floor {
                p.pos.y = floor;
                p.vel.y = p.vel.y.abs() * 0.42;
                p.vel.x *= 0.72;
                p.vel.z *= 0.72;
            }
        } else {
            p.pos += p.vel * dt;
        }
        p.rot += p.spin * dt;
        p.age < p.life
    });
    fx.rng = Some(rng);

    // Step 3D divergence-free curl-noise fluid smoke simulation
    fx.fluid_time += dt;
    let ft = fx.fluid_time;
    let ambient_wind = Vec3::new(4.8, 0.0, -2.6);
    fx.fluid_streams.retain(|_, stream| {
        stream.idle_age += dt;
        let (_, _, _, buoyancy, curl_str, drag, _, _, _) = stream.kind.params();
        let drag_k = (-drag * dt).exp();
        let anchored_live = stream.kind.is_anchored_plume() && stream.idle_age <= 0.30;
        let n_len = stream.nodes.len();
        for (idx, node) in stream.nodes.iter_mut().enumerate() {
            // Keep the newest node pinned to an actively burning unit/wreck
            if anchored_live && idx + 1 == n_len {
                continue;
            }
            node.age += dt;
            // Cool thermal glow quickly so only fresh exhaust / fire base glows incandescent
            node.heat = (node.heat - dt * 5.2).max(0.0);
            let life_f = (node.age / node.max_age).clamp(0.0, 1.0);
            // Curl turbulence ramps smoothly as the smoke cools and expands into eddies
            let eddy = curl_velocity(node.pos, ft) * (curl_str * (0.35 + 0.95 * life_f));
            let wind = ambient_wind * (0.45 + 0.85 * life_f);
            let rise = Vec3::Y * (buoyancy * (1.1 - 0.55 * life_f));
            node.vel *= drag_k;
            node.pos += (node.vel + eddy + wind + rise) * dt;
            // Keep fluid billows above terrain floor so ground explosions roll over hills cleanly
            let floor = crate::terrain::relief(node.pos) + 0.55;
            if node.pos.y < floor {
                node.pos.y = floor;
            }
        }
        stream.nodes.retain(|n| n.age < n.max_age);
        !(stream.nodes.is_empty() || (stream.nodes.len() < 2 && stream.idle_age > 0.35))
    });

    let mut dirty = false;
    fx.craters.retain_mut(|c| {
        c.age += dt;
        if c.ember > 0.01 {
            c.ember = (c.ember - dt * 0.35).max(0.0);
            dirty = true;
        }
        let alive = c.age < c.max_age;
        if !alive {
            dirty = true;
        }
        alive
    });
    if dirty {
        fx.craters_dirty = true;
    }

    // drop finished one-shots; persistent slots stay put (their indices are keys)
    if fx.live.iter().any(|i| !i.persistent && i.finished()) {
        let old = std::mem::take(&mut fx.live);
        let mut remap = HashMap::new();
        for (i, inst) in old.into_iter().enumerate() {
            if inst.persistent || !inst.finished() {
                remap.insert(i, fx.live.len());
                fx.live.push(inst);
            }
        }
        for s in fx.attached.values_mut() {
            *s = remap[s];
        }
    }
}

// ---- drawing -------------------------------------------------------------

/// Textured particle quads (`fx.wesl`), coloured by their vertices.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct ParticleMaterial {
    /// x: dissolve by alpha (clip), y: additive.
    #[uniform(0)]
    params: Vec4,
    #[texture(1)]
    #[sampler(2)]
    texture: Handle<Image>,
}

impl Material for ParticleMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://vp_viewer/fx.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Premultiplied
    }

    fn specialize(
        _pipeline: &bevy::pbr::MaterialPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: bevy::pbr::MaterialPipelineKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// Marker on particle batch mesh entities so `draw` can update their
/// `GlobalTransform` in `PostUpdate` without overlapping bone queries.
#[derive(Component)]
struct ParticleBatch;

/// One mesh per texture and blend, with its material.
#[derive(Resource, Default)]
struct Batches(HashMap<(String, Blend), (Entity, Handle<Mesh>)>);

#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    fx: Res<Effects>,
    assets: Res<AssetServer>,
    mut batches: ResMut<Batches>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<ParticleMaterial>>,
    sun: Query<&GlobalTransform, With<DirectionalLight>>,
    globals: Query<&GlobalTransform, (Without<DirectionalLight>, Without<Camera3d>)>,
    mut q: Query<&mut Visibility, With<ParticleBatch>>,
    cam: Query<(&GlobalTransform, &Camera), With<crate::MainCamera>>,
) {
    let Some((cam, _)) = cam.iter().find(|(_, c)| c.is_active) else {
        return;
    };
    let eye = cam.translation();
    let (right, up) = (cam.right().as_vec3(), cam.up().as_vec3());
    let to_sun = sun.iter().next().map_or(Vec3::Y, |s| s.back().as_vec3());

    #[derive(Default)]
    struct Quads {
        quads: Vec<(f32, [Vec3; 4], [Vec2; 4], [f32; 4])>,
    }
    let mut groups: HashMap<(String, Blend), Quads> = HashMap::new();
    let softdot = "generated/textures/effects/softdot.png".to_string();
    for inst in &fx.live {
        let team = crate::TEAM[inst.team].to_linear();
        // Resolve the post-animation nozzle position in PostUpdate (zero 1-frame
        // lag behind animated gantry/builder arms).
        let live_beam = inst.beam.map(|beam| {
            let from = beam
                .nozzle
                .and_then(|b| globals.get(b).ok())
                .map(|g| {
                    let f = bone_frame(g);
                    f.pos + f.rot * beam.offset
                })
                .unwrap_or(inst.frame.pos);
            (from, beam.aim, beam.phase)
        });
        // Smooth glowing energy core & weld spark for active construction beams
        if inst.active
            && let Some((from, to, phase)) = live_beam
            && eye.distance(from) < 1200.0
        {
            let span = to - from;
            let len = span.length();
            if len > 0.4 {
                let mid = (from + to) * 0.5;
                let dir = span / len;
                let to_eye = (eye - mid).normalize_or_zero();
                let side = dir.cross(to_eye).try_normalize().unwrap_or(right);
                let g = groups.entry((softdot.clone(), Blend::Add)).or_default();
                // Sample across softdot's horizontal centreline (v = 0.5) so
                // the beam is uniform & glowing all the way from nozzle to
                // weld point rather than pinching out at both ends.
                let beam_uv = [
                    Vec2::new(0.0, 0.5),
                    Vec2::new(1.0, 0.5),
                    Vec2::new(1.0, 0.5),
                    Vec2::new(0.0, 0.5),
                ];
                let dot_uv = [
                    Vec2::new(0.0, 1.0),
                    Vec2::new(1.0, 1.0),
                    Vec2::new(1.0, 0.0),
                    Vec2::new(0.0, 0.0),
                ];
                // Outer soft halo beam
                let hw = side * 0.85;
                let c_outer = [team.red * 1.1, team.green * 1.1, team.blue * 1.1, 0.42];
                g.quads.push((
                    eye.distance_squared(mid),
                    [from - hw, from + hw, to + hw, to - hw],
                    beam_uv,
                    c_outer,
                ));
                // Inner bright core beam
                let cw = side * 0.24;
                let c_inner = [
                    team.red * 1.8 + 0.9,
                    team.green * 1.8 + 0.9,
                    team.blue * 1.8 + 0.9,
                    0.9,
                ];
                g.quads.push((
                    eye.distance_squared(mid) - 0.1,
                    [from - cw, from + cw, to + cw, to - cw],
                    beam_uv,
                    c_inner,
                ));
                // Steady warm weld glow right where the beam meets the structure
                let pulse = 1.0 + 0.08 * (inst.age * 5.0 + phase).sin();
                let r_weld = 1.8 * pulse;
                let wa = right * r_weld;
                let wb = up * r_weld;
                let at = to + (eye - to).normalize_or_zero() * 0.8;
                let c_weld = [
                    team.red * 1.8 + 0.6,
                    team.green * 1.8 + 0.6,
                    team.blue * 1.8 + 0.6,
                    0.75,
                ];
                g.quads.push((
                    eye.distance_squared(to) - 0.2,
                    [at - wa - wb, at + wa - wb, at + wa + wb, at - wa + wb],
                    dot_uv,
                    c_weld,
                ));
            }
        }
        for (em, parts) in inst.effect.emitters.iter().zip(&inst.parts) {
            if parts.is_empty() || eye.distance(inst.frame.pos) > em.end_distance {
                continue;
            }
            if live_beam.is_some() && !inst.active {
                continue;
            }
            let g = groups.entry((em.texture.clone(), em.blend)).or_default();
            let (cols, rows, _) = em.flip;
            for (pi, p) in parts.iter().enumerate() {
                let l = (p.age / p.life).clamp(0.0, 1.0);
                let mut c = match &em.rgb {
                    Some(k) => rgb_at(k, l),
                    None => Vec4::new(em.red.at(l), em.green.at(l), em.blue.at(l), 1.0),
                };
                c.w *= em.alpha.at(l);
                if let Some(ramp) = &em.ramp {
                    let rc = sample_ramp(ramp, l);
                    c.x *= rc.x;
                    c.y *= rc.y;
                    c.z *= rc.z;
                    c.w *= rc.w;
                }
                if em.lit {
                    let n = Vec3::Y;
                    let k = 0.28 + 0.72 * (n.dot(to_sun) * 1.5 + 0.3).clamp(0.0, 1.0);
                    c.x *= k;
                    c.y *= k;
                    c.z *= k;
                }
                if em.army {
                    c.x *= team.red * 1.5;
                    c.y *= team.green * 1.5;
                    c.z *= team.blue * 1.5;
                }
                if c.w <= 0.003 {
                    continue;
                }
                let kx = em.size_x_life.at(l);
                let ky = em.size_y_life.at(l);
                let (mut w, mut h) = (p.size.x * kx * 0.5, p.size.y * ky * 0.5);
                // Keep huge additive explosion glow/flare quads punchy without
                // washing an orange haze across the whole viewport.
                if em.blend == Blend::Add && w.max(h) > 22.0 {
                    c.w *= 0.45;
                }
                if live_beam.is_some() && em.facing == Facing::Velocity {
                    w *= 0.65;
                    h *= 0.75;
                }
                if w <= 0.0 || h <= 0.0 {
                    continue;
                }
                // For active construction beams, lock every spark streak strictly
                // onto the live post-animation `from -> to` segment so moving
                // gantry/fabber arms never leave detached vertical curtains.
                let (p_pos, beam_axis) = if let Some((from, to, phase)) = live_beam {
                    let span = to - from;
                    let len = span.length();
                    if len <= 0.4 {
                        continue;
                    }
                    let dir = span / len;
                    if em.facing == Facing::Velocity {
                        let b_u = dir.any_orthonormal_vector();
                        let b_v = dir.cross(b_u);
                        let ang = l * 9.0 + pi as f32 * 2.39996 + phase;
                        let taper = (l * (1.0 - l) * 4.0).clamp(0.0, 1.0) * 0.20;
                        let pos = from.lerp(to, l) + (b_u * ang.cos() + b_v * ang.sin()) * taper;
                        (pos, Some(dir))
                    } else {
                        // Muzzle flash glow stays glued to the live nozzle tip.
                        (from, None)
                    }
                } else {
                    (p.pos, None)
                };
                let to_eye = (eye - p_pos).normalize_or_zero();
                let at = p_pos + to_eye * em.camera_push * w.max(h) * 2.0;
                let (a, b) = match em.facing {
                    Facing::Camera => {
                        let (s, co) = p.rot.sin_cos();
                        (right * co + up * s, up * co - right * s)
                    }
                    Facing::Velocity | Facing::AxialY | Facing::AxialZ => {
                        let axis = match em.facing {
                            Facing::Velocity => {
                                beam_axis.unwrap_or_else(|| p.vel.try_normalize().unwrap_or(p.axis.0))
                            }
                            Facing::AxialZ => p.axis.1,
                            _ => p.axis.0,
                        };
                        let side = axis.cross(to_eye).try_normalize().unwrap_or(right);
                        (side, axis)
                    }
                    Facing::EmitterY => {
                        let z = p.axis.1;
                        let x = p.axis.0.cross(z);
                        let (s, co) = p.rot.sin_cos();
                        (x * co + z * s, z * co - x * s)
                    }
                    Facing::EmitterZ => {
                        let y = p.axis.0;
                        let x = y.cross(p.axis.1);
                        let (s, co) = p.rot.sin_cos();
                        (x * co + y * s, y * co - x * s)
                    }
                };
                let (a, b) = (a * w, b * h);
                let corners = [at - a - b, at + a - b, at + a + b, at - a + b];
                let (cx, cy) = (p.cell % cols, (p.cell / cols) % rows);
                let (u0, v0) = (cx as f32 / cols as f32, cy as f32 / rows as f32);
                let (du, dv) = (1.0 / cols as f32, 1.0 / rows as f32);
                let uv = [
                    Vec2::new(u0, v0 + dv),
                    Vec2::new(u0 + du, v0 + dv),
                    Vec2::new(u0 + du, v0),
                    Vec2::new(u0, v0),
                ];
                g.quads
                    .push((eye.distance_squared(p_pos), corners, uv, c.to_array()));
            }
        }
    }

    // Draw missile smoke & artillery ember trail puffs
    if !fx.trails.is_empty() {
        let smoke_tex = "generated/textures/effects/smoke.png".to_string();
        let dot_uv = [
            Vec2::new(0.0, 1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 0.0),
        ];
        for p in &fx.trails {
            if eye.distance_squared(p.pos) > 1300.0 * 1300.0 {
                continue;
            }
            let l = (p.age / p.life).clamp(0.0, 1.0);
            let is_fireball = p.axis.0.x > 0.5 && p.axis.0.y > 0.5;
            let is_debris = p.axis.0.z > 0.5;
            let is_missile = p.axis.0.x > 0.5 && !is_fireball;
            let is_dark_smoke = p.axis.0.y > 0.5 && !is_fireball;
            let (tex, blend, r, col) = if is_fireball {
                // Multi-stage expanding fireball: white-hot core -> molten orange -> glowing ember
                let rad = p.size.x * (0.45 + 1.65 * l.sqrt());
                let a = (1.0 - l).powf(1.5) * 0.92;
                let hot = (1.0 - l * 2.2).max(0.0);
                let c = [2.6 + hot * 2.2, 1.05 + hot * 2.4, 0.18 + hot * 2.0, a];
                (softdot.clone(), Blend::Add, rad, c)
            } else if is_debris {
                // Blazing molten orange-gold arcing armor fragment
                let rad = p.size.x * (1.0 - l * 0.45);
                let a = (1.0 - l).powf(0.8) * 0.95;
                let c = [3.0, 1.65 - l * 0.9, 0.35, a];
                (softdot.clone(), Blend::Add, rad, c)
            } else if is_dark_smoke {
                let rad = p.size.x * (0.65 + 2.3 * l);
                let a = (1.0 - l).powf(1.35) * 0.48 * (l * 5.0).min(1.0);
                let ember = (1.0 - l * 4.5).max(0.0);
                let c = [0.12 + ember * 0.95, 0.11 + ember * 0.32, 0.12 + ember * 0.06, a];
                (smoke_tex.clone(), Blend::Alpha, rad, c)
            } else if is_missile {
                let rad = p.size.x * (0.55 + 1.85 * l);
                let a = (1.0 - l).powf(1.2) * 0.55;
                let warm = (1.0 - l * 3.5).max(0.0);
                let c = [0.76 + warm * 0.8, 0.78 + warm * 0.45, 0.80, a];
                (smoke_tex.clone(), Blend::Alpha, rad, c)
            } else {
                let rad = p.size.x * (1.0 - l * 0.6);
                let a = (1.0 - l) * 0.72;
                let t = crate::TEAM[(p.cell as usize) % 2].to_linear();
                let c = [t.red * 1.5 + 0.5, t.green * 1.15 + 0.25, t.blue * 0.8, a];
                (softdot.clone(), Blend::Add, rad, c)
            };
            let (s, co) = p.rot.sin_cos();
            let a = (right * co + up * s) * r;
            let b = (up * co - right * s) * r;
            let g = groups.entry((tex, blend)).or_default();
            g.quads.push((
                eye.distance_squared(p.pos),
                [p.pos - a - b, p.pos + a - b, p.pos + a + b, p.pos - a + b],
                dot_uv,
                col,
            ));
        }
    }

    // Draw volumetric tapered ribbon trails for missiles, plasma lasers, and artillery shells.
    if !fx.ribbons.is_empty() {
        let beam_uv = [
            Vec2::new(0.0, 0.5),
            Vec2::new(1.0, 0.5),
            Vec2::new(1.0, 0.5),
            Vec2::new(0.0, 0.5),
        ];
        for rib in &fx.ribbons {
            if rib.points.len() < 2 {
                continue;
            }
            let head = *rib.points.last().unwrap();
            if eye.distance_squared(head) > 1400.0 * 1400.0 {
                continue;
            }
            let tc = crate::TEAM[rib.team % 2].to_linear();
            let segs = rib.points.len() - 1;
            for i in 0..segs {
                let p0 = rib.points[i];
                let p1 = rib.points[i + 1];
                let span = p1 - p0;
                if span.length_squared() < 1e-4 {
                    continue;
                }
                let mid = (p0 + p1) * 0.5;
                let dir = span.normalize();
                let to_eye = (eye - mid).normalize_or_zero();
                let side = dir.cross(to_eye).try_normalize().unwrap_or(right);
                let frac0 = i as f32 / segs as f32;
                let frac1 = (i + 1) as f32 / segs as f32;
                let f = (frac0 + frac1) * 0.5;
                let d2 = eye.distance_squared(mid);

                match rib.flight {
                    crate::fire::Flight::Seeking => {
                        // Volumetric smoke contrail is rendered by the 3D curl-noise FluidStream;
                        // keep a crisp blazing additive rocket flame core right behind the warhead.
                        if f > 0.62 {
                            let hot = (f - 0.62) / 0.38;
                            let hw = side * (rib.width * 0.42 * hot);
                            let ga = groups.entry((softdot.clone(), Blend::Add)).or_default();
                            ga.quads.push((
                                d2,
                                [p0 - hw, p0 + hw, p1 + hw, p1 - hw],
                                beam_uv,
                                [3.2 * hot, 2.0 * hot, 0.85 * hot, 0.92 * hot],
                            ));
                        }
                    }
                    crate::fire::Flight::Direct => {
                        // Wide vibrant team-coloured plasma halo + blazing white-hot inner core
                        let hw = side * (rib.width * (0.45 + 0.55 * f));
                        let cw = hw * 0.42;
                        let ga = groups.entry((softdot.clone(), Blend::Add)).or_default();
                        ga.quads.push((
                            d2,
                            [p0 - hw, p0 + hw, p1 + hw, p1 - hw],
                            beam_uv,
                            [tc.red * 1.9, tc.green * 1.9, tc.blue * 1.9, 0.72 * f],
                        ));
                        ga.quads.push((
                            d2,
                            [p0 - cw, p0 + cw, p1 + cw, p1 - cw],
                            beam_uv,
                            [2.4, 2.4, 2.5, 0.9 * f],
                        ));
                    }
                    crate::fire::Flight::Ballistic => {
                        // Fiery golden-amber artillery/tank shell tracer arc
                        let hw = side * (rib.width * (0.35 + 0.65 * f));
                        let ga = groups.entry((softdot.clone(), Blend::Add)).or_default();
                        ga.quads.push((
                            d2,
                            [p0 - hw, p0 + hw, p1 + hw, p1 - hw],
                            beam_uv,
                            [
                                tc.red * 0.7 + 1.3,
                                tc.green * 0.7 + 0.85,
                                tc.blue * 0.6 + 0.25,
                                0.78 * f,
                            ],
                        ));
                    }
                }
            }
        }
    }

    // Draw volumetric HDR additive plasma beams (nano-lathe construction, factory gantry, repair/reclaim)
    if !fx.beams.is_empty() {
        let beam_uv = [
            Vec2::new(0.0, 0.5),
            Vec2::new(1.0, 0.5),
            Vec2::new(1.0, 0.5),
            Vec2::new(0.0, 0.5),
        ];
        let dot_uv = [
            Vec2::new(0.0, 1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 0.0),
        ];
        for &(p0, p1, rgb, width) in &fx.beams {
            let span = p1 - p0;
            if span.length_squared() < 1e-4 {
                continue;
            }
            let mid = (p0 + p1) * 0.5;
            let d2 = eye.distance_squared(mid);
            if d2 > 1400.0 * 1400.0 {
                continue;
            }
            let dir = span.normalize();
            let to_eye = (eye - mid).normalize_or_zero();
            let side = dir.cross(to_eye).try_normalize().unwrap_or(right);
            let hw = side * width;
            let cw = side * (width * 0.34);
            let ga = groups.entry((softdot.clone(), Blend::Add)).or_default();
            // Wide glowing outer plasma sheath
            ga.quads.push((
                d2,
                [p0 - hw, p0 + hw, p1 + hw, p1 - hw],
                beam_uv,
                [rgb[0] * 1.9, rgb[1] * 1.9, rgb[2] * 1.9, 0.65],
            ));
            // Blazing white-hot inner plasma filament
            ga.quads.push((
                d2,
                [p0 - cw, p0 + cw, p1 + cw, p1 - cw],
                beam_uv,
                [2.6 + rgb[0] * 0.8, 2.6 + rgb[1] * 0.8, 2.6 + rgb[2] * 0.8, 0.94],
            ));
            // Luminous welding flare halo right at the impact/nozzle tip
            let tip_r = width * 2.4;
            let a = right * tip_r;
            let b = up * tip_r;
            ga.quads.push((
                eye.distance_squared(p1),
                [p1 - a - b, p1 + a - b, p1 + a + b, p1 - a + b],
                dot_uv,
                [rgb[0] * 2.2 + 0.8, rgb[1] * 2.2 + 0.8, rgb[2] * 2.2 + 0.8, 0.88],
            ));
        }
    }

    // hide batches with nothing to draw this frame
    for (key, (e, _)) in &batches.0 {
        if !groups.contains_key(key)
            && let Ok(mut v) = q.get_mut(*e)
        {
            *v = Visibility::Hidden;
        }
    }
    for (key, mut g) in groups {
        if g.quads.is_empty() {
            continue;
        }
        // far first, so blended quads overlap in order
        g.quads.sort_by(|a, b| b.0.total_cmp(&a.0));
        // Keep batch origin fixed at world origin (precision at R=800 is <0.0001u)
        // AND sync GlobalTransform immediately — previously updating Transform
        // after TransformSystems::Propagate left GlobalTransform 1 frame stale,
        // causing every beam on the planet to jump whenever `centre` shifted!
        let centre = Vec3::ZERO;
        let n = g.quads.len();
        let mut pos = Vec::with_capacity(n * 4);
        let mut uvs = Vec::with_capacity(n * 4);
        let mut cols = Vec::with_capacity(n * 4);
        let mut idx = Vec::with_capacity(n * 6);
        for (i, (_, corners, uv, c)) in g.quads.iter().enumerate() {
            let b = (i * 4) as u32;
            for k in 0..4 {
                pos.push((corners[k] - centre).to_array());
                uvs.push(uv[k].to_array());
                cols.push(*c);
            }
            idx.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
        }
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]; n * 4]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, cols);
        mesh.insert_indices(Indices::U32(idx));

        match batches.0.get(&key) {
            Some((e, h)) => {
                if let Some(mut m) = meshes.get_mut(h) {
                    *m = mesh;
                }
                if let Ok(mut v) = q.get_mut(*e) {
                    *v = Visibility::Visible;
                }
            }
            None => {
                let h = meshes.add(mesh);
                let mat = mats.add(ParticleMaterial {
                    params: Vec4::new(
                        (key.1 == Blend::Clip) as u32 as f32,
                        (key.1 == Blend::Add) as u32 as f32,
                        0.0,
                        0.0,
                    ),
                    texture: assets.load(key.0.clone()),
                });
                let e = commands
                    .spawn((
                        ParticleBatch,
                        Mesh3d(h.clone()),
                        MeshMaterial3d(mat),
                        Transform::from_translation(centre),
                        GlobalTransform::from_translation(centre),
                        Visibility::Visible,
                        NoFrustumCulling,
                        bevy::light::NotShadowCaster,
                    ))
                    .id();
                batches.0.insert(key, (e, h));
            }
        }
    }
}

/// Volumetric domain-warped 3D curl-noise fluid smoke ribbon material (`smoke.wesl`).
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct SmokeMaterial {
    /// x: elapsed fluid seconds, y: turbulence strength, z: sun scatter strength, w: unused.
    #[uniform(0)]
    params: Vec4,
}

impl Material for SmokeMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://vp_viewer/smoke.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Premultiplied
    }

    fn specialize(
        _pipeline: &bevy::pbr::MaterialPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: bevy::pbr::MaterialPipelineKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        if let Some(ds) = &mut descriptor.depth_stencil {
            ds.depth_write_enabled = Some(false);
        }
        Ok(())
    }
}

#[derive(Component)]
struct FluidSmokeBatch;

#[derive(Resource, Default)]
struct FluidSmokeState {
    batch: Option<(Entity, Handle<Mesh>, Handle<SmokeMaterial>)>,
}

/// Render every active 3D curl-noise fluid smoke stream into a single batched volumetric mesh.
fn draw_fluid_smoke(
    mut commands: Commands,
    fx: Res<Effects>,
    mut state: ResMut<FluidSmokeState>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<SmokeMaterial>>,
    mut vis: Query<&mut Visibility, With<FluidSmokeBatch>>,
    cam: Query<(&GlobalTransform, &Camera), With<crate::MainCamera>>,
) {
    let Some((cam, _)) = cam.iter().find(|(_, c)| c.is_active) else {
        return;
    };
    let eye = cam.translation();
    let cam_right = cam.right().as_vec3();

    // Gather visible streams and sort far-to-near so overlapping plumes composite smoothly
    let mut active: Vec<(f32, &FluidStream)> = Vec::with_capacity(fx.fluid_streams.len());
    for stream in fx.fluid_streams.values() {
        if stream.nodes.len() < 2 {
            continue;
        }
        let head = stream.nodes.last().unwrap().pos;
        let tail = stream.nodes.first().unwrap().pos;
        let mid = (head + tail) * 0.5;
        let d2 = eye.distance_squared(mid);
        if d2 > 1450.0 * 1450.0 && eye.distance_squared(head) > 1450.0 * 1450.0 {
            continue;
        }
        active.push((d2, stream));
    }

    if active.is_empty() {
        if let Some((e, _, _)) = &state.batch
            && let Ok(mut v) = vis.get_mut(*e)
        {
            *v = Visibility::Hidden;
        }
        return;
    }

    active.sort_by(|a, b| b.0.total_cmp(&a.0));

    let total_nodes: usize = active.iter().map(|(_, s)| s.nodes.len()).sum();
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(total_nodes * 2);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(total_nodes * 2);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(total_nodes * 2);
    let mut colors: Vec<[f32; 4]> = Vec::with_capacity(total_nodes * 2);
    let mut indices: Vec<u32> = Vec::with_capacity(total_nodes * 6);

    for (_, stream) in active {
        let n = stream.nodes.len();
        let (_, _, expand, _, _, _, rgb, peak_alpha, _) = stream.kind.params();
        let detached = stream.idle_age > 0.30 || stream.kind == FluidKind::ExplosionPlume;
        let base_v = positions.len() as u32;
        let mut prev_side = cam_right;

        for (i, node) in stream.nodes.iter().enumerate() {
            let tangent = if i == 0 {
                stream.nodes[1].pos - node.pos
            } else if i + 1 == n {
                node.pos - stream.nodes[n - 2].pos
            } else {
                stream.nodes[i + 1].pos - stream.nodes[i - 1].pos
            };
            let dir = tangent.try_normalize().unwrap_or(Vec3::Y);
            let to_eye = (eye - node.pos).normalize_or_zero();
            let mut side = dir.cross(to_eye).try_normalize().unwrap_or(prev_side);
            if i > 0 && side.dot(prev_side) < 0.0 {
                side = -side;
            }
            prev_side = side;

            let life_f = (node.age / node.max_age).clamp(0.0, 1.0);
            let half_w = node.width * (0.70 + expand * life_f.sqrt());

            // Smooth fade at both ends so zero blunt quad cutoffs ever appear
            let strip_f = i as f32 / (n - 1) as f32;
            let tail_cap = (strip_f * 4.5).clamp(0.0, 1.0);
            let head_cap = if detached {
                ((1.0 - strip_f) * 4.5).clamp(0.0, 1.0)
            } else if i + 1 == n {
                0.35
            } else {
                ((1.0 - strip_f) * 8.0 + 0.35).clamp(0.0, 1.0)
            };
            let age_fade = (1.0 - life_f).powf(1.30);
            let alpha = (peak_alpha * age_fade * tail_cap * head_cap).clamp(0.0, 0.92);

            // Encode optional thermal glow above 1.0 in R channel (decoded cleanly in smoke.wesl)
            let col = if node.heat > 0.01 {
                [1.0 + node.heat, rgb[1], rgb[2], alpha]
            } else {
                [rgb[0], rgb[1], rgb[2], alpha]
            };

            let left = node.pos - side * half_w;
            let right = node.pos + side * half_w;
            let u = node.arc * 0.14;

            positions.push(left.to_array());
            positions.push(right.to_array());
            normals.push([0.0, 1.0, 0.0]);
            normals.push([0.0, 1.0, 0.0]);
            uvs.push([u, 0.0]);
            uvs.push([u, 1.0]);
            colors.push(col);
            colors.push(col);

            if i + 1 < n {
                let v0 = base_v + (i as u32) * 2;
                let v1 = v0 + 1;
                let v2 = v0 + 2;
                let v3 = v0 + 3;
                indices.extend_from_slice(&[v0, v1, v3, v0, v3, v2]);
            }
        }
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(indices));

    match &state.batch {
        Some((e, h_mesh, h_mat)) => {
            if let Some(mut m) = meshes.get_mut(h_mesh) {
                *m = mesh;
            }
            if let Some(mut mat) = mats.get_mut(h_mat) {
                mat.params.x = fx.fluid_time;
            }
            if let Ok(mut v) = vis.get_mut(*e) {
                *v = Visibility::Visible;
            }
        }
        None => {
            let h_mesh = meshes.add(mesh);
            let h_mat = mats.add(SmokeMaterial {
                params: Vec4::new(fx.fluid_time, 1.0, 1.0, 0.0),
            });
            let e = commands
                .spawn((
                    FluidSmokeBatch,
                    Mesh3d(h_mesh.clone()),
                    MeshMaterial3d(h_mat.clone()),
                    Transform::IDENTITY,
                    GlobalTransform::IDENTITY,
                    Visibility::Visible,
                    NoFrustumCulling,
                    bevy::light::NotShadowCaster,
                ))
                .id();
            state.batch = Some((e, h_mesh, h_mat));
        }
    }
}

#[derive(Component)]
struct CraterBatch;

#[derive(Resource, Default)]
struct CraterState {
    batch: Option<(Entity, Handle<Mesh>)>,
}

/// Render all persistent battlefield scorched blast craters into one terrain-conforming decal mesh.
fn draw_blast_craters(
    mut commands: Commands,
    mut fx: ResMut<Effects>,
    assets: Res<AssetServer>,
    mut state: ResMut<CraterState>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut vis: Query<&mut Visibility, With<CraterBatch>>,
) {
    if !fx.craters_dirty && state.batch.is_some() {
        return;
    }
    fx.craters_dirty = false;
    if fx.craters.is_empty() {
        if let Some((e, _)) = &state.batch
            && let Ok(mut v) = vis.get_mut(*e)
        {
            *v = Visibility::Hidden;
        }
        return;
    }

    let n = fx.craters.len();
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(n * 9);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(n * 9);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(n * 9);
    let mut colors: Vec<[f32; 4]> = Vec::with_capacity(n * 9);
    let mut indices: Vec<u32> = Vec::with_capacity(n * 24);

    // 3x3 terrain-conforming grid per crater so craters hug hillsides smoothly without clipping!
    for c in &fx.craters {
        let base = positions.len() as u32;
        let fade = (1.0 - ((c.age - c.max_age * 0.72).max(0.0) / (c.max_age * 0.28)).clamp(0.0, 1.0)) * 0.84;
        let (s, co) = c.yaw.sin_cos();
        let ax = Vec3::new(co, 0.0, s) * c.radius;
        let az = Vec3::new(-s, 0.0, co) * c.radius;
        for gy in 0..3 {
            let v = gy as f32 * 0.5;
            for gx in 0..3 {
                let u = gx as f32 * 0.5;
                let flat = c.pos + ax * (u * 2.0 - 1.0) + az * (v * 2.0 - 1.0);
                let p = crate::planet::on_surface(flat, 0.16);
                let is_center = gx == 1 && gy == 1;
                let col = if is_center && c.ember > 0.02 {
                    [1.0 + c.ember * 2.8, 0.45 + c.ember * 1.1, 0.14, fade]
                } else {
                    [0.95, 0.92, 0.88, fade]
                };
                positions.push(p.to_array());
                normals.push([0.0, 1.0, 0.0]);
                uvs.push([u, v]);
                colors.push(col);
            }
        }
        for gy in 0..2u32 {
            for gx in 0..2u32 {
                let a = base + gy * 3 + gx;
                indices.extend_from_slice(&[a, a + 1, a + 3, a + 1, a + 4, a + 3]);
            }
        }
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(indices));

    match &state.batch {
        Some((e, h_mesh)) => {
            if let Some(mut m) = meshes.get_mut(h_mesh) {
                *m = mesh;
            }
            if let Ok(mut v) = vis.get_mut(*e) {
                *v = Visibility::Visible;
            }
        }
        None => {
            let h_mesh = meshes.add(mesh);
            let mat = mats.add(StandardMaterial {
                base_color_texture: Some(assets.load("generated/textures/effects/scorch_a.png")),
                base_color: Color::WHITE,
                alpha_mode: AlphaMode::Blend,
                perceptual_roughness: 0.95,
                reflectance: 0.05,
                depth_bias: 6.0,
                ..default()
            });
            let e = commands
                .spawn((
                    CraterBatch,
                    Mesh3d(h_mesh.clone()),
                    MeshMaterial3d(mat),
                    Transform::IDENTITY,
                    GlobalTransform::IDENTITY,
                    Visibility::Visible,
                    NoFrustumCulling,
                    bevy::light::NotShadowCaster,
                ))
                .id();
            state.batch = Some((e, h_mesh));
        }
    }
}

pub struct FxPlugin;

impl Plugin for FxPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "fx.wesl");
        bevy::asset::embedded_asset!(app, "smoke.wesl");
        app.add_plugins((
            MaterialPlugin::<ParticleMaterial>::default(),
            MaterialPlugin::<SmokeMaterial>::default(),
        ))
        .init_resource::<Effects>()
        .init_resource::<Batches>()
        .init_resource::<FluidSmokeState>()
        .init_resource::<CraterState>()
        .add_systems(
            Update,
            (hooks, test_effect, simulate)
                .chain()
                .after(crate::anim::drive)
                .before(crate::collect_shots),
        )
        .add_systems(
            PostUpdate,
            (draw, draw_fluid_smoke, draw_blast_craters)
                .after(bevy::transform::TransformSystems::Propagate),
        );
    }
}
