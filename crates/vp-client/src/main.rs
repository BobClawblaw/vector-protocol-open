//! Vector Protocol spectator client.
//!
//! Runs a headless match with the scripted bots, then spawns the actual
//! the shipped game models at their simulated positions and captures a
//! frame. Interactive camera and replay playback come next.

use bevy::asset::AssetPlugin;
use bevy::gltf::GltfAssetLabel;
use bevy::prelude::*;
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use bevy::world_serialization::prelude::WorldAssetRoot;
use std::collections::HashSet;
use vp_sim::bot::ScriptedBot;
use vp_sim::{Fixed, MatchConfig, PlayerId, Roster, World};

#[derive(Resource)]
struct Showcase {
    handles: Vec<(Handle<WorldAsset>, Vec3, f32)>,
    ready_frames: u32,
    captured: bool,
    exit_frames: u32,
}

fn load_roster() -> Roster {
    let path = std::env::var("VP_ROSTER").unwrap_or_else(|_| "assets/generated/roster.json".into());
    let json = std::fs::read_to_string(&path).expect("roster");
    Roster::from_json(&json).expect("roster parse")
}

fn setup(mut commands: Commands, assets: Res<AssetServer>) {
    let roster = load_roster();

    // Play a real match for two minutes of game time.
    let mut world = World::new(
        &MatchConfig {
            seed: 3,
            players: 2,
        },
        roster.clone(),
    );
    world
        .spawn_commanders("commanders/prime_chassis")
        .expect("commander");
    let mut bots = [
        ScriptedBot::new(PlayerId(0), 1),
        ScriptedBot::new(PlayerId(1), 0),
    ];
    let mut t = 0;
    while world.outcome.is_none() && t < 120 * vp_sim::TICKS_PER_SECOND {
        if t % (10 * vp_sim::TICKS_PER_SECOND) == 0 {
            vp_sim::bot::take_turns(&mut world, &mut bots);
        }
        world.step();
        t += 1;
    }
    println!(
        "spectating tick {} entities {} outcome {:?}",
        world.tick,
        world.entities.len(),
        world.outcome
    );

    // Simulation coordinates are Z-up on a planet; Bevy is Y-up.
    let to_bevy = |p: vp_sim::V3| {
        let [x, y, z] = p.to_f64();
        Vec3::new(x as f32, z as f32, -y as f32)
    };
    // Camera over player 0's base, looking down at it.
    let base = to_bevy(world.map.starts[0]);
    let up = base.normalize();
    commands.spawn((
        Camera3d::default(),
        Transform::from_translation(base + up * 120.0 + Vec3::Y.cross(up).normalize() * 150.0)
            .looking_at(base, up),
    ));

    commands.spawn((
        DirectionalLight {
            illuminance: 45000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_rotation(Quat::from_euler(EulerRot::XYZ, -0.9, 0.7, 0.0)),
    ));

    // Flat battlefield ground plane.
    let w = (vp_sim::map::MAP_HALF_X * 2) as f32;
    let h = (vp_sim::map::MAP_HALF_Y * 2) as f32;
    commands.spawn((
        Mesh3d(assets.add(Plane3d::default().mesh().size(w, h).build())),
        MeshMaterial3d(assets.add(StandardMaterial {
            base_color: Color::srgb(0.16, 0.18, 0.20),
            perceptual_roughness: 0.95,
            ..default()
        })),
    ));

    // One scene per distinct unit type, instanced at each entity position.
    let mut seen: HashSet<String> = HashSet::new();
    let mut handles: Vec<(Handle<WorldAsset>, Vec3, f32)> = Vec::new();
    let mut spawned = 0usize;
    for e in &world.entities {
        let def = &roster.units[e.def];
        let Some(model) = &def.model else { continue };
        let path = format!("generated/{model}");
        let handle: Handle<WorldAsset> =
            assets.load(GltfAssetLabel::Scene(0).from_asset(path.clone()));
        if seen.insert(path) {
            println!("loading {} for {}", model, def.id);
        }
        let pos = to_bevy(e.pos);
        commands.spawn((
            WorldAssetRoot(handle.clone()),
            Transform::from_translation(pos)
                .with_rotation(Quat::from_rotation_arc(Vec3::Y, pos.normalize())),
        ));
        handles.push((handle, pos, def.radius.to_f64() as f32));
        spawned += 1;
    }
    println!("spawned {spawned} model instances, {} distinct", seen.len());

    commands.insert_resource(Showcase {
        handles,
        ready_frames: 0,
        captured: false,
        exit_frames: 0,
    });
}

fn capture(
    mut commands: Commands,
    assets: Res<AssetServer>,
    mut show: ResMut<Showcase>,
    mut exit: MessageWriter<AppExit>,
    mut frame: Local<u32>,
) {
    *frame += 1;
    let all_loaded = show
        .handles
        .iter()
        .all(|(h, _, _)| assets.is_loaded_with_dependencies(h));
    if *frame % 120 == 0 && !show.captured {
        let states: Vec<String> = show
            .handles
            .iter()
            .take(6)
            .map(|(h, _, _)| format!("{:?}", assets.get_load_state(h.id())))
            .collect();
        println!("frame {}: loaded={all_loaded} states={states:?}", *frame);
    }
    // Capture once assets are in, but never wait forever on a failed load.
    if !show.captured && *frame > 30 && (all_loaded || *frame >= 600) {
        println!("capturing frame {} (all_loaded={all_loaded})", *frame);
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk("renders/vector.png"));
        show.captured = true;
        show.exit_frames = *frame + 30;
    }
    if show.captured && *frame >= show.exit_frames {
        exit.write(AppExit::Success);
    }
    let _ = &show.handles;
    let _: Fixed = Fixed::ZERO;
}

fn main() {
    std::fs::create_dir_all("renders").ok();
    App::new()
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "Vector Protocol — spectator".into(),
                        resolution: (1600, 900).into(),
                        ..default()
                    }),
                    ..default()
                })
                // Bevy resolves the asset root relative to the *executable* by default,
                // which lands in target/release/assets. Point it at the project assets.
                .set(AssetPlugin {
                    file_path: std::env::var("VP_ASSETS_ROOT").unwrap_or_else(|_| {
                        std::env::current_dir()
                            .unwrap_or_default()
                            .join("assets")
                            .to_string_lossy()
                            .to_string()
                    }),
                    ..default()
                }),
        )
        .insert_resource(ClearColor(Color::srgb(0.03, 0.05, 0.08)))
        .insert_resource(GlobalAmbientLight {
            color: Color::srgb(0.6, 0.7, 0.9),
            brightness: 900.0,
            ..default()
        })
        .add_systems(Startup, setup)
        .add_systems(Update, capture)
        .run();
}
