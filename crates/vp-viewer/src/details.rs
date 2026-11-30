//! High-fidelity visual details built from the shipped assets:
//! - Factory build-pad holograms (units materialize on the pad as they are built)
//! - Grounded factory skirt decals & persistent battle scorch craters
//! - Expanding translucent shockwave domes on building & commander deaths
//! - Pooled dynamic PointLights from nearby explosions and active weld beams
//! - Orbit-zoom strategic unit icons (`icon_si_*.png`) that crossfade in at high altitude
//! - 3D metallic + glowing holographic Uplink control pylons

use crate::fog::Fog;
use crate::planet::{entity_bevy_pos, frame, on_surface, stand};
use crate::skin::{self, ModelLook, UnderConstruction};
use crate::{CameraRig, Kind, ModelCache, Playback, TEAM, Tracking, size_of, team_linear};
use bevy::animation::prelude::AnimationGraph;
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::world_serialization::prelude::WorldAssetRoot;
use std::collections::{HashMap, VecDeque};

const MAX_SCORCHES: usize = 140;
const LIGHT_POOL: usize = 12;

/// Queued scorch decals and expanding shockwave domes triggered by unit deaths.
#[derive(Resource, Default)]
pub struct DeathVisuals {
    /// (pos, radius, is_nuke)
    pub scorches: Vec<(Vec3, f32, bool)>,
    /// (pos, max_radius, linear_color)
    pub shockwaves: Vec<(Vec3, f32, LinearRgba)>,
    /// (pos, heat_weight) drained by `director::record_heat` so live kills & base
    /// sieges always pull the camera immediately.
    pub recent_deaths: Vec<(Vec3, f32)>,
}

/// Curved terrain-conforming square decal mesh on the sphere.
fn curved_decal(centre: Vec3, size: f32, turn: f32, lift: f32) -> Mesh {
    const N: usize = 6;
    let (_, east, north) = frame(centre);
    let (s, c) = turn.sin_cos();
    let (u_axis, v_axis) = (east * c + north * s, north * c - east * s);
    let (mut pos, mut norm, mut uv, mut idx) = (
        Vec::with_capacity((N + 1) * (N + 1)),
        Vec::with_capacity((N + 1) * (N + 1)),
        Vec::with_capacity((N + 1) * (N + 1)),
        Vec::with_capacity(N * N * 6),
    );
    for j in 0..=N {
        for i in 0..=N {
            let (u, v) = (i as f32 / N as f32, j as f32 / N as f32);
            let flat = centre + (u_axis * (u - 0.5) + v_axis * (v - 0.5)) * size;
            let p = on_surface(flat, lift);
            pos.push((p - centre).to_array());
            norm.push(Vec3::Y.to_array());
            uv.push([u, v]);
        }
    }
    let row = (N + 1) as u32;
    for j in 0..N as u32 {
        for i in 0..N as u32 {
            let a = j * row + i;
            idx.extend_from_slice(&[a, a + 1, a + row, a + 1, a + row + 1, a + row]);
        }
    }
    let mut m = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    m.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, norm);
    m.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
    m.insert_indices(Indices::U32(idx));
    let _ = m.generate_tangents();
    m
}

// ---- shared resources ------------------------------------------------------

#[derive(Resource)]
struct DetailAssets {
    skirt_mat: Handle<StandardMaterial>,
    scorch_mats: [Handle<StandardMaterial>; 2],
    nuke_scorch_mat: Handle<StandardMaterial>,
    dome_mesh: Handle<Mesh>,
    ring_wave_mesh: Handle<Mesh>,
    pylon_base_mesh: Handle<Mesh>,
    pylon_collar_mesh: Handle<Mesh>,
    pylon_strut_mesh: Handle<Mesh>,
    pylon_crystal_mesh: Handle<Mesh>,
    pylon_beam_mesh: Handle<Mesh>,
    pylon_ring_mesh: Handle<Mesh>,
    pylon_ring_inner_mesh: Handle<Mesh>,
    pylon_arc_seg_mesh: Handle<Mesh>,
    pylon_metal_mat: Handle<StandardMaterial>,
    /// [neutral, cyan, amber] glowing pylon materials.
    pylon_glow_mats: [Handle<StandardMaterial>; 3],
    /// [neutral, cyan, amber] translucent sky-beacon beam materials.
    pylon_beam_mats: [Handle<StandardMaterial>; 3],
    /// Dim inactive capture-arc segment material.
    pylon_arc_dim_mat: Handle<StandardMaterial>,
}

fn setup_assets(
    mut commands: Commands,
    assets: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
) {
    let skirt_mat = mats.add(StandardMaterial {
        base_color_texture: Some(assets.load("generated/textures/effects/skirt.png")),
        base_color: Color::srgba(0.85, 0.88, 0.85, 0.88),
        alpha_mode: AlphaMode::Blend,
        perceptual_roughness: 0.92,
        depth_bias: 3.0,
        ..default()
    });
    let make_scorch = |mats: &mut Assets<StandardMaterial>, path: &str, alpha: f32| {
        mats.add(StandardMaterial {
            base_color_texture: Some(assets.load(path.to_string())),
            base_color: Color::srgba(0.28, 0.25, 0.23, alpha),
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 0.96,
            depth_bias: 5.0,
            ..default()
        })
    };
    let scorch_mats = [
        make_scorch(&mut mats, "generated/textures/effects/scorch_a.png", 0.78),
        make_scorch(&mut mats, "generated/textures/effects/scorch_b.png", 0.78),
    ];
    let nuke_scorch_mat = make_scorch(&mut mats, "generated/textures/effects/nuke_scorch.png", 0.9);
    let dome_mesh = meshes.add(Sphere::new(1.0).mesh().uv(32, 16));
    let ring_wave_mesh = meshes.add(Torus::new(0.86, 1.0).mesh().minor_resolution(10).major_resolution(42));
    // Monumental Sci-Fi Orbital Relay Obelisk meshes for Uplinks!
    let pylon_base_mesh = meshes.add(Cylinder::new(6.2, 2.0));
    let pylon_collar_mesh = meshes.add(Cylinder::new(3.8, 3.6));
    let pylon_strut_mesh = meshes.add(Cuboid::new(1.15, 16.5, 1.85));
    let pylon_crystal_mesh = meshes.add(Sphere::new(2.3).mesh().ico(0).unwrap());
    let pylon_beam_mesh = meshes.add(Cylinder::new(0.95, 72.0));
    let pylon_ring_mesh = meshes.add(Torus::new(4.2, 4.75));
    let pylon_ring_inner_mesh = meshes.add(Torus::new(2.8, 3.25));
    let pylon_arc_seg_mesh = meshes.add(Cuboid::new(6.8, 0.35, 1.35));
    let pylon_arc_dim_mat = mats.add(StandardMaterial {
        base_color: Color::srgba(0.65, 0.78, 0.92, 0.22),
        emissive: LinearRgba::rgb(0.14, 0.20, 0.28),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        ..default()
    });
    let pylon_metal_mat = mats.add(StandardMaterial {
        base_color: Color::srgb(0.22, 0.26, 0.34),
        metallic: 0.85,
        perceptual_roughness: 0.24,
        clearcoat: 0.65,
        clearcoat_perceptual_roughness: 0.14,
        ..default()
    });
    let glow_mat = |mats: &mut Assets<StandardMaterial>, c: Color, e: LinearRgba| {
        mats.add(StandardMaterial {
            base_color: c,
            emissive: e,
            metallic: 0.25,
            perceptual_roughness: 0.18,
            clearcoat: 0.8,
            ..default()
        })
    };
    let pylon_glow_mats = [
        glow_mat(
            &mut mats,
            Color::srgb(0.75, 0.86, 0.98),
            LinearRgba::rgb(1.4, 1.9, 2.6),
        ),
        glow_mat(&mut mats, TEAM[0], team_linear(0, 4.2)),
        glow_mat(&mut mats, TEAM[1], team_linear(1, 4.2)),
    ];
    let beam_mat = |mats: &mut Assets<StandardMaterial>, c: Color, e: LinearRgba| {
        mats.add(StandardMaterial {
            base_color: c,
            emissive: e,
            alpha_mode: AlphaMode::Add,
            unlit: true,
            cull_mode: None,
            ..default()
        })
    };
    let pylon_beam_mats = [
        beam_mat(
            &mut mats,
            Color::srgba(0.55, 0.72, 0.95, 0.08),
            LinearRgba::rgb(0.18, 0.28, 0.42),
        ),
        beam_mat(
            &mut mats,
            Color::srgba(0.15, 0.88, 1.0, 0.26),
            team_linear(0, 1.5),
        ),
        beam_mat(
            &mut mats,
            Color::srgba(1.0, 0.65, 0.14, 0.26),
            team_linear(1, 1.5),
        ),
    ];

    commands.insert_resource(DetailAssets {
        skirt_mat,
        scorch_mats,
        nuke_scorch_mat,
        dome_mesh,
        ring_wave_mesh,
        pylon_base_mesh,
        pylon_collar_mesh,
        pylon_strut_mesh,
        pylon_crystal_mesh,
        pylon_beam_mesh,
        pylon_ring_mesh,
        pylon_ring_inner_mesh,
        pylon_arc_seg_mesh,
        pylon_metal_mat,
        pylon_glow_mats,
        pylon_beam_mats,
        pylon_arc_dim_mat,
    });

    // Pre-spawn reusable pooled dynamic point lights for nearby explosions & weld beams.
    for i in 0..LIGHT_POOL {
        commands.spawn((
            FxLightSlot(i),
            PointLight {
                intensity: 0.0,
                range: 50.0,
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::default(),
        ));
    }
}

// ---- factory build-pad holograms & ground skirts ---------------------------

#[derive(Resource, Default)]
struct PadHolograms {
    /// factory entity id -> (queued unit def idx, spawned hologram root)
    by_factory: HashMap<u32, (usize, Entity)>,
}

#[derive(Resource, Default)]
struct FactorySkirts {
    by_factory: HashMap<u32, Entity>,
}

#[allow(clippy::too_many_arguments)]
fn sync_factories(
    mut commands: Commands,
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    fog: Res<Fog>,
    assets: Res<AssetServer>,
    detail: Res<DetailAssets>,
    mut cache: ResMut<ModelCache>,
    mut graphs: ResMut<Assets<AnimationGraph>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut pads: ResMut<PadHolograms>,
    mut skirts: ResMut<FactorySkirts>,
    mut uc_q: Query<(&mut Transform, &mut UnderConstruction)>,
) {
    let world = &pb.replayer.world;
    let frac = pb.acc.clamp(0.0, 1.0);
    let mut live_pads = std::collections::HashSet::new();
    let mut live_skirts = std::collections::HashSet::new();

    for e in &world.entities {
        let Some(t) = tracking.0.get(&e.id) else {
            continue;
        };
        if t.kind != Kind::Factory || fog.hidden.contains(&e.id) {
            continue;
        }
        let p = crate::place(t, frac);
        live_skirts.insert(e.id);
        skirts.by_factory.entry(e.id).or_insert_with(|| {
            let turn = (e.id as f32 * 1.618) % std::f32::consts::TAU;
            commands
                .spawn((
                    Mesh3d(meshes.add(curved_decal(p, t.size * 1.48, turn, 0.22))),
                    MeshMaterial3d(detail.skirt_mat.clone()),
                    Transform::from_translation(p),
                    NotShadowCaster,
                ))
                .id()
        });

        if e.under_construction {
            continue;
        }
        let Some(item) = e.queue.first() else {
            continue;
        };
        let udef = &world.roster.units[item.def];
        let Some(model) = &udef.model else {
            continue;
        };
        live_pads.insert(e.id);
        let up = Vec3::Y;
        // Stand the materializing unit cleanly on top of the factory's build pad.
        let deck_lift = if world.roster.units[e.def].id.contains("naval") {
            1.8
        } else {
            3.1
        };
        let pad_pos = p + up * deck_lift;
        let prog = (item.progress.to_f64() as f32).clamp(0.08, 1.0);
        let u_height = (size_of(udef) * 1.1).max(4.5);

        let needs_spawn = match pads.by_factory.get(&e.id) {
            Some(&(cur_def, ent)) if cur_def == item.def => {
                if let Ok((mut tf, mut uc)) = uc_q.get_mut(ent) {
                    tf.translation = pad_pos;
                    tf.rotation = stand(pad_pos, t.facing);
                    uc.progress = prog;
                    uc.base_r = pad_pos.y;
                }
                false
            }
            Some(&(_, old_ent)) => {
                commands.entity(old_ent).despawn();
                true
            }
            None => true,
        };
        if needs_spawn {
            let entry = cache.get(&assets, &mut graphs, &format!("generated/{model}"));
            let ent = commands
                .spawn((
                    WorldAssetRoot(entry.scene),
                    Transform::from_translation(pad_pos).with_rotation(stand(pad_pos, t.facing)),
                    Visibility::default(),
                    ModelLook {
                        model: format!("generated/{model}"),
                        team: t.owner,
                        clips: None,
                    },
                    UnderConstruction {
                        progress: prog,
                        base_r: pad_pos.y,
                        height: u_height,
                        material: None,
                    },
                ))
                .id();
            pads.by_factory.insert(e.id, (item.def, ent));
        }
    }

    pads.by_factory.retain(|id, (_, ent)| {
        if live_pads.contains(id) {
            true
        } else {
            commands.entity(*ent).despawn();
            false
        }
    });
    skirts.by_factory.retain(|id, ent| {
        if live_skirts.contains(id) {
            true
        } else {
            commands.entity(*ent).despawn();
            false
        }
    });
}

// ---- persistent battle scorch craters --------------------------------------

#[derive(Resource, Default)]
struct Scorches {
    live: VecDeque<Entity>,
    tick: u32,
    seq: u32,
}

fn sync_scorches(
    mut commands: Commands,
    pb: Res<Playback>,
    detail: Res<DetailAssets>,
    mut reqs: ResMut<DeathVisuals>,
    mut scorches: ResMut<Scorches>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let tick = pb.replayer.world.tick;
    if tick < scorches.tick {
        for e in scorches.live.drain(..) {
            commands.entity(e).despawn();
        }
        reqs.scorches.clear();
    }
    scorches.tick = tick;

    for (pos, radius, is_nuke) in reqs.scorches.drain(..) {
        scorches.seq = scorches.seq.wrapping_add(1);
        let turn = (scorches.seq as f32 * 2.39996) % std::f32::consts::TAU;
        let mat = if is_nuke {
            detail.nuke_scorch_mat.clone()
        } else {
            detail.scorch_mats[(scorches.seq as usize) % detail.scorch_mats.len()].clone()
        };
        let p = on_surface(pos, 0.0);
        let ent = commands
            .spawn((
                Mesh3d(meshes.add(curved_decal(p, radius * 2.1, turn, 0.26))),
                MeshMaterial3d(mat),
                Transform::from_translation(p),
                NotShadowCaster,
            ))
            .id();
        scorches.live.push_back(ent);
        while scorches.live.len() > MAX_SCORCHES {
            if let Some(old) = scorches.live.pop_front() {
                commands.entity(old).despawn();
            }
        }
    }
}

// ---- expanding shockwave domes ---------------------------------------------

#[derive(Component)]
struct ShockwaveDome {
    age: f32,
    life: f32,
    max_radius: f32,
    color: LinearRgba,
    mat: Handle<StandardMaterial>,
}

fn sync_shockwaves(
    mut commands: Commands,
    time: Res<Time>,
    rate: Res<skin::AnimationRate>,
    detail: Res<DetailAssets>,
    mut reqs: ResMut<DeathVisuals>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut domes: Query<(Entity, &mut ShockwaveDome, &mut Transform)>,
) {
    for (pos, max_radius, color) in reqs.shockwaves.drain(..) {
        let life = if max_radius > 60.0 { 1.45 } else { 0.65 };
        let mat = mats.add(StandardMaterial {
            base_color: Color::linear_rgba(color.red, color.green, color.blue, 0.32),
            emissive: LinearRgba::rgb(color.red * 2.2, color.green * 2.2, color.blue * 2.2),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            cull_mode: None,
            double_sided: true,
            ..default()
        });
        commands.spawn((
            ShockwaveDome {
                age: 0.0,
                life,
                max_radius,
                color,
                mat: mat.clone(),
            },
            Mesh3d(detail.dome_mesh.clone()),
            MeshMaterial3d(mat.clone()),
            Transform::from_translation(pos).with_scale(Vec3::splat(1.0)),
            NotShadowCaster,
        ));
        // Paired razor-sharp horizontal ground plasma shockwave ring!
        let ring_mat = mats.add(StandardMaterial {
            base_color: Color::linear_rgba(color.red, color.green, color.blue, 0.55),
            emissive: LinearRgba::rgb(color.red * 4.8, color.green * 4.8, color.blue * 4.8),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            cull_mode: None,
            double_sided: true,
            ..default()
        });
        commands.spawn((
            ShockwaveDome {
                age: 0.0,
                life: life * 0.88,
                max_radius: max_radius * 1.45,
                color,
                mat: ring_mat.clone(),
            },
            Mesh3d(detail.ring_wave_mesh.clone()),
            MeshMaterial3d(ring_mat),
            Transform::from_translation(pos + Vec3::Y * 1.6).with_scale(Vec3::new(1.0, 0.35, 1.0)),
            NotShadowCaster,
        ));
    }

    let dt = (time.delta_secs() * rate.0).clamp(0.0, 0.1);
    for (e, mut d, mut t) in &mut domes {
        d.age += dt;
        let k = (d.age / d.life).clamp(0.0, 1.0);
        if k >= 1.0 {
            commands.entity(e).despawn();
            continue;
        }
        let ease = 1.0 - (1.0 - k).powi(3);
        let r = 1.5 + d.max_radius * ease;
        t.scale = Vec3::splat(r);
        let fade = (1.0 - k).powf(2.2);
        if let Some(mut m) = mats.get_mut(&d.mat) {
            m.base_color = Color::linear_rgba(d.color.red, d.color.green, d.color.blue, 0.28 * fade);
            m.emissive = LinearRgba::rgb(
                d.color.red * 2.0 * fade,
                d.color.green * 2.0 * fade,
                d.color.blue * 2.0 * fade,
            );
        }
    }
}

// ---- pooled dynamic FX point lights ----------------------------------------

#[derive(Component)]
struct FxLightSlot(usize);

fn sync_fx_lights(
    rig: Res<CameraRig>,
    fx: Res<crate::fx::Effects>,
    mut lights: Query<(&FxLightSlot, &mut PointLight, &mut Transform)>,
) {
    let mut cands = fx.active_lights(rig.focus, 320.0);
    // Prioritize brightest / closest lights within the camera view
    cands.sort_by(|a, b| b.intensity.total_cmp(&a.intensity));
    for (slot, mut light, mut tf) in &mut lights {
        if let Some(c) = cands.get(slot.0) {
            light.intensity = c.intensity;
            light.color = c.color;
            light.range = c.range;
            tf.translation = c.pos;
        } else {
            light.intensity = 0.0;
        }
    }
}

// ---- 3D monumental Uplink Orbital Relay Obelisks ---------------------------

#[derive(Component)]
struct UplinkSpire(usize);

#[derive(Component)]
struct UplinkBeam(usize);

#[derive(Component)]
struct UplinkArcSeg {
    idx: usize,
    seg: usize,
}

#[derive(Component)]
struct UplinkRing {
    idx: usize,
    speed: f32,
    bob_base_y: f32,
}

#[derive(Resource, Default)]
struct UplinkVisuals {
    spawned: bool,
    owner: Vec<usize>,
    last_lit: Vec<(usize, usize)>,
}

const UPLINK_ARC_SEGS: usize = 24;

fn sync_uplinks(
    mut commands: Commands,
    time: Res<Time>,
    pb: Res<Playback>,
    detail: Res<DetailAssets>,
    mut vis: ResMut<UplinkVisuals>,
    mut spires: Query<(&UplinkSpire, &mut Transform, &mut MeshMaterial3d<StandardMaterial>)>,
    mut beams: Query<
        (&UplinkBeam, &mut MeshMaterial3d<StandardMaterial>),
        (Without<UplinkSpire>, Without<UplinkRing>, Without<UplinkArcSeg>),
    >,
    mut rings: Query<
        (&UplinkRing, &mut Transform, &mut MeshMaterial3d<StandardMaterial>),
        (Without<UplinkSpire>, Without<UplinkArcSeg>),
    >,
    mut arcs: Query<
        (&UplinkArcSeg, &mut MeshMaterial3d<StandardMaterial>),
        (Without<UplinkSpire>, Without<UplinkRing>, Without<UplinkBeam>),
    >,
) {
    let world = &pb.replayer.world;
    if !vis.spawned {
        vis.spawned = true;
        vis.owner = vec![0; world.uplinks.len()];
        vis.last_lit = vec![(0, 0); world.uplinks.len()];
        for (idx, u) in world.uplinks.iter().enumerate() {
            let c = entity_bevy_pos(u.body, u.pos, world.system_mode);
            let up = Vec3::Y;
            let base = if world.system_mode {
                Vec3::new(c.x, 0.0, c.z)
            } else {
                on_surface(c, 0.0)
            };
            let rot = stand(base, Vec3::ZERO);
            // Stepped heavy octagonal dark-titanium foundation plinth + inner reactor collar
            commands.spawn((
                Mesh3d(detail.pylon_base_mesh.clone()),
                MeshMaterial3d(detail.pylon_metal_mat.clone()),
                Transform::from_translation(base + up * 1.0).with_rotation(rot),
            ));
            commands.spawn((
                Mesh3d(detail.pylon_collar_mesh.clone()),
                MeshMaterial3d(detail.pylon_metal_mat.clone()),
                Transform::from_translation(base + up * 2.8).with_rotation(rot),
            ));
            // 4 dramatic angled armored stabilizer buttress pylons leaning toward the energy core!
            for k in 0..4 {
                let a = k as f32 * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                let dir = Vec3::new(a.cos(), 0.0, a.sin());
                let strut_rot = Quat::from_rotation_y(-a + std::f32::consts::FRAC_PI_2)
                    * Quat::from_rotation_x(-0.22);
                commands.spawn((
                    Mesh3d(detail.pylon_strut_mesh.clone()),
                    MeshMaterial3d(detail.pylon_metal_mat.clone()),
                    Transform::from_translation(base + dir * 3.8 + up * 9.0)
                        .with_rotation(strut_rot),
                ));
            }
            // Levitating glowing faceted energy crystal core!
            commands.spawn((
                UplinkSpire(idx),
                Mesh3d(detail.pylon_crystal_mesh.clone()),
                MeshMaterial3d(detail.pylon_glow_mats[0].clone()),
                Transform::from_translation(base + up * 16.5)
                    .with_scale(Vec3::new(1.0, 1.9, 1.0)),
                NotShadowCaster,
            ));
            // Dual counter-rotating gyroscopic holographic orbital rings!
            commands.spawn((
                UplinkRing {
                    idx,
                    speed: 1.35,
                    bob_base_y: base.y + 16.5,
                },
                Mesh3d(detail.pylon_ring_mesh.clone()),
                MeshMaterial3d(detail.pylon_glow_mats[0].clone()),
                Transform::from_translation(base + up * 16.5)
                    .with_rotation(Quat::from_euler(EulerRot::YXZ, 0.0, 0.35, 0.20)),
                NotShadowCaster,
            ));
            commands.spawn((
                UplinkRing {
                    idx,
                    speed: -2.10,
                    bob_base_y: base.y + 16.5,
                },
                Mesh3d(detail.pylon_ring_inner_mesh.clone()),
                MeshMaterial3d(detail.pylon_glow_mats[0].clone()),
                Transform::from_translation(base + up * 16.5)
                    .with_rotation(Quat::from_euler(EulerRot::YXZ, 0.7, -0.48, 0.32)),
                NotShadowCaster,
            ));
            // Tall translucent additive orbital sky-beacon column
            commands.spawn((
                UplinkBeam(idx),
                Mesh3d(detail.pylon_beam_mesh.clone()),
                MeshMaterial3d(detail.pylon_beam_mats[0].clone()),
                Transform::from_translation(base + up * 42.0),
                NotShadowCaster,
            ));
            // 3D Holographic Ground Capture Progress Arc (24 segments at capture radius 44u!)
            let cap_r = 44.0f32;
            for seg in 0..UPLINK_ARC_SEGS {
                let a = (seg as f32 / UPLINK_ARC_SEGS as f32) * std::f32::consts::TAU;
                let sp = base + Vec3::new(a.cos() * cap_r, 0.0, a.sin() * cap_r);
                let gpos = if world.system_mode {
                    Vec3::new(sp.x, 0.6, sp.z)
                } else {
                    on_surface(sp, 0.55)
                };
                commands.spawn((
                    UplinkArcSeg { idx, seg },
                    Mesh3d(detail.pylon_arc_seg_mesh.clone()),
                    MeshMaterial3d(detail.pylon_arc_dim_mat.clone()),
                    Transform::from_translation(gpos)
                        .with_rotation(Quat::from_rotation_y(-a + std::f32::consts::FRAC_PI_2)),
                    NotShadowCaster,
                ));
            }
        }
    }

    let dt = time.delta_secs();
    let t = time.elapsed_secs();
    for (idx, u) in world.uplinks.iter().enumerate() {
        let state = match u.owner {
            None => 0,
            Some(o) => 1 + (o.0 as usize % 2),
        };
        if vis.owner.get(idx).copied() != Some(state) {
            if let Some(slot) = vis.owner.get_mut(idx) {
                *slot = state;
            }
            let mat = detail.pylon_glow_mats[state].clone();
            let bmat = detail.pylon_beam_mats[state].clone();
            for (s, _, mut m) in &mut spires {
                if s.0 == idx {
                    m.0 = mat.clone();
                }
            }
            for (b, mut m) in &mut beams {
                if b.0 == idx {
                    m.0 = bmat.clone();
                }
            }
            for (r, _, mut m) in &mut rings {
                if r.idx == idx {
                    m.0 = mat.clone();
                }
            }
        }
        // Update 3D ground capture progress ring whenever control (-100..+100) changes
        let prog = (u.control.to_f64() as f32 / 100.0).clamp(-1.0, 1.0);
        let (arc_team, lit_count) = if prog.abs() > 0.02 {
            let tm = if prog > 0.0 { 1 } else { 2 };
            let n = ((prog.abs() * UPLINK_ARC_SEGS as f32).round() as usize).min(UPLINK_ARC_SEGS);
            (tm, n)
        } else {
            (0, 0)
        };
        if vis.last_lit.get(idx).copied() != Some((arc_team, lit_count)) {
            if let Some(slot) = vis.last_lit.get_mut(idx) {
                *slot = (arc_team, lit_count);
            }
            let lit_mat = detail.pylon_glow_mats[arc_team].clone();
            let dim_mat = detail.pylon_arc_dim_mat.clone();
            for (seg, mut m) in &mut arcs {
                if seg.idx == idx {
                    m.0 = if seg.seg < lit_count && arc_team > 0 {
                        lit_mat.clone()
                    } else {
                        dim_mat.clone()
                    };
                }
            }
        }
    }
    for (s, mut tf, _) in &mut spires {
        tf.rotate_y(dt * 1.15);
        let phase = s.0 as f32 * 1.3;
        tf.translation.y += (t * 2.2 + phase).sin() * dt * 0.6;
    }
    for (r, mut tf, _) in &mut rings {
        tf.rotate_local_y(dt * r.speed);
        tf.rotate_local_z(dt * r.speed * 0.22);
        tf.translation.y = r.bob_base_y + (t * 1.9 + r.idx as f32).sin() * 0.45;
    }
}

// ---- batched soft ground contact shadows (1 draw call for all units!) ------

#[derive(Resource, Default)]
struct ContactShadows {
    batch: Option<(Entity, Handle<Mesh>)>,
}

fn draw_contact_shadows(
    mut commands: Commands,
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    fog: Res<Fog>,
    assets: Res<AssetServer>,
    mut cs: ResMut<ContactShadows>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
) {
    let world = &pb.replayer.world;
    let sys = world.system_mode;
    let frac = pb.acc.clamp(0.0, 1.0);

    let mut pos = Vec::with_capacity(world.entities.len() * 4);
    let mut nrm = Vec::with_capacity(world.entities.len() * 4);
    let mut uvs = Vec::with_capacity(world.entities.len() * 4);
    let mut cols = Vec::with_capacity(world.entities.len() * 4);
    let mut idx = Vec::with_capacity(world.entities.len() * 6);

    for e in &world.entities {
        if fog.hidden.contains(&e.id) {
            continue;
        }
        let Some(t) = tracking.0.get(&e.id) else {
            continue;
        };
        let def = &world.roster.units[e.def];
        if def.is_orbital {
            continue;
        }
        let p = crate::place(t, frac);
        let gy = if sys { 0.14 } else { crate::terrain::relief(p) + 0.16 };
        let r = if def.is_structure {
            (def.footprint.to_f64() as f32 * 1.25).max(5.0)
        } else if def.is_air {
            (def.radius.to_f64() as f32 * 1.45).max(3.5)
        } else {
            (def.radius.to_f64() as f32 * 1.80).max(3.2)
        };
        let alpha = if def.is_air { 0.24 } else if def.is_structure { 0.48 } else { 0.56 };
        let col = [0.02f32, 0.04, 0.08, alpha];
        let b = pos.len() as u32;
        pos.extend_from_slice(&[
            [p.x - r, gy, p.z - r],
            [p.x + r, gy, p.z - r],
            [p.x + r, gy, p.z + r],
            [p.x - r, gy, p.z + r],
        ]);
        nrm.extend_from_slice(&[[0.0, 1.0, 0.0]; 4]);
        uvs.extend_from_slice(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        cols.extend_from_slice(&[col; 4]);
        idx.extend_from_slice(&[b, b + 2, b + 1, b, b + 3, b + 2]);
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, nrm);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, cols);
    mesh.insert_indices(Indices::U32(idx));

    match &cs.batch {
        Some((_, h)) => {
            if let Some(mut m) = meshes.get_mut(h) {
                *m = mesh;
            }
        }
        None => {
            let h = meshes.add(mesh);
            let mat = mats.add(StandardMaterial {
                base_color: Color::WHITE,
                base_color_texture: Some(assets.load("generated/textures/effects/softdot.png")),
                unlit: true,
                alpha_mode: AlphaMode::Blend,
                cull_mode: None,
                depth_bias: 2.0,
                ..default()
            });
            let ent = commands
                .spawn((
                    Mesh3d(h.clone()),
                    MeshMaterial3d(mat),
                    Transform::IDENTITY,
                    NoFrustumCulling,
                    NotShadowCaster,
                ))
                .id();
            cs.batch = Some((ent, h));
        }
    }
}

// ---- orbit-zoom strategic unit icons ---------------------------------------

#[derive(Resource, Default)]
struct StrategicIcons {
    /// roster def id -> relative asset path of its `icon_si_*.png`
    paths: HashMap<String, Option<String>>,
    /// asset path -> (entity, mesh handle)
    batches: HashMap<String, (Entity, Handle<Mesh>)>,
}

fn resolve_si_path(def_id: &str) -> Option<String> {
    let dir = format!("{}/generated/ui/strategic_icons", skin::assets_root());
    let key = if def_id.contains("commander") {
        "commander"
    } else if def_id.contains("factory_adv") {
        "factory_adv"
    } else if def_id.contains("bot_factory") {
        "factory_bot"
    } else if def_id.contains("vehicle_factory") {
        "factory_veh"
    } else if def_id.contains("air_factory") || def_id.contains("orbital_launcher") || def_id.contains("orbital_factory") {
        "factory_air"
    } else if def_id.contains("naval_factory") {
        "factory_sea"
    } else if def_id.contains("fabrication") && def_id.contains("_adv") {
        "fabber_adv"
    } else if def_id.contains("fabrication") {
        "fabber"
    } else if def_id.contains("metal_extractor_adv") {
        "metal_extractor_adv"
    } else if def_id.contains("metal") {
        "metal_extractor"
    } else if def_id.contains("energy_plant_adv") {
        "energy_plant_adv"
    } else if def_id.contains("energy") || def_id.contains("solar") {
        "energy_plant"
    } else if def_id.contains("radar") {
        "radar"
    } else if def_id.contains("teleporter") {
        "teleporter"
    } else if def_id.contains("nuke") || def_id.contains("control_module") || def_id.contains("delta_v") || def_id.contains("unit_cannon") {
        "superweapon"
    } else if def_id.contains("air_defense") || def_id.contains("_aa") || def_id.contains("flak") || def_id.contains("ion_defense") {
        "air_defense"
    } else if def_id.contains("artillery") || def_id.contains("tactical_missile_launcher") {
        "artillery"
    } else if def_id.contains("laser_defense_adv") || def_id.contains("laser_defense") || def_id.contains("torpedo_launcher") || def_id.contains("barrier") || def_id.contains("mine") || def_id.contains("shield_pylon") {
        if def_id.contains("_adv") || def_id.contains("heavy") { "turret_heavy" } else { "turret_laser" }
    } else if def_id.starts_with("orbital/") {
        "orbital"
    } else if def_id.starts_with("air/") {
        if def_id.contains("bomber") {
            "air_bomber"
        } else if def_id.contains("gunship") {
            "air_gunship"
        } else if def_id.contains("transport") {
            "air_transport"
        } else if def_id.contains("scout") {
            "air_scout"
        } else {
            "air_fighter"
        }
    } else if def_id.starts_with("sea/") {
        if def_id.contains("sub") { "naval_sub" } else { "naval_ship" }
    } else if def_id.contains("tank") || def_id.contains("scout") || def_id.contains("colossus") {
        if def_id.contains("mortar") || def_id.contains("artillery") {
            "tank_arty"
        } else if def_id.contains("heavy") || def_id.contains("_adv") || def_id.contains("colossus") {
            "tank_heavy"
        } else {
            "tank_light"
        }
    } else if def_id.contains("sniper") {
        "bot_sniper"
    } else if def_id.contains("bomb") {
        "bot_bomb"
    } else if def_id.contains("_adv") || def_id.contains("heavy") || def_id.contains("spider") {
        "bot_heavy"
    } else {
        "bot_assault"
    };
    let full = format!("{dir}/icon_si_{key}.png");
    std::path::Path::new(&full).is_file().then_some(full)
}

/// Decode a channel-masked strategic icon PNG (Green = team-colour fill,
/// Red-minus-Green = outline trim, Alpha = silhouette + drop shadow) into a
/// clean white-fill / charcoal-outline texture so vertex colour tints it to
/// pure Team Cyan or Team Amber.
fn load_decoded_si(path: &str) -> Option<Image> {
    let bytes = std::fs::read(path).ok()?;
    let src = Image::from_buffer(
        &bytes,
        ImageType::Extension("png"),
        CompressedImageFormats::NONE,
        false,
        ImageSampler::Default,
        RenderAssetUsages::MAIN_WORLD,
    )
    .ok()?;
    let (w, h) = (src.width(), src.height());
    let data = src.data?;
    if data.len() != (w * h * 4) as usize {
        return None;
    }
    let mut out = Vec::with_capacity(data.len());
    for px in data.chunks_exact(4) {
        let r = px[0] as f32 / 255.0;
        let g = px[1] as f32 / 255.0;
        let a = px[3];
        // Green channel is the primary team-colour body; Red-only is the crisp
        // outline rim; dark halo around the outside stays black drop shadow.
        let fill = g;
        let rim = (r - g).clamp(0.0, 1.0);
        let lum = (fill + rim * 0.14).clamp(0.0, 1.0);
        let v = (lum * 255.0).round() as u8;
        out.extend_from_slice(&[v, v, v, a]);
    }
    Some(Image::new(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        out,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    ))
}

#[allow(clippy::too_many_arguments)]
fn draw_strategic_icons(
    mut commands: Commands,
    rig: Res<CameraRig>,
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    fog: Res<Fog>,
    mut images: ResMut<Assets<Image>>,
    mut si: ResMut<StrategicIcons>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut q: Query<(&mut Transform, &mut Visibility)>,
    cam: Query<(&GlobalTransform, &Camera), With<crate::MainCamera>>,
) {
    // Smoothly fade in standard strategic icons at high tactical overview altitude,
    // while keeping each faction's exclusive Commander Crest ALWAYS visible & unmistakable!
    let fade = ((rig.distance - 580.0) / 180.0).clamp(0.0, 1.0);
    let Some((cam, _)) = cam.iter().find(|(_, c)| c.is_active) else {
        return;
    };
    let eye = cam.translation();
    let (right, up) = (cam.right().as_vec3(), cam.up().as_vec3());
    let world = &pb.replayer.world;
    let frac = pb.acc.clamp(0.0, 1.0);
    let icon_half = (rig.distance * 0.0115).clamp(2.8, 13.5);
    let cmd_dir = format!("{}/generated/ui/strategic_icons", skin::assets_root());

    let mut groups: HashMap<String, Vec<([Vec3; 4], [f32; 4])>> = HashMap::new();
    for e in &world.entities {
        if fog.hidden.contains(&e.id) {
            continue;
        }
        let Some(t) = tracking.0.get(&e.id) else {
            continue;
        };
        let def = &world.roster.units[e.def];
        if !def.is_commander && fade <= 0.01 {
            continue;
        }
        let path = if def.is_commander {
            let faction_file = if t.owner % 2 == 0 {
                format!("{cmd_dir}/icon_si_commander_cyan.png")
            } else {
                format!("{cmd_dir}/icon_si_commander_amber.png")
            };
            if std::path::Path::new(&faction_file).is_file() {
                faction_file
            } else {
                let Some(p) = si
                    .paths
                    .entry(def.id.clone())
                    .or_insert_with(|| resolve_si_path(&def.id))
                    .clone()
                else {
                    continue;
                };
                p
            }
        } else {
            let Some(p) = si
                .paths
                .entry(def.id.clone())
                .or_insert_with(|| resolve_si_path(&def.id))
                .clone()
            else {
                continue;
            };
            p
        };
        let p = crate::place(t, frac);
        if (eye - p).y < -10.0 {
            continue;
        }
        let (r, lift, alpha, boost) = if def.is_commander {
            // Exclusive faction Commander Crest: prominent hovering emblem even up close,
            // scaling smoothly into an unmistakable 2.25x prestige sigil at overview zoom!
            let r_cmd = (rig.distance * 0.024).clamp(5.2, 27.5);
            let l_cmd = t.size * 1.45 + r_cmd * 0.95;
            let a_cmd = (0.86 + 0.14 * fade).clamp(0.86, 1.0);
            (r_cmd, l_cmd, a_cmd, 2.05)
        } else {
            let sc = if def.is_factory { 1.25 } else { 1.0 };
            let r_u = icon_half * sc;
            (r_u, t.size * 0.6 + r_u * 0.6, fade * 0.92, 1.4)
        };
        let at = p + Vec3::Y * lift;
        let a = right * r;
        let b = up * r;
        let corners = [at - a - b, at + a - b, at + a + b, at - a + b];
        let c = TEAM[t.owner % 2].to_linear();
        let col = [
            c.red * boost + if def.is_commander { 0.35 } else { 0.15 },
            c.green * boost + if def.is_commander { 0.35 } else { 0.15 },
            c.blue * boost + if def.is_commander { 0.35 } else { 0.15 },
            alpha,
        ];
        groups.entry(path).or_default().push((corners, col));
    }

    for (path, (e, _)) in &si.batches {
        if !groups.contains_key(path)
            && let Ok((_, mut v)) = q.get_mut(*e)
        {
            *v = Visibility::Hidden;
        }
    }
    for (path, quads) in groups {
        if quads.is_empty() {
            continue;
        }
        let centre = Vec3::ZERO;
        let n = quads.len();
        let mut pos = Vec::with_capacity(n * 4);
        let mut uvs = Vec::with_capacity(n * 4);
        let mut cols = Vec::with_capacity(n * 4);
        let mut idx = Vec::with_capacity(n * 6);
        let uv = [
            [0.0f32, 1.0],
            [1.0, 1.0],
            [1.0, 0.0],
            [0.0, 0.0],
        ];
        for (i, (corners, col)) in quads.iter().enumerate() {
            let b = (i * 4) as u32;
            for k in 0..4 {
                pos.push((corners[k] - centre).to_array());
                uvs.push(uv[k]);
                cols.push(*col);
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

        match si.batches.get(&path) {
            Some((e, h)) => {
                if let Some(mut m) = meshes.get_mut(h) {
                    *m = mesh;
                }
                if let Ok((mut t, mut v)) = q.get_mut(*e) {
                    t.translation = centre;
                    *v = Visibility::Visible;
                }
            }
            None => {
                let Some(tex) = load_decoded_si(&path).map(|img| images.add(img)) else {
                    continue;
                };
                let h = meshes.add(mesh);
                let mat = mats.add(StandardMaterial {
                    base_color: Color::WHITE,
                    base_color_texture: Some(tex),
                    unlit: true,
                    alpha_mode: AlphaMode::Blend,
                    cull_mode: None,
                    double_sided: true,
                    fog_enabled: false,
                    ..default()
                });
                let e = commands
                    .spawn((
                        Mesh3d(h.clone()),
                        MeshMaterial3d(mat),
                        Transform::from_translation(centre),
                        Visibility::Visible,
                        NoFrustumCulling,
                        NotShadowCaster,
                    ))
                    .id();
                si.batches.insert(path, (e, h));
            }
        }
    }
}

// ---- water wake ripples for amphibious & naval units -----------------------

#[derive(Component)]
struct WaterWake {
    age: f32,
    life: f32,
    start_scale: f32,
    end_scale: f32,
    mat: Handle<StandardMaterial>,
}

#[derive(Resource, Default)]
struct WakeTracker {
    prev_pos: HashMap<u32, Vec3>,
    cooldown: f32,
    ring_mesh: Option<Handle<Mesh>>,
}

fn sync_water_wakes(
    mut commands: Commands,
    time: Res<Time>,
    pb: Res<Playback>,
    lakes: Option<Res<crate::planet::Lakes>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut tracker: ResMut<WakeTracker>,
    mut wakes: Query<(Entity, &mut WaterWake, &mut Transform)>,
) {
    let dt = time.delta_secs().min(0.05);
    for (ent, mut w, mut tf) in &mut wakes {
        w.age += dt;
        if w.age >= w.life {
            commands.entity(ent).despawn();
            continue;
        }
        let u = (w.age / w.life).clamp(0.0, 1.0);
        let s = w.start_scale + (w.end_scale - w.start_scale) * u.sqrt();
        tf.scale = Vec3::new(s, 1.0, s);
        if let Some(mut m) = mats.get_mut(&w.mat) {
            m.base_color = Color::srgba(0.84, 0.94, 1.0, (1.0 - u) * (1.0 - u) * 0.42);
        }
    }

    let Some(lakes) = lakes else { return };
    tracker.cooldown = (tracker.cooldown - dt).max(0.0);
    if tracker.cooldown > 0.0 || pb.paused {
        return;
    }
    tracker.cooldown = 0.22;

    let ring_mesh = tracker
        .ring_mesh
        .get_or_insert_with(|| meshes.add(Torus::new(0.07, 0.5).mesh().minor_resolution(6).major_resolution(18)))
        .clone();

    let world = &pb.replayer.world;
    let mut spawned = 0usize;
    let mut next_prev = HashMap::with_capacity(world.entities.len());
    for e in &world.entities {
        let def = &world.roster.units[e.def];
        if def.is_structure || def.is_air {
            continue;
        }
        let p = entity_bevy_pos(e.body, e.pos, world.system_mode);
        let moved = tracker
            .prev_pos
            .get(&e.id)
            .is_some_and(|prev| prev.distance_squared(p) > 0.04);
        next_prev.insert(e.id, p);
        if !moved || spawned >= 16 {
            continue;
        }
        if lakes.bed(p) <= 1.2 {
            continue;
        }
        let surface = Vec3::new(p.x, -crate::planet::WATER_DROP + 0.12, p.z);
        let r = (def.radius.to_f64() as f32).max(1.2);
        let mat = mats.add(StandardMaterial {
            base_color: Color::srgba(0.84, 0.94, 1.0, 0.42),
            emissive: LinearRgba::rgb(0.25, 0.4, 0.5),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            ..default()
        });
        commands.spawn((
            WaterWake {
                age: 0.0,
                life: 1.05,
                start_scale: r * 1.1,
                end_scale: r * 3.8,
                mat: mat.clone(),
            },
            Mesh3d(ring_mesh.clone()),
            MeshMaterial3d(mat),
            Transform::from_translation(surface)
                .with_rotation(stand(surface, Vec3::ZERO))
                .with_scale(Vec3::new(r * 1.1, 1.0, r * 1.1)),
            NotShadowCaster,
        ));
        spawned += 1;
    }
    tracker.prev_pos = next_prev;
}

pub struct DetailsPlugin;

impl Plugin for DetailsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DeathVisuals>()
            .init_resource::<PadHolograms>()
            .init_resource::<FactorySkirts>()
            .init_resource::<Scorches>()
            .init_resource::<UplinkVisuals>()
            .init_resource::<ContactShadows>()
            .init_resource::<StrategicIcons>()
            .init_resource::<WakeTracker>()
            .add_systems(Startup, setup_assets.after(crate::setup))
            .add_systems(
                Update,
                (
                    sync_factories,
                    sync_scorches,
                    sync_shockwaves,
                    sync_fx_lights,
                    sync_uplinks,
                    sync_water_wakes,
                )
                    .after(crate::sync_entities)
                    .before(crate::skin::dress),
            )
            .add_systems(
                PostUpdate,
                (draw_strategic_icons, draw_contact_shadows)
                    .after(bevy::transform::TransformSystems::Propagate),
            );
    }
}
