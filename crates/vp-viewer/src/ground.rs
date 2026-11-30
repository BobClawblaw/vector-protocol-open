//! The ground material: the standard material over the baked biome maps,
//! extended with fine detail from the planet's main biome tile (`ground.wesl`).

use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;

pub type GroundMaterial = ExtendedMaterial<StandardMaterial, GroundDetail>;

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct GroundDetail {
    /// x: tile repeats across battlefield, y: micro-detail strength, z: fade distance, w: cloud time.
    #[uniform(100)]
    pub params: Vec4,
    #[texture(101)]
    #[sampler(102)]
    pub texture: Handle<Image>,
    /// rgb: stratified cliff rock albedo (linear), w: magma fissure glow strength (0 or 1).
    #[uniform(103)]
    pub rock_color: Vec4,
    /// rgb: high-altitude snow/caprock albedo (linear), w: snow line elevation (world Y).
    #[uniform(104)]
    pub snow_color: Vec4,
}

impl MaterialExtension for GroundDetail {
    fn fragment_shader() -> ShaderRef {
        "embedded://vp_viewer/ground.wesl".into()
    }
}

pub struct GroundPlugin;

impl Plugin for GroundPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "ground.wesl");
        app.add_plugins(MaterialPlugin::<GroundMaterial>::default());
    }
}
