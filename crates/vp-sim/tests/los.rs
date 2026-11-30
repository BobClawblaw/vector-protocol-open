//! Rules v13 verification:
//! 1. Direct-fire ground weapons cannot shoot through `Terrain::Cliff` mountains.
//! 2. Artillery and missile weapons fire cleanly over mountains.
//! 3. Air units fly and fire cleanly over mountains and water.
//! 4. Only flight (air/orbital) and naval units can traverse water; all ground units
//!    (including former amphibious units like Commanders and assault bots) are land-bound.

use vp_sim::map::{self, Medium, Terrain, mirror};
use vp_sim::{Fixed, MatchConfig, PlayerId, Roster, TICKS_PER_SECOND, V3, World};

fn roster() -> Roster {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/generated/roster.json"
    );
    Roster::from_json(&std::fs::read_to_string(path).expect("tracked roster.json"))
        .expect("roster parse")
}

fn across(centre: V3, radius: Fixed, gap: i32) -> (V3, V3) {
    let (east, _) = map::frame(centre);
    let d = radius + Fixed::from_int(gap);
    (
        map::surface(centre + east * d),
        map::surface(centre - east * d),
    )
}

#[test]
fn only_flight_and_naval_can_traverse_water() {
    let r = roster();
    for u in &r.units {
        if u.is_air || u.is_orbital {
            assert_eq!(u.medium, Medium::Free, "{} should be Medium::Free", u.id);
        } else if u.is_naval {
            assert_eq!(u.medium, Medium::Water, "{} should be Medium::Water", u.id);
        } else {
            assert_eq!(
                u.medium,
                Medium::Land,
                "ground unit {} must be Medium::Land (no water traversal)",
                u.id
            );
        }
    }
}

#[test]
fn direct_fire_blocked_by_mountain_while_artillery_and_air_clear_it() {
    let r = roster();
    let w0 = World::new(&MatchConfig { seed: 3, players: 2 }, r.clone());
    // Find a small-to-medium cliff where opposite sides are within direct-fire range (~120)
    // AND above artillery_short's min_range (40) and within its range (240).
    let cliff = w0
        .map
        .features
        .iter()
        .find(|f| {
            if f.kind != Terrain::Cliff || f.radius < Fixed::from_int(22) || f.radius > Fixed::from_int(45) {
                return false;
            }
            let (a, b) = across(f.centre, f.radius, 12);
            w0.map.clear_for(a, Fixed::from_int(5), Medium::Land)
                && w0.map.clear_for(b, Fixed::from_int(5), Medium::Land)
                && !w0.map.line_clear_of_cliffs(a, b)
        })
        .expect("suitable cliff feature on seed 3");

    let (a, b) = across(cliff.centre, cliff.radius, 12);
    // Verify mirror symmetry of cliff line-of-sight test
    assert_eq!(
        w0.map.line_clear_of_cliffs(a, b),
        w0.map.line_clear_of_cliffs(mirror(a), mirror(b))
    );
    assert!(!w0.map.line_clear_of_cliffs(a, b));

    let sniper = r.index("land/bot_sniper").expect("bot_sniper");
    let arty = r.index("land/artillery_short").expect("artillery_short");
    let bomber = r.index("air/bomber").expect("bomber");
    let target_def = r.index("land/metal_extractor").expect("metal_extractor");

    // 1. Direct-fire sniper (range 185 > cliff diameter) MUST NOT fire through the mountain
    {
        let mut w = World::new(&MatchConfig { seed: 3, players: 2 }, r.clone());
        w.tick = vp_sim::GRACE_TICKS;
        w.spawn_commanders("commanders/prime_chassis").unwrap();
        let _s = w.spawn(PlayerId(0), sniper, a, false);
        let t = w.spawn(PlayerId(1), target_def, b, false);
        let hp0 = w.entity(t).unwrap().hp;
        for _ in 0..3 * TICKS_PER_SECOND {
            w.step();
        }
        assert_eq!(
            w.entity(t).unwrap().hp,
            hp0,
            "direct-fire sniper shot through a mountain"
        );
    }

    // 2. Indirect-fire artillery MUST fire cleanly over the mountain and damage the target
    {
        let mut w = World::new(&MatchConfig { seed: 3, players: 2 }, r.clone());
        w.tick = vp_sim::GRACE_TICKS;
        w.spawn_commanders("commanders/prime_chassis").unwrap();
        w.players[0].energy = Fixed::from_int(50_000);
        let _a = w.spawn(PlayerId(0), arty, a, false);
        let t = w.spawn(PlayerId(1), target_def, b, false);
        let hp0 = w.entity(t).unwrap().hp;
        for _ in 0..6 * TICKS_PER_SECOND {
            w.step();
        }
        assert!(
            w.entity(t).map_or(true, |e| e.hp < hp0),
            "artillery failed to fire over a mountain"
        );
    }

    // 3. Air unit (bomber) flies cleanly over the mountain and attacks the target
    {
        let mut w = World::new(&MatchConfig { seed: 3, players: 2 }, r);
        w.tick = vp_sim::GRACE_TICKS;
        w.spawn_commanders("commanders/prime_chassis").unwrap();
        let _air = w.spawn(PlayerId(0), bomber, a, false);
        let t = w.spawn(PlayerId(1), target_def, b, false);
        let hp0 = w.entity(t).unwrap().hp;
        w.order_attack(&[_air], t);
        for _ in 0..8 * TICKS_PER_SECOND {
            w.step();
        }
        assert!(
            w.entity(t).map_or(true, |e| e.hp < hp0),
            "air unit failed to fly/fire over a mountain"
        );
    }
}
