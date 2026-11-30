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

/// Crisp geometric strategic unit icons for orbit-altitude crossfade.
fn gen_strategic_icons(out_dir: &Path) -> Result<(), String> {
    let dir = out_dir.join("ui/strategic_icons");
    let sz = 64u32;
    let shapes = [
        "commander",
        "factory",
        "fabber",
        "metal_extractor",
        "energy_plant",
        "radar",
        "defense",
        "air_defense",
        "bot",
        "tank",
        "air",
        "naval",
        "orbital",
        "superweapon",
    ];
    for kind in shapes {
        let mut px = vec![0u8; (sz * sz * 4) as usize];
        for y in 0..sz {
            for x in 0..sz {
                let fx = (x as f32 + 0.5) / sz as f32 * 2.0 - 1.0;
                let fy = (y as f32 + 0.5) / sz as f32 * 2.0 - 1.0;
                let r = (fx * fx + fy * fy).sqrt();
                let man = fx.abs() + fy.abs();
                let boxd = fx.abs().max(fy.abs());
                let inside = match kind {
                    "commander" => r < 0.78 && (fx.abs() < 0.24 || fy.abs() < 0.24 || man < 0.66),
                    "factory" => boxd < 0.72 && !(fx.abs() < 0.28 && fy > 0.15),
                    "fabber" => r < 0.65 && r > 0.28,
                    "metal_extractor" => man < 0.78 && man > 0.25,
                    "energy_plant" => (fx + fy * 0.4).abs() < 0.22 && fy.abs() < 0.76,
                    "radar" => (r < 0.76 && r > 0.56) || (r < 0.34),
                    "defense" | "air_defense" => fy > -0.68 && fy < 0.68 && fx.abs() < (0.72 - (fy + 0.68) * 0.45),
                    "bot" => man < 0.68,
                    "tank" => boxd < 0.64,
                    "air" => fy < 0.65 && fx.abs() < (0.72 - (0.65 - fy) * 0.52),
                    "naval" => fy > -0.35 && fy < 0.55 && fx.abs() < 0.74 - fy.max(0.0) * 0.6,
                    "orbital" => (r < 0.76 && r > 0.50) || r < 0.22,
                    _ => r < 0.74,
                };
                if inside {
                    let i = ((y * sz + x) * 4) as usize;
                    px[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
                }
            }
        }
        write_png(&dir.join(format!("icon_si_{kind}.png")), sz, sz, &px)?;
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
    // 6 original planetary biomes + rock strata + metal grid
    gen_terrain_pair(&tdir, "grass", [0.16, 0.28, 0.14], [0.30, 0.44, 0.21], 101, 2.8)?;
    gen_terrain_pair(&tdir, "desert", [0.58, 0.44, 0.28], [0.76, 0.62, 0.41], 202, 3.2)?;
    gen_terrain_pair(&tdir, "lava", [0.14, 0.12, 0.14], [0.48, 0.18, 0.08], 303, 4.0)?;
    gen_terrain_pair(&tdir, "tropical", [0.12, 0.34, 0.20], [0.26, 0.52, 0.30], 404, 2.6)?;
    gen_terrain_pair(&tdir, "moon", [0.34, 0.36, 0.40], [0.58, 0.60, 0.64], 505, 3.8)?;
    gen_terrain_pair(&tdir, "ice", [0.58, 0.72, 0.84], [0.88, 0.94, 0.99], 606, 2.5)?;
    gen_terrain_pair(&tdir, "rock_layers", [0.26, 0.25, 0.24], [0.46, 0.44, 0.42], 707, 4.5)?;
    gen_terrain_pair(&tdir, "metal_grid", [0.22, 0.25, 0.30], [0.38, 0.43, 0.48], 808, 2.2)?;
    gen_skybox(out_dir)?;
    gen_effects(out_dir)?;
    gen_strategic_icons(out_dir)?;
    gen_app_icon(out_dir)?;
    Ok(())
}
