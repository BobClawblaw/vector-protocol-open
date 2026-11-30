//! Real-time 3D VFX & multi-planet board visuals for Phase 1-4 game systems:
//! - Emerald-cyan repair & factory-assist welding beams (`world.repair_beams`)
//! - Golden-amber wreckage reclaim beams (`world.reclaim_beams`)
//! - Metallic charred wreckage piles (`world.wrecks`)
//! - Glowing linked teleporter portal rings & warp lightning arcs (`world.teleporter_flashes`)
//! - Blazing ballistic nuclear missiles (`world.nukes`), blast warning rings & shockwaves
//! - Fiery Unit Cannon drop-pod volleys (`world.drop_pods`)
//! - Interplanetary transfer arcs (`world.transits`), Impulse moon-smash plumes & Solaris Beam
//! - Multi-planet Solar System boards (Ares Prime, Helios Prime, Forge Moon, Titan Gas Giant)

use crate::planet::{HALF_X, HALF_Z, body_offset, entity_bevy_pos, on_surface};
use crate::Playback;
use bevy::prelude::*;
use vp_sim::sim::BodyKind;

use std::collections::{HashMap, HashSet};

pub struct SystemsVfxPlugin;

impl Plugin for SystemsVfxPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SystemBoardsSpawned>()
            .init_resource::<TransientBlasts>()
            .init_resource::<WreckMeshes>()
            .add_systems(Update, (ensure_system_boards, sync_wreck_meshes, draw_systems_vfx));
    }
}

#[derive(Resource, Default)]
struct WreckMeshes {
    mesh: Option<Handle<Mesh>>,
    mat: Option<Handle<StandardMaterial>>,
    spawned: HashMap<u32, Entity>,
}

/// Build a custom sculpted jagged twisted-steel scrap heap mesh (replaces rectangular bricks).
fn build_wreck_mesh() -> Mesh {
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::{Indices, PrimitiveTopology};
    // Irregular low-slung crushed armor shard polygon (6-sided jagged mound + angled fin)
    let pts: &[[f32; 3]] = &[
        [-0.85, 0.0, 0.40],  // 0
        [0.10, 0.0, 0.85],   // 1
        [0.90, 0.0, 0.25],   // 2
        [0.65, 0.0, -0.75],  // 3
        [-0.35, 0.0, -0.80], // 4
        [-0.80, 0.0, -0.20], // 5
        [-0.15, 0.42, 0.12], // 6 central jagged peak
        [0.42, 0.28, -0.18], // 7 secondary crumpled ridge
    ];
    let tris: &[[usize; 3]] = &[
        [0, 1, 6],
        [1, 2, 7],
        [1, 7, 6],
        [2, 3, 7],
        [3, 4, 7],
        [4, 6, 7],
        [4, 5, 6],
        [5, 0, 6],
    ];
    let mut pos = Vec::new();
    let mut norm = Vec::new();
    let mut idx = Vec::new();
    for (ti, &[a, b, c]) in tris.iter().enumerate() {
        let va = Vec3::from(pts[a]);
        let vb = Vec3::from(pts[b]);
        let vc = Vec3::from(pts[c]);
        let n = (vb - va).cross(vc - va).normalize_or_zero();
        let base = (ti * 3) as u32;
        pos.extend_from_slice(&[pts[a], pts[b], pts[c]]);
        norm.extend_from_slice(&[n.to_array(); 3]);
        idx.extend_from_slice(&[base, base + 1, base + 2]);
    }
    let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    m.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, norm);
    m.insert_indices(Indices::U32(idx));
    m
}

/// Sync sculpted 3D charred twisted-metal wreckage mounds to `world.wrecks`.
fn sync_wreck_meshes(
    mut commands: Commands,
    pb: Res<Playback>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut wm: ResMut<WreckMeshes>,
    mut tf_q: Query<&mut Transform>,
) {
    let world = &pb.replayer.world;
    let sys = world.system_mode;
    let live: HashSet<u32> = world.wrecks.iter().map(|w| w.id).collect();
    wm.spawned.retain(|id, ent| {
        if live.contains(id) {
            true
        } else {
            commands.entity(*ent).despawn();
            false
        }
    });
    if world.wrecks.is_empty() {
        return;
    }
    let mesh = wm.mesh.get_or_insert_with(|| meshes.add(build_wreck_mesh())).clone();
    let mat = wm
        .mat
        .get_or_insert_with(|| {
            materials.add(StandardMaterial {
                base_color: Color::srgb(0.11, 0.12, 0.14),
                emissive: LinearRgba::rgb(0.08, 0.025, 0.004),
                metallic: 0.78,
                perceptual_roughness: 0.52,
                ..default()
            })
        })
        .clone();

    for w in &world.wrecks {
        // Skip tiny trace debris below 20 metal so battlefields look cleanly scarred, not polka-dotted
        if w.metal.to_f64() < 20.0 {
            continue;
        }
        let frac = (w.metal.to_f64() / w.max_metal.to_f64().max(1.0)).clamp(0.25, 1.0) as f32;
        let r = (w.radius.to_f64() as f32 * 0.36 * frac).clamp(0.9, 4.2);
        let base_p = entity_bevy_pos(w.body, w.pos, sys);
        let p = if sys {
            Vec3::new(base_p.x, base_p.y + 0.08, base_p.z)
        } else {
            on_surface(base_p, 0.04)
        };
        let yaw = ((w.id.wrapping_mul(2654435761) >> 16) as f32 / 65535.0) * std::f32::consts::TAU;
        let tf = Transform::from_translation(p)
            .with_rotation(Quat::from_rotation_y(yaw))
            .with_scale(Vec3::new(r, r * 0.48, r * 0.92));
        if let Some(&ent) = wm.spawned.get(&w.id) {
            if let Ok(mut cur) = tf_q.get_mut(ent) {
                *cur = tf;
            }
        } else {
            let ent = commands
                .spawn((Mesh3d(mesh.clone()), MeshMaterial3d(mat.clone()), tf))
                .id();
            wm.spawned.insert(w.id, ent);
        }
    }
}

#[derive(Resource, Default)]
struct SystemBoardsSpawned(bool);

#[derive(Resource, Default)]
struct TransientBlasts {
    /// `(pos, max_radius, age_s, dur_s, color)`
    rings: Vec<(Vec3, f32, f32, f32, Color)>,
    /// Recent teleporter lightning flashes `(from, to, age_s)`.
    warps: Vec<(Vec3, Vec3, f32)>,
}

/// In multi-planet Interplanetary Warfare mode (`world.system_mode`), spawn distinct
/// 3D planetary theater slabs/spheres for all 4 bodies in solar-system space.
fn ensure_system_boards(
    mut commands: Commands,
    mut done: ResMut<SystemBoardsSpawned>,
    pb: Res<Playback>,
    assets: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if done.0 {
        return;
    }
    let world = &pb.replayer.world;
    if !world.system_mode {
        done.0 = true;
        return;
    }
    done.0 = true;

    let slab_mesh = meshes.add(Cuboid::new(HALF_X * 2.0, 28.0, HALF_Z * 2.0));
    let moon_mesh = meshes.add(Cuboid::new(HALF_X * 1.85, 26.0, HALF_Z * 1.85));
    let gas_mesh = meshes.add(Sphere::new(420.0).mesh().uv(48, 28));
    let ring_mesh = meshes.add(Torus::new(560.0, 24.0));
    let sun_mesh = meshes.add(Sphere::new(150.0).mesh().uv(36, 24));
    let sun_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.90, 0.55),
        emissive: LinearRgba::new(10.0, 7.5, 3.0, 1.0),
        unlit: true,
        ..default()
    });
    commands.spawn((
        Mesh3d(sun_mesh),
        MeshMaterial3d(sun_mat),
        Transform::from_translation(Vec3::new(0.0, -340.0, 0.0)),
    ));

    let grass_tex = crate::tiled(&assets, "generated/textures/terrain/grass_diffuse.png", true);
    let grass_nrm = crate::tiled(&assets, "generated/textures/terrain/grass_normal.png", false);
    let desert_tex = crate::tiled(&assets, "generated/textures/terrain/desert_diffuse.png", true);
    let desert_nrm = crate::tiled(&assets, "generated/textures/terrain/desert_normal.png", false);
    let metal_tex = crate::tiled(&assets, "generated/textures/terrain/metal_grid_diffuse.png", true);
    let metal_nrm = crate::tiled(&assets, "generated/textures/terrain/metal_grid_normal.png", false);

    for b in &world.bodies {
        let off = body_offset(b.id, true);
        match b.kind {
            BodyKind::Habitable => {
                // Body 0 (Ares Prime: verdant biosphere) & Body 1 (Helios Prime: arid ochre canyon world)
                let mat = if b.id == 0 {
                    materials.add(StandardMaterial {
                        base_color: Color::srgb(0.45, 0.62, 0.44),
                        base_color_texture: Some(grass_tex.clone()),
                        normal_map_texture: Some(grass_nrm.clone()),
                        uv_transform: bevy::math::Affine2::from_scale(Vec2::new(18.0, 11.0)),
                        perceptual_roughness: 0.86,
                        ..default()
                    })
                } else {
                    materials.add(StandardMaterial {
                        base_color: Color::srgb(0.82, 0.64, 0.44),
                        base_color_texture: Some(desert_tex.clone()),
                        normal_map_texture: Some(desert_nrm.clone()),
                        uv_transform: bevy::math::Affine2::from_scale(Vec2::new(18.0, 11.0)),
                        perceptual_roughness: 0.88,
                        ..default()
                    })
                };
                commands.spawn((
                    Mesh3d(slab_mesh.clone()),
                    MeshMaterial3d(mat),
                    Transform::from_translation(off + Vec3::new(0.0, -14.0, 0.0)),
                ));
            }
            BodyKind::MetalMoon => {
                // Body 2: Forge Moon — industrial titanium alloy grid with cool steel sheen
                let mat = materials.add(StandardMaterial {
                    base_color: Color::srgb(0.42, 0.48, 0.56),
                    base_color_texture: Some(metal_tex.clone()),
                    normal_map_texture: Some(metal_nrm.clone()),
                    uv_transform: bevy::math::Affine2::from_scale(Vec2::new(22.0, 14.0)),
                    metallic: 0.58,
                    perceptual_roughness: 0.44,
                    emissive: LinearRgba::new(0.03, 0.06, 0.11, 1.0),
                    ..default()
                });
                commands.spawn((
                    Mesh3d(moon_mesh.clone()),
                    MeshMaterial3d(mat),
                    Transform::from_translation(off + Vec3::new(0.0, -13.0, 0.0)),
                ));
            }
            BodyKind::GasGiant => {
                // Body 3: Titan Gas Giant — swirling amber/teal orb + luminous orbital mining ring
                let gas_mat = materials.add(StandardMaterial {
                    base_color: Color::srgb(0.18, 0.48, 0.56),
                    perceptual_roughness: 0.55,
                    emissive: LinearRgba::new(0.08, 0.22, 0.28, 1.0),
                    ..default()
                });
                let ring_mat = materials.add(StandardMaterial {
                    base_color: Color::srgba(0.95, 0.72, 0.35, 0.65),
                    emissive: LinearRgba::new(0.55, 0.36, 0.12, 1.0),
                    alpha_mode: AlphaMode::Blend,
                    ..default()
                });
                commands.spawn((
                    Mesh3d(gas_mesh.clone()),
                    MeshMaterial3d(gas_mat),
                    Transform::from_translation(off + Vec3::new(0.0, -440.0, 0.0)),
                ));
                commands.spawn((
                    Mesh3d(ring_mesh.clone()),
                    MeshMaterial3d(ring_mat),
                    Transform::from_translation(off + Vec3::new(0.0, 20.0, 0.0))
                        .with_rotation(Quat::from_rotation_x(0.08)),
                ));
            }
        }
    }
}

fn draw_ring_xz(gizmos: &mut Gizmos, center: Vec3, radius: f32, color: Color, segs: usize) {
    let mut prev = center + Vec3::new(radius, 0.0, 0.0);
    for i in 1..=segs {
        let a = std::f32::consts::TAU * (i as f32 / segs as f32);
        let cur = center + Vec3::new(a.cos() * radius, 0.0, a.sin() * radius);
        gizmos.line(prev, cur, color);
        prev = cur;
    }
}

fn draw_systems_vfx(
    pb: Res<Playback>,
    time: Res<Time>,
    mut gizmos: Gizmos,
    mut blasts: ResMut<TransientBlasts>,
) {
    let world = &pb.replayer.world;
    let sys = world.system_mode;
    let dt = time.delta_secs().min(0.1);
    let t = time.elapsed_secs();

    let ground = |body: u8, pos: vp_sim::vec3::V3, lift: f32| -> Vec3 {
        let p = entity_bevy_pos(body, pos, sys);
        if sys {
            Vec3::new(p.x, lift, p.z)
        } else {
            on_surface(p, lift)
        }
    };

    // 1. Solar System planet borders, tactical surface grid, metal deposits & orbital lanes
    if sys {
        // Subtle solar orbital tracks around the central star
        draw_ring_xz(&mut gizmos, Vec3::new(0.0, -40.0, 0.0), 2400.0, Color::srgba(0.45, 0.65, 0.90, 0.16), 96);
        draw_ring_xz(&mut gizmos, Vec3::new(0.0, -40.0, 0.0), 1750.0, Color::srgba(0.65, 0.78, 0.95, 0.14), 72);
        for b in &world.bodies {
            let off = body_offset(b.id, true);
            let col = if b.destroyed {
                Color::srgba(0.95, 0.20, 0.12, 0.85)
            } else {
                match b.kind {
                    BodyKind::Habitable if b.id == 0 => Color::srgba(0.18, 0.82, 0.98, 0.55),
                    BodyKind::Habitable => Color::srgba(0.98, 0.68, 0.22, 0.55),
                    BodyKind::MetalMoon => Color::srgba(0.75, 0.85, 1.0, 0.65),
                    BodyKind::GasGiant => Color::srgba(0.30, 0.92, 0.78, 0.65),
                }
            };
            if b.kind == BodyKind::GasGiant {
                draw_ring_xz(&mut gizmos, off + Vec3::Y * 45.0, 560.0, col, 48);
                draw_ring_xz(&mut gizmos, off + Vec3::Y * 68.0, 420.0, col.with_alpha(0.32), 40);
            } else {
                let hx = if b.kind == BodyKind::MetalMoon {
                    HALF_X * 0.925
                } else {
                    HALF_X
                };
                let hz = if b.kind == BodyKind::MetalMoon {
                    HALF_Z * 0.925
                } else {
                    HALF_Z
                };
                let y = 1.6;
                let corners = [
                    off + Vec3::new(-hx, y, -hz),
                    off + Vec3::new(hx, y, -hz),
                    off + Vec3::new(hx, y, hz),
                    off + Vec3::new(-hx, y, hz),
                ];
                for i in 0..4 {
                    gizmos.line(corners[i], corners[(i + 1) % 4], col);
                }
                // Subtle tactical surface grid lines so units & bases read with sharp scale
                let grid_col = col.with_alpha(0.13);
                for k in -4..=4 {
                    let gx = (k as f32 / 5.0) * hx;
                    gizmos.line(off + Vec3::new(gx, y, -hz), off + Vec3::new(gx, y, hz), grid_col);
                }
                for k in -2..=2 {
                    let gz = (k as f32 / 3.0) * hz;
                    gizmos.line(off + Vec3::new(-hx, y, gz), off + Vec3::new(hx, y, gz), grid_col);
                }
                // Glowing metal deposit markers on this planet
                let mcol = Color::srgba(0.45, 0.95, 0.78, 0.55);
                for spot in &world.map.metal_spots {
                    let mp = ground(b.id, spot.pos, 1.5);
                    if (mp.x - off.x).abs() < hx && (mp.z - off.z).abs() < hz {
                        draw_ring_xz(&mut gizmos, mp, 9.0, mcol, 10);
                    }
                }
            }
        }
    }

    // 2. Battlefield wreckage piles are rendered as real 3D charred debris meshes in `sync_wreck_meshes`.

    // 3. Commander Holographic Aura Rings, Nano-Lathe Construction Beams & Factory Assembly Lasers!
    for e in &world.entities {
        if e.under_construction {
            continue;
        }
        let def = &world.roster.units[e.def];
        let team_beam = if e.owner.0 == 0 {
            Color::srgba(0.16, 0.94, 1.0, 0.95)
        } else {
            Color::srgba(1.0, 0.72, 0.16, 0.95)
        };
        let team_core = Color::srgba(0.88, 0.98, 1.0, 0.92);

        // 3a. Sleek rotating holographic Command Aura Ring beneath each Commander
        if def.is_commander {
            let c = ground(e.body, e.pos, 0.7);
            let r_in = 8.2 + (t * 2.6).sin() * 0.45;
            let r_out = 10.6;
            draw_ring_xz(&mut gizmos, c, r_in, team_beam.with_alpha(0.72), 28);
            draw_ring_xz(&mut gizmos, c + Vec3::Y * 0.35, r_out, team_beam.with_alpha(0.32), 28);
            for k in 0..4 {
                let a = t * 0.95 + k as f32 * std::f32::consts::FRAC_PI_2;
                let dir = Vec3::new(a.cos(), 0.0, a.sin());
                gizmos.line(c + dir * (r_in - 0.5), c + dir * (r_out + 1.4), team_core);
            }
        }

        // 3b. Active Nano-Lathe Construction Beams from every building Commander & Fabber!
        if let vp_sim::sim::Order::Build(bid) = e.order
            && let Some(target) = world.entity(bid)
            && target.under_construction
            && world.in_build_range(e, target)
        {
            let h_src = if def.is_commander { 10.5 } else { 5.2 };
            let prog = (target.build_progress.to_f64() as f32).clamp(0.08, 1.0);
            let tdef = &world.roster.units[target.def];
            let sweep_r = (tdef.footprint.to_f64() as f32 * 0.42).clamp(2.5, 9.0);
            let phase = e.id as f32 * 1.7 + t * 2.8;
            let a = ground(e.body, e.pos, h_src);
            let b_center = ground(target.body, target.pos, 1.4 + prog * 7.5);
            let b = b_center + Vec3::new(phase.sin() * sweep_r, 0.0, (phase * 0.73).cos() * sweep_r);
            // Multi-strand crackling plasma nano-lathe arc + glowing weld target reticle
            gizmos.line(a, b, team_core);
            gizmos.line(a + Vec3::Y * 0.55, b + Vec3::new(0.4, 0.3, -0.4), team_beam);
            gizmos.line(a - Vec3::Y * 0.55, b + Vec3::new(-0.4, -0.2, 0.4), team_beam);
            let ring_r = (tdef.footprint.to_f64() as f32 * 0.72).clamp(5.0, 18.0);
            draw_ring_xz(&mut gizmos, ground(target.body, target.pos, 1.0), ring_r, team_beam.with_alpha(0.65), 20);
            draw_ring_xz(&mut gizmos, b, 2.2 + (t * 14.0).sin().abs() * 1.4, team_core, 10);
        }

        // 3c. Active Factory Overhead Gantry Assembly Beams onto the materializing hologram!
        if def.is_factory && !e.queue.is_empty() {
            let fp = (def.footprint.to_f64() as f32).max(10.0);
            let sweep = (t * 1.85 + e.id as f32 * 0.9).sin() * (fp * 0.32);
            let pad = ground(e.body, e.pos, 3.2);
            let g_y = fp * 0.72;
            let left = ground(e.body, e.pos, g_y) + Vec3::new(-fp * 0.24, 0.0, sweep);
            let right = ground(e.body, e.pos, g_y) + Vec3::new(fp * 0.24, 0.0, sweep);
            let focus = pad + Vec3::new((t * 3.4 + e.id as f32).sin() * 2.2, (t * 2.1).cos().abs() * 2.4, sweep * 0.55);
            gizmos.line(left, focus, team_beam);
            gizmos.line(right, focus, team_beam);
            gizmos.line(left + Vec3::Y * 0.3, focus, team_core.with_alpha(0.75));
            draw_ring_xz(&mut gizmos, focus, 2.0 + (t * 12.0).sin().abs() * 1.0, team_core, 10);
        }
    }

    // 3d. Repair & factory-assist beams (emerald-cyan welding arcs)
    for &(fid, tid) in &world.repair_beams {
        if let (Some(f), Some(target)) = (world.entity(fid), world.entity(tid)) {
            let h_src = if world.roster.units[f.def].is_commander { 10.5 } else { 6.5 };
            let a = ground(f.body, f.pos, h_src);
            let b = ground(target.body, target.pos, 5.5);
            let beam = Color::srgba(0.15, 1.0, 0.72, 0.95);
            gizmos.line(a, b, Color::srgba(0.85, 1.0, 0.96, 0.95));
            gizmos.line(a + Vec3::Y * 0.7, b + Vec3::Y * 0.7, beam);
            gizmos.line(a - Vec3::Y * 0.6, b - Vec3::Y * 0.4, beam.with_alpha(0.75));
            draw_ring_xz(&mut gizmos, b, 6.0 + (t * 8.0).sin().abs() * 3.0, beam, 14);
        }
    }

    // 4. Reclaim extractor beams (golden-amber beams)
    for &(fid, wpos) in &world.reclaim_beams {
        if let Some(f) = world.entity(fid) {
            let a = ground(f.body, f.pos, 7.0);
            let b = ground(f.body, wpos, 2.0);
            let beam = Color::srgba(1.0, 0.78, 0.22, 0.95);
            gizmos.line(a, b, beam);
            draw_ring_xz(&mut gizmos, b, 5.0 + (t * 10.0).cos().abs() * 2.5, beam, 12);
        }
    }

    // 5. Linked teleporter glowing rings & warp lightning flashes
    for e in &world.entities {
        if e.under_construction || !world.roster.units[e.def].is_teleporter {
            continue;
        }
        if e.linked_to.is_some() {
            let p = ground(e.body, e.pos, 4.0);
            let col = if e.owner.0 == 0 {
                Color::srgba(0.15, 0.90, 1.0, 0.95)
            } else {
                Color::srgba(1.0, 0.68, 0.15, 0.95)
            };
            let pulse = 10.0 + (t * 5.0).sin() * 2.5;
            draw_ring_xz(&mut gizmos, p, pulse, col, 20);
            draw_ring_xz(&mut gizmos, p + Vec3::Y * 5.0, pulse * 0.65, col, 16);
        }
    }
    for &(src, dst) in &world.teleporter_flashes {
        blasts.warps.push((ground(0, src, 8.0), ground(0, dst, 8.0), 0.0));
    }
    blasts.warps.retain_mut(|(a, b, age)| {
        *age += dt;
        let alpha = (1.0 - *age / 0.45).clamp(0.0, 1.0);
        if alpha > 0.0 {
            let mid = (*a + *b) * 0.5 + Vec3::Y * 45.0;
            let col = Color::srgba(0.45, 0.95, 1.0, alpha);
            gizmos.line(*a, mid, col);
            gizmos.line(mid, *b, col);
            draw_ring_xz(&mut gizmos, *a, 14.0 * (1.0 - alpha * 0.4), col, 16);
            draw_ring_xz(&mut gizmos, *b, 18.0 * (1.2 - alpha * 0.5), col, 16);
        }
        *age < 0.45
    });

    // 6. In-flight Strategic Nuclear Missiles (high arc + fiery exhaust + 150u red blast warning!)
    for n in &world.nukes {
        let from = ground(n.body, n.from, 10.0);
        let to = ground(n.target_body, n.to, 2.0);
        let frac = (n.elapsed as f32 / n.flight_ticks.max(1) as f32).clamp(0.0, 1.0);
        let arc_h = (std::f32::consts::PI * frac).sin() * 240.0;
        let pos = from.lerp(to, frac) + Vec3::Y * arc_h;
        let tail_f = (frac - 0.06).max(0.0);
        let tail = from.lerp(to, tail_f) + Vec3::Y * ((std::f32::consts::PI * tail_f).sin() * 240.0);

        gizmos.line(tail, pos, Color::srgb(1.0, 0.55, 0.10));
        gizmos.line(tail + Vec3::Y * 2.0, pos + Vec3::Y * 2.0, Color::srgb(1.0, 0.92, 0.55));
        // Red pulsing target warning ring on the ground
        let warn = Color::srgba(1.0, 0.16, 0.12, 0.65 + (t * 10.0).sin() * 0.3);
        draw_ring_xz(&mut gizmos, to, 150.0, warn, 36);
        draw_ring_xz(&mut gizmos, to, 150.0 * (1.0 - frac), warn, 24);
        if n.elapsed + 2 >= n.flight_ticks {
            blasts.rings.push((to, 180.0, 0.0, 1.8, Color::srgb(1.0, 0.82, 0.25)));
        }
    }

    // 7. In-flight Unit Cannon Drop Pods (meteor streaks + orange LZ ring)
    for dp in &world.drop_pods {
        let from = ground(dp.body, dp.from, 12.0);
        let to = ground(dp.target_body, dp.to, 2.0);
        let frac = (dp.elapsed as f32 / dp.flight_ticks.max(1) as f32).clamp(0.0, 1.0);
        let arc_h = (std::f32::consts::PI * frac).sin() * 170.0;
        let pos = from.lerp(to, frac) + Vec3::Y * arc_h;
        let tail_f = (frac - 0.08).max(0.0);
        let tail = from.lerp(to, tail_f) + Vec3::Y * ((std::f32::consts::PI * tail_f).sin() * 170.0);
        let col = Color::srgb(1.0, 0.62, 0.18);
        gizmos.line(tail, pos, col);
        draw_ring_xz(&mut gizmos, to, 28.0, col, 20);
    }

    // 8. Interplanetary Transfer Arcs (`world.transits`)
    for tr in &world.transits {
        let from = body_offset(tr.from_body, sys) + Vec3::Y * 80.0;
        let to = body_offset(tr.to_body, sys) + Vec3::Y * 80.0;
        let frac = (tr.elapsed as f32 / tr.flight_ticks.max(1) as f32).clamp(0.0, 1.0);
        let arc_h = (std::f32::consts::PI * frac).sin() * 260.0;
        let pos = from.lerp(to, frac) + Vec3::Y * arc_h;
        let tail_f = (frac - 0.09).max(0.0);
        let tail = from.lerp(to, tail_f) + Vec3::Y * ((std::f32::consts::PI * tail_f).sin() * 260.0);
        let col = if tr.entity.owner.0 == 0 {
            Color::srgb(0.25, 0.90, 1.0)
        } else {
            Color::srgb(1.0, 0.68, 0.22)
        };
        gizmos.line(tail, pos, col);
        gizmos.line(from, to, col.with_alpha(0.18));
        draw_ring_xz(&mut gizmos, pos, 14.0, col, 12);
    }

    // 9. Impulse Planet-Smash & Solaris Beam Superweapons!
    if let Some(smash) = &world.planet_smash {
        let from = body_offset(smash.source_body, sys) + Vec3::Y * 35.0;
        let to = body_offset(smash.target_body, sys) + Vec3::Y * 35.0;
        let frac = (smash.elapsed as f32 / smash.flight_ticks.max(1) as f32).clamp(0.0, 1.0);
        let cur = from.lerp(to, frac);
        gizmos.line(from, to, Color::srgba(1.0, 0.35, 0.12, 0.85));
        draw_ring_xz(&mut gizmos, cur, 140.0, Color::srgb(0.25, 0.85, 1.0), 32);
        draw_ring_xz(&mut gizmos, to, 280.0 * (1.0 - frac * 0.5), Color::srgb(1.0, 0.22, 0.12), 36);
    }
    if let Some(laser) = &world.annihilaser {
        let from = body_offset(laser.source_body, sys) + Vec3::Y * 40.0;
        let to = body_offset(laser.target_body, sys) + Vec3::Y * 40.0;
        let col = Color::srgb(0.35, 0.95, 1.0);
        for off in [-12.0, -4.0, 0.0, 4.0, 12.0] {
            gizmos.line(from + Vec3::Y * off, to + Vec3::Y * off, col);
        }
        draw_ring_xz(&mut gizmos, to, 220.0, Color::srgb(0.8, 0.98, 1.0), 32);
    }

    // 10. Expanding nuclear/superweapon shockwaves
    blasts.rings.retain_mut(|(pos, max_r, age, dur, col)| {
        *age += dt;
        let frac = (*age / *dur).clamp(0.0, 1.0);
        let r = *max_r * frac;
        let c = col.with_alpha((1.0 - frac).clamp(0.0, 1.0));
        draw_ring_xz(&mut gizmos, *pos + Vec3::Y * 4.0, r, c, 36);
        draw_ring_xz(&mut gizmos, *pos + Vec3::Y * (28.0 * frac), r * 0.65, c, 24);
        *age < *dur
    });
}
