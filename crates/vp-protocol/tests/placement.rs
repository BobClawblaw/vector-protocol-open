use std::path::PathBuf;
use vp_protocol::{Command, Orders, apply, observe, to_lat_lon};
use vp_sim::PlayerId;
use vp_sim::fixed::Fixed;
use vp_sim::roster::Roster;
use vp_sim::sim::{MatchConfig, World};

fn roster() -> Roster {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/generated/roster.json");
    Roster::from_json(&std::fs::read_to_string(p).unwrap()).unwrap()
}

#[test]
fn non_extractors_nudge_off_metal_spots_so_extractors_never_overlap() {
    let mut w = World::new(&MatchConfig { seed: 15, players: 2 }, roster());
    w.spawn_commanders("commanders/prime_chassis").unwrap();
    for seat in [PlayerId(0), PlayerId(1)] {
        let obs = observe(&mut w, seat, &[]);
        let free_spot = obs
            .metal_spots
            .iter()
            .find(|s| !s.taken)
            .expect("free metal spot");
        let fabber = obs
            .own_units
            .iter()
            .find(|u| u.role == "fabber" || u.role == "commander")
            .expect("starter fabber or commander")
            .id;

        // Deliberately order an energy plant directly on the free metal spot,
        // followed by a metal extractor on that same metal spot.
        let orders = Orders {
            intent: "test metal spot protection".into(),
            note: String::new(),
            commands: vec![
                Command::Build {
                    fabber,
                    def: "land/energy_plant".into(),
                    lat: free_spot.lat,
                    lon: free_spot.lon,
                    replace: false,
                },
                Command::Build {
                    fabber,
                    def: "land/metal_extractor".into(),
                    lat: free_spot.lat,
                    lon: free_spot.lon,
                    replace: false,
                },
            ],
        };
        let errs = apply(&mut w, seat, &orders);
        assert!(
            errs.is_empty(),
            "seat {}: expected 0 errors, got {:?}",
            seat.0,
            errs
        );
    }
}

#[test]
fn blocked_metal_spots_are_hidden_from_observation() {
    let mut w = World::new(&MatchConfig { seed: 15, players: 2 }, roster());
    w.spawn_commanders("commanders/prime_chassis").unwrap();
    let me = PlayerId(0);
    let taken = w.taken_metal_spots();
    let spot_idx = (0..w.map.metal_spots.len())
        .find(|i| !taken.contains(i) && w.map.metal_spots[*i].pos.x > Fixed::ZERO)
        .expect("untaken metal spot in seat 0 half");
    let spot_pos = w.map.metal_spots[spot_idx].pos;
    let (slat, slon) = to_lat_lon(me, spot_pos);
    let (slat, slon) = ((slat * 10.0).round() as f32 / 10.0, (slon * 10.0).round() as f32 / 10.0);

    // Force-spawn a blocking energy plant directly onto that metal spot.
    let pg_def = w.roster.index("land/energy_plant").unwrap();
    w.spawn(PlayerId(1), pg_def, spot_pos, false);

    let obs = observe(&mut w, me, &[]);
    assert!(
        !obs.metal_spots
            .iter()
            .any(|s| !s.taken && (s.lat - slat).abs() < 0.05 && (s.lon - slon).abs() < 0.05),
        "blocked metal spot ({slat}, {slon}) should not be advertised as free"
    );
}

#[test]
fn overlapping_energy_plants_snap_cleanly_without_errors() {
    let mut w = World::new(&MatchConfig { seed: 15, players: 2 }, roster());
    w.spawn_commanders("commanders/prime_chassis").unwrap();
    let me = PlayerId(0);
    let obs = observe(&mut w, me, &[]);
    let fabber = obs
        .own_units
        .iter()
        .find(|u| u.role == "fabber" || u.role == "commander")
        .unwrap()
        .id;
    let &(lat, lon) = obs.clear_sites.first().expect("clear site");

    // Place a finished energy plant at (lat, lon), then queue 4 more at the
    // exact same coordinate — each should snap cleanly to an adjacent clear pad.
    let pg_def = w.roster.index("land/energy_plant").unwrap();
    w.spawn(me, pg_def, vp_protocol::from_lat_lon(me, lat, lon), false);

    let orders = Orders {
        intent: "stack energy plants".into(),
        note: String::new(),
        commands: (0..4)
            .map(|_| Command::Build {
                fabber,
                def: "land/energy_plant".into(),
                lat,
                lon,
                replace: false,
            })
            .collect(),
    };
    let errs = apply(&mut w, me, &orders);
    assert!(errs.is_empty(), "expected 0 overlap errors, got {errs:?}");
}

#[test]
fn any_fabber_or_commander_can_assist_t2_factory_and_untrained_error_is_actionable() {
    let mut w = World::new(&MatchConfig { seed: 15, players: 2 }, roster());
    w.spawn_commanders("commanders/prime_chassis").unwrap();
    let me = PlayerId(0);
    let obs = observe(&mut w, me, &[]);
    let cmd = obs.you.commander_id.expect("commander");
    let bot_fab = obs
        .own_units
        .iter()
        .find(|u| u.def == "land/fabrication_bot")
        .expect("starter bot fabber")
        .id;
    let &(lat, lon) = obs.clear_sites.first().expect("clear site");

    // Before owning a fabrication_vehicle, trying to start vehicle_factory_adv fails
    // with an actionable hint naming land/fabrication_vehicle.
    let errs = apply(
        &mut w,
        me,
        &Orders {
            intent: "try t2 vehicle without fab vehicle".into(),
            note: String::new(),
            commands: vec![Command::Build {
                fabber: bot_fab,
                def: "land/vehicle_factory_adv".into(),
                lat,
                lon,
                replace: false,
            }],
        },
    );
    assert_eq!(errs.len(), 1);
    assert!(
        errs[0].error.contains("land/fabrication_vehicle"),
        "expected hint naming land/fabrication_vehicle, got: {}",
        errs[0].error
    );

    // Spawn a fabrication_vehicle; now starting via bot_fab auto-delegates to
    // the fabrication_vehicle, AND Commander + bot_fab can assist the placed
    // foundation via BOTH resume and build!
    let veh_fab_def = w.roster.index("land/fabrication_vehicle").unwrap();
    let home = w.map.starts[0];
    w.spawn(me, veh_fab_def, home, false);

    let errs = apply(
        &mut w,
        me,
        &Orders {
            intent: "delegate start to veh fab".into(),
            note: String::new(),
            commands: vec![Command::Build {
                fabber: bot_fab,
                def: "land/vehicle_factory_adv".into(),
                lat,
                lon,
                replace: false,
            }],
        },
    );
    assert!(errs.is_empty(), "expected delegation to succeed, got {errs:?}");

    let fac_id = w
        .entities
        .iter()
        .find(|e| e.owner == me && w.roster.units[e.def].id == "land/vehicle_factory_adv")
        .expect("t2 vehicle factory foundation")
        .id;

    // Both Commander and bot_fab can now assist it via resume AND build-on-top!
    let errs = apply(
        &mut w,
        me,
        &Orders {
            intent: "assist t2 vehicle factory with cmd and bot fab".into(),
            note: String::new(),
            commands: vec![
                Command::Resume {
                    fabber: cmd,
                    target: fac_id,
                    replace: false,
                },
                Command::Resume {
                    fabber: bot_fab,
                    target: fac_id,
                    replace: false,
                },
                Command::Build {
                    fabber: cmd,
                    def: "land/vehicle_factory_adv".into(),
                    lat,
                    lon,
                    replace: false,
                },
            ],
        },
    );
    assert!(
        errs.is_empty(),
        "expected Commander & bot fabber assist to succeed, got {errs:?}"
    );
}

#[test]
fn dead_fabber_delegates_cleanly_or_reports_destroyed_never_not_yours() {
    let mut w = World::new(&MatchConfig { seed: 15, players: 2 }, roster());
    w.spawn_commanders("commanders/prime_chassis").unwrap();
    let me = PlayerId(0);
    let obs = observe(&mut w, me, &[]);
    let &(lat, lon) = obs.clear_sites.first().expect("clear site");

    // Stale/destroyed fabber ID #999999 delegates seamlessly to a live owned fabber!
    let errs = apply(
        &mut w,
        me,
        &Orders {
            intent: "build with dead fabber id".into(),
            note: String::new(),
            commands: vec![Command::Build {
                fabber: 999_999,
                def: "land/energy_plant".into(),
                lat,
                lon,
                replace: false,
            }],
        },
    );
    assert!(
        errs.is_empty(),
        "expected dead fabber to auto-delegate to live fabber, got {errs:?}"
    );

    // If NO eligible builder exists for a T2 factory and fabber ID is dead,
    // error clearly says "destroyed" (never the misleading "is not yours").
    let errs = apply(
        &mut w,
        me,
        &Orders {
            intent: "dead fabber with no eligible fallback".into(),
            note: String::new(),
            commands: vec![Command::Build {
                fabber: 999_999,
                def: "land/vehicle_factory_adv".into(),
                lat,
                lon,
                replace: false,
            }],
        },
    );
    assert_eq!(errs.len(), 1);
    assert!(
        errs[0].error.contains("destroyed"),
        "expected destroyed message, got: {}",
        errs[0].error
    );
    assert!(
        !errs[0].error.contains("is not yours"),
        "should never say 'is not yours' for destroyed fabber: {}",
        errs[0].error
    );
}

#[test]
fn center_origin_build_cancel_fabber_reclaim_null_and_group_aliases_work() {
    let mut w = World::new(&MatchConfig { seed: 15, players: 2 }, roster());
    w.spawn_commanders("commanders/prime_chassis").unwrap();
    // Advance past grace period so building at (0, 0) center is legal.
    w.tick = vp_sim::GRACE_TICKS + 1;
    let me = PlayerId(0);
    let obs = observe(&mut w, me, &[]);
    let cmd = obs.you.commander_id.expect("commander");
    let bot_fab = obs
        .own_units
        .iter()
        .find(|u| u.def == "land/fabrication_bot")
        .expect("bot fab")
        .id;
    let combat_id = obs
        .own_units
        .iter()
        .find(|u| u.role == "offense")
        .expect("combat unit")
        .id;

    // 1. Building directly at exact map center (0.0, 0.0) must NOT fail with "no position".
    let errs = apply(
        &mut w,
        me,
        &Orders {
            intent: "build at exact origin".into(),
            note: String::new(),
            commands: vec![Command::Build {
                fabber: bot_fab,
                def: "land/energy_plant".into(),
                lat: 0.0,
                lon: 0.0,
                replace: false,
            }],
        },
    );
    assert!(errs.is_empty(), "build at (0,0) failed: {errs:?}");

    // 2. Cancel on an owned fabber/commander clears its build queue without error.
    let errs = apply(
        &mut w,
        me,
        &Orders {
            intent: "cancel fabber queue".into(),
            note: String::new(),
            commands: vec![Command::Cancel { target: bot_fab }],
        },
    );
    assert!(errs.is_empty(), "cancel on fabber failed: {errs:?}");

    // 3. Parse tolerant: "finish" alias, null wreck/fabber on reclaim, integer bool on repeat.
    let raw = format!(
        r#"{{"intent":"ergonomics","commands":[
            {{"cmd":"reclaim","fabber":null,"wreck":null}},
            {{"cmd":"reclaim","fabber":{combat_id},"target":null}},
            {{"cmd":"repair","fabber":{combat_id},"target":null}},
            {{"cmd":"move_group","group":"all_land","lat":0.0,"lon":0.0,"attack_move":1}},
            {{"cmd":"move_group","group":"naval_combat","lat":0.0,"lon":0.0,"attack_move":true}},
            {{"cmd":"finish","fabber":{cmd},"target":99999}}
        ]}}"#
    );
    let (parsed, parse_errs) = Orders::parse_tolerant(&raw).unwrap();
    assert!(parse_errs.is_empty(), "unexpected parse errors: {parse_errs:?}");
    let errs = apply(&mut w, me, &parsed);
    assert!(errs.is_empty(), "unexpected apply errors: {errs:?}");

    // Unknown group name still returns an error!
    let errs = apply(
        &mut w,
        me,
        &Orders {
            intent: "bad group".into(),
            note: String::new(),
            commands: vec![Command::MoveGroup {
                group: "flying_unicorns".into(),
                lat: 0.0,
                lon: 0.0,
                attack_move: false,
            }],
        },
    );
    assert_eq!(errs.len(), 1);
}

#[test]
fn llm_json_sanitizer_repairs_bare_hashes_stray_quotes_and_plus_signs() {
    // Exact malformed JSON slips observed in live Ornith & Qwen38 matches:
    let ornith_reply = r#"{"intent":"build #58 and stop #37","commands":[{"cmd":"build","fabber":#68,"def":"land/metal_extractor","lat":0.0,"lon":+30.0,},{"cmd":"stop","ids":[#37,#39,#41]}]}"#;
    let (orders, errs) = Orders::parse_tolerant(ornith_reply).expect("should sanitize bare # and + and trailing comma");
    assert!(errs.is_empty(), "expected 0 parse errs, got {errs:?}");
    assert_eq!(orders.commands.len(), 2);
    assert_eq!(orders.intent, "build #58 and stop #37"); // strings preserved verbatim!

    let qwen_reply = r#"{"intent":"Hold Uplink #0","commands":[{"cmd":"move","ids":[67,90],"lat":1.0,"lon":2.0"},{"cmd":"move","ids":[69],"lat":0.0,"lon":-7.4"}]}"#;
    let (orders2, errs2) = Orders::parse_tolerant(qwen_reply).expect("should sanitize stray trailing quote after number");
    assert!(errs2.is_empty(), "expected 0 parse errs, got {errs2:?}");
    assert_eq!(orders2.commands.len(), 2);

    let unquoted_key = r#"{"intent":"flank","commands":[{"cmd":"move","ids":[496],"lat":10.0,lon:-20.0,"attack_move":true}]}"#;
    let (orders3, errs3) = Orders::parse_tolerant(unquoted_key).expect("should quote bare identifier key");
    assert!(errs3.is_empty(), "expected 0 parse errs, got {errs3:?}");
    assert_eq!(orders3.commands.len(), 1);
}

#[test]
fn free_metal_spots_listed_first_and_off_spot_extractor_snaps_to_nearest_free_deposit() {
    let mut w = World::new(&MatchConfig { seed: 27, players: 2 }, roster());
    w.spawn_commanders("commanders/prime_chassis").unwrap();
    let me = PlayerId(0);
    let obs = observe(&mut w, me, &[]);
    // Free spots must come before any taken spots.
    let first_taken = obs.metal_spots.iter().position(|s| s.taken).unwrap_or(obs.metal_spots.len());
    assert!(
        first_taken > 0 && obs.metal_spots[first_taken..].iter().all(|s| s.taken),
        "expected all free metal spots before taken spots"
    );
    let fabber = obs
        .own_units
        .iter()
        .find(|u| u.def == "land/fabrication_bot")
        .unwrap()
        .id;
    // Exact off-spot coordinate Ornith hallucinated in Seed 27: snaps cleanly to nearest free deposit!
    let errs = apply(
        &mut w,
        me,
        &Orders {
            intent: "build mex near free deposits".into(),
            note: String::new(),
            commands: vec![
                Command::Build {
                    fabber,
                    def: "land/metal_extractor".into(),
                    lat: 3.6,
                    lon: 60.2,
                    replace: false,
                },
                Command::Build {
                    fabber,
                    def: "land/metal_extractor".into(),
                    lat: -3.6,
                    lon: 60.2,
                    replace: false,
                },
            ],
        },
    );
    assert!(errs.is_empty(), "expected off-spot mex to snap cleanly, got {errs:?}");
}

#[test]
fn zombie_build_queue_pruned_and_cancel_clears_finished_factory_queue() {
    let mut w = World::new(&MatchConfig { seed: 41, players: 2 }, roster());
    w.spawn_commanders("commanders/prime_chassis").unwrap();
    let me = PlayerId(0);
    let obs = observe(&mut w, me, &[]);
    let fab = obs
        .own_units
        .iter()
        .find(|u| u.def == "land/fabrication_bot")
        .unwrap()
        .id;
    let factory = obs
        .own_structures
        .iter()
        .find(|u| u.def == "land/bot_factory")
        .unwrap()
        .id;

    // 1. Simulate zombie IDs (finished structures + nonexistent dead IDs) clogging a fabber's
    // build_queue to 12/12 (the exact Seed 41 DeepSeek fabber #36 bug).
    if let Some(e) = w.entities.iter_mut().find(|e| e.id == fab) {
        e.build_queue = vec![factory, 99901, 99902, 99903, 99904, 99905, 99906, 99907, 99908, 99909, 99910, 99911];
    }
    // observe() must report 0 live queued builds (not 12/12 FULL).
    let obs2 = observe(&mut w, me, &[]);
    let fab_view = obs2.own_units.iter().find(|u| u.id == fab).unwrap();
    assert_eq!(fab_view.build_queued, 0, "zombie IDs must not count toward bq N/12");

    // Building a new structure with that fabber must prune zombies and succeed with 0 errors.
    let errs = apply(
        &mut w,
        me,
        &Orders {
            intent: "build energy plant".into(),
            note: String::new(),
            commands: vec![Command::Build {
                fabber: fab,
                def: "land/energy_plant".into(),
                lat: 4.0,
                lon: 50.0,
                replace: false,
            }],
        },
    );
    assert!(errs.is_empty(), "build after zombie queue failed: {errs:?}");
    assert!(w.entity(fab).unwrap().build_queue.is_empty());

    // 2. Cancel on a finished factory must clear its production queue and repeat flag
    // (the exact Seed 43 GLM energy-crisis pause bug).
    let errs = apply(
        &mut w,
        me,
        &Orders {
            intent: "queue repeat bots".into(),
            note: String::new(),
            commands: vec![Command::Train {
                factory,
                def: "land/assault_bot".into(),
                count: 5,
                repeat: Some(true),
                replace: false,
            }],
        },
    );
    assert!(errs.is_empty(), "train failed: {errs:?}");
    assert!(!w.entity(factory).unwrap().queue.is_empty());
    assert!(w.entity(factory).unwrap().repeat_queue);

    let errs = apply(
        &mut w,
        me,
        &Orders {
            intent: "pause factory".into(),
            note: String::new(),
            commands: vec![Command::Cancel { target: factory }],
        },
    );
    assert!(errs.is_empty(), "cancel finished factory failed: {errs:?}");
    assert!(w.entity(factory).unwrap().queue.is_empty(), "factory queue must be cleared");
    assert!(!w.entity(factory).unwrap().repeat_queue, "factory repeat must be cleared");
}

#[test]
fn glm_real_json_slips_and_truncated_replies_salvage_cleanly() {
    // 1. Leading zero float ("lat":00.0) - Game 1 p0
    let s1 = r#"{"intent":"rally","commands":[{"cmd":"rally","factory":21,"lat":00.0,"lon":15.0},{"cmd":"rally","factory":23,"lat":-00.5,"lon":007.0}]}"#;
    let (o1, e1) = Orders::parse_tolerant(s1).expect("leading zeros should sanitize");
    assert!(e1.is_empty(), "unexpected errs: {e1:?}");
    assert_eq!(o1.commands.len(), 2);

    // 2. Shorthand {"guard","ids":[...]} omitting "cmd": - Game 2 p1
    let s2 = r#"{"intent":"guard","commands":[{"cmd":"guard","ids":[34],"target":20},{"guard","ids":[83,257],"target":24}]}"#;
    let (o2, e2) = Orders::parse_tolerant(s2).expect("missing cmd key should sanitize");
    assert!(e2.is_empty(), "unexpected errs: {e2:?}");
    assert_eq!(o2.commands.len(), 2);

    // 3. Garbled single command in array (Game 3 p0: "target":6 far,"target":679)
    let s3 = r#"{"intent":"push","note":"hold center","commands":[{"cmd":"resume","fabber":35,"target":679},{"cmd":"resume","fabber":108,"target":679},{"cmd":"resume","fabber":163,"target":6 far,"target":679}]}"#;
    let (o3, e3) = Orders::parse_tolerant(s3).expect("should salvage valid commands around garbled item");
    assert_eq!(o3.intent, "push");
    assert_eq!(o3.note, "hold center");
    assert_eq!(o3.commands.len(), 2);
    assert_eq!(e3.len(), 1);

    // 4. Truncated reply mid-command (Game 2 p1: {"command at EOF)
    let s4 = r#"{"intent":"rebuild","commands":[{"cmd":"build","fabber":145,"def":"land/metal_extractor","lat":-22.3,"lon":20.8},{"cmd":"build","fabber":2,"def":"land/energy_plant","lat":-13.2,"lon":46.7},{"command"#;
    let (o4, e4) = Orders::parse_tolerant(s4).expect("should salvage valid commands before truncation");
    assert_eq!(o4.commands.len(), 2);
    assert!(e4.is_empty(), "truncated tail should stop cleanly, got {e4:?}");

    // 5. Missing closing ]} (Game 3 p0)
    let s5 = r#"{"intent":"fix","commands":[{"cmd":"cancel","target":19},{"cmd":"resume","fabber":33,"target":679},{"cmd":"resume","fabber":108,"target":38}"#;
    let (o5, e5) = Orders::parse_tolerant(s5).expect("should salvage all 3 complete commands");
    assert_eq!(o5.commands.len(), 3);
    assert!(e5.is_empty());
}

#[test]
fn bench_v2_json_slips_resume_null_mobile_build_and_factory_hints_work() {
    // 1. Transposed `]}` / `]}` + `}` at end of reply (Ornith seed104-1v0 w3 & w14)
    let r1 = r#"{"intent":"push","note":"contest uplinks","commands":[{"cmd":"move_group","group":"idle_combat","lat":0.0,"lon":0.0,"attack_move":true]}}"#;
    let (o1, e1) = Orders::parse_tolerant(r1).expect("should fix transposed ]}}");
    assert!(e1.is_empty(), "expected 0 errs, got {e1:?}");
    assert_eq!(o1.commands.len(), 1);

    // 2. Stray `]` inside command objects + bare `#id` (Ornith seed105-0v1 w88 & seed108-0v1 w70)
    let r2 = r#"{"intent":"reclaim","commands":[{"cmd":"reclaim","fabber":#609,"wreck":#617]},{"cmd":"reclaim","fabber":#609,"wreck":#606]},{"cmd":"resume","fabber":#609,"target":#643},{"cmd":"move","ids":[#702],"lat":15.0,"lon":26.0,"attack_move":true}]}"#;
    let (o2, e2) = Orders::parse_tolerant(r2).expect("should fix stray ] inside objects");
    assert!(e2.is_empty(), "expected 0 errs, got {e2:?}");
    assert_eq!(o2.commands.len(), 4);

    let r3 = r#"{"intent":"rebuild","commands":[{"cmd":"train","factory":#21,"def":"land/aa_missile_vehicle","count":1,"repeat":false},{"cmd":"move_group","group":"idle_combat","lat":0.0,"lon":0.0,"attack_move":true]}"#;
    let (o3, e3) = Orders::parse_tolerant(r3).expect("should fix stray ] and dropped outer ]}");
    assert!(e3.is_empty(), "expected 0 errs, got {e3:?}");
    assert_eq!(o3.commands.len(), 2);

    // 3. Missing/misplaced closing quote on key before colon (Ornith seed102 w72, seed106 w38, seed107 w76, seed108 w29)
    let r4 = r#"{"intent":"push","commands":[{"cmd":"move","ids":[551,552],"lat":-21.0,"lon:0.0","attack_move":true},{"cmd":"move_group","group":"air_combat","lat":-28.0,"lon:-15.0","attack_move":true},{"cmd":"move","ids":[354,362],"lat":0.0,"lon:"-12.0","attack_move":true},{"cmd":"move_group","group":"all_combat","lat":-28.0,"lon:-8.0,"attack_move":true}]}"#;
    let (o4, e4) = Orders::parse_tolerant(r4).expect("should fix missing/misplaced quote before colon");
    assert!(e4.is_empty(), "expected 0 errs, got {e4:?}");
    assert_eq!(o4.commands.len(), 4);

    // 4. Stringified float coordinate (Ornith seed102-0v1 w2)
    let r5 = r#"{"intent":"mex","commands":[{"cmd":"build","fabber":35,"def":"land/metal_extractor","lat":"-26.1","lon":42.8}]}"#;
    let (o5, e5) = Orders::parse_tolerant(r5).expect("should coerce stringified float");
    assert!(e5.is_empty(), "expected 0 errs, got {e5:?}");
    assert_eq!(o5.commands.len(), 1);

    // 5. Bare `"#id"` sequence inside move object (Ornith seed104-1v0 w16)
    let r6 = r##"{"intent":"flank","commands":[{"cmd":"move","#46","#48","#52","lat":-28.0,"lon":-4.0,"attack_move":true}]}"##;
    let (o6, e6) = Orders::parse_tolerant(r6).expect("should convert bare #id list into ids array");
    assert!(e6.is_empty(), "expected 0 errs, got {e6:?}");
    assert_eq!(
        o6.commands[0],
        Command::Move {
            ids: vec![46, 48, 52],
            lat: -28.0,
            lon: -4.0,
            attack_move: true,
        }
    );

    // 6. Real sim checks: resume with target:null, mobile-unit build without lat/lon, and clean factory hint
    let mut w = World::new(&MatchConfig { seed: 106, players: 2 }, roster());
    w.spawn_commanders("commanders/prime_chassis").unwrap();
    let me = PlayerId(0);
    let obs = observe(&mut w, me, &[]);
    let fab_ids: Vec<u32> = obs
        .own_units
        .iter()
        .filter(|u| u.def == "land/fabrication_bot")
        .map(|u| u.id)
        .collect();
    let cmd_id = obs.you.commander_id.unwrap();
    let bot_fac = obs
        .own_structures
        .iter()
        .find(|u| u.def == "land/bot_factory")
        .unwrap()
        .id;
    let veh_fac = obs
        .own_structures
        .iter()
        .find(|u| u.def == "land/vehicle_factory")
        .unwrap()
        .id;

    // Queue T2 bot factory, assist with target:null in the same turn, and build a mobile fabber without lat/lon.
    let turn = format!(
        r#"{{"intent":"t2 + assist + fabber","commands":[{{"cmd":"build","fabber":{},"def":"land/bot_factory_adv","lat":4.0,"lon":50.0}},{{"cmd":"resume","fabber":{},"target":null}},{{"cmd":"build","fabber":{},"def":"land/fabrication_bot"}}]}}"#,
        fab_ids[0], cmd_id, fab_ids[0]
    );
    let (parsed, parse_errs) = Orders::parse_tolerant(&turn).unwrap();
    assert!(parse_errs.is_empty(), "parse_errs: {parse_errs:?}");
    let errs = apply(&mut w, me, &parsed);
    assert!(errs.is_empty(), "apply errs: {errs:?}");
    assert!(!w.entity(bot_fac).unwrap().queue.is_empty(), "mobile build should delegate to bot_factory");

    // Structure build without lat/lon must still be rejected cleanly (not placed at 0,0).
    let bad_struct = format!(
        r#"{{"intent":"bad","commands":[{{"cmd":"build","fabber":{},"def":"land/energy_plant"}}]}}"#,
        fab_ids[0]
    );
    let (parsed_bad, _) = Orders::parse_tolerant(&bad_struct).unwrap();
    let errs = apply(&mut w, me, &parsed_bad);
    assert_eq!(errs.len(), 1);
    assert!(errs[0].error.contains("requires numeric lat and lon"), "{errs:?}");

    // Factory tier hint must name land/vehicle_factory_adv (never anti_nuke_launcher / nuke_launcher).
    let errs = apply(
        &mut w,
        me,
        &Orders {
            intent: "t2 tank on t1 fac".into(),
            note: String::new(),
            commands: vec![Command::Train {
                factory: veh_fac,
                def: "land/tank_heavy_armor".into(),
                count: 1,
                repeat: None,
                replace: false,
            }],
        },
    );
    assert_eq!(errs.len(), 1);
    assert!(
        errs[0].error.contains("land/vehicle_factory_adv"),
        "expected vehicle_factory_adv hint, got: {}",
        errs[0].error
    );
    assert!(
        !errs[0].error.contains("nuke_launcher") && !errs[0].error.contains("anti_nuke"),
        "hint must not suggest silos: {}",
        errs[0].error
    );
}
