//! Strictly local spatialized sound effects for what the camera is zoomed in on.
//!
//! No background music, no global chimes from across the planet:
//! - Zoomed out to orbit (`rig.distance >= 320`): silent.
//! - Zoomed in on a base or battle: hear local stereo-panned construction beams,
//!   active factories, marching footsteps, tank/jet engines, weapon fire,
//!   projectile impacts, build completions, and explosions happening right in view.
//!
//! Every WAV is pre-resampled to 48 kHz stereo PCM16 and played at 1.0x speed
//! so CoreAudio/rodio does zero runtime resampling and produces zero crackle.
//!
//! Keys: `M` (or `Ctrl/Cmd+M` in play mode) mutes; `[` and `]` adjust volume.

use crate::fire::{self, Flight};
use crate::fog::Fog;
use crate::{CameraRig, Playback, VideoRecorder};
use bevy::audio::{
    AudioPlayer, AudioSink, GlobalVolume, PlaybackSettings, SpatialListener, SpatialScale, Volume,
};
use bevy::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use vp_sim::sim::Order;

/// Sample rate of all pre-resampled SFX WAVs (48 kHz stereo PCM16).
pub const SAMPLE_RATE: u32 = 48_000;

/// Camera zoom distance where local ground audio begins fading out.
const ZOOM_FULL: f32 = 520.0;
/// Camera zoom distance past which full-map strategic view is silent.
const ZOOM_SILENT: f32 = 980.0;
/// Radius on the ground around `rig.focus` where local sounds are audible.
const LOCAL_RADIUS: f32 = 480.0;

#[derive(Clone)]
struct Clip {
    name: &'static str,
    handle: Handle<AudioSource>,
}

/// Offline 48 kHz stereo PCM16 mixer used during `--record-mp4` so recorded
/// videos carry the exact same local zoom-gated stereo SFX as live playback.
#[derive(Resource)]
pub struct OfflineAudio {
    fps: u32,
    frame: usize,
    samples_per_frame: usize,
    clips: HashMap<String, Vec<f32>>,
    /// Interleaved stereo samples (`[L, R, L, R, ...]`).
    buf: Vec<f32>,
    loop_pos: [usize; 4],
    prev_loop_vol: [f32; 4],
    events_mixed: u32,
}

impl OfflineAudio {
    pub fn new(assets_root: &str, fps: u32) -> Self {
        let sfx_dir = PathBuf::from(assets_root).join("generated/audio/sfx");
        let mut clips = HashMap::new();
        if let Ok(entries) = std::fs::read_dir(&sfx_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("wav")
                    && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                    && let Some(pcm) = load_wav_stereo_f32(&path)
                {
                    clips.insert(stem.to_string(), pcm);
                }
            }
        }
        eprintln!(
            "audio: offline stereo mixer loaded {} clips from {}",
            clips.len(),
            sfx_dir.display()
        );
        let samples_per_frame = (SAMPLE_RATE as usize) / (fps.max(1) as usize);
        Self {
            fps: fps.max(1),
            frame: 0,
            samples_per_frame,
            clips,
            buf: Vec::with_capacity(SAMPLE_RATE as usize * 2 * 120),
            loop_pos: [0; 4],
            prev_loop_vol: [0.0; 4],
            events_mixed: 0,
        }
    }

    fn ensure_frames(&mut self, stereo_frames: usize) {
        let needed = stereo_frames * 2;
        if self.buf.len() < needed {
            self.buf.resize(needed, 0.0);
        }
    }

    fn mix_panned(&mut self, name: &str, rig: &CameraRig, pos: Vec3, gain: f32) {
        let Some(clip) = self.clips.get(name) else {
            return;
        };
        let dist = pos.distance(rig.focus);
        let pan = ((pos - rig.focus).dot(rig.right) / (rig.distance * 0.65).max(40.0))
            .clamp(-1.0, 1.0);
        // Subtle organic pitch variation (+-8%) so rapid weapon bursts never sound robotic!
        let h = self.events_mixed.wrapping_mul(2654435761) ^ (self.frame as u32).wrapping_mul(374761393);
        let pitch = 0.92 + ((h >> 16) as f32 / 65535.0) * 0.16;
        // Distance-based warm air absorption: distant battles carry rich muffled low-mid thunder
        let air_alpha = (1.0 - (dist / (LOCAL_RADIUS * 1.15)).clamp(0.0, 0.80)).clamp(0.18, 1.0);

        // Equal-power stereo panning with punchy broadcast level (soft-limited on export).
        let boost = gain * 2.25;
        let l_gain = boost * ((1.0 - pan) * 0.5).sqrt();
        let r_gain = boost * ((1.0 + pan) * 0.5).sqrt();
        let start_frame = self.frame * self.samples_per_frame;
        let src_frames = clip.len() / 2;
        let out_frames = ((src_frames as f32) / pitch).floor() as usize;
        if out_frames == 0 {
            return;
        }
        let needed = (start_frame + out_frames) * 2;
        if self.buf.len() < needed {
            self.buf.resize(needed, 0.0);
        }
        let base = start_frame * 2;
        let (mut lp_l, mut lp_r) = (0.0f32, 0.0f32);
        for i in 0..out_frames {
            let fpos = i as f32 * pitch;
            let i0 = (fpos as usize).min(src_frames - 1);
            let i1 = (i0 + 1).min(src_frames - 1);
            let frac = fpos - i0 as f32;
            let raw_l = clip[i0 * 2] + (clip[i1 * 2] - clip[i0 * 2]) * frac;
            let raw_r = clip[i0 * 2 + 1] + (clip[i1 * 2 + 1] - clip[i0 * 2 + 1]) * frac;
            lp_l += (raw_l - lp_l) * air_alpha;
            lp_r += (raw_r - lp_r) * air_alpha;
            self.buf[base + i * 2] += lp_l * l_gain;
            self.buf[base + i * 2 + 1] += lp_r * r_gain;
        }
        self.events_mixed += 1;
    }

    fn mix_loops_and_advance(&mut self, vols: [f32; 4]) {
        const LOOP_NAMES: [&str; 4] = ["build_beam", "factory_build", "move_tank", "move_air"];
        let start_frame = self.frame * self.samples_per_frame;
        let n = self.samples_per_frame;
        self.ensure_frames(start_frame + n);
        let base = start_frame * 2;
        for idx in 0..4 {
            let v0 = self.prev_loop_vol[idx];
            let v1 = vols[idx];
            self.prev_loop_vol[idx] = v1;
            if v0 <= 0.002 && v1 <= 0.002 {
                self.loop_pos[idx] = self.loop_pos[idx].wrapping_add(n);
                continue;
            }
            let Some(clip) = self.clips.get(LOOP_NAMES[idx]) else {
                continue;
            };
            let clip_frames = clip.len() / 2;
            if clip_frames == 0 {
                continue;
            }
            let mut pos = self.loop_pos[idx] % clip_frames;
            let inv_n = 1.0 / (n.max(1) as f32);
            for i in 0..n {
                // Smooth per-sample ramp eliminates any clicks on camera cuts.
                let g = (v0 + (v1 - v0) * (i as f32 * inv_n)) * 1.45;
                self.buf[base + i * 2] += clip[pos * 2] * g;
                self.buf[base + i * 2 + 1] += clip[pos * 2 + 1] * g;
                pos += 1;
                if pos >= clip_frames {
                    pos = 0;
                }
            }
            self.loop_pos[idx] = pos;
        }
        self.frame += 1;
    }

    /// Write the mixed stereo track to a 48 kHz PCM16 WAV trimmed/padded to `total_video_frames`.
    pub fn write_wav(&self, path: &Path, total_video_frames: u32) -> std::io::Result<u32> {
        let total_stereo_frames =
            ((total_video_frames as u64) * (SAMPLE_RATE as u64) / (self.fps as u64)) as usize;
        let total_samples = total_stereo_frames * 2;
        let data_bytes = (total_samples * 2) as u32;
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&2u16.to_le_bytes()); // stereo
        out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
        out.extend_from_slice(&(SAMPLE_RATE * 4).to_le_bytes()); // byte rate
        out.extend_from_slice(&4u16.to_le_bytes()); // block align
        out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());

        // Gentle fade-out over the last 0.4 s so the video ends cleanly.
        let fade_frames = (SAMPLE_RATE as usize * 4) / 10;
        let fade_start = total_stereo_frames.saturating_sub(fade_frames);
        for f in 0..total_stereo_frames {
            let fade = if f >= fade_start && fade_frames > 0 {
                (total_stereo_frames - f) as f32 / fade_frames as f32
            } else {
                1.0
            };
            for ch in 0..2 {
                let idx = f * 2 + ch;
                let s = self.buf.get(idx).copied().unwrap_or(0.0) * fade;
                // Smooth soft-limiter prevents digital clipping during intense battles.
                let limited = (s * 1.1).tanh().clamp(-0.98, 0.98);
                let q = (limited * 32767.0).round() as i16;
                out.extend_from_slice(&q.to_le_bytes());
            }
        }
        std::fs::write(path, out)?;
        Ok(self.events_mixed)
    }
}

fn load_wav_stereo_f32(path: &Path) -> Option<Vec<f32>> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut channels = 2u16;
    let mut bits = 16u16;
    let mut pos = 12usize;
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as usize;
        let start = pos + 8;
        let end = start.saturating_add(size).min(bytes.len());
        if id == b"fmt " && end - start >= 16 {
            channels = u16::from_le_bytes(bytes[start + 2..start + 4].try_into().ok()?);
            bits = u16::from_le_bytes(bytes[start + 14..start + 16].try_into().ok()?);
        } else if id == b"data" {
            data = Some(&bytes[start..end]);
            break;
        }
        pos = start + size + (size & 1);
    }
    let raw = data?;
    if bits != 16 {
        return None;
    }
    let mut out = Vec::with_capacity(raw.len() / 2 * if channels == 1 { 2 } else { 1 });
    for chunk in raw.chunks_exact(2) {
        let s = i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0;
        out.push(s);
        if channels == 1 {
            out.push(s);
        }
    }
    Some(out)
}

#[derive(Resource)]
pub struct AudioState {
    pub muted: bool,
    pub volume: f32,
    pub headless: bool,
}

impl AudioState {
    pub fn new(muted: bool, headless: bool) -> AudioState {
        AudioState {
            muted: muted || headless,
            volume: 0.75,
            headless,
        }
    }

    pub fn label(&self) -> &'static str {
        if self.muted && !self.headless {
            "   [muted]"
        } else {
            ""
        }
    }
}

#[derive(Component)]
struct BuildBeamLoop;

#[derive(Component)]
struct FactoryLoop;

#[derive(Component)]
struct TankMoveLoop;

#[derive(Component)]
struct AirMoveLoop;

#[derive(Resource)]
struct Bank {
    lasers: Vec<Clip>,
    railguns: Vec<Clip>,
    laser_hits: Vec<Clip>,
    guns: Vec<Clip>,
    cannons: Vec<Clip>,
    artillery: Vec<Clip>,
    shell_whiz: Vec<Clip>,
    missiles: Vec<Clip>,
    explosions: Vec<Clip>,
    bot_deaths: Vec<Clip>,
    naval_deaths: Vec<Clip>,
    air_crashes: Vec<Clip>,
    commander_death: Clip,
    nuke_boom: Clip,
    cmd_steps: Vec<Clip>,
    built_metal: Clip,
    built_energy: Clip,
    built_unit: Clip,
    built_air: Clip,
    uplink_capture: Clip,
    cmd_alert: Clip,
    victory_fanfare: Clip,
    build_beam: Clip,
    factory_build: Clip,
    move_tank: Clip,
    move_air: Clip,
}

#[derive(Clone, Copy)]
struct SeenUnit {
    pos: Vec3,
    is_structure: bool,
    is_commander: bool,
    is_naval: bool,
    is_air: bool,
    under_construction: bool,
}

#[derive(Resource, Default)]
struct Tracker {
    alive: HashMap<u32, SeenUnit>,
    last_tick: u32,
    shot_cd: f32,
    impact_cd: f32,
    explosion_cd: f32,
    step_cd: f32,
    built_cd: f32,
    alert_cd: f32,
    uplink_owners: Vec<Option<u8>>,
    victory_played: bool,
    beam_vol: f32,
    factory_vol: f32,
    tank_vol: f32,
    air_vol: f32,
    rng: u64,
}

impl Tracker {
    fn next_u32(&mut self) -> u32 {
        self.rng = self
            .rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.rng >> 32) as u32
    }

    fn pick<'a, T>(&mut self, list: &'a [T]) -> &'a T {
        let i = (self.next_u32() as usize) % list.len();
        &list[i]
    }
}

pub struct AudioFxPlugin {
    pub muted: bool,
    pub headless: bool,
}

impl Plugin for AudioFxPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(AudioState::new(self.muted, self.headless))
            .insert_resource(Tracker {
                rng: 0x5650_5346_5832,
                ..default()
            })
            .add_systems(Startup, load_bank)
            .add_systems(
                Update,
                (
                    controls,
                    play_local_shots
                        .after(crate::collect_shots)
                        .before(fire::launch),
                    play_local_impacts
                        .after(fire::fly)
                        .before(crate::hud),
                    play_local_world
                        .after(crate::camera_control)
                        .before(crate::hud),
                ),
            );
    }
}

fn load_bank(
    mut commands: Commands,
    assets: Res<AssetServer>,
    state: Res<AudioState>,
    mut global_vol: ResMut<GlobalVolume>,
) {
    let sfx = |name: &'static str| Clip {
        name,
        handle: assets.load::<AudioSource>(format!("generated/audio/sfx/{name}.wav")),
    };

    let bank = Bank {
        lasers: vec![sfx("laser_01"), sfx("laser_02"), sfx("laser_03")],
        railguns: vec![sfx("railgun_01"), sfx("railgun_02")],
        laser_hits: vec![sfx("laser_hit_01"), sfx("laser_hit_02"), sfx("laser_hit_03")],
        guns: vec![sfx("gun_01"), sfx("gun_02")],
        cannons: vec![sfx("cannon_01"), sfx("cannon_02"), sfx("cannon_03")],
        artillery: vec![sfx("artillery_01"), sfx("artillery_02")],
        shell_whiz: vec![sfx("shell_whiz_01"), sfx("shell_whiz_02")],
        missiles: vec![sfx("missile_01"), sfx("missile_02")],
        explosions: vec![
            sfx("explosion_01"),
            sfx("explosion_02"),
            sfx("explosion_03"),
        ],
        bot_deaths: vec![sfx("bot_death_01"), sfx("bot_death_02")],
        naval_deaths: vec![sfx("naval_death_01"), sfx("naval_death_02")],
        air_crashes: vec![sfx("air_crash_01"), sfx("air_crash_02")],
        commander_death: sfx("commander_death"),
        nuke_boom: sfx("nuke_boom"),
        cmd_steps: vec![sfx("cmd_step_01"), sfx("cmd_step_02"), sfx("cmd_step_03")],
        built_metal: sfx("built_metal"),
        built_energy: sfx("built_energy"),
        built_unit: sfx("built_unit"),
        built_air: sfx("built_air"),
        uplink_capture: sfx("uplink_capture"),
        cmd_alert: sfx("cmd_alert"),
        victory_fanfare: sfx("victory_fanfare"),
        build_beam: sfx("build_beam"),
        factory_build: sfx("factory_build"),
        move_tank: sfx("move_tank"),
        move_air: sfx("move_air"),
    };

    global_vol.volume = if state.muted {
        Volume::SILENT
    } else {
        Volume::Linear(state.volume)
    };

    if !state.headless {
        // Fixed virtual stereo listener at origin: each local sound is placed
        // at (pan_x, 0, -1) so we get crisp left/right stereo panning with
        // predictable zoom-gated attenuation and zero sample-rate drift.
        commands.spawn((
            SpatialListener::new(2.0),
            Transform::IDENTITY,
        ));
        commands.spawn((
            BuildBeamLoop,
            AudioPlayer::new(bank.build_beam.handle.clone()),
            PlaybackSettings::LOOP.with_volume(Volume::SILENT),
        ));
        commands.spawn((
            FactoryLoop,
            AudioPlayer::new(bank.factory_build.handle.clone()),
            PlaybackSettings::LOOP.with_volume(Volume::SILENT),
        ));
        commands.spawn((
            TankMoveLoop,
            AudioPlayer::new(bank.move_tank.handle.clone()),
            PlaybackSettings::LOOP.with_volume(Volume::SILENT),
        ));
        commands.spawn((
            AirMoveLoop,
            AudioPlayer::new(bank.move_air.handle.clone()),
            PlaybackSettings::LOOP.with_volume(Volume::SILENT),
        ));
    }

    commands.insert_resource(bank);
}

fn controls(
    keys: Res<ButtonInput<KeyCode>>,
    mut state: ResMut<AudioState>,
    mut global_vol: ResMut<GlobalVolume>,
    play: Option<Res<crate::play::Play>>,
) {
    if state.headless {
        return;
    }
    let ctrl = keys.pressed(KeyCode::ControlLeft)
        || keys.pressed(KeyCode::ControlRight)
        || keys.pressed(KeyCode::SuperLeft)
        || keys.pressed(KeyCode::SuperRight);
    let mut changed = false;
    if keys.just_pressed(KeyCode::KeyM) && (play.is_none() || ctrl) {
        state.muted = !state.muted;
        changed = true;
    }
    if keys.just_pressed(KeyCode::BracketLeft) {
        state.volume = (state.volume - 0.15).max(0.0);
        state.muted = state.volume <= 0.001;
        changed = true;
    }
    if keys.just_pressed(KeyCode::BracketRight) {
        state.volume = (state.volume + 0.15).min(1.0);
        state.muted = false;
        changed = true;
    }
    if changed {
        global_vol.volume = if state.muted {
            Volume::SILENT
        } else {
            Volume::Linear(state.volume)
        };
    }
}

/// Strictly local proximity gain: depends on BOTH being zoomed in (`rig.distance`)
/// AND the sound source being near the ground point you are looking at (`rig.focus`).
fn local_gain(rig: &CameraRig, pos: Vec3, radius: f32, max_gain: f32) -> f32 {
    if rig.distance >= ZOOM_SILENT {
        return 0.0;
    }
    let zoom_t = ((ZOOM_SILENT - rig.distance) / (ZOOM_SILENT - ZOOM_FULL)).clamp(0.0, 1.0);
    let zoom = zoom_t * zoom_t;
    let d = rig.focus.distance(pos);
    if d >= radius {
        return 0.0;
    }
    let prox = (1.0 - d / radius).clamp(0.0, 1.0);
    max_gain * zoom * prox * prox
}

/// Trigger a stereo-panned one-shot SFX — either live via Bevy Audio or mixed
/// directly into the offline MP4 stereo track.
fn emit_panned(
    commands: &mut Commands,
    offline: Option<&mut OfflineAudio>,
    rig: &CameraRig,
    pos: Vec3,
    clip: &Clip,
    gain: f32,
) {
    if let Some(off) = offline {
        off.mix_panned(clip.name, rig, pos, gain);
        return;
    }
    let pan = ((pos - rig.focus).dot(rig.right) / (rig.distance * 0.65).max(40.0)).clamp(-1.0, 1.0);
    // Emitter distance ~1.4 from virtual listener at origin keeps gain consistent
    // while giving crisp left/right stereo imaging + subtle organic pitch variance.
    let emitter_pos = Vec3::new(pan * 1.35, 0.0, -1.0);
    let pitch = 0.94 + ((pos.x.abs() * 7.3 + pos.z.abs() * 3.1).fract()) * 0.12;
    commands.spawn((
        AudioPlayer::new(clip.handle.clone()),
        PlaybackSettings::DESPAWN
            .with_volume(Volume::Linear(gain * 1.45))
            .with_speed(pitch)
            .with_spatial(true)
            .with_spatial_scale(SpatialScale::new(1.0)),
        Transform::from_translation(emitter_pos),
    ));
}

fn audio_dt(time: &Time, recorder: Option<&VideoRecorder>) -> Option<f32> {
    match recorder {
        Some(r) => {
            if !r.ready_to_step() {
                None
            } else {
                Some(1.0 / r.fps as f32)
            }
        }
        None => Some(time.delta_secs().min(0.05)),
    }
}

fn play_local_shots(
    mut commands: Commands,
    time: Res<Time>,
    state: Res<AudioState>,
    pb: Res<Playback>,
    rig: Res<CameraRig>,
    fired: Res<fire::Fired>,
    looks: Res<fire::Looks>,
    bank: Res<Bank>,
    mut tr: ResMut<Tracker>,
    recorder: Option<Res<VideoRecorder>>,
    mut offline: Option<ResMut<OfflineAudio>>,
) {
    let Some(dt) = audio_dt(&time, recorder.as_deref()) else {
        return;
    };
    tr.shot_cd = (tr.shot_cd - dt).max(0.0);
    let enabled = offline.is_some() || !state.muted;
    let speed_ok = offline.is_some() || pb.speed <= 4.0;
    if !enabled
        || pb.paused
        || !speed_ok
        || rig.distance >= ZOOM_SILENT
        || fired.0.is_empty()
        || tr.shot_cd > 0.0
    {
        return;
    }
    let Some(best) = fired.0.iter().min_by(|a, b| {
        a.from
            .distance_squared(rig.focus)
            .total_cmp(&b.from.distance_squared(rig.focus))
    }) else {
        return;
    };
    let gain = local_gain(&rig, best.from, LOCAL_RADIUS, 0.34);
    if gain < 0.025 {
        return;
    }
    let (flight, splash, damage) = looks.weapon_info(&best.def, best.shot.weapon);
    let clip = match flight {
        Flight::Seeking => tr.pick(&bank.missiles).clone(),
        Flight::Direct => {
            if best.def.contains("sniper") || best.def.contains("ion") || damage >= 240.0 {
                tr.pick(&bank.railguns).clone()
            } else if best.def.contains("gunship") || best.def.contains("fighter") {
                tr.pick(&bank.guns).clone()
            } else {
                tr.pick(&bank.lasers).clone()
            }
        }
        Flight::Ballistic => {
            if best.def.contains("artillery") || splash >= 10.0 || damage >= 180.0 {
                tr.pick(&bank.artillery).clone()
            } else {
                tr.pick(&bank.cannons).clone()
            }
        }
    };
    emit_panned(
        &mut commands,
        offline.as_deref_mut(),
        &rig,
        best.from,
        &clip,
        gain,
    );
    tr.shot_cd = 0.09;
}

fn play_local_impacts(
    mut commands: Commands,
    time: Res<Time>,
    state: Res<AudioState>,
    pb: Res<Playback>,
    rig: Res<CameraRig>,
    impacts: Res<fire::Impacts>,
    bank: Res<Bank>,
    mut tr: ResMut<Tracker>,
    recorder: Option<Res<VideoRecorder>>,
    mut offline: Option<ResMut<OfflineAudio>>,
) {
    let Some(dt) = audio_dt(&time, recorder.as_deref()) else {
        return;
    };
    tr.impact_cd = (tr.impact_cd - dt).max(0.0);
    let enabled = offline.is_some() || !state.muted;
    let speed_ok = offline.is_some() || pb.speed <= 4.0;
    if !enabled
        || pb.paused
        || !speed_ok
        || rig.distance >= ZOOM_SILENT
        || impacts.0.is_empty()
        || tr.impact_cd > 0.0
    {
        return;
    }
    let Some(&(pos, flight, splash)) = impacts.0.iter().min_by(|a, b| {
        a.0.distance_squared(rig.focus)
            .total_cmp(&b.0.distance_squared(rig.focus))
    }) else {
        return;
    };
    let max_g = if splash > 0.5 { 0.36 } else { 0.24 };
    let gain = local_gain(&rig, pos, LOCAL_RADIUS, max_g);
    if gain < 0.025 {
        return;
    }
    let clip = if splash >= 6.0 {
        tr.pick(&bank.explosions).clone()
    } else if flight == Flight::Direct {
        tr.pick(&bank.laser_hits).clone()
    } else {
        tr.pick(&bank.shell_whiz).clone()
    };
    emit_panned(&mut commands, offline.as_deref_mut(), &rig, pos, &clip, gain);
    tr.impact_cd = 0.12;
}

#[allow(clippy::too_many_arguments)]
fn play_local_world(
    mut commands: Commands,
    time: Res<Time>,
    state: Res<AudioState>,
    pb: Res<Playback>,
    rig: Res<CameraRig>,
    fog: Res<Fog>,
    bank: Res<Bank>,
    mut tr: ResMut<Tracker>,
    recorder: Option<Res<VideoRecorder>>,
    mut offline: Option<ResMut<OfflineAudio>>,
    mut beam_sinks: Query<
        &mut AudioSink,
        (
            With<BuildBeamLoop>,
            Without<FactoryLoop>,
            Without<TankMoveLoop>,
            Without<AirMoveLoop>,
        ),
    >,
    mut fac_sinks: Query<
        &mut AudioSink,
        (
            With<FactoryLoop>,
            Without<BuildBeamLoop>,
            Without<TankMoveLoop>,
            Without<AirMoveLoop>,
        ),
    >,
    mut tank_sinks: Query<
        &mut AudioSink,
        (
            With<TankMoveLoop>,
            Without<BuildBeamLoop>,
            Without<FactoryLoop>,
            Without<AirMoveLoop>,
        ),
    >,
    mut air_sinks: Query<
        &mut AudioSink,
        (
            With<AirMoveLoop>,
            Without<BuildBeamLoop>,
            Without<FactoryLoop>,
            Without<TankMoveLoop>,
        ),
    >,
) {
    let Some(dt) = audio_dt(&time, recorder.as_deref()) else {
        return;
    };
    tr.explosion_cd = (tr.explosion_cd - dt).max(0.0);
    tr.step_cd = (tr.step_cd - dt).max(0.0);
    tr.built_cd = (tr.built_cd - dt).max(0.0);

    let world = &pb.replayer.world;
    let tick = world.tick;
    let enabled = offline.is_some() || !state.muted;
    let speed_ok = offline.is_some() || pb.speed <= 4.0;
    let active_audio = enabled && !pb.paused && !pb.waiting() && speed_ok;

    // Smoothly slew local base & movement ambient loops based on what is right in view.
    let mut target_beam = 0.0f32;
    let mut target_fac = 0.0f32;
    let mut target_tank = 0.0f32;
    let mut target_air = 0.0f32;
    let mut cmd_walking_pos: Option<Vec3> = None;

    if active_audio && rig.distance < ZOOM_SILENT {
        for e in &world.entities {
            if fog.hidden.contains(&e.id) || e.under_construction {
                continue;
            }
            let def = &world.roster.units[e.def];
            let p = crate::planet::entity_bevy_pos(e.body, e.pos, world.system_mode);
            let moved = tr
                .alive
                .get(&e.id)
                .is_some_and(|prev| prev.pos.distance_squared(p) > 0.002);

            if def.is_factory && !e.queue.is_empty() {
                target_fac = target_fac.max(local_gain(&rig, p, LOCAL_RADIUS, 0.035));
            } else if let Order::Build(bid) = e.order
                && let Some(b) = world.entity(bid)
                && b.under_construction
                && world.in_build_range(e, b)
            {
                target_beam = target_beam.max(local_gain(&rig, p, LOCAL_RADIUS, 0.045));
            }

            if moved {
                if def.is_commander {
                    if cmd_walking_pos
                        .is_none_or(|c| p.distance_squared(rig.focus) < c.distance_squared(rig.focus))
                    {
                        cmd_walking_pos = Some(p);
                    }
                } else if def.is_air {
                    target_air = target_air.max(local_gain(&rig, p, LOCAL_RADIUS * 1.15, 0.035));
                } else if !def.is_structure {
                    target_tank = target_tank.max(local_gain(&rig, p, LOCAL_RADIUS * 0.85, 0.025));
                }
            }
        }
    }

    let slew = (dt * 6.0).min(1.0);
    tr.beam_vol += (target_beam - tr.beam_vol) * slew;
    tr.factory_vol += (target_fac - tr.factory_vol) * slew;
    tr.tank_vol += (target_tank - tr.tank_vol) * slew;
    tr.air_vol += (target_air - tr.air_vol) * slew;

    let apply_loop = |vol: f32, sink: &mut AudioSink| {
        if vol > 0.004 {
            sink.set_volume(Volume::Linear(vol));
        } else {
            sink.set_volume(Volume::SILENT);
        }
    };
    for mut s in &mut beam_sinks {
        apply_loop(tr.beam_vol, &mut s);
    }
    for mut s in &mut fac_sinks {
        apply_loop(tr.factory_vol, &mut s);
    }
    for mut s in &mut tank_sinks {
        apply_loop(tr.tank_vol, &mut s);
    }
    for mut s in &mut air_sinks {
        apply_loop(tr.air_vol, &mut s);
    }

    // Commander heavy mechanical footsteps when walking right in zoomed-in view
    if active_audio
        && tr.step_cd <= 0.0
        && let Some(cp) = cmd_walking_pos
    {
        let g = local_gain(&rig, cp, LOCAL_RADIUS * 0.75, 0.24);
        if g >= 0.03 {
            let clip = tr.pick(&bank.cmd_steps).clone();
            emit_panned(&mut commands, offline.as_deref_mut(), &rig, cp, &clip, g);
            tr.step_cd = 0.58;
        }
    }

    // Only check births/completions/deaths when the sim tick advances cleanly.
    if tick > tr.last_tick && tick - tr.last_tick <= 40 {
        let mut now_alive: HashMap<u32, SeenUnit> = HashMap::with_capacity(world.entities.len());
        let mut completed_local: Option<(Vec3, &str, bool)> = None;
        for e in &world.entities {
            let d = &world.roster.units[e.def];
            let p = crate::planet::entity_bevy_pos(e.body, e.pos, world.system_mode);
            if active_audio && !fog.hidden.contains(&e.id) {
                if let Some(prev) = tr.alive.get(&e.id) {
                    if prev.under_construction && !e.under_construction {
                        completed_local = Some((p, d.id.as_str(), d.is_air));
                    }
                } else if !e.under_construction && !d.is_structure && tick > 5 {
                    // Fresh unit rolled out of a nearby factory
                    completed_local = Some((p, d.id.as_str(), d.is_air));
                }
            }
            now_alive.insert(
                e.id,
                SeenUnit {
                    pos: p,
                    is_structure: d.is_structure,
                    is_commander: d.is_commander,
                    is_naval: d.is_naval,
                    is_air: d.is_air,
                    under_construction: e.under_construction,
                },
            );
        }

        if active_audio
            && tr.built_cd <= 0.0
            && let Some((bp, def_id, is_air)) = completed_local
        {
            let g = local_gain(&rig, bp, LOCAL_RADIUS * 0.85, 0.26);
            if g >= 0.03 {
                let clip = if def_id.contains("metal") {
                    &bank.built_metal
                } else if def_id.contains("energy") {
                    &bank.built_energy
                } else if is_air {
                    &bank.built_air
                } else {
                    &bank.built_unit
                };
                emit_panned(&mut commands, offline.as_deref_mut(), &rig, bp, clip, g);
                tr.built_cd = 0.5;
            }
        }

        if active_audio && rig.distance < ZOOM_SILENT {
            let mut best_boom: Option<(f32, Vec3, SeenUnit)> = None;
            for (id, seen) in &tr.alive {
                if now_alive.contains_key(id) || fog.hidden.contains(id) {
                    continue;
                }
                let max_g = if seen.is_commander {
                    0.82
                } else if seen.is_structure || seen.is_naval {
                    0.48
                } else {
                    0.34
                };
                let radius = if seen.is_commander {
                    LOCAL_RADIUS * 1.9
                } else {
                    LOCAL_RADIUS
                };
                let gain = local_gain(&rig, seen.pos, radius, max_g);
                if gain >= 0.025 && best_boom.as_ref().is_none_or(|b| gain > b.0) {
                    best_boom = Some((gain, seen.pos, *seen));
                }
            }
            if let Some((gain, pos, seen)) = best_boom
                && (seen.is_commander || tr.explosion_cd <= 0.0)
            {
                if seen.is_commander {
                    emit_panned(
                        &mut commands,
                        offline.as_deref_mut(),
                        &rig,
                        pos,
                        &bank.commander_death,
                        gain,
                    );
                    emit_panned(
                        &mut commands,
                        offline.as_deref_mut(),
                        &rig,
                        pos,
                        &bank.nuke_boom,
                        gain * 0.85,
                    );
                    tr.explosion_cd = 0.35;
                } else {
                    let clip = if seen.is_naval {
                        tr.pick(&bank.naval_deaths).clone()
                    } else if seen.is_air {
                        tr.pick(&bank.air_crashes).clone()
                    } else if seen.is_structure {
                        tr.pick(&bank.explosions).clone()
                    } else {
                        tr.pick(&bank.bot_deaths).clone()
                    };
                    emit_panned(&mut commands, offline.as_deref_mut(), &rig, pos, &clip, gain);
                    tr.explosion_cd = 0.14;
                }
            }
        }

        tr.alive = now_alive;
        tr.last_tick = tick;

        // Broadcast tactical event stingers: Uplink capture, Commander critical alert, Victory fanfare!
        tr.alert_cd = (tr.alert_cd - dt).max(0.0);
        if active_audio {
            if tr.uplink_owners.len() != world.uplinks.len() {
                tr.uplink_owners = world.uplinks.iter().map(|u| u.owner.map(|o| o.0)).collect();
            } else {
                for (i, u) in world.uplinks.iter().enumerate() {
                    let cur = u.owner.map(|o| o.0);
                    if cur != tr.uplink_owners[i] {
                        tr.uplink_owners[i] = cur;
                        if cur.is_some() {
                            emit_panned(
                                &mut commands,
                                offline.as_deref_mut(),
                                &rig,
                                rig.focus,
                                &bank.uplink_capture,
                                0.32,
                            );
                        }
                    }
                }
            }
            if tr.alert_cd <= 0.0
                && world.entities.iter().any(|e| {
                    let d = &world.roster.units[e.def];
                    d.is_commander && e.hp < d.health * vp_sim::Fixed::from_f64(0.55)
                })
            {
                emit_panned(
                    &mut commands,
                    offline.as_deref_mut(),
                    &rig,
                    rig.focus,
                    &bank.cmd_alert,
                    0.34,
                );
                tr.alert_cd = 14.0;
            }
            if pb.replayer.done() && !tr.victory_played {
                tr.victory_played = true;
                emit_panned(
                    &mut commands,
                    offline.as_deref_mut(),
                    &rig,
                    rig.focus,
                    &bank.victory_fanfare,
                    0.46,
                );
            }
        }
    } else {
        tr.alive.clear();
        for e in &world.entities {
            let d = &world.roster.units[e.def];
            tr.alive.insert(
                e.id,
                SeenUnit {
                    pos: crate::planet::entity_bevy_pos(e.body, e.pos, world.system_mode),
                    is_structure: d.is_structure,
                    is_commander: d.is_commander,
                    is_naval: d.is_naval,
                    is_air: d.is_air,
                    under_construction: e.under_construction,
                },
            );
        }
        tr.last_tick = tick;
    }

    if let Some(off) = offline.as_deref_mut() {
        off.mix_loops_and_advance([tr.beam_vol, tr.factory_vol, tr.tank_vol, tr.air_vol]);
    }
}
