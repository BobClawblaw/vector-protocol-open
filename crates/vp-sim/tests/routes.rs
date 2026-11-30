//! Route finding: land units walk round rock (and, unless amphibious, lakes)
//! to reach the far side, and the two seats' trips stay exact mirror images.

use vp_sim::map::{self, Medium, Terrain, mirror};
use vp_sim::nav;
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

/// Points on opposite sides of a feature, `gap` beyond its edge.
fn across(centre: V3, radius: Fixed, gap: i32) -> (V3, V3) {
    let (east, _) = map::frame(centre);
    let d = radius + Fixed::from_int(gap);
    (
        map::surface(centre + east * d),
        map::surface(centre - east * d),
    )
}

#[test]
fn bots_walk_round_lakes_and_rock() {
    let mut trips = 0;
    // a land-only bot, and an amphibious one that may wade through lakes
    for (unit, seed) in [1, 2, 3]
        .into_iter()
        .flat_map(|s| [("land/bot_grenadier", s), ("land/assault_bot", s)])
    {
        let w0 = World::new(&MatchConfig { seed, players: 2 }, roster());
        let bot = w0.roster.index(unit).expect(unit);
        let (r, medium) = (w0.roster.units[bot].radius, w0.roster.units[bot].medium);
        for f in w0
            .map
            .features
            .iter()
            .filter(|f| f.centre.x.raw() > 0)
            .take(8)
        {
            let (a, b) = across(f.centre, f.radius, 12);
            let m = &w0.map;
            if !m.clear_for(a, r, medium) || !m.clear_for(b, r, medium) {
                continue;
            }
            // where the feature blocks this unit, only a route gets there
            let blocks = f.kind == Terrain::Cliff || medium == Medium::Land;
            assert!(!blocks || !nav::line_clear(m, a, b, r, medium, &[]));
            let mut w = World::new(&MatchConfig { seed, players: 2 }, roster());
            // Test full-planet pathfinding past the opening 5-minute grace barrier.
            w.tick = vp_sim::GRACE_TICKS;
            // commanders keep the match running (no elimination)
            w.spawn_commanders("commanders/prime_chassis").expect("spawn");
            let ids = [
                w.spawn(PlayerId(0), bot, a, false),
                w.spawn(PlayerId(1), bot, mirror(a), false),
            ];
            w.order_move(&ids[..1], b, false);
            w.order_move(&ids[1..], mirror(b), false);
            let kind = if f.kind == Terrain::Water {
                "lake"
            } else {
                "rock"
            };
            for tick in 0..240 * TICKS_PER_SECOND {
                w.step();
                let (p0, p1) = (w.entity(ids[0]).unwrap(), w.entity(ids[1]).unwrap());
                assert_eq!(
                    mirror(p0.pos),
                    p1.pos,
                    "{unit} seed {seed} {kind}: seats split at tick {tick}"
                );
                assert!(
                    m.walkable(p0.pos, medium),
                    "{unit} seed {seed} {kind}: walked into it at tick {tick}"
                );
                assert!(w.outcome.is_none(), "seed {seed}: the match ended");
                if matches!(p0.order, Order::Idle) {
                    break;
                }
            }
            let end = w.entity(ids[0]).unwrap().pos;
            let miss = end.dist2(b).sqrt();
            assert!(
                miss <= Fixed::from_int(4),
                "{unit} seed {seed} {kind} r={}: stopped {} short of the far side",
                f.radius.to_f64(),
                miss.to_f64()
            );
            trips += 1;
        }
    }
    assert!(trips >= 20, "only {trips} trips were checked");
}
