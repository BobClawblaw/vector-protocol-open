//! What lies on the ground besides the baked biome maps: the metal decal on
//! every metal spot, and each biome's features (trees, rocks, crystals) in
//! clusters, as its spec lists them (`features`: model, noise band, cluster
//! count and size), wherever that biome dominates.
//!
//! All of it is drawn only: the simulation does not know it, so features keep
//! clear of the bases, metal spots, shores and rock, and they are small next to
//! the units (the source game crushes its trees underfoot). Features are laid
//! out on seat 0's half and mirrored, like the map.

use crate::planet::{HALF_X, HALF_Z, Shape, frame, on_surface, stand, to_bevy};
use crate::terrain::{Style, band, mirror};
use bevy::asset::RenderAssetUsages;
use bevy::gltf::GltfAssetLabel;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::world_serialization::prelude::WorldAssetRoot;
use vp_sim::map::{Map, Terrain};

/// Grid cells along each decal's edge so it conforms smoothly to ground relief.
const DECAL_CELLS: usize = 6;

/// Deterministic hash to [0, 1).
fn hash(i: u32, salt: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9e37_79b9) ^ salt.wrapping_mul(0x85eb_ca6b);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

/// Points spread across seat 0's flat half (`x <= 0` in Bevy) at `spacing`.
fn flat_lattice(spacing: f32) -> Vec<(u32, Vec3)> {
    let nx = (HALF_X / spacing).floor() as i32;
    let nz = ((2.0 * HALF_Z) / spacing).floor() as i32;
    let mut out = Vec::with_capacity((nx * nz) as usize);
    let mut idx = 0u32;
    for j in 0..nz {
        let z = -HALF_Z + (j as f32 + 0.5) * spacing;
        for i in 0..nx {
            let x = -HALF_X + (i as f32 + 0.5) * spacing;
            out.push((idx, Vec3::new(x, 0.0, z)));
            idx += 1;
        }
    }
    out
}

/// Where a flat surface point is relative to water and rock.
struct Ground<'a> {
    shapes: &'a [Shape],
}

impl Ground<'_> {
    fn edge(&self, p: Vec3, kind: Terrain) -> f32 {
        let q = Vec3::new(p.x, 0.0, p.z);
        self.shapes
            .iter()
            .filter(|s| s.kind == kind)
            .map(|s| q.distance(Vec3::new(s.centre.x, 0.0, s.centre.z)) - s.radius)
            .fold(f32::INFINITY, f32::min)
    }
}

/// One mesh of many square decals lying on the flat ground relief.
struct Decals {
    pos: Vec<[f32; 3]>,
    norm: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    idx: Vec<u32>,
}

impl Decals {
    fn new() -> Decals {
        Decals {
            pos: Vec::new(),
            norm: Vec::new(),
            uv: Vec::new(),
            idx: Vec::new(),
        }
    }

    fn add(&mut self, centre: Vec3, size: f32, turn: f32, lift: f32) {
        let (_, east, north) = frame(centre);
        let (s, c) = turn.sin_cos();
        let (u_axis, v_axis) = (east * c + north * s, north * c - east * s);
        let base = self.pos.len() as u32;
        let n = DECAL_CELLS;
        for j in 0..=n {
            for i in 0..=n {
                let (u, v) = (i as f32 / n as f32, j as f32 / n as f32);
                let flat = centre + (u_axis * (u - 0.5) + v_axis * (v - 0.5)) * size;
                self.pos.push(on_surface(flat, lift).to_array());
                self.norm.push([0.0, 1.0, 0.0]);
                self.uv.push([u, v]);
            }
        }
        let row = n as u32 + 1;
        for j in 0..n as u32 {
            for i in 0..n as u32 {
                let a = base + j * row + i;
                self.idx
                    .extend_from_slice(&[a, a + 1, a + row, a + 1, a + row + 1, a + row]);
            }
        }
    }

    fn mesh(self) -> Mesh {
        let mut m = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        );
        m.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.pos);
        m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.norm);
        m.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uv);
        m.insert_indices(Indices::U32(self.idx));
        let _ = m.generate_tangents();
        m
    }
}

/// A biome tree/prop that topples and fades when units or structures roll over it.
#[derive(Component)]
pub struct CrushableTree {
    pub base_rot: Quat,
    pub base_scale: Vec3,
    pub crushed_at: Option<u32>,
    pub fall_axis: Vec3,
    pub fall_t: f32,
}

/// Spatial index of crushable trees so checking against all units takes <0.05 ms.
#[derive(Resource, Default)]
pub struct TreeGrid {
    cells: std::collections::HashMap<(i32, i32, i32), Vec<(Entity, Vec3)>>,
    last_tick: u32,
}

impl TreeGrid {
    fn cell(p: Vec3) -> (i32, i32, i32) {
        ((p.x / 20.0).floor() as i32, (p.y / 20.0).floor() as i32, (p.z / 20.0).floor() as i32)
    }
}

/// Knock down biome trees as armies march through forests or build over them.
pub fn crush_trees(
    time: Res<Time>,
    pb: Res<crate::Playback>,
    grid: Option<ResMut<TreeGrid>>,
    mut trees: Query<(&mut CrushableTree, &mut Transform, &mut Visibility)>,
) {
    let Some(mut grid) = grid else {
        return;
    };
    let world = &pb.replayer.world;
    let tick = world.tick;
    // Restore trees if the user seeks backward in a replay.
    if tick < grid.last_tick {
        for (mut t, mut tf, mut vis) in &mut trees {
            if t.crushed_at.is_some_and(|ct| ct > tick) {
                t.crushed_at = None;
                t.fall_t = 0.0;
                tf.rotation = t.base_rot;
                tf.scale = t.base_scale;
                *vis = Visibility::Inherited;
            }
        }
    }
    grid.last_tick = tick;

    // Mark trees touched by any ground/amphibious unit or structure.
    for e in &world.entities {
        let def = &world.roster.units[e.def];
        if def.is_air || def.is_naval {
            continue;
        }
        let p = on_surface(to_bevy(e.pos), 0.0);
        let reach = (def.footprint.to_f64() as f32 + 3.5).max(5.5);
        let r2 = reach * reach;
        let (cx, cy, cz) = TreeGrid::cell(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(bucket) = grid.cells.get(&(cx + dx, cy + dy, cz + dz)) {
                        for &(ent, tpos) in bucket {
                            if tpos.distance_squared(p) <= r2
                                && let Ok((mut t, _, _)) = trees.get_mut(ent)
                                && t.crushed_at.is_none()
                            {
                                t.crushed_at = Some(tick);
                                let up = Vec3::Y;
                                let push = Vec3::new(tpos.x - p.x, 0.0, tpos.z - p.z)
                                    .normalize_or(Vec3::X);
                                t.fall_axis = up.cross(push).normalize_or(Vec3::X);
                            }
                        }
                    }
                }
            }
        }
    }

    // Animate toppling crushed trees AND gentle living alpine wind sway on all standing foliage!
    let dt = time.delta_secs().min(0.05) * pb.speed.clamp(0.5, 4.0);
    let wind_t = time.elapsed_secs();
    for (mut t, mut tf, mut vis) in &mut trees {
        if t.crushed_at.is_some() {
            if t.fall_t < 1.0 {
                t.fall_t = (t.fall_t + dt * 2.4).min(1.0);
                let s = t.fall_t * t.fall_t;
                let angle = s * 1.45;
                tf.rotation = Quat::from_axis_angle(t.fall_axis, angle) * t.base_rot;
                tf.scale = t.base_scale * (1.0 - s * 0.85).max(0.05);
                if t.fall_t >= 1.0 {
                    *vis = Visibility::Hidden;
                }
            }
        } else {
            // Spatial wind wave synced with our curl-noise smoke crosswind (+X, -Z)
            let p = tf.translation;
            let gust = (wind_t * 1.45 + p.x * 0.022 - p.z * 0.018).sin() * 0.028
                + (wind_t * 2.6 + p.x * 0.06 + p.z * 0.05).cos() * 0.012;
            let sway_z = -gust;
            let sway_x = -gust * 0.55;
            tf.rotation = Quat::from_euler(EulerRot::XYZ, sway_x, 0.0, sway_z) * t.base_rot;
        }
    }
}

/// Features keep this far (world units) from the bases, so the opening's
/// ground stays readable.
const BASE_CLEAR: f32 = 170.0;

pub fn spawn(
    commands: &mut Commands,
    map: &Map,
    style: &Style,
    meshes: &mut Assets<Mesh>,
    mats: &mut Assets<StandardMaterial>,
    assets: &AssetServer,
) {
    let shapes = crate::planet::shapes(map);
    let ground = Ground { shapes: &shapes };

    // The metal decal on every metal spot, at the spot's placement size.
    let mut metal = Decals::new();
    for (i, s) in map.metal_spots.iter().enumerate() {
        metal.add(
            to_bevy(s.pos),
            16.0,
            hash(i as u32, 8) * std::f32::consts::TAU,
            0.3,
        );
    }
    commands.spawn((
        Mesh3d(meshes.add(metal.mesh())),
        MeshMaterial3d(mats.add(StandardMaterial {
            base_color_texture: Some(
                assets.load("generated/textures/terrain/metal_decal.png"),
            ),
            base_color: Color::srgb(0.85, 1.0, 0.9),
            emissive: LinearRgba::rgb(0.1, 0.25, 0.16),
            alpha_mode: AlphaMode::Mask(0.5),
            perceptual_roughness: 0.5,
            depth_bias: 4.0,
            ..default()
        })),
    ));

    // Mountains are now sculpted directly into the high-resolution 3D heightfield
    // (`terrain::mountain_height`), so zero faceted low-poly rock props are placed on top.
    let _ = crate::terrain::rocks(style);

    // Each biome's features, in clusters where it dominates and the noise
    // falls in the feature's band.
    let starts: Vec<Vec3> = map.starts.iter().map(|&s| to_bevy(s)).collect();
    let spots: Vec<Vec3> = map.metal_spots.iter().map(|s| to_bevy(s.pos)).collect();
    let uplinks: Vec<Vec3> = map.uplinks.iter().map(|&u| to_bevy(u)).collect();
    let open = |q: Vec3| {
        q.x.abs() < HALF_X - 18.0
            && q.z.abs() < HALF_Z - 18.0
            && ground.edge(q, Terrain::Water) > 10.0
            && ground.edge(q, Terrain::Cliff) > 16.0
            && starts.iter().all(|s| s.distance(q) > BASE_CLEAR)
            && spots.iter().all(|s| s.distance(q) > 24.0)
            && uplinks.iter().all(|u| u.distance(q) > 36.0)
    };
    let mut placed = 0;
    let mut grid = TreeGrid::default();
    for (i, c) in flat_lattice(34.0) {
        let Some((bi, share)) = style.dominant(c) else {
            continue;
        };
        let biome = &style.biomes[bi];
        if share < 0.6 || biome.features.is_empty() {
            continue;
        }
        let f = &biome.features[(hash(i, 9) * biome.features.len() as f32) as usize];
        if !(f.noise.0..=f.noise.1).contains(&band(c, 200 + bi as u32)) {
            continue;
        }
        let is_tree = f.model.contains("tree")
            || f.model.contains("palm")
            || f.model.contains("fern")
            || f.model.contains("bush")
            || f.model.contains("cactus");
        let span = f.cluster.1.saturating_sub(f.cluster.0) + 1;
        let n = f.cluster.0 + (hash(i, 10) * span as f32) as u32;
        let (_, e, nn) = frame(c);
        for k in 0..n.min(5) {
            let salt = 11 + 3 * k;
            let q = c + (e * (hash(i, salt) - 0.5) + nn * (hash(i, salt + 1) - 0.5)) * f.spread;
            if !open(q) {
                continue;
            }
            let yaw = hash(i, salt + 2) * std::f32::consts::TAU;
            let facing = e * yaw.cos() + nn * yaw.sin();
            // Multi-species alpine grove mix on Earth: blend pines with golden-olive alpine birches & mossy shrubs!
            let pick_species = hash(i, salt + 37);
            let model_path = if style.name == "earth" && f.model.contains("pine_tree") {
                if pick_species > 0.68 {
                    "generated/models/props/alpine_birch.glb".to_string()
                } else if pick_species < 0.22 {
                    "generated/models/props/alpine_shrub.glb".to_string()
                } else {
                    f.model.clone()
                }
            } else {
                f.model.clone()
            };
            // Natural organic grove height/width variation & subtle wind lean
            let s_xz = 0.78 + hash(i, salt + 41) * 0.64;
            let s_y = s_xz * (0.88 + hash(i, salt + 43) * 0.34);
            let scale = Vec3::new(s_xz, s_y, s_xz);
            let lean_x = (hash(i, salt + 47) - 0.5) * 0.12;
            let lean_z = (hash(i, salt + 53) - 0.5) * 0.12;
            for (p, dir) in [(q, facing), (mirror(q), mirror(facing))] {
                let at = on_surface(p, -0.2);
                let rot = stand(at, dir) * Quat::from_euler(EulerRot::XYZ, lean_x, 0.0, lean_z);
                let mut ec = commands.spawn((
                    WorldAssetRoot(
                        assets.load(GltfAssetLabel::Scene(0).from_asset(model_path.clone())),
                    ),
                    Transform::from_translation(at)
                        .with_rotation(rot)
                        .with_scale(scale),
                    Visibility::default(),
                ));
                if is_tree {
                    let ent = ec.id();
                    ec.insert(CrushableTree {
                        base_rot: rot,
                        base_scale: scale,
                        crushed_at: None,
                        fall_axis: Vec3::X,
                        fall_t: 0.0,
                    });
                    grid.cells.entry(TreeGrid::cell(at)).or_default().push((ent, at));
                }
                placed += 1;
            }
        }
    }
    // Environmental storytelling: weathered granite boulder clusters along mountain feet
    // and swaying reed clumps along temperate lake shorelines (mirror-symmetric!).
    let boulder_model = "generated/models/props/smooth_boulder.glb";
    let reeds_model = "generated/models/props/shore_reeds.glb";
    let has_reeds = matches!(style.name.as_str(), "earth" | "tropical");
    for (i, c) in flat_lattice(30.0) {
        if c.x.abs() > HALF_X - 24.0 || c.z.abs() > HALF_Z - 24.0 {
            continue;
        }
        if starts.iter().any(|s| s.distance(c) < 120.0) || spots.iter().any(|s| s.distance(c) < 20.0) {
            continue;
        }
        let de_cliff = ground.edge(c, Terrain::Cliff);
        let de_water = ground.edge(c, Terrain::Water);
        if de_cliff > 6.0 && de_cliff < 20.0 && de_water > 10.0 && hash(i, 701) < 0.34 {
            let yaw = hash(i, 702) * std::f32::consts::TAU;
            let facing = Vec3::new(yaw.cos(), 0.0, yaw.sin());
            let sc = 0.8 + hash(i, 703) * 0.9;
            for (p, dir) in [(c, facing), (mirror(c), mirror(facing))] {
                let at = on_surface(p, -0.35);
                commands.spawn((
                    WorldAssetRoot(assets.load(GltfAssetLabel::Scene(0).from_asset(boulder_model.to_string()))),
                    Transform::from_translation(at)
                        .with_rotation(stand(at, dir))
                        .with_scale(Vec3::new(sc, sc * 0.78, sc)),
                    Visibility::default(),
                ));
                placed += 1;
            }
        } else if has_reeds && de_water > 1.5 && de_water < 11.5 && de_cliff > 14.0 && hash(i, 711) < 0.42 {
            let yaw = hash(i, 712) * std::f32::consts::TAU;
            let facing = Vec3::new(yaw.cos(), 0.0, yaw.sin());
            let sc = 0.85 + hash(i, 713) * 0.65;
            for (p, dir) in [(c, facing), (mirror(c), mirror(facing))] {
                let at = on_surface(p, -0.15);
                let rot = stand(at, dir);
                let ent = commands
                    .spawn((
                        WorldAssetRoot(assets.load(GltfAssetLabel::Scene(0).from_asset(reeds_model.to_string()))),
                        Transform::from_translation(at)
                            .with_rotation(rot)
                            .with_scale(Vec3::splat(sc)),
                        Visibility::default(),
                        CrushableTree {
                            base_rot: rot,
                            base_scale: Vec3::splat(sc),
                            crushed_at: None,
                            fall_axis: Vec3::X,
                            fall_t: 0.0,
                        },
                    ))
                    .id();
                grid.cells.entry(TreeGrid::cell(at)).or_default().push((ent, at));
                placed += 1;
            }
        }
    }
    commands.insert_resource(grid);
    info!("dressing: {placed} features on {}", style.name);
}
