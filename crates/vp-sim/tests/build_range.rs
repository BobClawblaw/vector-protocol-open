//! Build range: a fabber only builds once its arm reaches the site, walks
//! there first (both seats alike), builds afloat from the shore when the site
//! is near enough, and gives up a site it cannot reach.

use vp_sim::map::{self, mirror};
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
    w.spawn_commanders_only("commanders/prime_chassis").expect("spawn");
    for p in &mut w.players {
        p.metal = Fixed::from_int(100_000);
        p.energy = Fixed::from_int(100_000);
    }
    w
}

/// Flat ground point `(x, y)` in seat 0's world frame.
fn at(x: i32, y: i32) -> V3 {
    map::surface(V3::ints(x, y, 0))
}

#[test]
fn commanders_walk_to_far_sites_before_building() {
    for seed in 1..=2 {
        let mut w = world(seed);
        let factory = w.roster.index("land/bot_factory").expect("bot factory");
        let c: Vec<u32> = (0..2).map(|i| w.players[i].commander.unwrap()).collect();
        // well beyond the commander's reach, in open ground beside the base
        let base = w.map.starts[0];
        let site = (60..200)
            .step_by(10)
            .map(|n| map::offset(base, Fixed::from_int(-140), Fixed::from_int(n)))
            .find(|&p| w.site_clear(factory, p) && w.site_clear(factory, mirror(p)))
            .expect("an open site");
        let f = [
            w.order_build(c[0], factory, site).expect("seat 0"),
            w.order_build(c[1], factory, mirror(site)).expect("seat 1"),
        ];
        let start = w.entity(c[0]).unwrap().pos;
        assert!(!w.in_build_range(w.entity(c[0]).unwrap(), w.entity(f[0]).unwrap()));
        let mut done = false;
        for tick in 0..300 * TICKS_PER_SECOND {
            let reached = w.in_build_range(w.entity(c[0]).unwrap(), w.entity(f[0]).unwrap());
            let before = w.entity(f[0]).unwrap().build_progress;
            w.step();
            let (a, b) = (w.entity(c[0]).unwrap(), w.entity(c[1]).unwrap());
            assert_eq!(
                mirror(a.pos),
                b.pos,
                "seed {seed}: commanders split at tick {tick}"
            );
            let site0 = w.entity(f[0]).unwrap();
            if !reached {
                assert_eq!(
                    site0.build_progress, before,
                    "seed {seed}: built from out of reach at tick {tick}"
                );
            }
            if !site0.under_construction {
                assert!(!w.entity(f[1]).unwrap().under_construction);
                done = true;
                break;
            }
        }
        assert!(done, "seed {seed}: the factory was never finished");
        let end = w.entity(c[0]).unwrap().pos;
        assert!(
            end.dist2(start) > Fixed::from_int(60 * 60),
            "seed {seed}: the commander never walked to the site"
        );
    }
}

#[test]
fn land_fabbers_build_afloat_from_the_shore_and_give_up_out_at_sea() {
    let mut w = world(1);
    let fab = w
        .roster
        .index("land/fabrication_bot")
        .expect("fabrication bot");
    let launcher = w
        .roster
        .index("sea/torpedo_launcher")
        .expect("torpedo launcher");
    // Find a clean open-shore point on seat 0's mirrored basin (185, 330, r=110)
    // where land lies directly outside the coast and open water lies just inside.
    let (coast, land) = (0..36)
        .filter_map(|k| {
            let rad = (k as f64 * 10.0).to_radians();
            let (dx, dy) = (rad.cos(), rad.sin());
            let pt = |r: f64| at(185 + (dx * r).round() as i32, 330 + (dy * r).round() as i32);
            let water = (80..110).rev().map(|r| pt(r as f64)).find(|&p| w.site_clear(launcher, p))?;
            let shore = pt(124.0);
            let start = pt(165.0);
            (shore.x > Fixed::from_int(10)
                && start.x > Fixed::from_int(10)
                && w.map.clear_for(shore, Fixed::from_int(6), map::Medium::Land)
                && w.map.clear_for(start, Fixed::from_int(6), map::Medium::Land))
            .then_some((water, start))
        })
        .next()
        .expect("clean shore on seat 0's basin");
    let near = w.spawn(PlayerId(0), fab, land, false);
    let site = w.order_build(near, launcher, coast).expect("near site");
    let mut built = false;
    for _ in 0..120 * TICKS_PER_SECOND {
        w.step();
        if !w.entity(site).unwrap().under_construction {
            built = true;
            break;
        }
    }
    assert!(built, "the fabber never built the launcher off the shore");
    let fab_pos = w.entity(near).unwrap().pos;
    assert!(
        w.map.walkable(fab_pos, w.roster.units[fab].medium),
        "the fabber went to sea"
    );

    // the deep centre of the basin (110u radius) is out of a land fabber's 30u reach
    let far = w.spawn(PlayerId(0), fab, land, false);
    let site = w
        .order_build(far, launcher, at(185, 330))
        .expect("far site");
    for _ in 0..30 * TICKS_PER_SECOND {
        w.step();
    }
    assert!(
        matches!(w.entity(far).unwrap().order, Order::Idle),
        "the fabber kept trying"
    );
    assert_eq!(w.entity(site).unwrap().build_progress, Fixed::ZERO);
}

/// A commander boxed in on three sides by its own foundations walks out of
/// the open side and round to a site behind the box (before routes knew
/// about structures it stepped back and forth against the wall for good).
#[test]
fn commanders_walk_round_structures_to_reach_a_site() {
    let mut w = world(3);
    let plant = w.roster.index("land/energy_plant").expect("energy plant");
    let c: Vec<u32> = (0..2).map(|i| w.players[i].commander.unwrap()).collect();
    let home = w.entity(c[0]).unwrap().pos;
    // a wall of unfinished plants north, east and west of it, open to the south
    let n = Fixed::from_int;
    let mut wall: Vec<(i32, i32)> = (-30..=30).step_by(10).map(|e| (e, 24)).collect();
    for north in (-20..24).step_by(10) {
        wall.extend([(-30, north), (30, north)]);
    }
    for (east, north) in wall {
        let p = map::offset(home, n(east), n(north));
        w.spawn(PlayerId(0), plant, p, true);
        w.spawn(PlayerId(1), plant, mirror(p), true);
    }
    let site = map::offset(home, n(0), n(110));
    let f = [
        w.order_build(c[0], plant, site).expect("seat 0"),
        w.order_build(c[1], plant, mirror(site)).expect("seat 1"),
    ];
    for tick in 0..120 * TICKS_PER_SECOND {
        w.step();
        let (a, b) = (w.entity(c[0]).unwrap(), w.entity(c[1]).unwrap());
        assert_eq!(mirror(a.pos), b.pos, "commanders split at tick {tick}");
        if w.in_build_range(a, w.entity(f[0]).unwrap()) {
            return;
        }
        assert!(
            matches!(a.order, Order::Build(id) if id == f[0]),
            "gave up the site at tick {tick}"
        );
    }
    panic!("the commander never got round the wall to its site");
}

/// Fabbers queue subsequent builds by default (so LLMs and players can queue
/// an opening without abandoning foundations); `order_build_opt(..., true)`
/// replaces the active build, leaving the first foundation unfinished to be
/// resumed by `order_resume` or cancelled by `order_cancel`.
#[test]
fn unfinished_foundations_can_be_queued_resumed_and_cancelled() {
    let mut w = world(3);
    let plant = w.roster.index("land/energy_plant").expect("energy plant");
    let mex = w.roster.index("land/metal_extractor").expect("extractor");
    let c0 = w.players[0].commander.unwrap();
    let c1 = w.players[1].commander.unwrap();
    let home = w.entity(c0).unwrap().pos;
    let site = map::offset(home, Fixed::from_int(40), Fixed::ZERO);
    let a = w.order_build(c0, plant, site).expect("first plant");
    // A second normal `order_build` queues behind the first instead of abandoning it!
    let other = map::offset(home, Fixed::from_int(-40), Fixed::ZERO);
    let b = w.order_build(c0, plant, other).expect("second plant queued");
    assert!(matches!(w.entity(c0).unwrap().order, Order::Build(id) if id == a));
    assert_eq!(w.entity(c0).unwrap().build_queue, vec![b]);
    // Explicit replace switches to `c`, leaving `a` and `b` unfinished.
    let third = map::offset(home, Fixed::ZERO, Fixed::from_int(45));
    let c = w
        .order_build_opt(c0, plant, third, true)
        .expect("replace with third plant");
    assert!(matches!(w.entity(c0).unwrap().order, Order::Build(id) if id == c));
    assert!(w.entity(c0).unwrap().build_queue.is_empty());
    // Same build at the same place (within its body) queues/resumes `a`.
    let near = map::offset(site, Fixed::from_int(2), Fixed::from_int(1));
    assert_eq!(w.order_build_opt(c0, plant, near, true), Ok(a));
    assert!(matches!(w.entity(c0).unwrap().order, Order::Build(id) if id == a));
    // A different structure there still overlaps it.
    let storage = w.roster.index("land/energy_storage").expect("storage");
    assert!(w.order_build(c0, storage, site).is_err());
    // Resume by id (replace=true jumps straight to `b`).
    w.order_resume_opt(c0, b, true).expect("resume the second");
    assert!(matches!(w.entity(c0).unwrap().order, Order::Build(id) if id == b));
    // Cancel removes the unfinished foundation `c`.
    w.order_cancel(PlayerId(0), c).expect("cancel third");
    assert!(w.entity(c).is_none());
    assert!(w.order_cancel(PlayerId(1), a).is_err());
    // An extractor on our own unfinished one resumes it; on theirs it is refused.
    let spot = w.map.metal_spots[(0..w.map.metal_spots.len())
        .min_by_key(|&i| w.map.metal_spots[i].pos.dist2(home))
        .unwrap()]
    .pos;
    let m = w.order_build_opt(c0, mex, spot, true).expect("extractor");
    w.order_build_opt(c0, plant, site, true)
        .expect("back to the plant");
    assert_eq!(w.order_build_opt(c0, mex, spot, true), Ok(m));
    // During grace, building in the enemy hemisphere is refused; after grace,
    // building on an already-taken spot is refused as taken.
    assert!(w.order_build(c1, mex, spot).is_err());
    w.tick = vp_sim::GRACE_TICKS;
    assert_eq!(
        w.order_build(c1, mex, spot),
        Err("that metal spot already has an extractor".into())
    );
    // Nobody resumes what is not theirs, finished, or not a foundation.
    assert!(w.order_resume(c1, a).is_err());
    assert!(w.order_resume(c0, c1).is_err());
    w.entities
        .iter_mut()
        .find(|e| e.id == a)
        .unwrap()
        .under_construction = false;
    assert!(w.order_resume(c0, a).is_err());
    // A structure is not a fabber.
    assert!(w.order_resume(b, m).is_err());
}

#[test]
fn uplinks_capture_and_domination_win_are_mirrored() {
    let mut w = world(1);
    let bot = w.roster.index("land/assault_bot").expect("assault bot");
    // Put seat 0 units on 4 of the 5 uplinks.
    for &idx in &[0usize, 1, 2, 3] {
        let pos = w.uplinks[idx].pos;
        w.spawn(PlayerId(0), bot, pos, false);
    }
    // During the 5-minute build grace period, Uplinks stay locked (no capture).
    for _ in 0..20 * TICKS_PER_SECOND {
        w.step();
    }
    assert!(
        w.uplinks.iter().all(|u| u.owner.is_none()),
        "uplinks must stay locked during grace period"
    );
    assert_eq!(w.domination_ticks, [0, 0]);
    // Once grace expires at 05:00, holding 4+ Uplinks captures in ~10s and wins
    // by domination after DOMINATION_TICKS (300s), plus grants metal income bonus.
    w.tick = vp_sim::GRACE_TICKS;
    for _ in 0..(vp_sim::DOMINATION_TICKS + 25 * TICKS_PER_SECOND) {
        w.step();
        if w.outcome.is_some() {
            break;
        }
    }
    assert_eq!(w.outcome, Some(vp_sim::Outcome::Win(PlayerId(0))));
    assert_eq!(w.win_reason, Some(vp_sim::WinReason::Domination));
}

#[test]
fn factories_keep_independent_rally_points_and_repeat_queues() {
    let mut w = world(1);
    let fac_def = w.roster.index("land/bot_factory").expect("bot factory");
    let bot_def = w.roster.index("land/assault_bot").expect("assault bot");
    let home = w.map.starts[0];
    let p1 = map::offset(home, Fixed::from_int(40), Fixed::ZERO);
    let p2 = map::offset(home, Fixed::from_int(-40), Fixed::ZERO);
    let f1 = w.spawn(PlayerId(0), fac_def, p1, false);
    let f2 = w.spawn(PlayerId(0), fac_def, p2, false);
    let r1 = map::offset(home, Fixed::from_int(80), Fixed::from_int(80));
    let r2 = map::offset(home, Fixed::from_int(-80), Fixed::from_int(-80));
    w.set_rally(f1, r1);
    w.set_rally(f2, r2);
    w.order_produce(f2, bot_def, 1).expect("queue on f2");
    w.order_repeat(f2, true).expect("repeat on f2");
    for _ in 0..10 * TICKS_PER_SECOND {
        w.step();
    }
    let spawned: Vec<_> = w
        .entities
        .iter()
        .filter(|e| e.def == bot_def && e.owner == PlayerId(0))
        .collect();
    assert!(
        spawned.len() >= 2,
        "repeat queue should produce multiple bots, got {}",
        spawned.len()
    );
    // All bots from f2 must head toward r2, not f1's rally r1!
    for u in spawned {
        if let Order::AttackMove(dest) = u.order {
            assert!(
                dest.dist2(r2) < dest.dist2(r1),
                "bot spawned from f2 went to f1's rally instead of f2's"
            );
        }
    }
}
