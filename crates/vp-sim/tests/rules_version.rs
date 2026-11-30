//! Replays refuse any rules version but their own, so a change to how
//! matches play out must bump `RULES_VERSION`. This pins the version to the
//! checksum of a fixed scripted match: when the checksum moves, bump the
//! version and update the pin together.

use vp_sim::bot::{self, ScriptedBot};
use vp_sim::{MatchConfig, PlayerId, RULES_VERSION, Roster, TICKS_PER_SECOND, World};

const WINDOW_TICKS: u32 = 10 * TICKS_PER_SECOND;

/// (rules version, checksum after ten minutes of seed 3, skill 0 vs skill 1).
const PINNED: (u32, u64) = (13, 0x3d659aed6bfaa4b1);

fn roster() -> Roster {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/generated/roster.json"
    );
    Roster::from_json(&std::fs::read_to_string(path).expect("tracked roster.json"))
        .expect("roster parse")
}

#[test]
fn rules_version_matches_behaviour() {
    let mut w = World::new(
        &MatchConfig {
            seed: 3,
            players: 2,
        },
        roster(),
    );
    w.spawn_commanders("commanders/prime_chassis").expect("spawn");
    let mut bots = [
        ScriptedBot::new(PlayerId(0), 0),
        ScriptedBot::new(PlayerId(1), 1),
    ];
    while w.tick < 10 * 60 * TICKS_PER_SECOND && w.outcome.is_none() {
        if w.tick.is_multiple_of(WINDOW_TICKS) {
            bot::take_turns(&mut w, &mut bots);
        }
        w.step();
    }
    let got = (RULES_VERSION, w.checksum());
    assert_eq!(
        got, PINNED,
        "the match now plays out differently (checksum {:016x}): if that is intended, \
         bump vp_sim::RULES_VERSION and set PINNED to (that version, 0x{:016x})",
        got.1, got.1
    );
}
