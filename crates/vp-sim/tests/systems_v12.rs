use vp_sim::fixed::Fixed;
use vp_sim::sim::{Event, MatchConfig, PlayerId, World};
use vp_sim::vec3::V3;
use vp_sim::{Roster, TICKS_PER_SECOND};

fn roster() -> Roster {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/generated/roster.json"
    );
    Roster::from_json(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn nuke_launches_detonates_and_anti_nuke_intercepts() {
    let mut w = World::new(&MatchConfig { seed: 7, players: 2 }, roster());
    w.spawn_commanders_only("commanders/prime_chassis").unwrap();
    w.tick = vp_sim::GRACE_TICKS + 1;
    let silo = w.roster.index("land/nuke_launcher").unwrap();
    let anti = w.roster.index("land/anti_nuke_launcher").unwrap();
    let tank = w.roster.index("land/tank_heavy_armor").unwrap();

    let s_id = w.spawn(PlayerId(0), silo, V3::ints(300, 0, 0), false);
    w.entities.iter_mut().find(|e| e.id == s_id).unwrap().ammo_stock = 2;
    let victim = w.spawn(PlayerId(1), tank, V3::ints(-200, 0, 0), false);

    // 1. Unprotected nuke destroys victim on impact.
    w.order_launch_nuke(PlayerId(0), s_id, V3::ints(-200, 0, 0)).unwrap();
    for _ in 0..(16 * TICKS_PER_SECOND) {
        w.step();
    }
    assert!(w.entity(victim).is_none(), "nuke should obliterate target");
    assert!(w.events.iter().any(|e| matches!(e, Event::NukeDetonated { .. })));

    // 2. Armed enemy anti-nuke launcher intercepts the second nuke mid-air.
    w.events.clear();
    let a_id = w.spawn(PlayerId(1), anti, V3::ints(-200, 60, 0), false);
    w.entities.iter_mut().find(|e| e.id == a_id).unwrap().ammo_stock = 1;
    let survivor = w.spawn(PlayerId(1), tank, V3::ints(-200, 0, 0), false);
    w.order_launch_nuke(PlayerId(0), s_id, V3::ints(-200, 0, 0)).unwrap();
    for _ in 0..(16 * TICKS_PER_SECOND) {
        w.step();
    }
    assert!(w.entity(survivor).is_some(), "anti-nuke should save target");
    assert!(w.events.iter().any(|e| matches!(e, Event::NukeIntercepted { .. })));
}

#[test]
fn teleporter_warps_and_airlift_carries_and_unit_cannon_launches_pods() {
    let mut w = World::new(&MatchConfig { seed: 7, players: 2 }, roster());
    w.spawn_commanders_only("commanders/prime_chassis").unwrap();
    w.tick = vp_sim::GRACE_TICKS + 1;
    let tele = w.roster.index("land/teleporter").unwrap();
    let tank = w.roster.index("land/tank_light_laser").unwrap();
    let transport = w.roster.index("air/transport").unwrap();
    let cannon = w.roster.index("land/unit_cannon").unwrap();

    // Teleporter pair warp
    let t1 = w.spawn(PlayerId(0), tele, V3::ints(200, 0, 0), false);
    let t2 = w.spawn(PlayerId(0), tele, V3::ints(-200, 0, 0), false);
    w.order_link_teleporter(PlayerId(0), t1, t2).unwrap();
    let u_id = w.spawn(PlayerId(0), tank, V3::ints(205, 0, 0), false);
    w.order_move(&[u_id], V3::ints(200, 0, 0), false);
    w.step();
    assert!(
        w.entity(u_id).unwrap().pos.x < Fixed::ZERO,
        "unit should warp across the map through linked teleporter"
    );

    // Osprey airlift
    let tr_id = w.spawn(PlayerId(0), transport, V3::ints(100, 100, 0), false);
    let cargo_id = w.spawn(PlayerId(0), tank, V3::ints(110, 100, 0), false);
    w.order_airlift(PlayerId(0), tr_id, cargo_id, V3::ints(100, -100, 0)).unwrap();
    for _ in 0..(20 * TICKS_PER_SECOND) {
        w.step();
    }
    assert!(
        w.entity(cargo_id).unwrap().pos.y < Fixed::from_int(-50),
        "Osprey should pick up and airlift tank to destination"
    );

    // Unit Cannon drop-pod volley
    let c_id = w.spawn(PlayerId(0), cannon, V3::ints(250, 100, 0), false);
    w.entities.iter_mut().find(|e| e.id == c_id).unwrap().pod_magazine = vec![tank, tank, tank];
    let before = w.entities.len();
    w.order_launch_pods(PlayerId(0), c_id, V3::ints(-100, 100, 0)).unwrap();
    for _ in 0..(7 * TICKS_PER_SECOND) {
        w.step();
    }
    assert_eq!(w.entities.len(), before + 3, "Unit Cannon drop pods should land 3 tanks");
}

#[test]
fn orbital_combat_and_interplanetary_system_mode_and_planet_smash() {
    let mut w = World::new_system(&MatchConfig { seed: 9, players: 2 }, roster());
    w.spawn_system_bases("commanders/prime_chassis").unwrap();
    assert_eq!(w.bodies.len(), 4);
    w.tick = vp_sim::GRACE_TICKS + 1;

    // Transfer Cyan's orbital fighter from Ares Prime (body 0) to Forge Moon (body 2).
    let fighter_id = w
        .entities
        .iter()
        .find(|e| e.owner == PlayerId(0) && e.body == 0 && w.roster.units[e.def].id == "orbital/orbital_fighter")
        .unwrap()
        .id;
    w.order_transfer(PlayerId(0), &[fighter_id], 2).unwrap();
    assert_eq!(w.transits.len(), 1);
    for _ in 0..(11 * TICKS_PER_SECOND) {
        w.step();
    }
    assert_eq!(
        w.entity(fighter_id).unwrap().body,
        2,
        "Nova Starfighter should arrive in orbit over Forge Moon (body 2)"
    );

    // Build 3 Impulse Thrusters on Forge Moon (body 2) and smash Amber's homeworld (body 1)!
    let engine = w.roster.index("orbital/delta_v_engine").unwrap();
    for k in 0..3 {
        w.spawn_on_body(PlayerId(0), engine, 2, V3::ints(60 * k, 40, 0), false);
    }
    w.order_launch_planet(PlayerId(0), 2, 1).unwrap();
    assert!(w.planet_smash.is_some());
    for _ in 0..(26 * TICKS_PER_SECOND) {
        w.step();
    }
    assert!(w.bodies[1].destroyed, "Helios Prime should be obliterated by Impulse moon-smash");
    assert!(
        w.outcome.is_some(),
        "Annihilating enemy homeworld + Commander should end the match in victory!"
    );
}
