//! Weapon fire. Every shot the simulation reports (`World::shots`) becomes a
//! projectile that leaves the attacker's muzzle bone (the weapon spec's
//! `muzzle_bone`) and flies at the ammo's speed: ballistic shells arc,
//! seeking missiles home on the target trailing smoke, direct-fire bolts go
//! straight. Each one ends in an impact flash sized to the ammo's splash, and
//! the muzzle flashes as it fires.
//!
//! The look comes from the roster (`flight_type`, `projectile_speed`,
//! `splash_radius`, `damage`, `muzzle_bone`); the timing is the replay's, so
//! pausing freezes the shots in the air.

use bevy::prelude::*;
use std::collections::HashMap;
use vp_sim::Shot;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flight {
    Ballistic,
    Seeking,
    Direct,
}

#[derive(Clone, Debug)]
pub struct WeaponLook {
    flight: Flight,
    speed: f32,
    splash: f32,
    damage: f32,
    muzzle: Option<String>,
}

/// Each unit def's weapons, in the roster's order (the sim's weapon index).
#[derive(Resource, Default)]
pub struct Looks(HashMap<String, Vec<WeaponLook>>);

impl Looks {
    pub fn load(roster_json: &str) -> Looks {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(roster_json) else {
            return Looks::default();
        };
        let mut out = HashMap::new();
        for u in v["units"].as_array().into_iter().flatten() {
            let Some(id) = u["id"].as_str() else { continue };
            let weapons = u["weapons"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|w| {
                    let ammo = &w["ammo"][0];
                    let flight = match ammo["flight_type"].as_str().unwrap_or("") {
                        "Ballistic" => Flight::Ballistic,
                        "Direct" => Flight::Direct,
                        _ => Flight::Seeking,
                    };
                    let num = |x: &serde_json::Value| x.as_f64().unwrap_or(0.0) as f32;
                    WeaponLook {
                        flight,
                        speed: num(&w["projectile_speed"]).max(num(&ammo["max_velocity"])),
                        splash: num(&w["splash_radius"]),
                        damage: num(&w["damage"]),
                        muzzle: w["muzzle_bone"].as_str().map(str::to_string),
                    }
                })
                .collect();
            out.insert(id.to_string(), weapons);
        }
        Looks(out)
    }

    /// Flight type and splash radius of weapon `wi` on `def`, for sound effects.
    pub fn weapon_info(&self, def: &str, wi: usize) -> (Flight, f32, f32) {
        self.0
            .get(def)
            .and_then(|v| v.get(wi).or_else(|| v.first()))
            .map_or((Flight::Ballistic, 0.0, 20.0), |w| {
                (w.flight, w.splash, w.damage)
            })
    }
}

/// Shots stepped since the last frame, with where each end stood.
#[derive(Resource, Default)]
pub struct Fired(pub Vec<Fire>);

pub struct Fire {
    pub shot: Shot,
    pub def: String,
    pub team: usize,
    /// The attacker's model root, if it has one, and its centre.
    pub root: Option<Entity>,
    pub from: Vec3,
    pub size: f32,
    pub to: Vec3,
    pub target_size: f32,
}

/// Meshes and materials shared by every shot.
#[derive(Resource)]
pub struct FireKit {
    pub sphere: Handle<Mesh>,
    pub bolt: Handle<Mesh>,
    /// Team-tinted glowing shot and flash materials.
    pub glow: [Handle<StandardMaterial>; 2],
    pub flash: [Handle<StandardMaterial>; 2],
}

impl FireKit {
    pub fn new(meshes: &mut Assets<Mesh>, mats: &mut Assets<StandardMaterial>) -> FireKit {
        let glowing = |mats: &mut Assets<StandardMaterial>, c: LinearRgba| {
            mats.add(StandardMaterial {
                base_color: Color::BLACK,
                emissive: c,
                unlit: true,
                ..default()
            })
        };
        FireKit {
            sphere: meshes.add(Sphere::new(1.0).mesh().ico(2).unwrap()),
            bolt: meshes.add(Capsule3d::new(0.24, 3.6)),
            glow: [0, 1].map(|p| glowing(mats, crate::team_linear(p, 18.0))),
            flash: [0, 1].map(|p| {
                let c = crate::team_linear(p, 6.0);
                glowing(
                    mats,
                    LinearRgba::rgb(c.red + 6.0, c.green + 6.0, c.blue + 6.0),
                )
            }),
        }
    }
}

/// Impacts that landed this frame, for local impact sound effects.
#[derive(Resource, Default)]
pub struct Impacts(pub Vec<(Vec3, Flight, f32)>);

#[derive(Component)]
pub struct Projectile {
    from: Vec3,
    to: Vec3,
    target: u32,
    age: f32,
    life: f32,
    flight: Flight,
    arc: f32,
    team: usize,
    splash: f32,
    trail: Vec<Vec3>,
}

#[derive(Component)]
pub struct Flash {
    age: f32,
    life: f32,
    size: f32,
}

/// The world position of a named bone under a model root, cached per root.
fn bone_position(
    root: Entity,
    name: &str,
    cache: &mut HashMap<(Entity, String), Option<Entity>>,
    children: &Query<&Children>,
    names: &Query<(&Name, &GlobalTransform)>,
) -> Option<Vec3> {
    let found = *cache.entry((root, name.to_string())).or_insert_with(|| {
        let mut stack = vec![root];
        while let Some(e) = stack.pop() {
            if names.get(e).is_ok_and(|(n, _)| n.as_str() == name) {
                return Some(e);
            }
            if let Ok(c) = children.get(e) {
                stack.extend(c.iter());
            }
        }
        None
    });
    let (_, g) = names.get(found?).ok()?;
    let p = g.translation();
    // a bone that has not been placed yet sits at the origin
    (p.length_squared() > 1.0).then_some(p)
}

/// Turn this frame's shots into projectiles and muzzle flashes.
#[allow(clippy::too_many_arguments)]
pub fn launch(
    mut commands: Commands,
    mut fired: ResMut<Fired>,
    looks: Res<Looks>,
    kit: Res<FireKit>,
    mut effects: ResMut<crate::fx::Effects>,
    children: Query<&Children>,
    names: Query<(&Name, &GlobalTransform)>,
    mut bones: Local<HashMap<(Entity, String), Option<Entity>>>,
) {
    if bones.len() > 20_000 {
        bones.clear();
    }
    for f in fired.0.drain(..) {
        let Some(look) = looks.0.get(&f.def).and_then(|w| w.get(f.shot.weapon)) else {
            continue;
        };
        let up = Vec3::Y;
        let muzzle = match (&look.muzzle, f.root) {
            (Some(bone), Some(root)) => bone_position(root, bone, &mut bones, &children, &names),
            _ => None,
        }
        .unwrap_or(f.from + up * f.size * 0.6);
        let to = f.to + Vec3::Y * f.target_size * 0.35;
        let dist = muzzle.distance(to);
        let speed = if look.flight == Flight::Direct {
            look.speed.max(400.0)
        } else {
            look.speed.max(40.0)
        };
        let size = (0.35 + look.damage.max(1.0).log10() * 0.25).clamp(0.3, 1.6);
        // Lift artillery and missile flight arcs cleanly above any sculpted 3D mountain peak
        // along the trajectory so indirect fire visibly soars over ridges instead of clipping rock!
        let mut arc = if look.flight == Flight::Ballistic {
            dist * 0.18
        } else {
            0.0
        };
        if look.flight != Flight::Direct {
            let mut max_needed = 0.0f32;
            for step in 1..=7 {
                let u = step as f32 / 8.0;
                let sample = muzzle.lerp(to, u);
                let ridge_top = crate::terrain::surface_height(sample) + 9.0;
                let base_y = sample.y;
                if ridge_top > base_y {
                    let parab = 4.0 * u * (1.0 - u);
                    max_needed = max_needed.max((ridge_top - base_y) / parab.max(0.25));
                }
            }
            arc = arc.max(max_needed.min(120.0));
        }
        commands.spawn((
            Projectile {
                from: muzzle,
                to,
                target: f.shot.target,
                age: 0.0,
                life: (dist / speed).clamp(0.05, 4.0),
                flight: look.flight,
                arc,
                team: f.team,
                splash: look.splash,
                trail: vec![muzzle],
            },
            Mesh3d(if look.flight == Flight::Direct {
                kit.bolt.clone()
            } else {
                kit.sphere.clone()
            }),
            MeshMaterial3d(kit.glow[f.team].clone()),
            Transform::from_translation(muzzle).with_scale(Vec3::splat(size)),
        ));
        // Crisp dynamic muzzle illumination flash on heavy cannons, artillery, & sniper rails!
        if look.damage >= 75.0 {
            effects.push_flash(
                muzzle + Vec3::Y * 1.2,
                crate::TEAM[f.team % 2],
                (look.damage * 1600.0).clamp(120_000.0, 420_000.0),
                28.0,
                0.12,
            );
        }
        // units with a shipped muzzle flash get that instead (`fx`)
        if effects.flashes(&f.def) {
            continue;
        }
        commands.spawn((
            Flash {
                age: 0.0,
                life: 0.09,
                size: size * 2.2,
            },
            Mesh3d(kit.sphere.clone()),
            MeshMaterial3d(kit.flash[f.team].clone()),
            Transform::from_translation(muzzle).with_scale(Vec3::splat(0.01)),
        ));
    }
}

/// Fly every projectile; on arrival, emit a crisp shipped particle impact
/// and record the impact for local impact sound effects.
pub fn fly(
    mut commands: Commands,
    time: Res<Time>,
    rate: Res<crate::skin::AnimationRate>,
    mut effects: ResMut<crate::fx::Effects>,
    mut impacts: ResMut<Impacts>,
    targets: Res<TargetPositions>,
    mut q: Query<(Entity, &mut Projectile, &mut Transform)>,
) {
    impacts.0.clear();
    effects.ribbons.clear();
    let dt = time.delta_secs() * rate.0;
    for (e, mut p, mut t) in &mut q {
        // a seeking missile follows its target while it lives
        if p.flight == Flight::Seeking
            && let Some(&now) = targets.0.get(&p.target)
        {
            p.to = now;
        }
        let prev_k = (p.age / p.life).min(1.0);
        p.age += dt;
        let k = (p.age / p.life).min(1.0);
        let (p_from, p_to, p_arc, p_flight) = (p.from, p.to, p.arc, p.flight);
        let sample_pos = |u: f32| {
            let mut qpos = p_from.lerp(p_to, u);
            let up = Vec3::Y;
            qpos += up * p_arc * 4.0 * u * (1.0 - u);
            if p_flight == Flight::Seeking {
                // Iconic helical missile weave + launch loft clearing the pod rail!
                let dist = p_from.distance(p_to);
                let env = (u * std::f32::consts::PI).sin();
                qpos += up * dist * 0.09 * env;
                let dir = (p_to - p_from).normalize_or(Vec3::X);
                let right = dir.cross(up).normalize_or(Vec3::Z);
                let phase = u * 18.0 + p_from.x * 0.37;
                let spiral = (dist * 0.015).clamp(0.4, 1.8) * env;
                qpos += (right * phase.cos() + up * phase.sin() * 0.5) * spiral;
            }
            qpos
        };
        let pos = sample_pos(k);
        let heading = (pos - t.translation).normalize_or(Vec3::Y);
        if p.flight == Flight::Direct {
            t.rotation = Quat::from_rotation_arc(Vec3::Y, heading);
        }
        t.translation = pos;
        if dt > 0.0 {
            // Sub-sample along the true curved trajectory whenever a fast-forward
            // step jumps across a large slice of the projectile's flight so lasers,
            // ballistic arcs, and missile trails stay lush and continuous even at 11.5x!
            let max_subs: usize = match p.flight {
                Flight::Seeking => 6,
                Flight::Ballistic => 5,
                Flight::Direct => 2,
            };
            let subs = (((k - prev_k) * max_subs as f32).ceil() as usize).clamp(1, max_subs);
            let keep = match p.flight {
                Flight::Seeking => 20,
                Flight::Ballistic => 12,
                Flight::Direct => 6,
            };
            for s in 1..=subs {
                let u = prev_k + (k - prev_k) * (s as f32 / subs as f32);
                let sp = sample_pos(u);
                p.trail.push(sp);
                if p.trail.len() > keep {
                    p.trail.remove(0);
                }
            }
            if p.flight == Flight::Seeking || p.splash > 0.5 {
                let kind = if p.flight == Flight::Seeking {
                    crate::fx::FluidKind::Missile
                } else {
                    crate::fx::FluidKind::Artillery
                };
                let scale = if p.flight == Flight::Seeking {
                    1.05
                } else {
                    (0.75 + p.splash * 0.045).clamp(0.75, 1.55)
                };
                let key = e.to_bits();
                if prev_k <= 0.001 {
                    effects.push_fluid_point(key, sample_pos(0.0), kind, scale);
                }
                for s in 1..=subs {
                    let u = prev_k + (k - prev_k) * (s as f32 / subs as f32);
                    effects.push_fluid_point(key, sample_pos(u), kind, scale);
                }
            }
        }
        if p.trail.len() > 1 && effects.ribbons.len() < 900 {
            let width = match p.flight {
                Flight::Seeking => 1.35,
                Flight::Ballistic => (0.72 + p.splash * 0.055).clamp(0.72, 1.55),
                Flight::Direct => 0.85,
            };
            effects.ribbons.push(crate::fx::Ribbon {
                points: p.trail.clone(),
                flight: p.flight,
                team: p.team,
                width,
            });
        }
        if k >= 1.0 {
            commands.entity(e).despawn();
            effects.impact(p.to, p.splash, p.team);
            impacts.0.push((p.to, p.flight, p.splash));
        }
    }
}

/// Swell and fade muzzle and impact flashes (clamped rate so flashes stay
/// visibly punchy even during fast-forward video captures).
pub fn flashes(
    mut commands: Commands,
    time: Res<Time>,
    rate: Res<crate::skin::AnimationRate>,
    mut q: Query<(Entity, &mut Flash, &mut Transform)>,
) {
    let dt = time.delta_secs() * rate.0.clamp(0.0, 2.2);
    for (e, mut f, mut t) in &mut q {
        f.age += dt;
        let k = f.age / f.life;
        if k >= 1.0 {
            commands.entity(e).despawn();
            continue;
        }
        t.scale = Vec3::splat((f.size * (k * 5.0).min(1.0) * (1.0 - k)).max(0.01));
    }
}

/// Where every tracked entity is drawn this frame, for homing missiles.
#[derive(Resource, Default)]
pub struct TargetPositions(pub HashMap<u32, Vec3>);
