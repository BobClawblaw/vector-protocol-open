//! Cinema-grade 100% original procedural 48 kHz stereo DSP sound synthesizer for Vector Protocol.
//!
//! Generates all 39 spatial SFX WAVs from scratch using state-variable resonant filters,
//! FM/subtractive multi-layer transient shaping, shrapnel Foley bursts, harmonic glass pads,
//! tube saturation, and multi-tap open-field stereo reverberation (zero third-party audio).

use std::f32::consts::TAU;
use std::path::Path;

const SR: u32 = 48_000;
const SR_F: f32 = 48_000.0;

struct Rng(u64);
impl Rng {
    fn next_f32(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let u = ((self.0 >> 40) as u32) as f32 / (1u32 << 24) as f32;
        u * 2.0 - 1.0
    }
    fn next_u01(&mut self) -> f32 {
        self.next_f32() * 0.5 + 0.5
    }
}

/// 2-pole Chamberlin State-Variable Resonant Filter (LP, BP, HP simultaneously).
#[derive(Default)]
struct Svf {
    low: f32,
    band: f32,
}

impl Svf {
    fn step(&mut self, input: f32, cutoff_hz: f32, q: f32) -> (f32, f32, f32) {
        let f = (2.0 * (std::f32::consts::PI * (cutoff_hz.clamp(25.0, 16_000.0) / SR_F)).sin())
            .min(0.95);
        let damp = (1.0 / q.max(0.55)).min(1.8);
        let high = input - self.low - damp * self.band;
        self.band += f * high;
        self.low += f * self.band;
        (self.low, self.band, high)
    }
}

fn sat(x: f32, drive: f32) -> f32 {
    (x * drive).tanh() / drive.tanh().max(0.1)
}

/// Apply authentic open-air battlefield stereo early-reflections & valley reverb tail.
fn apply_field_reverb(buf: &mut [f32], wet: f32, decay: f32) {
    if wet <= 0.001 {
        return;
    }
    let frames = buf.len() / 2;
    let mut rev = vec![0.0f32; buf.len()];
    // Asymmetric stereo early-reflection taps (in milliseconds) for wide cinematic space
    const TAPS_L: &[(f32, f32)] = &[
        (17.0, 0.42),
        (37.0, 0.34),
        (67.0, 0.28),
        (109.0, 0.22),
        (163.0, 0.16),
        (239.0, 0.11),
        (331.0, 0.07),
    ];
    const TAPS_R: &[(f32, f32)] = &[
        (23.0, 0.42),
        (43.0, 0.34),
        (79.0, 0.27),
        (127.0, 0.21),
        (181.0, 0.15),
        (257.0, 0.10),
        (353.0, 0.06),
    ];
    for &(ms, g) in TAPS_L {
        let d = (ms * 0.001 * SR_F) as usize;
        let atten = g * decay;
        for i in d..frames {
            rev[i * 2] += buf[(i - d) * 2] * atten;
        }
    }
    for &(ms, g) in TAPS_R {
        let d = (ms * 0.001 * SR_F) as usize;
        let atten = g * decay;
        for i in d..frames {
            rev[i * 2 + 1] += buf[(i - d) * 2 + 1] * atten;
        }
    }
    // Air-absorption low-pass on the reverb tail so echoes feel distant & natural
    let (mut lp_l, mut lp_r) = (0.0f32, 0.0f32);
    for i in 0..frames {
        lp_l += (rev[i * 2] - lp_l) * 0.14;
        lp_r += (rev[i * 2 + 1] - lp_r) * 0.14;
        buf[i * 2] = (buf[i * 2] + lp_l * wet).clamp(-0.98, 0.98);
        buf[i * 2 + 1] = (buf[i * 2 + 1] + lp_r * wet).clamp(-0.98, 0.98);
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

/// 3-layer sci-fi plasma / laser bolt: capacitor snap + resonant FM harmonic drop + air sear.
fn synth_laser(dur: f32, f_hi: f32, f_lo: f32, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let (mut ph_l, mut ph_r, mut fm_ph) = (0.0f32, 0.15f32, 0.0f32);
    let (mut fl, mut fr) = (Svf::default(), Svf::default());
    for i in 0..n {
        let t = i as f32 / SR_F;
        let u = i as f32 / n.max(1) as f32;
        // 1. Razor-sharp 7ms capacitor snap chirp
        let snap_env = (-t * 280.0).exp();
        let snap = (TAU * (4200.0 * (-t * 140.0).exp() + 480.0) * t).sin() * snap_env * 0.65;
        // 2. Punchy FM plasma core sweeping steeply downward
        let freq = f_lo + (f_hi - f_lo) * (-t * 22.0).exp();
        ph_l += TAU * freq / SR_F;
        ph_r += TAU * (freq * 1.008) / SR_F;
        fm_ph += TAU * (freq * 2.41) / SR_F;
        let fm_idx = 2.4 * (1.0 - u).powf(1.6);
        let core_l = (ph_l + fm_ph.sin() * fm_idx).sin() + 0.35 * (ph_l * 2.0).sin();
        let core_r = (ph_r + fm_ph.sin() * fm_idx).sin() + 0.35 * (ph_r * 2.0).sin();
        // 3. Ionized air sizzle bandpass noise
        let (_, sear_l, _) = fl.step(rng.next_f32(), 2800.0 * (1.0 - u * 0.5), 1.8);
        let (_, sear_r, _) = fr.step(rng.next_f32(), 2900.0 * (1.0 - u * 0.5), 1.8);
        let env = (t / 0.0025).min(1.0) * (1.0 - u).powf(2.1);
        buf[i * 2] = sat((snap + core_l * 0.62 + sear_l * 0.38) * env, 1.55) * gain;
        buf[i * 2 + 1] = sat((snap + core_r * 0.62 + sear_r * 0.38) * env, 1.55) * gain;
    }
    apply_field_reverb(&mut buf, 0.24, 0.55);
    buf
}

/// Metallic armor plasma impact: resonant inharmonic ricochet ping + sear crackle.
fn synth_laser_hit(dur: f32, pitch: f32, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let (mut fl, mut fr) = (Svf::default(), Svf::default());
    for i in 0..n {
        let t = i as f32 / SR_F;
        let u = i as f32 / n.max(1) as f32;
        let ping_env = (-t * 48.0).exp();
        let p1 = (TAU * pitch * t).sin();
        let p2 = (TAU * pitch * 1.618 * t).sin() * 0.6;
        let p3 = (TAU * pitch * 2.74 * t).sin() * 0.35;
        let (_, crack_l, _) = fl.step(rng.next_f32(), 3200.0 - u * 1800.0, 2.2);
        let (_, crack_r, _) = fr.step(rng.next_f32(), 3400.0 - u * 1800.0, 2.2);
        let env = (t / 0.0015).min(1.0) * (1.0 - u).powf(1.8);
        buf[i * 2] = sat(((p1 + p2 + p3) * 0.38 * ping_env + crack_l * 0.72) * env, 1.8) * gain;
        buf[i * 2 + 1] = sat(((p1 + p2 * 0.9 + p3) * 0.38 * ping_env + crack_r * 0.72) * env, 1.8) * gain;
    }
    buf
}

/// Crisp kinetic autocannon / machinegun round: mechanical bolt clack + mid-punch + muzzle snap.
fn synth_autocannon(dur: f32, base_f: f32, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let (mut fl, mut fr) = (Svf::default(), Svf::default());
    let mut ph = 0.0f32;
    for i in 0..n {
        let t = i as f32 / SR_F;
        let u = i as f32 / n.max(1) as f32;
        let f = base_f * (-t * 36.0).exp() + 58.0;
        ph += TAU * f / SR_F;
        let thump = ph.sin() * (-t * 32.0).exp() * 0.75;
        let clack = (TAU * 1950.0 * t).sin() * (-t * 220.0).exp() * 0.45;
        let (_, crack_l, _) = fl.step(rng.next_f32(), 2200.0 * (-t * 14.0).exp() + 420.0, 1.1);
        let (_, crack_r, _) = fr.step(rng.next_f32(), 2300.0 * (-t * 14.0).exp() + 420.0, 1.1);
        let env = (t / 0.0012).min(1.0) * (1.0 - u).powf(1.7);
        buf[i * 2] = sat((thump + clack + crack_l * 1.15) * env, 2.2) * gain;
        buf[i * 2 + 1] = sat((thump + clack + crack_r * 1.15) * env, 2.2) * gain;
    }
    apply_field_reverb(&mut buf, 0.20, 0.48);
    buf
}

/// Monumental heavy tank cannon / siege artillery blast:
/// breech crack + chest-thumping sub punch + barrel resonance + wide valley echo!
fn synth_cannon(dur: f32, sub_hi: f32, sub_lo: f32, reverb_wet: f32, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let (mut fl, mut fr) = (Svf::default(), Svf::default());
    let mut ph = 0.0f32;
    for i in 0..n {
        let t = i as f32 / SR_F;
        let u = i as f32 / n.max(1) as f32;
        // 1. Supersonic 6ms muzzle crack transient
        let crack = rng.next_f32() * (-t * 190.0).exp() * 1.35;
        // 2. Deep exponential sub-bass punch
        let f = sub_lo + (sub_hi - sub_lo) * (-t * 15.0).exp();
        ph += TAU * f / SR_F;
        let sub = ph.sin() * (-t * 6.5).exp() * 0.92;
        // 3. Brief armored barrel metallic ring
        let ring = ((TAU * 315.0 * t).sin() + 0.5 * (TAU * 488.0 * t).sin()) * (-t * 42.0).exp() * 0.22;
        // 4. Sweeping low-passed pressure blast wave
        let cut = 1800.0 * (-t * 9.5).exp() + 140.0;
        let (lp_l, _, _) = fl.step(rng.next_f32(), cut, 0.95);
        let (lp_r, _, _) = fr.step(rng.next_f32(), cut * 1.03, 0.95);
        let blast_env = (t / 0.002).min(1.0) * (1.0 - u).powf(2.0);
        let l = sat(crack + sub + ring + lp_l * 1.65 * blast_env, 2.35) * gain;
        let r = sat(crack + sub + ring + lp_r * 1.65 * blast_env, 2.35) * gain;
        buf[i * 2] = l;
        buf[i * 2 + 1] = r;
    }
    apply_field_reverb(&mut buf, reverb_wet, 0.78);
    buf
}

/// Pressurized missile ignition: launch-tube THWUMP blooming into sweeping rocket-flame WHOOSH!
fn synth_missile(dur: f32, pitch_scale: f32, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let (mut fl, mut fr) = (Svf::default(), Svf::default());
    let mut ph = 0.0f32;
    for i in 0..n {
        let t = i as f32 / SR_F;
        let u = i as f32 / n.max(1) as f32;
        // Tube pop thump in first 35ms
        let f_pop = (170.0 * (-t * 28.0).exp() + 55.0) * pitch_scale;
        ph += TAU * f_pop / SR_F;
        let thwump = ph.sin() * (-t * 26.0).exp() * 0.62;
        // Sweeping resonant jet thruster flame roar
        let sweep = (650.0 + 2300.0 * (u * std::f32::consts::PI).sin()) * pitch_scale;
        let (_, bp_l, hp_l) = fl.step(rng.next_f32(), sweep, 1.45);
        let (_, bp_r, hp_r) = fr.step(rng.next_f32(), sweep * 1.05, 1.45);
        let flame_env = (t / 0.025).min(1.0) * (1.0 - u).powf(1.35);
        let sizzle = (hp_l * 0.22 + bp_l * 1.15) * flame_env;
        let sizzle_r = (hp_r * 0.22 + bp_r * 1.15) * flame_env;
        buf[i * 2] = sat(thwump + sizzle, 1.65) * gain;
        buf[i * 2 + 1] = sat(thwump + sizzle_r, 1.65) * gain;
    }
    apply_field_reverb(&mut buf, 0.26, 0.62);
    buf
}

/// Stereo Doppler shell flyby whistle.
fn synth_whiz(dur: f32, f_hi: f32, f_lo: f32, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let (mut fl, mut fr) = (Svf::default(), Svf::default());
    for i in 0..n {
        let u = i as f32 / n.max(1) as f32;
        let freq = f_hi * (f_lo / f_hi).powf(u);
        let env = (u * std::f32::consts::PI).sin().powf(1.3);
        let (_, b_l, _) = fl.step(rng.next_f32(), freq, 3.8);
        let (_, b_r, _) = fr.step(rng.next_f32(), freq * 1.02, 3.8);
        // Smooth L->R pan sweep across stereo field
        let pan_l = (1.0 - u * 0.65).sqrt();
        let pan_r = (0.35 + u * 0.65).sqrt();
        buf[i * 2] = b_l * env * pan_l * gain;
        buf[i * 2 + 1] = b_r * env * pan_r * gain;
    }
    buf
}

#[derive(Clone, Copy)]
enum BlastStyle {
    Standard,
    BotMetal,
    AirCrash,
    NavalSplash,
}

/// 4-layer theatrical battlefield explosion:
/// shockwave crack + deep sub drop + roaring fireball + metallic shrapnel Foley + valley reverb!
fn synth_explosion(dur: f32, sub_f: f32, style: BlastStyle, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let (mut fl, mut fr) = (Svf::default(), Svf::default());
    let (mut sl, mut sr) = (Svf::default(), Svf::default());
    let mut ph = 0.0f32;
    let mut whine_ph = 0.0f32;

    // Pre-schedule 6..11 crisp random metallic shrapnel / debris bursts after detonation
    let num_debris = match style {
        BlastStyle::BotMetal => 9,
        BlastStyle::Standard => 7,
        BlastStyle::AirCrash => 10,
        BlastStyle::NavalSplash => 4,
    };
    let mut debris: Vec<(f32, f32, f32, f32)> = Vec::new();
    for _ in 0..num_debris {
        let t0 = 0.03 + rng.next_u01() * (dur * 0.55);
        let f_res = 900.0 + rng.next_u01() * 2800.0;
        let pan = rng.next_f32();
        let amp = 0.14 + rng.next_u01() * 0.24;
        debris.push((t0, f_res, pan, amp));
    }

    for i in 0..n {
        let t = i as f32 / SR_F;
        let u = i as f32 / n.max(1) as f32;
        // 1. Blinding initial shockwave crack
        let crack = rng.next_f32() * (-t * 165.0).exp() * 1.4;
        // 2. Massive chest-rattling sub-bass pressure drop
        let f_sub = (sub_f * (-t * 6.5).exp() + 26.0).max(24.0);
        ph += TAU * f_sub / SR_F;
        let sub = ph.sin() * (-t * 3.8).exp() * 0.96;
        // 3. Roaring saturated fireball rumble (cutoff sweeps from 2.4k -> 110 Hz)
        let cut = 2400.0 * (-t * 5.8).exp() + 115.0;
        let (lp_l, _, _) = fl.step(rng.next_f32(), cut, 0.9);
        let (lp_r, _, _) = fr.step(rng.next_f32(), cut * 1.04, 0.9);
        let fire_env = (t / 0.004).min(1.0) * (1.0 - u).powf(1.85);
        let mut l = crack + sub + lp_l * 1.75 * fire_env;
        let mut r = crack + sub + lp_r * 1.75 * fire_env;

        // 4. Class-specific signature Foley layers!
        match style {
            BlastStyle::BotMetal => {
                // Crisp servo electric-arc short + armor crunch
                let zap = (TAU * (1800.0 * (-t * 18.0).exp() + 320.0) * t).sin() * (-t * 28.0).exp() * 0.35;
                l += zap;
                r -= zap * 0.8;
            }
            BlastStyle::AirCrash => {
                // Descending jet turbine scream into fiery hull breakup
                let wf = 1150.0 * (-t * 4.5).exp() + 140.0;
                whine_ph += TAU * wf / SR_F;
                let w = whine_ph.sin() * (-t * 5.2).exp() * 0.28;
                l += w;
                r += w * 0.9;
            }
            BlastStyle::NavalSplash => {
                // Heavy rushing water-column plume splash (0.08s .. dur)
                let sp_env = ((t - 0.05).max(0.0) / 0.08).min(1.0) * (1.0 - u).powf(1.3);
                let (_, bp_l, _) = sl.step(rng.next_f32(), 950.0 + 600.0 * (1.0 - u), 0.75);
                let (_, bp_r, _) = sr.step(rng.next_f32(), 1020.0 + 600.0 * (1.0 - u), 0.75);
                l += bp_l * sp_env * 0.95;
                r += bp_r * sp_env * 0.95;
            }
            BlastStyle::Standard => {}
        }

        // 5. Shrapnel & debris micro-impacts across stereo field
        for &(t0, f_res, pan, amp) in &debris {
            let dt = t - t0;
            if dt >= 0.0 && dt < 0.06 {
                let d_env = (-dt * 85.0).exp();
                let ping = ((TAU * f_res * dt).sin() * 0.55 + rng.next_f32() * 0.45) * d_env * amp;
                l += ping * ((1.0 - pan) * 0.5).sqrt();
                r += ping * ((1.0 + pan) * 0.5).sqrt();
            }
        }

        buf[i * 2] = sat(l, 2.15) * gain;
        buf[i * 2 + 1] = sat(r, 2.15) * gain;
    }
    apply_field_reverb(&mut buf, 0.44, 0.85);
    buf
}

/// Iconic Hollywood seismic detonation for Commander Death & Strategic Nukes:
/// 45ms vacuum implosion suck -> earth-shattering bass drop -> roaring plasma storm -> valley thunder!
fn synth_seismic_cataclysm(dur: f32, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let (mut fl, mut fr) = (Svf::default(), Svf::default());
    let mut ph = 0.0f32;
    let mut sub2_ph = 0.0f32;
    let drop_t = 0.055f32;

    for i in 0..n {
        let t = i as f32 / SR_F;
        if t < drop_t {
            // Brief vacuum-implosion reverse-suck building right before detonation!
            let k = t / drop_t;
            let f = 140.0 + 780.0 * k * k;
            ph += TAU * f / SR_F;
            let suck = (ph.sin() * 0.4 + rng.next_f32() * 0.35) * k * k * 0.48;
            buf[i * 2] = suck * gain;
            buf[i * 2 + 1] = suck * gain;
            continue;
        }
        let dt = t - drop_t;
        let u = (dt / (dur - drop_t).max(0.1)).clamp(0.0, 1.0);
        // Blinding detonation crack + tectonic sub-harmonic drop (86 -> 22 Hz)
        let crack = rng.next_f32() * (-dt * 95.0).exp() * 1.6;
        let f1 = 22.0 + 68.0 * (-dt * 3.8).exp();
        let f2 = 44.0 + 130.0 * (-dt * 5.2).exp();
        ph += TAU * f1 / SR_F;
        sub2_ph += TAU * f2 / SR_F;
        let sub = (ph.sin() * 0.85 + sub2_ph.sin() * 0.45) * (-dt * 1.45).exp();
        // Roaring multi-octave fireball & shockwave rumble
        let cut = 3200.0 * (-dt * 2.8).exp() + 95.0;
        let (lp_l, _, _) = fl.step(rng.next_f32(), cut, 0.85);
        let (lp_r, _, _) = fr.step(rng.next_f32(), cut * 1.05, 0.85);
        let env = (dt / 0.003).min(1.0) * (1.0 - u).powf(1.55);
        // Secondary cascading plasma crackles
        let sec = if dt > 0.18 && dt < 1.1 {
            let p = ((dt * 11.0).sin() > 0.85) as u32 as f32;
            rng.next_f32() * p * 0.32 * (1.0 - u)
        } else {
            0.0
        };
        buf[i * 2] = sat(crack + sub + (lp_l * 1.85 + sec) * env, 2.3) * gain;
        buf[i * 2 + 1] = sat(crack + sub + (lp_r * 1.85 - sec * 0.8) * env, 2.3) * gain;
    }
    apply_field_reverb(&mut buf, 0.62, 0.92);
    buf
}

/// Weighty mechanical walker footstep: hydraulic servo tick + earth thud + gravel crunch.
fn synth_mech_step(dur: f32, pitch: f32, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let mut fl = Svf::default();
    let mut ph = 0.0f32;
    for i in 0..n {
        let t = i as f32 / SR_F;
        let u = i as f32 / n.max(1) as f32;
        let f = pitch * (-t * 28.0).exp() + 34.0;
        ph += TAU * f / SR_F;
        let thud = ph.sin() * (-t * 24.0).exp() * 0.85;
        let servo = (TAU * (460.0 - 180.0 * u) * t).sin() * (-t * 55.0).exp() * 0.14;
        let (_, crunch, _) = fl.step(rng.next_f32(), 1100.0, 0.9);
        let crunch_env = (t / 0.005).min(1.0) * (-t * 30.0).exp();
        let s = sat(thud + servo + crunch * crunch_env * 0.42, 1.4) * gain;
        buf[i * 2] = s;
        buf[i * 2 + 1] = s * 0.96;
    }
    buf
}

/// Futuristic shimmering sci-fi glass/FM build completion chord (warm & refined, zero dry beep).
fn synth_scifi_chord(dur: f32, freqs: &[f32], gain: f32) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    for i in 0..n {
        let t = i as f32 / SR_F;
        let u = i as f32 / n.max(1) as f32;
        let env = (t / 0.012).min(1.0) * (1.0 - u).powf(2.0);
        let bell = (-t * 14.0).exp();
        let (mut l, mut r) = (0.0f32, 0.0f32);
        for (k, &f) in freqs.iter().enumerate() {
            let det = 1.0 + (k as f32 + 1.0) * 0.0035;
            let fm = (TAU * f * 2.0 * t).sin() * 0.45 * bell;
            l += (TAU * f * t + fm).sin() + 0.18 * (TAU * f * 2.0 * t).sin() * bell;
            r += (TAU * f * det * t + fm).sin() + 0.18 * (TAU * f * 2.0 * det * t).sin() * bell;
        }
        let scale = env * gain / freqs.len().max(1) as f32;
        buf[i * 2] = l * scale;
        buf[i * 2 + 1] = r * scale;
    }
    apply_field_reverb(&mut buf, 0.36, 0.72);
    buf
}

/// Crisp electric nano-lathe welding crackle loop (high-passed >500 Hz, ZERO low hum!).
fn synth_weld_crackle_loop(dur: f32, spark_rate: f32, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let (mut fl, mut fr) = (Svf::default(), Svf::default());
    for i in 0..n {
        let u = i as f32 / n as f32;
        let nl = rng.next_f32();
        let nr = rng.next_f32();
        let (_, bp_l, hp_l) = fl.step(nl, 2400.0 + 900.0 * (TAU * 3.0 * u).sin(), 1.6);
        let (_, bp_r, hp_r) = fr.step(nr, 2600.0 + 900.0 * (TAU * 3.0 * u + 1.1).sin(), 1.6);
        // Tiny crisp electric arc micro-pops
        let pop_l = if rng.next_u01() > (1.0 - spark_rate) { rng.next_f32() * 1.4 } else { 0.0 };
        let pop_r = if rng.next_u01() > (1.0 - spark_rate) { rng.next_f32() * 1.4 } else { 0.0 };
        let mod_a = 0.72 + 0.28 * (TAU * 2.0 * u).sin();
        buf[i * 2] = (bp_l * 0.45 + hp_l * 0.22 + pop_l * 0.35) * mod_a * gain;
        buf[i * 2 + 1] = (bp_r * 0.45 + hp_r * 0.22 + pop_r * 0.35) * mod_a * gain;
    }
    crossfade_loop(&mut buf);
    buf
}

/// High-passed airy mechanical/turbine texture loop (ZERO bass drone hum!).
fn synth_airy_loop(dur: f32, center_hz: f32, q: f32, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let (mut fl, mut fr) = (Svf::default(), Svf::default());
    for i in 0..n {
        let u = i as f32 / n as f32;
        let (_, bp_l, _) = fl.step(rng.next_f32(), center_hz * (0.92 + 0.16 * (TAU * 2.0 * u).sin()), q);
        let (_, bp_r, _) = fr.step(rng.next_f32(), center_hz * (0.94 + 0.14 * (TAU * 2.0 * u + 0.8).sin()), q);
        buf[i * 2] = bp_l * gain;
        buf[i * 2 + 1] = bp_r * gain;
    }
    crossfade_loop(&mut buf);
    buf
}

fn crossfade_loop(buf: &mut [f32]) {
    let n = buf.len() / 2;
    let xf = 1536.min(n / 4);
    for i in 0..xf {
        let w = i as f32 / xf as f32;
        let j = n - xf + i;
        buf[i * 2] = buf[i * 2] * w + buf[j * 2] * (1.0 - w);
        buf[i * 2 + 1] = buf[i * 2 + 1] * w + buf[j * 2 + 1] * (1.0 - w);
    }
}

/// Hyper-velocity electromagnetic sniper railgun: supersonic whip crack + metallic rail ring + bass punch!
fn synth_railgun(dur: f32, pitch: f32, gain: f32, seed: u64) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let mut rng = Rng(seed);
    let (mut fl, mut fr) = (Svf::default(), Svf::default());
    let (mut ph_sub, mut ph_em) = (0.0f32, 0.0f32);
    for i in 0..n {
        let t = i as f32 / SR_F;
        let u = i as f32 / n.max(1) as f32;
        // 1. Blinding supersonic electromagnetic snap
        let snap = rng.next_f32() * (-t * 240.0).exp() * 1.5;
        // 2. High-voltage coil discharge chirp (3.8k -> 180 Hz)
        let f_em = (3800.0 * (-t * 32.0).exp() + 180.0) * pitch;
        ph_em += TAU * f_em / SR_F;
        let buzz = (ph_em.sin() + 0.5 * (ph_em * 3.0).sin()) * (-t * 14.0).exp() * 0.55;
        // 3. Chest-thumping kinetic recoil sub-kick
        let f_sub = (180.0 * (-t * 18.0).exp() + 42.0) * pitch;
        ph_sub += TAU * f_sub / SR_F;
        let sub = ph_sub.sin() * (-t * 10.0).exp() * 0.78;
        // 4. Metallic rail overtone ring + ionized air crackle
        let ring = (TAU * 1640.0 * pitch * t).sin() * (-t * 22.0).exp() * 0.25;
        let (_, crack_l, _) = fl.step(rng.next_f32(), 4200.0 * (1.0 - u * 0.6), 2.1);
        let (_, crack_r, _) = fr.step(rng.next_f32(), 4400.0 * (1.0 - u * 0.6), 2.1);
        let env = (t / 0.0015).min(1.0) * (1.0 - u).powf(1.8);
        buf[i * 2] = sat((snap + buzz + sub + ring + crack_l * 0.65) * env, 2.0) * gain;
        buf[i * 2 + 1] = sat((snap + buzz + sub + ring * 0.92 + crack_r * 0.65) * env, 2.0) * gain;
    }
    apply_field_reverb(&mut buf, 0.34, 0.68);
    buf
}

/// Futuristic orbital Uplink capture stinger: ascending crystalline fifth + warm sub lock-on.
fn synth_uplink_capture(dur: f32, gain: f32) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let notes: &[(f32, f32)] = &[(0.0, 392.0), (0.09, 587.33), (0.18, 783.99), (0.27, 1174.66)];
    for i in 0..n {
        let t = i as f32 / SR_F;
        let (mut l, mut r) = (0.0f32, 0.0f32);
        for &(t0, f) in notes {
            let dt = t - t0;
            if dt >= 0.0 {
                let e = (dt / 0.012).min(1.0) * (-dt * 3.8).exp();
                let fm = (TAU * f * 2.0 * dt).sin() * 0.55 * (-dt * 12.0).exp();
                l += (TAU * f * dt + fm).sin() * e * 0.36;
                r += (TAU * f * 1.004 * dt + fm).sin() * e * 0.36;
            }
        }
        let sub = (TAU * 98.0 * t).sin() * (t / 0.02).min(1.0) * (-t * 4.2).exp() * 0.35;
        buf[i * 2] = (l + sub) * gain;
        buf[i * 2 + 1] = (r + sub) * gain;
    }
    apply_field_reverb(&mut buf, 0.45, 0.80);
    buf
}

/// Refined dual-pulse tactical sonar warning when a Commander takes critical fire.
fn synth_cmd_alert(dur: f32, gain: f32) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    for i in 0..n {
        let t = i as f32 / SR_F;
        let p1 = if t < 0.24 { (t / 0.012).min(1.0) * (-t * 11.0).exp() } else { 0.0 };
        let t2 = t - 0.26;
        let p2 = if t2 >= 0.0 { (t2 / 0.012).min(1.0) * (-t2 * 9.0).exp() } else { 0.0 };
        let env = (p1 + p2).min(1.0);
        let s_l = ((TAU * 520.0 * t).sin() * 0.65 + (TAU * 780.0 * t).sin() * 0.35) * env * gain;
        let s_r = ((TAU * 522.0 * t).sin() * 0.65 + (TAU * 783.0 * t).sin() * 0.35) * env * gain;
        buf[i * 2] = s_l;
        buf[i * 2 + 1] = s_r;
    }
    apply_field_reverb(&mut buf, 0.35, 0.68);
    buf
}

/// Warm cinematic sci-fi synth-brass & crystalline glass resolution chord on Victory.
fn synth_victory_fanfare(dur: f32, gain: f32) -> Vec<f32> {
    let n = (dur * SR_F) as usize;
    let mut buf = vec![0.0f32; n * 2];
    let chord: &[f32] = &[196.0, 293.66, 392.0, 493.88, 587.33, 783.99];
    for i in 0..n {
        let t = i as f32 / SR_F;
        let u = i as f32 / n.max(1) as f32;
        let env = (t / 0.14).min(1.0) * (1.0 - u).powf(1.65);
        let (mut l, mut r) = (0.0f32, 0.0f32);
        for (k, &f) in chord.iter().enumerate() {
            let det = 1.0 + (k as f32 - 2.5) * 0.0028;
            let warm = (TAU * f * t).sin() + 0.28 * (TAU * f * 2.0 * t).sin() * (-t * 1.4).exp();
            let warm_r = (TAU * f * det * t).sin() + 0.28 * (TAU * f * det * 2.0 * t).sin() * (-t * 1.4).exp();
            l += warm;
            r += warm_r;
        }
        let sc = env * gain / chord.len() as f32;
        buf[i * 2] = sat(l * sc, 1.35);
        buf[i * 2 + 1] = sat(r * sc, 1.35);
    }
    apply_field_reverb(&mut buf, 0.52, 0.88);
    buf
}

pub fn generate_all(out_dir: &Path) -> Result<usize, String> {
    let dir = out_dir.join("audio/sfx");
    let clips: Vec<(&str, Vec<f32>)> = vec![
        // Sci-fi plasma / laser fire
        ("laser_01", synth_laser(0.22, 1680.0, 220.0, 0.56, 1)),
        ("laser_02", synth_laser(0.24, 1840.0, 195.0, 0.56, 2)),
        ("laser_03", synth_laser(0.20, 1520.0, 245.0, 0.54, 3)),
        // Electromagnetic sniper railguns!
        ("railgun_01", synth_railgun(0.46, 1.00, 0.78, 41)),
        ("railgun_02", synth_railgun(0.48, 0.93, 0.78, 42)),
        // Metallic plasma ricochet hits
        ("laser_hit_01", synth_laser_hit(0.16, 1320.0, 0.44, 4)),
        ("laser_hit_02", synth_laser_hit(0.18, 1510.0, 0.44, 5)),
        ("laser_hit_03", synth_laser_hit(0.15, 1180.0, 0.42, 6)),
        // Heavy tank cannons with punch & valley echo
        ("cannon_01", synth_cannon(0.62, 148.0, 36.0, 0.42, 0.84, 7)),
        ("cannon_02", synth_cannon(0.66, 134.0, 33.0, 0.44, 0.84, 8)),
        ("cannon_03", synth_cannon(0.58, 162.0, 38.0, 0.40, 0.82, 9)),
        // Snappy kinetic autocannons
        ("gun_01", synth_autocannon(0.15, 240.0, 0.54, 10)),
        ("gun_02", synth_autocannon(0.16, 215.0, 0.54, 11)),
        // Thunderous siege artillery howitzers
        ("artillery_01", synth_cannon(1.05, 108.0, 27.0, 0.58, 0.92, 12)),
        ("artillery_02", synth_cannon(1.12, 98.0, 25.0, 0.60, 0.92, 13)),
        // Pressurized missile launches (thwump + rocket whoosh)
        ("missile_01", synth_missile(0.52, 1.00, 0.64, 14)),
        ("missile_02", synth_missile(0.56, 0.92, 0.64, 15)),
        // Stereo Doppler shell flybys
        ("shell_whiz_01", synth_whiz(0.32, 1480.0, 380.0, 0.36, 16)),
        ("shell_whiz_02", synth_whiz(0.35, 1320.0, 340.0, 0.36, 17)),
        // Theatrical multi-layer explosions with shrapnel & reverb
        ("explosion_01", synth_explosion(1.05, 86.0, BlastStyle::Standard, 0.92, 18)),
        ("explosion_02", synth_explosion(1.15, 76.0, BlastStyle::Standard, 0.92, 19)),
        ("explosion_03", synth_explosion(0.95, 94.0, BlastStyle::Standard, 0.90, 20)),
        ("bot_death_01", synth_explosion(0.46, 135.0, BlastStyle::BotMetal, 0.68, 21)),
        ("bot_death_02", synth_explosion(0.50, 122.0, BlastStyle::BotMetal, 0.68, 22)),
        ("air_crash_01", synth_explosion(0.82, 92.0, BlastStyle::AirCrash, 0.80, 23)),
        ("air_crash_02", synth_explosion(0.88, 84.0, BlastStyle::AirCrash, 0.80, 24)),
        ("naval_death_01", synth_explosion(1.25, 64.0, BlastStyle::NavalSplash, 0.90, 25)),
        ("naval_death_02", synth_explosion(1.32, 58.0, BlastStyle::NavalSplash, 0.90, 26)),
        // Spine-tingling Hollywood seismic Commander & Nuclear detonations!
        ("commander_death", synth_seismic_cataclysm(2.65, 0.98, 27)),
        ("nuke_boom", synth_seismic_cataclysm(3.20, 0.98, 28)),
        // Weighty hydraulic walker footsteps
        ("cmd_step_01", synth_mech_step(0.18, 92.0, 0.44, 29)),
        ("cmd_step_02", synth_mech_step(0.19, 84.0, 0.44, 30)),
        ("cmd_step_03", synth_mech_step(0.17, 98.0, 0.42, 31)),
        // Shimmering sci-fi glass confirmation chords & tactical broadcast stingers
        ("built_unit", synth_scifi_chord(0.36, &[523.25, 659.25, 783.99, 1174.66], 0.34)),
        ("built_metal", synth_scifi_chord(0.42, &[392.00, 587.33, 783.99, 987.77], 0.36)),
        ("built_energy", synth_scifi_chord(0.40, &[440.00, 659.25, 880.00, 1318.51], 0.34)),
        ("built_air", synth_scifi_chord(0.38, &[587.33, 880.00, 1174.66, 1760.00], 0.34)),
        ("uplink_capture", synth_uplink_capture(0.95, 0.42)),
        ("cmd_alert", synth_cmd_alert(0.75, 0.46)),
        ("victory_fanfare", synth_victory_fanfare(2.40, 0.54)),
        // Crisp high-passed ambient Foley loops (ZERO bass hum!)
        ("build_beam", synth_weld_crackle_loop(1.4, 0.0035, 0.11, 32)),
        ("factory_build", synth_weld_crackle_loop(1.6, 0.0018, 0.075, 33)),
        ("move_tank", synth_airy_loop(1.5, 580.0, 1.2, 0.055, 34)),
        ("move_air", synth_airy_loop(1.4, 1450.0, 1.1, 0.075, 35)),
        ("ambient_wind", synth_airy_loop(2.4, 920.0, 0.85, 0.025, 36)),
    ];
    let count = clips.len();
    for (name, data) in clips {
        write_wav(&dir.join(format!("{name}.wav")), &data)?;
    }
    Ok(count)
}
