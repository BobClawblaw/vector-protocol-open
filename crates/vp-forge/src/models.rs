//! Pure-Rust procedural hard-surface PBR 3D glTF 2.0 (`.glb`) generator + UV material maps.
//!
//! Coordinate convention: glTF Y-up (`+Y` up, `+Z` forward, `+X` right).
//! Every unit GLB uses a 4-quadrant UV atlas matching its sibling `_diffuse.png`,
//! `_mask.png` (R=primary team, G=secondary team, B=emissive glow), and `_material.png`
//! (R=specular, G=gloss, B=metallic) so `vp-viewer/src/skin.rs` bakes crisp Cyan/Amber
//! metallic armor and glowing cores automatically.

use crate::roster::UnitSpec;
use serde_json::json;
use std::path::Path;

#[derive(Clone, Copy)]
enum MatQuad {
    /// Gunmetal dark armor plating (low team tint, metallic panel lines).
    Armor,
    /// Primary team-colored hull plates (Cyan / Amber).
    Primary,
    /// Secondary darker team trim panels.
    Secondary,
    /// Glowing emissive core / visor / engine / weapon coil.
    Glow,
}

impl MatQuad {
    fn uv_rect(self) -> (f32, f32, f32, f32) {
        match self {
            MatQuad::Armor => (0.04, 0.04, 0.46, 0.46),
            MatQuad::Primary => (0.54, 0.04, 0.96, 0.46),
            MatQuad::Secondary => (0.04, 0.54, 0.46, 0.96),
            MatQuad::Glow => (0.54, 0.54, 0.96, 0.96),
        }
    }
}

struct MeshBuilder {
    pos: Vec<[f32; 3]>,
    norm: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    idx: Vec<u32>,
}

impl MeshBuilder {
    fn new() -> Self {
        Self {
            pos: Vec::new(),
            norm: Vec::new(),
            uv: Vec::new(),
            idx: Vec::new(),
        }
    }

    fn push_quad(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3], n: [f32; 3], q: MatQuad) {
        let base = self.pos.len() as u32;
        let (u0, v0, u1, v1) = q.uv_rect();
        self.pos.extend_from_slice(&[a, b, c, d]);
        self.norm.extend_from_slice(&[n, n, n, n]);
        self.uv.extend_from_slice(&[[u0, v0], [u1, v0], [u1, v1], [u0, v1]]);
        self.idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    /// Axis-aligned box centered at `(cx, cy, cz)` with extents `(sx, sy, sz)`.
    fn add_box(&mut self, cx: f32, cy: f32, cz: f32, sx: f32, sy: f32, sz: f32, q: MatQuad) {
        let (hx, hy, hz) = (sx * 0.5, sy * 0.5, sz * 0.5);
        let (x0, x1) = (cx - hx, cx + hx);
        let (y0, y1) = (cy - hy, cy + hy);
        let (z0, z1) = (cz - hz, cz + hz);
        // +Z front
        self.push_quad([x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1], [0.0, 0.0, 1.0], q);
        // -Z back
        self.push_quad([x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0], [0.0, 0.0, -1.0], q);
        // +X right
        self.push_quad([x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [1.0, 0.0, 0.0], q);
        // -X left
        self.push_quad([x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0], [-1.0, 0.0, 0.0], q);
        // +Y top
        self.push_quad([x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0], [0.0, 1.0, 0.0], q);
        // -Y bottom
        self.push_quad([x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1], [0.0, -1.0, 0.0], q);
    }

    /// Vertical tapered frustum/cylinder from `y0` (radius `r0`) to `y1` (radius `r1`).
    fn add_frustum(&mut self, cx: f32, cz: f32, y0: f32, y1: f32, r0: f32, r1: f32, segs: usize, q: MatQuad) {
        let (u0, v0, u1, v1) = q.uv_rect();
        for i in 0..segs {
            let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
            let a1 = ((i + 1) as f32 / segs as f32) * std::f32::consts::TAU;
            let (s0, c0) = a0.sin_cos();
            let (s1, c1) = a1.sin_cos();
            let p00 = [cx + c0 * r0, y0, cz + s0 * r0];
            let p10 = [cx + c1 * r0, y0, cz + s1 * r0];
            let p11 = [cx + c1 * r1, y1, cz + s1 * r1];
            let p01 = [cx + c0 * r1, y1, cz + s0 * r1];
            let am = 0.5 * (a0 + a1);
            let dy = (y1 - y0).max(0.01);
            let dr = r0 - r1;
            let len = (dy * dy + dr * dr).sqrt();
            let ny = dr / len;
            let nr = dy / len;
            let n = [am.cos() * nr, ny, am.sin() * nr];
            self.push_quad(p00, p10, p11, p01, n, q);

            // Top cap
            if r1 > 0.01 {
                let base = self.pos.len() as u32;
                let um = 0.5 * (u0 + u1);
                let vm = 0.5 * (v0 + v1);
                self.pos.extend_from_slice(&[[cx, y1, cz], p01, p11]);
                self.norm.extend_from_slice(&[[0.0, 1.0, 0.0]; 3]);
                self.uv.extend_from_slice(&[[um, vm], [u0, v0], [u1, v0]]);
                self.idx.extend_from_slice(&[base, base + 1, base + 2]);
            }
            // Bottom cap
            if r0 > 0.01 {
                let base = self.pos.len() as u32;
                let um = 0.5 * (u0 + u1);
                let vm = 0.5 * (v0 + v1);
                self.pos.extend_from_slice(&[[cx, y0, cz], p10, p00]);
                self.norm.extend_from_slice(&[[0.0, -1.0, 0.0]; 3]);
                self.uv.extend_from_slice(&[[um, vm], [u1, v0], [u0, v0]]);
                self.idx.extend_from_slice(&[base, base + 1, base + 2]);
            }
        }
    }

    /// Horizontal barrel pointing along +Z from `z0` to `z1`.
    fn add_barrel(&mut self, cx: f32, cy: f32, z0: f32, z1: f32, r: f32, q: MatQuad) {
        self.add_box(cx, cy, 0.5 * (z0 + z1), r * 2.0, r * 2.0, (z1 - z0).abs(), q);
    }

    fn to_glb(&self, base_color: [f32; 4], metallic: f32, roughness: f32) -> Vec<u8> {
        let mut bin: Vec<u8> = Vec::new();

        // 1. Positions
        let pos_off = bin.len();
        let mut min_p = [f32::INFINITY; 3];
        let mut max_p = [f32::NEG_INFINITY; 3];
        for p in &self.pos {
            for k in 0..3 {
                min_p[k] = min_p[k].min(p[k]);
                max_p[k] = max_p[k].max(p[k]);
                bin.extend_from_slice(&p[k].to_le_bytes());
            }
        }
        let pos_len = bin.len() - pos_off;

        // 2. Normals
        let norm_off = bin.len();
        for n in &self.norm {
            for k in 0..3 {
                bin.extend_from_slice(&n[k].to_le_bytes());
            }
        }
        let norm_len = bin.len() - norm_off;

        // 3. UVs
        let uv_off = bin.len();
        for t in &self.uv {
            bin.extend_from_slice(&t[0].to_le_bytes());
            bin.extend_from_slice(&t[1].to_le_bytes());
        }
        let uv_len = bin.len() - uv_off;

        // 4. Indices (u32)
        let idx_off = bin.len();
        for &ix in &self.idx {
            bin.extend_from_slice(&ix.to_le_bytes());
        }
        let idx_len = bin.len() - idx_off;

        while bin.len() % 4 != 0 {
            bin.push(0);
        }

        let gltf = json!({
            "asset": { "version": "2.0", "generator": "vp-forge" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "mesh": 0 }],
            "materials": [{
                "pbrMetallicRoughness": {
                    "baseColorFactor": base_color,
                    "metallicFactor": metallic,
                    "roughnessFactor": roughness
                },
                "doubleSided": true
            }],
            "meshes": [{
                "primitives": [{
                    "attributes": {
                        "POSITION": 0,
                        "NORMAL": 1,
                        "TEXCOORD_0": 2
                    },
                    "indices": 3,
                    "material": 0
                }]
            }],
            "buffers": [{ "byteLength": bin.len() }],
            "bufferViews": [
                { "buffer": 0, "byteOffset": pos_off, "byteLength": pos_len, "target": 34962 },
                { "buffer": 0, "byteOffset": norm_off, "byteLength": norm_len, "target": 34962 },
                { "buffer": 0, "byteOffset": uv_off, "byteLength": uv_len, "target": 34962 },
                { "buffer": 0, "byteOffset": idx_off, "byteLength": idx_len, "target": 34963 }
            ],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": self.pos.len(), "type": "VEC3", "min": min_p, "max": max_p },
                { "bufferView": 1, "componentType": 5126, "count": self.norm.len(), "type": "VEC3" },
                { "bufferView": 2, "componentType": 5126, "count": self.uv.len(), "type": "VEC2" },
                { "bufferView": 3, "componentType": 5125, "count": self.idx.len(), "type": "SCALAR" }
            ]
        });

        let mut json_bytes = serde_json::to_vec(&gltf).unwrap();
        while json_bytes.len() % 4 != 0 {
            json_bytes.push(b' ');
        }

        let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
        let mut out = Vec::with_capacity(total_len);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total_len as u32).to_le_bytes());
        // JSON chunk
        out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
        out.extend_from_slice(&json_bytes);
        // BIN chunk
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E4942u32.to_le_bytes());
        out.extend_from_slice(&bin);
        out
    }
}

fn build_unit_mesh(u: &UnitSpec) -> MeshBuilder {
    let mut m = MeshBuilder::new();
    let r = u.radius as f32;
    let bx = u.mesh_bounds[0] as f32;
    let by = u.mesh_bounds[1] as f32;
    let bz = u.mesh_bounds[2] as f32;
    let s = r.max(2.0);

    match u.shape_kind {
        "commander_biped" | "commander_heavy" | "commander_strider" => {
            let wide = if u.shape_kind == "commander_heavy" { 1.25 } else { 1.0 };
            let tall = if u.shape_kind == "commander_strider" { 1.2 } else { 1.0 };
            // Dual armored legs & feet
            for side in [-1.0f32, 1.0] {
                m.add_box(side * 2.4 * wide, 0.9, 0.4, 2.2, 1.8, 3.8, MatQuad::Armor);
                m.add_box(side * 2.4 * wide, 4.0 * tall, 0.0, 1.8, 5.2 * tall, 2.2, MatQuad::Secondary);
                m.add_box(side * 2.4 * wide, 4.2 * tall, 1.1, 1.4, 2.0, 0.8, MatQuad::Primary);
            }
            // Pelvis + Torso + Chest core
            m.add_box(0.0, 6.8 * tall, 0.0, 6.2 * wide, 2.0, 3.6, MatQuad::Armor);
            m.add_box(0.0, 10.2 * tall, 0.2, 7.6 * wide, 5.2, 5.0, MatQuad::Primary);
            m.add_box(0.0, 10.4 * tall, 2.8, 2.6, 2.6, 0.8, MatQuad::Glow);
            // Pauldrons + twin arm cannons
            for side in [-1.0f32, 1.0] {
                m.add_box(side * 5.0 * wide, 11.8 * tall, 0.0, 2.6, 3.0, 4.2, MatQuad::Secondary);
                m.add_box(side * 5.2 * wide, 9.0 * tall, 1.2, 1.6, 2.0, 3.8, MatQuad::Armor);
                m.add_barrel(side * 5.2 * wide, 9.0 * tall, 2.5, 6.4, 0.48, MatQuad::Armor);
                m.add_barrel(side * 5.2 * wide, 9.0 * tall, 6.0, 6.8, 0.56, MatQuad::Glow);
            }
            // Head + glowing visor + dorsal crest
            m.add_box(0.0, 14.0 * tall, 0.4, 3.2, 2.4, 3.2, MatQuad::Armor);
            m.add_box(0.0, 14.1 * tall, 2.05, 2.4, 0.85, 0.4, MatQuad::Glow);
            m.add_box(0.0, 15.6 * tall, -0.4, 0.7, 2.2, 2.6, MatQuad::Primary);
        }

        // ---- Factories ----
        "factory_bot" | "factory_bot_adv" | "factory_veh" | "factory_veh_adv"
        | "factory_air" | "factory_air_adv" | "factory_sea" | "factory_sea_adv"
        | "factory_orb" => {
            let adv = u.tier >= 2;
            let w = bx * 0.92;
            let d = by * 0.92;
            let h = bz * 0.82;
            // Base foundation pad + glowing central build pad
            m.add_box(0.0, 1.1, 0.0, w, 2.2, d, MatQuad::Armor);
            m.add_box(0.0, 2.3, 1.0, w * 0.56, 0.4, d * 0.56, MatQuad::Glow);
            // Side bays / walls leaving +Z exit open
            for side in [-1.0f32, 1.0] {
                m.add_box(side * w * 0.39, h * 0.46, -d * 0.06, w * 0.22, h * 0.85, d * 0.84, MatQuad::Primary);
                m.add_box(side * w * 0.39, h * 0.88, -d * 0.06, w * 0.16, h * 0.18, d * 0.72, MatQuad::Secondary);
            }
            // Rear gantry bridge
            m.add_box(0.0, h * 0.58, -d * 0.38, w * 0.96, h * 0.72, d * 0.22, MatQuad::Secondary);
            // Overhead gantry arch
            m.add_box(0.0, h * 0.96, 0.0, w * 0.92, h * 0.18, d * 0.22, MatQuad::Armor);
            m.add_box(0.0, h * 0.86, 0.0, w * 0.44, h * 0.12, d * 0.14, MatQuad::Glow);
            if adv {
                // Tier-2 twin upper spires / antennas
                for side in [-1.0f32, 1.0] {
                    m.add_frustum(side * w * 0.38, -d * 0.35, h * 0.9, h * 1.45, 1.6, 0.6, 6, MatQuad::Primary);
                    m.add_frustum(side * w * 0.38, -d * 0.35, h * 1.45, h * 1.62, 0.7, 0.7, 6, MatQuad::Glow);
                }
            }
            if u.shape_kind == "factory_orb" {
                // Vertical launch ring
                m.add_frustum(0.0, 0.0, 2.2, h * 1.3, w * 0.28, w * 0.20, 8, MatQuad::Secondary);
                m.add_frustum(0.0, 0.0, h * 1.3, h * 1.45, w * 0.22, w * 0.22, 8, MatQuad::Glow);
            }
        }

        // ---- Economy & Utility ----
        "extractor" | "extractor_adv" => {
            let adv = u.shape_kind == "extractor_adv";
            let h = bz;
            m.add_frustum(0.0, 0.0, 0.0, 1.8, bx * 0.48, bx * 0.42, 8, MatQuad::Armor);
            m.add_frustum(0.0, 0.0, 1.8, h * 0.78, bx * 0.26, bx * 0.18, 8, MatQuad::Primary);
            m.add_frustum(0.0, 0.0, h * 0.78, h, bx * 0.22, bx * 0.14, 8, MatQuad::Glow);
            for k in 0..4 {
                let ang = k as f32 * std::f32::consts::FRAC_PI_2;
                let (sn, cs) = ang.sin_cos();
                m.add_box(cs * bx * 0.34, h * 0.38, sn * bx * 0.34, 1.8, h * 0.65, 1.8, MatQuad::Secondary);
            }
            if adv {
                m.add_box(0.0, h * 0.65, 0.0, bx * 0.78, 1.8, 2.2, MatQuad::Armor);
                m.add_box(0.0, h * 0.65, 0.0, 2.2, 1.8, bx * 0.78, MatQuad::Armor);
            }
        }
        "energy_plant" | "energy_plant_adv" => {
            let adv = u.shape_kind == "energy_plant_adv";
            let h = bz;
            m.add_box(0.0, 1.0, 0.0, bx * 0.9, 2.0, by * 0.9, MatQuad::Armor);
            if adv {
                for sx in [-1.0f32, 1.0] {
                    for sz in [-1.0f32, 1.0] {
                        m.add_frustum(sx * bx * 0.22, sz * by * 0.22, 2.0, h * 0.85, 2.8, 2.4, 8, MatQuad::Primary);
                        m.add_frustum(sx * bx * 0.22, sz * by * 0.22, h * 0.85, h * 1.05, 2.2, 1.2, 8, MatQuad::Glow);
                    }
                }
            } else {
                m.add_frustum(0.0, 0.0, 2.0, h * 0.72, bx * 0.32, bx * 0.28, 8, MatQuad::Primary);
                m.add_frustum(0.0, 0.0, h * 0.72, h * 0.98, bx * 0.26, bx * 0.14, 8, MatQuad::Glow);
            }
        }
        "storage_metal" | "storage_energy" => {
            let glow_top = u.shape_kind == "storage_energy";
            m.add_box(0.0, 0.9, 0.0, bx * 0.88, 1.8, by * 0.88, MatQuad::Armor);
            m.add_frustum(0.0, 0.0, 1.8, bz * 0.82, bx * 0.36, bx * 0.36, 8, MatQuad::Secondary);
            m.add_frustum(
                0.0, 0.0, bz * 0.82, bz * 0.96, bx * 0.30, bx * 0.24, 8,
                if glow_top { MatQuad::Glow } else { MatQuad::Primary },
            );
        }
        "radar" | "radar_adv" => {
            let h = bz;
            m.add_frustum(0.0, 0.0, 0.0, 2.0, bx * 0.44, bx * 0.34, 8, MatQuad::Armor);
            m.add_frustum(0.0, 0.0, 2.0, h * 0.78, 1.4, 1.0, 6, MatQuad::Secondary);
            m.add_box(0.0, h * 0.86, 0.0, bx * 0.86, h * 0.24, 1.6, MatQuad::Primary);
            m.add_box(0.0, h * 0.96, 0.9, bx * 0.42, 0.8, 0.8, MatQuad::Glow);
        }
        "teleporter" => {
            let h = bz;
            m.add_frustum(0.0, 0.0, 0.0, 2.0, bx * 0.5, bx * 0.46, 12, MatQuad::Armor);
            for side in [-1.0f32, 1.0] {
                m.add_box(side * bx * 0.38, h * 0.52, 0.0, 3.0, h * 0.92, 3.4, MatQuad::Primary);
            }
            m.add_box(0.0, h * 0.96, 0.0, bx * 0.88, 2.6, 3.4, MatQuad::Secondary);
            m.add_box(0.0, h * 0.52, 0.0, bx * 0.58, h * 0.72, 0.8, MatQuad::Glow);
        }
        "unit_cannon" | "nuke_silo" | "anti_nuke" | "catalyst" | "planet_engine" => {
            let h = bz;
            m.add_frustum(0.0, 0.0, 0.0, 3.0, bx * 0.48, bx * 0.44, 10, MatQuad::Armor);
            m.add_frustum(0.0, 0.0, 3.0, h * 0.78, bx * 0.36, bx * 0.28, 10, MatQuad::Primary);
            m.add_frustum(0.0, 0.0, h * 0.78, h * 1.08, bx * 0.22, bx * 0.10, 10, MatQuad::Glow);
            for k in 0..4 {
                let ang = k as f32 * std::f32::consts::FRAC_PI_2 + 0.785;
                let (sn, cs) = ang.sin_cos();
                m.add_box(cs * bx * 0.34, h * 0.42, sn * bx * 0.34, 3.2, h * 0.7, 3.2, MatQuad::Secondary);
            }
        }

        // ---- Defenses & Turrets ----
        "turret_light" | "turret_med" | "turret_heavy" | "turret_aa" | "turret_flak"
        | "artillery_short" | "artillery_long" | "missile_turret" | "turret_torp" | "turret_orb" => {
            let h = bz;
            m.add_frustum(0.0, 0.0, 0.0, h * 0.32, bx * 0.46, bx * 0.36, 8, MatQuad::Armor);
            m.add_frustum(0.0, 0.0, h * 0.32, h * 0.62, bx * 0.30, bx * 0.26, 8, MatQuad::Secondary);
            m.add_box(0.0, h * 0.74, 0.0, bx * 0.54, h * 0.28, by * 0.54, MatQuad::Primary);
            let barrel_len = if u.shape_kind.contains("artillery") || u.shape_kind == "turret_heavy" {
                bx * 0.85
            } else {
                bx * 0.58
            };
            m.add_barrel(-bx * 0.12, h * 0.76, 0.0, barrel_len, bx * 0.07, MatQuad::Armor);
            m.add_barrel(bx * 0.12, h * 0.76, 0.0, barrel_len, bx * 0.07, MatQuad::Armor);
            m.add_box(0.0, h * 0.90, 0.0, bx * 0.24, 0.9, by * 0.24, MatQuad::Glow);
        }
        "wall" => {
            m.add_box(0.0, bz * 0.5, 0.0, bx * 0.95, bz, by * 0.95, MatQuad::Armor);
            m.add_box(0.0, bz * 0.88, 0.0, bx * 0.76, bz * 0.22, by * 0.76, MatQuad::Primary);
        }
        "mine" => {
            m.add_frustum(0.0, 0.0, 0.0, bz, bx * 0.45, bx * 0.25, 8, MatQuad::Armor);
            m.add_frustum(0.0, 0.0, bz, bz * 1.4, bx * 0.18, bx * 0.10, 6, MatQuad::Glow);
        }

        // ---- Mobile Bots ----
        "fabber_bot" | "fabber_bot_adv" | "combat_fabber" | "combat_fabber_adv"
        | "bot_assault" | "bot_grenadier" | "bot_aa" | "bot_bomb" | "bot_scout"
        | "bot_heavy" | "bot_sniper" | "bot_missile" | "bot_spider" => {
            let h = (s * 2.1).max(4.5);
            if u.shape_kind == "bot_spider" {
                m.add_frustum(0.0, 0.0, h * 0.3, h * 0.72, s * 0.75, s * 0.62, 6, MatQuad::Primary);
                for k in 0..6 {
                    let ang = k as f32 * std::f32::consts::TAU / 6.0;
                    let (sn, cs) = ang.sin_cos();
                    m.add_box(cs * s * 0.88, h * 0.26, sn * s * 0.88, 0.9, h * 0.52, 0.9, MatQuad::Armor);
                }
                m.add_barrel(0.0, h * 0.65, 0.0, s * 1.4, 0.5, MatQuad::Armor);
                m.add_box(0.0, h * 0.82, 0.4, s * 0.5, 0.9, s * 0.5, MatQuad::Glow);
            } else if u.shape_kind == "bot_bomb" {
                m.add_frustum(0.0, 0.0, 0.4, h * 0.75, s * 0.72, s * 0.55, 8, MatQuad::Primary);
                m.add_frustum(0.0, 0.0, h * 0.75, h, s * 0.45, s * 0.20, 8, MatQuad::Glow);
            } else {
                // Bipedal mech frame
                for side in [-1.0f32, 1.0] {
                    m.add_box(side * s * 0.34, h * 0.25, 0.0, s * 0.28, h * 0.50, s * 0.38, MatQuad::Armor);
                }
                m.add_box(0.0, h * 0.66, 0.0, s * 1.05, h * 0.40, s * 0.82, MatQuad::Primary);
                m.add_box(0.0, h * 0.92, 0.15, s * 0.55, h * 0.20, s * 0.55, MatQuad::Secondary);
                m.add_box(0.0, h * 0.92, s * 0.44, s * 0.42, h * 0.10, 0.2, MatQuad::Glow);
                let gun_len = if u.shape_kind == "bot_sniper" { s * 1.8 } else { s * 1.1 };
                m.add_barrel(s * 0.62, h * 0.66, 0.0, gun_len, s * 0.12, MatQuad::Armor);
                if u.is_fabber {
                    m.add_barrel(-s * 0.62, h * 0.66, 0.0, s * 1.0, s * 0.14, MatQuad::Glow);
                } else {
                    m.add_barrel(-s * 0.62, h * 0.66, 0.0, gun_len * 0.85, s * 0.12, MatQuad::Armor);
                }
            }
        }

        // ---- Mobile Vehicles / Tanks ----
        "fabber_veh" | "fabber_veh_adv" | "veh_scout" | "tank_light" | "tank_med"
        | "veh_aa" | "tank_hover" | "tank_heavy" | "tank_laser" | "tank_artillery"
        | "tank_colossus" => {
            let hover = u.shape_kind == "tank_hover";
            let y_base = if hover { 0.8 } else { 0.0 };
            let hull_h = s * 0.58;
            // Tracks / hover skirt
            if hover {
                m.add_frustum(0.0, 0.0, 0.3, y_base + hull_h * 0.5, s * 1.05, s * 0.88, 8, MatQuad::Armor);
                m.add_frustum(0.0, 0.0, 0.1, 0.35, s * 0.92, s * 0.92, 8, MatQuad::Glow);
            } else {
                for side in [-1.0f32, 1.0] {
                    m.add_box(side * s * 0.66, y_base + hull_h * 0.42, 0.0, s * 0.42, hull_h * 0.84, s * 1.85, MatQuad::Armor);
                }
            }
            // Main armored hull
            m.add_box(0.0, y_base + hull_h * 0.68, 0.0, s * 1.25, hull_h * 0.85, s * 1.65, MatQuad::Primary);
            // Turret + weapon
            let tur_y = y_base + hull_h * 1.32;
            m.add_box(0.0, tur_y, -s * 0.08, s * 0.85, hull_h * 0.68, s * 0.95, MatQuad::Secondary);
            m.add_box(0.0, tur_y + hull_h * 0.38, -s * 0.12, s * 0.36, 0.35, s * 0.42, MatQuad::Glow);
            if u.shape_kind == "tank_heavy" || u.shape_kind == "tank_laser" || u.shape_kind == "tank_colossus" {
                m.add_barrel(-s * 0.22, tur_y, 0.0, s * 1.55, s * 0.13, MatQuad::Armor);
                m.add_barrel(s * 0.22, tur_y, 0.0, s * 1.55, s * 0.13, MatQuad::Armor);
            } else if u.is_fabber {
                m.add_barrel(0.0, tur_y, 0.0, s * 1.25, s * 0.16, MatQuad::Glow);
            } else {
                m.add_barrel(0.0, tur_y, 0.0, s * 1.45, s * 0.14, MatQuad::Armor);
            }
        }

        // ---- Aircraft ----
        "air_fabber" | "air_fabber_adv" | "air_scout" | "air_fighter" | "air_bomber"
        | "air_transport" | "air_gunship" | "air_fighter_adv" | "air_gunship_adv" | "air_bomber_adv" => {
            let cy = 1.6;
            // Fuselage
            m.add_box(0.0, cy, 0.2, s * 0.68, s * 0.44, s * 2.1, MatQuad::Primary);
            // Swept wings
            m.add_box(0.0, cy - 0.1, -s * 0.15, s * 2.55, s * 0.16, s * 0.85, MatQuad::Secondary);
            // Wingtip fins + glowing engine exhausts
            for side in [-1.0f32, 1.0] {
                m.add_box(side * s * 1.22, cy + 0.3, -s * 0.28, s * 0.14, s * 0.55, s * 0.62, MatQuad::Armor);
                m.add_box(side * s * 0.32, cy, -s * 0.92, s * 0.26, s * 0.26, 0.4, MatQuad::Glow);
            }
            // Cockpit canopy
            m.add_box(0.0, cy + s * 0.28, s * 0.45, s * 0.36, s * 0.22, s * 0.55, MatQuad::Glow);
        }

        // ---- Naval Ships & Subs ----
        "sea_fabber" | "sea_fabber_adv" | "sea_scout" | "sea_frigate" | "sea_destroyer"
        | "sea_sub" | "sea_cruiser" | "sea_battleship" | "sea_nuke_sub" => {
            let is_sub = u.shape_kind.contains("sub");
            m.add_box(0.0, 1.0, 0.0, s * 0.95, 1.8, s * 2.6, MatQuad::Armor);
            m.add_box(0.0, 2.2, -s * 0.1, s * 0.72, 1.4, s * 2.0, MatQuad::Primary);
            if is_sub {
                // Conning tower + hydroplanes
                m.add_box(0.0, 3.6, s * 0.2, s * 0.34, 1.8, s * 0.72, MatQuad::Secondary);
                m.add_box(0.0, 3.8, s * 0.56, s * 0.24, 0.5, 0.25, MatQuad::Glow);
            } else {
                // Bridge + turrets
                m.add_box(0.0, 3.8, -s * 0.35, s * 0.56, 2.2, s * 0.75, MatQuad::Secondary);
                m.add_box(0.0, 4.9, -s * 0.25, s * 0.36, 0.5, s * 0.45, MatQuad::Glow);
                m.add_barrel(0.0, 3.2, s * 0.3, s * 1.4, s * 0.12, MatQuad::Armor);
            }
        }

        // ---- Orbital Spacecraft & Stations ----
        _ => {
            let cy = 2.5;
            m.add_frustum(0.0, 0.0, cy - 1.4, cy + 1.4, s * 0.75, s * 0.55, 8, MatQuad::Primary);
            m.add_box(0.0, cy, 0.0, s * 2.4, 0.55, s * 0.75, MatQuad::Secondary);
            m.add_box(0.0, cy, 0.0, s * 0.75, 0.55, s * 2.4, MatQuad::Armor);
            m.add_frustum(0.0, 0.0, cy + 1.4, cy + 2.2, s * 0.35, s * 0.18, 8, MatQuad::Glow);
        }
    }

    m
}

fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).map_err(|e| format!("mkdir {}: {e}", p.display()))?;
    }
    let f = std::fs::File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(f, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| format!("png header: {e}"))?;
    writer.write_image_data(rgba).map_err(|e| format!("png data: {e}"))
}

/// Build the shared 128x128 4-quadrant procedural PBR maps for units.
fn build_unit_maps() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let (w, h) = (128u32, 128u32);
    let n = (w * h * 4) as usize;
    let (mut diff, mut mask, mut mat) = (vec![0u8; n], vec![0u8; n], vec![0u8; n]);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let right = x >= 64;
            let bottom = y >= 64;
            // Subtle hard-surface panel grid lines inside each quadrant
            let lx = x % 64;
            let ly = y % 64;
            let seam = (lx % 16 == 0 || ly % 16 == 0) as i32;
            let seam_darken = if seam != 0 { -22 } else { 0 };
            let grain = (((x.wrapping_mul(37) ^ y.wrapping_mul(17)) & 7) as i32) - 3;

            let clamp_u8 = |v: i32| v.clamp(0, 255) as u8;
            match (right, bottom) {
                (false, false) => {
                    // Gunmetal armor
                    let v = clamp_u8(92 + seam_darken + grain);
                    diff[i..i + 4].copy_from_slice(&[v, clamp_u8(v as i32 + 4), clamp_u8(v as i32 + 10), 255]);
                    mask[i..i + 4].copy_from_slice(&[20, 35, 0, 255]);
                    mat[i..i + 4].copy_from_slice(&[210, 155, 220, 255]);
                }
                (true, false) => {
                    // Primary team hull
                    let v = clamp_u8(168 + seam_darken + grain);
                    diff[i..i + 4].copy_from_slice(&[v, v, v, 255]);
                    mask[i..i + 4].copy_from_slice(&[255, 0, 0, 255]);
                    mat[i..i + 4].copy_from_slice(&[220, 175, 190, 255]);
                }
                (false, true) => {
                    // Secondary team trim
                    let v = clamp_u8(135 + seam_darken + grain);
                    diff[i..i + 4].copy_from_slice(&[v, v, v, 255]);
                    mask[i..i + 4].copy_from_slice(&[0, 255, 0, 255]);
                    mat[i..i + 4].copy_from_slice(&[200, 145, 160, 255]);
                }
                (true, true) => {
                    // Emissive core / visor / engine
                    diff[i..i + 4].copy_from_slice(&[235, 240, 245, 255]);
                    mask[i..i + 4].copy_from_slice(&[225, 0, 255, 255]);
                    mat[i..i + 4].copy_from_slice(&[255, 230, 60, 255]);
                }
            }
        }
    }
    (diff, mask, mat)
}

fn generate_props(out_dir: &Path) -> Result<(), String> {
    let props_dir = out_dir.join("models/props");
    std::fs::create_dir_all(&props_dir).map_err(|e| format!("mkdir props: {e}"))?;

    let specs: &[(&str, [f32; 4], f32, f32, fn(&mut MeshBuilder))] = &[
        ("pine_tree", [0.16, 0.34, 0.16, 1.0], 0.0, 0.9, |m| {
            m.add_frustum(0.0, 0.0, 0.0, 2.2, 0.45, 0.30, 6, MatQuad::Armor);
            m.add_frustum(0.0, 0.0, 1.8, 5.2, 2.1, 0.4, 7, MatQuad::Primary);
            m.add_frustum(0.0, 0.0, 4.2, 7.6, 1.5, 0.1, 7, MatQuad::Primary);
        }),
        ("tropical_palm", [0.18, 0.42, 0.18, 1.0], 0.0, 0.85, |m| {
            m.add_frustum(0.0, 0.0, 0.0, 5.6, 0.48, 0.28, 6, MatQuad::Armor);
            for k in 0..5 {
                let ang = k as f32 * std::f32::consts::TAU / 5.0;
                let (s, c) = ang.sin_cos();
                m.add_box(c * 1.4, 5.7, s * 1.4, 1.9, 0.25, 0.9, MatQuad::Primary);
            }
        }),
        ("desert_cactus", [0.24, 0.40, 0.20, 1.0], 0.0, 0.88, |m| {
            m.add_frustum(0.0, 0.0, 0.0, 4.2, 0.55, 0.48, 6, MatQuad::Primary);
            m.add_box(0.85, 2.4, 0.0, 1.2, 0.5, 0.5, MatQuad::Primary);
            m.add_frustum(1.25, 0.0, 2.4, 3.8, 0.35, 0.32, 6, MatQuad::Primary);
        }),
        ("basalt_spire", [0.24, 0.19, 0.20, 1.0], 0.15, 0.82, |m| {
            m.add_frustum(0.0, 0.0, 0.0, 5.5, 1.6, 0.5, 6, MatQuad::Armor);
            m.add_frustum(1.1, 0.8, 0.0, 3.4, 1.0, 0.3, 6, MatQuad::Armor);
        }),
        ("cryo_crystal", [0.55, 0.84, 0.96, 1.0], 0.25, 0.25, |m| {
            m.add_frustum(0.0, 0.0, 0.0, 5.2, 1.1, 0.12, 6, MatQuad::Primary);
            m.add_frustum(-0.9, 0.6, 0.0, 3.4, 0.7, 0.1, 6, MatQuad::Primary);
        }),
        ("lunar_boulder", [0.46, 0.48, 0.52, 1.0], 0.05, 0.92, |m| {
            m.add_frustum(0.0, 0.0, 0.0, 2.2, 1.9, 1.1, 7, MatQuad::Armor);
        }),
        ("rock_massif_a", [0.42, 0.40, 0.37, 1.0], 0.05, 0.92, |m| {
            m.add_frustum(0.0, 0.0, 0.0, 12.0, 14.0, 8.5, 9, MatQuad::Armor);
            m.add_frustum(3.5, -2.5, 4.0, 16.5, 8.0, 2.5, 8, MatQuad::Armor);
            m.add_frustum(-4.0, 3.0, 2.0, 13.0, 7.5, 3.0, 7, MatQuad::Armor);
        }),
        ("rock_massif_b", [0.54, 0.44, 0.32, 1.0], 0.05, 0.90, |m| {
            m.add_frustum(0.0, 0.0, 0.0, 14.0, 14.0, 10.5, 8, MatQuad::Armor);
            m.add_frustum(-2.0, 1.5, 8.0, 17.5, 9.0, 6.5, 8, MatQuad::Armor);
        }),
        ("rock_massif_lava", [0.22, 0.17, 0.18, 1.0], 0.12, 0.85, |m| {
            m.add_frustum(0.0, 0.0, 0.0, 15.0, 14.0, 6.0, 7, MatQuad::Armor);
            m.add_frustum(2.5, 2.0, 0.0, 11.0, 9.0, 3.5, 6, MatQuad::Armor);
        }),
        ("rock_massif_ice", [0.68, 0.82, 0.92, 1.0], 0.18, 0.45, |m| {
            m.add_frustum(0.0, 0.0, 0.0, 16.0, 14.0, 4.5, 6, MatQuad::Primary);
            m.add_frustum(-3.5, -2.0, 0.0, 12.0, 8.5, 2.5, 6, MatQuad::Primary);
        }),
    ];

    for (name, color, metal, rough, build_fn) in specs {
        let mut m = MeshBuilder::new();
        build_fn(&mut m);
        let glb = m.to_glb(*color, *metal, *rough);
        let p = props_dir.join(format!("{name}.glb"));
        std::fs::write(&p, glb).map_err(|e| format!("write {}: {e}", p.display()))?;
    }
    Ok(())
}

pub fn generate_all(out_dir: &Path, units: &[UnitSpec]) -> Result<(), String> {
    let (diff, mask, mat) = build_unit_maps();
    for u in units {
        let glb_path = out_dir.join(&u.model);
        if let Some(parent) = glb_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
        }
        let mesh = build_unit_mesh(u);
        let glb = mesh.to_glb([0.75, 0.78, 0.82, 1.0], 0.35, 0.55);
        std::fs::write(&glb_path, glb).map_err(|e| format!("write {}: {e}", glb_path.display()))?;

        let stem = glb_path.to_string_lossy().trim_end_matches(".glb").to_string();
        write_png(Path::new(&format!("{stem}_diffuse.png")), 128, 128, &diff)?;
        write_png(Path::new(&format!("{stem}_mask.png")), 128, 128, &mask)?;
        write_png(Path::new(&format!("{stem}_material.png")), 128, 128, &mat)?;
    }
    generate_props(out_dir)?;
    Ok(())
}
