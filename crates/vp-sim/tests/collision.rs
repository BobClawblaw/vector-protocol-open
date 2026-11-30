//! Bodies stay apart: structures never overlap each other, land units never
//! stand inside a structure or anywhere their medium forbids, and
//! ground units do not pile onto one another.

use vp_sim::bot::{self, ScriptedBot};
use vp_sim::map::Medium;
use vp_sim::{Fixed, MatchConfig, PlayerId, Roster, TICKS_PER_SECOND, World};

const WINDOW_TICKS: u32 = 10 * TICKS_PER_SECOND;

fn roster() -> Roster {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/generated/roster.json"
    );
    Roster::from_json(&std::fs::read_to_string(path).expect("tracked roster.json"))
        .expect("roster parse")
}

/// The first collision rule broken at a checked second, if any.
fn first_violation(w: &World) -> Option<String> {
    let def = |i: usize| &w.roster.units[w.entities[i].def];
    // a tick's movement and one separation push are the slack allowed
    let slack =
        |i: usize| def(i).speed.div(Fixed::from_int(TICKS_PER_SECOND as i32)) * Fixed::from_int(2);
    for i in 0..w.entities.len() {
        let (a, da) = (&w.entities[i], def(i));
        if da.medium == Medium::Free {
            continue;
        }
        if da.is_structure {
            for j in i + 1..w.entities.len() {
                let (b, db) = (&w.entities[j], def(j));
                let min = da.footprint + db.footprint;
                if db.is_structure && a.pos.dist2(b.pos) < min * min {
                    return Some(format!("structures {} and {} overlap", da.id, db.id));
                }
            }
            continue;
        }
        if !w.map.walkable(a.pos, da.medium) {
            return Some(format!("{} {} stands in rock or water", da.id, a.id));
        }
        for (j, b) in w.entities.iter().enumerate() {
            let db = def(j);
            if j == i || db.medium == Medium::Free || (!db.is_structure && b.id < a.id) {
                continue;
            }
            // a foundation laid over a unit: the unit may still walk out
            if db.is_structure && b.under_construction {
                continue;
            }
            let min = da.footprint + db.footprint;
            // moving bodies may press together, but never stack
            let inside = if db.is_structure {
                min - slack(i)
            } else {
                min.div(Fixed::from_int(2))
            };
            if a.pos.dist2(b.pos) < inside * inside {
                return Some(format!(
                    "{} {} is inside {} {} ({} apart)",
                    da.id,
                    a.id,
                    db.id,
                    b.id,
                    a.pos.dist2(b.pos).sqrt().to_f64()
                ));
            }
        }
    }
    None
}

#[test]
fn bodies_stay_apart() {
    for seed in 1..=2 {
        let mut w = World::new(&MatchConfig { seed, players: 2 }, roster());
        w.spawn_commanders("commanders/prime_chassis").expect("spawn");
        let mut bots = [
            ScriptedBot::new(PlayerId(0), 1),
            ScriptedBot::new(PlayerId(1), 1),
        ];
        while w.tick < 10 * 60 * TICKS_PER_SECOND && w.outcome.is_none() {
            if w.tick.is_multiple_of(WINDOW_TICKS) {
                bot::take_turns(&mut w, &mut bots);
            }
            w.step();
            if w.tick.is_multiple_of(TICKS_PER_SECOND)
                && let Some(why) = first_violation(&w)
            {
                panic!("seed {seed} at {}s: {why}", w.tick / TICKS_PER_SECOND);
            }
        }
        let structures = w
            .entities
            .iter()
            .filter(|e| w.roster.units[e.def].is_structure)
            .count();
        assert!(
            structures >= 6,
            "seed {seed}: the bots only placed {structures} structures"
        );
    }
}
