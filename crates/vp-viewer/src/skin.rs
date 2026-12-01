//! Unit model appearance: team colours from the PBR mask, material map,
//! and optional animation clips.
//!
//! Each procedural unit model is paired with three sibling maps (`<model>_diffuse`,
//! `_mask`, `_material`, generated next to each GLB by `vp-forge`). Its shader
//! blends the team colour into the diffuse with an overlay, keyed by the mask's
//! red (primary) and green (secondary) channels; the mask's blue channel is
//! self-illumination. The material map holds the specular mask (R), gloss (G)
//! and a metal flag (B) that tints highlights with the diffuse. Those are baked
//! here, once per model and team, into a standard PBR material.
//!
//! Animation: the glTF loader puts the `AnimationPlayer` on the scene's own
//! animation root (every bone is bound to that entity), so the clip graph is
//! attached there once the scene has spawned, never to our model root.

use super::TEAM;
use bevy::animation::prelude::{
    AnimationClip, AnimationGraph, AnimationGraphHandle, AnimationNodeIndex, AnimationPlayer,
};
use bevy::asset::RenderAssetUsages;
use bevy::gltf::GltfAssetLabel;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat};
use bevy::shader::ShaderRef;
use std::collections::HashMap;

/// Secondary team colour: the primary darkened, as the shipped colour pairs are.
fn team_rgb(team: usize) -> ([f32; 3], [f32; 3]) {
    let c = TEAM[team].to_srgba();
    let p = [c.red, c.green, c.blue];
    (p, p.map(|v| v * 0.45))
}

/// Root of the asset tree, as the asset server resolves it.
/// Checks `VP_ASSETS_ROOT`, then `./assets`, then `<exe>/assets`, then
/// `<exe>/../Resources/assets` (macOS app bundle).
pub fn assets_root() -> String {
    if let Ok(v) = std::env::var("VP_ASSETS_ROOT") {
        return v;
    }
    let cwd = std::env::current_dir().unwrap_or_default().join("assets");
    if cwd.is_dir() {
        return cwd.to_string_lossy().to_string();
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for candidate in [
            dir.join("assets"),
            dir.parent()
                .map(|p| p.join("Resources/assets"))
                .unwrap_or_default(),
        ] {
            if candidate.is_dir() {
                return candidate.to_string_lossy().to_string();
            }
        }
    }
    cwd.to_string_lossy().to_string()
}

struct Rgba {
    w: u32,
    h: u32,
    px: Vec<u8>,
}

impl Rgba {
    fn load(path: &str) -> Option<Rgba> {
        let bytes = std::fs::read(path).ok()?;
        let img = Image::from_buffer(
            &bytes,
            ImageType::Extension("png"),
            CompressedImageFormats::NONE,
            false,
            ImageSampler::Default,
            RenderAssetUsages::MAIN_WORLD,
        )
        .ok()?;
        let px = img.data.clone()?;
        let (w, h) = (img.width(), img.height());
        (px.len() == (w * h * 4) as usize).then_some(Rgba { w, h, px })
    }

    /// Nearest texel at the same UV, so maps of different sizes line up.
    fn at(&self, x: u32, y: u32, w: u32, h: u32) -> [f32; 4] {
        let sx = (x * self.w / w).min(self.w - 1);
        let sy = (y * self.h / h).min(self.h - 1);
        let i = ((sy * self.w + sx) * 4) as usize;
        [0, 1, 2, 3].map(|c| self.px[i + c] as f32 / 255.0)
    }
}

fn image(w: u32, h: u32, px: Vec<u8>, format: TextureFormat) -> Image {
    Image::new(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        px,
        format,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// Choose the procedural PBR material class atlas for a unit model path.
fn atlas_class_for(model: &str) -> &'static str {
    if model.contains("/commanders/") || model.contains("bot_") || model.contains("assault_bot") || model.contains("fabrication_bot") {
        "mech"
    } else if model.contains("/air/") || model.contains("/orbital/") {
        "aero"
    } else if model.contains("tank_") || model.contains("/sea/") || model.contains("aa_missile_vehicle") || model.contains("land_scout") || model.contains("fabrication_vehicle") {
        "armor"
    } else {
        "struct"
    }
}

/// Bake one team's PBR material from sibling maps or the shared class PBR+Normal atlas.
fn bake(model: &str, team: usize, images: &mut Assets<Image>) -> Option<StandardMaterial> {
    let root = assets_root();
    let sibling = format!("{root}/{}", model.trim_end_matches(".glb"));
    let class_base = format!("{root}/generated/textures/units/{}", atlas_class_for(model));
    let base = if std::path::Path::new(&format!("{sibling}_diffuse.png")).exists() {
        sibling
    } else {
        class_base
    };
    let diffuse = Rgba::load(&format!("{base}_diffuse.png"))?;
    let mask = Rgba::load(&format!("{base}_mask.png"));
    let material = Rgba::load(&format!("{base}_material.png"));
    let normal_img = Rgba::load(&format!("{base}_normal.png")).map(|n| {
        images.add(image(n.w, n.h, n.px, TextureFormat::Rgba8Unorm))
    });
    let (w, h) = (diffuse.w, diffuse.h);
    let (primary, secondary) = team_rgb(team);
    let n = (w * h * 4) as usize;
    let (mut colour, mut glow, mut mr) = (vec![0u8; n], vec![0u8; n], vec![0u8; n]);
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    for y in 0..h {
        for x in 0..w {
            let d = diffuse.at(x, y, w, h);
            let m = mask.as_ref().map_or([0.0; 4], |t| t.at(x, y, w, h));
            let mat = material
                .as_ref()
                .map_or([0.0, 0.5, 0.0, 1.0], |t| t.at(x, y, w, h));
            let i = ((y * w + x) * 4) as usize;
            for c in 0..3 {
                // Blend dark neutral chassis -> rich saturated team armor without white washout!
                let base_tone = d[c];
                let pri_col = (base_tone * 0.85 * primary[c] * 1.18).clamp(0.0, 1.0);
                let sec_col = (base_tone * 0.90 * secondary[c] * 1.15).clamp(0.0, 1.0);
                let mut v = base_tone;
                v = v + (sec_col - v) * m[1];
                v = v + (pri_col - v) * m[0];
                // Emissive core retains vivid bright team glow
                let e_col = (0.35 + 0.65 * primary[c]) * m[2];
                colour[i + c] = byte(if m[2] > 0.5 { e_col } else { v });
                glow[i + c] = byte(e_col);
            }
            colour[i + 3] = 255;
            glow[i + 3] = 255;
            // Rich metallic sheen with crisp specular edge highlights on armor plates.
            let rough = if mat[0] > 0.0 {
                (1.0 - 0.90 * mat[1]).sqrt().clamp(0.14, 0.66)
            } else {
                0.70
            };
            let metal = mat[2] * mat[0] * 0.78;
            mr[i + 1] = byte(rough);
            mr[i + 2] = byte(metal);
            mr[i + 3] = 255;
        }
    }
    Some(StandardMaterial {
        base_color_texture: Some(images.add(image(w, h, colour, TextureFormat::Rgba8UnormSrgb))),
        normal_map_texture: normal_img,
        emissive_texture: Some(images.add(image(w, h, glow, TextureFormat::Rgba8UnormSrgb))),
        // Luminous HDR team plasma cores, visors, build pads, and thrusters!
        emissive: LinearRgba::rgb(2.8, 2.8, 2.8) * 5.6,
        metallic_roughness_texture: Some(images.add(image(w, h, mr, TextureFormat::Rgba8Unorm))),
        metallic: 1.0,
        perceptual_roughness: 1.0,
        // Aerospace ceramic clearcoat lacquer for crisp sunlight specular glints on armor bevels
        clearcoat: 0.62,
        clearcoat_perceptual_roughness: 0.14,
        reflectance: 0.72,
        double_sided: true,
        cull_mode: None,
        ..default()
    })
}

/// Clip names in a GLB, in file order, read from its JSON chunk.
pub fn clip_names(model: &str) -> Vec<String> {
    let Ok(bytes) = std::fs::read(format!("{}/{model}", assets_root())) else {
        return Vec::new();
    };
    if bytes.len() < 20 {
        return Vec::new();
    }
    let jl = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
    let Some(json) = bytes.get(20..20 + jl) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(json) else {
        return Vec::new();
    };
    v.get("animations")
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .map(|c| {
                    c.get("name")
                        .and_then(|n| n.as_str())
                        .unwrap_or("")
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A model's clip graph and the clips the viewer plays.
#[derive(Clone)]
pub struct Clips {
    pub graph: Handle<AnimationGraph>,
    /// Every clip in the model, in file order: its name, graph node and asset.
    pub names: Vec<String>,
    pub nodes: Vec<AnimationNodeIndex>,
    pub handles: Vec<Handle<AnimationClip>>,
}

impl Clips {
    pub fn load(
        model: &str,
        assets: &AssetServer,
        graphs: &mut Assets<AnimationGraph>,
    ) -> Option<Clips> {
        let names = clip_names(model);
        if names.is_empty() {
            return None;
        }
        let handles: Vec<Handle<AnimationClip>> = (0..names.len())
            .map(|i| assets.load(GltfAssetLabel::Animation(i).from_asset(model.to_string())))
            .collect();
        let (graph, nodes) = AnimationGraph::from_clips(handles.clone());
        Some(Clips {
            graph: graphs.add(graph),
            names,
            nodes,
            handles,
        })
    }
}

/// On a model root: the team look and clips to wire up once its scene spawns.
#[derive(Component)]
pub struct ModelLook {
    pub model: String,
    pub team: usize,
    pub clips: Option<Clips>,
}

/// On a model root, once its scene's animation player exists.
#[derive(Component)]
pub struct Rig {
    pub player: Entity,
}

/// Baked team materials, keyed by (model, team).
#[derive(Resource, Default)]
pub struct Looks(HashMap<(String, usize), Option<Handle<StandardMaterial>>>);

/// Holographic construction progress material extension (`construction.wesl`).
pub type BuildMaterial = ExtendedMaterial<StandardMaterial, BuildFx>;

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct BuildFx {
    /// x: build progress (0..1), y: elapsed time, z: base radius, w: height.
    #[uniform(100)]
    pub params: Vec4,
    /// Linear team colour.
    #[uniform(101)]
    pub team_color: Vec4,
}

impl MaterialExtension for BuildFx {
    fn fragment_shader() -> ShaderRef {
        "embedded://vp_viewer/construction.wesl".into()
    }
}

pub struct BuildPlugin;

impl Plugin for BuildPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "construction.wesl");
        app.add_plugins(MaterialPlugin::<BuildMaterial>::default());
    }
}

/// Attached to a model root while `Entity::under_construction` is true.
#[derive(Component)]
pub struct UnderConstruction {
    pub progress: f32,
    pub base_r: f32,
    pub height: f32,
    pub material: Option<Handle<BuildMaterial>>,
}

/// Marker on descendant meshes currently wearing a `BuildMaterial`.
#[derive(Component)]
pub struct HologramMesh;

fn model_root(
    mut e: Entity,
    parents: &Query<&ChildOf>,
    looks: &Query<&ModelLook>,
) -> Option<Entity> {
    loop {
        if looks.contains(e) {
            return Some(e);
        }
        e = parents.get(e).ok()?.parent();
    }
}

fn build_material_for(
    base: StandardMaterial,
    team: usize,
    uc: &UnderConstruction,
    build_mats: &mut Assets<BuildMaterial>,
) -> Handle<BuildMaterial> {
    let mut b = base;
    b.alpha_mode = AlphaMode::Blend;
    // Front-face culling prevents interior faces from sorting over the outer
    // hull while the material is translucent.
    b.double_sided = false;
    b.cull_mode = Some(bevy::render::render_resource::Face::Back);
    let c = TEAM[team % 2].to_linear();
    build_mats.add(BuildMaterial {
        base: b,
        extension: BuildFx {
            params: Vec4::new(uc.progress, 0.0, uc.base_r, uc.height),
            team_color: Vec4::new(c.red, c.green, c.blue, 1.0),
        },
    })
}

/// Swap freshly spawned glTF materials for the baked team material (or the
/// holographic build-progress shader while under construction).
pub fn dress(
    mut commands: Commands,
    added: Query<Entity, Added<MeshMaterial3d<StandardMaterial>>>,
    parents: Query<&ChildOf>,
    roots: Query<&ModelLook>,
    mut under_q: Query<&mut UnderConstruction>,
    mut cache: ResMut<Looks>,
    mut images: ResMut<Assets<Image>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut build_mats: ResMut<Assets<BuildMaterial>>,
) {
    for e in &added {
        let Some(root) = model_root(e, &parents, &roots) else {
            continue;
        };
        let look = roots.get(root).expect("model root");
        let handle = cache
            .0
            .entry((look.model.clone(), look.team))
            .or_insert_with(|| bake(&look.model, look.team, &mut images).map(|m| mats.add(m)))
            .clone();
        if let Ok(mut uc) = under_q.get_mut(root) {
            let bm = match &uc.material {
                Some(h) => h.clone(),
                None => {
                    let base = handle
                        .as_ref()
                        .and_then(|h| mats.get(h).cloned())
                        .unwrap_or_default();
                    let h = build_material_for(base, look.team, &uc, &mut build_mats);
                    uc.material = Some(h.clone());
                    h
                }
            };
            commands
                .entity(e)
                .remove::<MeshMaterial3d<StandardMaterial>>()
                .insert((MeshMaterial3d(bm), HologramMesh));
        } else if let Some(h) = handle {
            commands.entity(e).insert(MeshMaterial3d(h));
        }
    }
}

/// Keep holographic construction shader uniforms synced with build progress,
/// and restore opaque team materials once construction completes.
pub fn update_construction(
    mut commands: Commands,
    time: Res<Time>,
    roots: Query<(&ModelLook, Option<&UnderConstruction>)>,
    holos: Query<Entity, With<HologramMesh>>,
    parents: Query<&ChildOf>,
    cache: Res<Looks>,
    mut build_mats: ResMut<Assets<BuildMaterial>>,
) {
    let elapsed = time.elapsed_secs();
    for (_, uc) in &roots {
        if let Some(uc) = uc
            && let Some(h) = &uc.material
            && let Some(mut m) = build_mats.get_mut(h)
        {
            m.extension.params = Vec4::new(uc.progress, elapsed, uc.base_r, uc.height);
        }
    }
    // Any hologram mesh whose model root finished construction swaps back to
    // its baked opaque PBR material.
    for e in &holos {
        let mut cur = e;
        let root = loop {
            if roots.contains(cur) {
                break Some(cur);
            }
            match parents.get(cur) {
                Ok(p) => cur = p.parent(),
                Err(_) => break None,
            }
        };
        let Some(root) = root else {
            continue;
        };
        let Ok((look, uc)) = roots.get(root) else {
            continue;
        };
        if uc.is_none() {
            commands
                .entity(e)
                .remove::<(MeshMaterial3d<BuildMaterial>, HologramMesh)>();
            if let Some(Some(h)) = cache.0.get(&(look.model.clone(), look.team)) {
                commands.entity(e).insert(MeshMaterial3d(h.clone()));
            }
        }
    }
}

/// Give each spawned animation player its model's clip graph.
pub fn rig(
    mut commands: Commands,
    added: Query<Entity, Added<AnimationPlayer>>,
    parents: Query<&ChildOf>,
    roots: Query<&ModelLook>,
) {
    for player in &added {
        let Some(root) = model_root(player, &parents, &roots) else {
            continue;
        };
        let Some(clips) = &roots.get(root).expect("model root").clips else {
            continue;
        };
        commands
            .entity(player)
            .insert(AnimationGraphHandle(clips.graph.clone()));
        commands.entity(root).insert(Rig { player });
    }
}

/// Clip speed: the replay's speed, or 0 while paused.
#[derive(Resource, Default)]
pub struct AnimationRate(pub f32);
