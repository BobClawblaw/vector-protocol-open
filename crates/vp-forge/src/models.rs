//! Pure-Rust procedural hard-surface PBR 3D glTF 2.0 (`.glb`) articulated model generator.
//!
//! Coordinate convention: glTF Y-up (`+Y` up, `+Z` forward, `+X` right).
//! Every unit GLB is a multi-node hierarchical scene with named animated sub-parts:
//! - `body`: main sloped chassis / hull / fuselage
//! - `turret`: yaw-tracking weapon turret or upper mech torso + visor
//! - `barrel`: recoiling cannons / railguns / missile launchers (child of `turret`)
//! - `leg_l`, `leg_r`: hip-pivoted bipedal mech legs (or `leg_fl`/`leg_fr`/`leg_bl`/`leg_br` for quads)
//! - `arm_l`, `arm_r`: shoulder-pivoted mech weapon or fabrication arms
//! - `rotor`, `rotor_l`, `rotor_r`: high-RPM VTOL lift rotors
//! - `radar_dish`: sweeping curved parabolic radar dish
//! - `spin_ring`, `spin_ring2`: counter-rotating glowing reactor/portal rings
//! - `drill`: reciprocating vertical extractor drill piston
//! - `gantry`: sweeping overhead factory fabrication bridge
//!
//! Every unit uses a high-detail 512x512 4-quadrant sci-fi panel PBR atlas matching its
//! sibling `_diffuse.png`, `_mask.png` (R=primary team, G=secondary team, B=emissive glow),
//! and `_material.png` (R=specular, G=gloss, B=metallic).

use crate::roster::UnitSpec;
use serde_json::json;
use std::f32::consts::{PI, TAU};
use std::path::Path;

#[derive(Clone, Copy)]
enum MatQuad {
    /// Brushed dark gunmetal / titanium chassis plating with panel seams.
    Armor,
    /// Primary team-colored sloped armor panels (Cyan / Amber).
    Primary,
    /// Secondary darker metallic team accent & trim plates.
    Secondary,
    /// Bright glowing emissive reactor / visor / thruster / coil core.
    Glow,
}

impl MatQuad {
    fn uv_rect(self) -> (f32, f32, f32, f32) {
        match self {
            MatQuad::Armor => (0.03, 0.03, 0.47, 0.47),
            MatQuad::Primary => (0.53, 0.03, 0.97, 0.47),
            MatQuad::Secondary => (0.03, 0.53, 0.47, 0.97),
            MatQuad::Glow => (0.53, 0.53, 0.97, 0.97),
        }
    }
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm3(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 1e-6 {
        [v[0] / l, v[1] / l, v[2] / l]
    } else {
        [0.0, 1.0, 0.0]
    }
}

fn hash_str(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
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

    fn is_empty(&self) -> bool {
        self.idx.is_empty()
    }

    fn push_tri(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], q: MatQuad) {
        let n = norm3(cross3(sub3(b, a), sub3(c, a)));
        let base = self.pos.len() as u32;
        let (u0, v0, u1, v1) = q.uv_rect();
        let um = 0.5 * (u0 + u1);
        self.pos.extend_from_slice(&[a, b, c]);
        self.norm.extend_from_slice(&[n, n, n]);
        self.uv.extend_from_slice(&[[u0, v0], [u1, v0], [um, v1]]);
        self.idx.extend_from_slice(&[base, base + 1, base + 2]);
    }

    fn push_quad_auto(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3], q: MatQuad) {
        let n = norm3(cross3(sub3(b, a), sub3(c, a)));
        let base = self.pos.len() as u32;
        let (u0, v0, u1, v1) = q.uv_rect();
        self.pos.extend_from_slice(&[a, b, c, d]);
        self.norm.extend_from_slice(&[n, n, n, n]);
        self.uv.extend_from_slice(&[[u0, v0], [u1, v0], [u1, v1], [u0, v1]]);
        self.idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    fn push_quad(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3], n: [f32; 3], q: MatQuad) {
        let base = self.pos.len() as u32;
        let (u0, v0, u1, v1) = q.uv_rect();
        self.pos.extend_from_slice(&[a, b, c, d]);
        self.norm.extend_from_slice(&[n, n, n, n]);
        self.uv.extend_from_slice(&[[u0, v0], [u1, v0], [u1, v1], [u0, v1]]);
        self.idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    /// Beveled / sloped trapezoidal armor hull centered at `(cx, cy, cz)`.
    /// `top_sx, top_sz` and `bot_sx, bot_sz` allow sleek sloped glacis, stealth facets,
    /// and tapered armor plating instead of flat rectangular boxes.
    #[allow(clippy::too_many_arguments)]
    fn add_prism(
        &mut self,
        cx: f32,
        y0: f32,
        y1: f32,
        cz: f32,
        bot_sx: f32,
        bot_sz: f32,
        top_sx: f32,
        top_sz: f32,
        top_z_shift: f32,
        q: MatQuad,
    ) {
        let (bx, bz) = (bot_sx * 0.5, bot_sz * 0.5);
        let (tx, tz) = (top_sx * 0.5, top_sz * 0.5);
        let b0 = [cx - bx, y0, cz + bz]; // front-left bottom
        let b1 = [cx + bx, y0, cz + bz]; // front-right bottom
        let b2 = [cx + bx, y0, cz - bz]; // back-right bottom
        let b3 = [cx - bx, y0, cz - bz]; // back-left bottom
        let tc = cz + top_z_shift;
        let t0 = [cx - tx, y1, tc + tz]; // front-left top
        let t1 = [cx + tx, y1, tc + tz]; // front-right top
        let t2 = [cx + tx, y1, tc - tz]; // back-right top
        let t3 = [cx - tx, y1, tc - tz]; // back-left top

        self.push_quad_auto(b0, b1, t1, t0, q); // front (+Z)
        self.push_quad_auto(b2, b3, t3, t2, q); // back (-Z)
        self.push_quad_auto(b1, b2, t2, t1, q); // right (+X)
        self.push_quad_auto(b3, b0, t0, t3, q); // left (-X)
        self.push_quad_auto(t0, t1, t2, t3, q); // top (+Y)
        self.push_quad_auto(b3, b2, b1, b0, q); // bottom (-Y)
    }

    /// Chamfered octagonal armor block (looks far sharper than a plain box).
    fn add_chamfer_box(
        &mut self,
        cx: f32,
        cy: f32,
        cz: f32,
        sx: f32,
        sy: f32,
        sz: f32,
        bevel: f32,
        q: MatQuad,
    ) {
        let b = bevel.min(sx * 0.28).min(sy * 0.28).min(sz * 0.28);
        let y0 = cy - sy * 0.5;
        let y1 = cy + sy * 0.5;
        // Lower bevel
        self.add_prism(cx, y0, y0 + b, cz, sx - 2.0 * b, sz - 2.0 * b, sx, sz, 0.0, q);
        // Core body
        self.add_prism(cx, y0 + b, y1 - b, cz, sx, sz, sx, sz, 0.0, q);
        // Upper bevel
        self.add_prism(cx, y1 - b, y1, cz, sx, sz, sx - 2.0 * b, sz - 2.0 * b, 0.0, q);
    }

    /// Plain box (used for fine mechanical struts, antennas, vents).
    fn add_box(&mut self, cx: f32, cy: f32, cz: f32, sx: f32, sy: f32, sz: f32, q: MatQuad) {
        self.add_prism(cx, cy - sy * 0.5, cy + sy * 0.5, cz, sx, sz, sx, sz, 0.0, q);
    }

    /// Angled tapered strut / leg segment between two 3D points `p0 -> p1` with rectangular/hex cross-section.
    fn add_limb(&mut self, p0: [f32; 3], p1: [f32; 3], r0: f32, r1: f32, segs: usize, q: MatQuad) {
        let dir = sub3(p1, p0);
        let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
        if len < 1e-4 {
            return;
        }
        let fwd = [dir[0] / len, dir[1] / len, dir[2] / len];
        let up_ref = if fwd[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let right = norm3(cross3(fwd, up_ref));
        let up = norm3(cross3(right, fwd));

        let ring_pt = |c: [f32; 3], r: f32, a: f32| -> [f32; 3] {
            let (s, co) = a.sin_cos();
            [
                c[0] + (right[0] * co + up[0] * s) * r,
                c[1] + (right[1] * co + up[1] * s) * r,
                c[2] + (right[2] * co + up[2] * s) * r,
            ]
        };

        for i in 0..segs {
            let a0 = (i as f32 / segs as f32) * TAU;
            let a1 = ((i + 1) as f32 / segs as f32) * TAU;
            let v00 = ring_pt(p0, r0, a0);
            let v10 = ring_pt(p0, r0, a1);
            let v11 = ring_pt(p1, r1, a1);
            let v01 = ring_pt(p1, r1, a0);
            self.push_quad_auto(v00, v10, v11, v01, q);
            if r1 > 0.01 {
                self.push_tri(p1, v01, v11, q);
            }
            if r0 > 0.01 {
                self.push_tri(p0, v10, v00, q);
            }
        }
    }

    /// Vertical tapered frustum/cylinder from `y0` (radius `r0`) to `y1` (radius `r1`).
    fn add_frustum(&mut self, cx: f32, cz: f32, y0: f32, y1: f32, r0: f32, r1: f32, segs: usize, q: MatQuad) {
        self.add_limb([cx, y0, cz], [cx, y1, cz], r0, r1, segs, q);
    }

    /// Horizontal barrel/fuselage tube along +Z from `z0` to `z1`.
    fn add_barrel(&mut self, cx: f32, cy: f32, z0: f32, z1: f32, r0: f32, r1: f32, segs: usize, q: MatQuad) {
        self.add_limb([cx, cy, z0], [cx, cy, z1], r0, r1, segs, q);
    }

    /// Smooth faceted dome / canopy / cupola centered at `(cx, cy, cz)`.
    fn add_dome(&mut self, cx: f32, cy: f32, cz: f32, rx: f32, ry: f32, rz: f32, segs: usize, rings: usize, q: MatQuad) {
        for r in 0..rings {
            let t0 = (r as f32 / rings as f32) * (PI * 0.5);
            let t1 = ((r + 1) as f32 / rings as f32) * (PI * 0.5);
            let (s0, c0) = t0.sin_cos();
            let (s1, c1) = t1.sin_cos();
            for i in 0..segs {
                let a0 = (i as f32 / segs as f32) * TAU;
                let a1 = ((i + 1) as f32 / segs as f32) * TAU;
                let p00 = [cx + a0.cos() * c0 * rx, cy + s0 * ry, cz + a0.sin() * c0 * rz];
                let p10 = [cx + a1.cos() * c0 * rx, cy + s0 * ry, cz + a1.sin() * c0 * rz];
                let p11 = [cx + a1.cos() * c1 * rx, cy + s1 * ry, cz + a1.sin() * c1 * rz];
                let p01 = [cx + a0.cos() * c1 * rx, cy + s1 * ry, cz + a0.sin() * c1 * rz];
                if r + 1 == rings {
                    self.push_tri(p00, p10, [cx, cy + ry, cz], q);
                } else {
                    self.push_quad_auto(p00, p10, p11, p01, q);
                }
            }
        }
    }

    /// Full smooth ellipsoid / reactor orb / teardrop nosecone.
    fn add_sphere(&mut self, cx: f32, cy: f32, cz: f32, rx: f32, ry: f32, rz: f32, segs: usize, rings: usize, q: MatQuad) {
        self.add_dome(cx, cy, cz, rx, ry, rz, segs, rings, q);
        // Bottom hemisphere
        for r in 0..rings {
            let t0 = -(r as f32 / rings as f32) * (PI * 0.5);
            let t1 = -((r + 1) as f32 / rings as f32) * (PI * 0.5);
            let (s0, c0) = t0.sin_cos();
            let (s1, c1) = t1.sin_cos();
            for i in 0..segs {
                let a0 = (i as f32 / segs as f32) * TAU;
                let a1 = ((i + 1) as f32 / segs as f32) * TAU;
                let p00 = [cx + a0.cos() * c0 * rx, cy + s0 * ry, cz + a0.sin() * c0 * rz];
                let p10 = [cx + a1.cos() * c0 * rx, cy + s0 * ry, cz + a1.sin() * c0 * rz];
                let p11 = [cx + a1.cos() * c1 * rx, cy + s1 * ry, cz + a1.sin() * c1 * rz];
                let p01 = [cx + a0.cos() * c1 * rx, cy + s1 * ry, cz + a0.sin() * c1 * rz];
                if r + 1 == rings {
                    self.push_tri(p10, p00, [cx, cy - ry, cz], q);
                } else {
                    self.push_quad_auto(p10, p00, p01, p11, q);
                }
            }
        }
    }

    /// Hollow 3D octagonal / circular ring (for reactors, portals, orbital rings, hover skirts).
    fn add_ring(&mut self, cx: f32, cy: f32, cz: f32, r_out: f32, r_in: f32, h: f32, segs: usize, q: MatQuad) {
        let (y0, y1) = (cy - h * 0.5, cy + h * 0.5);
        for i in 0..segs {
            let a0 = (i as f32 / segs as f32) * TAU;
            let a1 = ((i + 1) as f32 / segs as f32) * TAU;
            let (s0, c0) = a0.sin_cos();
            let (s1, c1) = a1.sin_cos();
            let o00 = [cx + c0 * r_out, y0, cz + s0 * r_out];
            let o10 = [cx + c1 * r_out, y0, cz + s1 * r_out];
            let o11 = [cx + c1 * r_out, y1, cz + s1 * r_out];
            let o01 = [cx + c0 * r_out, y1, cz + s0 * r_out];
            let i00 = [cx + c0 * r_in, y0, cz + s0 * r_in];
            let i10 = [cx + c1 * r_in, y0, cz + s1 * r_in];
            let i11 = [cx + c1 * r_in, y1, cz + s1 * r_in];
            let i01 = [cx + c0 * r_in, y1, cz + s0 * r_in];
            self.push_quad_auto(o00, o10, o11, o01, q); // outer wall
            self.push_quad_auto(i10, i00, i01, i11, q); // inner wall
            self.push_quad_auto(i01, o01, o11, i11, q); // top
            self.push_quad_auto(o00, i00, i10, o10, q); // bottom
        }
    }

    /// Swept tapered 3D aircraft wing (paired left + right automatically if `mirror` is true).
    #[allow(clippy::too_many_arguments)]
    fn add_swept_wing(
        &mut self,
        root_x: f32,
        root_y: f32,
        root_z: f32,
        span: f32,
        root_chord: f32,
        tip_chord: f32,
        sweep_z: f32,
        dihedral_y: f32,
        thick: f32,
        q: MatQuad,
    ) {
        for side in [-1.0f32, 1.0f32] {
            let rx = side * root_x;
            let tx = side * (root_x + span);
            let r_f = root_z + root_chord * 0.5;
            let r_b = root_z - root_chord * 0.5;
            let t_f = root_z + sweep_z + tip_chord * 0.5;
            let t_b = root_z + sweep_z - tip_chord * 0.5;
            let ty = root_y + dihedral_y;
            let ht = thick * 0.5;
            let tt = thick * 0.25;

            let rft = [rx, root_y + ht, r_f];
            let rbt = [rx, root_y + ht * 0.6, r_b];
            let tft = [tx, ty + tt, t_f];
            let tbt = [tx, ty + tt * 0.6, t_b];
            let rfb = [rx, root_y - ht, r_f];
            let rbb = [rx, root_y - ht * 0.6, r_b];
            let tfb = [tx, ty - tt, t_f];
            let tbb = [tx, ty - tt * 0.6, t_b];

            if side > 0.0 {
                self.push_quad_auto(rft, tft, tbt, rbt, q); // top
                self.push_quad_auto(rbb, tbb, tfb, rfb, q); // bottom
                self.push_quad_auto(rfb, tfb, tft, rft, q); // leading edge
                self.push_quad_auto(rbt, tbt, tbb, rbb, q); // trailing edge
                self.push_quad_auto(tfb, tbb, tbt, tft, q); // tip
            } else {
                self.push_quad_auto(rbt, tbt, tft, rft, q);
                self.push_quad_auto(rfb, tfb, tbb, rbb, q);
                self.push_quad_auto(rft, tft, tfb, rfb, q);
                self.push_quad_auto(rbb, tbb, tbt, rbt, q);
                self.push_quad_auto(tft, tbt, tbb, tfb, q);
            }
        }
    }

    /// Curved parabolic radar dish facing +Z (tilted slightly upward), pivoted around `(0, 0, 0)`.
    fn add_radar_dish(&mut self, r: f32, segs: usize) {
        let depth = r * 0.34;
        for i in 0..segs {
            let a0 = (i as f32 / segs as f32) * TAU;
            let a1 = ((i + 1) as f32 / segs as f32) * TAU;
            let (s0, c0) = a0.sin_cos();
            let (s1, c1) = a1.sin_cos();
            let center = [0.0, 0.0, -depth * 0.25];
            let mid0 = [c0 * r * 0.55, s0 * r * 0.55, depth * 0.25];
            let mid1 = [c1 * r * 0.55, s1 * r * 0.55, depth * 0.25];
            let rim0 = [c0 * r, s0 * r, depth];
            let rim1 = [c1 * r, s1 * r, depth];
            // Front reflective dish
            self.push_tri(center, mid0, mid1, MatQuad::Primary);
            self.push_quad_auto(mid0, rim0, rim1, mid1, MatQuad::Primary);
            // Back armor shell
            self.push_tri(center, mid1, mid0, MatQuad::Armor);
            self.push_quad_auto(mid1, rim1, rim0, mid0, MatQuad::Armor);
        }
        // Central glowing emitter feed horn
        self.add_barrel(0.0, 0.0, 0.0, depth * 1.65, r * 0.08, r * 0.05, 6, MatQuad::Armor);
        self.add_sphere(0.0, 0.0, depth * 1.75, r * 0.14, r * 0.14, r * 0.14, 8, 3, MatQuad::Glow);
    }

    /// Armored tank tread pod with beveled ends & road wheel caps on side `sx`.
    fn add_tread_pod(&mut self, sx: f32, y_bot: f32, w: f32, h: f32, len: f32) {
        // Outer track block with sloped front/back treads
        self.add_prism(sx, y_bot, y_bot + h, 0.0, w, len * 0.80, w * 0.96, len, 0.0, MatQuad::Armor);
        // Side armor skirt
        let skirt_x = sx + sx.signum() * (w * 0.42);
        self.add_prism(skirt_x, y_bot + h * 0.35, y_bot + h * 1.02, 0.0, w * 0.28, len * 0.92, w * 0.20, len * 0.84, 0.0, MatQuad::Secondary);
        // Glowing accent strip / drive hubs
        for k in [-0.36f32, 0.0, 0.36] {
            self.add_limb(
                [sx - w * 0.54, y_bot + h * 0.42, k * len],
                [sx + w * 0.54, y_bot + h * 0.42, k * len],
                h * 0.32,
                h * 0.32,
                8,
                MatQuad::Armor,
            );
        }
    }

    /// Tapered naval warship hull with V-prow bow, flared deck, and armored stern.
    fn add_warship_hull(&mut self, half_w: f32, y0: f32, y1: f32, len: f32, q_hull: MatQuad, q_deck: MatQuad) {
        let z_bow = len * 0.56;
        let z_mid_f = len * 0.22;
        let z_mid_b = -len * 0.30;
        let z_stern = -len * 0.48;
        let hw_bot = half_w * 0.72;
        let hw_stern = half_w * 0.78;
        // Bow wedge (V-prow)
        let bow_b = [0.0, y0 + (y1 - y0) * 0.25, z_bow * 0.90];
        let bow_t = [0.0, y1 * 1.06, z_bow];
        let fl_b = [-hw_bot, y0, z_mid_f];
        let fr_b = [hw_bot, y0, z_mid_f];
        let fl_t = [-half_w, y1, z_mid_f];
        let fr_t = [half_w, y1, z_mid_f];
        let bl_b = [-hw_bot * 0.9, y0, z_mid_b];
        let br_b = [hw_bot * 0.9, y0, z_mid_b];
        let bl_t = [-half_w * 0.95, y1, z_mid_b];
        let br_t = [half_w * 0.95, y1, z_mid_b];
        let sl_b = [-hw_stern * 0.75, y0 + 0.2, z_stern];
        let sr_b = [hw_stern * 0.75, y0 + 0.2, z_stern];
        let sl_t = [-hw_stern, y1 * 0.96, z_stern];
        let sr_t = [hw_stern, y1 * 0.96, z_stern];

        // Bow sides + foredeck
        self.push_quad_auto(fl_b, bow_b, bow_t, fl_t, q_hull);
        self.push_quad_auto(bow_b, fr_b, fr_t, bow_t, q_hull);
        self.push_tri(fl_t, fr_t, bow_t, q_deck);
        // Midship sides + main deck
        self.push_quad_auto(bl_b, fl_b, fl_t, bl_t, q_hull);
        self.push_quad_auto(fr_b, br_b, br_t, fr_t, q_hull);
        self.push_quad_auto(bl_t, br_t, fr_t, fl_t, q_deck);
        // Stern sides + stern deck + transom
        self.push_quad_auto(sl_b, bl_b, bl_t, sl_t, q_hull);
        self.push_quad_auto(br_b, sr_b, sr_t, br_t, q_hull);
        self.push_quad_auto(sl_t, sr_t, br_t, bl_t, q_deck);
        self.push_quad_auto(sr_b, sl_b, sl_t, sr_t, q_hull);
    }
}

struct PartNode {
    name: String,
    parent: Option<usize>,
    translation: [f32; 3],
    mesh: MeshBuilder,
}

struct SceneBuilder {
    nodes: Vec<PartNode>,
}

impl SceneBuilder {
    fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    fn add_node(&mut self, name: &str, parent: Option<usize>, translation: [f32; 3], mesh: MeshBuilder) -> usize {
        let idx = self.nodes.len();
        self.nodes.push(PartNode {
            name: name.to_string(),
            parent,
            translation,
            mesh,
        });
        idx
    }

    /// Pack all articulated nodes into a valid binary glTF 2.0 (`.glb`) referencing `diffuse_png`.
    fn write_glb(&self, path: &Path, diffuse_png: &str) -> Result<(), String> {
        let mut bin = Vec::<u8>::new();
        let mut buffer_views = Vec::<serde_json::Value>::new();
        let mut accessors = Vec::<serde_json::Value>::new();
        let mut meshes_json = Vec::<serde_json::Value>::new();
        let mut nodes_json = Vec::<serde_json::Value>::new();

        // Build children lists for each node
        let mut children_map: Vec<Vec<usize>> = vec![Vec::new(); self.nodes.len()];
        let mut root_children = Vec::<usize>::new();
        for (i, n) in self.nodes.iter().enumerate() {
            if let Some(p) = n.parent {
                children_map[p].push(i);
            } else {
                root_children.push(i);
            }
        }

        let push_bytes = |bin: &mut Vec<u8>, bvs: &mut Vec<serde_json::Value>, data: &[u8], target: u32| -> usize {
            while bin.len() % 4 != 0 {
                bin.push(0);
            }
            let offset = bin.len();
            bin.extend_from_slice(data);
            let idx = bvs.len();
            bvs.push(json!({
                "buffer": 0,
                "byteOffset": offset,
                "byteLength": data.len(),
                "target": target
            }));
            idx
        };

        for (i, node) in self.nodes.iter().enumerate() {
            let mesh_idx = if !node.mesh.is_empty() {
                let m = &node.mesh;
                let mut pos_bytes = Vec::with_capacity(m.pos.len() * 12);
                let mut norm_bytes = Vec::with_capacity(m.norm.len() * 12);
                let mut tan_bytes = Vec::with_capacity(m.norm.len() * 16);
                let mut uv_bytes = Vec::with_capacity(m.uv.len() * 8);
                let mut col_bytes = Vec::with_capacity(m.pos.len() * 16);
                let mut idx_bytes = Vec::with_capacity(m.idx.len() * 4);
                let mut min_p = [f32::INFINITY; 3];
                let mut max_p = [f32::NEG_INFINITY; 3];
                for p in &m.pos {
                    for k in 0..3 {
                        min_p[k] = min_p[k].min(p[k]);
                        max_p[k] = max_p[k].max(p[k]);
                        pos_bytes.extend_from_slice(&p[k].to_le_bytes());
                    }
                }
                let span_y = (max_p[1] - min_p[1]).max(0.5);
                let diag = ((max_p[0] - min_p[0]).powi(2)
                    + (max_p[1] - min_p[1]).powi(2)
                    + (max_p[2] - min_p[2]).powi(2))
                .sqrt()
                .max(1.0);
                let ao_rad = (diag * 0.24).clamp(0.8, 7.5);
                let ao_rad2 = ao_rad * ao_rad;
                let vcount = m.pos.len();
                let step = (vcount / 160).max(1);
                for vi in 0..vcount {
                    let p = m.pos[vi];
                    let n = m.norm[vi];
                    let uv = m.uv[vi];
                    // Keep glowing emissive plasma/visor quadrant at full 1.0 luminance!
                    let is_glow = uv[0] > 0.5 && uv[1] > 0.5;
                    let ao = if is_glow {
                        1.0f32
                    } else {
                        // 1. Ground-contact darkening near mesh foot/base
                        let h_t = ((p[1] - min_p[1]) / span_y).clamp(0.0, 1.0);
                        let ground_ao = 0.72 + 0.28 * (h_t * 2.2).clamp(0.0, 1.0);
                        // 2. Underbelly sky-hemisphere occlusion
                        let hemi_ao = 0.76 + 0.24 * (n[1] * 0.5 + 0.5).clamp(0.0, 1.0);
                        // 3. Analytical spatial cavity self-occlusion against nearby vertices
                        let mut occ = 0.0f32;
                        let mut samples = 0.0f32;
                        let mut j = vi % step;
                        while j < vcount {
                            if j != vi {
                                let q = m.pos[j];
                                let dx = q[0] - p[0];
                                let dy = q[1] - p[1];
                                let dz = q[2] - p[2];
                                let d2 = dx * dx + dy * dy + dz * dz;
                                if d2 > 1e-4 && d2 < ao_rad2 {
                                    let d = d2.sqrt();
                                    let front = (dx * n[0] + dy * n[1] + dz * n[2]) / d;
                                    if front > 0.14 {
                                        occ += front * (1.0 - d / ao_rad);
                                    }
                                    samples += 1.0;
                                }
                            }
                            j += step;
                        }
                        let cavity = if samples > 0.0 {
                            (1.0 - (occ / (samples * 0.45 + 2.5)).clamp(0.0, 0.42)).clamp(0.58, 1.0)
                        } else {
                            1.0
                        };
                        (ground_ao * hemi_ao * cavity).clamp(0.48, 1.0)
                    };
                    // Subtle cool-shadow tint in occluded cavities for AAA photographic depth
                    let r = ao * (0.97 + 0.03 * ao);
                    let g = ao * (0.98 + 0.02 * ao);
                    let b = (ao * 1.03).min(1.0);
                    col_bytes.extend_from_slice(&r.to_le_bytes());
                    col_bytes.extend_from_slice(&g.to_le_bytes());
                    col_bytes.extend_from_slice(&b.to_le_bytes());
                    col_bytes.extend_from_slice(&1.0f32.to_le_bytes());
                }
                for n in &m.norm {
                    for k in 0..3 {
                        norm_bytes.extend_from_slice(&n[k].to_le_bytes());
                    }
                    let up_ref = if n[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
                    let t = norm3(cross3(up_ref, *n));
                    tan_bytes.extend_from_slice(&t[0].to_le_bytes());
                    tan_bytes.extend_from_slice(&t[1].to_le_bytes());
                    tan_bytes.extend_from_slice(&t[2].to_le_bytes());
                    tan_bytes.extend_from_slice(&1.0f32.to_le_bytes());
                }
                for t in &m.uv {
                    uv_bytes.extend_from_slice(&t[0].to_le_bytes());
                    uv_bytes.extend_from_slice(&t[1].to_le_bytes());
                }
                for &ix in &m.idx {
                    idx_bytes.extend_from_slice(&ix.to_le_bytes());
                }

                let bv_pos = push_bytes(&mut bin, &mut buffer_views, &pos_bytes, 34962);
                let bv_norm = push_bytes(&mut bin, &mut buffer_views, &norm_bytes, 34962);
                let bv_tan = push_bytes(&mut bin, &mut buffer_views, &tan_bytes, 34962);
                let bv_uv = push_bytes(&mut bin, &mut buffer_views, &uv_bytes, 34962);
                let bv_col = push_bytes(&mut bin, &mut buffer_views, &col_bytes, 34962);
                let bv_idx = push_bytes(&mut bin, &mut buffer_views, &idx_bytes, 34963);

                let acc_pos = accessors.len();
                accessors.push(json!({
                    "bufferView": bv_pos, "componentType": 5126, "count": m.pos.len(),
                    "type": "VEC3", "min": min_p, "max": max_p
                }));
                let acc_norm = accessors.len();
                accessors.push(json!({
                    "bufferView": bv_norm, "componentType": 5126, "count": m.norm.len(),
                    "type": "VEC3"
                }));
                let acc_tan = accessors.len();
                accessors.push(json!({
                    "bufferView": bv_tan, "componentType": 5126, "count": m.norm.len(),
                    "type": "VEC4"
                }));
                let acc_uv = accessors.len();
                accessors.push(json!({
                    "bufferView": bv_uv, "componentType": 5126, "count": m.uv.len(),
                    "type": "VEC2"
                }));
                let acc_col = accessors.len();
                accessors.push(json!({
                    "bufferView": bv_col, "componentType": 5126, "count": m.pos.len(),
                    "type": "VEC4"
                }));
                let acc_idx = accessors.len();
                accessors.push(json!({
                    "bufferView": bv_idx, "componentType": 5125, "count": m.idx.len(),
                    "type": "SCALAR"
                }));

                let mi = meshes_json.len();
                meshes_json.push(json!({
                    "name": node.name,
                    "primitives": [{
                        "attributes": { "POSITION": acc_pos, "NORMAL": acc_norm, "TANGENT": acc_tan, "TEXCOORD_0": acc_uv, "COLOR_0": acc_col },
                        "indices": acc_idx,
                        "material": 0
                    }]
                }));
                Some(mi)
            } else {
                None
            };

            let mut nj = json!({
                "name": node.name,
                "translation": node.translation,
            });
            if let Some(mi) = mesh_idx {
                nj["mesh"] = json!(mi);
            }
            if !children_map[i].is_empty() {
                nj["children"] = json!(children_map[i]);
            }
            nodes_json.push(nj);
        }

        while bin.len() % 4 != 0 {
            bin.push(0);
        }

        let gltf = json!({
            "asset": { "version": "2.0", "generator": "vp-forge-articulated" },
            "scene": 0,
            "scenes": [{ "nodes": root_children }],
            "nodes": nodes_json,
            "meshes": meshes_json,
            "materials": [{
                "name": "vp_unit_mat",
                "pbrMetallicRoughness": {
                    "baseColorTexture": { "index": 0 },
                    "metallicFactor": 0.42,
                    "roughnessFactor": 0.48
                }
            }],
            "textures": [{ "source": 0 }],
            "images": [{ "uri": diffuse_png }],
            "buffers": [{ "byteLength": bin.len() }],
            "bufferViews": buffer_views,
            "accessors": accessors
        });

        let mut json_bytes = serde_json::to_vec(&gltf).map_err(|e| e.to_string())?;
        while json_bytes.len() % 4 != 0 {
            json_bytes.push(b' ');
        }

        let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
        let mut glb = Vec::with_capacity(total_len);
        glb.extend_from_slice(&0x46546C67u32.to_le_bytes()); // "glTF"
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total_len as u32).to_le_bytes());
        glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F534Au32.to_le_bytes()); // "JSON"
        glb.extend_from_slice(&json_bytes);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E4942u32.to_le_bytes()); // "BIN\0"
        glb.extend_from_slice(&bin);

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, &glb).map_err(|e| format!("write {}: {e}", path.display()))
    }
}

/// Helper: builds a true 2-joint articulated bipedal mech leg (`hip` -> `shin` child).
/// Pivots hip at `hip_pos` and knee at `[0.0, knee_y, knee_z]` so `anim.rs` bends knees naturally!
#[allow(clippy::too_many_arguments)]
fn add_articulated_mech_leg(
    sc: &mut SceneBuilder,
    parent: usize,
    hip_name: &str,
    shin_name: &str,
    hip_pos: [f32; 3],
    hip_y: f32,
    thick: f32,
    heavy: bool,
    style: u64,
) {
    let knee_y = -hip_y * 0.48;
    let knee_z = if style % 2 == 0 { hip_y * 0.16 } else { -hip_y * 0.10 };
    let foot_y = -hip_y;
    let foot_z = hip_y * 0.06;

    // Upper thigh node pivoted at hip (0, 0, 0)
    let mut thigh = MeshBuilder::new();
    thigh.add_sphere(0.0, 0.0, 0.0, thick * 0.65, thick * 0.65, thick * 0.65, 8, 3, MatQuad::Armor);
    thigh.add_limb([0.0, 0.0, 0.0], [0.0, knee_y, knee_z], thick * 0.58, thick * 0.46, 6, MatQuad::Primary);
    thigh.add_sphere(0.0, knee_y, knee_z, thick * 0.48, thick * 0.48, thick * 0.48, 8, 3, MatQuad::Secondary);
    let hip_idx = sc.add_node(hip_name, Some(parent), hip_pos, thigh);

    // Lower shin + armored greave + splayed foot pivoted at knee (0, 0, 0)
    let dy = foot_y - knee_y;
    let dz = foot_z - knee_z;
    let mut shin = MeshBuilder::new();
    shin.add_chamfer_box(0.0, 0.0, thick * 0.24, thick * 1.08, thick * 0.92, thick * 0.90, thick * 0.18, MatQuad::Secondary);
    shin.add_limb([0.0, 0.0, 0.0], [0.0, dy + thick * 0.45, dz], thick * 0.46, thick * 0.54, 6, MatQuad::Armor);
    if heavy {
        shin.add_prism(0.0, dy + thick * 0.40, 0.0, dz + thick * 0.18, thick * 1.18, thick * 0.82, thick * 0.96, thick * 0.70, 0.0, MatQuad::Primary);
    }
    shin.add_prism(0.0, dy, dy + thick * 0.52, dz + thick * 0.36, thick * 1.38, thick * 1.58, thick * 0.96, thick * 1.12, -thick * 0.15, MatQuad::Armor);
    shin.add_prism(0.0, dy, dy + thick * 0.38, dz - thick * 0.52, thick * 0.96, thick * 0.76, thick * 0.76, thick * 0.56, 0.0, MatQuad::Secondary);
    sc.add_node(shin_name, Some(hip_idx), [0.0, knee_y, knee_z], shin);
}

/// Helper: builds an articulated spider leg pivoted at hip `(0, 0, 0)`, reaching outward along `(dx, dz)`.
fn build_spider_leg(dx: f32, dz: f32, reach: f32, hip_y: f32, thick: f32) -> MeshBuilder {
    let mut m = MeshBuilder::new();
    let len = (dx * dx + dz * dz).sqrt().max(1e-4);
    let (ux, uz) = (dx / len, dz / len);
    let knee = [ux * reach * 0.62, hip_y * 0.42, uz * reach * 0.62];
    let tip = [ux * reach, -hip_y, uz * reach];
    m.add_sphere(0.0, 0.0, 0.0, thick * 0.6, thick * 0.6, thick * 0.6, 6, 2, MatQuad::Armor);
    m.add_limb([0.0, 0.0, 0.0], knee, thick * 0.52, thick * 0.42, 6, MatQuad::Primary);
    m.add_sphere(knee[0], knee[1], knee[2], thick * 0.55, thick * 0.55, thick * 0.55, 6, 2, MatQuad::Secondary);
    m.add_limb(knee, tip, thick * 0.40, thick * 0.20, 6, MatQuad::Armor);
    m
}

/// Build an articulated multi-node hard-surface 3D scene for any of the 109 original units.
fn build_unit_scene(u: &UnitSpec) -> SceneBuilder {
    let mut sc = SceneBuilder::new();
    let h = hash_str(&u.id);
    let r = u.radius.max(2.2) as f32;
    let bw = (u.mesh_bounds[0] as f32).max(r * 1.4);
    let bl = (u.mesh_bounds[1] as f32).max(r * 1.4);
    let bh = (u.mesh_bounds[2] as f32).max(r * 1.2);
    let tier2 = u.tier >= 2;
    let shape = u.shape_kind;

    // =========================================================================
    // 1. COMMANDERS (8 unique iconic bipedal war-mechs with articulated limbs!)
    // =========================================================================
    if shape.starts_with("commander") {
        let variant = (h % 8) as usize;
        let hip_y = bh * 0.44;
        let leg_x = r * 0.44;
        let heavy = shape == "commander_heavy" || variant % 3 == 1;
        let strider = shape == "commander_strider" || variant % 3 == 2;

        // Articulated pelvis/hips (`body`)
        let mut body = MeshBuilder::new();
        body.add_prism(0.0, hip_y - 0.9, hip_y + 1.0, 0.0, r * 0.95, r * 0.72, r * 0.75, r * 0.60, 0.0, MatQuad::Armor);
        body.add_chamfer_box(0.0, hip_y + 0.1, r * 0.22, r * 0.42, 1.3, r * 0.42, 0.25, MatQuad::Secondary);
        let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);

        // Left & right 2-joint hip + knee articulated legs
        add_articulated_mech_leg(&mut sc, body_idx, "leg_l", "shin_l", [-leg_x, hip_y, 0.0], hip_y, r * 0.28, heavy, h);
        add_articulated_mech_leg(&mut sc, body_idx, "leg_r", "shin_r", [leg_x, hip_y, 0.0], hip_y, r * 0.28, heavy, h);

        // Upper torso + shoulder shields + twin thruster pack (`turret` rotates toward target!)
        let torso_y = hip_y + 1.0;
        let mut torso = MeshBuilder::new();
        let chest_w = if heavy { r * 1.48 } else if strider { r * 1.18 } else { r * 1.32 };
        let chest_h = bh * 0.34;
        // Sculpted athletic V-tapered chest + dark armored collar
        torso.add_prism(0.0, 0.0, chest_h, 0.0, chest_w * 0.62, r * 0.66, chest_w, r * 0.94, 0.25, MatQuad::Primary);
        torso.add_prism(0.0, chest_h * 0.22, chest_h * 0.88, r * 0.38, chest_w * 0.48, r * 0.30, chest_w * 0.60, r * 0.20, 0.12, MatQuad::Secondary);
        // Glowing central fusion core + collar conduit
        torso.add_sphere(0.0, chest_h * 0.56, r * 0.48, r * 0.26, r * 0.26, r * 0.20, 10, 4, MatQuad::Glow);
        // Twin angled aerospace shoulder shields + glow accents
        for s in [-1.0f32, 1.0f32] {
            let px = s * (chest_w * 0.66);
            torso.add_prism(px, chest_h * 0.48, chest_h * 1.10, 0.0, r * 0.44, r * 0.76, r * 0.26, r * 0.52, -0.08, MatQuad::Primary);
            torso.add_prism(px + s * 0.12, chest_h * 0.94, chest_h * 1.24, -0.1, r * 0.22, r * 0.48, r * 0.10, r * 0.28, -0.12, MatQuad::Secondary);
            torso.add_box(px + s * 0.14, chest_h * 1.14, 0.05, 0.14, 0.16, r * 0.36, MatQuad::Glow);
            if variant % 2 == 1 {
                torso.add_prism(px + s * 0.18, chest_h * 1.18, chest_h * 1.65, -0.25, 0.14, 0.65, 0.06, 0.28, -0.22, MatQuad::Primary);
            }
        }
        // Sleek twin angled turbine jump-thrusters on back
        torso.add_prism(0.0, chest_h * 0.28, chest_h * 0.88, -r * 0.56, chest_w * 0.42, r * 0.36, chest_w * 0.32, r * 0.24, 0.06, MatQuad::Armor);
        for s in [-1.0f32, 1.0f32] {
            torso.add_limb([s * chest_w * 0.26, chest_h * 0.78, -r * 0.54], [s * chest_w * 0.36, chest_h * 0.18, -r * 0.76], 0.46, 0.34, 8, MatQuad::Secondary);
            torso.add_swept_wing(chest_w * 0.24, chest_h * 0.74, -r * 0.54, r * 0.46, 0.55, 0.22, -0.35, 0.55, 0.14, MatQuad::Primary);
        }
        let turret_idx = sc.add_node("turret", Some(body_idx), [0.0, torso_y, 0.0], torso);

        // Independently scanning sculpted Commander helmet + glowing panoramic visor (`head`)
        let head_y = chest_h + 0.12;
        let mut head = MeshBuilder::new();
        head.add_prism(0.0, 0.0, 2.0, 0.14, r * 0.46, r * 0.54, r * 0.34, r * 0.42, 0.08, MatQuad::Armor);
        head.add_prism(0.0, 0.65, 1.38, r * 0.26, r * 0.42, r * 0.22, r * 0.38, r * 0.15, 0.05, MatQuad::Glow);
        if variant == 0 || variant == 4 || variant == 7 {
            head.add_prism(0.0, 1.92, 3.1, -0.15, 0.22, 1.25, 0.08, 0.55, -0.24, MatQuad::Primary);
        }
        sc.add_node("head", Some(turret_idx), [0.0, head_y, 0.0], head);

        // Pulsing twin jump-pack plasma thruster plumes (`thruster`)
        let mut thr = MeshBuilder::new();
        for s in [-1.0f32, 1.0f32] {
            thr.add_sphere(s * chest_w * 0.36, 0.0, 0.0, 0.38, 0.34, 0.44, 8, 3, MatQuad::Glow);
        }
        sc.add_node("thruster", Some(turret_idx), [0.0, chest_h * 0.14, -r * 0.80], thr);

        // Articulated weapon arms (`arm_l` nano-lathe fabrication arm, `arm_r` primary pulse cannon arm)
        let sh_x = chest_w * 0.68;
        let sh_y = chest_h * 0.66;
        let mut arm_l = MeshBuilder::new();
        arm_l.add_limb([0.0, 0.0, 0.0], [-0.25, -2.1, 0.6], 0.62, 0.50, 6, MatQuad::Armor);
        arm_l.add_limb([-0.25, -2.1, 0.6], [-0.20, -2.2, 3.8], 0.58, 0.42, 8, MatQuad::Primary);
        arm_l.add_barrel(-0.20, -2.2, 3.6, 5.2, 0.30, 0.22, 8, MatQuad::Glow);
        arm_l.add_ring(-0.20, -2.2, 4.9, 0.52, 0.34, 0.26, 8, MatQuad::Glow);
        sc.add_node("arm_l", Some(turret_idx), [-sh_x, sh_y, 0.0], arm_l);

        let mut arm_r = MeshBuilder::new();
        arm_r.add_limb([0.0, 0.0, 0.0], [0.25, -2.1, 0.6], 0.62, 0.50, 6, MatQuad::Armor);
        arm_r.add_limb([0.25, -2.1, 0.6], [0.20, -2.2, 4.1], 0.62, 0.46, 8, MatQuad::Primary);
        sc.add_node("arm_r", Some(turret_idx), [sh_x, sh_y, 0.0], arm_r);

        // Recoiling heavy plasma barrel mounted on right arm
        let mut barrel = MeshBuilder::new();
        barrel.add_barrel(sh_x + 0.20, sh_y - 2.2, 3.8, 6.2, 0.36, 0.24, 10, MatQuad::Armor);
        barrel.add_barrel(sh_x + 0.20, sh_y - 2.2, 5.8, 6.6, 0.42, 0.30, 8, MatQuad::Glow);
        sc.add_node("barrel", Some(turret_idx), [0.0, 0.0, 0.0], barrel);

        return sc;
    }

    // =========================================================================
    // 2. SPIDER / QUAD WALKERS & COMBAT MEDICS & BOMB BOTS (4 articulated legs!)
    // =========================================================================
    if shape == "bot_spider" || shape == "combat_fabber" || shape == "combat_fabber_adv" || shape == "bot_bomb" {
        let hip_y = if shape == "bot_bomb" { r * 0.55 } else { r * 0.78 };
        let mut body = MeshBuilder::new();
        if shape == "bot_bomb" {
            // Glowing volatile plasma orb cradled in an angular dark exo-cage
            body.add_sphere(0.0, hip_y + r * 0.35, 0.0, r * 0.68, r * 0.62, r * 0.68, 12, 5, MatQuad::Glow);
            body.add_ring(0.0, hip_y + r * 0.35, 0.0, r * 0.78, r * 0.62, r * 0.26, 8, MatQuad::Armor);
            body.add_prism(0.0, hip_y + r * 0.75, hip_y + r * 1.05, 0.0, r * 0.55, r * 0.55, r * 0.3, r * 0.3, 0.0, MatQuad::Primary);
        } else {
            // Hexagonal armored spider carapace
            body.add_frustum(0.0, 0.0, hip_y - 0.3, hip_y + r * 0.55, r * 0.82, r * 0.64, 6, MatQuad::Primary);
            body.add_dome(0.0, hip_y + r * 0.45, 0.0, r * 0.58, r * 0.36, r * 0.68, 8, 3, MatQuad::Secondary);
            body.add_sphere(0.0, hip_y + r * 0.40, r * 0.56, r * 0.24, r * 0.16, r * 0.18, 8, 3, MatQuad::Glow);
        }
        let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);

        let leg_reach = r * 0.95;
        let leg_t = r * 0.20;
        let off = r * 0.42;
        sc.add_node("leg_fl", Some(body_idx), [-off, hip_y, off], build_spider_leg(-1.0, 0.85, leg_reach, hip_y, leg_t));
        sc.add_node("leg_fr", Some(body_idx), [off, hip_y, off], build_spider_leg(1.0, 0.85, leg_reach, hip_y, leg_t));
        sc.add_node("leg_bl", Some(body_idx), [-off, hip_y, -off], build_spider_leg(-1.0, -0.85, leg_reach, hip_y, leg_t));
        sc.add_node("leg_br", Some(body_idx), [off, hip_y, -off], build_spider_leg(1.0, -0.85, leg_reach, hip_y, leg_t));

        if shape != "bot_bomb" {
            let mut tur = MeshBuilder::new();
            tur.add_prism(0.0, 0.0, r * 0.42, 0.0, r * 0.56, r * 0.66, r * 0.42, r * 0.50, 0.0, MatQuad::Armor);
            let t_idx = sc.add_node("turret", Some(body_idx), [0.0, hip_y + r * 0.65, 0.0], tur);
            let mut bar = MeshBuilder::new();
            if shape.starts_with("combat_fabber") {
                // Dual glowing repair / reclaim pincer emitters
                for s in [-1.0f32, 1.0f32] {
                    bar.add_barrel(s * r * 0.24, r * 0.18, 0.0, r * 1.15, r * 0.10, r * 0.08, 6, MatQuad::Secondary);
                    bar.add_sphere(s * r * 0.24, r * 0.18, r * 1.22, r * 0.14, r * 0.14, r * 0.14, 6, 2, MatQuad::Glow);
                }
            } else {
                bar.add_barrel(0.0, r * 0.22, 0.0, r * 1.65, r * 0.16, r * 0.11, 8, MatQuad::Armor);
                bar.add_barrel(0.0, r * 0.22, r * 1.3, r * 1.75, r * 0.20, r * 0.15, 8, MatQuad::Glow);
            }
            sc.add_node("barrel", Some(t_idx), [0.0, 0.0, 0.0], bar);
        }
        return sc;
    }

    // =========================================================================
    // 3. BIPEDAL BOTS & MECHS (assault, heavy, sniper, grenadier, AA, scout, fabbers)
    // =========================================================================
    if shape.starts_with("bot_") || shape.starts_with("fabber_bot") {
        let heavy = shape == "bot_heavy" || tier2;
        let sniper = shape == "bot_sniper";
        let scout = shape == "bot_scout";
        let fab = shape.starts_with("fabber_bot");
        let missile = shape == "bot_missile" || shape == "bot_aa" || shape == "bot_grenadier";

        let hip_y = if sniper { r * 1.35 } else if scout { r * 0.92 } else { r * 1.05 };
        let leg_x = r * 0.42;

        let mut body = MeshBuilder::new();
        body.add_prism(0.0, hip_y - r * 0.18, hip_y + r * 0.24, 0.0, r * 0.72, r * 0.62, r * 0.60, r * 0.52, 0.0, MatQuad::Armor);
        let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);

        add_articulated_mech_leg(&mut sc, body_idx, "leg_l", "shin_l", [-leg_x, hip_y, 0.0], hip_y, r * 0.24, heavy, h);
        add_articulated_mech_leg(&mut sc, body_idx, "leg_r", "shin_r", [leg_x, hip_y, 0.0], hip_y, r * 0.24, heavy, h);

        let mut tur = MeshBuilder::new();
        let torso_h = if heavy { r * 0.92 } else if sniper { r * 0.72 } else { r * 0.78 };
        let torso_w = if heavy { r * 1.38 } else if scout { r * 0.85 } else { r * 1.05 };
        tur.add_prism(0.0, 0.0, torso_h, 0.0, torso_w * 0.76, r * 0.72, torso_w, r * 0.92, r * 0.12, MatQuad::Primary);
        // Shoulder pods for missile / AA / heavy / grenadier
        if missile || heavy {
            for s in [-1.0f32, 1.0f32] {
                tur.add_chamfer_box(s * (torso_w * 0.62), torso_h * 0.82, -r * 0.05, r * 0.46, r * 0.52, r * 0.72, 0.14, MatQuad::Secondary);
                if missile {
                    tur.add_sphere(s * (torso_w * 0.62), torso_h * 0.82, r * 0.35, r * 0.16, r * 0.16, r * 0.12, 6, 2, MatQuad::Glow);
                }
            }
        }
        let t_idx = sc.add_node("turret", Some(body_idx), [0.0, hip_y + r * 0.22, 0.0], tur);

        // Independently scanning visor / sensor head (`head`)
        let mut head = MeshBuilder::new();
        if scout {
            head.add_dome(0.0, -torso_h * 0.15, r * 0.15, r * 0.42, r * 0.36, r * 0.56, 8, 3, MatQuad::Glow);
        } else {
            head.add_prism(0.0, 0.0, r * 0.42, r * 0.08, r * 0.48, r * 0.52, r * 0.36, r * 0.40, 0.05, MatQuad::Armor);
            head.add_box(0.0, r * 0.22, r * 0.32, r * 0.42, r * 0.14, r * 0.14, MatQuad::Glow);
        }
        sc.add_node("head", Some(t_idx), [0.0, torso_h, 0.0], head);

        // Articulated arms & recoiling weapon barrel
        let mut arm_l = MeshBuilder::new();
        let mut arm_r = MeshBuilder::new();
        let mut bar = MeshBuilder::new();
        let ax = torso_w * 0.60;
        let ay = torso_h * 0.56;
        if fab {
            arm_l.add_limb([0.0, 0.0, 0.0], [-0.1, -r * 0.25, r * 0.95], r * 0.16, r * 0.12, 6, MatQuad::Armor);
            arm_r.add_limb([0.0, 0.0, 0.0], [0.1, -r * 0.25, r * 0.95], r * 0.16, r * 0.12, 6, MatQuad::Armor);
            bar.add_sphere(-ax - 0.1, ay - r * 0.25, r * 1.05, r * 0.16, r * 0.16, r * 0.16, 6, 2, MatQuad::Glow);
            bar.add_sphere(ax + 0.1, ay - r * 0.25, r * 1.05, r * 0.16, r * 0.16, r * 0.16, 6, 2, MatQuad::Glow);
        } else if sniper {
            arm_l.add_limb([0.0, 0.0, 0.0], [ax * 0.4, -r * 0.15, r * 0.75], r * 0.14, r * 0.12, 6, MatQuad::Armor);
            arm_r.add_limb([0.0, 0.0, 0.0], [0.0, -r * 0.15, r * 0.85], r * 0.16, r * 0.14, 6, MatQuad::Secondary);
            // Long sleek rail-lance with glowing accelerator rails
            bar.add_barrel(ax * 0.5, ay - r * 0.12, -r * 0.3, r * 2.55, r * 0.12, r * 0.08, 8, MatQuad::Armor);
            bar.add_barrel(ax * 0.5, ay - r * 0.02, r * 0.4, r * 2.45, r * 0.06, r * 0.05, 6, MatQuad::Glow);
        } else if heavy {
            arm_l.add_limb([0.0, 0.0, 0.0], [-0.15, -r * 0.2, r * 0.95], r * 0.24, r * 0.20, 6, MatQuad::Secondary);
            arm_r.add_limb([0.0, 0.0, 0.0], [0.15, -r * 0.2, r * 0.95], r * 0.24, r * 0.20, 6, MatQuad::Secondary);
            for s in [-1.0f32, 1.0f32] {
                bar.add_barrel(s * (ax + 0.15), ay - r * 0.2, r * 0.85, r * 1.85, r * 0.15, r * 0.11, 8, MatQuad::Armor);
                bar.add_barrel(s * (ax + 0.15), ay - r * 0.2, r * 1.65, r * 1.95, r * 0.17, r * 0.13, 8, MatQuad::Glow);
            }
        } else {
            arm_l.add_limb([0.0, 0.0, 0.0], [0.0, -r * 0.25, r * 0.65], r * 0.16, r * 0.13, 6, MatQuad::Armor);
            arm_r.add_limb([0.0, 0.0, 0.0], [0.0, -r * 0.20, r * 0.80], r * 0.17, r * 0.14, 6, MatQuad::Secondary);
            bar.add_barrel(ax, ay - r * 0.20, r * 0.70, r * 1.65, r * 0.11, r * 0.08, 8, MatQuad::Armor);
            bar.add_sphere(ax, ay - r * 0.20, r * 1.68, r * 0.10, r * 0.10, r * 0.12, 6, 2, MatQuad::Glow);
        }
        sc.add_node("arm_l", Some(t_idx), [-ax, ay, 0.0], arm_l);
        sc.add_node("arm_r", Some(t_idx), [ax, ay, 0.0], arm_r);
        sc.add_node("barrel", Some(t_idx), [0.0, 0.0, 0.0], bar);
        if scout {
            let mut dish = MeshBuilder::new();
            dish.add_radar_dish(r * 0.36, 8);
            sc.add_node("radar_dish", Some(t_idx), [0.0, torso_h + r * 0.45, -r * 0.2], dish);
        }
        return sc;
    }

    // =========================================================================
    // 4. TANKS, HOVER TANKS, ARTILLERY, AA VEHICLES, SCOUT CARS, VEHICLE FABBERS
    // =========================================================================
    if shape.starts_with("tank_") || shape == "aa_veh" || shape == "veh_scout" || shape.starts_with("fabber_veh") {
        let heavy = shape == "tank_heavy" || shape == "tank_laser_adv" || tier2;
        let hover = shape == "tank_hover" || shape == "tank_laser_adv";
        let arty = shape == "tank_mortar";
        let flame = shape == "tank_flame";
        let aa = shape == "aa_veh";
        let scout = shape == "veh_scout";
        let fab = shape.starts_with("fabber_veh");

        let hull_w = if heavy { r * 1.72 } else if scout { r * 1.18 } else { r * 1.48 };
        let hull_l = if heavy { r * 2.38 } else if scout { r * 1.92 } else { r * 2.15 };
        let hull_h = if heavy { r * 0.72 } else { r * 0.58 };
        let y_base = if hover { r * 0.26 } else { r * 0.18 };

        let mut body = MeshBuilder::new();
        if hover {
            // Sleek beveled hover-skirt + glowing plasma hover thrusters
            body.add_prism(0.0, y_base, y_base + hull_h * 0.55, 0.0, hull_w * 1.12, hull_l * 1.05, hull_w * 0.92, hull_l * 0.90, 0.0, MatQuad::Armor);
            body.add_prism(0.0, y_base + hull_h * 0.55, y_base + hull_h * 1.12, 0.0, hull_w * 0.88, hull_l * 0.86, hull_w * 0.66, hull_l * 0.66, -r * 0.1, MatQuad::Primary);
            for (gx, gz) in [(-hull_w * 0.34, hull_l * 0.26), (hull_w * 0.34, hull_l * 0.26), (-hull_w * 0.34, -hull_l * 0.26), (hull_w * 0.34, -hull_l * 0.26)] {
                body.add_ring(gx, y_base * 0.7, gz, r * 0.28, r * 0.14, 0.16, 8, MatQuad::Glow);
            }
        } else if scout {
            // 4-wheel fast recon buggy with sloped hood & roll-cage
            body.add_prism(0.0, y_base + 0.25, y_base + hull_h * 1.05, 0.0, hull_w * 0.86, hull_l * 0.95, hull_w * 0.68, hull_l * 0.68, -r * 0.12, MatQuad::Primary);
            body.add_dome(0.0, y_base + hull_h * 1.0, 0.0, hull_w * 0.32, hull_h * 0.45, hull_l * 0.28, 8, 3, MatQuad::Glow);
            for sx in [-hull_w * 0.52, hull_w * 0.52] {
                for sz in [-hull_l * 0.34, hull_l * 0.34] {
                    body.add_limb([sx - 0.22, r * 0.34, sz], [sx + 0.22, r * 0.34, sz], r * 0.34, r * 0.34, 10, MatQuad::Armor);
                }
            }
        } else {
            // Sloped glacis main hull + twin armored tread pods
            body.add_prism(0.0, y_base, y_base + hull_h, 0.0, hull_w * 0.78, hull_l * 0.96, hull_w * 0.66, hull_l * 0.72, -r * 0.14, MatQuad::Primary);
            // Front sloped nose armor wedge
            body.add_prism(0.0, y_base + hull_h * 0.12, y_base + hull_h * 0.92, hull_l * 0.36, hull_w * 0.72, hull_l * 0.30, hull_w * 0.60, hull_l * 0.10, -hull_l * 0.08, MatQuad::Secondary);
            // Rear engine grille + glowing exhaust vents
            body.add_chamfer_box(0.0, y_base + hull_h * 0.75, -hull_l * 0.34, hull_w * 0.58, hull_h * 0.52, hull_l * 0.26, 0.15, MatQuad::Armor);
            body.add_box(0.0, y_base + hull_h * 0.62, -hull_l * 0.47, hull_w * 0.42, hull_h * 0.20, 0.14, MatQuad::Glow);
            // Twin armored track sponsons
            body.add_tread_pod(-hull_w * 0.48, 0.0, hull_w * 0.28, hull_h * 0.92, hull_l);
            body.add_tread_pod(hull_w * 0.48, 0.0, hull_w * 0.28, hull_h * 0.92, hull_l);
            if flame {
                // Heavy angled dozer ram blade on front
                body.add_prism(0.0, 0.08, y_base + hull_h * 0.95, hull_l * 0.55, hull_w * 1.15, 0.38, hull_w * 1.05, 0.22, -0.18, MatQuad::Secondary);
            }
        }
        let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);

        if scout {
            let mut dish = MeshBuilder::new();
            dish.add_radar_dish(r * 0.42, 8);
            sc.add_node("radar_dish", Some(body_idx), [0.0, y_base + hull_h * 1.55, -r * 0.2], dish);
            return sc;
        }

        // Independent yaw-tracking turret (`turret`)
        let tur_y = y_base + hull_h * 0.96;
        let tur_z = if arty { -hull_l * 0.12 } else { -hull_l * 0.02 };
        let mut tur = MeshBuilder::new();
        let tw = if heavy { hull_w * 0.64 } else { hull_w * 0.54 };
        let tl = if heavy { hull_l * 0.56 } else { hull_l * 0.46 };
        let th = if heavy { r * 0.56 } else { r * 0.44 };
        tur.add_prism(0.0, 0.0, th, 0.0, tw, tl, tw * 0.74, tl * 0.74, -r * 0.08, MatQuad::Primary);
        tur.add_prism(0.0, th * 0.15, th * 0.85, -tl * 0.40, tw * 0.82, tl * 0.26, tw * 0.72, tl * 0.22, 0.0, MatQuad::Secondary);
        // Turret optics & glowing status strip
        tur.add_dome(tw * 0.18, th, -tl * 0.06, tw * 0.18, th * 0.35, tw * 0.18, 8, 3, MatQuad::Armor);
        tur.add_box(0.0, th * 0.68, tl * 0.42, tw * 0.36, th * 0.16, 0.16, MatQuad::Glow);
        let t_idx = sc.add_node("turret", Some(body_idx), [0.0, tur_y, tur_z], tur);

        // Recoiling gun barrel / missile pod / fabber arm (`barrel`)
        let mut bar = MeshBuilder::new();
        let by = th * 0.52;
        if fab {
            bar.add_limb([0.0, by, tl * 0.2], [0.0, by + r * 0.38, tl * 0.95], r * 0.14, r * 0.11, 6, MatQuad::Armor);
            bar.add_sphere(0.0, by + r * 0.38, tl * 1.05, r * 0.20, r * 0.20, r * 0.20, 8, 3, MatQuad::Glow);
        } else if aa {
            // Angled quad missile pod box
            bar.add_prism(0.0, by, by + r * 0.65, 0.0, tw * 0.92, tl * 0.88, tw * 0.88, tl * 0.80, -r * 0.2, MatQuad::Secondary);
            for sx in [-tw * 0.25, tw * 0.25] {
                bar.add_limb([sx, by + r * 0.18, 0.0], [sx, by + r * 0.68, r * 0.95], r * 0.14, r * 0.14, 6, MatQuad::Glow);
            }
        } else if arty {
            // Elevated heavy siege howitzer
            bar.add_limb([0.0, by, 0.0], [0.0, by + r * 0.95, r * 1.75], r * 0.24, r * 0.18, 10, MatQuad::Armor);
            bar.add_limb([0.0, by + r * 0.82, r * 1.52], [0.0, by + r * 1.02, r * 1.88], r * 0.24, r * 0.22, 8, MatQuad::Glow);
        } else if heavy {
            // Twin heavy railgun / plasma cannon barrels with muzzle brakes
            for s in [-tw * 0.20, tw * 0.20] {
                bar.add_barrel(s, by, tl * 0.15, r * 1.95, r * 0.15, r * 0.11, 8, MatQuad::Armor);
                bar.add_barrel(s, by, r * 1.70, r * 2.02, r * 0.18, r * 0.14, 8, MatQuad::Glow);
            }
        } else if flame {
            // Thick twin pressurized incinerator barrels
            bar.add_barrel(0.0, by, tl * 0.1, r * 1.55, r * 0.24, r * 0.20, 8, MatQuad::Armor);
            bar.add_barrel(0.0, by, r * 1.38, r * 1.65, r * 0.26, r * 0.28, 8, MatQuad::Glow);
        } else {
            // Sleek single laser cannon with glowing cooling fins
            bar.add_barrel(0.0, by, tl * 0.15, r * 1.75, r * 0.14, r * 0.10, 8, MatQuad::Armor);
            bar.add_barrel(0.0, by, r * 1.48, r * 1.82, r * 0.16, r * 0.12, 8, MatQuad::Glow);
        }
        sc.add_node("barrel", Some(t_idx), [0.0, 0.0, 0.0], bar);
        return sc;
    }

    // =========================================================================
    // 5. AIRCRAFT (swept-wing fighters, stealth bombers, VTOL gunships & transports!)
    // =========================================================================
    if shape.starts_with("air_") {
        let mut body = MeshBuilder::new();
        let gunship = shape == "air_gunship";
        let transport = shape == "air_transport";
        let bomber = shape == "air_bomber" || shape == "air_bomber_adv";
        let scout = shape == "air_scout";
        let fab = shape.starts_with("air_fabber");

        if gunship || transport || fab {
            // Aggressive armored VTOL fuselage + cockpit + twin side engine nacelles + spinning rotors!
            let f_len = if transport { r * 2.7 } else { r * 2.2 };
            let f_w = if transport { r * 1.05 } else { r * 0.78 };
            body.add_prism(0.0, -r * 0.25, r * 0.55, 0.0, f_w * 0.85, f_len * 0.92, f_w * 0.65, f_len * 0.70, -r * 0.1, MatQuad::Primary);
            // Tapered nosecone & glowing cockpit canopy
            body.add_prism(0.0, -r * 0.15, r * 0.42, f_len * 0.52, f_w * 0.65, f_len * 0.35, f_w * 0.25, f_len * 0.12, -f_len * 0.1, MatQuad::Armor);
            body.add_dome(0.0, r * 0.36, f_len * 0.22, f_w * 0.36, r * 0.28, f_len * 0.24, 8, 3, MatQuad::Glow);
            // Stub weapon wings & twin ducted rotor pylons
            body.add_swept_wing(f_w * 0.38, r * 0.18, 0.0, r * 1.15, r * 0.68, r * 0.40, -r * 0.18, r * 0.10, 0.22, MatQuad::Secondary);
            // Twin tailbooms + stabilizer
            for s in [-1.0f32, 1.0f32] {
                body.add_barrel(s * f_w * 0.36, r * 0.16, -f_len * 0.85, -f_len * 0.30, 0.22, 0.26, 6, MatQuad::Armor);
                body.add_ring(s * (f_w * 0.38 + r * 1.05), r * 0.28, 0.0, r * 0.64, r * 0.52, 0.26, 10, MatQuad::Armor);
            }
            body.add_box(0.0, r * 0.32, -f_len * 0.82, f_w * 1.25, 0.16, 0.55, MatQuad::Primary);
            let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);

            // Spinning VTOL lift rotors (`rotor_l`, `rotor_r`)
            for (rname, side) in [("rotor_l", -1.0f32), ("rotor_r", 1.0f32)] {
                let mut rot = MeshBuilder::new();
                rot.add_frustum(0.0, 0.0, -0.1, 0.22, 0.18, 0.12, 6, MatQuad::Glow);
                rot.add_box(0.0, 0.10, 0.0, r * 1.05, 0.07, 0.18, MatQuad::Secondary);
                rot.add_box(0.0, 0.10, 0.0, 0.18, 0.07, r * 1.05, MatQuad::Secondary);
                sc.add_node(rname, Some(body_idx), [side * (f_w * 0.38 + r * 1.05), r * 0.32, 0.0], rot);
            }

            if gunship {
                // Slewing chin autocannon turret
                let mut tur = MeshBuilder::new();
                tur.add_dome(0.0, -0.25, 0.0, 0.42, 0.28, 0.48, 8, 3, MatQuad::Armor);
                let t_idx = sc.add_node("turret", Some(body_idx), [0.0, -r * 0.22, f_len * 0.38], tur);
                let mut bar = MeshBuilder::new();
                bar.add_barrel(0.0, -0.28, 0.0, r * 1.25, 0.14, 0.10, 8, MatQuad::Glow);
                sc.add_node("barrel", Some(t_idx), [0.0, 0.0, 0.0], bar);
            }
            return sc;
        }

        // Fixed-wing jet fighter / T2 forward-swept fighter / flying-wing stealth bomber / needle scout
        let f_len = if bomber { r * 2.5 } else if scout { r * 2.1 } else { r * 2.4 };
        let f_w = if bomber { r * 1.1 } else { r * 0.62 };
        // Tapered sleek fuselage
        body.add_barrel(0.0, 0.0, -f_len * 0.48, f_len * 0.25, f_w * 0.56, f_w * 0.48, 8, MatQuad::Primary);
        body.add_barrel(0.0, 0.0, f_len * 0.25, f_len * 0.65, f_w * 0.48, 0.08, 8, MatQuad::Armor);
        // Bubble cockpit canopy
        body.add_dome(0.0, f_w * 0.32, f_len * 0.16, f_w * 0.34, f_w * 0.32, f_len * 0.24, 8, 3, MatQuad::Glow);
        // Swept wings (forward-swept for T2 fighter, broad flying-wing for bomber, razor delta for T1 fighter)
        let sweep = if tier2 && shape == "air_fighter_adv" {
            r * 0.55
        } else if bomber {
            -r * 0.95
        } else {
            -r * 0.85
        };
        let span = if bomber { r * 2.25 } else if scout { r * 1.45 } else { r * 1.70 };
        let chord = if bomber { r * 1.45 } else { r * 1.05 };
        body.add_swept_wing(f_w * 0.34, 0.0, -r * 0.12, span, chord, chord * 0.28, sweep, if bomber { -0.15 } else { 0.18 }, 0.22, MatQuad::Primary);
        // Twin canted V-tailfins + glowing intake nacelles
        for s in [-1.0f32, 1.0f32] {
            body.add_prism(s * f_w * 0.55, 0.08, r * 0.68, -f_len * 0.38, 0.14, r * 0.72, 0.08, r * 0.32, -r * 0.22, MatQuad::Secondary);
            body.add_barrel(s * f_w * 0.34, 0.0, -f_len * 0.56, -f_len * 0.28, 0.24, 0.30, 8, MatQuad::Armor);
            // Wingtip strobe beacon
            body.add_sphere(s * (f_w * 0.34 + span), if bomber { -0.15 } else { 0.18 }, -r * 0.12 + sweep, 0.14, 0.14, 0.20, 6, 2, MatQuad::Glow);
        }
        let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);

        // Pulsing volumetric plasma afterburner exhaust cones (`thruster` pulses smoothly!)
        let mut thr = MeshBuilder::new();
        for s in [-1.0f32, 1.0f32] {
            thr.add_barrel(s * f_w * 0.34, 0.0, -f_len * 0.54, -f_len * 0.54 - r * 0.95, 0.24, 0.04, 8, MatQuad::Glow);
        }
        sc.add_node("thruster", Some(body_idx), [0.0, 0.0, 0.0], thr);

        if scout {
            let mut dish = MeshBuilder::new();
            dish.add_ring(0.0, 0.0, 0.0, r * 0.55, r * 0.32, 0.14, 10, MatQuad::Glow);
            sc.add_node("spin_ring", Some(body_idx), [0.0, -r * 0.30, 0.0], dish);
        }
        return sc;
    }

    // =========================================================================
    // 6. NAVAL WARSHIPS & SUBMARINES (tapered V-bow hulls, bridges, slewing deck turrets!)
    // =========================================================================
    if shape.starts_with("sea_") {
        let mut body = MeshBuilder::new();
        let is_sub = shape.contains("sub");
        if is_sub {
            // Sleek teardrop submarine hull + conning tower + dive planes + glowing prop ring
            body.add_sphere(0.0, 0.0, 0.0, r * 0.64, r * 0.46, r * 2.15, 12, 5, MatQuad::Armor);
            body.add_prism(0.0, r * 0.32, r * 0.96, r * 0.32, r * 0.36, r * 0.95, r * 0.26, r * 0.65, -r * 0.08, MatQuad::Primary);
            body.add_swept_wing(r * 0.22, r * 0.58, r * 0.38, r * 0.48, 0.45, 0.28, -0.1, 0.0, 0.10, MatQuad::Secondary);
            body.add_box(0.0, r * 0.72, r * 0.72, r * 0.24, 0.14, 0.14, MatQuad::Glow);
            let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);
            let mut rot = MeshBuilder::new();
            rot.add_ring(0.0, 0.0, 0.0, r * 0.36, r * 0.22, 0.18, 8, MatQuad::Glow);
            sc.add_node("spin_ring", Some(body_idx), [0.0, 0.0, -r * 2.05], rot);
            return sc;
        }

        let ship_len = if shape == "sea_battleship" || shape == "sea_carrier" { r * 3.4 } else { r * 2.8 };
        let half_w = r * 0.78;
        let deck_y = r * 0.52;
        body.add_warship_hull(half_w, -0.2, deck_y, ship_len, MatQuad::Armor, MatQuad::Secondary);
        // Stepped armored superstructure bridge
        body.add_prism(0.0, deck_y, deck_y + r * 0.65, -ship_len * 0.06, half_w * 0.95, ship_len * 0.34, half_w * 0.70, ship_len * 0.24, 0.0, MatQuad::Primary);
        body.add_prism(0.0, deck_y + r * 0.65, deck_y + r * 1.12, -ship_len * 0.04, half_w * 0.64, ship_len * 0.18, half_w * 0.50, ship_len * 0.14, 0.0, MatQuad::Armor);
        body.add_box(0.0, deck_y + r * 0.95, -ship_len * 0.04 + ship_len * 0.08, half_w * 0.46, 0.20, 0.14, MatQuad::Glow);
        let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);

        // Spinning mast radar dish
        let mut dish = MeshBuilder::new();
        dish.add_radar_dish(r * 0.36, 8);
        sc.add_node("radar_dish", Some(body_idx), [0.0, deck_y + r * 1.42, -ship_len * 0.05], dish);

        // Fore deck slewing turret
        let mut tur = MeshBuilder::new();
        tur.add_prism(0.0, 0.0, r * 0.44, 0.0, half_w * 0.72, r * 0.76, half_w * 0.56, r * 0.56, 0.0, MatQuad::Primary);
        let t_idx = sc.add_node("turret", Some(body_idx), [0.0, deck_y + 0.05, ship_len * 0.24], tur);
        let mut bar = MeshBuilder::new();
        let barrels = if shape == "sea_battleship" { 3 } else { 2 };
        for k in 0..barrels {
            let off = (k as f32 - (barrels as f32 - 1.0) * 0.5) * (r * 0.24);
            bar.add_barrel(off, r * 0.24, 0.0, r * 1.45, r * 0.11, r * 0.08, 8, MatQuad::Armor);
            bar.add_barrel(off, r * 0.24, r * 1.32, r * 1.52, r * 0.13, r * 0.10, 6, MatQuad::Glow);
        }
        sc.add_node("barrel", Some(t_idx), [0.0, 0.0, 0.0], bar);
        return sc;
    }

    // =========================================================================
    // 7. ORBITAL UNITS & INTERPLANETARY SUPERSTRUCTURES
    // =========================================================================
    if shape.starts_with("orb_") {
        let mut body = MeshBuilder::new();
        body.add_frustum(0.0, 0.0, -r * 0.35, r * 0.35, r * 0.92, r * 0.72, 8, MatQuad::Primary);
        body.add_dome(0.0, r * 0.32, 0.0, r * 0.58, r * 0.40, r * 0.58, 10, 4, MatQuad::Armor);
        body.add_sphere(0.0, 0.0, 0.0, r * 0.45, r * 0.45, r * 0.45, 10, 4, MatQuad::Glow);
        // Solar wing arrays
        body.add_swept_wing(r * 0.72, 0.0, 0.0, r * 1.35, r * 0.85, r * 0.65, 0.0, 0.0, 0.16, MatQuad::Secondary);
        let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);

        let mut ring = MeshBuilder::new();
        ring.add_ring(0.0, 0.0, 0.0, r * 1.45, r * 1.22, 0.30, 14, MatQuad::Glow);
        sc.add_node("spin_ring", Some(body_idx), [0.0, 0.0, 0.0], ring);
        return sc;
    }

    // =========================================================================
    // 8. FACTORIES (open exoskeleton arch ribs + holographic pad + sweeping gantry!)
    // =========================================================================
    if shape.starts_with("factory_") {
        let mut body = MeshBuilder::new();
        let fw = bw * 0.94;
        let fl = bl * 0.94;
        let fh = bh * 0.94;
        // Heavy chamfered octagonal-feel industrial foundation plinth
        body.add_prism(0.0, 0.0, fh * 0.16, 0.0, fw * 1.04, fl * 1.04, fw * 0.96, fl * 0.96, 0.0, MatQuad::Armor);
        // Floor alignment rails + flank reactor pods
        for s in [-1.0f32, 1.0f32] {
            body.add_box(s * fw * 0.26, fh * 0.19, fl * 0.06, 0.26, 0.18, fl * 0.70, MatQuad::Glow);
            // Low flank armored reactor pods + glowing coolant conduits
            body.add_prism(s * fw * 0.41, fh * 0.16, fh * 0.58, -fl * 0.05, fw * 0.20, fl * 0.84, fw * 0.14, fl * 0.72, 0.0, MatQuad::Primary);
            body.add_barrel(s * fw * 0.48, fh * 0.42, -fl * 0.38, fl * 0.26, fh * 0.07, fh * 0.07, 8, MatQuad::Secondary);
            body.add_barrel(s * fw * 0.34, fh * 0.52, -fl * 0.36, fl * 0.28, fh * 0.04, fh * 0.04, 6, MatQuad::Glow);
        }
        // 3 dramatic arched exoskeleton ribs spanning over the open assembly bay!
        for kz in [-0.34f32, -0.08, 0.18] {
            let z = fl * kz;
            for s in [-1.0f32, 1.0f32] {
                body.add_limb([s * fw * 0.44, fh * 0.18, z], [s * fw * 0.38, fh * 0.86, z], fw * 0.048, fw * 0.040, 6, MatQuad::Armor);
                body.add_limb([s * fw * 0.38, fh * 0.86, z], [s * fw * 0.20, fh * 1.08, z], fw * 0.040, fw * 0.036, 6, MatQuad::Primary);
            }
            body.add_limb([-fw * 0.20, fh * 1.08, z], [fw * 0.20, fh * 1.08, z], fw * 0.036, fw * 0.036, 6, MatQuad::Secondary);
        }
        // Rear power core turbine + angled exhaust stacks
        body.add_prism(0.0, fh * 0.16, fh * 0.76, -fl * 0.40, fw * 0.58, fl * 0.20, fw * 0.46, fl * 0.14, 0.0, MatQuad::Secondary);
        for s in [-1.0f32, 1.0f32] {
            body.add_limb([s * fw * 0.20, fh * 0.72, -fl * 0.40], [s * fw * 0.26, fh * 1.24, -fl * 0.44], fw * 0.055, fw * 0.038, 8, MatQuad::Armor);
            body.add_sphere(s * fw * 0.26, fh * 1.26, -fl * 0.44, fw * 0.045, fw * 0.045, fw * 0.045, 6, 2, MatQuad::Glow);
        }
        if tier2 {
            // Iconic T2 elevated crown arch & glowing orbital beacons
            for s in [-1.0f32, 1.0f32] {
                body.add_limb([s * fw * 0.42, fh * 0.58, -fl * 0.32], [s * fw * 0.46, fh * 1.54, -fl * 0.36], fw * 0.05, fw * 0.03, 6, MatQuad::Primary);
                body.add_sphere(s * fw * 0.46, fh * 1.58, -fl * 0.36, fw * 0.08, fw * 0.08, fw * 0.08, 8, 3, MatQuad::Glow);
            }
        }
        let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);

        // Rotating glowing build-bay holographic emitter pad (`spin_ring`)
        let mut pad = MeshBuilder::new();
        pad.add_ring(0.0, 0.0, 0.0, fw * 0.31, fw * 0.23, 0.24, 12, MatQuad::Glow);
        for i in 0..4 {
            let a = i as f32 * (PI * 0.5);
            let (s, c) = a.sin_cos();
            pad.add_box(c * fw * 0.27, 0.08, s * fw * 0.27, 0.38, 0.26, 0.38, MatQuad::Secondary);
        }
        sc.add_node("spin_ring", Some(body_idx), [0.0, fh * 0.20, fl * 0.05], pad);

        // Sweeping overhead fabrication gantry carriage (`gantry` glides smoothly along Z while producing!)
        let mut gantry = MeshBuilder::new();
        gantry.add_prism(0.0, fh * 0.86, fh * 0.98, 0.0, fw * 0.72, fl * 0.10, fw * 0.66, fl * 0.08, 0.0, MatQuad::Armor);
        gantry.add_box(0.0, fh * 0.84, 0.0, fw * 0.40, 0.18, fl * 0.05, MatQuad::Glow);
        for s in [-1.0f32, 1.0f32] {
            gantry.add_limb([s * fw * 0.20, fh * 0.84, 0.0], [s * fw * 0.12, fh * 0.46, 0.0], 0.30, 0.18, 6, MatQuad::Secondary);
            gantry.add_sphere(s * fw * 0.12, fh * 0.42, 0.0, 0.32, 0.32, 0.32, 6, 2, MatQuad::Glow);
        }
        sc.add_node("gantry", Some(body_idx), [0.0, 0.0, 0.0], gantry);
        return sc;
    }

    // =========================================================================
    // 9. ECONOMY STRUCTURES (pumping Extractors, spinning Fusion Plants, Storage!)
    // =========================================================================
    if shape == "extractor" || shape == "extractor_adv" {
        let mut body = MeshBuilder::new();
        let rad = bw * 0.48;
        body.add_frustum(0.0, 0.0, 0.0, bh * 0.20, rad, rad * 0.86, 8, MatQuad::Armor);
        // 4 angled industrial support struts around the drill shaft
        for i in 0..4 {
            let a = i as f32 * (PI * 0.5) + PI * 0.25;
            let (s, c) = a.sin_cos();
            body.add_limb([c * rad * 0.78, bh * 0.15, s * rad * 0.78], [c * rad * 0.34, bh * 0.92, s * rad * 0.34], rad * 0.14, rad * 0.10, 6, MatQuad::Primary);
        }
        body.add_ring(0.0, bh * 0.92, 0.0, rad * 0.48, rad * 0.28, bh * 0.16, 8, MatQuad::Secondary);
        let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);

        // Counter-rotating magnetic flux collar (`spin_ring`)
        let mut collar = MeshBuilder::new();
        collar.add_ring(0.0, 0.0, 0.0, rad * 0.62, rad * 0.48, bh * 0.10, 10, MatQuad::Glow);
        sc.add_node("spin_ring", Some(body_idx), [0.0, bh * 0.68, 0.0], collar);

        // Reciprocating + rotating central core extractor drill (`drill`)
        let mut drill = MeshBuilder::new();
        drill.add_frustum(0.0, 0.0, bh * 0.05, bh * 1.05, rad * 0.22, rad * 0.18, 8, MatQuad::Armor);
        drill.add_ring(0.0, bh * 0.55, 0.0, rad * 0.36, rad * 0.20, bh * 0.14, 8, MatQuad::Glow);
        if tier2 {
            drill.add_ring(0.0, bh * 0.78, 0.0, rad * 0.44, rad * 0.26, bh * 0.12, 8, MatQuad::Glow);
        }
        sc.add_node("drill", Some(body_idx), [0.0, 0.0, 0.0], drill);
        return sc;
    }

    if shape == "energy_plant" || shape == "energy_plant_adv" {
        let mut body = MeshBuilder::new();
        let rad = bw * 0.48;
        body.add_frustum(0.0, 0.0, 0.0, bh * 0.22, rad, rad * 0.85, 8, MatQuad::Armor);
        // Glowing central fusion plasma orb
        body.add_sphere(0.0, bh * 0.56, 0.0, rad * 0.42, bh * 0.34, rad * 0.42, 12, 5, MatQuad::Glow);
        // 3 radial cooling fins
        for i in 0..3 {
            let a = i as f32 * (TAU / 3.0);
            let (s, c) = a.sin_cos();
            body.add_limb([c * rad * 0.82, bh * 0.18, s * rad * 0.82], [c * rad * 0.52, bh * 0.92, s * rad * 0.52], rad * 0.15, rad * 0.11, 6, MatQuad::Primary);
        }
        let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);

        // Counter-rotating Tokamak containment rings (`spin_ring` + `spin_ring2`) on BOTH T1 & T2!
        let mut r1 = MeshBuilder::new();
        r1.add_ring(0.0, 0.0, 0.0, rad * 0.80, rad * 0.64, bh * 0.12, 12, MatQuad::Secondary);
        sc.add_node("spin_ring", Some(body_idx), [0.0, bh * 0.52, 0.0], r1);

        let mut r2 = MeshBuilder::new();
        let r2_outer = if tier2 { rad * 0.70 } else { rad * 0.60 };
        let r2_inner = if tier2 { rad * 0.56 } else { rad * 0.48 };
        let r2_y = if tier2 { bh * 0.78 } else { bh * 0.62 };
        r2.add_ring(0.0, 0.0, 0.0, r2_outer, r2_inner, bh * 0.10, 12, MatQuad::Glow);
        sc.add_node("spin_ring2", Some(body_idx), [0.0, r2_y, 0.0], r2);
        return sc;
    }

    if shape == "radar" || shape == "radar_adv" {
        let mut body = MeshBuilder::new();
        let rad = bw * 0.42;
        body.add_frustum(0.0, 0.0, 0.0, bh * 0.24, rad, rad * 0.68, 8, MatQuad::Armor);
        body.add_frustum(0.0, 0.0, bh * 0.24, bh * 0.78, rad * 0.32, rad * 0.18, 8, MatQuad::Secondary);
        let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);

        // Continuously sweeping curved parabolic dish!
        let mut dish = MeshBuilder::new();
        dish.add_radar_dish(rad * if tier2 { 1.15 } else { 0.88 }, 12);
        sc.add_node("radar_dish", Some(body_idx), [0.0, bh * 0.86, 0.0], dish);
        return sc;
    }

    if shape == "teleporter" {
        let mut body = MeshBuilder::new();
        let rad = bw * 0.48;
        body.add_frustum(0.0, 0.0, 0.0, bh * 0.18, rad, rad * 0.88, 12, MatQuad::Armor);
        body.add_ring(0.0, bh * 0.55, 0.0, rad * 0.84, rad * 0.66, bh * 0.22, 12, MatQuad::Primary);
        let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);

        let mut r1 = MeshBuilder::new();
        r1.add_ring(0.0, 0.0, 0.0, rad * 0.64, rad * 0.52, bh * 0.16, 12, MatQuad::Glow);
        sc.add_node("spin_ring", Some(body_idx), [0.0, bh * 0.55, 0.0], r1);
        return sc;
    }

    // =========================================================================
    // 10. DEFENSE TURRETS, ARTILLERY, SUPERWEAPONS & MISC STRUCTURES
    // =========================================================================
    if shape.starts_with("turret_") || shape == "artillery" || shape == "nuke_silo" || shape == "anti_nuke" || shape == "unit_cannon" || shape == "catalyst" || shape == "planet_engine" {
        let mut body = MeshBuilder::new();
        let rad = bw * 0.46;
        // Octagonal armored bunker pedestal
        body.add_frustum(0.0, 0.0, 0.0, bh * 0.42, rad, rad * 0.78, 8, MatQuad::Armor);
        body.add_frustum(0.0, 0.0, bh * 0.36, bh * 0.52, rad * 0.82, rad * 0.72, 8, MatQuad::Secondary);
        let body_idx = sc.add_node("body", None, [0.0, 0.0, 0.0], body);

        if shape == "nuke_silo" || shape == "anti_nuke" {
            // Iconic vertical missile warhead peeking out of armored silo collar
            let mut sil = MeshBuilder::new();
            sil.add_ring(0.0, bh * 0.56, 0.0, rad * 0.76, rad * 0.52, bh * 0.22, 10, MatQuad::Primary);
            sil.add_frustum(0.0, 0.0, bh * 0.35, bh * 1.10, rad * 0.34, rad * 0.28, 10, MatQuad::Armor);
            sil.add_frustum(0.0, 0.0, bh * 1.10, bh * 1.55, rad * 0.28, 0.12, 10, MatQuad::Glow);
            sc.add_node("drill", Some(body_idx), [0.0, 0.0, 0.0], sil);
            return sc;
        }
        if shape == "catalyst" || shape == "planet_engine" {
            let mut ring = MeshBuilder::new();
            ring.add_ring(0.0, 0.0, 0.0, rad * 0.92, rad * 0.72, bh * 0.22, 12, MatQuad::Glow);
            sc.add_node("spin_ring", Some(body_idx), [0.0, bh * 0.85, 0.0], ring);
            return sc;
        }

        // Slewing armored turret head (`turret`) + recoiling twin/quad barrels (`barrel`)
        let mut tur = MeshBuilder::new();
        tur.add_prism(0.0, 0.0, bh * 0.42, 0.0, rad * 1.15, rad * 1.25, rad * 0.86, rad * 0.92, -rad * 0.1, MatQuad::Primary);
        tur.add_dome(0.0, bh * 0.38, -rad * 0.08, rad * 0.45, bh * 0.22, rad * 0.45, 8, 3, MatQuad::Glow);
        let t_idx = sc.add_node("turret", Some(body_idx), [0.0, bh * 0.50, 0.0], tur);

        let mut bar = MeshBuilder::new();
        let is_aa = shape == "turret_aa" || shape == "turret_ion";
        let is_arty = shape == "artillery" || shape == "unit_cannon";
        let by = bh * 0.24;
        if is_arty {
            bar.add_limb([0.0, by, 0.0], [0.0, by + bh * 0.65, rad * 1.65], rad * 0.24, rad * 0.18, 10, MatQuad::Armor);
            bar.add_limb([0.0, by + bh * 0.56, rad * 1.42], [0.0, by + bh * 0.70, rad * 1.78], rad * 0.26, rad * 0.22, 8, MatQuad::Glow);
        } else if is_aa {
            for s in [-rad * 0.24, rad * 0.24] {
                bar.add_limb([s, by, 0.0], [s, by + bh * 0.48, rad * 1.35], rad * 0.11, rad * 0.08, 8, MatQuad::Armor);
                bar.add_sphere(s, by + bh * 0.50, rad * 1.40, rad * 0.11, rad * 0.11, rad * 0.11, 6, 2, MatQuad::Glow);
            }
        } else {
            let count = if shape == "turret_heavy" || shape == "turret_med" { 2 } else { 1 };
            for k in 0..count {
                let off = (k as f32 - (count as f32 - 1.0) * 0.5) * (rad * 0.38);
                bar.add_barrel(off, by, 0.0, rad * 1.45, rad * 0.14, rad * 0.10, 8, MatQuad::Armor);
                bar.add_barrel(off, by, rad * 1.24, rad * 1.54, rad * 0.17, rad * 0.13, 8, MatQuad::Glow);
            }
        }
        sc.add_node("barrel", Some(t_idx), [0.0, 0.0, 0.0], bar);
        return sc;
    }

    // Default fallback (storage / walls / mines): clean chamfered industrial node
    let mut body = MeshBuilder::new();
    let rad = bw * 0.44;
    if shape == "mine" {
        body.add_dome(0.0, 0.0, 0.0, rad, bh * 0.5, rad, 10, 3, MatQuad::Armor);
        body.add_sphere(0.0, bh * 0.45, 0.0, rad * 0.35, bh * 0.25, rad * 0.35, 8, 3, MatQuad::Glow);
    } else if shape == "storage" {
        body.add_frustum(0.0, 0.0, 0.0, bh * 0.18, rad, rad * 0.92, 8, MatQuad::Armor);
        body.add_frustum(0.0, 0.0, bh * 0.18, bh * 0.82, rad * 0.72, rad * 0.68, 12, MatQuad::Primary);
        body.add_ring(0.0, bh * 0.52, 0.0, rad * 0.78, rad * 0.68, bh * 0.14, 12, MatQuad::Glow);
        body.add_dome(0.0, bh * 0.80, 0.0, rad * 0.68, bh * 0.25, rad * 0.68, 12, 3, MatQuad::Secondary);
    } else {
        body.add_chamfer_box(0.0, bh * 0.42, 0.0, bw * 0.86, bh * 0.84, bl * 0.86, bw * 0.12, MatQuad::Primary);
        body.add_box(0.0, bh * 0.88, 0.0, bw * 0.46, bh * 0.12, bl * 0.46, MatQuad::Glow);
    }
    sc.add_node("body", None, [0.0, 0.0, 0.0], body);
    sc
}

/// High-detail 1024x1024 sci-fi hard-surface PBR panel texture atlases (diffuse + mask + material + normal).
/// Features chamfered panel bevels, brushed titanium grain, metallic edge wear, recessed radiator louvers,
/// rivets, cavity ambient occlusion, and deep Sobel tangent-space normal maps.
fn write_shared_textures(out_dir: &Path) -> Result<(), String> {
    let w = 1024u32;
    let h = 1024u32;
    let tex_dir = out_dir.join("textures/units");
    std::fs::create_dir_all(&tex_dir).map_err(|e| e.to_string())?;

    // 4 distinct sleek aerospace alloy PBR material classes: mech, armor, aero, struct
    let classes: &[(&str, [f32; 3], [f32; 3], [f32; 3], u8, u8)] = &[
        // (name, dark_obsidian_armor, high_contrast_primary, sleek_secondary, gloss, metallic)
        ("mech",   [64.0, 72.0, 86.0],  [230.0, 236.0, 244.0], [118.0, 128.0, 144.0], 222, 246),
        ("armor",  [56.0, 62.0, 72.0],  [222.0, 228.0, 236.0], [108.0, 118.0, 132.0], 204, 238),
        ("aero",   [68.0, 78.0, 94.0],  [238.0, 244.0, 252.0], [132.0, 144.0, 158.0], 240, 250),
        ("struct", [60.0, 68.0, 78.0],  [224.0, 230.0, 238.0], [114.0, 124.0, 136.0], 208, 236),
    ];

    for &(cname, d_dark, d_pri, d_sec, gloss, metal) in classes {
        let mut diff = vec![0u8; (w * h * 4) as usize];
        let mut mask = vec![0u8; (w * h * 4) as usize];
        let mut mat = vec![0u8; (w * h * 4) as usize];
        let mut height = vec![0.5f32; (w * h) as usize];

        for y in 0..h {
            for x in 0..w {
                let right = x >= w / 2;
                let bottom = y >= h / 2;
                let lx = (x % (w / 2)) as i32;
                let ly = (y % (h / 2)) as i32;
                let s = (w / 2) as i32; // 512 per quadrant

                // Distance to panel edges for crisp chamfered bevels + subtle metallic edge highlight
                let edge_d = lx.min(ly).min(s - 1 - lx).min(s - 1 - ly);
                let border = edge_d < 8;
                let bevel_hi = edge_d >= 8 && edge_d < 15;
                let seam_main = ((lx - s / 2).abs() <= 1 || (ly - s / 2).abs() <= 1)
                    && edge_d > 16;
                let seam_bevel = ((lx - s / 2).abs() == 3 || (ly - s / 2).abs() == 3)
                    && edge_d > 18;
                let seam_sub = ((ly - s / 4).abs() <= 1 || (ly - 3 * s / 4).abs() <= 1)
                    && lx > 42 && lx < s - 42;
                let diag_cut = cname == "aero" && ((lx + ly - s).abs() <= 2) && lx > 56 && lx < s - 56;
                let vent = lx > 54 && lx < 184 && ly > s - 124 && ly < s - 44 && (ly % 12 < 4);
                let louver_r = lx > s - 184 && lx < s - 54 && ly > 44 && ly < 110 && (lx % 14 < 4);
                let hazard = cname == "struct" && ly > s - 46 && ly < s - 20 && (((lx + ly) / 24) % 2 == 0);
                // Precision hex bolts near quadrant corners & center seams
                let rivet = ((lx - 32).abs() <= 3 || (lx - (s - 33)).abs() <= 3 || (lx - (s / 2 - 20)).abs() <= 2)
                    && ((ly - 32).abs() <= 3 || (ly - (s - 33)).abs() <= 3);
                // Subtle brushed-titanium directional micro-grain, combat edge wear, & oil grime
                let grain_h = ((x.wrapping_mul(37) ^ (y / 3).wrapping_mul(913)) & 31) as f32 / 31.0;
                let wear_h = ((x.wrapping_mul(197) ^ y.wrapping_mul(431) ^ (x / 7).wrapping_mul(89)) & 63) as f32 / 63.0;
                let scratch = (((x as i32 * 3 + y as i32).rem_euclid(193) == 0) && wear_h > 0.72) as u8 as f32;
                let seam_grime = if edge_d >= 8 && edge_d < 24 {
                    (1.0 - (edge_d - 8) as f32 / 16.0) * (0.14 + 0.14 * wear_h)
                } else if ((lx - s / 2).abs() < 12 || (ly - s / 2).abs() < 12) && edge_d > 16 {
                    0.10 * wear_h
                } else {
                    0.0
                };
                let chip_edge = (bevel_hi || seam_bevel) && wear_h > 0.62;
                let brushed = 0.95 + 0.09 * grain_h;
                let panel_grad = (0.91 + 0.15 * (1.0 - (ly % (s / 2)) as f32 / (s as f32 * 0.5))) * brushed
                    * (1.0 - seam_grime)
                    + scratch * 0.14;

                // Crisp multi-level heightfield for deep Sobel tangent-space normals
                let hf = if border || seam_main || diag_cut {
                    0.10
                } else if vent || louver_r {
                    0.20
                } else if seam_sub {
                    0.30
                } else if rivet {
                    0.92
                } else if bevel_hi || seam_bevel {
                    0.82
                } else {
                    0.66 + (grain_h - 0.5) * 0.04
                };
                height[(y * w + x) as usize] = hf;

                let shade = if border {
                    0.48
                } else if seam_main || diag_cut || vent || louver_r {
                    0.54
                } else if seam_sub {
                    0.74
                } else if rivet {
                    1.22
                } else if bevel_hi || seam_bevel {
                    1.14 * brushed
                } else if hazard {
                    0.76
                } else {
                    panel_grad
                };

                let (d_rgb, m_rgb, p_rgb) = match (right, bottom) {
                    (false, false) => (d_dark, [12, 22, 0], [215, gloss, metal]),
                    (true, false) => (d_pri, [244, 16, 0], [230, gloss, (metal as u16 * 9 / 10) as u8]),
                    (false, true) => (d_sec, [36, 222, 0], [205, gloss.saturating_sub(14), metal]),
                    (true, true) => {
                        let dx = (lx - s / 2) as f32 / (s as f32 * 0.5);
                        let dy = (ly - s / 2) as f32 / (s as f32 * 0.5);
                        let glow = (1.20 - (dx * dx + dy * dy).sqrt() * 0.34).clamp(0.72, 1.20);
                        ([248.0 * glow, 252.0 * glow, 255.0], [215, 35, 255], [255, 245, 115])
                    }
                };

                let idx = ((y * w + x) * 4) as usize;
                let k = if right && bottom { 1.0 } else { shade };
                diff[idx] = (d_rgb[0] * k).clamp(0.0, 255.0) as u8;
                diff[idx + 1] = (d_rgb[1] * k).clamp(0.0, 255.0) as u8;
                diff[idx + 2] = (d_rgb[2] * k).clamp(0.0, 255.0) as u8;
                diff[idx + 3] = 255;

                let m_scale = if seam_main || border || vent || louver_r {
                    0.34
                } else if chip_edge {
                    0.45
                } else {
                    1.0
                };
                mask[idx] = (m_rgb[0] as f32 * m_scale) as u8;
                mask[idx + 1] = (m_rgb[1] as f32 * m_scale) as u8;
                mask[idx + 2] = m_rgb[2];
                mask[idx + 3] = 255;

                mat[idx] = p_rgb[0];
                mat[idx + 1] = if seam_main || vent || louver_r || border {
                    38
                } else if chip_edge || rivet {
                    250
                } else if bevel_hi {
                    236
                } else {
                    ((p_rgb[1] as f32) * (1.0 - seam_grime * 0.8)).clamp(60.0, 245.0) as u8
                };
                mat[idx + 2] = p_rgb[2];
                mat[idx + 3] = 255;
            }
        }

        // Bake deep Sobel tangent-space normal map from 1024x1024 panel heightfield
        let mut norm = vec![0u8; (w * h * 4) as usize];
        let at_h = |ix: i32, iy: i32| {
            height[(iy.clamp(0, h as i32 - 1) as u32 * w + ix.clamp(0, w as i32 - 1) as u32) as usize]
        };
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let dx = (at_h(x + 1, y) - at_h(x - 1, y)) * 5.2;
                let dy = (at_h(x, y + 1) - at_h(x, y - 1)) * 5.2;
                let len = (dx * dx + dy * dy + 1.0).sqrt();
                let idx = ((y as u32 * w + x as u32) * 4) as usize;
                norm[idx] = (((-dx / len) * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
                norm[idx + 1] = (((-dy / len) * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
                norm[idx + 2] = (((1.0 / len) * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
                norm[idx + 3] = 255;
            }
        }

        write_png(&tex_dir.join(format!("{cname}_diffuse.png")), w, h, &diff)?;
        write_png(&tex_dir.join(format!("{cname}_mask.png")), w, h, &mask)?;
        write_png(&tex_dir.join(format!("{cname}_material.png")), w, h, &mat)?;
        write_png(&tex_dir.join(format!("{cname}_normal.png")), w, h, &norm)?;
    }
    Ok(())
}

fn unit_atlas_class(u: &UnitSpec) -> &'static str {
    let s = u.shape_kind;
    if s.starts_with("commander") || s.starts_with("bot_") || s.starts_with("fabber_bot") || s.starts_with("combat_fabber") {
        "mech"
    } else if s.starts_with("air_") || s.starts_with("orb_") {
        "aero"
    } else if s.starts_with("tank_") || s.starts_with("sea_") || s == "aa_veh" || s == "veh_scout" || s.starts_with("fabber_veh") {
        "armor"
    } else {
        "struct"
    }
}

pub fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let file = std::fs::File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let bw = std::io::BufWriter::new(file);
    let mut enc = png::Encoder::new(bw, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgba).map_err(|e| e.to_string())
}

/// Build a true sculpted jagged alpine rock cliff cluster using displaced polyhedral ridges
/// (zero flat-topped cylinder stacks!).
fn build_craggy_rock(seed: u64, scale_x: f32, scale_y: f32, scale_z: f32) -> MeshBuilder {
    let mut m = MeshBuilder::new();
    let mut s = seed;
    let mut next_f = || -> f32 {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((s >> 33) as f32) / (u32::MAX as f32)
    };
    let add_boulder = |m: &mut MeshBuilder, cx: f32, cz: f32, rx: f32, ry: f32, rz: f32, ph: f32, q: MatQuad| {
        let segs = 9usize;
        let rings = 4usize;
        let pt = |r_i: usize, a_i: usize| -> [f32; 3] {
            let t = (r_i as f32 / rings as f32) * (PI * 0.5);
            let a = (a_i as f32 / segs as f32) * TAU + r_i as f32 * 0.32;
            let (st, ct) = t.sin_cos();
            // Multi-frequency angular crag displacement for authentic faceted alpine granite
            let crag = 0.78
                + 0.26 * (a * 3.0 + ph).sin()
                + 0.14 * (a * 5.0 - ph * 1.7 + t * 2.5).cos()
                + 0.10 * (t * 4.0 + a * 2.0).sin();
            let flat_crest = if r_i == rings { 0.88 } else { 1.0 };
            let px = cx + a.cos() * ct * rx * crag;
            let pz = cz + a.sin() * ct * rz * crag;
            let py = (st * ry * (0.85 + 0.22 * (a * 2.0 + ph).cos()) * flat_crest) - 0.35;
            [px, py, pz]
        };
        let peak = [cx + (ph).cos() * rx * 0.14, ry * 1.02, cz + (ph).sin() * rz * 0.14];
        for r_i in 0..rings {
            for i in 0..segs {
                let p00 = pt(r_i, i);
                let p10 = pt(r_i, (i + 1) % segs);
                if r_i + 1 == rings {
                    m.push_tri(p00, peak, p10, q);
                } else {
                    let p01 = pt(r_i + 1, i);
                    let p11 = pt(r_i + 1, (i + 1) % segs);
                    m.push_quad_auto(p00, p01, p11, p10, q);
                }
            }
        }
    };
    // Primary sculpted granite peak + 4 nested asymmetric boulder outcrops
    add_boulder(&mut m, 0.0, 0.0, scale_x * 0.94, scale_y * 1.05, scale_z * 0.90, next_f() * TAU, MatQuad::Secondary);
    for k in 0..4 {
        let a = k as f32 * (TAU / 4.0) + next_f() * 0.65;
        let dist = scale_x * (0.42 + next_f() * 0.26);
        let q = if k % 2 == 0 { MatQuad::Armor } else { MatQuad::Primary };
        add_boulder(
            &mut m,
            a.cos() * dist,
            a.sin() * dist * (scale_z / scale_x.max(1.0)),
            scale_x * (0.44 + next_f() * 0.20),
            scale_y * (0.48 + next_f() * 0.38),
            scale_z * (0.42 + next_f() * 0.20),
            next_f() * TAU,
            q,
        );
    }
    m
}

/// Generate organic environmental prop GLBs (multi-tiered trees, craggy rock cliffs, crystals, boulders).
fn generate_props(out_dir: &Path) -> Result<(), String> {
    let props_dir = out_dir.join("models/props");
    std::fs::create_dir_all(&props_dir).map_err(|e| e.to_string())?;
    let tex_dir = out_dir.join("textures/props");
    std::fs::create_dir_all(&tex_dir).map_err(|e| e.to_string())?;

    let prop_tex = |name: &str, c_lo: [u8; 3], c_hi: [u8; 3]| -> Result<(), String> {
        let mut rgba = vec![0u8; 64 * 64 * 4];
        for y in 0..64u32 {
            for x in 0..64u32 {
                let top = y < 32;
                let n = (((x.wrapping_mul(19) ^ y.wrapping_mul(37)) & 15) as i32 - 7) * 2;
                let base = if top { c_hi } else { c_lo };
                let idx = ((y * 64 + x) * 4) as usize;
                rgba[idx] = (base[0] as i32 + n).clamp(0, 255) as u8;
                rgba[idx + 1] = (base[1] as i32 + n).clamp(0, 255) as u8;
                rgba[idx + 2] = (base[2] as i32 + n).clamp(0, 255) as u8;
                rgba[idx + 3] = 255;
            }
        }
        write_png(&tex_dir.join(format!("{name}.png")), 64, 64, &rgba)
    };

    prop_tex("pine", [86, 56, 36], [34, 92, 42])?;
    prop_tex("birch", [198, 192, 180], [112, 134, 48])?;
    prop_tex("shrub", [72, 66, 44], [64, 108, 46])?;
    prop_tex("palm", [112, 84, 52], [54, 130, 44])?;
    prop_tex("cactus", [50, 112, 54], [78, 144, 70])?;
    prop_tex("basalt", [48, 42, 44], [194, 84, 32])?;
    prop_tex("crystal", [126, 202, 238], [202, 244, 255])?;
    prop_tex("rock_earth", [78, 76, 70], [134, 130, 118])?;
    prop_tex("rock_lava", [40, 34, 36], [168, 62, 22])?;
    prop_tex("rock_ice", [138, 170, 202], [220, 238, 252])?;
    prop_tex("rock_moon", [98, 100, 108], [146, 148, 156])?;
    prop_tex("boulder", [74, 78, 76], [126, 130, 124])?;
    prop_tex("reeds", [46, 86, 36], [108, 138, 52])?;

    // Lush organic pine tree: warm cedar trunk + 5 staggered 10-point star-frond evergreen bough tiers!
    let mut sc = SceneBuilder::new();
    let mut m = MeshBuilder::new();
    m.add_frustum(0.0, 0.0, 0.0, 4.2, 0.52, 0.22, 6, MatQuad::Secondary);
    let tiers: &[(f32, f32, f32, f32)] = &[
        (2.0, 5.0, 3.1, 0.0),
        (3.8, 6.8, 2.55, 0.35),
        (5.5, 8.4, 2.00, 0.72),
        (7.1, 9.8, 1.42, 1.10),
        (8.6, 11.2, 0.85, 1.48),
    ];
    for &(y0, y1, rad, rot) in tiers {
        let pts = 10usize;
        let tip = [0.0, y1, 0.0];
        for i in 0..pts {
            let a0 = rot + (i as f32 / pts as f32) * TAU;
            let a1 = rot + ((i + 1) as f32 / pts as f32) * TAU;
            let r0 = rad * if i % 2 == 0 { 1.0 } else { 0.62 };
            let r1 = rad * if (i + 1) % 2 == 0 { 1.0 } else { 0.62 };
            let droop0 = if i % 2 == 0 { -0.35 } else { 0.15 };
            let droop1 = if (i + 1) % 2 == 0 { -0.35 } else { 0.15 };
            let p0 = [a0.cos() * r0, y0 + droop0, a0.sin() * r0];
            let p1 = [a1.cos() * r1, y0 + droop1, a1.sin() * r1];
            m.push_tri(p0, p1, tip, MatQuad::Primary);
            m.push_tri([0.0, y0 + 0.1, 0.0], p1, p0, MatQuad::Armor);
        }
    }
    sc.add_node("prop", None, [0.0, 0.0, 0.0], m);
    sc.write_glb(&props_dir.join("pine_tree.glb"), "../../textures/props/pine.png")?;

    // Tropical palm: curved segmented trunk + 6 arched frond canopies
    let mut sc = SceneBuilder::new();
    let mut m = MeshBuilder::new();
    m.add_limb([0.0, 0.0, 0.0], [0.5, 4.0, 0.2], 0.50, 0.38, 6, MatQuad::Secondary);
    m.add_limb([0.5, 4.0, 0.2], [1.1, 8.2, 0.4], 0.38, 0.24, 6, MatQuad::Secondary);
    for i in 0..6 {
        let a = i as f32 * (TAU / 6.0);
        let (s, c) = a.sin_cos();
        m.add_limb([1.1, 8.2, 0.4], [1.1 + c * 3.4, 7.6, 0.4 + s * 3.4], 0.55, 0.14, 5, MatQuad::Primary);
    }
    sc.add_node("prop", None, [0.0, 0.0, 0.0], m);
    sc.write_glb(&props_dir.join("tropical_palm.glb"), "../../textures/props/palm.png")?;

    // Desert saguaro cactus
    let mut sc = SceneBuilder::new();
    let mut m = MeshBuilder::new();
    m.add_frustum(0.0, 0.0, 0.0, 6.2, 0.65, 0.52, 8, MatQuad::Primary);
    m.add_limb([0.5, 3.0, 0.0], [1.5, 3.3, 0.0], 0.38, 0.34, 6, MatQuad::Primary);
    m.add_limb([1.5, 3.3, 0.0], [1.5, 5.4, 0.0], 0.36, 0.28, 6, MatQuad::Primary);
    m.add_limb([-0.5, 2.4, 0.0], [-1.4, 2.7, 0.0], 0.36, 0.32, 6, MatQuad::Primary);
    m.add_limb([-1.4, 2.7, 0.0], [-1.4, 4.5, 0.0], 0.34, 0.26, 6, MatQuad::Primary);
    sc.add_node("prop", None, [0.0, 0.0, 0.0], m);
    sc.write_glb(&props_dir.join("desert_cactus.glb"), "../../textures/props/cactus.png")?;

    // Basalt volcanic spire
    let mut sc = SceneBuilder::new();
    let mut m = MeshBuilder::new();
    m.add_frustum(0.0, 0.0, 0.0, 8.6, 2.2, 0.45, 6, MatQuad::Armor);
    m.add_frustum(1.6, 1.0, 0.0, 5.2, 1.3, 0.35, 6, MatQuad::Secondary);
    m.add_frustum(-1.4, -0.9, 0.0, 4.4, 1.1, 0.3, 6, MatQuad::Primary);
    sc.add_node("prop", None, [0.0, 0.0, 0.0], m);
    sc.write_glb(&props_dir.join("basalt_spire.glb"), "../../textures/props/basalt.png")?;

    // Weathered granite foothill boulder cluster (smooth natural spheres squashed asymmetrically)
    let mut sc = SceneBuilder::new();
    let mut m = MeshBuilder::new();
    m.add_dome(0.0, -0.35, 0.0, 2.6, 1.85, 2.2, 10, 4, MatQuad::Secondary);
    m.add_dome(1.9, -0.30, 1.1, 1.55, 1.15, 1.35, 8, 3, MatQuad::Primary);
    m.add_dome(-1.6, -0.25, -0.9, 1.25, 0.90, 1.45, 8, 3, MatQuad::Armor);
    sc.add_node("prop", None, [0.0, 0.0, 0.0], m);
    sc.write_glb(&props_dir.join("smooth_boulder.glb"), "../../textures/props/boulder.png")?;

    // Coastal reeds & highland grass clump (lush arched blades around lake shorelines)
    let mut sc = SceneBuilder::new();
    let mut m = MeshBuilder::new();
    for k in 0..9 {
        let a = k as f32 * (TAU / 9.0) + (k % 3) as f32 * 0.21;
        let r0 = 0.35 + (k % 3) as f32 * 0.32;
        let h = 2.2 + (k % 4) as f32 * 0.65;
        let bx = a.cos() * r0;
        let bz = a.sin() * r0;
        let tx = a.cos() * (r0 + 0.95);
        let tz = a.sin() * (r0 + 0.95);
        m.add_limb([bx, 0.0, bz], [tx, h, tz], 0.16, 0.04, 4, if k % 2 == 0 { MatQuad::Primary } else { MatQuad::Secondary });
    }
    sc.add_node("prop", None, [0.0, 0.0, 0.0], m);
    sc.write_glb(&props_dir.join("shore_reeds.glb"), "../../textures/props/reeds.png")?;

    // Golden-olive alpine broadleaf birch/aspen tree (slender silver-bark trunk + clustered crown puffs)
    let mut sc = SceneBuilder::new();
    let mut m = MeshBuilder::new();
    m.add_limb([0.0, 0.0, 0.0], [0.22, 4.4, -0.14], 0.34, 0.16, 6, MatQuad::Secondary);
    m.add_limb([0.16, 3.2, -0.08], [1.45, 5.4, 0.65], 0.14, 0.06, 5, MatQuad::Secondary);
    m.add_limb([0.10, 3.6, -0.10], [-1.30, 5.8, -0.55], 0.13, 0.06, 5, MatQuad::Secondary);
    // Layered organic multi-lobe canopy clusters
    m.add_dome(0.2, 6.2, -0.1, 2.55, 2.35, 2.45, 10, 4, MatQuad::Primary);
    m.add_dome(1.55, 5.4, 0.72, 1.85, 1.65, 1.75, 8, 3, MatQuad::Primary);
    m.add_dome(-1.35, 5.7, -0.58, 1.75, 1.60, 1.65, 8, 3, MatQuad::Armor);
    m.add_dome(0.15, 7.6, 0.25, 1.60, 1.55, 1.50, 8, 3, MatQuad::Primary);
    m.add_dome(-0.55, 4.8, 1.10, 1.45, 1.30, 1.40, 8, 3, MatQuad::Armor);
    sc.add_node("prop", None, [0.0, 0.0, 0.0], m);
    sc.write_glb(&props_dir.join("alpine_birch.glb"), "../../textures/props/birch.png")?;

    // Mossy alpine foothill shrub / wild heather bush cluster
    let mut sc = SceneBuilder::new();
    let mut m = MeshBuilder::new();
    m.add_dome(0.0, 0.2, 0.0, 1.65, 1.15, 1.55, 8, 3, MatQuad::Primary);
    m.add_dome(1.15, 0.1, 0.65, 1.15, 0.85, 1.10, 7, 3, MatQuad::Armor);
    m.add_dome(-1.05, 0.1, -0.55, 1.05, 0.78, 1.15, 7, 3, MatQuad::Secondary);
    sc.add_node("prop", None, [0.0, 0.0, 0.0], m);
    sc.write_glb(&props_dir.join("alpine_shrub.glb"), "../../textures/props/shrub.png")?;

    // Cryo crystal cluster
    let mut sc = SceneBuilder::new();
    let mut m = MeshBuilder::new();
    m.add_limb([0.0, 0.0, 0.0], [0.4, 7.2, 0.2], 1.1, 0.14, 6, MatQuad::Primary);
    m.add_limb([1.2, 0.0, 0.6], [2.2, 4.6, 1.1], 0.85, 0.12, 6, MatQuad::Secondary);
    m.add_limb([-1.1, 0.0, -0.8], [-2.0, 3.8, -1.4], 0.72, 0.10, 6, MatQuad::Primary);
    sc.add_node("prop", None, [0.0, 0.0, 0.0], m);
    sc.write_glb(&props_dir.join("cryo_crystal.glb"), "../../textures/props/crystal.png")?;

    // Lunar boulder
    let mut sc = SceneBuilder::new();
    sc.add_node("prop", None, [0.0, 0.0, 0.0], build_craggy_rock(77, 3.2, 2.6, 3.0));
    sc.write_glb(&props_dir.join("lunar_boulder.glb"), "../../textures/props/rock_moon.png")?;

    // Craggy multi-tiered rock massif formations (replacing the uniform domes!)
    for (name, tex, seed, sx, sy, sz) in [
        ("rock_massif_a", "rock_earth", 101u64, 12.0f32, 9.8f32, 11.2f32),
        ("rock_massif_b", "rock_earth", 202u64, 11.2f32, 8.6f32, 12.2f32),
        ("rock_massif_lava", "rock_lava", 303u64, 11.8f32, 11.2f32, 11.8f32),
        ("rock_massif_ice", "rock_ice", 404u64, 11.5f32, 10.6f32, 11.5f32),
    ] {
        let mut sc = SceneBuilder::new();
        sc.add_node("prop", None, [0.0, 0.0, 0.0], build_craggy_rock(seed, sx, sy, sz));
        sc.write_glb(&props_dir.join(format!("{name}.glb")), &format!("../../textures/props/{tex}.png"))?;
    }
    Ok(())
}

/// Generate all 109 articulated unit GLBs, their 4 class PBR+Normal atlases, and all environmental prop GLBs.
pub fn generate_all(out_dir: &Path, units: &[UnitSpec]) -> Result<(), String> {
    write_shared_textures(out_dir)?;

    for u in units {
        let glb_path = out_dir.join(&u.model);
        let cname = unit_atlas_class(u);
        let scene = build_unit_scene(u);
        scene.write_glb(&glb_path, &format!("../../textures/units/{cname}_diffuse.png"))?;
    }

    generate_props(out_dir)?;
    Ok(())
}
