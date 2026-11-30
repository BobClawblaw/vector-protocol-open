//! Atmospheric 3-state Fog of War:
//! - Default (`FogMode::Combined`): combines discovery & active vision from BOTH
//!   teams! Unexplored territory stays veiled under a deep indigo tactical shroud
//!   until either Cyan or Amber explores it; explored terrain outside live sight
//!   rests in a soft atmospheric twilight veil; areas inside active sight of any
//!   unit, structure, radar, or owned Uplink glow in full golden sunlight!
//! - `V` cycles: Combined (both teams) -> Cyan's view -> Amber's view -> Off.
//! - `--fog 0|1` starts directly in Cyan's or Amber's strict single-seat fog.

use crate::planet::{HALF_X, HALF_Z, SKIRT};
use crate::{Playback, Tracking, place};
use bevy::asset::RenderAssetUsages;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use std::collections::HashSet;
use vp_sim::PlayerId;

const CELLS_X: usize = 144;
const CELLS_Z: usize = 96;
/// Alpha of completely undiscovered territory.
const UNEXPLORED_ALPHA: f32 = 0.78;
/// Alpha of previously explored territory currently outside live vision.
const EXPLORED_ALPHA: f32 = 0.30;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FogMode {
    /// Combined discovery + live sight of both teams (spectator default).
    #[default]
    Combined,
    /// Strict single-seat fog of war (hides unseen enemy units).
    Seat(usize),
    /// Full battlefield illumination (no fog).
    Off,
}

#[derive(Resource, Default)]
pub struct Fog {
    pub mode: FogMode,
    /// Enemy entities hidden in single-seat view.
    pub hidden: HashSet<u32>,
    /// Persistent per-vertex exploration memory for Combined / Seat modes.
    discovered: Vec<bool>,
    /// Last tick we updated discovery so backward scrubbing resets cleanly.
    last_tick: u32,
    seen_at: Option<(u32, FogMode)>,
    shaded_at: Option<(u32, FogMode)>,
}

impl Fog {
    pub fn new(seat: Option<usize>) -> Fog {
        let mode = match seat {
            Some(s) => FogMode::Seat(s),
            None => FogMode::Combined,
        };
        Fog {
            mode,
            ..default()
        }
    }

    pub fn label(&self) -> &'static str {
        match self.mode {
            FogMode::Combined => "",
            FogMode::Seat(0) => "   [fog: cyan's view]",
            FogMode::Seat(_) => "   [fog: amber's view]",
            FogMode::Off => "   [fog: off]",
        }
    }
}

#[derive(Component)]
pub struct FogShell;

#[derive(Resource)]
pub struct ShellPoints(Vec<Vec2>);

pub fn spawn(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    mats: &mut Assets<StandardMaterial>,
) {
    let material = mats.add(StandardMaterial {
        base_color: Color::WHITE,
        unlit: true,
        alpha_mode: AlphaMode::Blend,
        cull_mode: None,
        ..default()
    });
    let hx = HALF_X + SKIRT;
    let hz = HALF_Z + SKIRT;
    let mut pts = Vec::with_capacity((CELLS_X + 1) * (CELLS_Z + 1));
    let mut pos = Vec::with_capacity((CELLS_X + 1) * (CELLS_Z + 1));
    let mut norm = Vec::with_capacity((CELLS_X + 1) * (CELLS_Z + 1));
    for j in 0..=CELLS_Z {
        let z = (j as f32 / CELLS_Z as f32 * 2.0 - 1.0) * hz;
        for i in 0..=CELLS_X {
            let x = (i as f32 / CELLS_X as f32 * 2.0 - 1.0) * hx;
            let p = Vec3::new(x, 0.0, z);
            pts.push(Vec2::new(x, z));
            pos.push([x, crate::terrain::surface_height(p) + 2.6, z]);
            norm.push([0.0, 1.0, 0.0]);
        }
    }
    let row = (CELLS_X + 1) as u32;
    let mut indices = Vec::with_capacity(CELLS_X * CELLS_Z * 6);
    for j in 0..CELLS_Z as u32 {
        for i in 0..CELLS_X as u32 {
            let a = j * row + i;
            indices.extend([a, a + 1, a + row, a + 1, a + row + 1, a + row]);
        }
    }
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, norm);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.015, 0.03, 0.075, UNEXPLORED_ALPHA]; pts.len()]);
    mesh.insert_indices(Indices::U32(indices));
    commands.spawn((
        FogShell,
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(material),
        Transform::IDENTITY,
        Visibility::Inherited,
        NotShadowCaster,
        NotShadowReceiver,
    ));
    commands.insert_resource(ShellPoints(pts));
}

/// V cycles the fog view: Combined -> Cyan -> Amber -> Off.
pub fn keys(keys: Res<ButtonInput<KeyCode>>, mut fog: ResMut<Fog>) {
    if keys.just_pressed(KeyCode::KeyV) {
        fog.mode = match fog.mode {
            FogMode::Combined => FogMode::Seat(0),
            FogMode::Seat(0) => FogMode::Seat(1),
            FogMode::Seat(_) => FogMode::Off,
            FogMode::Off => FogMode::Combined,
        };
        fog.discovered.clear();
        fog.shaded_at = None;
    }
}

/// Work out what the active fog mode reveals, hide unseen units (single-seat), and shade the ground.
#[allow(clippy::too_many_arguments)]
pub fn apply(
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    points: Option<Res<ShellPoints>>,
    mut fog: ResMut<Fog>,
    mut vis: Query<&mut Visibility, Without<FogShell>>,
    mut shells: Query<(&Mesh3d, &mut Visibility), With<FogShell>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let world = &pb.replayer.world;
    if world.tick < fog.last_tick {
        // Scrubbed backwards in replay: reset exploration memory cleanly.
        fog.discovered.clear();
    }
    fog.last_tick = world.tick;

    let key = (world.tick, fog.mode);
    if fog.seen_at == Some(key) {
        return;
    }
    fog.seen_at = Some(key);
    fog.hidden.clear();
    if let FogMode::Seat(seat) = fog.mode {
        let me = PlayerId(seat as u8);
        let seen: HashSet<u32> = vp_protocol::visible_enemies(world, me)
            .into_iter()
            .collect();
        fog.hidden = world
            .entities
            .iter()
            .filter(|e| e.owner != me && !seen.contains(&e.id))
            .map(|e| e.id)
            .collect();
    }
    for (id, t) in &tracking.0 {
        if let Ok(mut v) = vis.get_mut(t.entity) {
            let want = if fog.hidden.contains(id) {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            };
            if *v != want {
                *v = want;
            }
        }
    }

    let stale = fog
        .shaded_at
        .is_none_or(|(tick, mode)| mode != fog.mode || world.tick.abs_diff(tick) >= 6);
    if !stale {
        return;
    }
    fog.shaded_at = Some(key);
    if fog.mode == FogMode::Off {
        for (_, mut v) in &mut shells {
            *v = Visibility::Hidden;
        }
        return;
    }

    let Some(points) = points else {
        return;
    };
    if fog.discovered.len() != points.0.len() {
        fog.discovered = vec![false; points.0.len()];
    }

    let frac = pb.acc.clamp(0.0, 1.0);
    let seat_filter = match fog.mode {
        FogMode::Seat(s) => Some(s),
        _ => None,
    };
    let mut eyes: Vec<(Vec2, f32)> = world
        .entities
        .iter()
        .filter(|e| seat_filter.is_none_or(|s| e.owner.0 as usize == s))
        .filter_map(|e| {
            let p = place(tracking.0.get(&e.id)?, frac);
            let def = &world.roster.units[e.def];
            let sight = (def.sight.to_f64() as f32).max(def.radar_range.to_f64() as f32 * 0.55);
            Some((Vec2::new(p.x, p.z), sight))
        })
        .collect();
    for u in &world.uplinks {
        if let Some(o) = u.owner
            && seat_filter.is_none_or(|s| o.0 as usize == s)
        {
            let p = crate::to_bevy(u.pos);
            eyes.push((Vec2::new(p.x, p.z), vp_sim::UPLINK_SIGHT as f32));
        }
    }

    for (handle, mut v) in &mut shells {
        *v = Visibility::Inherited;
        let Some(mut mesh) = meshes.get_mut(handle) else {
            continue;
        };
        let colors: Vec<[f32; 4]> = points
            .0
            .iter()
            .enumerate()
            .map(|(idx, &pt)| {
                let mut edge = f32::INFINITY;
                for &(c, r) in &eyes {
                    let f = (pt.distance(c) - r) / r.max(1.0);
                    if f < edge {
                        edge = f;
                    }
                }
                if edge < 0.08 {
                    fog.discovered[idx] = true;
                }
                // Smooth cubic feathering at vision border
                let k = ((edge + 0.16) / 0.28).clamp(0.0, 1.0);
                let smooth = k * k * (3.0 - 2.0 * k);
                let max_alpha = if fog.discovered[idx] {
                    EXPLORED_ALPHA
                } else {
                    UNEXPLORED_ALPHA
                };
                let a = max_alpha * smooth;
                // Atmospheric deep twilight indigo mist with a subtle silver-blue frontier rim
                let rim = (1.0 - ((smooth - 0.42).abs() * 2.4)).clamp(0.0, 1.0);
                [
                    0.016 + rim * 0.052,
                    0.030 + rim * 0.092,
                    0.068 + rim * 0.140,
                    a,
                ]
            })
            .collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    }
}
