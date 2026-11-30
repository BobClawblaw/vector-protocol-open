//! The observation text reads back exactly: everything a program behind a
//! chat endpoint needs survives `render_text` -> `text::parse`, at the
//! precision the text prints.

use vp_protocol::{Observation, UnitView, drain_events, observe, render_text, text};
use vp_sim::bot::{self, ScriptedBot};
use vp_sim::{MatchConfig, PlayerId, Roster, TICKS_PER_SECOND, World};

fn roster() -> Roster {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/generated/roster.json"
    );
    Roster::from_json(&std::fs::read_to_string(path).expect("tracked roster.json"))
        .expect("roster parse")
}

fn close(a: f32, b: f32, places: i32) -> bool {
    (a - b).abs() <= 0.5 * 10f32.powi(-places) + 1e-3
}

/// `kind`: 0 own unit, 1 own structure, 2 enemy (whose queue is not shown).
fn same_entity(u: &UnitView, e: &text::Entity, kind: u8) {
    let ctx = format!("#{}", u.id);
    assert_eq!(
        (e.id, &e.def, &e.name, &e.role),
        (u.id, &u.def, &u.name, &u.role),
        "{ctx}"
    );
    assert!(
        close(e.lat, u.lat, 1) && close(e.lon, u.lon, 1),
        "{ctx} position"
    );
    assert!(close(e.hp_pct, u.hp_pct, 0), "{ctx} hp");
    if kind == 2 {
        assert!(
            e.order.is_empty() && e.order_to.is_none(),
            "{ctx}: an enemy's orders show"
        );
    } else {
        assert_eq!(e.order, u.order, "{ctx} order");
        assert_eq!(e.order_to, u.order_to, "{ctx} order destination");
        assert_eq!(e.order_target, u.order_target, "{ctx} order target");
    }
    assert!(
        close(e.dps, u.dps, 0) && close(e.range, u.range, 0),
        "{ctx} weapons"
    );
    if kind == 0 {
        assert_eq!(e.hits, u.hits, "{ctx} hits");
        assert_eq!(e.moves_in, u.moves_in, "{ctx} moves");
        assert_eq!(
            e.build_range.is_some(),
            u.build_range.is_some(),
            "{ctx} build range"
        );
        assert_eq!(e.build_queued, u.build_queued, "{ctx} build_queued");
        assert_eq!(e.stance, u.stance, "{ctx} stance");
    } else if kind == 1 {
        assert_eq!(e.building, u.under_construction, "{ctx} building");
        assert_eq!(e.assigned_builder, u.assigned_builder, "{ctx} assigned");
        assert_eq!(e.queued, u.queued, "{ctx} queue");
        assert_eq!(e.repeat_queue, u.repeat_queue, "{ctx} repeat");
    }
}

fn check(o: &Observation) {
    let text = render_text(o) + "\nYOUR LAST NOTE: test note\n";
    let s = text::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(s.tick, o.tick);
    assert!(close(s.metal, o.you.metal, 0) && close(s.energy, o.you.energy, 0));
    assert!(close(s.metal_income, o.you.metal_income_per_s, 1));
    assert!(close(s.metal_demand, o.you.metal_demand_per_s, 1));
    assert_eq!(s.commander, o.you.commander_id);
    assert!(close(s.units_per_degree, o.units_per_degree, 1));
    assert_eq!(s.sectors, o.sectors);
    assert_eq!(s.uplinks.len(), o.uplinks.len());
    for (a, b) in s.uplinks.iter().zip(&o.uplinks) {
        assert_eq!((a.index, a.owner.as_str(), a.control_pct), (b.index, b.owner, b.control_pct));
        assert!(close(a.lat, b.lat, 1) && close(a.lon, b.lon, 1));
    }
    assert_eq!(s.metal_spots.len(), o.metal_spots.len());
    for (a, b) in s.metal_spots.iter().zip(&o.metal_spots) {
        assert!(close(a.0, b.lat, 1) && close(a.1, b.lon, 1) && a.2 == b.taken);
    }
    assert_eq!(s.clear_sites.len(), o.clear_sites.len());
    assert_eq!(s.units.len(), o.own_units.len());
    for (e, u) in s.units.iter().zip(&o.own_units) {
        same_entity(u, e, 0);
    }
    assert_eq!(s.structures.len(), o.own_structures.len());
    for (e, u) in s.structures.iter().zip(&o.own_structures) {
        same_entity(u, e, 1);
    }
    assert_eq!(s.enemies.len(), o.known_enemy.len());
    for (e, u) in s.enemies.iter().zip(&o.known_enemy) {
        same_entity(u, e, 2);
    }
    assert_eq!(s.buildable.len(), o.buildable.len());
    for (b, v) in s.buildable.iter().zip(&o.buildable) {
        assert_eq!((&b.def, &b.role, &b.builders), (&v.def, &v.role, &v.builders));
        assert!(close(b.cost, v.cost, 0));
        assert_eq!(b.site.as_deref(), v.site);
    }
    assert_eq!(s.events, o.events);
    assert_eq!(s.rejected, o.command_errors);
}

#[test]
fn observation_text_reads_back() {
    let mut w = World::new(
        &MatchConfig {
            seed: 2,
            players: 2,
        },
        roster(),
    );
    w.spawn_commanders("commanders/prime_chassis").expect("spawn");
    let mut bots = [
        ScriptedBot::new(PlayerId(0), 0),
        ScriptedBot::new(PlayerId(1), 1),
    ];
    let mut checked = 0;
    let mut saw = [false; 4]; // structures, queues, move orders, enemies
    while w.tick < 20 * 60 * TICKS_PER_SECOND && w.outcome.is_none() {
        if w.tick.is_multiple_of(10 * TICKS_PER_SECOND) {
            bot::take_turns(&mut w, &mut bots);
        }
        w.step();
        if w.tick % (20 * TICKS_PER_SECOND) == 1 {
            let events = drain_events(&mut w);
            for p in 0..2 {
                let o = observe(&mut w, PlayerId(p), &events);
                saw[0] |= !o.own_structures.is_empty();
                saw[1] |= o.own_structures.iter().any(|s| s.queued > 0);
                saw[2] |= o.own_units.iter().any(|u| u.order_to.is_some());
                saw[3] |= !o.known_enemy.is_empty();
                check(&o);
                checked += 1;
            }
        }
    }
    assert!(checked >= 10, "only {checked} observations checked");
    assert_eq!(saw, [true; 4], "structures, queues, move orders, enemies");
}

#[test]
fn text_without_an_observation_is_refused() {
    assert!(text::parse("hello").is_err());
}

/// Fabbers queue multiple builds in one turn; explicit `replace: true` leaves
/// the first foundation abandoned (visible as `unfinished abandoned`) and
/// `resume` or `cancel` handles it cleanly.
#[test]
fn fabber_queues_and_abandoned_foundations_roundtrip() {
    let mut w = World::new(
        &MatchConfig {
            seed: 3,
            players: 2,
        },
        roster(),
    );
    w.spawn_commanders("commanders/prime_chassis").expect("spawn");
    for seat in 0..2u8 {
        let me = PlayerId(seat);
        let c = w.players[seat as usize].commander.unwrap();
        // Queue TWO energy plants in ONE reply — both must be accepted!
        let two: vp_protocol::Orders = serde_json::from_str(&format!(
            r#"{{"commands":[{{"cmd":"build","fabber":{c},"def":"energy_plant","lat":2.5,"lon":52.0}},{{"cmd":"build","fabber":{c},"def":"energy_plant","lat":-2.5,"lon":52.0}}]}}"#
        ))
        .unwrap();
        assert!(vp_protocol::apply(&mut w, me, &two).is_empty());
        let o = observe(&mut w, me, &[]);
        let seen = text::parse(&render_text(&o)).expect("parse");
        let cmdr = seen.units.iter().find(|u| u.id == c).unwrap();
        assert_eq!(cmdr.build_queued, 1);
        // Both foundations should show `assigned_builder = Some(c)` (not abandoned!).
        assert!(
            seen.structures
                .iter()
                .filter(|s| s.building)
                .all(|s| s.assigned_builder == Some(c))
        );
        // Stopping abandons them; observation reflects `assigned_builder == None`.
        let stop: vp_protocol::Orders = serde_json::from_str(&format!(
            r#"{{"commands":[{{"cmd":"stop","ids":[{c}]}}]}}"#
        ))
        .unwrap();
        assert!(vp_protocol::apply(&mut w, me, &stop).is_empty());
        let o = observe(&mut w, me, &[]);
        let seen = text::parse(&render_text(&o)).expect("parse");
        let first = seen
            .structures
            .iter()
            .find(|e| e.building && e.assigned_builder.is_none())
            .expect("abandoned plant");
        // Resume sends commander back to it.
        let resume: vp_protocol::Orders = serde_json::from_str(&format!(
            r#"{{"commands":[{{"cmd":"resume","fabber":{c},"target":{}}}]}}"#,
            first.id
        ))
        .unwrap();
        assert!(vp_protocol::apply(&mut w, me, &resume).is_empty());
        assert!(
            matches!(w.entity(c).unwrap().order, vp_sim::sim::Order::Build(id) if id == first.id)
        );
        // Cancel removes the other abandoned foundation.
        let other = seen
            .structures
            .iter()
            .find(|e| e.building && e.id != first.id)
            .expect("second plant");
        let cancel: vp_protocol::Orders = serde_json::from_str(&format!(
            r#"{{"commands":[{{"cmd":"cancel","target":{}}}]}}"#,
            other.id
        ))
        .unwrap();
        assert!(vp_protocol::apply(&mut w, me, &cancel).is_empty());
        assert!(w.entity(other.id).is_none());
    }
}
