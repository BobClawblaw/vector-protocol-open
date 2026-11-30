//! Fairness: identical bots on both seats must play mirror-image matches.
//! The planet is symmetric under a half-turn about its polar axis, so every
//! unit of player 1 should sit at the mirror of its player-0 twin, tick for tick.

use vp_sim::bot::{self, ScriptedBot};
use vp_sim::map::mirror;
use vp_sim::sim::Order;
use vp_sim::{MatchConfig, PlayerId, Roster, TICKS_PER_SECOND, V3, World};

const WINDOW_TICKS: u32 = 10 * TICKS_PER_SECOND;

fn roster() -> Roster {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/generated/roster.json"
    );
    Roster::from_json(&std::fs::read_to_string(path).expect("tracked roster.json"))
        .expect("roster parse")
}

/// One side's units in player 0's frame: (def, position, hp, under
/// construction, order kind and order destination).
type Row = (usize, [i64; 3], i64, bool, u8, [i64; 3]);

fn side(w: &World, owner: u8) -> Vec<Row> {
    let raw = |p: V3| [p.x.raw(), p.y.raw(), p.z.raw()];
    let mut v: Vec<_> = w
        .entities
        .iter()
        .filter(|e| e.owner == PlayerId(owner))
        .map(|e| {
            let frame = |p: V3| if owner == 0 { p } else { mirror(p) };
            let (kind, dest) = match e.order {
                Order::Idle => (0, V3::ZERO),
                Order::MoveTo(p) => (1, frame(p)),
                Order::AttackMove(p) => (2, frame(p)),
                Order::Attack(_) => (3, V3::ZERO),
                Order::Build(_) => (4, V3::ZERO),
                Order::Repair(_) => (5, V3::ZERO),
                Order::Reclaim(_) => (6, V3::ZERO),
                Order::Guard(_) => (7, V3::ZERO),
                Order::Patrol(_, p) => (8, frame(p)),
                Order::AirliftLoad(_, p) => (9, frame(p)),
                Order::AirliftDrop(p) => (10, frame(p)),
            };
            (
                e.def,
                raw(frame(e.pos)),
                e.hp.raw(),
                e.under_construction,
                kind,
                raw(dest),
            )
        })
        .collect();
    v.sort();
    v
}

/// Plays a mirrored match and returns the first checked tick where the sides differ.
fn first_asymmetry(seed: u64, skill: u8, ticks: u32) -> Option<(u32, String)> {
    let mut w = World::new(&MatchConfig { seed, players: 2 }, roster());
    w.spawn_commanders("commanders/prime_chassis").expect("spawn");
    let mut bots = [
        ScriptedBot::new(PlayerId(0), skill),
        ScriptedBot::new(PlayerId(1), skill),
    ];
    while w.tick < ticks && w.outcome.is_none() {
        if w.tick.is_multiple_of(WINDOW_TICKS) {
            bot::take_turns(&mut w, &mut bots);
        }
        w.step();
        // Once a game second keeps the test quick; a split never heals.
        if !w.tick.is_multiple_of(TICKS_PER_SECOND) && w.outcome.is_none() {
            continue;
        }
        let (a, b) = (side(&w, 0), side(&w, 1));
        let (pa, pb) = (&w.players[0], &w.players[1]);
        if a != b || pa.metal != pb.metal || pa.value_destroyed != pb.value_destroyed {
            let first = a.iter().zip(&b).find(|(x, y)| x != y);
            return Some((
                w.tick,
                format!(
                    "units {} vs {}, first differing {:?}, metal {:?} vs {:?}",
                    a.len(),
                    b.len(),
                    first,
                    pa.metal,
                    pb.metal
                ),
            ));
        }
    }
    None
}

fn assert_mirrored(seeds: std::ops::RangeInclusive<u64>, ticks: u32) {
    for skill in [0, 1] {
        for seed in seeds.clone() {
            if let Some((tick, why)) = first_asymmetry(seed, skill, ticks) {
                panic!("skill {skill} seed {seed}: sides diverge at tick {tick}: {why}");
            }
        }
    }
}

#[test]
fn mirrored_bots_play_mirrored_openings() {
    // The first ten minutes: openings, expansion and the first waves.
    assert_mirrored(1..=2, 10 * 60 * TICKS_PER_SECOND);
}

/// Whole matches; slow outside release builds:
/// `cargo test --release -p vp-sim --test mirror -- --ignored`
#[test]
#[ignore]
fn mirrored_bots_play_mirrored_matches() {
    assert_mirrored(1..=4, vp_sim::MAX_TICKS);
}
