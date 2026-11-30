//! 100% original procedural PNG texture, skybox, FX particle, strategic icon,
//! and application icon generator for Vector Protocol.

use std::path::Path;

fn hash2(x: i32, y: i32, salt: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9e37_79b9)
        ^ (y as u32).wrapping_mul(0x85eb_ca6b)
        ^ salt.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Seamless tileable value noise on a periodic integer grid of size `period`.
fn tile_noise(u: f32, v: f32, period: i32, salt: u32) -> f32 {
    let x = u * period as f32;
    let y = v * period as f32;
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let at = |ix: i32, iy: i32| hash2(ix.rem_euclid(period), iy.rem_euclid(period), salt);
    let a = at(x0, y0);
    let b = at(x0 + 1, y0);
    let c = at(x0, y0 + 1);
    let d = at(x0 + 1, y0 + 1);
    let top = a + (b - a) * sx;
    let bot = c + (d - c) * sx;
    top + (bot - top) * sy
}

fn tile_fbm(u: f32, v: f32, base_p: i32, octaves: u32, salt: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut p) = (0.0, 1.0, 0.0, base_p);
    for o in 0..octaves {
        sum += tile_noise(u, v, p, salt + o * 73) * amp;
        norm += amp;
        amp *= 0.5;
        p *= 2;
    }
    sum / norm
}

fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).map_err(|e| format!("mkdir {}: {e}", p.display()))?;
    }
    let f = std::fs::File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(f, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wtr = enc.write_header().map_err(|e| format!("png header: {e}"))?;
    wtr.write_image_data(rgba).map_err(|e| format!("png data: {e}"))
}

fn byte(x: f32) -> u8 {
    (x.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Generate a pair of seamless 512x512 tileable diffuse + tangent-space normal maps
/// using multi-octave FBM, ridged rock strata, and organic micro-detail.
fn gen_terrain_pair(
    dir: &Path,
    name: &str,
    c0: [f32; 3],
    c1: [f32; 3],
    salt: u32,
    bump: f32,
) -> Result<(), String> {
    let sz = 512u32;
    let mut heights = vec![0.0f32; (sz * sz) as usize];
    let mut diff = vec![0u8; (sz * sz * 4) as usize];
    // Subtle warm/cool third accent tone for natural ecological depth
    let c_accent = [
        (c0[0] * 0.6 + c1[0] * 0.4 + 0.04).min(1.0),
        (c0[1] * 0.55 + c1[1] * 0.45 + 0.02).min(1.0),
        (c0[2] * 0.7 + c1[2] * 0.3).min(1.0),
    ];
    for y in 0..sz {
        let v = y as f32 / sz as f32;
        for x in 0..sz {
            let u = x as f32 / sz as f32;
            let macro_h = tile_fbm(u, v, 5, 4, salt);
            let ridge = 1.0 - (tile_fbm(u, v, 10, 3, salt + 311) * 2.0 - 1.0).abs();
            let micro = tile_fbm(u, v, 32, 3, salt + 901);
            let patch = tile_fbm(u, v, 8, 2, salt + 1777);
            let t = (macro_h * 0.50 + ridge * 0.24 + micro * 0.26).clamp(0.0, 1.0);
            heights[(y * sz + x) as usize] = t;
            let i = ((y * sz + x) * 4) as usize;
            let w_acc = ((patch - 0.52) * 2.2).clamp(0.0, 0.38);
            for k in 0..3 {
                let base = c0[k] + (c1[k] - c0[k]) * t;
                let col = base * (1.0 - w_acc) + c_accent[k] * w_acc;
                diff[i + k] = byte(col);
            }
            diff[i + 3] = 255;
        }
    }
    let mut norm = vec![0u8; (sz * sz * 4) as usize];
    let at = |ix: i32, iy: i32| {
        heights[(iy.rem_euclid(sz as i32) as u32 * sz + ix.rem_euclid(sz as i32) as u32) as usize]
    };
    let b_str = bump * 1.65;
    for y in 0..sz as i32 {
        for x in 0..sz as i32 {
            let dx = (at(x + 1, y) - at(x - 1, y)) * b_str;
            let dy = (at(x, y + 1) - at(x, y - 1)) * b_str;
            let len = (dx * dx + dy * dy + 1.0).sqrt();
            let i = ((y as u32 * sz + x as u32) * 4) as usize;
            norm[i] = byte((-dx / len) * 0.5 + 0.5);
            norm[i + 1] = byte((-dy / len) * 0.5 + 0.5);
            norm[i + 2] = byte((1.0 / len) * 0.5 + 0.5);
            norm[i + 3] = 255;
        }
    }
    write_png(&dir.join(format!("{name}_diffuse.png")), sz, sz, &diff)?;
    write_png(&dir.join(format!("{name}_normal.png")), sz, sz, &norm)?;
    Ok(())
}

fn gen_skybox(out_dir: &Path) -> Result<(), String> {
    let dir = out_dir.join("textures/terrain/sky");
    let sz = 512u32;
    for (fi, face) in ["px", "nx", "py", "ny", "pz", "nz"].iter().enumerate() {
        let mut px = vec![0u8; (sz * sz * 4) as usize];
        let salt = 4100 + fi as u32 * 97;
        for y in 0..sz {
            let v = y as f32 / sz as f32;
            for x in 0..sz {
                let u = x as f32 / sz as f32;
                let neb = tile_fbm(u, v, 3, 4, salt);
                let neb2 = tile_fbm(u, v, 5, 3, salt + 31);
                let band = (-(v - 0.5).powi(2) * 9.0).exp() * neb;
                let mut r = 0.010 + 0.055 * neb.powf(2.4) + 0.045 * band;
                let mut g = 0.016 + 0.068 * (neb * neb2).powf(1.8) + 0.030 * band;
                let mut b = 0.036 + 0.135 * neb2.powf(1.9) + 0.070 * band;
                let star = hash2(x as i32, y as i32, salt + 500);
                if star > 0.9984 {
                    let br = ((star - 0.9984) / 0.0016).powf(0.55);
                    let tint = hash2(x as i32, y as i32, salt + 811);
                    r += br * (0.85 + 0.15 * tint);
                    g += br * 0.94;
                    b += br * (1.0 - 0.15 * tint);
                }
                let i = ((y * sz + x) * 4) as usize;
                px[i] = byte(r);
                px[i + 1] = byte(g);
                px[i + 2] = byte(b);
                px[i + 3] = 255;
            }
        }
        write_png(&dir.join(format!("sky_{face}.png")), sz, sz, &px)?;
    }
    Ok(())
}

fn gen_effects(out_dir: &Path) -> Result<(), String> {
    let dir = out_dir.join("textures/effects");
    // 1. Water normal + water depth
    gen_terrain_pair(&dir, "water", [0.06, 0.22, 0.34], [0.14, 0.44, 0.56], 701, 4.0)?;
    // 2. Cloud noise (tileable 3-octave)
    let sz = 256u32;
    let mut cloud = vec![0u8; (sz * sz * 4) as usize];
    for y in 0..sz {
        for x in 0..sz {
            let c = tile_fbm(x as f32 / sz as f32, y as f32 / sz as f32, 4, 4, 809);
            let i = ((y * sz + x) * 4) as usize;
            let v = byte(c);
            cloud[i..i + 4].copy_from_slice(&[v, v, v, 255]);
        }
    }
    write_png(&dir.join("cloud_noise.png"), sz, sz, &cloud)?;

    // 3. Soft radial particle glow (`softdot.png`) and wispy smoke (`smoke.png`)
    let ps = 128u32;
    let mut dot = vec![0u8; (ps * ps * 4) as usize];
    let mut smoke = vec![0u8; (ps * ps * 4) as usize];
    let mut skirt = vec![0u8; (ps * ps * 4) as usize];
    let mut scorch_a = vec![0u8; (ps * ps * 4) as usize];
    let mut scorch_b = vec![0u8; (ps * ps * 4) as usize];
    let mut nuke_scorch = vec![0u8; (ps * ps * 4) as usize];
    let mut metal_decal = vec![0u8; (ps * ps * 4) as usize];
    for y in 0..ps {
        for x in 0..ps {
            let fx = (x as f32 + 0.5) / ps as f32 * 2.0 - 1.0;
            let fy = (y as f32 + 0.5) / ps as f32 * 2.0 - 1.0;
            let r = (fx * fx + fy * fy).sqrt();
            let n = tile_fbm(x as f32 / ps as f32, y as f32 / ps as f32, 5, 3, 913);
            let i = ((y * ps + x) * 4) as usize;

            // Softdot
            let a_dot = (1.0 - r).clamp(0.0, 1.0).powf(2.2);
            dot[i..i + 4].copy_from_slice(&[255, 255, 255, byte(a_dot)]);

            // Smoke puff
            let a_smk = ((1.0 - r * 1.05) * (0.55 + 0.65 * n)).clamp(0.0, 1.0).powf(1.3);
            let sv = byte(0.75 + 0.25 * n);
            smoke[i..i + 4].copy_from_slice(&[sv, sv, sv, byte(a_smk)]);

            // Structure base skirt pad
            let box_d = fx.abs().max(fy.abs());
            let a_sk = ((1.0 - box_d) * 3.0).clamp(0.0, 1.0) * 0.72;
            let grid = if (x % 16 == 0 || y % 16 == 0) && box_d < 0.85 { 55u8 } else { 32u8 };
            skirt[i..i + 4].copy_from_slice(&[grid, grid + 4, grid + 8, byte(a_sk)]);

            // Scorches
            let a_sc = ((1.0 - r * (0.85 + 0.35 * n)).clamp(0.0, 1.0)).powf(1.4);
            scorch_a[i..i + 4].copy_from_slice(&[18, 16, 14, byte(a_sc * 0.85)]);
            let n2 = tile_fbm(x as f32 / ps as f32, y as f32 / ps as f32, 6, 3, 991);
            let a_sc2 = ((1.0 - r * (0.8 + 0.4 * n2)).clamp(0.0, 1.0)).powf(1.5);
            scorch_b[i..i + 4].copy_from_slice(&[22, 18, 15, byte(a_sc2 * 0.85)]);
            let ring = (1.0 - ((r - 0.45).abs() * 4.5).clamp(0.0, 1.0)) * 0.5;
            nuke_scorch[i..i + 4].copy_from_slice(&[byte(0.08 + ring * 0.7), byte(0.06 + ring * 0.25), 14, byte(a_sc * 0.95)]);

            // Glowing metallic ore vent decal
            let outer = (1.0 - ((r - 0.70).abs() * 9.0)).clamp(0.0, 1.0);
            let inner = (1.0 - (r * 2.6)).clamp(0.0, 1.0);
            let disc = (1.0 - ((r - 0.45).max(0.0) * 3.0)).clamp(0.0, 1.0);
            let a_m = (outer.max(disc * 0.75)).clamp(0.0, 1.0);
            metal_decal[i] = byte(0.20 + 0.55 * outer + 0.65 * inner);
            metal_decal[i + 1] = byte(0.45 + 0.50 * outer + 0.55 * inner);
            metal_decal[i + 2] = byte(0.38 + 0.42 * outer + 0.45 * inner);
            metal_decal[i + 3] = byte(a_m);
        }
    }
    write_png(&dir.join("softdot.png"), ps, ps, &dot)?;
    write_png(&dir.join("smoke.png"), ps, ps, &smoke)?;
    write_png(&dir.join("skirt.png"), ps, ps, &skirt)?;
    write_png(&dir.join("scorch_a.png"), ps, ps, &scorch_a)?;
    write_png(&dir.join("scorch_b.png"), ps, ps, &scorch_b)?;
    write_png(&dir.join("nuke_scorch.png"), ps, ps, &nuke_scorch)?;
    write_png(&out_dir.join("textures/terrain/metal_decal.png"), ps, ps, &metal_decal)?;
    Ok(())
}

fn sd_box(px: f32, py: f32, bx: f32, by: f32) -> f32 {
    let dx = px.abs() - bx;
    let dy = py.abs() - by;
    (dx.max(0.0).hypot(dy.max(0.0))) + dx.max(dy).min(0.0)
}

fn sd_seg(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay).max(1e-6)).clamp(0.0, 1.0);
    (pax - bax * h).hypot(pay - bay * h)
}

fn sd_hex(px: f32, py: f32, r: f32) -> f32 {
    let ax = px.abs();
    let ay = py.abs();
    (ax * 0.8660254 + ay * 0.5).max(ay) - r
}

fn sd_tri_up(px: f32, py: f32, r: f32) -> f32 {
    // Upward pointing triangle (y negative is up in PNG coords)
    let x = px.abs();
    let y = -py;
    let d1 = y - r * 0.72;
    let d2 = x * 0.866 + (-y - r * 0.35) * 0.5 - r * 0.52;
    d1.max(d2).max(-y - r * 0.65)
}

/// Evaluate an anti-aliased signed distance field (negative inside) for 34 unique
/// tactical unit silhouettes so zoomed-out strategic view has zero generic boxes!
fn sd_strategic_icon(kind: &str, x: f32, y: f32) -> f32 {
    let r = x.hypot(y);
    let ax = x.abs();
    match kind {
        "commander" => {
            // Iconic 4-point winged command star + crown chevron
            let star = (ax + y.abs() - 0.68).max((ax * 0.5 + y.abs() * 0.5) - 0.50);
            let wing = sd_seg(ax, y, 0.16, 0.05, 0.78, -0.28) - 0.13;
            let spire = sd_seg(x, y, 0.0, -0.78, 0.0, 0.68) - 0.15;
            let core = r - 0.34;
            star.min(wing).min(spire).min(core)
        }
        "commander_cyan" => {
            // Exclusive Cyan Vanguard Aegis Crest:
            // Prestige outer ring + swept triple delta wings + crowned vertical command spear
            let outer_ring = (r - 0.86).abs() - 0.065;
            let shield = (ax * 0.92 + y.abs() * 0.62 - 0.52).max(y - 0.58);
            let wing_hi = sd_seg(ax, y, 0.14, -0.04, 0.82, -0.44) - 0.095;
            let wing_lo = sd_seg(ax, y, 0.14, 0.22, 0.68, -0.02) - 0.075;
            let spear = sd_seg(x, y, 0.0, -0.88, 0.0, 0.78) - 0.105;
            let crown = sd_seg(ax, y, 0.0, -0.86, 0.36, -0.52) - 0.07;
            outer_ring.min(shield).min(wing_hi).min(wing_lo).min(spear).min(crown)
        }
        "commander_amber" => {
            // Exclusive Amber Dominion Solaris Crest:
            // Notched imperial hex ring + twin horned predator blades + solar trident crown
            let hex_ring = (sd_hex(x, y, 0.85)).abs() - 0.068;
            let horn_l = sd_seg(ax, y, 0.22, -0.10, 0.76, -0.70) - 0.095;
            let blade = sd_seg(ax, y, 0.16, 0.28, 0.80, 0.02) - 0.085;
            let trident_c = sd_seg(x, y, 0.0, -0.84, 0.0, 0.72) - 0.115;
            let core_dia = (ax + (y - 0.06).abs()) - 0.44;
            let base_bar = sd_seg(ax, y, 0.0, 0.56, 0.46, 0.38) - 0.08;
            hex_ring.min(horn_l).min(blade).min(trident_c).min(core_dia).min(base_bar)
        }
        "factory_bot" | "factory_veh" | "factory_air" | "factory_sea" | "factory_adv" => {
            // Sleek chamfered hex-foundry frame + unique inner emblem
            let frame = sd_hex(x, y, 0.74).max(-sd_hex(x, y, 0.52));
            let base = sd_box(x, y - 0.54, 0.56, 0.12);
            let inner = match kind {
                "factory_bot" => {
                    let hd = (x.hypot(y + 0.20) - 0.14).min(sd_box(x, y - 0.04, 0.22, 0.14));
                    let lg = sd_seg(ax, y, 0.12, 0.10, 0.16, 0.36) - 0.06;
                    hd.min(lg)
                }
                "factory_veh" => {
                    let hull = sd_box(x, y - 0.06, 0.30, 0.20);
                    let bar = sd_seg(x, y, 0.0, -0.04, 0.0, -0.44) - 0.065;
                    hull.min(bar)
                }
                "factory_air" => {
                    let w = sd_seg(ax, y, 0.0, -0.28, 0.38, 0.22) - 0.09;
                    let f = sd_seg(x, y, 0.0, -0.38, 0.0, 0.30) - 0.07;
                    w.min(f)
                }
                "factory_sea" => {
                    let prow = sd_seg(ax, y, 0.0, -0.36, 0.24, 0.28) - 0.08;
                    let keel = sd_box(x, y - 0.12, 0.20, 0.16);
                    prow.min(keel)
                }
                _ => {
                    // T2 Advanced Factory: bold inner crown + twin chevrons
                    let c1 = sd_seg(ax, y, 0.0, -0.32, 0.36, -0.04) - 0.08;
                    let c2 = sd_seg(ax, y, 0.0, 0.02, 0.36, 0.30) - 0.08;
                    c1.min(c2)
                }
            };
            frame.min(base).min(inner)
        }
        "fabber" | "fabber_adv" => {
            // Crossed engineering pincer wrench + central core ring
            let ring = (r - 0.44).abs() - 0.11;
            let stem = sd_seg(x, y, -0.58, 0.58, 0.22, -0.22) - 0.11;
            let jaw = sd_seg(ax, y, 0.18, -0.18, 0.56, -0.56) - 0.09;
            let d = ring.min(stem).min(jaw);
            if kind == "fabber_adv" {
                d.min((r - 0.72).abs() - 0.06)
            } else {
                d
            }
        }
        "metal_extractor" | "metal_extractor_adv" => {
            // Hexagonal ore crystal + inner hollow drill core
            let hex = sd_hex(x, y, 0.70).max(-(r - 0.26));
            let dot = r - 0.13;
            let d = hex.min(dot);
            if kind == "metal_extractor_adv" {
                d.min((sd_hex(x, y, 0.84)).abs() - 0.05)
            } else {
                d
            }
        }
        "energy_plant" | "energy_plant_adv" => {
            // Crisp jagged high-voltage lightning bolt
            let s1 = sd_seg(x, y, 0.16, -0.74, -0.26, -0.02) - 0.12;
            let s2 = sd_seg(x, y, -0.26, -0.02, 0.24, 0.04) - 0.11;
            let s3 = sd_seg(x, y, 0.24, 0.04, -0.18, 0.74) - 0.12;
            let bolt = s1.min(s2).min(s3);
            if kind == "energy_plant_adv" {
                bolt.min((r - 0.74).abs() - 0.065)
            } else {
                bolt
            }
        }
        "radar" => {
            // Curved parabolic dish + twin sweeping signal wave arcs
            let stem = sd_seg(x, y, -0.45, 0.58, -0.12, 0.18) - 0.09;
            let dish = sd_seg(x, y, -0.48, -0.18, 0.12, 0.42) - 0.10;
            let a1 = if x > -0.15 && y < 0.20 { (r - 0.44).abs() - 0.065 } else { 1.0 };
            let a2 = if x > -0.10 && y < 0.15 { (r - 0.72).abs() - 0.065 } else { 1.0 };
            stem.min(dish).min(a1).min(a2)
        }
        "turret_laser" | "turret_heavy" => {
            // Armored octagonal bunker + twin forward gun barrels
            let base = sd_hex(x, y - 0.18, 0.44);
            let b1 = sd_seg(x, y, -0.18, 0.05, -0.18, -0.74) - 0.09;
            let b2 = sd_seg(x, y, 0.18, 0.05, 0.18, -0.74) - 0.09;
            let d = base.min(b1).min(b2);
            if kind == "turret_heavy" {
                d.min(sd_seg(x, y, 0.0, 0.0, 0.0, -0.80) - 0.10)
            } else {
                d
            }
        }
        "air_defense" => {
            // Upward twin AA chevrons + crosshairs
            let c1 = sd_seg(ax, y, 0.0, -0.68, 0.58, -0.05) - 0.11;
            let c2 = sd_seg(ax, y, 0.0, -0.16, 0.58, 0.48) - 0.11;
            let shaft = sd_seg(x, y, 0.0, -0.65, 0.0, 0.65) - 0.08;
            c1.min(c2).min(shaft)
        }
        "artillery" => {
            // Angled heavy siege cannon + parabolic blast arc
            let base = sd_box(x + 0.18, y - 0.44, 0.42, 0.16);
            let gun = sd_seg(x, y, -0.35, 0.35, 0.42, -0.45) - 0.13;
            let arc = if x > -0.1 && y < 0.0 { ((x - 0.45).hypot(y + 0.45) - 0.24).abs() - 0.06 } else { 1.0 };
            base.min(gun).min(arc)
        }
        "bot_assault" => {
            // Crisp bipedal assault mech silhouette (head + broad V-torso + twin legs)
            let head = x.hypot(y + 0.52) - 0.18;
            let torso = sd_box(x, y + 0.06, 0.36, 0.24);
            let sh = sd_seg(ax, y, 0.28, -0.14, 0.56, 0.12) - 0.10;
            let legs = sd_seg(ax, y, 0.18, 0.24, 0.30, 0.72) - 0.11;
            head.min(torso).min(sh).min(legs)
        }
        "bot_heavy" => {
            // Heavy armored T2 juggernaut mech with massive shoulder pods
            let head = x.hypot(y + 0.50) - 0.19;
            let torso = sd_box(x, y + 0.04, 0.46, 0.28);
            let pods = sd_box(ax - 0.52, y + 0.16, 0.18, 0.26);
            let legs = sd_seg(ax, y, 0.22, 0.26, 0.34, 0.74) - 0.14;
            head.min(torso).min(pods).min(legs)
        }
        "bot_sniper" => {
            // Sniper targeting reticle + long rail rifle
            let ring = (r - 0.54).abs() - 0.08;
            let hbar = sd_seg(x, y, -0.78, 0.0, 0.78, 0.0) - 0.065;
            let vbar = sd_seg(x, y, 0.0, -0.78, 0.0, 0.78) - 0.065;
            let dot = r - 0.16;
            ring.min(hbar).min(vbar).min(dot)
        }
        "bot_bomb" => {
            // Spiky 8-point volatile plasma detonation burst
            let a = y.atan2(x);
            let rad = 0.46 + 0.28 * (a * 6.0).cos().abs();
            r - rad
        }
        "tank_light" => {
            // Crisp top-down tank silhouette: twin tread pods + chamfered hull + turret + long barrel
            let treads = sd_box(ax - 0.42, y - 0.10, 0.16, 0.54);
            let hull = sd_box(x, y - 0.12, 0.34, 0.44);
            let turret = x.hypot(y - 0.08) - 0.24;
            let barrel = sd_seg(x, y, 0.0, 0.0, 0.0, -0.78) - 0.09;
            treads.min(hull).min(turret).min(barrel)
        }
        "tank_heavy" => {
            // Wide armored heavy battle tank with twin heavy barrels
            let treads = sd_box(ax - 0.52, y - 0.12, 0.18, 0.60);
            let hull = sd_box(x, y - 0.12, 0.42, 0.50);
            let turret = sd_hex(x, y - 0.08, 0.32);
            let b1 = sd_seg(x, y, -0.14, 0.0, -0.14, -0.80) - 0.085;
            let b2 = sd_seg(x, y, 0.14, 0.0, 0.14, -0.80) - 0.085;
            treads.min(hull).min(turret).min(b1).min(b2)
        }
        "tank_arty" => {
            // Tracked mobile siege artillery carriage + heavy elevated barrel
            let treads = sd_box(ax - 0.46, y - 0.20, 0.16, 0.50);
            let hull = sd_box(x, y - 0.24, 0.38, 0.38);
            let gun = sd_seg(x, y, 0.0, 0.22, 0.0, -0.80) - 0.14;
            treads.min(hull).min(gun)
        }
        "air_fighter" => {
            // Razor-sharp swept-wing jet interceptor silhouette!
            let fuse = sd_seg(x, y, 0.0, -0.78, 0.0, 0.66) - 0.11;
            let wings = sd_seg(ax, y, 0.04, -0.18, 0.76, 0.26) - 0.13;
            let tail = sd_seg(ax, y, 0.04, 0.42, 0.36, 0.68) - 0.08;
            fuse.min(wings).min(tail)
        }
        "air_bomber" => {
            // Wide stealth flying-wing delta bomber silhouette!
            let w = sd_seg(ax, y, 0.0, -0.52, 0.80, 0.24) - 0.18;
            let body = sd_tri_up(x, y + 0.04, 0.68).max(y - 0.28);
            w.min(body)
        }
        "air_gunship" => {
            // Aggressive twin-rotor attack VTOL gunship silhouette!
            let fuse = sd_seg(x, y, 0.0, -0.66, 0.0, 0.68) - 0.12;
            let stub = sd_seg(ax, y, 0.0, -0.10, 0.52, -0.10) - 0.08;
            let rot = ((ax - 0.52).hypot(y + 0.10) - 0.24).abs() - 0.065;
            let tail = sd_seg(ax, y, 0.0, 0.56, 0.28, 0.56) - 0.07;
            fuse.min(stub).min(rot).min(tail)
        }
        "air_scout" => {
            // Slender needle recon drone with forward-swept sensors
            let fuse = sd_seg(x, y, 0.0, -0.78, 0.0, 0.72) - 0.075;
            let wing = sd_seg(ax, y, 0.0, 0.08, 0.64, -0.24) - 0.08;
            fuse.min(wing)
        }
        "air_transport" => {
            // Heavy quad-rotor VTOL dropship silhouette
            let hull = sd_box(x, y, 0.24, 0.58);
            let r1 = ((ax - 0.48).hypot(y + 0.34) - 0.18).abs() - 0.06;
            let r2 = ((ax - 0.48).hypot(y - 0.34) - 0.18).abs() - 0.06;
            hull.min(r1).min(r2)
        }
        "naval_ship" => {
            // Sleek pointed warship hull + bridge + fore turret
            let prow = sd_seg(ax, y, 0.0, -0.78, 0.30, 0.0) - 0.10;
            let body = sd_box(x, y - 0.26, 0.28, 0.42);
            let bridge = sd_box(x, y - 0.10, 0.16, 0.18);
            prow.min(body).min(bridge)
        }
        "naval_sub" => {
            // Streamlined teardrop submarine + dive planes
            let hull = sd_seg(x, y, 0.0, -0.68, 0.0, 0.68) - 0.18;
            let fin = sd_seg(ax, y, 0.0, -0.18, 0.44, -0.18) - 0.075;
            hull.min(fin)
        }
        "orbital" => {
            // Ringed orbital starship + twin solar wings
            let ring = (r - 0.56).abs() - 0.08;
            let core = r - 0.24;
            let wings = sd_box(ax - 0.66, y, 0.16, 0.24);
            ring.min(core).min(wings)
        }
        "teleporter" => {
            // Glowing twin portal arcs + warp core dot
            let outer = (r - 0.64).abs() - 0.08;
            let gap = if ax < 0.22 { 1.0 } else { outer };
            let inner = (r - 0.36).abs() - 0.07;
            gap.min(inner).min(r - 0.14)
        }
        _ => {
            // Superweapon: 3-blade tactical radiation hazard emblem
            let a = y.atan2(x);
            let sector = ((a * 3.0).cos() > 0.25) && r > 0.26 && r < 0.74;
            let blades = if sector { -0.08 } else { (r - 0.74).abs().min((r - 0.26).abs()) };
            blades.min(r - 0.16)
        }
    }
}

/// Generate 34 crisp 128x128 anti-aliased SDF strategic unit emblems with dark outline halos.
fn gen_strategic_icons(out_dir: &Path) -> Result<(), String> {
    let dir = out_dir.join("ui/strategic_icons");
    let sz = 128u32;
    let shapes = [
        "commander",
        "commander_cyan",
        "commander_amber",
        "factory_bot",
        "factory_veh",
        "factory_air",
        "factory_sea",
        "factory_adv",
        "fabber",
        "fabber_adv",
        "metal_extractor",
        "metal_extractor_adv",
        "energy_plant",
        "energy_plant_adv",
        "radar",
        "turret_laser",
        "turret_heavy",
        "air_defense",
        "artillery",
        "bot_assault",
        "bot_heavy",
        "bot_sniper",
        "bot_bomb",
        "tank_light",
        "tank_heavy",
        "tank_arty",
        "air_fighter",
        "air_bomber",
        "air_gunship",
        "air_scout",
        "air_transport",
        "naval_ship",
        "naval_sub",
        "orbital",
        "teleporter",
        "superweapon",
    ];
    let smoothstep = |e0: f32, e1: f32, x: f32| {
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    for kind in shapes {
        let is_cmd = kind.starts_with("commander");
        let icon_sz = if is_cmd { 256u32 } else { sz };
        let mut px = vec![0u8; (icon_sz * icon_sz * 4) as usize];
        for y in 0..icon_sz {
            for x in 0..icon_sz {
                let fx = (x as f32 + 0.5) / icon_sz as f32 * 2.0 - 1.0;
                let fy = (y as f32 + 0.5) / icon_sz as f32 * 2.0 - 1.0;
                let d = sd_strategic_icon(kind, fx, fy);
                // Green = crisp team fill, Red = fill + bright rim, Alpha = dark shadow halo
                let fill = smoothstep(0.022, -0.022, d);
                let rim = smoothstep(0.055, 0.0, d.abs()) * if is_cmd { 0.85 } else { 0.45 };
                let halo = smoothstep(if is_cmd { 0.17 } else { 0.145 }, 0.018, d);
                let alpha = fill.max(halo * if is_cmd { 0.96 } else { 0.88 });
                if alpha > 0.004 {
                    let i = ((y * icon_sz + x) * 4) as usize;
                    px[i] = byte((fill + rim).clamp(0.0, 1.0));
                    px[i + 1] = byte(fill);
                    px[i + 2] = byte(fill);
                    px[i + 3] = byte(alpha);
                }
            }
        }
        write_png(&dir.join(format!("icon_si_{kind}.png")), icon_sz, icon_sz, &px)?;
    }
    Ok(())
}

/// 100% original 512x512 Vector Protocol glowing Cyan/Amber geometric emblem.
fn gen_app_icon(out_dir: &Path) -> Result<(), String> {
    let icon_path = out_dir
        .parent()
        .and_then(|p| p.parent())
        .map(|root| root.join("packaging/AppIcon.png"))
        .unwrap_or_else(|| out_dir.join("AppIcon.png"));
    let sz = 512u32;
    let mut px = vec![0u8; (sz * sz * 4) as usize];
    for y in 0..sz {
        for x in 0..sz {
            let fx = (x as f32 + 0.5) / sz as f32 * 2.0 - 1.0;
            let fy = (y as f32 + 0.5) / sz as f32 * 2.0 - 1.0;
            let r = (fx * fx + fy * fy).sqrt();
            // Deep obsidian radial background
            let bg = (1.0 - r * 0.55).clamp(0.0, 1.0);
            let mut cr = 0.03 + 0.04 * bg;
            let mut cg = 0.05 + 0.07 * bg;
            let mut cb = 0.09 + 0.11 * bg;
            // Orbital ring
            let ring = (1.0 - ((r - 0.72).abs() * 26.0)).clamp(0.0, 1.0);
            // Stylized V chevron
            let v_dist = ((fy + 0.52) - fx.abs() * 1.45).abs();
            let v_mask = if fy > -0.52 && fy < 0.52 && fx.abs() < 0.62 {
                (1.0 - v_dist * 10.0).clamp(0.0, 1.0)
            } else {
                0.0
            };
            // Left half Cyan, right half Amber
            let side_t = ((fx + 0.12) / 0.24).clamp(0.0, 1.0);
            let lr = 0.14 * (1.0 - side_t) + 1.00 * side_t;
            let lg = 0.90 * (1.0 - side_t) + 0.62 * side_t;
            let lb = 1.00 * (1.0 - side_t) + 0.16 * side_t;

            let glow = (v_mask + ring * 0.65).clamp(0.0, 1.0);
            cr = cr * (1.0 - glow) + lr * glow;
            cg = cg * (1.0 - glow) + lg * glow;
            cb = cb * (1.0 - glow) + lb * glow;

            let i = ((y * sz + x) * 4) as usize;
            px[i] = byte(cr);
            px[i + 1] = byte(cg);
            px[i + 2] = byte(cb);
            px[i + 3] = 255;
        }
    }
    write_png(&icon_path, sz, sz, &px)
}

pub fn generate_all(out_dir: &Path) -> Result<(), String> {
    let tdir = out_dir.join("textures/terrain");
    // 6 rich original planetary biomes + stratified rock + metallic grid
    gen_terrain_pair(&tdir, "grass", [0.11, 0.26, 0.11], [0.34, 0.49, 0.19], 101, 3.6)?;
    gen_terrain_pair(&tdir, "desert", [0.56, 0.41, 0.25], [0.80, 0.64, 0.40], 202, 3.8)?;
    gen_terrain_pair(&tdir, "lava", [0.12, 0.10, 0.12], [0.54, 0.20, 0.08], 303, 4.4)?;
    gen_terrain_pair(&tdir, "tropical", [0.09, 0.34, 0.19], [0.28, 0.56, 0.30], 404, 3.2)?;
    gen_terrain_pair(&tdir, "moon", [0.30, 0.32, 0.37], [0.60, 0.62, 0.67], 505, 4.2)?;
    gen_terrain_pair(&tdir, "ice", [0.52, 0.70, 0.86], [0.90, 0.96, 1.00], 606, 3.0)?;
    gen_terrain_pair(&tdir, "rock_layers", [0.25, 0.23, 0.20], [0.50, 0.46, 0.40], 707, 5.2)?;
    gen_terrain_pair(&tdir, "metal_grid", [0.20, 0.24, 0.30], [0.38, 0.44, 0.50], 808, 2.8)?;
    gen_skybox(out_dir)?;
    gen_effects(out_dir)?;
    gen_strategic_icons(out_dir)?;
    gen_app_icon(out_dir)?;
    Ok(())
}
