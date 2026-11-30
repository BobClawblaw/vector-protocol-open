//! The whole planet: ground, lakes, rock massifs, atmosphere and sky, built
//! from the simulation's map with the shipped grass and rock textures.
//!
//! The simulation is Z-up (the pole is +Z); Bevy is Y-up, so [`to_bevy`] turns
//! the planet with a proper rotation and the pole points up the screen's Y.
//! Units walk on the sphere of the planet's radius, so the ground stays at that
//! radius everywhere they can go: lakes are cut into it (with a water shell
//! just below the surface) and rock massifs rise from it where they cannot.

use bevy::asset::RenderAssetUsages;
use bevy::light::{EnvironmentMapLight, NotShadowCaster};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, Face, TextureDimension, TextureFormat, TextureViewDescriptor,
    TextureViewDimension,
};
use bevy::shader::ShaderRef;
use vp_sim::V3;
use vp_sim::map::{MAP_HALF_X, MAP_HALF_Y, Map, Terrain};

/// Fresnel planetary atmosphere halo (`atmosphere.wesl`).
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct AtmosphereMaterial {
    #[uniform(0)]
    pub color: Vec4,
    #[uniform(1)]
    pub sun_dir: Vec4,
}

impl Material for AtmosphereMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://vp_viewer/atmosphere.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Add
    }

    fn specialize(
        _pipeline: &bevy::pbr::MaterialPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: bevy::pbr::MaterialPipelineKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = Some(Face::Front);
        if let Some(ds) = &mut descriptor.depth_stencil {
            ds.depth_write_enabled = Some(false);
        }
        Ok(())
    }
}

/// Animated water extension with shoreline foam (`water.wesl`).
pub type WaterMaterial = ExtendedMaterial<StandardMaterial, WaterFx>;

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct WaterFx {
    /// x: elapsed seconds, y: foam strength (1 for water, 0 for lava/murk).
    #[uniform(100)]
    pub params: Vec4,
}

impl MaterialExtension for WaterFx {
    fn fragment_shader() -> ShaderRef {
        "embedded://vp_viewer/water.wesl".into()
    }
}

/// Animated drifting cloud shell (`clouds.wesl`) using the shipped 3-octave cloud noise.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct CloudMaterial {
    /// x: elapsed seconds, y: coverage (0..1), z: max opacity, w: unused
    #[uniform(0)]
    pub params: Vec4,
    #[uniform(1)]
    pub sun_dir: Vec4,
    #[uniform(2)]
    pub atmo_tint: Vec4,
    #[texture(3)]
    #[sampler(4)]
    pub noise: Handle<Image>,
}

impl Material for CloudMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://vp_viewer/clouds.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn specialize(
        _pipeline: &bevy::pbr::MaterialPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: bevy::pbr::MaterialPipelineKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        if let Some(ds) = &mut descriptor.depth_stencil {
            ds.depth_write_enabled = Some(false);
        }
        Ok(())
    }
}

/// Active cloud & ground handles updated each frame by [`flow`].
#[derive(Resource)]
pub struct Clouds(pub Handle<CloudMaterial>);

#[derive(Resource)]
pub struct GroundMats(pub Vec<Handle<crate::ground::GroundMaterial>>);

pub struct PlanetVisualsPlugin;

impl Plugin for PlanetVisualsPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "atmosphere.wesl");
        bevy::asset::embedded_asset!(app, "water.wesl");
        bevy::asset::embedded_asset!(app, "clouds.wesl");
        app.add_plugins((
            MaterialPlugin::<AtmosphereMaterial>::default(),
            MaterialPlugin::<WaterMaterial>::default(),
            MaterialPlugin::<CloudMaterial>::default(),
        ));
    }
}

/// Load the 6-face procedural deep-space starfield & nebula skybox
/// into a Bevy `TextureViewDimension::Cube` image.
pub fn skybox_cubemap(_seed: u64, images: &mut Assets<Image>) -> Option<Handle<Image>> {
    use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
    let root = format!("{}/generated/textures/terrain/sky", crate::skin::assets_root());
    let faces = ["px", "nx", "py", "ny", "pz", "nz"];
    let mut size: Option<(u32, u32)> = None;
    let mut stacked: Vec<u8> = Vec::new();
    for face in faces {
        let path = format!("{root}/sky_{face}.png");
        let bytes = std::fs::read(&path).ok()?;
        let img = Image::from_buffer(
            &bytes,
            ImageType::Extension("png"),
            CompressedImageFormats::NONE,
            true,
            ImageSampler::Default,
            RenderAssetUsages::MAIN_WORLD,
        )
        .ok()?;
        let (w, h) = (img.width(), img.height());
        if let Some((sw, sh)) = size {
            if sw != w || sh != h {
                return None;
            }
        } else {
            size = Some((w, h));
            stacked.reserve((w * h * 4 * 6) as usize);
        }
        let data = img.data.as_ref()?;
        if data.len() != (w * h * 4) as usize {
            return None;
        }
        stacked.extend_from_slice(data);
    }
    let (w, h) = size?;
    let mut cube = Image::new(
        Extent3d {
            width: w,
            height: h * 6,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        stacked,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    let _ = cube.reinterpret_stacked_2d_as_array(6);
    cube.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    Some(images.add(cube))
}

/// Fast smooth 3D trigonometric cloud density in [0, 1] for atmospheric sky cubemaps.
#[inline]
fn sky_cloud_density(dir: Vec3) -> f32 {
    if dir.y <= 0.02 {
        return 0.0;
    }
    // Project onto an atmospheric cloud dome plane for natural perspective compression at horizon
    let p = Vec2::new(dir.x, dir.z) / (dir.y + 0.24);
    let w1 = (p.x * 1.15 + p.y * 0.78).sin() * (p.y * 1.05 - p.x * 0.62).cos();
    let w2 = (p.x * 2.45 - p.y * 1.92 + 1.3).sin() * (p.x * 1.85 + p.y * 2.35 - 0.8).cos();
    let w3 = (p.x * 5.2 + p.y * 4.7).sin() * (p.y * 5.6 - p.x * 4.1).cos();
    let raw = 0.50 + 0.34 * w1 + 0.22 * w2 + 0.10 * w3;
    let horizon_fade = ((dir.y - 0.02) / 0.22).clamp(0.0, 1.0);
    ((raw - 0.48) / 0.36).clamp(0.0, 1.0) * horizon_fade
}

/// Build a 128x128 procedural golden-hour cumulus-cloud atmospheric sky cubemap matching
/// this planet's lighting so metallic armor, cockpits, lakes, and the horizon look lifelike.
fn cubemap(style: &crate::terrain::Style, sharp: bool) -> Image {
    let n = if sharp { 128usize } else { 32usize };
    let sun_dir = Vec3::new(0.56, 0.56, 0.61).normalize();
    let [sr, sg, sb] = style.sun;
    let [kr, kg, kb] = style.sky;
    let atmo = style.atmosphere.unwrap_or([kr, kg, kb, 0.4]);
    let faces: [(Vec3, Vec3, Vec3); 6] = [
        (Vec3::X, Vec3::NEG_Z, Vec3::NEG_Y),
        (Vec3::NEG_X, Vec3::Z, Vec3::NEG_Y),
        (Vec3::Y, Vec3::X, Vec3::Z),
        (Vec3::NEG_Y, Vec3::X, Vec3::NEG_Z),
        (Vec3::Z, Vec3::X, Vec3::NEG_Y),
        (Vec3::NEG_Z, Vec3::NEG_X, Vec3::NEG_Y),
    ];
    let mut data = Vec::with_capacity(6 * n * n * 4);
    let to_u8 = |v: f32| (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8;
    for (fwd, right, down) in faces {
        for y in 0..n {
            for x in 0..n {
                let u = (x as f32 + 0.5) / n as f32 * 2.0 - 1.0;
                let v = (y as f32 + 0.5) / n as f32 * 2.0 - 1.0;
                let dir = (fwd + right * u + down * v).normalize();
                let sky_t = dir.y.clamp(0.0, 1.0);
                let ground_t = (-dir.y).clamp(0.0, 1.0);
                let horiz = (1.0 - dir.y.abs()).powf(2.4);
                let sdot = dir.dot(sun_dir).max(0.0);
                let mie = sdot.powf(5.0);
                let sun_spot = sdot.powf(if sharp { 96.0 } else { 4.5 }) * if sharp { 2.4 } else { 0.60 };

                // Base Rayleigh zenith-to-horizon atmospheric gradient
                let mut r = 0.16 + kr * 0.34 * sky_t + (atmo[0] * 0.42 + 0.24) * horiz + 0.18 * ground_t;
                let mut g = 0.24 + kg * 0.40 * sky_t + (atmo[1] * 0.44 + 0.28) * horiz + 0.22 * ground_t;
                let mut b = 0.36 + kb * 0.54 * sky_t + (atmo[2] * 0.48 + 0.34) * horiz + 0.26 * ground_t;

                // Warm Mie scattering halo toward the golden-hour sun
                r += sr * (mie * 0.38 + sun_spot);
                g += sg * (mie * 0.26 + sun_spot * 0.92);
                b += sb * (mie * 0.12 + sun_spot * 0.78);

                // Sunlit cumulus cloud banks in the upper sky dome
                if sharp && style.atmosphere.is_some() {
                    let c = sky_cloud_density(dir);
                    if c > 0.01 {
                        let c_lit = 0.65 + 0.45 * sdot;
                        let cr = (0.76 + 0.28 * sr) * c_lit;
                        let cg = (0.76 + 0.22 * sg) * c_lit;
                        let cb = (0.80 + 0.14 * sb) * c_lit;
                        r = r + (cr - r) * (c * 0.72);
                        g = g + (cg - g) * (c * 0.72);
                        b = b + (cb - b) * (c * 0.72);
                    }
                }
                data.extend_from_slice(&[to_u8(r), to_u8(g), to_u8(b), 255]);
            }
        }
    }
    let mut img = Image::new(
        Extent3d {
            width: n as u32,
            height: (n * 6) as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    let _ = img.reinterpret_stacked_2d_as_array(6);
    img.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    img
}

/// Atmospheric golden-hour skybox cubemap for habitable planets so the horizon
/// melts cleanly into luminous clouds and aerial haze instead of a dark space void.
pub fn atmosphere_skybox(style: &crate::terrain::Style, images: &mut Assets<Image>) -> Option<Handle<Image>> {
    style.atmosphere.as_ref()?;
    Some(images.add(cubemap(style, true)))
}

/// Procedural sky/sun/ground IBL light matching the planet's palette.
pub fn env_light(style: &crate::terrain::Style, images: &mut Assets<Image>) -> EnvironmentMapLight {
    EnvironmentMapLight {
        diffuse_map: images.add(cubemap(style, false)),
        specular_map: images.add(cubemap(style, true)),
        intensity: 680.0,
        ..default()
    }
}

pub const HALF_X: f32 = MAP_HALF_X as f32;
pub const HALF_Z: f32 = MAP_HALF_Y as f32;
/// Scenic sloped border apron outside the playable battlefield.
pub const SKIRT: f32 = 90.0;
const GRID_X: usize = 360;
const GRID_Z: usize = 240;
const ROCK_TILE: f32 = 28.0;
/// How far below the surface the water plane sits, and how deep lakes are cut.
pub const WATER_DROP: f32 = 0.8;
/// Deep enough that amphibious units walking a bed are under the water, as
/// the shipped depth ramp (16 units to its darkest) expects.
const LAKE_DEPTH: f32 = 18.0;

/// Simulation coordinates `(x, y, z)` to Bevy Y-up:
/// Seat 0 (`sim.x = +520`, Cyan) maps to screen LEFT (`bevy.x = -520`) and
/// Seat 1 (`sim.x = -520`, Amber) maps to screen RIGHT (`bevy.x = +520`),
/// matching the left/right HUD and live console layout with right-handed axes.
pub fn to_bevy(p: V3) -> Vec3 {
    let [x, y, z] = p.to_f64();
    Vec3::new(-(x as f32), z as f32, y as f32)
}

/// World-space offset of planetary body `body` in Solar System mode (`Vec3::ZERO` in Flat mode).
pub fn body_offset(body: u8, system_mode: bool) -> Vec3 {
    if !system_mode {
        return Vec3::ZERO;
    }
    match body {
        0 => Vec3::new(-1680.0, 0.0, 0.0), // Ares Prime (Cyan Homeworld)
        1 => Vec3::new(1680.0, 0.0, 0.0),  // Helios Prime (Amber Homeworld)
        2 => Vec3::new(0.0, 0.0, -1120.0), // Forge Moon (Central Contested Metal Moon)
        3 => Vec3::new(0.0, 0.0, 1120.0),  // Titan Gas Giant (Orbital Resource Theater)
        _ => Vec3::ZERO,
    }
}

/// Simulation `(body, pos)` to Bevy world coordinates (supports both Flat Arena and Solar System modes).
pub fn entity_bevy_pos(body: u8, p: V3, system_mode: bool) -> Vec3 {
    body_offset(body, system_mode) + to_bevy(p)
}

/// Inverse of [`to_bevy`]: Bevy XZ ground point back to clamped simulation `V3`.
pub fn from_bevy(p: Vec3) -> V3 {
    vp_sim::map::surface(V3::new(
        vp_sim::Fixed::from_f64(-p.x as f64),
        vp_sim::Fixed::from_f64(p.z as f64),
        vp_sim::Fixed::ZERO,
    ))
}

/// Flat battlefield ground basis: `(up = +Y, east = +X, north = -Z)`.
pub fn frame(_p: Vec3) -> (Vec3, Vec3, Vec3) {
    (Vec3::Y, Vec3::X, Vec3::NEG_Z)
}

/// Rotation that stands a model (Y up, facing +Z) on the flat ground at `p`,
/// facing along `facing` (projected onto the XZ plane).
pub fn stand(_p: Vec3, facing: Vec3) -> Quat {
    let up = Vec3::Y;
    let mut fwd = Vec3::new(facing.x, 0.0, facing.z);
    if fwd.length_squared() < 1e-8 {
        fwd = Vec3::NEG_Z;
    }
    let fwd = fwd.normalize();
    let right = up.cross(fwd).normalize();
    Quat::from_mat3(&Mat3::from_cols(right, up, fwd))
}

/// A point `lift` units above the drawn flat terrain relief at `(p.x, p.z)`.
pub fn on_surface(p: Vec3, lift: f32) -> Vec3 {
    Vec3::new(p.x, crate::terrain::relief(p) + lift, p.z)
}

pub(crate) struct Shape {
    pub centre: Vec3,
    pub radius: f32,
    pub kind: Terrain,
}

pub(crate) fn shapes(map: &Map) -> Vec<Shape> {
    map.features
        .iter()
        .map(|f| Shape {
            centre: to_bevy(f.centre),
            radius: f.radius.to_f64() as f32,
            kind: f.kind,
        })
        .collect()
}

/// How far below `y = 0` the drawn ground lies at `p`: lakes are cut
/// `LAKE_DEPTH` deep, easing in over the outer 45% of their radius.
pub(crate) fn bed_depth<'a>(lakes: impl Iterator<Item = &'a Shape>, p: Vec3) -> f32 {
    let q = Vec3::new(p.x, 0.0, p.z);
    let mut depth: f32 = 0.0;
    for l in lakes {
        let d = q.distance(Vec3::new(l.centre.x, 0.0, l.centre.z));
        if d < l.radius {
            let bank = (l.radius * 0.45).max(12.0).min(l.radius);
            let k = ((l.radius - d) / bank).clamp(0.0, 1.0);
            depth = depth.max(LAKE_DEPTH * k * k * (3.0 - 2.0 * k));
        }
    }
    depth
}

/// The lakes and naval basins, for standing units on the drawn water and beds.
#[derive(Resource)]
pub struct Lakes(Vec<Shape>);

impl Lakes {
    pub fn new(map: &Map) -> Lakes {
        Lakes(
            shapes(map)
                .into_iter()
                .filter(|s| s.kind == Terrain::Water)
                .collect(),
        )
    }

    /// Depth of the drawn lake bed below `y = 0` at `p` (0 on land).
    pub fn bed(&self, p: Vec3) -> f32 {
        bed_depth(self.0.iter(), Vec3::new(p.x, 0.0, p.z))
    }
}

/// Drawn ground Y height at `(p.x, p.z)`: rolling hills + monumental 3D ridged
/// alpine mountains + cut lake beds + beveled outer tabletop skirt.
pub fn ground_height(lakes: &[&Shape], p: Vec3) -> f32 {
    let q = Vec3::new(p.x, 0.0, p.z);
    let mtn = crate::terrain::mountain_height(q);
    let bed = bed_depth(lakes.iter().copied(), q);
    // Allow island mountains to rise smoothly out of lakes while carving basins elsewhere
    let base = crate::terrain::relief(q) + mtn - bed * (1.0 - (mtn / 14.0).clamp(0.0, 1.0));
    let ox = ((q.x.abs() - HALF_X) / SKIRT).clamp(0.0, 1.0);
    let oz = ((q.z.abs() - HALF_Z) / SKIRT).clamp(0.0, 1.0);
    let rim = ox.max(oz);
    let drop = rim * rim * (3.0 - 2.0 * rim) * 38.0;
    base - drop
}

/// Single flat 2.5D battlefield heightfield mesh spanning `±(HALF_X+SKIRT) × ±(HALF_Z+SKIRT)`.
fn ground_mesh(lakes: &[&Shape]) -> Mesh {
    let hx = HALF_X + SKIRT;
    let hz = HALF_Z + SKIRT;
    let (mut pos, mut nrm, mut uv, mut idx) = (vec![], vec![], vec![], vec![]);
    let at = |x: f32, z: f32| Vec3::new(x, ground_height(lakes, Vec3::new(x, 0.0, z)), z);
    for j in 0..=GRID_Z {
        let v = j as f32 / GRID_Z as f32;
        let z = (v * 2.0 - 1.0) * hz;
        for i in 0..=GRID_X {
            let u = i as f32 / GRID_X as f32;
            let x = (u * 2.0 - 1.0) * hx;
            let p = at(x, z);
            let dx = at(x + 1.5, z) - at(x - 1.5, z);
            let dz = at(x, z + 1.5) - at(x, z - 1.5);
            let normal = dz.cross(dx).normalize_or(Vec3::Y);
            pos.push(p.to_array());
            nrm.push(normal.to_array());
            uv.push([u, v]);
        }
    }
    let row = (GRID_X + 1) as u32;
    for j in 0..GRID_Z as u32 {
        for i in 0..GRID_X as u32 {
            let a = j * row + i;
            let (b, c, d) = (a + 1, a + row, a + row + 1);
            idx.extend_from_slice(&[a, c, d, a, d, b]);
        }
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, nrm)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
    .with_inserted_indices(Indices::U32(idx))
    .with_generated_tangents()
    .expect("ground mesh has normals and UVs")
}

/// Distance on the XZ plane from `p` to the nearest water edge: negative inside water.
fn shore_distance(lakes: &[&Shape], p: Vec3) -> f32 {
    let q = Vec3::new(p.x, 0.0, p.z);
    lakes
        .iter()
        .map(|l| q.distance(Vec3::new(l.centre.x, 0.0, l.centre.z)) - l.radius)
        .fold(f32::INFINITY, f32::min)
}

/// Flat water/lava surface over lakes and naval basins.
fn water_mesh(lakes: &[&Shape], ramp: &[[f32; 4]]) -> Mesh {
    let hx = HALF_X + SKIRT;
    let hz = HALF_Z + SKIRT;
    let (mut pos, mut nrm, mut uv, mut col, mut idx) = (vec![], vec![], vec![], vec![], vec![]);
    let mut kept = Vec::with_capacity((GRID_X + 1) * (GRID_Z + 1));
    for j in 0..=GRID_Z {
        let z = (j as f32 / GRID_Z as f32 * 2.0 - 1.0) * hz;
        for i in 0..=GRID_X {
            let x = (i as f32 / GRID_X as f32 * 2.0 - 1.0) * hx;
            let p = Vec3::new(x, 0.0, z);
            let sd = shore_distance(lakes, p);
            let depth = (bed_depth(lakes.iter().copied(), p) - WATER_DROP).max(0.0);
            let t = (depth / 16.0).clamp(0.0, 1.0);
            let rx = t * (ramp.len() - 1) as f32;
            let (ri, rf) = (rx.floor() as usize, rx.fract());
            let a = ramp[ri];
            let b = ramp[(ri + 1).min(ramp.len() - 1)];
            let c: [f32; 4] = std::array::from_fn(|k| a[k] + (b[k] - a[k]) * rf);
            let shore = ((0.5 + depth * 3.0) * 0.5).clamp(0.0, 1.0);
            let y = if sd > 0.0 { -6.0 } else { -WATER_DROP };
            pos.push([x, y, z]);
            nrm.push([0.0, 1.0, 0.0]);
            uv.push([x / WATER_TILE, z / WATER_TILE]);
            col.push([c[0], c[1], c[2], c[3] * shore]);
            kept.push(sd < 0.0);
        }
    }
    let row = GRID_X + 1;
    for j in 0..GRID_Z {
        for i in 0..GRID_X {
            let a = j * row + i;
            if [a, a + 1, a + row, a + row + 1].iter().any(|&k| kept[k]) {
                let a = a as u32;
                let (b, c, d) = (a + 1, a + row as u32, a + row as u32 + 1);
                idx.extend_from_slice(&[a, c, d, a, d, b]);
            }
        }
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, nrm)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, col)
    .with_inserted_indices(Indices::U32(idx))
    .with_generated_tangents()
    .expect("water mesh has normals and UVs")
}

/// World units per repeat of the water normal map (`texScale` in
/// `liquid_flow.fs`).
const WATER_TILE: f32 = 120.0;

/// The depth ramp as linear RGBA, from `water_depth_diffuse` (128 x 1).
fn water_ramp(path: &str) -> Vec<[f32; 4]> {
    let fallback = vec![[0.0, 0.07, 0.13, 0.5], [0.0, 0.05, 0.12, 0.95]];
    let Ok(bytes) = std::fs::read(format!("{}/{path}", crate::skin::assets_root())) else {
        return fallback;
    };
    let Ok(img) = Image::from_buffer(
        &bytes,
        bevy::image::ImageType::Extension("png"),
        bevy::image::CompressedImageFormats::NONE,
        false,
        bevy::image::ImageSampler::Default,
        RenderAssetUsages::MAIN_WORLD,
    ) else {
        return fallback;
    };
    let w = img.width() as usize;
    let Some(data) = img.data.as_ref() else {
        return fallback;
    };
    let lin = |v: u8| Color::srgb_u8(v, 0, 0).to_linear().red;
    (0..w)
        .map(|x| {
            let p = &data[x * 4..x * 4 + 4];
            [lin(p[0]), lin(p[1]), lin(p[2]), p[3] as f32 / 255.0]
        })
        .collect()
}

/// The water's material, whose normal map drifts and shoreline foam animates.
#[derive(Resource)]
pub struct Water(Handle<WaterMaterial>);

/// Drift the water's normal map, animate shoreline foam, scroll planetary
/// clouds, and move subtle ground cloud shadows.
pub fn flow(
    time: Res<Time>,
    water: Option<Res<Water>>,
    clouds: Option<Res<Clouds>>,
    ground: Option<Res<GroundMats>>,
    mut mats: ResMut<Assets<WaterMaterial>>,
    mut cloud_mats: ResMut<Assets<CloudMaterial>>,
    mut ground_mats: ResMut<Assets<crate::ground::GroundMaterial>>,
) {
    let t = time.elapsed_secs();
    if let Some(water) = water
        && let Some(mut m) = mats.get_mut(&water.0)
    {
        let wobble = Vec2::new((t * 0.21).sin(), (t * 0.17).cos()) * 0.02;
        m.base.uv_transform =
            bevy::math::Affine2::from_translation(Vec2::new(t * 0.004, t * 0.0027) + wobble);
        m.extension.params.x = t;
    }
    if let Some(clouds) = clouds
        && let Some(mut c) = cloud_mats.get_mut(&clouds.0)
    {
        c.params.x = t;
    }
    if let Some(ground) = ground {
        for h in &ground.0 {
            if let Some(mut g) = ground_mats.get_mut(h) {
                g.extension.params.w = t + 0.01;
            }
        }
    }
}

/// How tall a rock massif of this radius is drawn (its broken top rises up
/// to 12% higher).
pub fn massif_height(radius: f32) -> f32 {
    10.0 + radius * 0.35
}

/// One rock massif: a craggy plateau whose foot covers everything the
/// simulation treats as rock, so units never appear inside a cliff.
fn massif_mesh(s: &Shape, seed: u32) -> Mesh {
    const RINGS: usize = 14;
    const SEGS: usize = 72;
    let (_, east, north) = frame(s.centre);
    let height = massif_height(s.radius);
    let phase = seed as f32 * 1.37;
    let (mut pos, mut uv, mut idx) = (vec![], vec![], vec![]);
    for ring in 0..=RINGS {
        // The foot of the slope (t = 1) meets the ground at most at the rock's
        // radius, where the simulation stops units' bodies, so nothing that
        // stands on open ground is drawn inside the rock.
        let t = ring as f32 / RINGS as f32;
        for seg in 0..=SEGS {
            let a = seg as f32 / SEGS as f32 * std::f32::consts::TAU;
            // a ragged outline and a broken top
            let edge = 0.92 + 0.05 * (a * 3.0 + phase).sin() + 0.03 * (a * 7.0 + phase * 2.0).sin();
            let r = s.radius * t * edge;
            let top = height * (1.0 + 0.12 * (a * 5.0 + phase).sin() * (t * 6.0).cos());
            let k = ((t - 0.55) / 0.45).clamp(0.0, 1.0);
            let h = top * (1.0 - k * k * (3.0 - 2.0 * k)) - 2.5 * k;
            let flat = s.centre + (east * a.cos() + north * a.sin()) * r;
            let p = Vec3::new(flat.x, crate::terrain::relief(flat) + h, flat.z);
            pos.push(p);
            uv.push([a * s.radius / ROCK_TILE, (r + height - h) / ROCK_TILE]);
        }
    }
    let row = (SEGS + 1) as u32;
    for ring in 0..RINGS as u32 {
        for seg in 0..SEGS as u32 {
            let a = ring * row + seg;
            let (b, c, d) = (a + 1, a + row, a + row + 1);
            idx.extend_from_slice(&[a, d, b, a, c, d]);
        }
    }
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
    .with_inserted_indices(Indices::U32(idx));
    mesh.compute_smooth_normals();
    mesh
}

/// A far shell of stars: small quads facing the planet, a few tinted.
fn star_mesh() -> Mesh {
    let (mut pos, mut col, mut idx) = (vec![], vec![], vec![]);
    let mut h: u32 = 0x9e37_79b9;
    let mut rnd = || {
        h ^= h << 13;
        h ^= h >> 17;
        h ^= h << 5;
        h as f32 / u32::MAX as f32
    };
    for _ in 0..3000 {
        let z = rnd() * 2.0 - 1.0;
        let a = rnd() * std::f32::consts::TAU;
        let r = (1.0 - z * z).sqrt();
        let dir = Vec3::new(r * a.cos(), z, r * a.sin());
        let size = 6.0 + 18.0 * rnd().powi(6);
        let (_, e, n) = frame(dir);
        let c = dir * 14_000.0;
        let base = pos.len() as u32;
        for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            pos.push(c + (e * x + n * y) * size);
        }
        let warm = rnd();
        let b = 0.6 + 2.4 * rnd().powi(3);
        let tint = if warm > 0.8 {
            [1.0, 0.8, 0.6]
        } else if warm < 0.2 {
            [0.7, 0.8, 1.0]
        } else {
            [1.0, 1.0, 1.0]
        };
        for _ in 0..4 {
            col.push([tint[0] * b, tint[1] * b, tint[2] * b, 1.0]);
        }
        idx.extend_from_slice(&[base, base + 2, base + 1, base, base + 3, base + 2]);
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, col)
    .with_inserted_indices(Indices::U32(idx))
}

/// The terrain's normal maps are packed two-channel (X in alpha, Y in green,
/// red and blue fixed at 1). Read as RGB they tilt every normal 45 degrees,
/// which darkens whole cube faces, so rebuild a plain tangent-space map.
pub fn unpacked_normal_map(path: &str) -> Option<Image> {
    use bevy::image::{
        CompressedImageFormats, ImageAddressMode, ImageSampler, ImageSamplerDescriptor, ImageType,
    };
    let bytes = std::fs::read(format!("{}/{path}", crate::skin::assets_root())).ok()?;
    let mut img = Image::from_buffer(
        &bytes,
        ImageType::Extension("png"),
        CompressedImageFormats::NONE,
        false,
        ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            ..ImageSamplerDescriptor::linear()
        }),
        RenderAssetUsages::RENDER_WORLD,
    )
    .ok()?;
    let (w, h) = (img.width(), img.height());
    let data = img.data.as_mut()?;
    if data.len() != (w * h * 4) as usize {
        return None;
    }
    for px in data.chunks_exact_mut(4) {
        let x = px[3] as f32 / 127.5 - 1.0;
        let y = px[1] as f32 / 127.5 - 1.0;
        let z = (1.0 - x * x - y * y).max(0.0).sqrt();
        px[0] = ((x + 1.0) * 127.5).round() as u8;
        px[2] = ((z + 1.0) * 127.5).round() as u8;
        px[3] = 255;
    }
    Some(img)
}

/// The water's shipped textures: its normal map and its depth ramp.
pub struct WaterTextures {
    pub normal: Option<Handle<Image>>,
    pub ramp: Vec<[f32; 4]>,
}

impl WaterTextures {
    pub fn load(images: &mut Assets<Image>) -> WaterTextures {
        let dir = "generated/textures/effects";
        WaterTextures {
            normal: unpacked_normal_map(&format!("{dir}/water_normal.png"))
                .map(|i| images.add(i)),
            ramp: water_ramp(&format!("{dir}/water_diffuse.png")),
        }
    }
}

/// Spawn the planet, its liquid, rock, atmosphere, the stars and the sun.
#[allow(clippy::too_many_arguments)]
pub fn spawn(
    commands: &mut Commands,
    map: &Map,
    meshes: &mut Assets<Mesh>,
    mats: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    style: &crate::terrain::Style,
    faces: Vec<crate::terrain::FaceMaps>,
    res: usize,
    water_tex: WaterTextures,
    rock_tex: Handle<Image>,
    cloud_tex: Handle<Image>,
    ground_mats: &mut Assets<crate::ground::GroundMaterial>,
    water_mats: &mut Assets<WaterMaterial>,
    atmo_mats: &mut Assets<AtmosphereMaterial>,
    cloud_mats: &mut Assets<CloudMaterial>,
) {
    let shapes = shapes(map);
    let lakes: Vec<&Shape> = shapes.iter().filter(|s| s.kind == Terrain::Water).collect();
    let has_clouds = style.atmosphere.is_some() && style.name != "lava" && style.name != "moon";
    // The ground: one mesh per cube face, each with its baked biome maps and
    // the main biome tile's fine detail close to the camera.
    let (detail, repeats) = match crate::terrain::detail(style) {
        Some((img, repeats)) => (images.add(img), repeats),
        None => (Handle::default(), 0.0),
    };
    // Bespoke geological cliff rock + alpine snow/caprock palettes per planet biome
    let (rock_color, snow_color) = match style.name.as_str() {
        "desert" => (
            Vec4::new(0.42, 0.24, 0.14, 0.0), // Warm red-ochre sandstone canyons
            Vec4::new(0.72, 0.54, 0.34, 24.0), // Sun-bleached mesa sandstone caprock
        ),
        "lava" => (
            Vec4::new(0.09, 0.08, 0.10, 1.35), // Obsidian basalt + glowing volcanic veins
            Vec4::new(0.18, 0.16, 0.18, -1.0), // No snow on lava
        ),
        "tropical" => (
            Vec4::new(0.20, 0.22, 0.19, 0.0), // Dark volcanic karst stone
            Vec4::new(0.12, 0.38, 0.16, 16.0), // Lush highland cloud-forest moss crests
        ),
        "moon" => (
            Vec4::new(0.22, 0.24, 0.28, 0.0), // Lunar crater basalt
            Vec4::new(0.56, 0.58, 0.64, 18.0), // Bright sunlit regolith ridge dust
        ),
        "ice_boss" => (
            Vec4::new(0.16, 0.24, 0.36, 0.0), // Glacial slate-blue granite
            Vec4::new(0.84, 0.93, 1.00, 11.0), // Sparkling polar snowpack
        ),
        _ => (
            Vec4::new(0.22, 0.24, 0.27, 0.0), // Rich natural alpine slate-granite cliffs
            Vec4::new(0.84, 0.89, 0.95, 22.0), // Crisp snow dusting strictly on high alpine summits!
        ),
    };
    let mut spawned_ground = Vec::with_capacity(1);
    if let Some(maps) = faces.into_iter().next() {
        let color = images.add(crate::terrain::mipmapped(res, maps.color, true));
        let normal = images.add(crate::terrain::mipmapped(res, maps.normal, false));
        let gm = ground_mats.add(crate::ground::GroundMaterial {
            base: StandardMaterial {
                base_color_texture: Some(color),
                normal_map_texture: Some(normal),
                perceptual_roughness: 0.90,
                reflectance: 0.32,
                ..default()
            },
            extension: crate::ground::GroundDetail {
                params: Vec4::new(
                    repeats,
                    if repeats > 0.0 { 1.1 } else { 0.0 },
                    380.0,
                    if has_clouds { 0.01 } else { 0.0 },
                ),
                texture: detail.clone(),
                rock_color,
                snow_color,
            },
        });
        spawned_ground.push(gm.clone());
        commands.spawn((
            Mesh3d(meshes.add(ground_mesh(&lakes))),
            MeshMaterial3d(gm),
        ));
    }
    if has_clouds {
        commands.insert_resource(GroundMats(spawned_ground));
    }
    // The liquid. Water: depth-ramp colour and opacity per vertex, the shipped
    // water normal map drifting over it, a sharp sun glint and strong Fresnel
    // (spec power 100 and F0 0.2 in `liquid_flow.fs`). Lava glows and
    // crawls; other planets' pools are dark and glassy.
    let liquid = match style.liquid {
        crate::terrain::Liquid::Water => StandardMaterial {
            base_color: Color::WHITE,
            normal_map_texture: water_tex.normal,
            perceptual_roughness: 0.1,
            reflectance: 1.0,
            alpha_mode: AlphaMode::Blend,
            ..default()
        },
        crate::terrain::Liquid::Lava => {
            let molten = crate::terrain::molten().map(|i| images.add(i));
            StandardMaterial {
                base_color: Color::srgb(0.3, 0.3, 0.3),
                base_color_texture: molten.clone(),
                emissive: LinearRgba::rgb(1.6, 1.6, 1.6),
                emissive_texture: molten,
                perceptual_roughness: 0.75,
                ..default()
            }
        }
        crate::terrain::Liquid::Murk => StandardMaterial {
            base_color: Color::srgba(0.05, 0.06, 0.08, 0.92),
            normal_map_texture: water_tex.normal,
            perceptual_roughness: 0.2,
            reflectance: 0.6,
            alpha_mode: AlphaMode::Blend,
            ..default()
        },
    };
    let foam_on = match style.liquid {
        crate::terrain::Liquid::Water => 1.0,
        crate::terrain::Liquid::Lava => -1.0,
        crate::terrain::Liquid::Murk => 0.0,
    };
    let water = water_mats.add(WaterMaterial {
        base: liquid,
        extension: WaterFx {
            params: Vec4::new(0.0, foam_on, 0.0, 0.0),
        },
    });
    commands.spawn((
        Mesh3d(meshes.add(water_mesh(&lakes, &water_tex.ramp))),
        MeshMaterial3d(water.clone()),
        NotShadowCaster,
    ));
    commands.insert_resource(Water(water));
    // Mountains are sculpted seamlessly into `ground_mesh` (`terrain::mountain_height`);
    // skip spawning legacy `massif_mesh` caps so zero low-poly cones appear.
    let _ = rock_tex;

    // Key sun direction & deep-space backdrop (flat battlefield keeps skies clear
    // at all tactical zoom heights while casting drifting cloud shadows on ground).
    let _ = (atmo_mats, cloud_mats, cloud_tex);
    let sun_from = Vec3::new(0.56, 0.56, 0.61).normalize();
    // Visible glowing solar disc + soft golden corona aligned with the sun light
    let [sr, sg, sb] = style.sun;
    let top = sr.max(sg).max(sb).max(0.01);
    let soft = |c: f32| 0.58 + 0.42 * c / top;
    let sun_col = Color::srgb(soft(sr), soft(sg), soft(sb));
    let sun_pos = sun_from * 15_500.0;
    commands.spawn((
        Mesh3d(meshes.add(Sphere::new(520.0).mesh().ico(4).unwrap())),
        MeshMaterial3d(mats.add(StandardMaterial {
            base_color: Color::WHITE,
            emissive: LinearRgba::from(sun_col) * 9.0,
            unlit: true,
            fog_enabled: false,
            ..default()
        })),
        Transform::from_translation(sun_pos),
        NotShadowCaster,
    ));
    commands.spawn((
        Mesh3d(meshes.add(Sphere::new(1150.0).mesh().ico(4).unwrap())),
        MeshMaterial3d(mats.add(StandardMaterial {
            base_color: Color::srgba(soft(sr), soft(sg) * 0.85, soft(sb) * 0.65, 0.14),
            emissive: LinearRgba::from(sun_col) * 1.8,
            alpha_mode: AlphaMode::Add,
            unlit: true,
            fog_enabled: false,
            ..default()
        })),
        Transform::from_translation(sun_pos),
        NotShadowCaster,
    ));
    commands.spawn((
        Mesh3d(meshes.add(star_mesh())),
        MeshMaterial3d(mats.add(StandardMaterial {
            base_color: Color::WHITE,
            unlit: true,
            fog_enabled: false,
            ..default()
        })),
        NotShadowCaster,
    ));
    // 3-Point Cinematic Lighting Rig:
    // 1. Warm golden-hour key sunlight casting razor-sharp 4096 cascaded shadows
    let golden_dir = Vec3::new(-0.56, -0.56, -0.61).normalize();
    commands.spawn((
        DirectionalLight {
            illuminance: 16_200.0,
            color: sun_col,
            shadow_maps_enabled: true,
            ..default()
        },
        Sun,
        shadow_reach(400.0),
        Transform::default().looking_to(golden_dir, Vec3::Y),
    ));
    // 2. Cool azure sky hemisphere fill shining DOWN from the opposite sky quadrant:
    // lifts cast shadows out of pitch black into lush atmospheric sapphire twilight!
    let [kr, kg, kb] = style.sky;
    commands.spawn((
        DirectionalLight {
            illuminance: 6_800.0,
            color: Color::srgb(
                (kr * 0.60 + 0.28).clamp(0.0, 1.0),
                (kg * 0.72 + 0.38).clamp(0.0, 1.0),
                (kb * 0.90 + 0.50).clamp(0.0, 1.0),
            ),
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::default().looking_to(Vec3::new(0.55, -0.68, 0.52).normalize(), Vec3::Y),
    ));
    // 3. Subtle warm cross-rim accent light to catch metallic clearcoat armor bevels & cliff ridges
    commands.spawn((
        DirectionalLight {
            illuminance: 2_400.0,
            color: Color::srgb(1.0, 0.88, 0.72),
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::default().looking_to(Vec3::new(0.68, -0.34, -0.64).normalize(), Vec3::Y),
    ));
    commands.insert_resource(bevy::light::DirectionalLightShadowMap { size: 4096 });
}

#[derive(Component)]
pub struct Sun;

/// Shadow cascades for a camera `distance` from its focus: tight first cascade
/// keeps unit and structure shadows razor-sharp up close.
fn shadow_reach(distance: f32) -> bevy::light::CascadeShadowConfig {
    bevy::light::CascadeShadowConfigBuilder {
        num_cascades: 4,
        minimum_distance: 1.0,
        first_cascade_far_bound: (distance * 0.65).max(40.0),
        maximum_distance: (distance * 4.0).max(600.0),
        overlap_proportion: 0.25,
    }
    .build()
}

/// Refit the sun's shadow cascades when the camera zooms by more than 10%.
pub fn fit_shadows(
    cam: Query<&Transform, With<crate::MainCamera>>,
    mut sun: Query<&mut bevy::light::CascadeShadowConfig, With<Sun>>,
    mut fitted: Local<f32>,
) {
    let (Ok(cam), Ok(mut config)) = (cam.single(), sun.single_mut()) else {
        return;
    };
    // Altitude of the camera above the flat battlefield
    let distance = cam.translation.y.max(40.0);
    if (distance / fitted.max(1.0) - 1.0).abs() > 0.1 {
        *fitted = distance;
        *config = shadow_reach(distance);
    }
}
