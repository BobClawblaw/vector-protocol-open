//! The cap score: a kill earns its cost, except within `HOME_RADIUS` of the
//! killer's own start, so a side that only defends at home cannot win on
//! score. Both seats alike.

use vp_sim::map::{self, mirror};
use vp_sim::sim::HOME_RADIUS;
use vp_sim::{Fixed, MatchConfig, PlayerId, Roster, V3, World};

fn roster() -> Roster {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/generated/roster.json"
    );
    Roster::from_json(&std::fs::read_to_string(path).expect("tracked roster.json"))
        .expect("roster parse")
}

/// Kills a fresh `owner` bot at `pos` and returns what each seat was credited.
fn credit_for_kill(owner: u8, pos: V3) -> [Fixed; 2] {
    let mut w = World::new(&MatchConfig { seed: 1, players: 2 }, roster());
    w.spawn_commanders("commanders/prime_chassis").expect("spawn");
    let bot = w.roster.index("land/assault_bot").expect("assault bot");
    let id = w.spawn(PlayerId(owner), bot, pos, false);
    w.entities.iter_mut().find(|e| e.id == id).unwrap().hp = Fixed::ZERO;
    w.step();
    assert!(w.entity(id).is_none(), "the bot died");
    [w.players[0].value_destroyed, w.players[1].value_destroyed]
}

#[test]
fn kills_at_your_own_home_earn_nothing() {
    let w = World::new(&MatchConfig { seed: 1, players: 2 }, roster());
    let cost = w.roster.units[w.roster.index("land/assault_bot").unwrap()].cost;
    let home = w.map.starts[0];
    let near = map::offset(home, Fixed::from_int(HOME_RADIUS - 60), Fixed::ZERO);
    let far = map::offset(home, Fixed::from_int(HOME_RADIUS + 60), Fixed::ZERO);
    for killer in 0..2u8 {
        let flip = |p: V3| if killer == 0 { p } else { mirror(p) };
        let (k, victim) = (killer as usize, 1 - killer);
        // an enemy dying at the killer's home earns the killer nothing...
        let c = credit_for_kill(victim, flip(near));
        assert_eq!(c, [Fixed::ZERO; 2], "killer {killer}: near home");
        // ...and just outside it earns the full cost
        let c = credit_for_kill(victim, flip(far));
        assert_eq!(c[k], cost, "killer {killer}: outside home");
        assert_eq!(c[1 - k], Fixed::ZERO);
    }
}
