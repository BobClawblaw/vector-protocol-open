//! 100% original procedural DSP 48 kHz stereo PCM16 WAV synthesizer for Vector Protocol.
//!
//! Generates all 39 spatial SFX clips used by `vp-viewer/src/audio.rs` from pure
//! oscillators, filtered noise, FM sweeps, and smooth envelopes (zero third-party audio).

use std::f32::consts::TAU;
use std::path::Path;

const SR: u32 = 48_000;

struct Rng(u64);
impl Rng {
    fn next_f32(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let u = ((self.0 >> 40) as u32) as f32 / (1u32 << 24) as f32;
        u * 2.0 - 1.0
    }
}

fn write_wav(path: &Path, stereo: &[f32]) -> Result<(), String> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).map_err(|e| format!("mkdir {}: {e}", p.display()))?;
    }
    let data_bytes = (stereo.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes()); // stereo
    out.extend_from_slice(&SR.to_le_bytes());
    out.extend_from_slice(&(SR * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in stereo {
        let clamped = s.clamp(-0.98, 0.98);
        let q = (clamped * 32767.0).round() as i16;
        out.extend_from_slice(&q.to_le_bytes());
    }
    std::fs::write(path, out).map_err(|e| format!("write {}: {e}", path.display()))
}

fn synth_sweep(dur: f32, f0: f32, f1: f32, noise_mix: f32, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR as f32) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let mut phase_l = 0.0f32;
    let mut phase_r = 0.25f32;
    let mut lp_l = 0.0f32;
    let mut lp_r = 0.0f32;
    for i in 0..n {
        let t = i as f32 / n.max(1) as f32;
        let freq = f0 * (f1 / f0).powf(t);
        let env = (t / 0.015).min(1.0) * (1.0 - t).powf(1.8);
        phase_l += TAU * freq / SR as f32;
        phase_r += TAU * (freq * 1.006) / SR as f32;
        let nl = rng.next_f32();
        let nr = rng.next_f32();
        lp_l += (nl - lp_l) * 0.18;
        lp_r += (nr - lp_r) * 0.18;
        let sl = (phase_l.sin() * (1.0 - noise_mix) + lp_l * noise_mix) * env * gain;
        let sr = (phase_r.sin() * (1.0 - noise_mix) + lp_r * noise_mix) * env * gain;
        buf[i * 2] = sl;
        buf[i * 2 + 1] = sr;
    }
    buf
}

fn synth_boom(dur: f32, f_sub: f32, cutoff: f32, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR as f32) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let mut phase = 0.0f32;
    let mut lp_l = 0.0f32;
    let mut lp_r = 0.0f32;
    for i in 0..n {
        let t = i as f32 / n.max(1) as f32;
        let freq = f_sub * (1.0 - 0.65 * t).max(0.25);
        phase += TAU * freq / SR as f32;
        let env = (t / 0.008).min(1.0) * (1.0 - t).powf(2.2);
        let alpha = (cutoff * (1.0 - 0.7 * t)).clamp(0.01, 0.5);
        lp_l += (rng.next_f32() - lp_l) * alpha;
        lp_r += (rng.next_f32() - lp_r) * alpha;
        let sub = phase.sin() * (1.0 - t).powf(1.5) * 0.65;
        buf[i * 2] = ((sub + lp_l * 1.1) * env * gain).tanh();
        buf[i * 2 + 1] = ((sub + lp_r * 1.1) * env * gain).tanh();
    }
    buf
}

fn synth_chime(dur: f32, freqs: &[f32], gain: f32) -> Vec<f32> {
    let n = (dur * SR as f32) as usize;
    let mut buf = vec![0.0f32; n * 2];
    for i in 0..n {
        let t = i as f32 / SR as f32;
        let u = i as f32 / n.max(1) as f32;
        let env = (u / 0.02).min(1.0) * (1.0 - u).powf(1.7);
        let mut l = 0.0f32;
        let mut r = 0.0f32;
        for (k, &f) in freqs.iter().enumerate() {
            let detune = 1.0 + (k as f32 * 0.003);
            l += (TAU * f * t).sin();
            r += (TAU * f * detune * t).sin();
        }
        let scale = env * gain / freqs.len().max(1) as f32;
        buf[i * 2] = l * scale;
        buf[i * 2 + 1] = r * scale;
    }
    buf
}

/// Ultra-subtle airy high-passed texture loop (ZERO low-frequency sine drone hum!).
fn synth_airy_loop(dur: f32, hp_alpha: f32, shimmer_f: f32, shimmer_mix: f32, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR as f32) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let mut lp_l = 0.0f32;
    let mut lp_r = 0.0f32;
    let mut bp_l = 0.0f32;
    let mut bp_r = 0.0f32;
    let cycles = (shimmer_f * dur).round().max(1.0);
    for i in 0..n {
        let u = i as f32 / n as f32;
        let nl = rng.next_f32();
        let nr = rng.next_f32();
        // High-pass out all bass/hum below ~350 Hz, then smooth top hiss
        lp_l += (nl - lp_l) * hp_alpha;
        lp_r += (nr - lp_r) * hp_alpha;
        let hp_l = nl - lp_l;
        let hp_r = nr - lp_r;
        bp_l += (hp_l - bp_l) * 0.16;
        bp_r += (hp_r - bp_r) * 0.16;
        let shimmer = (TAU * cycles * u).sin() * 0.5 * shimmer_mix;
        let mod_amp = 0.80 + 0.20 * (TAU * 2.0 * u).sin();
        buf[i * 2] = (bp_l * (1.0 - shimmer_mix) + shimmer) * mod_amp * gain;
        buf[i * 2 + 1] = (bp_r * (1.0 - shimmer_mix) + shimmer) * mod_amp * gain;
    }
    let xf = 1024.min(n / 4);
    for i in 0..xf {
        let w = i as f32 / xf as f32;
        let j = n - xf + i;
        buf[i * 2] = buf[i * 2] * w + buf[j * 2] * (1.0 - w);
        buf[i * 2 + 1] = buf[i * 2 + 1] * w + buf[j * 2 + 1] * (1.0 - w);
    }
    buf
}

pub fn generate_all(out_dir: &Path) -> Result<usize, String> {
    let dir = out_dir.join("audio/sfx");
    let clips: Vec<(&str, Vec<f32>)> = vec![
        ("laser_01", synth_sweep(0.16, 1380.0, 320.0, 0.10, 0.42, 1)),
        ("laser_02", synth_sweep(0.18, 1520.0, 290.0, 0.12, 0.42, 2)),
        ("laser_03", synth_sweep(0.15, 1240.0, 360.0, 0.08, 0.40, 3)),
        ("laser_hit_01", synth_sweep(0.11, 780.0, 180.0, 0.45, 0.35, 4)),
        ("laser_hit_02", synth_sweep(0.12, 860.0, 160.0, 0.48, 0.35, 5)),
        ("laser_hit_03", synth_sweep(0.10, 720.0, 200.0, 0.42, 0.34, 6)),
        ("cannon_01", synth_boom(0.32, 145.0, 0.16, 0.65, 7)),
        ("cannon_02", synth_boom(0.35, 132.0, 0.15, 0.65, 8)),
        ("cannon_03", synth_boom(0.30, 158.0, 0.18, 0.62, 9)),
        ("gun_01", synth_boom(0.10, 260.0, 0.35, 0.40, 10)),
        ("gun_02", synth_boom(0.11, 240.0, 0.32, 0.40, 11)),
        ("artillery_01", synth_boom(0.55, 95.0, 0.12, 0.78, 12)),
        ("artillery_02", synth_boom(0.58, 88.0, 0.11, 0.78, 13)),
        ("missile_01", synth_sweep(0.38, 420.0, 960.0, 0.68, 0.48, 14)),
        ("missile_02", synth_sweep(0.42, 380.0, 1040.0, 0.70, 0.48, 15)),
        ("shell_whiz_01", synth_sweep(0.24, 920.0, 380.0, 0.62, 0.30, 16)),
        ("shell_whiz_02", synth_sweep(0.26, 860.0, 340.0, 0.64, 0.30, 17)),
        ("explosion_01", synth_boom(0.70, 72.0, 0.14, 0.85, 18)),
        ("explosion_02", synth_boom(0.75, 65.0, 0.13, 0.85, 19)),
        ("explosion_03", synth_boom(0.65, 78.0, 0.16, 0.82, 20)),
        ("bot_death_01", synth_boom(0.28, 160.0, 0.24, 0.52, 21)),
        ("bot_death_02", synth_boom(0.30, 145.0, 0.22, 0.52, 22)),
        ("air_crash_01", synth_boom(0.52, 98.0, 0.20, 0.68, 23)),
        ("air_crash_02", synth_boom(0.56, 92.0, 0.18, 0.68, 24)),
        ("naval_death_01", synth_boom(0.85, 58.0, 0.10, 0.82, 25)),
        ("naval_death_02", synth_boom(0.90, 54.0, 0.09, 0.82, 26)),
        ("commander_death", synth_boom(1.85, 44.0, 0.09, 0.95, 27)),
        ("nuke_boom", synth_boom(2.40, 38.0, 0.08, 0.98, 28)),
        ("cmd_step_01", synth_boom(0.14, 82.0, 0.09, 0.36, 29)),
        ("cmd_step_02", synth_boom(0.15, 76.0, 0.09, 0.36, 30)),
        ("cmd_step_03", synth_boom(0.13, 88.0, 0.10, 0.34, 31)),
        ("built_unit", synth_chime(0.26, &[523.25, 659.25, 783.99], 0.34)),
        ("built_metal", synth_chime(0.32, &[392.0, 587.33, 783.99], 0.36)),
        ("built_energy", synth_chime(0.30, &[440.0, 659.25, 880.0], 0.34)),
        ("built_air", synth_chime(0.28, &[587.33, 880.0, 1174.66], 0.34)),
        ("build_beam", synth_airy_loop(1.2, 0.08, 1240.0, 0.08, 0.08, 32)),
        ("factory_build", synth_airy_loop(1.4, 0.06, 880.0, 0.04, 0.06, 33)),
        ("move_tank", synth_airy_loop(1.5, 0.05, 520.0, 0.0, 0.05, 34)),
        ("move_air", synth_airy_loop(1.3, 0.12, 960.0, 0.02, 0.06, 35)),
    ];
    let count = clips.len();
    for (name, data) in clips {
        write_wav(&dir.join(format!("{name}.wav")), &data)?;
    }
    Ok(count)
}
