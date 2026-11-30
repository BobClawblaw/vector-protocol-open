//! `game-ai` plays from the doctrine: over the first ten minutes against
//! `bot-hard` it expands, builds factories, trains, sends platoons out, and
//! the simulation refuses few of its commands. Each decision repeats
//! exactly on the same text.

use vp_bots::bots;
use vp_protocol::{apply, drain_events, observe, render_text, text};
use vp_sim::{MatchConfig, PlayerId, Roster, TICKS_PER_SECOND, World};

fn roster() -> Roster {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/generated/roster.json"
    );
    Roster::from_json(&std::fs::read_to_string(path).expect("tracked roster.json"))
        .expect("roster parse")
}

#[test]
fn game_ai_plays_from_the_doctrine() {
    let mut w = World::new(
        &MatchConfig {
            seed: 3,
            players: 2,
        },
        roster(),
    );
    w.spawn_commanders("commanders/prime_chassis").expect("spawn");
    let seats = ["game-ai", "bot-hard"];
    let (mut commands, mut rejected, mut sent_out) = (0, 0, 0);
    while w.tick < 10 * 60 * TICKS_PER_SECOND && w.outcome.is_none() {
        let events = drain_events(&mut w);
        let mut orders = Vec::new();
        for (p, model) in seats.iter().enumerate() {
            let o = observe(&mut w, PlayerId(p as u8), &events);
            let seen = text::parse(&render_text(&o)).expect("observation parses");
            let d = bots::decide(model, &seen).expect("model plays");
            if p == 0 {
                let again = bots::decide(model, &seen).expect("model plays");
                assert_eq!(d.orders, again.orders, "game-ai repeats itself");
                commands += d.orders.commands.len();
                sent_out += d.thoughts.iter().filter(|t| t.contains("Platoon")).count();
            }
            orders.push(d.orders);
        }
        for (p, o) in orders.iter().enumerate() {
            let errors = apply(&mut w, PlayerId(p as u8), o);
            if p == 0 {
                for e in &errors {
                    eprintln!("t={} rejected: {e:?}", w.tick / TICKS_PER_SECOND);
                }
                rejected += errors.len();
            }
        }
        for _ in 0..10 * TICKS_PER_SECOND {
            w.step();
        }
    }
    let mine = |pred: &dyn Fn(&vp_sim::roster::UnitDef) -> bool| {
        w.entities
            .iter()
            .filter(|e| e.owner == PlayerId(0) && pred(&w.roster.units[e.def]))
            .count()
    };
    let extractors = mine(&|d| d.id.contains("metal_extractor"));
    let factories = mine(&|d| d.is_factory);
    let army = mine(&|d| !d.is_structure && !d.is_commander && !d.is_fabber);
    eprintln!(
        "game-ai at 10:00: {extractors} extractors, {factories} factories, {army} army, \
         {sent_out} platoons sent, {commands} commands, {rejected} rejected"
    );
    assert!(extractors >= 4, "expanded to {extractors} extractors");
    assert!(factories >= 1, "built {factories} factories");
    assert!(sent_out >= 1, "formed {sent_out} platoons");
    assert!(
        rejected * 10 <= commands,
        "{rejected} of {commands} commands rejected"
    );
}
