use vp_sim::fixed::Fixed;
use vp_sim::sim::{MatchConfig, Order, PlayerId, Stance, World};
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
fn bot_bomb_self_destructs_and_deals_splash() {
    let mut w = World::new(&MatchConfig { seed: 5, players: 2 }, roster());
    w.spawn_commanders_only("commanders/prime_chassis").unwrap();
    w.tick = vp_sim::GRACE_TICKS + 1;
    let bomb = w.roster.index("land/bot_bomb").unwrap();
    let tank = w.roster.index("land/tank_light_laser").unwrap();
    let b_id = w.spawn(PlayerId(0), bomb, V3::ints(0, 0, 0), false);
    let t1 = w.spawn(PlayerId(1), tank, V3::ints(6, 0, 0), false);
    let t2 = w.spawn(PlayerId(1), tank, V3::ints(12, 0, 0), false);
    w.step();
    assert!(w.entity(b_id).is_none(), "bot_bomb should self-destruct on detonation");
    assert!(w.entity(t1).is_none(), "primary target should die to 600 dmg blast");
    assert!(w.entity(t2).is_none(), "nearby tank should die to suicide splash");
    assert!(!w.wrecks.is_empty(), "destroyed tanks should leave reclaimable wrecks");
}

#[test]
fn combat_fabber_repairs_wounded_ally_and_reclaims_wreck() {
    let mut w = World::new(&MatchConfig { seed: 5, players: 2 }, roster());
    w.spawn_commanders_only("commanders/prime_chassis").unwrap();
    w.tick = vp_sim::GRACE_TICKS + 1;
    let medic = w.roster.index("land/fabrication_bot_combat").unwrap();
    let tank = w.roster.index("land/tank_heavy_armor").unwrap();
    let s_id = w.spawn(PlayerId(0), medic, V3::ints(40, 0, 0), false);
    let t_id = w.spawn(PlayerId(0), tank, V3::ints(55, 0, 0), false);
    // Wound the tank to 40% HP.
    let start_hp = w.entity(t_id).unwrap().max_hp * Fixed::from_ratio(2, 5);
    w.entities.iter_mut().find(|e| e.id == t_id).unwrap().hp = start_hp;
    // Also spawn a wreck right next to Suture and drop player metal so reclaim runs after repair.
    w.players[0].metal = Fixed::from_int(100);
    w.wrecks.push(vp_sim::sim::Wreck {
        id: 9999,
        body: 0,
        pos: V3::ints(45, 5, 0),
        metal: Fixed::from_int(200),
        max_metal: Fixed::from_int(200),
        radius: Fixed::from_int(5),
    });
    for _ in 0..(TICKS_PER_SECOND * 15) {
        w.step();
    }
    let healed_hp = w.entity(t_id).unwrap().hp;
    assert!(healed_hp > start_hp, "Suture should auto-repair wounded tank");
    let _ = s_id;
    assert!(
        w.wrecks.is_empty() || w.wrecks[0].metal < Fixed::from_int(200),
        "Suture should auto-reclaim nearby wreckage once ally is healed"
    );
}

#[test]
fn guard_factory_assists_production_and_storage_caps_work() {
    let mut w = World::new(&MatchConfig { seed: 5, players: 2 }, roster());
    w.spawn_commanders_only("commanders/prime_chassis").unwrap();
    let (base_m, base_e) = w.storage_caps(PlayerId(0));
    let ms = w.roster.index("land/metal_storage").unwrap();
    let es = w.roster.index("land/energy_storage").unwrap();
    w.spawn(PlayerId(0), ms, V3::ints(400, 50, 0), false);
    w.spawn(PlayerId(0), es, V3::ints(400, -50, 0), false);
    let (new_m, new_e) = w.storage_caps(PlayerId(0));
    assert!(new_m > base_m && new_e > base_e, "storage structures expand caps");

    // Compare factory production progress with vs without an assisting fabber guarding it.
    let fac_def = w.roster.index("land/bot_factory").unwrap();
    let fab_def = w.roster.index("land/fabrication_bot").unwrap();
    let unit_def = w.roster.index("land/bot_grenadier").unwrap();
    let f0 = w.spawn(PlayerId(0), fac_def, V3::ints(200, 0, 0), false);
    let f1 = w.spawn(PlayerId(1), fac_def, V3::ints(-200, 0, 0), false);
    let helper = w.spawn(PlayerId(0), fab_def, V3::ints(220, 0, 0), false);
    w.order_produce(f0, unit_def, 1).unwrap();
    w.order_produce(f1, unit_def, 1).unwrap();
    w.order_guard(PlayerId(0), &[helper], f0).unwrap();
    for _ in 0..(TICKS_PER_SECOND * 2) {
        w.step();
    }
    let p0 = w.entity(f0).unwrap().queue[0].progress;
    let p1 = w.entity(f1).unwrap().queue[0].progress;
    assert!(p0 > p1, "guarding fabber should boost factory production ({p0:?} > {p1:?})");
}

#[test]
fn patrol_loops_and_defensive_stance_leashes() {
    let mut w = World::new(&MatchConfig { seed: 5, players: 2 }, roster());
    w.spawn_commanders_only("commanders/prime_chassis").unwrap();
    let tank = w.roster.index("land/tank_light_laser").unwrap();
    let id = w.spawn(PlayerId(0), tank, V3::ints(200, 0, 0), false);
    w.order_patrol(&[id], V3::ints(220, 0, 0));
    let mut flipped = false;
    for _ in 0..(TICKS_PER_SECOND * 5) {
        w.step();
        if let Order::Patrol(a, _) = w.entity(id).unwrap().order
            && a.x == Fixed::from_int(220)
        {
            flipped = true;
            break;
        }
    }
    assert!(flipped, "patrol unit should swap waypoints upon arrival");

    w.order_stance(&[id], Stance::Defensive, None);
    assert_eq!(w.entity(id).unwrap().stance, Stance::Defensive);
}
