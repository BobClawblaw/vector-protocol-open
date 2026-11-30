//! Click a unit or building to see what it is and how it stands: its name and
//! the spec's description, owner, health, order, target, production queue,
//! weapons and economy, live as the replay plays. The selection is ringed on
//! the planet with lines to what it is attacking or building and its route.
//! Left click selects (the nearest thing under the cursor, by its body
//! sphere), a click on open ground or Escape clears.

use crate::{Playback, TEAM, Tracking, place};
use bevy::prelude::*;
use std::collections::HashMap;
use vp_protocol::to_lat_lon;
use vp_sim::PlayerId;
use vp_sim::sim::{Entity as SimEntity, Order};

#[derive(Resource, Default)]
pub struct Selected(pub Option<u32>);

/// The specs' descriptions, which the simulation roster does not carry.
#[derive(Resource, Default)]
pub struct Descriptions(HashMap<String, String>);

impl Descriptions {
    pub fn load(roster_json: &str) -> Descriptions {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(roster_json) else {
            return Descriptions::default();
        };
        Descriptions(
            v["units"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|u| {
                    let d = u["description"].as_str()?.trim();
                    let id = u["id"].as_str()?;
                    // some specs carry a template's placeholder text
                    (!d.is_empty() && !d.contains("seeing this"))
                        .then(|| (id.to_string(), d.to_string()))
                })
                .collect(),
        )
    }
}

#[derive(Component)]
pub struct InspectPanel;
#[derive(Component)]
pub struct InspectText;

pub fn spawn_panel(commands: &mut Commands) {
    commands.spawn((
        InspectPanel,
        Node {
            position_type: PositionType::Absolute,
            bottom: px(46),
            right: px(12),
            width: px(540),
            padding: UiRect::all(px(10)),
            border: UiRect::left(px(3)),
            display: Display::None,
            ..default()
        },
        BackgroundColor(Color::srgba(0.01, 0.02, 0.04, 0.8)),
        BorderColor::all(Color::WHITE),
        children![(
            InspectText,
            crate::text("", 15.0, Color::srgb(0.88, 0.92, 1.0))
        )],
    ));
}

/// Select what is under the cursor on a left click.
pub fn pick(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    cams: Query<(&Camera, &GlobalTransform), With<crate::MainCamera>>,
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    fog: Res<crate::fog::Fog>,
    mut selected: ResMut<Selected>,
) {
    if keys.just_pressed(KeyCode::Escape) {
        selected.0 = None;
    }
    if !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    let (Ok(window), Ok((cam, cam_t))) = (windows.single(), cams.single()) else {
        return;
    };
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    // clicks on the inspector itself keep the selection
    if selected.0.is_some()
        && cursor.x > window.width() - 560.0
        && cursor.y > window.height() * 0.45
    {
        return;
    }
    let Ok(ray) = cam.viewport_to_world(cam_t, cursor) else {
        return;
    };
    let (o, dir) = (ray.origin, *ray.direction);
    // Where the ray meets the flat y=0 ground plane
    let ground = if dir.y.abs() > 1e-5 {
        let t = -o.y / dir.y;
        if t > 0.0 { t } else { f32::MAX }
    } else {
        f32::MAX
    };
    let frac = pb.acc.clamp(0.0, 1.0);
    let mut best: Option<(f32, u32)> = None;
    for (&id, t) in tracking.0.iter().filter(|(id, _)| !fog.hidden.contains(id)) {
        let p = place(t, frac);
        let centre = p + Vec3::Y * t.size * 0.4;
        // a little slack so small units are not a pixel hunt
        let r = (t.size * 0.65).max(2.5);
        let v = centre - o;
        let along = v.dot(dir);
        if along <= 0.0 || along > ground + r {
            continue;
        }
        if v.length_squared() - along * along <= r * r && best.is_none_or(|(d, _)| along < d) {
            best = Some((along, id));
        }
    }
    selected.0 = best.map(|(_, id)| id);
}

fn fx(f: vp_sim::fixed::Fixed) -> f64 {
    f.to_f64()
}

fn clock(ticks: u32) -> String {
    let s = ticks / vp_sim::TICKS_PER_SECOND;
    format!("{}:{:02}", s / 60, s % 60)
}

fn where_is(owner: PlayerId, p: vp_sim::vec3::V3) -> String {
    let (lat, lon) = to_lat_lon(owner, p);
    format!("({lat:.1}, {lon:.1})")
}

fn describe(pb: &Playback, desc: &Descriptions, e: &SimEntity) -> String {
    let world = &pb.replayer.world;
    let def = &world.roster.units[e.def];
    let by_id = |id: u32| world.entities.iter().find(|x| x.id == id);
    let name_of = |id: u32| match by_id(id) {
        Some(x) => format!("#{id} {}", world.roster.units[x.def].name),
        None => format!("#{id}"),
    };
    let owner = e.owner;
    let seat = pb
        .log
        .header
        .seats
        .get(owner.0 as usize)
        .map(crate::seat_label)
        .unwrap_or_default();
    let mut out = format!("{}  (tier {})\n", def.name, def.tier.max(1));
    out += &format!(
        "{} #{}  |  {} seat {}{}\n",
        def.id,
        e.id,
        ["cyan", "amber"][owner.0 as usize % 2],
        owner.0,
        if seat.is_empty() {
            String::new()
        } else {
            format!(" ({seat})")
        },
    );
    if let Some(d) = desc.0.get(&def.id) {
        out += &format!("{}\n", crate::wrap(d, 62));
    }
    out += "\n";

    let hp = fx(e.hp);
    let max = fx(e.max_hp).max(1e-9);
    let filled = ((hp / max) * 20.0).round() as usize;
    out += &format!(
        "HP {:.0} / {:.0}  {}{}  {:.0}%\n",
        hp,
        max,
        "#".repeat(filled.min(20)),
        "-".repeat(20 - filled.min(20)),
        100.0 * hp / max
    );
    if e.under_construction {
        out += &format!("Under construction: {:.0}%\n", 100.0 * fx(e.build_progress));
    }
    out += &format!(
        "Armour {}  |  cost {:.0} metal  |  sight {:.0}",
        def.armor_type,
        fx(def.cost),
        fx(def.sight)
    );
    if !def.is_structure {
        out += &format!("  |  speed {:.1}", fx(def.speed));
    }
    out += "\n";
    out += &format!(
        "At {} in its seat's frame  |  age {}\n",
        where_is(owner, e.pos),
        clock(e.age)
    );

    out += &match &e.order {
        Order::Idle => "Order: idle".to_string(),
        Order::MoveTo(p) => format!("Order: move to {}", where_is(owner, *p)),
        Order::AttackMove(p) => format!("Order: attack-move to {}", where_is(owner, *p)),
        Order::Attack(id) => format!("Order: attack {}", name_of(*id)),
        Order::Build(id) => {
            let progress = by_id(*id)
                .map(|x| format!(" ({:.0}%)", 100.0 * fx(x.build_progress)))
                .unwrap_or_default();
            format!("Order: build {}{progress}", name_of(*id))
        }
        Order::Repair(id) => format!("Order: repair {}", name_of(*id)),
        Order::Reclaim(wid) => format!("Order: reclaim wreck #{wid}"),
        Order::Guard(id) => format!("Order: guard {}", name_of(*id)),
        Order::Patrol(_, p) => format!("Order: patrol {}", where_is(owner, *p)),
        Order::AirliftLoad(id, _) => format!("Order: airlift pickup {}", name_of(*id)),
        Order::AirliftDrop(p) => format!("Order: airlift drop {}", where_is(owner, *p)),
    };
    if !e.path.is_empty() {
        out += &format!("  |  {} waypoints", e.path.len());
    }
    out += "\n";
    if let Some(t) = e.target {
        let dist = by_id(t)
            .map(|x| {
                format!(
                    ", {:.0} away",
                    (crate::to_bevy(x.pos) - crate::to_bevy(e.pos)).length()
                )
            })
            .unwrap_or_default();
        out += &format!("Target: {}{dist}\n", name_of(t));
    }

    if !def.weapons.is_empty() {
        out += "\nWeapons\n";
        for w in &def.weapons {
            let dmg: f64 = w.ammo.first().map(|a| fx(a.damage)).unwrap_or(0.0);
            let splash = w.ammo.first().map(|a| fx(a.splash_radius)).unwrap_or(0.0);
            let rate = fx(w.shots_per_second);
            let mut hits = Vec::new();
            use vp_sim::roster::layer;
            for (bit, name) in [
                (layer::LAND, "land"),
                (layer::SURFACE, "surface"),
                (layer::UNDERWATER, "sub"),
                (layer::SEAFLOOR, "seafloor"),
                (layer::AIR, "air"),
                (layer::ORBITAL, "orbit"),
            ] {
                if w.layers & bit != 0 {
                    hits.push(name);
                }
            }
            out += &format!(
                "  {dmg:.0} dmg x {rate:.2}/s = {:.0} dps  |  range {:.0}{}  |  hits {}\n",
                dmg * rate,
                fx(w.range),
                if splash > 0.0 {
                    format!("  |  splash {splash:.0}")
                } else {
                    String::new()
                },
                hits.join("/")
            );
        }
        if e.cooldown > vp_sim::fixed::Fixed::ZERO {
            out += &format!(
                "  reloading: {:.1} s\n",
                fx(e.cooldown) / vp_sim::TICKS_PER_SECOND as f64
            );
        }
    }

    if !e.queue.is_empty() {
        out += "\nProduction\n";
        for (i, q) in e.queue.iter().take(6).enumerate() {
            let n = &world.roster.units[q.def].name;
            if i == 0 {
                out += &format!("  {n}  {:.0}%\n", 100.0 * fx(q.progress));
            } else {
                out += &format!("  {n}\n");
            }
        }
        if e.queue.len() > 6 {
            out += &format!("  ... {} more\n", e.queue.len() - 6);
        }
    }
    if let Some(r) = e.rally {
        out += &format!("Rally: {}\n", where_is(owner, r));
    }

    let mut eco = Vec::new();
    if def.metal_rate > vp_sim::fixed::Fixed::ZERO {
        eco.push(format!("+{:.1} metal/s", fx(def.metal_rate)));
    }
    if def.energy_rate > vp_sim::fixed::Fixed::ZERO {
        eco.push(format!("+{:.0} energy/s", fx(def.energy_rate)));
    }
    if def.energy_use > vp_sim::fixed::Fixed::ZERO {
        eco.push(format!("uses {:.0} energy/s", fx(def.energy_use)));
    }
    if def.build_power > vp_sim::fixed::Fixed::ZERO {
        eco.push(format!(
            "build power {:.0}{}",
            fx(def.build_power),
            if def.is_factory {
                String::new()
            } else {
                format!(", arm {:.0}", fx(def.build_range))
            }
        ));
    }
    if !eco.is_empty() {
        out += &format!("\n{}\n", eco.join("  |  "));
    }
    out.trim_end().to_string()
}

/// Keep the panel's text current and draw the selection on the planet.
#[allow(clippy::too_many_arguments)]
pub fn show(
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    selected: Res<Selected>,
    desc: Res<Descriptions>,
    mut panel: Query<(&mut Node, &mut BorderColor), With<InspectPanel>>,
    mut text: Query<&mut Text, With<InspectText>>,
    time: Res<Time>,
    mut gizmos: Gizmos,
    mut last: Local<Option<(u32, String)>>,
) {
    let (Ok((mut node, mut border)), Ok(mut text)) = (panel.single_mut(), text.single_mut()) else {
        return;
    };
    let Some(id) = selected.0 else {
        if node.display != Display::None {
            node.display = Display::None;
        }
        *last = None;
        return;
    };
    node.display = Display::Flex;
    let world = &pb.replayer.world;
    let Some(e) = world.entities.iter().find(|x| x.id == id) else {
        // keep the last reading, marked as destroyed
        if let Some((lid, s)) = &*last
            && *lid == id
            && !s.starts_with("DESTROYED")
        {
            let s = format!("DESTROYED\n{s}");
            text.0 = s.clone();
            *last = Some((id, s));
        }
        return;
    };
    *border = BorderColor::all(TEAM[e.owner.0 as usize % 2]);
    let s = describe(&pb, &desc, e);
    if text.0 != s {
        text.0 = s.clone();
    }
    *last = Some((id, s));

    // The selection ring, and lines to its target and along its route.
    let frac = pb.acc.clamp(0.0, 1.0);
    let Some(t) = tracking.0.get(&id) else { return };
    let p = place(t, frac);
    let up = Vec3::Y;
    let pulse = 0.75 + 0.25 * (time.elapsed_secs() * 5.0).sin();
    let iso = Isometry3d::new(p + up * 0.4, Quat::from_rotation_arc(Vec3::Z, up));
    gizmos
        .circle(iso, t.size * 0.75 + 2.0, Color::srgba(1.0, 1.0, 1.0, pulse))
        .resolution(48);
    let target = match e.order {
        Order::Attack(x) | Order::Build(x) => Some(x),
        _ => e.target,
    };
    if let Some(tt) = target.and_then(|x| tracking.0.get(&x)) {
        let q = place(tt, frac);
        let col = if matches!(e.order, Order::Build(_)) {
            Color::srgba(0.5, 1.0, 0.6, 0.8)
        } else {
            Color::srgba(1.0, 0.35, 0.3, 0.8)
        };
        gizmos.line(p + up * t.size * 0.5, q + up * tt.size * 0.5, col);
        let qi = Isometry3d::new(q + up * 0.4, Quat::from_rotation_arc(Vec3::Z, up));
        gizmos.circle(qi, tt.size * 0.75 + 2.0, col).resolution(40);
    }
    let goal = match e.order {
        Order::MoveTo(g) | Order::AttackMove(g) => Some(g),
        _ => None,
    };
    if let Some(g) = goal {
        let mut prev = p;
        for w in e.path.iter().chain(std::iter::once(&g)) {
            let w = crate::on_surface(crate::to_bevy(*w), 0.8);
            gizmos.line(prev, w, Color::srgba(0.9, 0.95, 1.0, 0.5));
            prev = w;
        }
    }
}
