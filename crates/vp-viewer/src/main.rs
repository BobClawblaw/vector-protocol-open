//! Vector Protocol replay viewer.
//!
//! Plays back a replay log written by `vp-arena --record` (or a tournament) by
//! re-simulating it tick by tick, checking every window checksum against the
//! log. Everything on screen is drawn from the simulation state with simple
//! whole planet (grass, lakes and rock massifs from the map, an atmosphere and
//! stars), the shipped unit models in team colours (or procedural shapes for
//! units without one), weapon fire from each muzzle (shells, missiles, bolts by
//! the ammo's flight type), explosions, a click-to-inspect panel, and each seat's latest
//! `intent` as a caption.
//!
//! Usage: vp-viewer <replay.vpr> [--live] [--at SECONDS] [--speed X] [--director] [--distance D] [--look LAT,LON] [--select ID|cmd0|cmd1] [--fog 0|1] [--planet NAME] [--terrain-res N] [--screenshot OUT.png]
//!
//! `--live` follows a match the arena is still recording: each window plays as
//! soon as both seats have answered, and the viewer waits at the edge for the next.
//!
//! Keys: Space pause, +/- speed, Left/Right seek 10 s, Home restart, End skip to the end,
//! WASD pan over the surface, Q/E rotate, scroll zoom (out to the whole planet),
//! right-drag orbit, F auto-director, V fog of war (all / cyan's view / amber's view), G sector grid, H help,
//! left click inspect (Escape clears).

// Bevy systems routinely take many queries and resources.
#![allow(clippy::too_many_arguments, clippy::type_complexity)]

use bevy::animation::AnimatedBy;
use bevy::animation::prelude::{AnimationGraph, AnimationPlayer};
use bevy::asset::AssetPlugin;
use bevy::camera::Hdr;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::gltf::GltfAssetLabel;
use bevy::image::{ImageAddressMode, ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor};
use bevy::input::mouse::{AccumulatedMouseMotion, MouseScrollUnit, MouseWheel};
use bevy::post_process::bloom::{Bloom, BloomPrefilter};
use bevy::prelude::*;
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use bevy::world_serialization::prelude::WorldAssetRoot;
use std::collections::HashMap;
use vp_protocol::replay::{ReplayLog, Replayer, Seat, SeatTotals};
use vp_sim::map::Medium;
use vp_sim::roster::UnitDef;
use vp_sim::{Outcome, Roster, TICKS_PER_SECOND};

mod anim;
mod audio;
mod consoles;
mod details;
mod director;
mod dressing;
mod fire;
mod fog;
mod follow;
mod fx;
mod ground;
mod hud_consoles;
mod inspect;
mod keymap;
mod minimap;
mod planet;
mod play;
mod round;
mod skin;
mod systems_vfx;
mod terrain;

use planet::{HALF_X, HALF_Z, entity_bevy_pos, on_surface, stand, to_bevy};
const TEAM: [Color; 2] = [Color::srgb(0.15, 0.85, 1.0), Color::srgb(1.0, 0.62, 0.12)];
const TEAM_NAME: [&str; 2] = ["CYAN", "AMBER"];
const SPEEDS: [f32; 8] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0];

// ---------------------------------------------------------------- arguments

struct Args {
    path: String,
    at: Option<f32>,
    speed: f32,
    screenshot: Option<String>,
    record_mp4: Option<String>,
    video_fps: u32,
    video_max_secs: Option<f32>,
    director: bool,
    distance: Option<f32>,
    /// Start looking at this (lat, lon), in degrees in cyan's frame.
    look: Option<(f32, f32)>,
    live: bool,
    /// Start with this entity inspected: an id, or `cmd0`/`cmd1` for a commander.
    select: Option<String>,
    /// Start in this seat's fog-of-war view.
    fog: Option<usize>,
    /// The planet type to paint (`terrain::PLANETS`); by default the seed picks.
    planet: Option<String>,
    /// Texels per cube face of the baked ground.
    terrain_res: usize,
    /// Start muted (`--mute`).
    mute: bool,
}

fn parse_args() -> Result<Args, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let val = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let flags_with_value = [
        "--at",
        "--speed",
        "--screenshot",
        "--record-mp4",
        "--video-fps",
        "--video-max-secs",
        "--distance",
        "--look",
        "--select",
        "--fog",
        "--planet",
        "--terrain-res",
        "--as",
        "--listen",
        "--seat",
        "--consoles",
        "--hud-consoles",
        "--arena-pid",
    ];
    let path = args
        .iter()
        .enumerate()
        .find(|(i, a)| {
            !a.starts_with("--") && (*i == 0 || !flags_with_value.contains(&args[i - 1].as_str()))
        })
        .map(|(_, a)| a.clone())
        .ok_or("usage: vp-viewer <replay.vpr> [--at SECONDS] [--speed X] [--live] [--director] [--distance D] [--screenshot OUT.png]\n\
                record one with: vp-arena 3 --skill0 0 --skill1 1 --record replays/match.vpr")?;
    let num = |flag: &str| -> Result<Option<f32>, String> {
        val(flag)
            .map(|v| v.parse().map_err(|_| format!("{flag}: not a number: {v}")))
            .transpose()
    };
    Ok(Args {
        path,
        at: num("--at")?,
        speed: num("--speed")?.unwrap_or(1.0),
        screenshot: val("--screenshot"),
        record_mp4: val("--record-mp4"),
        video_fps: num("--video-fps")?.map(|v| v.round().clamp(10.0, 60.0) as u32).unwrap_or(30),
        video_max_secs: num("--video-max-secs")?,
        director: args.iter().any(|a| a == "--director"),
        distance: num("--distance")?,
        look: match val("--look") {
            None => None,
            Some(v) => {
                let bad = || format!("--look: expected LAT,LON in degrees, got {v}");
                let (a, b) = v.split_once(',').ok_or_else(bad)?;
                Some((
                    a.trim().parse().map_err(|_| bad())?,
                    b.trim().parse().map_err(|_| bad())?,
                ))
            }
        },
        live: args.iter().any(|a| a == "--live"),
        select: val("--select"),
        fog: match val("--fog").as_deref() {
            None => None,
            Some("0") => Some(0),
            Some("1") => Some(1),
            Some(v) => return Err(format!("--fog: expected 0 or 1, got {v}")),
        },
        planet: match val("--planet") {
            Some(p) if !terrain::PLANETS.contains(&p.as_str()) => {
                return Err(format!(
                    "--planet: expected one of {:?}, got {p}",
                    terrain::PLANETS
                ));
            }
            p => p,
        },
        terrain_res: match num("--terrain-res")? {
            Some(r) if (256.0..=8192.0).contains(&r) => (r as usize).next_power_of_two(),
            Some(r) => return Err(format!("--terrain-res: 256 to 8192, got {r}")),
            None => 2048,
        },
        mute: args.iter().any(|a| a == "--mute"),
    })
}

/// The roster, and its JSON for the look tables (weapon fire, descriptions).
fn load_roster() -> Result<(Roster, String), String> {
    let path = std::env::var("VP_ROSTER").unwrap_or_else(|_| "assets/generated/roster.json".into());
    let json =
        std::fs::read_to_string(&path).map_err(|e| format!("cannot read roster {path}: {e}"))?;
    Ok((Roster::from_json(&json)?, json))
}

// ---------------------------------------------------------------- playback

#[derive(Resource)]
struct Playback {
    replayer: Replayer,
    log: ReplayLog,
    roster: Roster,
    speed: f32,
    paused: bool,
    /// Fraction of the next tick already elapsed, used to interpolate motion.
    acc: f32,
    error: Option<String>,
    /// Following a log the arena is still writing.
    live: Option<Live>,
    /// Live mode: when false (default), plays steadily at `speed` (1x) instead
    /// of auto-accelerating when windows buffer ahead. Toggle with `C` or the
    /// HUD button.
    catch_up: bool,
    /// Shots stepped since the last frame, for the weapon-fire visuals.
    shots: Vec<vp_sim::Shot>,
}

struct Live {
    path: String,
    finished: bool,
    since_poll: f32,
}

impl Playback {
    /// Ticks that can be played: up to the start of the first window whose
    /// orders have not been recorded yet.
    fn playable(&self) -> u32 {
        match &self.live {
            Some(l) if !l.finished => self.log.windows.len() as u32 * self.log.header.window_ticks,
            _ => u32::MAX,
        }
    }

    /// Pick up windows (and the end record) the arena has written since the last read.
    fn poll_live(&mut self) {
        let Some(live) = &mut self.live else { return };
        if live.finished {
            return;
        }
        let Ok(text) = std::fs::read_to_string(&live.path) else {
            return;
        };
        match ReplayLog::parse_open(&text) {
            Ok((log, finished)) => {
                live.finished = finished;
                if log.windows.len() > self.log.windows.len() || finished {
                    self.replayer.log = log.clone();
                    self.log = log;
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// True while the replay has caught up with the match and waits for the models.
    fn waiting(&self) -> bool {
        self.replayer.world.tick >= self.playable() && !self.replayer.done()
    }

    fn seek(&mut self, tick: u32) {
        if tick < self.replayer.world.tick {
            match Replayer::new(self.log.clone(), self.roster.clone()) {
                Ok(r) => self.replayer = r,
                Err(e) => {
                    self.error = Some(e);
                    return;
                }
            }
        }
        let tick = tick.min(self.playable());
        self.shots.clear();
        while self.replayer.world.tick < tick && !self.replayer.done() {
            if let Err(e) = self.replayer.step() {
                self.error = Some(e);
                self.paused = true;
                return;
            }
        }
        self.acc = 0.0;
    }

    fn total_ticks(&self) -> u32 {
        match &self.live {
            Some(l) if !l.finished => vp_sim::MAX_TICKS,
            _ => self.log.end.ticks.max(1),
        }
    }
}

/// The most shots turned into projectiles in one frame.
const MAX_SHOTS_PER_FRAME: usize = 400;

fn advance(mut pb: ResMut<Playback>, time: Res<Time>, recorder: Option<Res<VideoRecorder>>) {
    let dt = match &recorder {
        Some(r) => {
            // In lockstep video capture mode, advance simulation by exact 1/fps
            // ONLY on frames that will be captured (after warmup and when no
            // screenshot readback is in flight).
            if !r.ready_to_step() {
                return;
            }
            1.0 / r.fps as f32
        }
        None => time.delta_secs(),
    };
    if let Some(live) = &mut pb.live {
        live.since_poll += dt;
        if live.since_poll >= 0.25 {
            live.since_poll = 0.0;
            pb.poll_live();
        }
    }
    if pb.paused || pb.error.is_some() || pb.replayer.done() {
        return;
    }
    let playable = pb.playable();
    // Steady user-selected playback by default (no jarring 8x jumps). Only
    // accelerate when the user explicitly toggles Catch-up ON (`C` or button).
    let behind = playable.saturating_sub(pb.replayer.world.tick);
    let speed = if pb.catch_up
        && pb.live.is_some()
        && playable != u32::MAX
        && behind > pb.log.header.window_ticks
    {
        if behind > 4 * pb.log.header.window_ticks {
            pb.speed.max(8.0)
        } else {
            pb.speed.max(4.0)
        }
    } else {
        pb.speed
    };
    let step_dt = dt.min(0.05);
    pb.acc += step_dt * TICKS_PER_SECOND as f32 * speed;
    let mut budget = 64;
    while pb.acc >= 1.0 && budget > 0 && !pb.replayer.done() {
        if pb.replayer.world.tick >= playable {
            pb.acc = 0.0;
            break;
        }
        if let Err(e) = pb.replayer.step() {
            pb.error = Some(e);
            pb.paused = true;
            return;
        }
        // At high speed draw only a sample of the fire, never a backlog.
        let shots = std::mem::take(&mut pb.replayer.world.shots);
        if pb.shots.len() < MAX_SHOTS_PER_FRAME {
            pb.shots.extend(shots);
        }
        pb.acc -= 1.0;
        budget -= 1;
    }
    if budget == 0 {
        pb.acc = 0.0;
    }
}

fn playback_keys(
    mut pb: ResMut<Playback>,
    keys: Res<ButtonInput<KeyCode>>,
    mut help: ResMut<HelpVisible>,
) {
    if keys.just_pressed(KeyCode::Space) {
        pb.paused = !pb.paused;
    }
    let idx = SPEEDS
        .iter()
        .position(|s| (*s - pb.speed).abs() < 1e-3)
        .unwrap_or(2);
    if keys.just_pressed(KeyCode::Equal) || keys.just_pressed(KeyCode::NumpadAdd) {
        pb.speed = SPEEDS[(idx + 1).min(SPEEDS.len() - 1)];
    }
    if keys.just_pressed(KeyCode::Minus) || keys.just_pressed(KeyCode::NumpadSubtract) {
        pb.speed = SPEEDS[idx.saturating_sub(1)];
    }
    let step = 10 * TICKS_PER_SECOND;
    let now = pb.replayer.world.tick;
    if keys.just_pressed(KeyCode::ArrowRight) {
        pb.seek(now + step);
    }
    if keys.just_pressed(KeyCode::ArrowLeft) {
        pb.seek(now.saturating_sub(step));
    }
    if keys.just_pressed(KeyCode::Home) {
        pb.seek(0);
    }
    if keys.just_pressed(KeyCode::End) {
        let end = pb.total_ticks();
        pb.seek(end);
    }
    if keys.just_pressed(KeyCode::KeyH) {
        help.0 = !help.0;
    }
    if keys.just_pressed(KeyCode::KeyC) && pb.live.is_some() {
        pb.catch_up = !pb.catch_up;
    }
}

fn catch_up_button(
    mut pb: ResMut<Playback>,
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut btns: Query<
        (
            &ComputedNode,
            &UiGlobalTransform,
            &mut BorderColor,
            &mut BackgroundColor,
            &mut Visibility,
        ),
        With<CatchUpBtn>,
    >,
    mut label: Query<&mut Text, With<CatchUpLabel>>,
) {
    let live = pb.live.is_some();
    let cursor = windows.single().ok().and_then(|w| w.cursor_position());
    let clicked = mouse.just_pressed(MouseButton::Left);
    for (node, tf, mut border, mut bg, mut vis) in &mut btns {
        *vis = if live {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if !live {
            continue;
        }
        let k = node.inverse_scale_factor();
        let r = Rect::from_center_size(tf.translation * k, node.size() * k);
        let hover = cursor.is_some_and(|c| r.contains(c));
        if hover && clicked {
            pb.catch_up = !pb.catch_up;
        }
        *border = BorderColor::all(if pb.catch_up {
            TEAM[0]
        } else if hover {
            Color::srgb(0.55, 0.65, 0.78)
        } else {
            Color::srgba(0.4, 0.5, 0.65, 0.5)
        });
        *bg = BackgroundColor(if pb.catch_up {
            Color::srgba(0.05, 0.22, 0.3, 0.85)
        } else if hover {
            Color::srgba(0.06, 0.1, 0.16, 0.85)
        } else {
            Color::srgba(0.01, 0.02, 0.04, 0.72)
        });
    }
    if live {
        let playable = pb.playable();
        let behind_w = if playable == u32::MAX {
            0
        } else {
            playable.saturating_sub(pb.replayer.world.tick)
                / pb.log.header.window_ticks.max(1)
        };
        for mut t in &mut label {
            t.0 = if pb.catch_up {
                format!("Catch-up: ON (C)  +{behind_w}w")
            } else if behind_w > 0 {
                format!("Steady 1x | Catch-up: OFF (C)  +{behind_w}w")
            } else {
                "Steady 1x | Catch-up: OFF (C)".into()
            };
        }
    }
}

// ---------------------------------------------------------------- materials

#[derive(Resource)]
struct Kit {
    cube: Handle<Mesh>,
    cylinder: Handle<Mesh>,
    sphere: Handle<Mesh>,
    capsule: Handle<Mesh>,
    cone: Handle<Mesh>,
    torus: Handle<Mesh>,
    hull: [Handle<StandardMaterial>; 2],
    accent: [Handle<StandardMaterial>; 2],
    ghost: [Handle<StandardMaterial>; 2],
}

fn team_linear(p: usize, gain: f32) -> LinearRgba {
    let c = TEAM[p].to_linear();
    LinearRgba::rgb(c.red * gain, c.green * gain, c.blue * gain)
}

// ---------------------------------------------------------------- scene setup

#[derive(Resource)]
struct CameraRig {
    /// The point on the surface the camera circles.
    focus: Vec3,
    /// Where the camera looks along the ground: a unit vector tangent to the
    /// surface at `focus`, carried along as the focus moves (no fixed north,
    /// so the camera passes over the poles like anywhere else).
    forward: Vec3,
    pitch: f32,
    distance: f32,
    director: bool,
    /// The camera's right vector last frame, for screen-aligned overlays.
    right: Vec3,
}

#[derive(Resource)]
struct HelpVisible(bool);

#[derive(Resource)]
struct StartDirector(bool);

/// Camera distance from `--distance` (past ~1800 the whole planet frames)
/// and the point from `--look`.
#[derive(Resource)]
struct StartDistance(Option<f32>, Option<(f32, f32)>);

/// The planet type chosen for this replay and the bake resolution.
#[derive(Resource)]
pub struct PlanetChoice {
    pub name: String,
    res: usize,
}

#[derive(Component)]
pub struct MainCamera;

#[derive(Component)]
pub struct PipCamera;

#[derive(Component)]
struct PipFrame;

#[derive(Component)]
struct PipLabel;

#[derive(Component)]
struct HudTop;
#[derive(Component)]
struct HudPlayer(usize);
#[derive(Component)]
struct HudBanner;
#[derive(Component)]
struct HudHelp;
#[derive(Component)]
struct CatchUpBtn;
#[derive(Component)]
struct CatchUpLabel;
#[derive(Component)]
struct TimelineFill;
#[derive(Component)]
struct UplinkPip(usize);
#[derive(Component)]
struct TugBarCyan;
#[derive(Component)]
struct HudToastBox;
#[derive(Component)]
struct HudToastText;

#[derive(Default)]
struct BroadcastMilestones {
    last_tick: u32,
    barrier_announced: bool,
    t2_announced: [bool; 2],
    uplink_owners: Vec<Option<u8>>,
    cmd_alert_tick: [u32; 2],
    toast_msg: String,
    toast_color: Color,
    toast_ttl: f32,
}

impl BroadcastMilestones {
    fn push(&mut self, msg: String, col: Color) {
        self.toast_msg = msg;
        self.toast_color = col;
        self.toast_ttl = 3.2;
    }
}

#[allow(clippy::too_many_arguments)]
fn setup(
    director: Res<StartDirector>,
    start_distance: Res<StartDistance>,
    planet_choice: Res<PlanetChoice>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut graphs: ResMut<Assets<AnimationGraph>>,
    mut images: ResMut<Assets<Image>>,
    mut ground_mats: ResMut<Assets<ground::GroundMaterial>>,
    mut water_mats: ResMut<Assets<planet::WaterMaterial>>,
    mut atmo_mats: ResMut<Assets<planet::AtmosphereMaterial>>,
    mut cloud_mats: ResMut<Assets<planet::CloudMaterial>>,
    assets: Res<AssetServer>,
    pb: Res<Playback>,
) {
    let world = &pb.replayer.world;

    // Shared unit-sized meshes; every visual is a scaled instance of one of these.
    let kit = Kit {
        cube: meshes.add(Cuboid::new(1.0, 1.0, 1.0)),
        cylinder: meshes.add(Cylinder::new(0.5, 1.0)),
        sphere: meshes.add(Sphere::new(0.5)),
        capsule: meshes.add(Capsule3d::new(0.5, 1.0)),
        cone: meshes.add(Cone::new(0.5, 1.0)),
        torus: meshes.add(Torus::new(0.38, 0.5)),
        hull: [0, 1].map(|p| {
            let t = TEAM[p].to_linear();
            mats.add(StandardMaterial {
                base_color: Color::linear_rgb(
                    0.16 + t.red * 0.12,
                    0.17 + t.green * 0.12,
                    0.19 + t.blue * 0.12,
                ),
                metallic: 0.55,
                perceptual_roughness: 0.42,
                ..default()
            })
        }),
        accent: [0, 1].map(|p| {
            mats.add(StandardMaterial {
                base_color: TEAM[p],
                emissive: team_linear(p, 6.0),
                ..default()
            })
        }),
        ghost: [0, 1].map(|p| {
            mats.add(StandardMaterial {
                base_color: TEAM[p].with_alpha(0.28),
                emissive: team_linear(p, 1.2),
                alpha_mode: AlphaMode::Blend,
                ..default()
            })
        }),
    };

    // The planet: its biomes, decals and relief from the planet type's specs.
    let style = terrain::Style::load(&planet_choice.name);
    commands.insert_resource(planet::Lakes::new(&world.map));
    if !world.system_mode {
        terrain::init(&world.map);
        let faces = terrain::bake(&style, planet_choice.res);
        let water_tex = planet::WaterTextures::load(&mut images);
        planet::spawn(
            &mut commands,
            &world.map,
            &mut meshes,
            &mut mats,
            &mut images,
            &style,
            faces,
            planet_choice.res,
            water_tex,
            tiled(
                &assets,
                "generated/textures/terrain/rock_layers_diffuse.png",
                true,
            ),
            tiled(
                &assets,
                "generated/textures/effects/cloud_noise.png",
                false,
            ),
            &mut ground_mats,
            &mut water_mats,
            &mut atmo_mats,
            &mut cloud_mats,
        );
        // The metal spots' decals and each biome's features.
        dressing::spawn(
            &mut commands,
            &world.map,
            &style,
            &mut meshes,
            &mut mats,
            &assets,
        );
    } else {
        // Solar System key + fill lighting for all 4 orbital planetary theaters.
        commands.spawn((
            DirectionalLight {
                illuminance: 14_500.0,
                color: Color::srgb(1.0, 0.96, 0.88),
                shadow_maps_enabled: true,
                ..default()
            },
            Transform::default().looking_to(Vec3::new(-0.35, -0.78, -0.52), Vec3::Y),
        ));
        commands.spawn((
            DirectionalLight {
                illuminance: 4_500.0,
                color: Color::srgb(0.45, 0.65, 0.95),
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::default().looking_to(Vec3::new(0.45, 0.42, 0.78), Vec3::Y),
        ));
        commands.insert_resource(bevy::light::DirectionalLightShadowMap { size: 4096 });
    }
    commands.insert_resource(kit);
    commands.insert_resource(fire::FireKit::new(&mut meshes, &mut mats));
    inspect::spawn_panel(&mut commands);
    if !world.system_mode {
        fog::spawn(&mut commands, &mut meshes, &mut mats);
    }

    // Start over the cyan base (or `--look`), fixed north-up C&C isometric camera.
    let home = match start_distance.1 {
        Some((lat, lon)) => planet::entity_bevy_pos(
            0,
            vp_protocol::from_lat_lon(vp_sim::PlayerId(0), lat, lon),
            world.system_mode,
        ),
        None => planet::entity_bevy_pos(0, world.map.starts[0], world.system_mode),
    };
    commands.insert_resource(CameraRig {
        focus: on_surface(home, 0.0),
        forward: Vec3::NEG_Z,
        pitch: 0.74,
        distance: start_distance.0.unwrap_or(260.0),
        director: director.0,
        right: Vec3::X,
    });

    // Diagnostic: models parked in front of the camera, dressed and running.
    // VP_DEBUG_MODELS=units/land/assault_bot/assault_bot.glb,... (or 1 for a tank).
    if let Ok(list) = std::env::var("VP_DEBUG_MODELS") {
        let list = if list == "1" {
            "units/land/tank_armor/tank_armor.glb".to_string()
        } else {
            list
        };
        let models: Vec<&str> = list.split(',').collect();
        let (_, east, _) = planet::frame(home);
        for (i, m) in models.iter().enumerate() {
            let path = format!("generated/models/{m}");
            let p = on_surface(
                home + east * (i as f32 - (models.len() - 1) as f32 / 2.0) * 30.0,
                0.0,
            );
            commands.spawn((
                WorldAssetRoot(assets.load(GltfAssetLabel::Scene(0).from_asset(path.clone()))),
                Transform::from_translation(p)
                    .with_rotation(stand(p, Vec3::ZERO))
                    .with_scale(Vec3::splat(4.0)),
                Visibility::default(),
                skin::ModelLook {
                    clips: skin::Clips::load(&path, &assets, &mut graphs),
                    model: path,
                    team: i % 2,
                },
            ));
        }
        commands.insert_resource(CameraRig {
            focus: on_surface(home, 0.0),
            forward: -planet::frame(home).2,
            pitch: 0.6,
            distance: 90.0,
            director: false,
            right: Vec3::X,
        });
    }
    let cam = commands
        .spawn((
            MainCamera,
            IsDefaultUiCamera,
            Camera3d::default(),
            Camera {
                order: 0,
                ..default()
            },
            Hdr,
            Msaa::Off,
            bevy::anti_alias::fxaa::Fxaa::default(),
            bevy::pbr::ScreenSpaceAmbientOcclusion {
                quality_level: bevy::pbr::ScreenSpaceAmbientOcclusionQualityLevel::High,
                radius: 2.4,
                constant_object_thickness: 0.42,
            },
            Tonemapping::TonyMcMapface,
            bevy::render::view::ColorGrading {
                global: bevy::render::view::ColorGradingGlobal {
                    exposure: 0.05,
                    temperature: 0.025,
                    tint: -0.008,
                    hue: 0.0,
                    post_saturation: 1.01,
                    ..default()
                },
                shadows: bevy::render::view::ColorGradingSection {
                    saturation: 1.06,
                    contrast: 0.98,
                    gamma: 1.03,
                    gain: 1.03,
                    lift: 0.005,
                },
                midtones: bevy::render::view::ColorGradingSection {
                    saturation: 1.02,
                    contrast: 1.04,
                    gamma: 1.0,
                    gain: 1.02,
                    lift: 0.0,
                },
                highlights: bevy::render::view::ColorGradingSection {
                    saturation: 0.98,
                    contrast: 1.03,
                    gamma: 1.0,
                    gain: 1.04,
                    lift: 0.0,
                },
            },
            // Crisp, selective HDR bloom so glowing plasma cores, visors, lasers,
            // nano-lathe arcs, thruster plumes, and explosions radiate cleanly.
            Bloom {
                intensity: 0.27,
                low_frequency_boost: 0.48,
                low_frequency_boost_curvature: 0.85,
                high_pass_frequency: 1.0,
                prefilter: BloomPrefilter {
                    threshold: 0.96,
                    threshold_softness: 0.35,
                },
                ..Bloom::NATURAL
            },
            // The whole planet and the star shell must fit inside the far plane.
            Projection::Perspective(PerspectiveProjection {
                near: 0.5,
                far: 30_000.0,
                ..default()
            }),
            AmbientLight {
                color: Color::srgb(0.48, 0.66, 0.96),
                brightness: 520.0,
                ..default()
            },
            planet::env_light(&style, &mut images),
            Transform::default(),
        ))
        .id();
    let sky_opt = if pb.replayer.world.bodies.len() == 1 {
        planet::atmosphere_skybox(&style, &mut images)
            .or_else(|| planet::skybox_cubemap(pb.log.header.seed, &mut images))
    } else {
        planet::skybox_cubemap(pb.log.header.seed, &mut images)
    };
    if let Some(sky) = sky_opt {
        commands.entity(cam).insert(bevy::light::Skybox {
            image: Some(sky),
            brightness: if pb.replayer.world.bodies.len() == 1 && style.atmosphere.is_some() {
                860.0
            } else {
                420.0
            },
            rotation: Quat::IDENTITY,
        });
    }
    // Haze, as the source's terrain shader blends toward a sky colour at
    // grazing angles: tinted by the planet's atmosphere, ranged each frame by
    // `haze` so the ground under the camera stays clear and the horizon and
    // limb fade. Airless planets get none.
    if let Some([r, g, b, _]) = style.atmosphere {
        let top = r.max(g).max(b).max(0.01);
        let tint = |c: f32| 0.08 + 0.5 * c / top;
        let [sr, sg, sb] = style.sun;
        commands.entity(cam).insert(DistanceFog {
            color: Color::srgb(tint(r), tint(g), tint(b)),
            directional_light_color: Color::srgba(sr, sg, sb, 0.35),
            directional_light_exponent: 24.0,
            falloff: FogFalloff::Linear {
                start: 1e6,
                end: 2e6,
            },
        });
    }

    // Secondary Multi-Panel Picture-in-Picture camera (`CAM 2`): activates
    // smoothly in the upper-right inset whenever a second intense combat front,
    // inbound nuke, drop-pod raid, or second planet is active!
    commands.spawn((
        PipCamera,
        Camera3d::default(),
        Camera {
            order: 1,
            is_active: false,
            clear_color: bevy::camera::ClearColorConfig::Custom(Color::srgb(0.02, 0.03, 0.05)),
            ..default()
        },
        Hdr,
        Msaa::Off,
        Tonemapping::TonyMcMapface,
        Projection::Perspective(PerspectiveProjection {
            near: 0.5,
            far: 30_000.0,
            ..default()
        }),
        AmbientLight {
            color: Color::srgb(0.48, 0.62, 0.88),
            brightness: 175.0,
            ..default()
        },
        planet::env_light(&style, &mut images),
        Transform::default(),
    ));

    spawn_hud(&mut commands);
}

/// Subtle planetary aerial perspective on close/medium shots that melts distant
/// ridges & map edges into atmospheric golden-azure haze while keeping overviews crisp.
fn haze(rig: Res<CameraRig>, mut cam: Query<(&Transform, &mut DistanceFog), With<MainCamera>>) {
    for (_t, mut fog) in &mut cam {
        let start = if rig.distance > 750.0 {
            rig.distance * 2.1
        } else {
            (rig.distance * 1.45).max(520.0)
        };
        fog.falloff = FogFalloff::Linear {
            start,
            end: start * 3.1,
        };
    }
}

fn text(s: &str, size: f32, color: Color) -> (Text, TextFont, TextColor) {
    (
        Text::new(s),
        TextFont::from_font_size(size),
        TextColor(color),
    )
}

fn spawn_hud(commands: &mut Commands) {
    let panel_bg = BackgroundColor(Color::srgba(0.014, 0.024, 0.050, 0.80));
    let glass_border = BorderColor::all(Color::srgba(0.32, 0.46, 0.64, 0.42));

    // Sleek AAA Esports Top Broadcast Scoreboard: clock + 5 Uplink pips + Army Tug-of-War Bar!
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            top: px(10),
            left: percent(50),
            margin: UiRect::left(px(-260)),
            width: px(520),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: px(5),
            padding: UiRect::axes(px(12), px(7)),
            border: UiRect::all(px(1)),
            ..default()
        },
        panel_bg,
        glass_border,
        children![
            (HudTop, text("", 16.5, Color::srgb(0.90, 0.94, 1.0))),
            // Row of 5 glowing Uplink control pips + Army Metal Value Tug-of-War Bar
            (
                Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    column_gap: px(10),
                    ..default()
                },
                children![
                    (
                        Node {
                            flex_direction: FlexDirection::Row,
                            column_gap: px(5),
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        children![
                            (
                                UplinkPip(0),
                                Node { width: px(12), height: px(12), border: UiRect::all(px(1)), ..default() },
                                BackgroundColor(Color::srgba(0.45, 0.55, 0.68, 0.55)),
                                BorderColor::all(Color::srgba(0.8, 0.9, 1.0, 0.45)),
                            ),
                            (
                                UplinkPip(1),
                                Node { width: px(12), height: px(12), border: UiRect::all(px(1)), ..default() },
                                BackgroundColor(Color::srgba(0.45, 0.55, 0.68, 0.55)),
                                BorderColor::all(Color::srgba(0.8, 0.9, 1.0, 0.45)),
                            ),
                            (
                                UplinkPip(2),
                                Node { width: px(12), height: px(12), border: UiRect::all(px(1)), ..default() },
                                BackgroundColor(Color::srgba(0.45, 0.55, 0.68, 0.55)),
                                BorderColor::all(Color::srgba(0.8, 0.9, 1.0, 0.45)),
                            ),
                            (
                                UplinkPip(3),
                                Node { width: px(12), height: px(12), border: UiRect::all(px(1)), ..default() },
                                BackgroundColor(Color::srgba(0.45, 0.55, 0.68, 0.55)),
                                BorderColor::all(Color::srgba(0.8, 0.9, 1.0, 0.45)),
                            ),
                            (
                                UplinkPip(4),
                                Node { width: px(12), height: px(12), border: UiRect::all(px(1)), ..default() },
                                BackgroundColor(Color::srgba(0.45, 0.55, 0.68, 0.55)),
                                BorderColor::all(Color::srgba(0.8, 0.9, 1.0, 0.45)),
                            ),
                        ]
                    ),
                    // Live Army Metal Value Tug-of-War Bar (Cyan fill vs Amber track)
                    (
                        Node {
                            flex_grow: 1.0,
                            height: px(8),
                            border: UiRect::all(px(1)),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(1.0, 0.62, 0.12, 0.85)),
                        BorderColor::all(Color::srgba(0.8, 0.9, 1.0, 0.28)),
                        children![(
                            TugBarCyan,
                            Node {
                                width: percent(50.0),
                                height: percent(100.0),
                                ..default()
                            },
                            BackgroundColor(TEAM[0]),
                        )],
                    ),
                ]
            )
        ],
    ));

    // Live Milestone Callout Toast Banner (Barrier Drop, T2 Online, Uplink Flip, Commander Critical!)
    commands.spawn((
        HudToastBox,
        Node {
            position_type: PositionType::Absolute,
            top: px(72),
            left: percent(50),
            margin: UiRect::left(px(-220)),
            width: px(440),
            justify_content: JustifyContent::Center,
            padding: UiRect::axes(px(12), px(5)),
            border: UiRect::all(px(1)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.02, 0.04, 0.08, 0.86)),
        BorderColor::all(Color::srgba(0.4, 0.85, 1.0, 0.75)),
        Visibility::Hidden,
        children![(HudToastText, text("", 15.0, Color::WHITE))],
    ));

    commands.spawn((
        CatchUpBtn,
        Node {
            position_type: PositionType::Absolute,
            top: px(72),
            left: percent(50),
            margin: UiRect::left(px(-145)),
            width: px(290),
            justify_content: JustifyContent::Center,
            padding: UiRect::axes(px(10), px(4)),
            border: UiRect::all(px(1)),
            ..default()
        },
        panel_bg,
        BorderColor::all(Color::srgba(0.4, 0.5, 0.65, 0.5)),
        Visibility::Hidden,
        children![(CatchUpLabel, text("", 13.0, Color::srgb(0.8, 0.9, 1.0)))],
    ));
    for (p, &team) in TEAM.iter().enumerate() {
        let side = if p == 0 {
            Node {
                left: px(12),
                border: UiRect {
                    left: px(4),
                    top: px(1),
                    right: px(1),
                    bottom: px(1),
                },
                ..default()
            }
        } else {
            Node {
                right: px(12),
                border: UiRect {
                    right: px(4),
                    top: px(1),
                    left: px(1),
                    bottom: px(1),
                },
                ..default()
            }
        };
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                top: px(10),
                width: px(415),
                padding: UiRect::all(px(10)),
                ..side
            },
            panel_bg,
            BorderColor::all(team.with_alpha(0.85)),
            children![(HudPlayer(p), text("", 14.5, Color::srgb(0.88, 0.93, 1.0)))],
        ));
    }
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            top: percent(36),
            width: percent(100),
            justify_content: JustifyContent::Center,
            ..default()
        },
        children![(HudBanner, text("", 44.0, Color::WHITE))],
    ));
    commands.spawn((
        HudHelp,
        Node { position_type: PositionType::Absolute, bottom: px(46), left: px(12), padding: UiRect::all(px(8)), ..default() },
        panel_bg,
        children![(text(
            "Space pause   +/- speed   C live catch-up   Left/Right seek 10 s   Home/End   WASD pan   Q/E rotate\n\
             scroll zoom   right-drag orbit   F auto-director   V fog of war   G grid   M mute   [/] vol   click inspect   T follow   H hide help",
            14.0,
            Color::srgb(0.7, 0.78, 0.9),
        ))],
    ));
    // Multi-Panel Picture-in-Picture (`CAM 2`) header & tactical border frame.
    commands.spawn((
        PipFrame,
        Visibility::Hidden,
        Node {
            position_type: PositionType::Absolute,
            top: percent(13.0),
            right: percent(1.0),
            width: percent(25.0),
            height: px(22),
            padding: UiRect::axes(px(8), px(3)),
            border: UiRect::all(px(1)),
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(Color::srgba(0.04, 0.07, 0.12, 0.88)),
        BorderColor::all(Color::srgba(0.25, 0.88, 1.0, 0.85)),
        children![(PipLabel, text("CAM 2 | LIVE", 12.0, Color::srgb(0.45, 0.94, 1.0)))],
    ));
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            bottom: px(20),
            left: px(12),
            right: px(12),
            height: px(8),
            ..default()
        },
        BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.12)),
        children![(
            TimelineFill,
            Node {
                width: percent(0),
                height: percent(100),
                ..default()
            },
            BackgroundColor(Color::srgb(0.6, 0.85, 1.0))
        )],
    ));
}

// ---------------------------------------------------------------- entities

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Commander,
    Factory,
    Defense,
    Structure,
    Air,
    Naval,
    Builder,
    Land,
}

/// A texture that repeats across UVs past 0..1.
fn tiled(assets: &AssetServer, path: &str, srgb: bool) -> Handle<Image> {
    assets
        .load_builder()
        .with_settings(move |s: &mut ImageLoaderSettings| {
            s.is_srgb = srgb;
            s.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::Repeat,
                address_mode_v: ImageAddressMode::Repeat,
                ..ImageSamplerDescriptor::linear()
            });
        })
        .load(path.to_string())
}

fn kind_of(d: &UnitDef) -> Kind {
    if d.is_commander {
        Kind::Commander
    } else if d.is_structure && d.is_factory {
        Kind::Factory
    } else if d.is_structure && !d.weapons.is_empty() {
        Kind::Defense
    } else if d.is_structure {
        Kind::Structure
    } else if d.is_air {
        Kind::Air
    } else if d.is_naval {
        Kind::Naval
    } else if d.build_power > vp_sim::Fixed::ZERO {
        Kind::Builder
    } else {
        Kind::Land
    }
}

/// A visual's size in world units: the diameter of the body the simulation
/// collides with, so procedural shapes touch exactly when units do.
fn size_of(d: &UnitDef) -> f32 {
    2.0 * d.footprint.to_f64() as f32
}

/// The part of a visual that grows while under construction.
#[derive(Component)]
struct BuildScale;

struct Tracked {
    entity: Entity,
    owner: usize,
    kind: Kind,
    size: f32,
    from: Vec3,
    to: Vec3,
    /// Height above the planet radius at `from` and `to`: flying height, the
    /// water surface for ships and floating structures, or the lake bed.
    lift_from: f32,
    lift_to: f32,
    /// Direction of travel along the surface.
    facing: Vec3,
    seen_tick: u32,
    building: bool,
}

#[derive(Resource, Default)]
struct Tracking(HashMap<u32, Tracked>);

/// Loaded model scenes plus their clips, once per model.
#[derive(Resource, Default)]
struct ModelCache {
    entries: HashMap<String, ModelEntry>,
}

#[derive(Clone)]
struct ModelEntry {
    scene: Handle<WorldAsset>,
    clips: Option<skin::Clips>,
}

impl ModelCache {
    fn get(
        &mut self,
        assets: &AssetServer,
        graphs: &mut Assets<AnimationGraph>,
        path: &str,
    ) -> ModelEntry {
        if let Some(e) = self.entries.get(path) {
            return e.clone();
        }
        let entry = ModelEntry {
            scene: assets.load(GltfAssetLabel::Scene(0).from_asset(path.to_string())),
            clips: skin::Clips::load(path, assets, graphs),
        };
        self.entries.insert(path.to_string(), entry.clone());
        entry
    }
}

#[derive(Component)]
struct Explosion {
    age: f32,
    life: f32,
    size: f32,
}

/// Flying height above the ground at `pos`: aircraft cruise at 22 and climb
/// over rock massifs; everything else stands on the ground.
fn hover(kind: Kind, pos: Vec3) -> f32 {
    if kind == Kind::Air {
        22.0 + terrain::flight_floor(pos)
    } else {
        0.0
    }
}

/// Height above the planet radius for a `def` at `pos`: aircraft fly; ships
/// and structures over water float on the drawn water surface; anything else
/// in a lake walks its bed.
fn lift_of(def: &UnitDef, kind: Kind, lakes: &planet::Lakes, pos: Vec3) -> f32 {
    if def.is_orbital && (!def.is_structure || def.types.iter().any(|t| t == "UNITTYPE_FabOrbBuild"))
    {
        return 68.0;
    }
    if kind == Kind::Air {
        return hover(kind, pos);
    }
    let bed = lakes.bed(pos);
    if def.medium == Medium::Water || (def.is_structure && bed > 0.0) {
        -planet::WATER_DROP
    } else {
        -bed
    }
}

/// Where a tracked visual stands this frame: interpolated between ticks over
/// the surface, then lifted to its flying height or lowered to the water.
fn place(t: &Tracked, frac: f32) -> Vec3 {
    let lift = t.lift_from + (t.lift_to - t.lift_from) * frac;
    on_surface(t.from.lerp(t.to, frac), lift)
}

fn spawn_visual(
    commands: &mut Commands,
    kit: &Kit,
    def: &UnitDef,
    kind: Kind,
    owner: usize,
    size: f32,
    pos: Vec3,
    building: bool,
    assets: &AssetServer,
    cache: &mut ModelCache,
    graphs: &mut Assets<AnimationGraph>,
) -> Entity {
    let s = size;
    let hull = if building {
        kit.ghost[owner].clone()
    } else {
        kit.hull[owner].clone()
    };
    let accent = kit.accent[owner].clone();
    let part = |mesh: &Handle<Mesh>, mat: &Handle<StandardMaterial>, t: Transform| {
        (Mesh3d(mesh.clone()), MeshMaterial3d(mat.clone()), t)
    };
    let root;
    // Real in-game model when the asset library has one: the scene root is the
    // entity we move, exactly as the playable client does it.
    if let Some(model) = &def.model {
        let entry = cache.get(assets, graphs, &format!("generated/{model}"));
        // The shipped meshes are true to scale and the simulation keeps their
        // bodies apart at that scale, so drawing them any larger makes units
        // that are not touching look as if they overlap.
        let model_scale = 1.0;
        let p = on_surface(pos, hover(kind, pos));
        root = commands
            .spawn((
                WorldAssetRoot(entry.scene),
                Transform::from_translation(p)
                    .with_rotation(stand(pos, Vec3::ZERO))
                    .with_scale(Vec3::splat(model_scale)),
                Visibility::default(),
                skin::ModelLook {
                    model: format!("generated/{model}"),
                    team: owner,
                    clips: entry.clips,
                },
            ))
            .id();
        if building {
            commands.entity(root).insert(skin::UnderConstruction {
                progress: 0.08,
                base_r: p.y,
                height: (size * 0.85).max(5.0),
                material: None,
            });
        }
        return root;
    }

    root = commands
        .spawn((
            Transform::from_translation(on_surface(pos, hover(kind, pos)))
                .with_rotation(stand(pos, Vec3::ZERO)),
            Visibility::default(),
        ))
        .id();
    let mut parts = vec![];
    match kind {
        Kind::Commander => {
            parts.push(part(
                &kit.capsule,
                &hull,
                Transform::from_xyz(0.0, s * 0.55, 0.0).with_scale(Vec3::new(
                    s * 0.7,
                    s * 0.5,
                    s * 0.7,
                )),
            ));
            parts.push(part(
                &kit.torus,
                &accent,
                Transform::from_xyz(0.0, s * 0.45, 0.0).with_scale(Vec3::splat(s * 0.95)),
            ));
            parts.push(part(
                &kit.sphere,
                &accent,
                Transform::from_xyz(0.0, s * 1.1, 0.0).with_scale(Vec3::splat(s * 0.22)),
            ));
        }
        Kind::Factory => {
            parts.push(part(
                &kit.cube,
                &hull,
                Transform::from_xyz(0.0, s * 0.22, 0.0).with_scale(Vec3::new(s, s * 0.44, s)),
            ));
            parts.push(part(
                &kit.cube,
                &accent,
                Transform::from_xyz(0.0, s * 0.45, 0.0).with_scale(Vec3::new(
                    s * 0.8,
                    s * 0.04,
                    s * 0.12,
                )),
            ));
            parts.push(part(
                &kit.cube,
                &accent,
                Transform::from_xyz(0.0, s * 0.45, 0.0).with_scale(Vec3::new(
                    s * 0.12,
                    s * 0.04,
                    s * 0.8,
                )),
            ));
        }
        Kind::Defense => {
            parts.push(part(
                &kit.cylinder,
                &hull,
                Transform::from_xyz(0.0, s * 0.3, 0.0).with_scale(Vec3::new(
                    s * 0.8,
                    s * 0.6,
                    s * 0.8,
                )),
            ));
            parts.push(part(
                &kit.sphere,
                &accent,
                Transform::from_xyz(0.0, s * 0.7, 0.0).with_scale(Vec3::splat(s * 0.35)),
            ));
            parts.push(part(
                &kit.cube,
                &hull,
                Transform::from_xyz(0.0, s * 0.72, s * 0.3).with_scale(Vec3::new(
                    s * 0.1,
                    s * 0.1,
                    s * 0.6,
                )),
            ));
        }
        Kind::Structure => {
            parts.push(part(
                &kit.cylinder,
                &hull,
                Transform::from_xyz(0.0, s * 0.25, 0.0).with_scale(Vec3::new(s, s * 0.5, s)),
            ));
            parts.push(part(
                &kit.cylinder,
                &accent,
                Transform::from_xyz(0.0, s * 0.52, 0.0).with_scale(Vec3::new(
                    s * 0.45,
                    s * 0.06,
                    s * 0.45,
                )),
            ));
        }
        Kind::Air => {
            parts.push(part(
                &kit.cone,
                &hull,
                Transform::from_rotation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2))
                    .with_scale(Vec3::new(s * 0.7, s * 1.4, s * 0.25)),
            ));
            parts.push(part(
                &kit.sphere,
                &accent,
                Transform::from_xyz(0.0, 0.0, -s * 0.55).with_scale(Vec3::splat(s * 0.22)),
            ));
        }
        Kind::Naval => {
            parts.push(part(
                &kit.cube,
                &hull,
                Transform::from_xyz(0.0, s * 0.15, 0.0).with_scale(Vec3::new(
                    s * 0.5,
                    s * 0.3,
                    s * 1.3,
                )),
            ));
            parts.push(part(
                &kit.cube,
                &accent,
                Transform::from_xyz(0.0, s * 0.34, -s * 0.1).with_scale(Vec3::new(
                    s * 0.2,
                    s * 0.08,
                    s * 0.4,
                )),
            ));
        }
        Kind::Builder => {
            parts.push(part(
                &kit.cube,
                &hull,
                Transform::from_xyz(0.0, s * 0.25, 0.0).with_scale(Vec3::new(
                    s * 0.75,
                    s * 0.5,
                    s * 0.9,
                )),
            ));
            parts.push(part(
                &kit.torus,
                &accent,
                Transform::from_xyz(0.0, s * 0.55, 0.0).with_scale(Vec3::splat(s * 0.55)),
            ));
        }
        Kind::Land => {
            parts.push(part(
                &kit.cube,
                &hull,
                Transform::from_xyz(0.0, s * 0.22, 0.0).with_scale(Vec3::new(s * 0.7, s * 0.44, s)),
            ));
            parts.push(part(
                &kit.sphere,
                &accent,
                Transform::from_xyz(0.0, s * 0.5, s * 0.15).with_scale(Vec3::splat(s * 0.3)),
            ));
            parts.push(part(
                &kit.cube,
                &hull,
                Transform::from_xyz(0.0, s * 0.5, s * 0.5).with_scale(Vec3::new(
                    s * 0.08,
                    s * 0.08,
                    s * 0.6,
                )),
            ));
        }
    }
    let scaler = commands
        .spawn((BuildScale, Transform::default(), Visibility::default()))
        .id();
    for p in parts {
        let child = commands.spawn(p).id();
        commands.entity(scaler).add_child(child);
    }
    commands.entity(root).add_child(scaler);
    root
}

#[derive(bevy::ecs::system::SystemParam)]
struct SyncEnv<'w> {
    time: Res<'w, Time>,
    rate: Res<'w, skin::AnimationRate>,
    pb: Res<'w, Playback>,
    kit: Res<'w, Kit>,
    assets: Res<'w, AssetServer>,
    lakes: Res<'w, planet::Lakes>,
    fog: Res<'w, fog::Fog>,
}

fn sync_entities(
    mut commands: Commands,
    env: SyncEnv,
    mut cache: ResMut<ModelCache>,
    mut graphs: ResMut<Assets<AnimationGraph>>,
    mut tracking: ResMut<Tracking>,
    mut effects: ResMut<fx::Effects>,
    mut death_vis: ResMut<details::DeathVisuals>,
    mut roots: Query<
        (&mut Transform, &Children, Option<&mut skin::UnderConstruction>),
        Without<BuildScale>,
    >,
    mut scalers: Query<&mut Transform, With<BuildScale>>,
    mut meshes_q: Query<&mut MeshMaterial3d<StandardMaterial>>,
    children_q: Query<&Children>,
) {
    let world = &env.pb.replayer.world;
    let tick = world.tick;
    let frac = env.pb.acc.clamp(0.0, 1.0);
    let dt = (env.time.delta_secs() * env.rate.0).clamp(0.0, 0.05);
    let mut alive: HashMap<u32, ()> = HashMap::with_capacity(world.entities.len());

    // Pre-collect static positions for stationary builders to turn toward
    let build_dirs: HashMap<u32, Vec3> = world
        .entities
        .iter()
        .filter_map(|e| {
            let def = &world.roster.units[e.def];
            if def.is_structure {
                return None;
            }
            if let vp_sim::sim::Order::Build(bid) = e.order
                && let Some(b) = world.entity(bid)
                && b.under_construction
                && world.in_build_range(e, b)
            {
                return Some((e.id, to_bevy(b.pos) - to_bevy(e.pos)));
            }
            None
        })
        .collect();

    let sys = world.system_mode;
    for e in &world.entities {
        alive.insert(e.id, ());
        let def = &world.roster.units[e.def];
        let pos = entity_bevy_pos(e.body, e.pos, sys);
        let owner = e.owner.0 as usize;
        let lift = if sys {
            if def.is_orbital && (!def.is_structure || def.types.iter().any(|t| t == "UNITTYPE_FabOrbBuild")) {
                68.0
            } else if kind_of(def) == Kind::Air {
                26.0
            } else {
                0.0
            }
        } else {
            lift_of(def, kind_of(def), &env.lakes, pos)
        };
        let entry = tracking.0.entry(e.id).or_insert_with(|| {
            let kind = kind_of(def);
            let size = size_of(def);
            let entity = spawn_visual(
                &mut commands,
                &env.kit,
                def,
                kind,
                owner,
                size,
                pos,
                e.under_construction,
                &env.assets,
                &mut cache,
                &mut graphs,
            );
            Tracked {
                entity,
                owner,
                kind,
                size,
                from: pos,
                to: pos,
                lift_from: lift,
                lift_to: lift,
                // Orient bases toward the opposing front; units & Commanders in 3/4 hero profile!
                facing: if def.is_structure {
                    if owner == 0 { Vec3::X } else { Vec3::NEG_X }
                } else if owner == 0 {
                    Vec3::new(0.86, 0.0, 0.50).normalize()
                } else {
                    Vec3::new(-0.86, 0.0, 0.50).normalize()
                },
                seen_tick: tick,
                building: e.under_construction,
            }
        });
        if entry.seen_tick != tick {
            entry.from = entry.to;
            entry.to = pos;
            entry.lift_from = entry.lift_to;
            entry.lift_to = lift;
            entry.seen_tick = tick;
        }
        let d = entry.to - entry.from;
        let desired_dir = if d.length_squared() > 1e-4 {
            Some(d.normalize())
        } else {
            build_dirs
                .get(&e.id)
                .and_then(|v| v.try_normalize())
        };
        if let Some(goal) = desired_dir {
            let cur = entry.facing.try_normalize().unwrap_or(goal);
            let turn = if dt > 0.0 {
                (dt * 9.0).min(1.0)
            } else {
                1.0
            };
            entry.facing = cur.lerp(goal, turn).try_normalize().unwrap_or(goal);
        }
        // A finished build swaps the ghost/hologram hull for the solid one.
        if entry.building && !e.under_construction {
            entry.building = false;
            commands
                .entity(entry.entity)
                .remove::<skin::UnderConstruction>();
            set_hull(
                entry.entity,
                &env.kit.hull[owner],
                &env.kit.ghost[owner],
                &children_q,
                &mut meshes_q,
            );
        }
        let p = place(entry, frac);
        if let Ok((mut t, children, uc)) = roots.get_mut(entry.entity) {
            t.translation = p;
            t.rotation = stand(p, entry.facing);
            let grow = if e.under_construction {
                (e.build_progress.to_f64() as f32).clamp(0.08, 1.0)
            } else {
                1.0
            };
            if let Some(mut uc) = uc {
                uc.progress = grow;
                uc.base_r = p.y;
            }
            for c in children.iter() {
                if let Ok(mut st) = scalers.get_mut(c) {
                    st.scale = Vec3::new(1.0, grow, 1.0);
                }
            }
        }
    }

    // Anything gone since last frame was destroyed: replace it with an explosion.
    let gone: Vec<u32> = tracking
        .0
        .keys()
        .filter(|id| !alive.contains_key(id))
        .copied()
        .collect();
    for id in gone {
        let t = tracking.0.remove(&id).unwrap();
        // an enemy dying out of the viewing seat's sight goes unseen
        if env.fog.hidden.contains(&id) {
            commands.entity(t.entity).despawn();
            continue;
        }
        anim::fall(&mut commands, t.entity, tick, t.size);
        let death_pos = on_surface(t.to, t.lift_to + 0.5);
        // Feed every kill directly into the auto-director's combat heatmap.
        let kill_w = match t.kind {
            Kind::Commander => 45.0,
            Kind::Factory => 14.0,
            Kind::Defense => 9.0,
            Kind::Structure => 6.5,
            _ => 4.5,
        };
        death_vis.recent_deaths.push((death_pos, kill_w));
        // Stamp a battle scorch crater on the ground and expand a shockwave
        // dome for destroyed structures & commanders.
        if t.kind == Kind::Commander {
            death_vis.scorches.push((death_pos, 32.0, true));
            death_vis
                .shockwaves
                .push((death_pos, 130.0, LinearRgba::rgb(0.75, 0.9, 1.0)));
        } else if matches!(t.kind, Kind::Factory | Kind::Defense | Kind::Structure) {
            death_vis
                .scorches
                .push((death_pos, (t.size * 0.65).clamp(6.0, 20.0), false));
            death_vis.shockwaves.push((
                death_pos,
                (t.size * 1.4).clamp(16.0, 42.0),
                LinearRgba::rgb(1.0, 0.55, 0.18),
            ));
        } else if t.kind != Kind::Air && t.kind != Kind::Naval {
            death_vis
                .scorches
                .push((death_pos, (t.size * 0.55).clamp(3.0, 8.0), false));
        }
        // the shipped death effect, where there is one, replaces the fallback
        if effects.explodes(id) {
            continue;
        }
        effects.death_fallback(
            death_pos,
            matches!(t.kind, Kind::Factory | Kind::Defense | Kind::Structure),
            t.kind == Kind::Commander,
            t.owner,
        );
    }
}

fn set_hull(
    root: Entity,
    hull: &Handle<StandardMaterial>,
    ghost: &Handle<StandardMaterial>,
    children_q: &Query<&Children>,
    mats: &mut Query<&mut MeshMaterial3d<StandardMaterial>>,
) {
    for d in children_q.iter_descendants(root) {
        if let Ok(mut m) = mats.get_mut(d)
            && m.0 == *ghost
        {
            m.0 = hull.clone();
        }
    }
}

/// Hand the shots stepped this frame to the weapon-fire visuals, with where
/// each end is drawn, and note every visual's centre for homing missiles.
fn collect_shots(
    mut pb: ResMut<Playback>,
    tracking: Res<Tracking>,
    mut fired: ResMut<fire::Fired>,
    mut targets: ResMut<fire::TargetPositions>,
    fog: Res<fog::Fog>,
) {
    let frac = pb.acc.clamp(0.0, 1.0);
    let centre = |t: &Tracked| {
        let p = place(t, frac);
        p + Vec3::Y * t.size * 0.4
    };
    targets.0.clear();
    targets
        .0
        .extend(tracking.0.iter().map(|(&id, t)| (id, centre(t))));
    let shots = std::mem::take(&mut pb.shots);
    if shots.is_empty() {
        return;
    }
    let world = &pb.replayer.world;
    let defs: HashMap<u32, usize> = world.entities.iter().map(|e| (e.id, e.def)).collect();
    for shot in shots {
        // a shot from an enemy the viewing seat cannot see is not drawn
        if fog.hidden.contains(&shot.attacker) {
            continue;
        }
        let (Some(a), Some(b), Some(&def)) = (
            tracking.0.get(&shot.attacker),
            tracking.0.get(&shot.target),
            defs.get(&shot.attacker),
        ) else {
            continue;
        };
        fired.0.push(fire::Fire {
            shot,
            def: world.roster.units[def].id.clone(),
            team: a.owner,
            root: Some(a.entity),
            from: place(a, frac),
            size: a.size,
            to: place(b, frac),
            target_size: b.size,
        });
    }
}

fn explosions(
    mut commands: Commands,
    time: Res<Time>,
    mut q: Query<(Entity, &mut Explosion, &mut Transform)>,
) {
    for (e, mut x, mut t) in &mut q {
        x.age += time.delta_secs();
        let k = x.age / x.life;
        if k >= 1.0 {
            commands.entity(e).despawn();
            continue;
        }
        // Fast swell, then collapse: a flash rather than a lingering ball.
        let s = x.size * (k * 4.0).min(1.0) * (1.0 - k).powf(0.7);
        t.scale = Vec3::splat(s.max(0.01));
    }
}

/// Health bars, the latitude/longitude grid (G toggles it; in the cyan
/// seat's frame, the frame its agent reads) and the start pads.
fn overlays(
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    rig: Res<CameraRig>,
    fog: Res<fog::Fog>,
    keys: Res<ButtonInput<KeyCode>>,
    bound: Res<CameraKeys>,
    mut show_grid: Local<bool>,
    mut gizmos: Gizmos,
) {
    let world = &pb.replayer.world;
    let frac = pb.acc.clamp(0.0, 1.0);
    let pos_of = |id: u32| tracking.0.get(&id).map(|t| (place(t, frac), t));

    if bound.grid.is_some_and(|k| keys.just_pressed(k)) {
        *show_grid = !*show_grid;
    }
    let grid = Color::srgba(0.4, 0.7, 1.0, 0.12);
    if *show_grid {
        let step = 100.0;
        let mut x = -HALF_X;
        while x <= HALF_X {
            gizmos.line(
                Vec3::new(x, 12.0, -HALF_Z),
                Vec3::new(x, 12.0, HALF_Z),
                grid,
            );
            x += step;
        }
        let mut z = -HALF_Z;
        while z <= HALF_Z {
            gizmos.line(
                Vec3::new(-HALF_X, 12.0, z),
                Vec3::new(HALF_X, 12.0, z),
                grid,
            );
            z += step;
        }
    }

    for e in world
        .entities
        .iter()
        .filter(|e| !fog.hidden.contains(&e.id))
    {
        let Some((p, t)) = pos_of(e.id) else { continue };
        let up = Vec3::Y;
        // Health bar for damaged units, sized to the unit and facing the camera.
        let hp = (e.hp.to_f64() / e.max_hp.to_f64().max(1e-6)) as f32;
        if hp < 0.999 && !e.under_construction {
            let right = rig.right;
            let top = p + up * (t.size * 1.25 + 2.0);
            let half = t.size * 0.6;
            let a = top - right * half;
            gizmos.line(a, top + right * half, Color::srgba(0.0, 0.0, 0.0, 0.6));
            let col = Color::srgb(1.0 - hp, 0.2 + 0.8 * hp, 0.25);
            gizmos.line(a, a + right * (2.0 * half * hp), col);
        }
    }

    // Start pads.
    for (i, s) in world.map.starts.iter().enumerate().take(2) {
        let body = if world.system_mode { i as u8 } else { 0 };
        let c = planet::entity_bevy_pos(body, *s, world.system_mode);
        let iso = Isometry3d::new(
            if world.system_mode {
                Vec3::new(c.x, 0.45, c.z)
            } else {
                on_surface(c, 0.35)
            },
            Quat::from_rotation_arc(Vec3::Z, Vec3::Y),
        );
        gizmos
            .circle(iso, 32.0, TEAM[i].with_alpha(0.35))
            .resolution(64);
    }

    // Contested Uplink control nodes: outer capture ring and inner progress ring.
    for u in &world.uplinks {
        let c = planet::entity_bevy_pos(u.body, u.pos, world.system_mode);
        let base = if world.system_mode {
            Vec3::new(c.x, 0.55, c.z)
        } else {
            on_surface(c, 0.45)
        };
        let col = match u.owner {
            Some(o) => TEAM[o.0 as usize % 2],
            None => Color::srgb(0.85, 0.9, 1.0),
        };
        let iso = Isometry3d::new(base, Quat::from_rotation_arc(Vec3::Z, Vec3::Y));
        let cap_r = vp_sim::UPLINK_RADIUS as f32;
        gizmos
            .circle(iso, cap_r, col.with_alpha(0.55))
            .resolution(64);
        // Ground capture progress ring (the 3D metallic spire & rotating crown
        // halo are rendered by `details::sync_uplinks`).
        let frac = (u.control.to_f64().abs() as f32 / 100.0).clamp(0.0, 1.0);
        if frac > 0.02 {
            let prog_col = if u.control.raw() >= 0 {
                TEAM[0]
            } else {
                TEAM[1]
            };
            gizmos
                .circle(iso, cap_r * (0.15 + 0.85 * frac), prog_col.with_alpha(0.85))
                .resolution(48);
        }
    }
}

// ---------------------------------------------------------------- camera

/// The keys that steer the camera: WASD, Q/E and F to watch; play mode uses
/// the source game's (arrow keys, nothing else).
#[derive(Resource)]
pub struct CameraKeys {
    pub pan: [KeyCode; 4],
    pub turn: Option<[KeyCode; 2]>,
    pub director: Option<KeyCode>,
    pub grid: Option<KeyCode>,
}

impl Default for CameraKeys {
    fn default() -> CameraKeys {
        CameraKeys {
            pan: [KeyCode::KeyW, KeyCode::KeyS, KeyCode::KeyD, KeyCode::KeyA],
            turn: Some([KeyCode::KeyQ, KeyCode::KeyE]),
            director: Some(KeyCode::KeyF),
            grid: Some(KeyCode::KeyG),
        }
    }
}

/// Drive the secondary Multi-Panel Picture-in-Picture camera (`CAM 2`) whenever
/// the auto-director detects a second distinct active front or planet.
fn update_pip_camera(
    rig: Res<CameraRig>,
    dir_state: Res<director::DirectorState>,
    recorder: Option<Res<VideoRecorder>>,
    shot_plan: Option<Res<ShotPlan>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut pip_cam: Query<(&mut Camera, &mut Transform), With<PipCamera>>,
    mut pip_frame: Query<&mut Visibility, With<PipFrame>>,
    mut pip_label: Query<&mut Text, With<PipLabel>>,
) {
    let Ok((mut cam, mut tf)) = pip_cam.single_mut() else {
        return;
    };
    let active = rig.director
        && dir_state.second_front.is_some();
    cam.is_active = active;
    if let Ok(mut vis) = pip_frame.single_mut() {
        *vis = if active {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
    let Some(sf) = &dir_state.second_front else {
        return;
    };
    if !active {
        return;
    }
    if let Ok(mut lbl) = pip_label.single_mut() {
        **lbl = sf.label.clone();
    }
    let (tw, th) = if recorder.is_some() || shot_plan.is_some() {
        (1600u32, 900u32)
    } else if let Ok(w) = windows.single() {
        (w.physical_width().max(640), w.physical_height().max(360))
    } else {
        (1600, 900)
    };
    let pip_w = (tw * 25 / 100).max(200);
    let pip_h = (pip_w * 9 / 16).max(112);
    let pip_x = tw.saturating_sub(pip_w + tw / 100);
    let pip_y = (th * 155 / 1000).min(th.saturating_sub(pip_h + 8));
    cam.viewport = Some(bevy::camera::Viewport {
        physical_position: UVec2::new(pip_x, pip_y),
        physical_size: UVec2::new(pip_w, pip_h),
        ..default()
    });
    // Fixed north-up C&C isometric pitch matching Cam 1 for instant spatial readability.
    let pitch = 0.92f32;
    let offset = Vec3::new(0.0, pitch.sin() * sf.dist, pitch.cos() * sf.dist);
    tf.translation = sf.focus + offset;
    tf.look_at(sf.focus, Vec3::Y);
}

#[allow(clippy::too_many_arguments)]
fn camera_control(
    mut rig: ResMut<CameraRig>,
    mut dir_state: ResMut<director::DirectorState>,
    keys: Res<ButtonInput<KeyCode>>,
    bound: Res<CameraKeys>,
    mouse: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    mut wheel: MessageReader<MouseWheel>,
    primary: Query<Entity, With<bevy::window::PrimaryWindow>>,
    time: Res<Time>,
    recorder: Option<Res<VideoRecorder>>,
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    mut cam: Query<&mut Transform, With<MainCamera>>,
) {
    let dt = match &recorder {
        Some(r) => {
            if r.ready_to_step() {
                1.0 / r.fps as f32
            } else {
                0.0
            }
        }
        None => time.delta_secs(),
    };
    if bound.director.is_some_and(|k| keys.just_pressed(k)) {
        rig.director = !rig.director;
        if rig.director {
            dir_state.reset();
        }
    }
    let up = Vec3::Y;
    let forward = Vec3::new(rig.forward.x, 0.0, rig.forward.z).normalize_or(Vec3::NEG_Z);
    let right = forward.cross(up).normalize();
    let pan = rig.distance.min(1200.0) * 0.95 * dt;
    let mut mv = Vec3::ZERO;
    let [ahead, behind, right_key, left_key] = bound.pan;
    if keys.pressed(ahead) {
        mv += forward;
    }
    if keys.pressed(behind) {
        mv -= forward;
    }
    if keys.pressed(right_key) {
        mv += right;
    }
    if keys.pressed(left_key) {
        mv -= right;
    }
    let mut target = rig.focus;
    if mv != Vec3::ZERO {
        rig.director = false;
        target += mv.normalize() * pan;
    }
    let mut turn = 0.0;
    if bound.turn.is_some_and(|[k, _]| keys.pressed(k)) {
        turn += 1.4 * dt;
    }
    if bound.turn.is_some_and(|[_, k]| keys.pressed(k)) {
        turn -= 1.4 * dt;
    }
    if mouse.pressed(MouseButton::Right) {
        turn -= motion.delta.x * 0.005;
        rig.pitch = (rig.pitch + motion.delta.y * 0.004).clamp(0.35, 1.45);
    }
    if turn != 0.0 {
        rig.director = false;
        rig.forward = Quat::from_axis_angle(up, turn) * forward;
    }
    if mouse.pressed(MouseButton::Middle) {
        rig.director = false;
        let k = rig.distance.min(1200.0) * 0.0015;
        target += -right * motion.delta.x * k + forward * motion.delta.y * k;
    }
    let primary_win = primary.single().ok();
    let mut zoom_steps = 0.0f32;
    for ev in wheel.read() {
        if primary_win.is_none() || primary_win == Some(ev.window) {
            zoom_steps += match ev.unit {
                MouseScrollUnit::Line => ev.y,
                MouseScrollUnit::Pixel => ev.y / 24.0,
            };
        }
    }
    if zoom_steps != 0.0 {
        let factor = 0.88f32.powf(zoom_steps.clamp(-8.0, 8.0));
        rig.distance = (rig.distance * factor).clamp(45.0, 1550.0);
    }
    if rig.director {
        director::step(&mut rig, &mut dir_state, &pb, &tracking, dt);
    } else {
        target.x = target.x.clamp(-HALF_X, HALF_X);
        target.z = target.z.clamp(-HALF_Z, HALF_Z);
        rig.focus = on_surface(target, 0.0);
        rig.forward = Vec3::new(rig.forward.x, 0.0, rig.forward.z).normalize_or(Vec3::NEG_Z);
    }

    if let Ok(mut t) = cam.single_mut() {
        let fwd = Vec3::new(rig.forward.x, 0.0, rig.forward.z).normalize_or(Vec3::NEG_Z);
        let offset = (Vec3::Y * rig.pitch.sin() - fwd * rig.pitch.cos()) * rig.distance;
        let pos = rig.focus + offset;
        *t = Transform::from_translation(pos).looking_at(rig.focus, Vec3::Y);
        rig.right = t.right().as_vec3();
    }
}

// ---------------------------------------------------------------- HUD

fn seat_label(seat: &Seat) -> String {
    let l = &seat.label;
    if l.chars().count() > 34 {
        format!("{}…", l.chars().take(33).collect::<String>())
    } else {
        l.clone()
    }
}

/// 1234 -> "1234", 41234 -> "41.2k", 2_300_000 -> "2.30M".
fn compact(n: u64) -> String {
    match n {
        0..10_000 => n.to_string(),
        10_000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.2}M", n as f64 / 1e6),
    }
}

/// The seat's decision cost so far: latency, tokens, generation speed, command validity.
fn decision_stats(t: Option<&SeatTotals>) -> String {
    let Some(t) = t.filter(|t| t.decisions > 0) else {
        return "no decision stats in this replay".into();
    };
    let avg_s = t.total.ms as f64 / t.decisions as f64 / 1000.0;
    let ok = t.total.commands - t.total.rejected.min(t.total.commands);
    let mut out = format!(
        "decisions {:<4} avg {:.1} s  last {:.1} s\ncommands {} ok, {} rejected",
        t.decisions,
        avg_s,
        t.last.ms as f64 / 1000.0,
        ok,
        t.total.rejected
    );
    if t.total.prompt_tokens + t.total.completion_tokens > 0 {
        out += &format!(
            "\ntokens in {}  out {}\nlast window in {}  out {}\nper decision {}\ngen {:.0} tok/s  (last {:.0})",
            compact(t.total.prompt_tokens),
            compact(t.total.completion_tokens),
            compact(t.last.prompt_tokens),
            compact(t.last.completion_tokens),
            compact((t.total.prompt_tokens + t.total.completion_tokens) / t.decisions as u64),
            t.tokens_per_s(),
            t.last_tokens_per_s()
        );
    } else {
        out += "\ntokens: none reported";
    }
    out
}

fn wrap(s: &str, width: usize) -> String {
    let mut out = String::new();
    let mut line = 0;
    for w in s.split_whitespace() {
        if line + w.len() > width && line > 0 {
            out.push('\n');
            line = 0;
        } else if line > 0 {
            out.push(' ');
            line += 1;
        }
        out.push_str(w);
        line += w.len();
    }
    out
}

fn hud(
    pb: Res<Playback>,
    rig: Res<CameraRig>,
    fog: Res<fog::Fog>,
    audio: Res<audio::AudioState>,
    help: Res<HelpVisible>,
    hud_con: Option<Res<hud_consoles::HudConsoles>>,
    mut top: Query<
        &mut Text,
        (
            With<HudTop>,
            Without<HudPlayer>,
            Without<HudBanner>,
            Without<HudToastText>,
        ),
    >,
    mut players: Query<
        (&mut Text, &HudPlayer),
        (Without<HudTop>, Without<HudBanner>, Without<HudToastText>),
    >,
    mut banner: Query<
        &mut Text,
        (
            With<HudBanner>,
            Without<HudTop>,
            Without<HudPlayer>,
            Without<HudToastText>,
        ),
    >,
    mut help_q: Query<&mut Visibility, (With<HudHelp>, Without<HudToastBox>)>,
    mut fill: Query<&mut Node, (With<TimelineFill>, Without<TugBarCyan>)>,
) {
    let world = &pb.replayer.world;
    let secs = world.tick / TICKS_PER_SECOND;
    let total = pb.total_ticks() / TICKS_PER_SECOND;
    let state = if let Some(e) = &pb.error {
        format!("REPLAY ERROR: {e}")
    } else if pb.replayer.done() {
        "FINISHED".into()
    } else if pb.waiting() {
        format!("LIVE: w{}", pb.log.windows.len() + 1)
    } else if pb.paused {
        "PAUSED".into()
    } else {
        format!("{}x", pb.speed)
    };
    let u0 = world
        .uplinks
        .iter()
        .filter(|u| u.owner == Some(vp_sim::PlayerId(0)))
        .count();
    let u1 = world
        .uplinks
        .iter()
        .filter(|u| u.owner == Some(vp_sim::PlayerId(1)))
        .count();
    let phase = if world.in_grace() {
        let rem = world.grace_remaining_ticks() / TICKS_PER_SECOND;
        format!("  |  BUILD {:02}:{:02}", rem / 60, rem % 60)
    } else if world.domination_ticks[0] > 0 {
        format!(
            "  |  DOM CYAN {}/{}s",
            world.domination_ticks[0] / TICKS_PER_SECOND,
            vp_sim::DOMINATION_TICKS / TICKS_PER_SECOND
        )
    } else if world.domination_ticks[1] > 0 {
        format!(
            "  |  DOM AMBER {}/{}s",
            world.domination_ticks[1] / TICKS_PER_SECOND,
            vp_sim::DOMINATION_TICKS / TICKS_PER_SECOND
        )
    } else {
        String::new()
    };
    if let Ok(mut t) = top.single_mut() {
        t.0 = format!(
            "{:02}:{:02} / {:02}:{:02}  |  SEED {}  w{}  |  UPLINKS {u0}-{u1}{phase}  |  {}{}{}{}",
            secs / 60,
            secs % 60,
            total / 60,
            total % 60,
            pb.log.header.seed,
            pb.replayer.windows(),
            state,
            if rig.director { "  [CAM]" } else { "" },
            fog.label(),
            audio.label()
        );
    }
    let intents = pb.replayer.intents();
    let costs = pb.replayer.seat_totals();
    for (mut t, HudPlayer(p)) in &mut players {
        let p = *p;
        let ps = &world.players[p];
        let (mut units, mut structures) = (0, 0);
        for e in world.entities.iter().filter(|e| e.owner.0 as usize == p) {
            if world.roster.units[e.def].is_structure {
                structures += 1
            } else {
                units += 1
            }
        }
        let intent = intents
            .get(p)
            .copied()
            .flatten()
            .map(|s| format!("\n\n\"{}\"", wrap(s, 36)))
            .unwrap_or_default();
        let decisions = decision_stats(costs.get(p));
        t.0 = if hud_con.is_some() {
            // Compact aligned broadcast header when the bottom live LLM consoles are active.
            format!(
                "{}  {}\nmetal {:>6.0} (+{:.1} / -{:.1}/s)\nenergy {:>5} (+{:.0} / -{:.0}/s)\nunits {:>2}/{:<2} struct {:<3} built {:<3} lost {:<3} destr {:.0}",
                TEAM_NAME[p],
                seat_label(&pb.log.header.seats[p]),
                ps.metal.to_f64(),
                ps.metal_income.to_f64(),
                ps.metal_demand.to_f64(),
                compact(ps.energy.to_f64().max(0.0) as u64),
                ps.energy_income.to_f64(),
                ps.energy_demand.to_f64(),
                units,
                vp_sim::UNIT_CAP,
                structures,
                ps.units_built,
                ps.units_lost,
                ps.value_destroyed.to_f64(),
            )
        } else {
            format!(
                "{}  {}\nmetal {:>5.0} (+{:.1} / -{:.1}/s)\nenergy {:>4.0} (+{:.0} / -{:.0}/s)\nunits {:>2}/{:<2} struct {:<3} score {:.0}\nbuilt {:<4} lost {:<4} destr {:.0}\n\n{}{}",
                TEAM_NAME[p],
                seat_label(&pb.log.header.seats[p]),
                ps.metal.to_f64(),
                ps.metal_income.to_f64(),
                ps.metal_demand.to_f64(),
                ps.energy.to_f64(),
                ps.energy_income.to_f64(),
                ps.energy_demand.to_f64(),
                units,
                vp_sim::UNIT_CAP,
                structures,
                world.score(ps).to_f64(),
                ps.units_built,
                ps.units_lost,
                ps.value_destroyed.to_f64(),
                decisions,
                intent
            )
        };
    }
    if let Ok(mut b) = banner.single_mut() {
        let why = world
            .win_reason
            .map(|r| format!(" ({})", r.as_str().to_uppercase()))
            .unwrap_or_default();
        let p0 = &world.players[0];
        let p1 = &world.players[1];
        let summary = format!(
            "\n{} vs {}  |  DESTROYED {:.0} vs {:.0}  |  BUILT {} vs {}  |  PEAK M/s {:.0} vs {:.0}",
            seat_label(&pb.log.header.seats[0]),
            seat_label(&pb.log.header.seats[1]),
            p0.value_destroyed.to_f64(),
            p1.value_destroyed.to_f64(),
            p0.units_built,
            p1.units_built,
            p0.peak_metal_income.to_f64(),
            p1.peak_metal_income.to_f64(),
        );
        b.0 = match (&world.outcome, pb.replayer.done()) {
            (Some(Outcome::Win(p)), _) => format!(
                "{} ({}) WINS{why}{summary}",
                TEAM_NAME[p.0 as usize],
                seat_label(&pb.log.header.seats[p.0 as usize]),
            ),
            (Some(Outcome::Draw), _) => format!("DRAW{why}{summary}"),
            (None, true) => format!("RECORDING ENDS{summary}"),
            _ => String::new(),
        };
    }
    for mut v in &mut help_q {
        *v = if help.0 {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
    if let Ok(mut n) = fill.single_mut() {
        n.width = percent(100.0 * world.tick as f32 / pb.total_ticks() as f32);
    }
}

/// Update AAA broadcast Uplink pips, Army Value Tug-of-War Bar, and live Milestone Callout Toasts.
fn hud_broadcast(
    time: Res<Time>,
    pb: Res<Playback>,
    mut ms: Local<BroadcastMilestones>,
    mut tug_q: Query<&mut Node, With<TugBarCyan>>,
    mut pips_q: Query<(&UplinkPip, &mut BackgroundColor)>,
    mut toast_box: Query<(&mut Visibility, &mut BorderColor), With<HudToastBox>>,
    mut toast_txt: Query<(&mut Text, &mut TextColor), With<HudToastText>>,
) {
    let world = &pb.replayer.world;
    let dt = time.delta_secs().min(0.1);

    for (UplinkPip(i), mut bg) in &mut pips_q {
        bg.0 = match world.uplinks.get(*i).and_then(|u| u.owner) {
            Some(o) if o.0 == 0 => TEAM[0],
            Some(_) => TEAM[1],
            None => Color::srgba(0.45, 0.55, 0.68, 0.45),
        };
    }

    let mut army_val = [0.0f64; 2];
    for e in &world.entities {
        let def = &world.roster.units[e.def];
        if !def.is_structure && !def.is_commander && !e.under_construction {
            army_val[e.owner.0 as usize % 2] += def.cost.to_f64();
        }
    }
    let sum_army = (army_val[0] + army_val[1]).max(1.0);
    let cyan_pct = if army_val[0] + army_val[1] < 1.0 {
        50.0
    } else {
        (army_val[0] / sum_army * 100.0).clamp(4.0, 96.0) as f32
    };
    if let Ok(mut n) = tug_q.single_mut() {
        n.width = percent(cyan_pct);
    }

    if world.tick < ms.last_tick {
        *ms = BroadcastMilestones::default();
    }
    ms.last_tick = world.tick;
    if ms.uplink_owners.len() != world.uplinks.len() {
        ms.uplink_owners = world.uplinks.iter().map(|u| u.owner.map(|o| o.0)).collect();
    }
    if !world.in_grace()
        && !ms.barrier_announced
        && world.tick >= vp_sim::GRACE_TICKS
        && world.tick < vp_sim::GRACE_TICKS + 200
    {
        ms.barrier_announced = true;
        ms.push(
            "COMBAT PHASE: PEACE BARRIER DOWN".into(),
            Color::srgb(1.0, 0.88, 0.42),
        );
    }
    for (i, u) in world.uplinks.iter().enumerate() {
        let cur = u.owner.map(|o| o.0);
        if cur != ms.uplink_owners[i] {
            ms.uplink_owners[i] = cur;
            if let Some(o) = cur {
                let p = o as usize % 2;
                ms.push(format!("UPLINK #{i} CAPTURED BY {}", TEAM_NAME[p]), TEAM[p]);
            }
        }
    }
    for e in &world.entities {
        let d = &world.roster.units[e.def];
        let p = e.owner.0 as usize % 2;
        if d.is_factory && d.tier >= 2 && !e.under_construction && !ms.t2_announced[p] {
            ms.t2_announced[p] = true;
            ms.push(
                format!("{}: T2 ADVANCED FACTORY ONLINE", TEAM_NAME[p]),
                TEAM[p],
            );
        }
        if d.is_commander
            && e.hp < d.health * vp_sim::Fixed::from_f64(0.55)
            && world.tick.saturating_sub(ms.cmd_alert_tick[p]) > 360
        {
            ms.cmd_alert_tick[p] = world.tick;
            ms.push(
                format!("ALERT: {} COMMANDER UNDER HEAVY FIRE!", TEAM_NAME[p]),
                Color::srgb(1.0, 0.28, 0.24),
            );
        }
    }
    if ms.toast_ttl > 0.0 {
        ms.toast_ttl = (ms.toast_ttl - dt).max(0.0);
    }
    if let Ok((mut vis, mut border)) = toast_box.single_mut() {
        if ms.toast_ttl > 0.0 && !pb.replayer.done() && pb.live.is_none() {
            *vis = Visibility::Inherited;
            *border = BorderColor::all(ms.toast_color.with_alpha(0.85));
            if let Ok((mut txt, mut col)) = toast_txt.single_mut() {
                txt.0 = ms.toast_msg.clone();
                col.0 = ms.toast_color;
            }
        } else {
            *vis = Visibility::Hidden;
        }
    }
}

// ---------------------------------------------------------------- screenshot mode

#[derive(Resource)]
struct ShotPlan {
    path: String,
    frame: u32,
    taken_at: Option<u32>,
    /// The offscreen image the camera draws into (set by `offscreen`).
    target: Option<Handle<Image>>,
}

/// Screenshots render into an offscreen image, not the window: a window that
/// is hidden, minimised or on a locked screen is never drawn, so a capture of
/// it comes back black.
fn offscreen(
    mut commands: Commands,
    mut plan: ResMut<ShotPlan>,
    mut images: ResMut<Assets<Image>>,
    main_cams: Query<Entity, With<MainCamera>>,
    pip_cams: Query<Entity, With<PipCamera>>,
) {
    let mut image = Image::new_target_texture(
        1600,
        900,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        None,
    );
    image.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::COPY_SRC;
    let handle = images.add(image);
    for cam in &main_cams {
        commands.entity(cam).insert((
            bevy::camera::RenderTarget::Image(handle.clone().into()),
            IsDefaultUiCamera,
        ));
    }
    for cam in &pip_cams {
        commands
            .entity(cam)
            .insert(bevy::camera::RenderTarget::Image(handle.clone().into()));
    }
    plan.target = Some(handle);
}

fn screenshot(
    mut commands: Commands,
    mut plan: ResMut<ShotPlan>,
    mut exit: MessageWriter<AppExit>,
) {
    plan.frame += 1;
    // Give the renderer time to build pipelines and settle bloom before capturing.
    let at = std::env::var("VP_SHOT_FRAME")
        .ok()
        .and_then(|f| f.parse().ok())
        .unwrap_or(260);
    if plan.taken_at.is_none() && plan.frame >= at {
        commands
            .spawn(match &plan.target {
                Some(image) => Screenshot::image(image.clone()),
                None => Screenshot::primary_window(),
            })
            .observe(save_to_disk(plan.path.clone()));
        plan.taken_at = Some(plan.frame);
    }
    if plan.taken_at.is_some_and(|f| plan.frame >= f + 30) {
        exit.write(AppExit::Success);
    }
}

// ---------------------------------------------------------------- MP4 video capture

struct FfmpegPipe {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
}

#[derive(Resource)]
pub(crate) struct VideoRecorder {
    out_path: String,
    video_tmp_path: String,
    audio_tmp_path: String,
    pub(crate) fps: u32,
    max_frames: Option<u32>,
    warmup: u32,
    frames_sent: u32,
    done_hold_frames: u32,
    step_this_frame: bool,
    target: Option<Handle<Image>>,
    in_flight: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pipe: std::sync::Arc<std::sync::Mutex<Option<FfmpegPipe>>>,
    finishing: bool,
}

impl VideoRecorder {
    fn new(out_path: String, fps: u32, max_secs: Option<f32>) -> Self {
        let video_tmp_path = format!("{out_path}.video.tmp.mp4");
        let audio_tmp_path = format!("{out_path}.audio.tmp.wav");
        Self {
            out_path,
            video_tmp_path,
            audio_tmp_path,
            fps,
            max_frames: max_secs.map(|s| (s * fps as f32).round().max(1.0) as u32),
            warmup: 0,
            frames_sent: 0,
            done_hold_frames: 0,
            step_this_frame: false,
            target: None,
            in_flight: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            pipe: std::sync::Arc::new(std::sync::Mutex::new(None)),
            finishing: false,
        }
    }

    pub(crate) fn ready_to_step(&self) -> bool {
        self.step_this_frame
    }
}

/// Render MP4 frames into an offscreen 1600x900 RGBA texture so recording is
/// razor-sharp (crisp LLM terminal text + wide battlefield) and never turns
/// black if the macOS window is occluded, unfocused, or on another Space.
fn video_offscreen(
    mut commands: Commands,
    mut rec: ResMut<VideoRecorder>,
    mut images: ResMut<Assets<Image>>,
    main_cams: Query<Entity, With<MainCamera>>,
    pip_cams: Query<Entity, With<PipCamera>>,
) {
    let mut image = Image::new_target_texture(
        1600,
        900,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        None,
    );
    image.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::COPY_SRC;
    let handle = images.add(image);
    for cam in &main_cams {
        commands.entity(cam).insert((
            bevy::camera::RenderTarget::Image(handle.clone().into()),
            IsDefaultUiCamera,
        ));
    }
    for cam in &pip_cams {
        commands
            .entity(cam)
            .insert(bevy::camera::RenderTarget::Image(handle.clone().into()));
    }
    rec.target = Some(handle);
}

/// Decided once at the start of each frame (before `advance`) so simulation,
/// animations, director camera, offline SFX, and screenshot capture stay in exact 1:1 lockstep.
fn video_begin_frame(mut rec: ResMut<VideoRecorder>) {
    use std::sync::atomic::Ordering;
    if rec.finishing {
        rec.step_this_frame = false;
        return;
    }
    if rec.warmup < 24 {
        rec.warmup += 1;
        rec.step_this_frame = false;
        return;
    }
    rec.step_this_frame = !rec.in_flight.load(Ordering::Acquire);
}

pub(crate) fn record_video_frame(
    mut commands: Commands,
    pb: Res<Playback>,
    mut rec: ResMut<VideoRecorder>,
    offline_audio: Option<Res<audio::OfflineAudio>>,
    mut exit: MessageWriter<AppExit>,
) {
    use std::io::Write;
    use std::sync::atomic::Ordering;

    if rec.finishing {
        if !rec.in_flight.load(Ordering::Acquire) {
            if let Ok(mut guard) = rec.pipe.lock()
                && let Some(mut p) = guard.take()
            {
                drop(p.stdin.take());
                let vstatus = p.child.wait();
                let dur = rec.frames_sent as f32 / rec.fps as f32;
                if let Some(off) = offline_audio.as_deref() {
                    let wav_path = std::path::Path::new(&rec.audio_tmp_path);
                    match off.write_wav(wav_path, rec.frames_sent) {
                        Ok(events) => {
                            let mux = std::process::Command::new("ffmpeg")
                                .args([
                                    "-y",
                                    "-loglevel",
                                    "error",
                                    "-i",
                                    &rec.video_tmp_path,
                                    "-i",
                                    &rec.audio_tmp_path,
                                    "-c:v",
                                    "copy",
                                    "-c:a",
                                    "aac",
                                    "-b:a",
                                    "192k",
                                    "-ac",
                                    "2",
                                    "-ar",
                                    "48000",
                                    "-shortest",
                                    "-movflags",
                                    "+faststart",
                                    &rec.out_path,
                                ])
                                .status();
                            let _ = std::fs::remove_file(&rec.video_tmp_path);
                            let _ = std::fs::remove_file(&rec.audio_tmp_path);
                            eprintln!(
                                "video: wrote {} frames ({:.1}s @ {} fps) + {} local SFX events to {} (v={:?}, mux={:?})",
                                rec.frames_sent,
                                dur,
                                rec.fps,
                                events,
                                rec.out_path,
                                vstatus.map(|s| s.code()),
                                mux.map(|s| s.code()),
                            );
                        }
                        Err(e) => {
                            let _ = std::fs::rename(&rec.video_tmp_path, &rec.out_path);
                            eprintln!("video: wav export failed ({e}); saved video-only to {}", rec.out_path);
                        }
                    }
                } else {
                    let _ = std::fs::rename(&rec.video_tmp_path, &rec.out_path);
                    eprintln!(
                        "video: wrote {} frames ({:.1}s @ {} fps) to {} ({:?})",
                        rec.frames_sent,
                        dur,
                        rec.fps,
                        rec.out_path,
                        vstatus.map(|s| s.code())
                    );
                }
            }
            exit.write(AppExit::Success);
        }
        return;
    }

    if !rec.step_this_frame {
        return;
    }

    if pb.replayer.done() {
        rec.done_hold_frames += 1;
    }
    let hit_end = rec.done_hold_frames >= rec.fps * 4;
    let hit_max = rec.max_frames.is_some_and(|m| rec.frames_sent >= m);
    if hit_end || hit_max {
        rec.finishing = true;
        return;
    }

    rec.in_flight.store(true, Ordering::Release);
    rec.frames_sent += 1;
    if rec.frames_sent % (rec.fps * 5) == 0 {
        eprintln!(
            "video: captured {} frames ({:.1}s, game {:02}:{:02})",
            rec.frames_sent,
            rec.frames_sent as f32 / rec.fps as f32,
            (pb.replayer.world.tick / TICKS_PER_SECOND) / 60,
            (pb.replayer.world.tick / TICKS_PER_SECOND) % 60,
        );
    }

    let in_flight = rec.in_flight.clone();
    let pipe = rec.pipe.clone();
    let out_path = rec.video_tmp_path.clone();
    let fps = rec.fps;
    let shot = match &rec.target {
        Some(image) => Screenshot::image(image.clone()),
        None => Screenshot::primary_window(),
    };
    commands.spawn(shot).observe(
        move |ev: On<bevy::render::view::window::screenshot::ScreenshotCaptured>| {
            let img = &ev.image;
            let (w, h) = (img.width(), img.height());
            if let Some(data) = &img.data
                && let Ok(mut guard) = pipe.lock()
            {
                if guard.is_none() {
                    if let Some(dir) = std::path::Path::new(&out_path).parent()
                        && !dir.as_os_str().is_empty()
                    {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let pix_fmt = match img.texture_descriptor.format {
                        bevy::render::render_resource::TextureFormat::Bgra8Unorm
                        | bevy::render::render_resource::TextureFormat::Bgra8UnormSrgb => "bgra",
                        _ => "rgba",
                    };
                    let mut cmd = std::process::Command::new("ffmpeg");
                    cmd.args([
                        "-y",
                        "-loglevel",
                        "error",
                        "-f",
                        "rawvideo",
                        "-pix_fmt",
                        pix_fmt,
                        "-s",
                        &format!("{w}x{h}"),
                        "-r",
                        &fps.to_string(),
                        "-i",
                        "-",
                        "-c:v",
                        "libx264",
                        "-pix_fmt",
                        "yuv420p",
                        "-crf",
                        "18",
                        "-preset",
                        "fast",
                        "-movflags",
                        "+faststart",
                        &out_path,
                    ])
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::null());
                    if let Ok(mut child) = cmd.spawn() {
                        let stdin = child.stdin.take();
                        *guard = Some(FfmpegPipe { child, stdin });
                    }
                }
                if let Some(p) = guard.as_mut()
                    && let Some(stdin) = p.stdin.as_mut()
                {
                    let _ = stdin.write_all(data);
                }
            }
            in_flight.store(false, Ordering::Release);
        },
    );
}

// ---------------------------------------------------------------- main

/// Diagnostic (VP_DEBUG_MODELS): model roots, rigged models, clips playing,
/// and how many animated bones moved between two frames.
fn debug_models(
    roots: Query<&WorldAssetRoot>,
    rigs: Query<&skin::Rig>,
    players: Query<&AnimationPlayer>,
    bones: Query<(Entity, &Transform), With<AnimatedBy>>,
    mut before: Local<HashMap<Entity, Transform>>,
    mut frame: Local<u32>,
) {
    *frame += 1;
    if *frame == 200 {
        before.extend(bones.iter().map(|(e, t)| (e, *t)));
    }
    if *frame == 230 {
        let moved = bones
            .iter()
            .filter(|(e, t)| before.get(e).is_some_and(|b| *b != **t))
            .count();
        let playing: usize = players.iter().map(|p| p.playing_animations().count()).sum();
        eprintln!(
            "[models] roots={} rigged={} players={} playing={playing} bones={} moved={moved}",
            roots.iter().count(),
            rigs.iter().count(),
            players.iter().count(),
            bones.iter().count()
        );
    }
}

/// Clips follow the replay clock: its speed, frozen while paused.
fn animation_rate(
    pb: Res<Playback>,
    time: Res<Time>,
    recorder: Option<Res<VideoRecorder>>,
    mut rate: ResMut<skin::AnimationRate>,
) {
    let debug = std::env::var("VP_DEBUG_MODELS").is_ok();
    let match_over = pb.replayer.world.outcome.is_some() || pb.replayer.done();
    if let Some(r) = recorder {
        if !r.ready_to_step() || pb.paused {
            rate.0 = 0.0;
        } else if match_over {
            // Smooth real-time cinematic settle during post-match victory hold (never 8x fast-forward!)
            let real_dt = time.delta_secs().max(1e-4);
            let target_dt = 1.0 / r.fps as f32;
            rate.0 = (0.65 * (target_dt / real_dt)).clamp(0.05, 1.5);
        } else {
            let real_dt = time.delta_secs().max(1e-4);
            let target_dt = 1.0 / r.fps as f32;
            rate.0 = (pb.speed * (target_dt / real_dt)).clamp(0.1, 12.0);
        }
        return;
    }
    rate.0 = if pb.paused && !debug {
        0.0
    } else if match_over {
        0.65
    } else {
        pb.speed
    };
}

fn main() {
    let fail = |e: String| -> ! {
        eprintln!("vp-viewer: {e}");
        std::process::exit(1);
    };
    let mut args = parse_args().unwrap_or_else(|e| fail(e));
    // Play mode: serve the human seat and wait for the arena's first turn,
    // then follow its log from that seat (see `play`).
    let raw: Vec<String> = std::env::args().collect();
    let playing = play::Options::parse(&raw)
        .unwrap_or_else(|e| fail(e))
        .map(|o| (play::listen(&o).unwrap_or_else(|e| fail(e)), o));
    args.live |= playing.is_some();
    let (log, finished) = if args.live {
        // The arena may not have written the header yet: wait for it.
        let mut tries = 0;
        loop {
            let parsed = std::fs::read_to_string(&args.path)
                .map_err(|e| e.to_string())
                .and_then(|t| ReplayLog::parse_open(&t));
            match parsed {
                Ok(p) => break p,
                Err(e) if tries > 600 => fail(e),
                Err(_) => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }
    } else {
        (
            ReplayLog::load(&args.path).unwrap_or_else(|e| fail(e)),
            true,
        )
    };
    let play = playing.map(|((rx, first), o)| {
        let seat = o.seat_in(&log).unwrap_or_else(|e| fail(e));
        args.fog = Some(seat);
        args.look = args
            .look
            .or(Some((0.0, if seat == 0 { 0.0 } else { 180.0 })));
        play::Play::new(seat, rx, first)
    });
    let (roster, roster_json) = load_roster().unwrap_or_else(|e| fail(e));
    let replayer = Replayer::new(log.clone(), roster.clone()).unwrap_or_else(|e| fail(e));
    let mut pb = Playback {
        replayer,
        log,
        roster,
        speed: args.speed,
        paused: false,
        acc: 0.0,
        error: None,
        shots: Vec::new(),
        live: (!finished).then(|| Live {
            path: args.path.clone(),
            finished: false,
            since_poll: 0.0,
        }),
        catch_up: false,
    };
    if let Some(at) = args.at {
        pb.seek((at * TICKS_PER_SECOND as f32) as u32);
    }
    if let Some(e) = &pb.error {
        fail(e.clone());
    }
    let seed = pb.log.header.seed;
    let seats = pb.log.header.seats.clone();
    let pb_world_commanders: Vec<Option<u32>> = pb
        .replayer
        .world
        .players
        .iter()
        .map(|p| p.commander)
        .collect();
    let shooting = args.screenshot.is_some();
    let recording_video = args.record_mp4.is_some();
    // A screenshot shows a still frame, unless VP_SHOT_PLAY asks for motion
    // (weapon fire is only drawn while the replay plays).
    if shooting && std::env::var("VP_SHOT_PLAY").is_err() {
        pb.paused = true;
    }

    let win_res = if recording_video {
        (1280, 720)
    } else {
        (1600, 900)
    };
    let assets_root = std::env::var("VP_ASSETS_ROOT").unwrap_or_else(|_| {
        std::env::current_dir()
            .unwrap_or_default()
            .join("assets")
            .to_string_lossy()
            .to_string()
    });
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: match &play {
                        Some(p) => format!("Vector Protocol — playing seat {}", p.seat),
                        None => format!("Vector Protocol — {}", args.path),
                    },
                    resolution: win_res.into(),
                    ..default()
                }),
                ..default()
            })
            // Bevy resolves assets relative to the executable by default; point it
            // at the project's asset tree so the in-game models load.
            .set(AssetPlugin {
                file_path: assets_root.clone(),
                ..default()
            }),
    )
    .add_plugins(ground::GroundPlugin)
    .add_plugins(planet::PlanetVisualsPlugin)
    .add_plugins(skin::BuildPlugin)
    .add_plugins(anim::AnimPlugin)
    .add_plugins(details::DetailsPlugin)
    .add_plugins(minimap::MinimapPlugin)
    .add_plugins(systems_vfx::SystemsVfxPlugin)
    .insert_resource(ClearColor(Color::srgb(0.015, 0.025, 0.045)))
    .insert_resource(pb)
    .insert_resource(Tracking::default())
    .insert_resource(ModelCache::default())
    .insert_resource(skin::Looks::default())
    .insert_resource(skin::AnimationRate::default())
    .insert_resource(fire::Looks::load(&roster_json))
    .insert_resource(fire::Fired::default())
    .insert_resource(fire::Impacts::default())
    .insert_resource(fire::TargetPositions::default())
    .insert_resource(inspect::Descriptions::load(&roster_json))
    .insert_resource(fog::Fog::new(args.fog))
    .insert_resource(HelpVisible(!shooting && !recording_video && play.is_none()))
    .init_resource::<CameraKeys>()
    .init_resource::<director::DirectorState>()
    .insert_resource(StartDirector(args.director))
    .insert_resource(StartDistance(args.distance, args.look))
    .insert_resource(PlanetChoice {
        name: terrain::planet_for(seed, args.planet.as_deref()),
        res: args.terrain_res,
    })
    .insert_resource(inspect::Selected(args.select.as_deref().and_then(|s| {
        let players = &pb_world_commanders;
        match s {
            "cmd0" => players[0],
            "cmd1" => players[1],
            id => id.parse().ok(),
        }
    })))
    .add_systems(Startup, setup)
    .add_systems(
        Update,
        (
            (
                playback_keys.run_if(play::watching),
                catch_up_button.run_if(play::watching),
                advance,
                sync_entities,
                fog::keys.run_if(play::watching),
                fog::apply,
                skin::dress,
                skin::update_construction,
                skin::rig,
                animation_rate,
            )
                .chain(),
            (
                planet::flow,
                dressing::crush_trees,
                collect_shots,
                fire::launch,
                fire::fly,
                director::record_heat,
                fire::flashes,
                explosions,
                overlays,
                camera_control,
                update_pip_camera,
                haze,
                planet::fit_shadows,
                hud,
                hud_broadcast,
            )
                .chain(),
        )
            .chain(),
    )
    .add_systems(
        Update,
        (inspect::pick.run_if(play::watching), inspect::show)
            .chain()
            .after(hud),
    );
    // play mode follows the selection itself (T is a build key in its tabs)
    if play.is_none() {
        app.add_plugins(follow::FollowPlugin);
    }
    app.add_plugins(fx::FxPlugin);
    app.add_plugins(audio::AudioFxPlugin {
        muted: args.mute || recording_video,
        headless: shooting || recording_video,
    });
    if let Some(p) = play {
        app.insert_resource(p).add_plugins(play::PlayPlugin);
    }
    let launched = round::Options::parse(&raw);
    let _arena = round::ArenaGuard(launched.arena);
    if launched.menu {
        app.add_plugins(round::RoundPlugin {
            arena: launched.arena,
        });
    }
    if let Some(dir) = consoles::dir(&raw) {
        app.add_plugins(consoles::ConsolePlugin {
            dir,
            seats: seats.iter().map(|s| s.label.clone()).collect(),
        });
    }
    if let Some(dir) = hud_consoles::dir(&raw) {
        let labels = [
            seats.first().map(|s| s.label.clone()).unwrap_or_else(|| "CYAN".into()),
            seats.get(1).map(|s| s.label.clone()).unwrap_or_else(|| "AMBER".into()),
        ];
        app.insert_resource(hud_consoles::HudConsoles::load(&dir, labels))
            .add_plugins(hud_consoles::HudConsolePlugin);
    }
    if std::env::var("VP_DEBUG_MODELS").is_ok() {
        app.add_systems(Update, debug_models);
    }
    if let Some(path) = args.record_mp4 {
        app.insert_resource(VideoRecorder::new(path, args.video_fps, args.video_max_secs))
            .add_systems(Startup, video_offscreen.after(setup))
            .add_systems(Update, video_begin_frame.before(advance))
            .add_systems(Update, record_video_frame.after(hud));
        if !args.mute {
            app.insert_resource(audio::OfflineAudio::new(&assets_root, args.video_fps));
        }
    }
    if let Some(path) = args.screenshot {
        if let Some(dir) = std::path::Path::new(&path).parent() {
            std::fs::create_dir_all(dir).ok();
        }
        app.insert_resource(ShotPlan {
            path,
            frame: 0,
            taken_at: None,
            target: None,
        })
        .add_systems(Startup, offscreen.after(setup))
        .add_systems(Update, screenshot);
    }
    app.run();
}
