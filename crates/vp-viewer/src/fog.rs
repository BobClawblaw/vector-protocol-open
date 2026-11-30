//! Fog of war: show the match as one seat sees it. V cycles everything ->
//! cyan's view -> amber's view (`--fog 0|1` starts in one). In a seat's view,
//! enemies outside its sight are hidden, by the same rule that decides what
//! its observation lists (`vp_protocol::visible_enemies`), and their shots and
//! health bars with them; ground outside the sight of everything it owns is
//! darkened by a flat height-conforming veil over the battlefield.

use crate::planet::{HALF_X, HALF_Z, SKIRT};
use crate::{Playback, Tracking, place};
use bevy::asset::RenderAssetUsages;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use std::collections::HashSet;
use vp_sim::PlayerId;

const CELLS_X: usize = 96;
const CELLS_Z: usize = 64;
const DARK: f32 = 0.78;

#[derive(Resource, Default)]
pub struct Fog {
    /// Whose view is shown; `None` shows everything.
    pub seat: Option<usize>,
    /// Enemy entities that seat cannot see this tick.
    pub hidden: HashSet<u32>,
    /// The tick and seat `hidden` was worked out for.
    seen_at: Option<(u32, Option<usize>)>,
    /// The tick and seat the ground was last shaded for.
    shaded_at: Option<(u32, Option<usize>)>,
}

impl Fog {
    pub fn new(seat: Option<usize>) -> Fog {
        Fog { seat, ..default() }
    }

    pub fn label(&self) -> &'static str {
        match self.seat {
            None => "",
            Some(0) => "   [fog: cyan's view]",
            Some(_) => "   [fog: amber's view]",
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
            pos.push([x, crate::terrain::relief(p) + 2.2, z]);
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
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.0f32; 4]; pts.len()]);
    mesh.insert_indices(Indices::U32(indices));
    commands.spawn((
        FogShell,
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(material),
        Transform::IDENTITY,
        Visibility::Hidden,
        NotShadowCaster,
        NotShadowReceiver,
    ));
    commands.insert_resource(ShellPoints(pts));
}

/// V cycles the view.
pub fn keys(keys: Res<ButtonInput<KeyCode>>, mut fog: ResMut<Fog>) {
    if keys.just_pressed(KeyCode::KeyV) {
        fog.seat = match fog.seat {
            None => Some(0),
            Some(0) => Some(1),
            _ => None,
        };
    }
}

/// Work out what the viewing seat sees, hide the rest, and shade the ground.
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
    let key = (world.tick, fog.seat);
    if fog.seen_at == Some(key) {
        return;
    }
    fog.seen_at = Some(key);
    fog.hidden.clear();
    if let Some(seat) = fog.seat {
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
        .is_none_or(|(tick, seat)| seat != fog.seat || world.tick.abs_diff(tick) >= 10);
    if !stale {
        return;
    }
    fog.shaded_at = Some(key);
    let Some(seat) = fog.seat else {
        for (_, mut v) in &mut shells {
            *v = Visibility::Hidden;
        }
        return;
    };
    let frac = pb.acc.clamp(0.0, 1.0);
    let mut eyes: Vec<(Vec2, f32)> = world
        .entities
        .iter()
        .filter(|e| e.owner.0 as usize == seat)
        .filter_map(|e| {
            let p = place(tracking.0.get(&e.id)?, frac);
            let sight = world.roster.units[e.def].sight.to_f64() as f32;
            Some((Vec2::new(p.x, p.z), sight))
        })
        .collect();
    for u in &world.uplinks {
        if u.owner.is_some_and(|o| o.0 as usize == seat) {
            let p = crate::to_bevy(u.pos);
            eyes.push((Vec2::new(p.x, p.z), vp_sim::UPLINK_SIGHT as f32));
        }
    }
    let Some(points) = points else {
        return;
    };
    for (handle, mut v) in &mut shells {
        *v = Visibility::Inherited;
        let Some(mut mesh) = meshes.get_mut(handle) else {
            continue;
        };
        let colors: Vec<[f32; 4]> = points
            .0
            .iter()
            .map(|&pt| {
                let mut edge = f32::INFINITY;
                for &(c, r) in &eyes {
                    let f = (pt.distance(c) - r) / r.max(1.0);
                    if f < edge {
                        edge = f;
                    }
                }
                let k = ((edge + 0.14) / 0.24).clamp(0.0, 1.0);
                let a = DARK * k * k * (3.0 - 2.0 * k);
                [0.0, 0.0, 0.02, a]
            })
            .collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    }
}
