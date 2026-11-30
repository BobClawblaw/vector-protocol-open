//! Naval play: water-only structures go afloat and nowhere else, ships leave
//! a naval factory onto the water and sail round the ocean without touching
//! land, both seats' fleets stay mirror images, and weapons only reach the
//! layers their specs list.

use vp_sim::map::{self, Medium, mirror};
use vp_sim::roster::{Site, layer};
use vp_sim::sim::Order;
use vp_sim::{Fixed, MatchConfig, PlayerId, Roster, TICKS_PER_SECOND, V3, World};

fn roster() -> Roster {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/generated/roster.json"
    );
    Roster::from_json(&std::fs::read_to_string(path).expect("tracked roster.json"))
        .expect("roster parse")
}

fn world(seed: u64) -> World {
    let mut w = World::new(&MatchConfig { seed, players: 2 }, roster());
    w.spawn_commanders("commanders/prime_chassis").expect("spawn");
    w
}

/// Flat ground point `(x, y)` in seat 0's world frame.
fn at(x: i32, y: i32) -> V3 {
    map::surface(V3::ints(x, y, 0))
}

#[test]
fn naval_factory_only_floats() {
    let w = world(1);
    let factory = w.roster.index("sea/naval_factory").expect("naval factory");
    assert_eq!(w.roster.units[factory].site, Site::Water);
    let mut afloat = 0;
    for (x, y) in [(185, 330), (155, 320), (215, 340)] {
        let p = at(x, y);
        assert!(
            w.site_fits_terrain(factory, p),
            "({x},{y}) should be open sea"
        );
        afloat += 1;
    }
    for (x, y) in [(520, 0), (300, 0), (0, 0)] {
        assert!(
            !w.site_fits_terrain(factory, at(x, y)),
            "({x},{y}) is land"
        );
    }
    // a land-only structure is refused at sea; a floating one is not
    let plant = w.roster.index("land/energy_plant").expect("energy plant");
    let bot_factory = w.roster.index("land/bot_factory").expect("bot factory");
    assert_eq!(w.roster.units[plant].site, Site::LandOrWater);
    assert!(w.site_fits_terrain(plant, at(185, 330)));
    assert!(!w.site_fits_terrain(bot_factory, at(185, 330)));
    assert_eq!(afloat, 3);
}

#[test]
fn ships_launch_and_sail_mirrored() {
    for seed in 1..=2 {
        let mut w = world(seed);
        let factory = w.roster.index("sea/naval_factory").expect("naval factory");
        let ship = w.roster.index("sea/destroyer").expect("destroyer");
        let air_fab = w
            .roster
            .index("air/fabrication_aircraft")
            .expect("air fabber");
        let site = at(165, 310);
        // Rules v13: only flight or naval units traverse water, so air fabbers build offshore yards.
        let fab0 = w.spawn(PlayerId(0), air_fab, at(500, 20), false);
        let fab1 = w.spawn(PlayerId(1), air_fab, mirror(at(500, 20)), false);
        let f0 = w
            .order_build(fab0, factory, site)
            .expect("seat 0 builds afloat");
        let f1 = w
            .order_build(fab1, factory, mirror(site))
            .expect("seat 1 builds afloat");
        // plenty to spend so construction and production never stall
        for p in &mut w.players {
            p.metal = Fixed::from_int(100_000);
            p.energy = Fixed::from_int(100_000);
        }
        let mut ordered = false;
        let mut ships: Vec<u32> = Vec::new();
        for tick in 0..400 * TICKS_PER_SECOND {
            if !ordered && !w.entity(f0).unwrap().under_construction {
                assert!(!w.entity(f1).unwrap().under_construction);
                w.order_produce(f0, ship, 1)
                    .expect("seat 0 queues a destroyer");
                w.order_produce(f1, ship, 1)
                    .expect("seat 1 queues a destroyer");
                ordered = true;
            }
            w.step();
            if ships.is_empty() {
                let built: Vec<u32> = w
                    .entities
                    .iter()
                    .filter(|e| e.def == ship)
                    .map(|e| e.id)
                    .collect();
                if built.len() == 2 {
                    ships = built;
                    // across the mirrored basin, in each seat's own half
                    let to = at(235, 365);
                    let owner0 = w.entity(ships[0]).unwrap().owner == PlayerId(0);
                    let (a, b) = if owner0 {
                        (ships[0], ships[1])
                    } else {
                        (ships[1], ships[0])
                    };
                    ships = vec![a, b];
                    w.order_move(&[a], to, false);
                    w.order_move(&[b], mirror(to), false);
                }
                continue;
            }
            let (a, b) = (w.entity(ships[0]).unwrap(), w.entity(ships[1]).unwrap());
            assert_eq!(
                mirror(a.pos),
                b.pos,
                "seed {seed}: fleets split at tick {tick}"
            );
            assert!(
                w.map.walkable(a.pos, Medium::Water),
                "seed {seed}: the destroyer ran aground at tick {tick} ({:?})",
                a.pos.to_f64()
            );
            if matches!(a.order, Order::Idle) {
                let goal = a.path_goal.expect("planned");
                assert!(
                    a.pos.dist2(goal) <= Fixed::from_int(16),
                    "seed {seed}: the destroyer stopped {} short",
                    a.pos.dist2(goal).sqrt().to_f64()
                );
                break;
            }
        }
        assert_eq!(ships.len(), 2, "seed {seed}: no destroyers were launched");
        assert!(
            matches!(w.entity(ships[0]).unwrap().order, Order::Idle),
            "seed {seed}: the destroyer never arrived"
        );
    }
}

#[test]
fn weapons_reach_only_their_layers() {
    let w = world(1);
    let def = |id: &str| &w.roster.units[w.roster.index(id).expect(id)];
    let layers = |id: &str| def(id).weapons.iter().fold(0, |m, x| m | x.layers);
    // torpedoes: ships and subs, never land
    assert_eq!(layers("sea/torpedo_launcher") & layer::LAND, 0);
    assert_ne!(layers("sea/torpedo_launcher") & layer::UNDERWATER, 0);
    // a destroyer's guns cannot reach a submarine
    assert_eq!(
        layers("sea/destroyer") & (layer::UNDERWATER | layer::SEAFLOOR),
        0
    );
    assert_ne!(layers("sea/destroyer") & layer::SURFACE, 0);
    assert!(def("sea/attack_sub").underwater);
    assert_eq!(def("sea/destroyer").medium, Medium::Water);
}
