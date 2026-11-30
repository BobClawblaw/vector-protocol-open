//! Live 2D C&C-style tactical minimap docked bottom-center between the two LLM
//! console terminals. Displays baked terrain (land, rock mesas, water/lava),
//! all 5 Uplink control nodes, every live Cyan & Amber unit/structure dot
//! (Commanders marked with bright cross pips), active battle pings, and a live
//! white camera viewport rectangle so viewers always know exactly where on the
//! flat battlefield the camera is looking.

use crate::fog::Fog;
use crate::planet::{HALF_X, HALF_Z, body_offset, entity_bevy_pos, to_bevy};
use crate::{CameraRig, Playback, Tracking, place};
use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use vp_sim::map::Terrain;
use vp_sim::sim::BodyKind;

const MAP_W: usize = 228;
const MAP_H: usize = 150;
const SYS_HALF_X: f32 = 2600.0;
const SYS_HALF_Z: f32 = 1800.0;

#[derive(Resource)]
struct MinimapState {
    handle: Handle<Image>,
    base_rgba: Vec<u8>,
    frame: Vec<u8>,
    acc: f32,
}

fn world_to_px(x: f32, z: f32, sys: bool) -> (i32, i32) {
    let (hx, hz) = if sys {
        (SYS_HALF_X, SYS_HALF_Z)
    } else {
        (HALF_X, HALF_Z)
    };
    let u = ((x + hx) / (2.0 * hx)).clamp(0.0, 0.9999);
    let v = ((z + hz) / (2.0 * hz)).clamp(0.0, 0.9999);
    ((u * MAP_W as f32) as i32, (v * MAP_H as f32) as i32)
}

fn set_px(buf: &mut [u8], x: i32, y: i32, c: [u8; 4]) {
    if x < 0 || y < 0 || x >= MAP_W as i32 || y >= MAP_H as i32 {
        return;
    }
    let idx = (y as usize * MAP_W + x as usize) * 4;
    let a = c[3] as u32;
    if a == 255 {
        buf[idx..idx + 4].copy_from_slice(&c);
    } else if a > 0 {
        let inv = 255 - a;
        for ch in 0..3 {
            buf[idx + ch] = ((buf[idx + ch] as u32 * inv + c[ch] as u32 * a) / 255) as u8;
        }
        buf[idx + 3] = 255;
    }
}

fn fill_rect(buf: &mut [u8], cx: i32, cy: i32, r: i32, c: [u8; 4]) {
    for dy in -r..=r {
        for dx in -r..=r {
            set_px(buf, cx + dx, cy + dy, c);
        }
    }
}

fn draw_ring(buf: &mut [u8], cx: i32, cy: i32, r: i32, c: [u8; 4]) {
    let r2_hi = (r * r + r) as i32;
    let r2_lo = ((r - 1).max(0) * (r - 1).max(0)) as i32;
    for dy in -r..=r {
        for dx in -r..=r {
            let d2 = dx * dx + dy * dy;
            if d2 <= r2_hi && d2 >= r2_lo {
                set_px(buf, cx + dx, cy + dy, c);
            }
        }
    }
}

fn draw_rect_outline(buf: &mut [u8], x0: i32, y0: i32, x1: i32, y1: i32, c: [u8; 4]) {
    let (xa, xb) = (x0.min(x1), x0.max(x1));
    let (ya, yb) = (y0.min(y1), y0.max(y1));
    for x in xa..=xb {
        set_px(buf, x, ya, c);
        set_px(buf, x, yb, c);
    }
    for y in ya..=yb {
        set_px(buf, xa, y, c);
        set_px(buf, xb, y, c);
    }
}

fn bake_base(pb: &Playback, planet_name: &str) -> Vec<u8> {
    let world = &pb.replayer.world;
    if world.system_mode {
        let mut rgba = vec![0u8; MAP_W * MAP_H * 4];
        for px in rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[8, 12, 20, 240]);
        }
        for b in &world.bodies {
            let off = body_offset(b.id, true);
            if b.kind == BodyKind::GasGiant {
                let (cx, cy) = world_to_px(off.x, off.z, true);
                for dy in -18..=18 {
                    for dx in -18..=18 {
                        if dx * dx + dy * dy <= 18 * 18 {
                            set_px(&mut rgba, cx + dx, cy + dy, [28, 78, 92, 255]);
                        }
                    }
                }
                draw_ring(&mut rgba, cx, cy, 24, [180, 140, 65, 200]);
            } else {
                let (x0, y0) = world_to_px(off.x - HALF_X, off.z - HALF_Z, true);
                let (x1, y1) = world_to_px(off.x + HALF_X, off.z + HALF_Z, true);
                let fill = match b.kind {
                    BodyKind::Habitable if b.id == 0 => [34, 54, 42, 255],
                    BodyKind::Habitable => [68, 52, 36, 255],
                    _ => [48, 52, 62, 255],
                };
                for y in y0.min(y1)..=y0.max(y1) {
                    for x in x0.min(x1)..=x0.max(x1) {
                        set_px(&mut rgba, x, y, fill);
                    }
                }
                draw_rect_outline(&mut rgba, x0, y0, x1, y1, [120, 150, 180, 150]);
            }
        }
        return rgba;
    }
    let map = &world.map;
    let is_lava = planet_name == "lava";
    let is_desert = planet_name == "desert";
    let is_ice = planet_name == "ice_boss";
    let is_moon = planet_name == "moon";

    let land_col: [u8; 3] = if is_lava {
        [44, 24, 20]
    } else if is_desert {
        [68, 56, 40]
    } else if is_ice {
        [54, 68, 82]
    } else if is_moon {
        [52, 54, 58]
    } else {
        [34, 54, 42]
    };
    let rock_col: [u8; 3] = if is_lava {
        [24, 14, 14]
    } else {
        [26, 28, 32]
    };
    let water_col: [u8; 3] = if is_lava {
        [195, 72, 16]
    } else {
        [22, 62, 102]
    };

    let mut rgba = vec![0u8; MAP_W * MAP_H * 4];
    for py in 0..MAP_H {
        let z = ((py as f32 + 0.5) / MAP_H as f32 * 2.0 - 1.0) * HALF_Z;
        for px in 0..MAP_W {
            let x = ((px as f32 + 0.5) / MAP_W as f32 * 2.0 - 1.0) * HALF_X;
            let p = crate::planet::from_bevy(Vec3::new(x, 0.0, z));
            let base = match map.terrain(p) {
                Terrain::Ground => land_col,
                Terrain::Cliff => rock_col,
                Terrain::Water => water_col,
            };
            // Subtle tactical grid lines every 200 world units
            let gx = ((x + HALF_X) % 200.0).abs() < 4.0;
            let gz = ((z + HALF_Z) % 200.0).abs() < 4.0;
            let boost: i16 = if gx || gz { 10 } else { 0 };
            let idx = (py * MAP_W + px) * 4;
            rgba[idx] = (base[0] as i16 + boost).clamp(0, 255) as u8;
            rgba[idx + 1] = (base[1] as i16 + boost).clamp(0, 255) as u8;
            rgba[idx + 2] = (base[2] as i16 + boost).clamp(0, 255) as u8;
            rgba[idx + 3] = 240;
        }
    }
    // Faint metal spot ticks
    for s in &map.metal_spots {
        let b = to_bevy(s.pos);
        let (mx, my) = world_to_px(b.x, b.z, false);
        set_px(&mut rgba, mx, my, [120, 175, 145, 160]);
    }
    // Center meridian divider (subtle)
    for py in 0..MAP_H {
        if py % 4 < 2 {
            set_px(&mut rgba, (MAP_W / 2) as i32, py as i32, [180, 200, 220, 45]);
        }
    }
    rgba
}

fn setup(
    mut commands: Commands,
    pb: Res<Playback>,
    choice: Res<crate::PlanetChoice>,
    mut images: ResMut<Assets<Image>>,
) {
    let base_rgba = bake_base(&pb, &choice.name);
    let img = Image::new(
        Extent3d {
            width: MAP_W as u32,
            height: MAP_H as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        base_rgba.clone(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    let handle = images.add(img);
    commands.insert_resource(MinimapState {
        handle: handle.clone(),
        frame: base_rgba.clone(),
        base_rgba,
        acc: 1.0,
    });

    // Dock bottom-center cleanly between the two LLM console windows
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(26.0),
                left: Val::Percent(50.0),
                margin: UiRect::left(Val::Px(-(MAP_W as f32 * 0.5 + 3.0))),
                padding: UiRect::all(Val::Px(3.0)),
                border: UiRect::all(Val::Px(1.5)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.01, 0.02, 0.04, 0.88)),
            BorderColor::all(Color::srgba(0.42, 0.56, 0.72, 0.75)),
            ZIndex(22),
        ))
        .with_children(|p| {
            p.spawn((
                ImageNode::new(handle),
                Node {
                    width: Val::Px(MAP_W as f32),
                    height: Val::Px(MAP_H as f32),
                    ..default()
                },
            ));
        });
}

#[allow(clippy::too_many_arguments)]
fn update(
    time: Res<Time>,
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    rig: Res<CameraRig>,
    fog: Res<Fog>,
    dir_state: Res<crate::director::DirectorState>,
    mut state: ResMut<MinimapState>,
    mut images: ResMut<Assets<Image>>,
) {
    state.acc += time.delta_secs();
    if state.acc < 0.06 {
        return;
    }
    state.acc = 0.0;

    let s = &mut *state;
    s.frame.copy_from_slice(&s.base_rgba);
    let buf = &mut s.frame;
    let world = &pb.replayer.world;
    let sys = world.system_mode;
    let frac = pb.acc.clamp(0.0, 1.0);

    // 1. Uplinks (ring + center dot in owner color)
    for u in &world.uplinks {
        let b = entity_bevy_pos(u.body, u.pos, sys);
        let (ux, uy) = world_to_px(b.x, b.z, sys);
        let col = match u.owner {
            Some(o) if o.0 == 0 => [70, 230, 255, 255],
            Some(_) => [255, 175, 55, 255],
            None => [220, 230, 240, 230],
        };
        draw_ring(buf, ux, uy, if sys { 4 } else { 6 }, col);
        fill_rect(buf, ux, uy, 1, col);
    }

    // 2. Structures first, then mobile units, then Commanders on top
    let team_struct: [[u8; 4]; 2] = [[35, 165, 215, 235], [225, 130, 35, 235]];
    let team_unit: [[u8; 4]; 2] = [[110, 245, 255, 255], [255, 200, 75, 255]];

    let mut commanders = Vec::new();
    for e in &world.entities {
        if fog.hidden.contains(&e.id) {
            continue;
        }
        let Some(t) = tracking.0.get(&e.id) else {
            continue;
        };
        let p = place(t, frac);
        let (px, py) = world_to_px(p.x, p.z, sys);
        let def = &world.roster.units[e.def];
        let o = e.owner.0 as usize % 2;
        if def.is_commander {
            commanders.push((px, py, o));
        } else if def.is_structure {
            let r = if def.is_factory && !sys { 2 } else { 1 };
            fill_rect(buf, px, py, r, team_struct[o]);
        } else {
            fill_rect(buf, px, py, 1, team_unit[o]);
        }
    }

    // 3. Recent combat heat pings (glowing red-orange flashes)
    for &(hp, hw, age) in dir_state.heat_entries() {
        if age < 2.2 && hw >= 2.2 {
            let (hx, hy) = world_to_px(hp.x, hp.z, sys);
            let a = ((1.0 - age / 2.2) * 210.0) as u8;
            draw_ring(buf, hx, hy, 4, [255, 85, 55, a]);
        }
    }

    // 4. Exclusive Faction Commander Emblems on Minimap:
    //    Cyan = ringed Aegis diamond cross; Amber = ringed Solaris predator star
    for (cx, cy, o) in commanders {
        if o == 0 {
            let col = [140, 255, 255, 255];
            draw_ring(buf, cx, cy, 5, col);
            for d in -4..=4 {
                set_px(buf, cx + d, cy, col);
                set_px(buf, cx, cy + d, col);
            }
            fill_rect(buf, cx, cy, 1, [255, 255, 255, 255]);
        } else {
            let col = [255, 210, 75, 255];
            draw_ring(buf, cx, cy, 5, col);
            for d in -4..=4 {
                set_px(buf, cx + d, cy + d, col);
                set_px(buf, cx + d, cy - d, col);
            }
            for d in -3..=3 {
                set_px(buf, cx, cy + d, [255, 245, 190, 255]);
            }
            fill_rect(buf, cx, cy, 1, [255, 255, 255, 255]);
        }
    }

    // 5. Live camera viewport rectangles: crisp white = Cam 1, cyan = Cam 2 (PiP)!
    let half_v = rig.distance * 0.44;
    let half_h = half_v * 1.78;
    let (x0, y0) = world_to_px(rig.focus.x - half_h, rig.focus.z - half_v, sys);
    let (x1, y1) = world_to_px(rig.focus.x + half_h, rig.focus.z + half_v, sys);
    draw_rect_outline(buf, x0, y0, x1, y1, [255, 255, 255, 220]);
    if rig.director
        && let Some(sf) = &dir_state.second_front
    {
        let hv2 = sf.dist * 0.44;
        let hh2 = hv2 * 1.78;
        let (ax0, ay0) = world_to_px(sf.focus.x - hh2, sf.focus.z - hv2, sys);
        let (ax1, ay1) = world_to_px(sf.focus.x + hh2, sf.focus.z + hv2, sys);
        draw_rect_outline(buf, ax0, ay0, ax1, ay1, [60, 235, 255, 235]);
    }

    if let Some(mut img) = images.get_mut(&s.handle)
        && let Some(data) = img.data.as_mut()
        && data.len() == s.frame.len()
    {
        data.copy_from_slice(&s.frame);
    }
}

pub struct MinimapPlugin;

impl Plugin for MinimapPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup.after(crate::setup))
            .add_systems(Update, update.after(crate::camera_control));
    }
}
