//! Headless match runner and benchmark harness.
//!
//! Two agents play a full match from a seed. Every seat is an OpenAI-compatible
//! chat endpoint named in the cluster config: a language model, or the
//! baseline bots served by `vp-botd`. Each window both seats get the same kind
//! of prompt (their own fog-of-war observation as text) and reply with one
//! `Orders` document.

use std::io::Write;
use std::time::{Duration, Instant};
use vp_protocol::{Orders, apply, drain_events, observe};
use vp_sim::{MatchConfig, PlayerId, Roster, TICKS_PER_SECOND, World};

mod cluster;
mod console;
mod llm;
mod tournament;

use vp_protocol::replay;

use replay::{EndRecord, Header, Recorder, ReplayLog, Seat, WindowRecord};

/// Default decision window: 10 s of game time (design allows 5–20 s).
const DEFAULT_WINDOW_S: u32 = 10;

/// Load the roster and the digest of its file, which replay logs record.
fn load_roster() -> (Roster, String) {
    let path = std::env::var("VP_ROSTER").unwrap_or_else(|_| {
        let rel = std::path::PathBuf::from("assets/generated/roster.json");
        if rel.is_file() {
            return rel.to_string_lossy().to_string();
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            for candidate in [
                dir.join("assets/generated/roster.json"),
                dir.parent()
                    .map(|p| p.join("Resources/assets/generated/roster.json"))
                    .unwrap_or_default(),
            ] {
                if candidate.is_file() {
                    return candidate.to_string_lossy().to_string();
                }
            }
        }
        rel.to_string_lossy().to_string()
    });
    let json = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "cannot read roster at {path}: {e}\nrun: cargo run --release -p vp-forge"
        )
    });
    (
        Roster::from_json(&json).expect("roster parse"),
        replay::roster_hash(&json),
    )
}

enum Agent {
    /// A chat endpoint (a model or a baseline bot).
    Llm(llm::LlmAgent),
    /// Plays back a fixed list of per-window orders (index = window - 1).
    Recorded(Vec<Option<Orders>>),
}

/// The console a seat writes to: a live agent owns its own (it streams into
/// it); a recorded seat's is kept by the match.
fn console_of<'a>(
    agent: &'a mut Agent,
    own: &'a mut Option<console::Console>,
) -> Option<&'a mut console::Console> {
    match agent {
        Agent::Llm(a) => a.console.as_mut(),
        _ => own.as_mut(),
    }
}

/// Game time as m:ss.
fn clock(tick: u32) -> String {
    let s = tick / TICKS_PER_SECOND;
    format!("{}:{:02}", s / 60, s % 60)
}

fn make_agent(
    spec: &AgentSpec,
    cfg: &cluster::ClusterConfig,
    window_s: u32,
) -> Result<Agent, String> {
    Ok(Agent::Llm(llm::LlmAgent::new(&spec.agent, cfg, window_s)?))
}

fn seat_of(spec: &AgentSpec, cfg: &cluster::ClusterConfig) -> Seat {
    let ep = cfg.endpoint(&spec.agent);
    Seat {
        label: spec.agent.clone(),
        model: ep.map(|e| e.model.clone()),
        temperature: Some(cfg.defaults.temperature.unwrap_or(0.6)),
        max_tokens: Some(cfg.defaults.max_tokens.unwrap_or(16384)),
        enable_thinking: ep.and_then(|e| e.enable_thinking),
    }
}

/// A seat's agent: its name in the cluster config.
#[derive(Clone)]
struct AgentSpec {
    agent: String,
}

impl AgentSpec {
    /// `name`, or `llm:name` as older command lines wrote it.
    fn new(name: &str) -> AgentSpec {
        AgentSpec {
            agent: name.strip_prefix("llm:").unwrap_or(name).to_string(),
        }
    }
}

#[derive(Debug, Default)]
struct PlayerStats {
    decisions: u32,
    commands: u32,
    /// Commands the sim rejected (bad ids, illegal placement, unaffordable...).
    rejected: u32,
    /// Replies that could not be parsed into orders at all.
    invalid_replies: u32,
    /// Timeouts and transport failures: the window passed with no orders.
    timeouts: u32,
    avg_ms: f64,
    prompt_tokens: u64,
    completion_tokens: u64,
    /// Sum of the metal stockpile sampled at the start of every window; divided
    /// by the window count it is the average metal left unspent ("floated").
    metal_sampled: f64,
}

#[derive(Debug)]
struct MatchReport {
    outcome: vp_sim::Outcome,
    win_reason: String,
    /// False when the match was stopped early (`--max-windows`) rather than decided.
    finished: bool,
    ticks: u32,
    checksum: u64,
    windows: u32,
    built: [u32; 2],
    lost: [u32; 2],
    destroyed_value: [f64; 2],
    first_factory_s: [Option<f64>; 2],
    peak_metal_income: [f64; 2],
    uplinks_captured: [u32; 2],
    max_tech_tier: [u8; 2],
    entities_left: usize,
    stats: [PlayerStats; 2],
    intents: Vec<String>,
}

const COMMANDER: &str = "commanders/prime_chassis";

/// Everything that fixes a match apart from the seats' decisions.
#[derive(Clone)]
struct MatchSetup<'a> {
    seed: u64,
    roster: &'a Roster,
    /// Digest of the roster file, written to and checked against replay logs.
    roster_hash: String,
    window_ticks: u32,
    max_windows: Option<u32>,
    timeout: Duration,
    verbose: bool,
    /// Directory for the per-seat agent consoles (`console::Console`).
    console: Option<std::path::PathBuf>,
    /// Multi-planet Interplanetary Warfare mode (`--system`).
    system_mode: bool,
}

/// Play one match. With `record_to`, every window is logged and the writer is
/// returned once the end record is written. With `replay`, each window's tick
/// and checksum are checked against the log before any seat acts, and the
/// match must end exactly where the log does.
fn play<W: Write>(
    setup: &MatchSetup,
    mut agents: [Agent; 2],
    seats: &[Seat; 2],
    record_to: Option<W>,
    replay: Option<&ReplayLog>,
) -> Result<(MatchReport, Option<W>), String> {
    let cfg = MatchConfig {
        seed: setup.seed,
        players: 2,
    };
    let mut world = if setup.system_mode {
        let mut w = World::new_system(&cfg, setup.roster.clone());
        w.spawn_system_bases(COMMANDER)?;
        w
    } else {
        let mut w = World::new(&cfg, setup.roster.clone());
        w.spawn_commanders(COMMANDER)?;
        w
    };
    let window_s = setup.window_ticks / TICKS_PER_SECOND;
    let header = Header {
        format: replay::FORMAT.into(),
        version: replay::VERSION,
        seed: setup.seed,
        players: 2,
        commander: COMMANDER.into(),
        window_ticks: setup.window_ticks,
        max_windows: setup.max_windows,
        roster_hash: setup.roster_hash.clone(),
        map_hash: replay::map_hash(&world),
        seats: seats.to_vec(),
        rules: vp_sim::RULES_VERSION,
        protocol_version: vp_protocol::PROTOCOL_VERSION,
        prompt_hash: llm::prompt_hash(window_s),
        system_mode: setup.system_mode,
    };
    if let Some(log) = replay {
        let h = &log.header;
        if h.roster_hash != header.roster_hash {
            return Err(format!(
                "roster mismatch: log was recorded with roster {} but the loaded roster is {}",
                h.roster_hash, header.roster_hash
            ));
        }
        if h.map_hash != header.map_hash {
            return Err(format!(
                "map mismatch: seed {} generated map {} but the log recorded {} (map generator changed?)",
                h.seed, header.map_hash, h.map_hash
            ));
        }
        if (
            h.seed,
            h.players,
            &h.commander,
            h.window_ticks,
            h.max_windows,
            h.rules,
        ) != (
            header.seed,
            header.players,
            &header.commander,
            header.window_ticks,
            header.max_windows,
            header.rules,
        ) {
            return Err("replay setup does not match the log header".into());
        }
    }
    let mut recorder = match record_to {
        Some(out) => Some(Recorder::new(out, &header)?),
        None => None,
    };
    let mut stats: [PlayerStats; 2] = Default::default();
    let mut intents: Vec<String> = Vec::new();
    let mut windows = 0u32;
    // Per-seat consoles; an LLM seat streams its reasoning into its own.
    let mut consoles: [Option<console::Console>; 2] = [None, None];
    if let Some(dir) = &setup.console {
        for pid in 0..2 {
            let mut c = console::Console::open(dir, pid)?;
            c.banner(&format!(
                "p{pid} · {} · seed {}",
                seats[pid].label, setup.seed
            ));
            match &mut agents[pid] {
                Agent::Llm(a) => a.console = Some(c),
                _ => consoles[pid] = Some(c),
            }
        }
    }

    while world.outcome.is_none() {
        if world.tick.is_multiple_of(setup.window_ticks) {
            if let Some(m) = setup.max_windows {
                if windows >= m {
                    break;
                }
            }
            windows += 1;
            let checksum = world.checksum();
            if let Some(log) = replay {
                let rec = log.windows.get(windows as usize - 1).ok_or_else(|| {
                    format!(
                        "replay log is short: it ends after window {} but the match continues at tick {}",
                        log.windows.len(),
                        world.tick
                    )
                })?;
                if rec.tick != world.tick || rec.checksum != replay::hex(checksum) {
                    return Err(format!(
                        "replay diverged at window {windows}: recorded tick {} checksum {}, replay has tick {} checksum {}",
                        rec.tick,
                        rec.checksum,
                        world.tick,
                        replay::hex(checksum)
                    ));
                }
            }
            let tick = world.tick;
            for (s, p) in stats.iter_mut().zip(&world.players) {
                s.metal_sampled += p.metal.to_f64();
            }
            let events = drain_events(&mut world);
            let mut window_orders: Vec<Option<Orders>> = vec![None, None];
            let mut window_stats: Vec<Option<replay::SeatStats>> = vec![None, None];
            // Simultaneous turns: every seat decides from the same window-start
            // world, and only then are the orders applied, in seat order.
            let observations: Vec<vp_protocol::Observation> = (0..2u8)
                .map(|pid| observe(&mut world, PlayerId(pid), &events))
                .collect();
            for pid in 0..2usize {
                let text = vp_protocol::render_text(&observations[pid]);
                if let Some(c) = console_of(&mut agents[pid], &mut consoles[pid]) {
                    c.window(windows, &clock(world.tick), &text);
                }
                if setup.verbose {
                    println!("--- window {windows} player {pid} observation ---");
                    print!("{text}");
                }
            }
            // Both seats are asked at once and the match waits for both.
            let timeout = setup.timeout;
            let replies: Vec<(Option<(Orders, Vec<String>)>, u64)> = std::thread::scope(|scope| {
                let asks: Vec<_> = agents
                    .iter_mut()
                    .zip(&observations)
                    .map(|(agent, obs)| {
                        scope.spawn(move || {
                            let asked = Instant::now();
                            let orders = match agent {
                                Agent::Llm(a) => a.ask(obs, timeout),
                                Agent::Recorded(list) => list
                                    .get(windows as usize - 1)
                                    .cloned()
                                    .flatten()
                                    .map(|o| (o, Vec::new())),
                            };
                            (orders, asked.elapsed().as_millis() as u64)
                        })
                    })
                    .collect();
                asks.into_iter()
                    .map(|h| h.join().expect("agent thread"))
                    .collect()
            });
            let mut window_parse_errors: [Vec<String>; 2] = [Vec::new(), Vec::new()];
            for (pid, (reply, ms)) in replies.into_iter().enumerate() {
                let (orders, parse_errs) = match reply {
                    Some((o, errs)) => (Some(o), errs),
                    None => (None, Vec::new()),
                };
                window_parse_errors[pid] = parse_errs;
                let s = &mut stats[pid];
                s.decisions += 1;
                let (tokens_in, tokens_out) = (s.prompt_tokens, s.completion_tokens);
                if let Agent::Llm(agent) = &agents[pid] {
                    s.avg_ms = agent.avg_ms();
                    s.timeouts = agent.failures;
                    s.invalid_replies = agent.invalid;
                    s.prompt_tokens = agent.prompt_tokens;
                    s.completion_tokens = agent.completion_tokens;
                }
                window_stats[pid] = Some(replay::SeatStats {
                    ms,
                    prompt_tokens: s.prompt_tokens - tokens_in,
                    completion_tokens: s.completion_tokens - tokens_out,
                    ..Default::default()
                });
                if let Some(c) = console_of(&mut agents[pid], &mut consoles[pid]) {
                    match &orders {
                        Some(o) => {
                            let list: Vec<String> = o
                                .commands
                                .iter()
                                .map(|c| serde_json::to_string(c).unwrap_or_default())
                                .collect();
                            c.orders(&o.intent, &list);
                        }
                        None => c.problem(
                            "no orders this window (timeout, transport failure or unusable reply)",
                        ),
                    }
                }
                if setup.verbose {
                    let cost = window_stats[pid].as_ref();
                    println!(
                        "=== window {windows} player {pid} reply: {:.1}s, {} prompt + {} completion tokens ===",
                        cost.map_or(0, |c| c.ms) as f64 / 1000.0,
                        cost.map_or(0, |c| c.prompt_tokens),
                        cost.map_or(0, |c| c.completion_tokens),
                    );
                    match &orders {
                        Some(o) => {
                            println!("  intent: {}", o.intent);
                            for c in &o.commands {
                                println!("  {}", serde_json::to_string(c).unwrap_or_default());
                            }
                        }
                        None => {
                            println!("  (no orders: timeout, transport failure or unusable reply)")
                        }
                    }
                }
                window_orders[pid] = orders;
            }
            for pid in 0..2usize {
                let player = PlayerId(pid as u8);
                let parse_errs = &window_parse_errors[pid];
                if !parse_errs.is_empty() {
                    vp_protocol::record_parse_errors(&mut world, player, parse_errs);
                }
                let (Some(orders), Some(cost)) = (&window_orders[pid], &mut window_stats[pid])
                else {
                    continue;
                };
                let s = &mut stats[pid];
                if !orders.intent.is_empty() {
                    intents.push(format!("p{pid}: {}", orders.intent));
                }
                let n_parse_err = parse_errs.len() as u32;
                s.commands += orders.commands.len() as u32 + n_parse_err;
                let errors = apply(&mut world, player, orders);
                cost.commands = orders.commands.len() as u32 + n_parse_err;
                cost.rejected = errors.len() as u32 + n_parse_err;
                if let Some(c) = console_of(&mut agents[pid], &mut consoles[pid]) {
                    for pe in parse_errs {
                        c.problem(pe);
                    }
                    for e in &errors {
                        c.problem(&format!("rejected [{}]: {}", e.index, e.error));
                    }
                    let secs = cost.ms as f64 / 1000.0;
                    c.cost(&format!(
                        "{:.1}s · {} prompt + {} completion tokens{} · {} commands, {} rejected",
                        secs,
                        cost.prompt_tokens,
                        cost.completion_tokens,
                        if secs > 0.0 && cost.completion_tokens > 0 {
                            format!(" · {:.1} tok/s", cost.completion_tokens as f64 / secs)
                        } else {
                            String::new()
                        },
                        cost.commands,
                        cost.rejected
                    ));
                }
                if !errors.is_empty() || n_parse_err > 0 {
                    s.rejected += errors.len() as u32 + n_parse_err;
                    if setup.verbose {
                        for pe in parse_errs {
                            println!("  {pe}");
                        }
                        for e in &errors {
                            println!("  rejected [{}]: {}", e.index, e.error);
                        }
                    }
                }
            }
            if let Some(r) = recorder.as_mut() {
                r.window(&WindowRecord {
                    n: windows,
                    tick,
                    checksum: replay::hex(checksum),
                    orders: window_orders,
                    stats: if replay.is_some() {
                        Vec::new()
                    } else {
                        window_stats
                    },
                })?;
            }
            if setup.verbose {
                println!(
                    "t={:>6.1}s army p0={:<3} p1={:<3} ent={:<3}",
                    world.tick as f64 / TICKS_PER_SECOND as f64,
                    world.combat_units(PlayerId(0)).len(),
                    world.combat_units(PlayerId(1)).len(),
                    world.entities.len()
                );
            }
        }
        world.step();
    }

    let finished = world.outcome.is_some();
    let outcome = world.outcome.clone().unwrap_or(vp_sim::Outcome::Draw);
    let win_reason = world
        .win_reason
        .map(|r| r.as_str().to_string())
        .unwrap_or_else(|| if finished { "draw".into() } else { "unfinished".into() });
    for pid in 0..2 {
        if let Some(c) = console_of(&mut agents[pid], &mut consoles[pid]) {
            c.banner(&format!(
                "{} at {}{}",
                if finished { "match over" } else { "stopped" },
                clock(world.tick),
                if finished {
                    format!(": {outcome:?} ({win_reason})")
                } else {
                    String::new()
                }
            ));
        }
    }
    let end = EndRecord {
        windows,
        ticks: world.tick,
        outcome: format!("{outcome:?}"),
        win_reason: win_reason.clone(),
        checksum: replay::hex(world.checksum()),
        log_hash: String::new(),
    };
    if let Some(log) = replay {
        if log.windows.len() as u32 > windows {
            return Err(format!(
                "replay ended after window {windows} but the log holds {} windows",
                log.windows.len()
            ));
        }
        let e = &log.end;
        if (e.ticks, &e.outcome, &e.checksum) != (end.ticks, &end.outcome, &end.checksum) {
            return Err(format!(
                "replay final state differs: recorded {} at tick {} checksum {}, replay {} at tick {} checksum {}",
                e.outcome, e.ticks, e.checksum, end.outcome, end.ticks, end.checksum
            ));
        }
    }
    let written = match recorder {
        Some(r) => Some(r.finish(end)?),
        None => None,
    };

    Ok((
        MatchReport {
            outcome,
            win_reason,
            finished,
            ticks: world.tick,
            checksum: world.checksum(),
            windows,
            built: [world.players[0].units_built, world.players[1].units_built],
            lost: [world.players[0].units_lost, world.players[1].units_lost],
            destroyed_value: [
                world.players[0].value_destroyed.to_f64(),
                world.players[1].value_destroyed.to_f64(),
            ],
            first_factory_s: [
                world.players[0]
                    .first_factory_tick
                    .map(|t| t as f64 / TICKS_PER_SECOND as f64),
                world.players[1]
                    .first_factory_tick
                    .map(|t| t as f64 / TICKS_PER_SECOND as f64),
            ],
            peak_metal_income: [
                world.players[0].peak_metal_income.to_f64(),
                world.players[1].peak_metal_income.to_f64(),
            ],
            uplinks_captured: [
                world.players[0].uplinks_captured,
                world.players[1].uplinks_captured,
            ],
            max_tech_tier: [
                world.players[0].max_tech_tier,
                world.players[1].max_tech_tier,
            ],
            entities_left: world.entities.len(),
            stats,
            intents,
        },
        written,
    ))
}

/// Wait until an agent's endpoint answers `GET /models`.
fn wait_for(cfg: &cluster::ClusterConfig, name: &str, limit: Duration) -> Result<(), String> {
    let ep = cfg
        .endpoint(name)
        .ok_or_else(|| format!("no agent '{name}' in cluster config"))?;
    let url = format!("{}/models", ep.base_url.trim_end_matches('/'));
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into();
    let start = Instant::now();
    loop {
        let mut req = agent.get(&url);
        if let Some(key) = &ep.api_key {
            req = req.header("authorization", format!("Bearer {key}"));
        }
        match req.call() {
            Ok(_) => return Ok(()),
            Err(e) if start.elapsed() >= limit => {
                return Err(format!(
                    "agent '{name}' at {} did not answer: {e}",
                    ep.base_url
                ));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(250)),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let seed: u64 = args.iter().find_map(|a| a.parse().ok()).unwrap_or(1);
    let verbose = args.iter().any(|a| a == "--verbose" || a == "-v");
    let verify = args.iter().any(|a| a == "--verify");
    let val = |flag: &str| -> Option<String> {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    if args.iter().any(|a| a == "--skill0" || a == "--skill1") {
        eprintln!(
            "--skill0/--skill1 are gone: every seat is an endpoint now; \
             use --agent0 bot-easy --agent1 bot-hard (served by vp-botd)"
        );
        std::process::exit(2);
    }
    // Turn-based by default: the simulation waits for every seat's reply, so a
    // slow model is never penalised for thinking. `--timeout S` restores a clock.
    let timeout = Duration::from_secs(val("--timeout").and_then(|v| v.parse().ok()).unwrap_or(0));
    let max_windows = val("--max-windows").and_then(|v| v.parse::<u32>().ok());
    let window_s = val("--window")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(DEFAULT_WINDOW_S)
        .clamp(5, 20);
    let window_ticks = window_s * TICKS_PER_SECOND;
    // Every match writes per-seat agent consoles unless told not to.
    let console_dir = (!args.iter().any(|a| a == "--no-console")).then(|| {
        std::path::PathBuf::from(
            val("--console")
                .or_else(|| val("--console-dir"))
                .unwrap_or_else(|| "console".into()),
        )
    });
    let specs = [
        AgentSpec::new(&val("--agent0").unwrap_or_else(|| "bot-easy".into())),
        AgentSpec::new(&val("--agent1").unwrap_or_else(|| "bot-hard".into())),
    ];
    let cluster_cfg = match cluster::ClusterConfig::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cluster config: {e}");
            std::process::exit(1);
        }
    };
    if args.iter().any(|a| a == "--list-agents") {
        println!("configured LLM endpoints:");
        for (name, ep) in &cluster_cfg.agents {
            println!(
                "  {name:<12} {} model={} key={}",
                ep.base_url,
                ep.model,
                ep.api_key.is_some()
            );
        }
        return;
    }
    // one request to each named seat's /v1/models from this process: the
    // menu asks the arena itself, since macOS may let the menu reach the
    // LAN but not a program it starts (Local Network privacy)
    if let Some(names) = val("--check-agents") {
        let mut ok = true;
        for name in names.split(',').filter(|n| !n.is_empty()) {
            match wait_for(&cluster_cfg, name, Duration::ZERO) {
                Ok(()) => println!("ok {name}"),
                Err(e) => {
                    println!("error {e}");
                    ok = false;
                }
            }
        }
        std::process::exit(if ok { 0 } else { 1 });
    }
    if args.iter().any(|a| a == "--probe-agents") {
        println!("probing configured endpoints:");
        for (name, ep) in &cluster_cfg.agents {
            let url = format!("{}/models", ep.base_url.trim_end_matches('/'));
            match ureq::get(&url).call() {
                Ok(mut r) => {
                    let v: serde_json::Value = r.body_mut().read_json().unwrap_or_default();
                    let ids: Vec<String> = v["data"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|m| m["id"].as_str().map(|s| s.to_string()))
                                .collect()
                        })
                        .unwrap_or_default();
                    println!("  {name:<12} {} serves {:?}", ep.base_url, ids);
                }
                Err(e) => println!("  {name:<12} {} ERROR {e}", ep.base_url),
            }
        }
        return;
    }
    if let Some(path) = val("--rate") {
        match tournament::rate(&path) {
            Ok((report, same)) => {
                tournament::print_standings(&report);
                println!(
                    "ratings recomputed from {} matches -> {}",
                    report.matches.len(),
                    if same {
                        "IDENTICAL to the stored standings"
                    } else {
                        "MISMATCH with the stored standings"
                    }
                );
                std::process::exit(if same { 0 } else { 1 });
            }
            Err(e) => {
                eprintln!("rate: {e}");
                std::process::exit(1);
            }
        }
    }
    let (roster, roster_hash) = load_roster();

    if let Some(path) = val("--replay") {
        std::process::exit(run_replay(&path, &roster, roster_hash, verbose));
    }

    if args.iter().any(|a| a == "--tournament") {
        let entrants: Result<Vec<_>, _> = args
            .windows(2)
            .filter(|w| w[0] == "--entrant")
            .map(|w| tournament::Entrant::parse(&w[1]))
            .collect();
        let seeds = tournament::parse_seeds(&val("--seeds").unwrap_or_else(|| "1-3".into()));
        let (entrants, seeds) = match (entrants, seeds) {
            (Ok(e), Ok(s)) => (e, s),
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("tournament: {e}");
                std::process::exit(1);
            }
        };
        let out = val("--out").unwrap_or_else(|| {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            format!("replays/tournament-{t}")
        });
        let setup = MatchSetup {
            seed: 0,
            roster: &roster,
            roster_hash,
            window_ticks,
            max_windows,
            timeout,
            verbose,
            console: console_dir.clone(),
            system_mode: args.iter().any(|a| a == "--system"),
        };
        let n = entrants.len();
        let parallel = !args.iter().any(|a| a == "--no-parallel");
        let fresh = args.iter().any(|a| a == "--fresh");
        println!(
            "tournament: {n} entrants x {} seeds x 2 seats = {} matches -> {out} (parallel={parallel})",
            seeds.len(),
            n * n.saturating_sub(1) / 2 * seeds.len() * 2
        );
        match tournament::run(
            &setup,
            entrants,
            seeds,
            std::path::Path::new(&out),
            &cluster_cfg,
            parallel,
            fresh,
        ) {
            Ok(report) => {
                tournament::print_standings(&report);
                println!("report: {out}/report.json");
                println!("leaderboard: {out}/leaderboard.md");
            }
            Err(e) => {
                eprintln!("tournament: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    println!(
        "roster: {} units | p0 {} | p1 {}",
        roster.units.len(),
        specs[0].agent,
        specs[1].agent
    );
    let system_mode = args.iter().any(|a| a == "--system");
    let setup = MatchSetup {
        seed,
        roster: &roster,
        roster_hash,
        window_ticks,
        max_windows,
        timeout,
        verbose,
        console: console_dir,
        system_mode,
    };
    if let Some(dir) = &setup.console {
        println!(
            "agent consoles: tail -F {0}/p0.log and tail -F {0}/p1.log",
            dir.display()
        );
    }
    let seats = [seat_of(&specs[0], &cluster_cfg), seat_of(&specs[1], &cluster_cfg)];
    let agents = || -> [Agent; 2] {
        let mk = |i: usize| {
            make_agent(&specs[i], &cluster_cfg, window_s).unwrap_or_else(|e| {
                eprintln!("match failed: {e}");
                std::process::exit(1);
            })
        };
        [mk(0), mk(1)]
    };
    // `--wait S`: give every seat's endpoint up to S seconds to come up. A
    // launcher starts the arena before the viewer that serves a human seat.
    if let Some(secs) = val("--wait").and_then(|v| v.parse::<u64>().ok()) {
        for spec in &specs {
            if let Err(e) = wait_for(&cluster_cfg, &spec.agent, Duration::from_secs(secs)) {
                eprintln!("match failed: {e}");
                std::process::exit(1);
            }
        }
    }
    let record_path = val("--record");
    let record_to = record_path.as_ref().map(|p| {
        std::fs::File::create(p).unwrap_or_else(|e| {
            eprintln!("cannot create replay {p}: {e}");
            std::process::exit(1);
        })
    });
    let start = Instant::now();
    let r = match play(&setup, agents(), &seats, record_to, None) {
        Ok((r, _)) => r,
        Err(e) => {
            eprintln!("match failed: {e}");
            std::process::exit(1);
        }
    };
    print_report(seed, &r, start.elapsed());
    if let Some(p) = &record_path {
        println!(
            "recorded: {p} ({} windows, final checksum {:016x})",
            r.windows, r.checksum
        );
    }

    // Plays the match again and compares. The baseline bots and the sim are
    // deterministic, so bot seats must repeat exactly; a sampling model will
    // usually not.
    if verify {
        let quiet = MatchSetup {
            verbose: false,
            console: None,
            ..setup
        };
        let (r2, _) = match play::<std::fs::File>(&quiet, agents(), &seats, None, None) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("verify: second run failed: {e}");
                std::process::exit(1);
            }
        };
        let same = r2.outcome == r.outcome && r2.ticks == r.ticks && r2.checksum == r.checksum;
        println!(
            "verify: second run checksum {:016x} -> {}",
            r2.checksum,
            if same { "IDENTICAL" } else { "MISMATCH" }
        );
        if !same {
            std::process::exit(1);
        }
    }
}

fn print_report(seed: u64, r: &MatchReport, wall: Duration) {
    println!(
        "seed {seed}: {:?} ({}) after {:.1}s game time ({} ticks, {} windows), checksum {:016x}, {:?} wall",
        r.outcome,
        r.win_reason,
        r.ticks as f64 / TICKS_PER_SECOND as f64,
        r.ticks,
        r.windows,
        r.checksum,
        wall
    );
    let fmt_fac = |t: Option<f64>| t.map(|v| format!("{v:.0}s")).unwrap_or_else(|| "-".into());
    println!(
        "  built p0={} p1={} | lost p0={} p1={} | value destroyed p0={:.0} p1={:.0} | 1st fac p0={} p1={} | peak M/s p0={:.1} p1={:.1} | uplinks p0={} p1={} | entities left {}",
        r.built[0],
        r.built[1],
        r.lost[0],
        r.lost[1],
        r.destroyed_value[0],
        r.destroyed_value[1],
        fmt_fac(r.first_factory_s[0]),
        fmt_fac(r.first_factory_s[1]),
        r.peak_metal_income[0],
        r.peak_metal_income[1],
        r.uplinks_captured[0],
        r.uplinks_captured[1],
        r.entities_left
    );
    for (i, s) in r.stats.iter().enumerate() {
        println!(
            "  agent p{i}: decisions={} commands={} rejected={} invalid_replies={} timeouts={} avg_decision_ms={:.1} tokens={}+{}",
            s.decisions,
            s.commands,
            s.rejected,
            s.invalid_replies,
            s.timeouts,
            s.avg_ms,
            s.prompt_tokens,
            s.completion_tokens
        );
    }
    if !r.intents.is_empty() {
        println!("  intents:");
        for line in r.intents.iter().take(20) {
            println!("    {line}");
        }
    }
}

/// Seats for a replay: each plays back its recorded orders.
fn replay_agents(log: &ReplayLog) -> Result<[Agent; 2], String> {
    if log.header.players != 2 {
        return Err(format!(
            "replay has {} players; the arena plays 2",
            log.header.players
        ));
    }
    let mk = |i: usize| Agent::Recorded(log.windows.iter().map(|w| w.orders[i].clone()).collect());
    Ok([mk(0), mk(1)])
}

fn replay_log(
    log: &ReplayLog,
    roster: &Roster,
    roster_hash: String,
    verbose: bool,
) -> Result<MatchReport, String> {
    let h = &log.header;
    let setup = MatchSetup {
        seed: h.seed,
        roster,
        roster_hash,
        window_ticks: h.window_ticks,
        max_windows: h.max_windows,
        timeout: Duration::ZERO,
        verbose,
        console: None,
        system_mode: h.system_mode,
    };
    let seats = [h.seats[0].clone(), h.seats[1].clone()];
    let (r, _) = play::<std::fs::File>(&setup, replay_agents(log)?, &seats, None, Some(log))?;
    Ok(r)
}

fn run_replay(path: &str, roster: &Roster, roster_hash: String, verbose: bool) -> i32 {
    let log = match ReplayLog::load(path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("replay rejected: {e}");
            return 1;
        }
    };
    let label = |s: &Seat| format!("recorded {}", s.label);
    println!(
        "replay {path}: seed {} | p0 {} | p1 {} | {} windows",
        log.header.seed,
        label(&log.header.seats[0]),
        label(&log.header.seats[1]),
        log.windows.len()
    );
    let start = Instant::now();
    match replay_log(&log, roster, roster_hash, verbose) {
        Ok(r) => {
            print_report(log.header.seed, &r, start.elapsed());
            println!(
                "replay: recorded checksum {} -> replayed {:016x} IDENTICAL ({} window checksums matched)",
                log.end.checksum, r.checksum, r.windows
            );
            0
        }
        Err(e) => {
            eprintln!("replay rejected: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vp_protocol::Command;

    fn roster() -> (Roster, String) {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/generated/roster.json"
        );
        let json = std::fs::read_to_string(path).expect("tracked roster.json");
        (
            Roster::from_json(&json).expect("roster parse"),
            replay::roster_hash(&json),
        )
    }

    fn setup(roster: &Roster, hash: String, max_windows: u32) -> MatchSetup<'_> {
        MatchSetup {
            seed: 3,
            roster,
            roster_hash: hash,
            window_ticks: DEFAULT_WINDOW_S * TICKS_PER_SECOND,
            max_windows: Some(max_windows),
            timeout: Duration::ZERO,
            verbose: false,
            console: None,
            system_mode: false,
        }
    }

    /// Orders an external seat (player 1, commander id 2) might send,
    /// including coordinates that are not exact in binary.
    fn external_orders() -> Vec<Option<Orders>> {
        let mv = |lat: f32, lon: f32| Orders {
            intent: "reposition".into(),
            note: String::new(),
            commands: vec![Command::Move {
                ids: vec![2],
                lat,
                lon,
                attack_move: false,
            }],
        };
        vec![
            Some(mv(12.456, 31.7)),
            None, // a timeout
            Some(Orders {
                intent: "expand".into(),
                note: String::new(),
                commands: vec![Command::Build {
                    fabber: 2,
                    def: "metal_extractor".into(),
                    lat: 2.3,
                    lon: -3.9,
                    replace: false,
                }],
            }),
            Some(mv(-8.25, 9.125)),
        ]
    }

    fn seats() -> [Seat; 2] {
        [
            Seat {
                label: "quiet".into(),
                model: None,
                temperature: None,
                max_tokens: None,
                enable_thinking: None,
            },
            Seat {
                label: "test".into(),
                model: None,
                temperature: None,
                max_tokens: None,
                enable_thinking: None,
            },
        ]
    }

    fn record(max_windows: u32) -> (MatchReport, String) {
        let (r, h) = roster();
        let agents = [
            Agent::Recorded(Vec::new()),
            Agent::Recorded(external_orders()),
        ];
        let (rep, out) = play(
            &setup(&r, h, max_windows),
            agents,
            &seats(),
            Some(Vec::new()),
            None,
        )
        .expect("recorded match");
        (rep, String::from_utf8(out.expect("log written")).unwrap())
    }

    fn replay_text(text: &str) -> Result<MatchReport, String> {
        let (r, h) = roster();
        let log = ReplayLog::parse(text)?;
        replay_log(&log, &r, h, false)
    }

    #[test]
    fn recorded_match_replays_to_the_same_checksum() {
        let (rec, text) = record(8);
        let log = ReplayLog::parse(&text).expect("log parses");
        assert_eq!(log.windows.len(), 8);
        assert_eq!(log.end.checksum, replay::hex(rec.checksum));
        let rep = replay_text(&text).expect("replay");
        assert_eq!(rep.checksum, rec.checksum);
        assert_eq!(rep.ticks, rec.ticks);

        // The orders matter: the same match without them ends elsewhere.
        let (r, h) = roster();
        let agents = [Agent::Recorded(Vec::new()), Agent::Recorded(Vec::new())];
        let (silent, _) = play::<Vec<u8>>(&setup(&r, h, 8), agents, &seats(), None, None).unwrap();
        assert_ne!(silent.checksum, rec.checksum);
    }

    #[test]
    fn viewer_replayer_matches_the_arena() {
        // Latest intent: window 3 sent "expand"; window 4 "reposition", then nothing.
        for (windows, intent) in [(3, "expand"), (8, "reposition")] {
            let (rec, text) = record(windows);
            let (r, _) = roster();
            let mut rp = replay::Replayer::new(ReplayLog::parse(&text).unwrap(), r).unwrap();
            while !rp.done() {
                rp.step().expect("replayer step");
            }
            assert_eq!(rp.world.checksum(), rec.checksum);
            assert_eq!(rp.world.tick, rec.ticks);
            assert_eq!(rp.intents()[1], Some(intent));
        }
    }

    #[test]
    fn window_stats_are_recorded_and_optional() {
        let (_, text) = record(4);
        let (r, _) = roster();
        let mut rp = replay::Replayer::new(ReplayLog::parse(&text).unwrap(), r).unwrap();
        while !rp.done() {
            rp.step().unwrap();
        }
        let t = rp.seat_totals();
        assert_eq!(
            (t[0].decisions, t[0].total.commands),
            (4, 0),
            "a silent seat"
        );
        assert_eq!((t[1].decisions, t[1].total.commands), (4, 3));
        assert_eq!(t[1].last.commands, 1);
        // A log written before stats existed (no `stats` key) still loads and replays.
        let mut log = ReplayLog::parse(&text).unwrap();
        for w in &mut log.windows {
            w.stats.clear();
        }
        let old = String::from_utf8(log.to_bytes()).unwrap();
        assert!(!old.contains("\"stats\""));
        replay_text(&old).expect("stat-less log replays");
    }

    #[test]
    fn orders_round_trip_exactly() {
        let (_, text) = record(4);
        let log = ReplayLog::parse(&text).unwrap();
        let stored: Vec<Option<Orders>> = log.windows.iter().map(|w| w.orders[1].clone()).collect();
        assert_eq!(stored, external_orders());
        assert!(log.windows.iter().all(|w| w.orders[0].is_none()));
    }

    #[test]
    fn missing_end_record_is_truncation() {
        let (_, text) = record(4);
        let lines: Vec<&str> = text.lines().collect();
        let cut = lines[..lines.len() - 1].join("\n") + "\n";
        let e = replay_text(&cut).unwrap_err();
        assert!(
            e.contains("truncated") && e.contains("after window 4"),
            "{e}"
        );
    }

    #[test]
    fn log_cut_mid_line_is_truncation() {
        let (_, text) = record(4);
        let e = replay_text(&text[..text.len() * 2 / 3]).unwrap_err();
        assert!(e.contains("truncated"), "{e}");
    }

    #[test]
    fn edited_byte_is_rejected_as_corrupt() {
        let (_, text) = record(4);
        assert!(text.contains("12.456"));
        let bad = text.replacen("12.456", "13.456", 1);
        let e = replay_text(&bad).unwrap_err();
        assert!(e.contains("corrupt") && e.contains("hash"), "{e}");
    }

    #[test]
    fn rehashed_tampered_orders_diverge_at_the_next_window() {
        let (_, text) = record(6);
        let mut log = ReplayLog::parse(&text).unwrap();
        if let Some(Some(o)) = log.windows[0].orders.get_mut(1) {
            o.commands = vec![Command::Move {
                ids: vec![2],
                lat: 40.0,
                lon: 20.0,
                attack_move: false,
            }];
        }
        let e = replay_text(std::str::from_utf8(&log.to_bytes()).unwrap()).unwrap_err();
        assert!(e.contains("diverged at window 2"), "{e}");
    }

    #[test]
    fn short_log_is_rejected() {
        let (_, text) = record(6);
        let mut log = ReplayLog::parse(&text).unwrap();
        log.windows.pop();
        log.end.windows -= 1;
        let e = replay_text(std::str::from_utf8(&log.to_bytes()).unwrap()).unwrap_err();
        assert!(e.contains("short") && e.contains("after window 5"), "{e}");
    }

    #[test]
    fn wrong_final_checksum_is_rejected() {
        let (_, text) = record(4);
        let mut log = ReplayLog::parse(&text).unwrap();
        log.end.checksum = replay::hex(0);
        let e = replay_text(std::str::from_utf8(&log.to_bytes()).unwrap()).unwrap_err();
        assert!(e.contains("final state differs"), "{e}");
    }

    #[test]
    fn other_rules_are_rejected_up_front() {
        let (_, text) = record(2);
        let mut log = ReplayLog::parse(&text).unwrap();
        assert_eq!(log.header.rules, vp_sim::RULES_VERSION);
        log.header.rules = vp_sim::RULES_VERSION + 1;
        let e = ReplayLog::parse(std::str::from_utf8(&log.to_bytes()).unwrap()).unwrap_err();
        assert!(
            e.starts_with("line 1: recorded under simulation rules"),
            "{e}"
        );
        // a log from before rules were versioned has no `rules` key
        log.header.rules = 0;
        let old = String::from_utf8(log.to_bytes())
            .unwrap()
            .replacen(",\"rules\":0", "", 1);
        assert!(!old.contains("\"rules\""));
        let e = ReplayLog::parse(&old).unwrap_err();
        assert!(e.contains("before rules were versioned"), "{e}");
    }

    #[test]
    fn different_roster_is_rejected() {
        let (_, text) = record(2);
        let (r, _) = roster();
        let log = ReplayLog::parse(&text).unwrap();
        let e = replay_log(&log, &r, replay::hex(1), false).unwrap_err();
        assert!(e.contains("roster mismatch"), "{e}");
    }

    #[test]
    fn malformed_logs_are_rejected() {
        let (_, text) = record(2);
        for (bad, want) in [
            (String::new(), "empty"),
            ("not json\n".to_string(), "corrupt record"),
            (
                text.clone() + text.lines().nth(1).unwrap() + "\n",
                "after the end record",
            ),
            (
                text.lines().skip(1).collect::<Vec<_>>().join("\n") + "\n",
                "window before the header",
            ),
        ] {
            let e = ReplayLog::parse(&bad).unwrap_err();
            assert!(e.contains(want), "expected {want:?}, got {e}");
        }
    }

    /// Every seat through a real OpenAI-compatible endpoint: `vp-botd`'s
    /// server on a free local port. The bots and the sim are deterministic,
    /// so the same match played twice is identical.
    #[test]
    fn bots_play_through_their_endpoint_and_repeat_exactly() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || vp_bots::server::serve(listener));
        let mut cfg = cluster::ClusterConfig::default();
        for name in ["bot-easy", "bot-hard"] {
            cfg.agents.insert(
                name.into(),
                cluster::Endpoint {
                    base_url: format!("http://{addr}/v1"),
                    model: name.into(),
                    api_key: None,
                    temperature: None,
                    max_tokens: None,
                    enable_thinking: None,
                },
            );
        }
        let (r, h) = roster();
        let specs = [AgentSpec::new("bot-easy"), AgentSpec::new("llm:bot-hard")];
        let seats = [seat_of(&specs[0], &cfg), seat_of(&specs[1], &cfg)];
        let run = || {
            let agents = [
                make_agent(&specs[0], &cfg, DEFAULT_WINDOW_S).unwrap(),
                make_agent(&specs[1], &cfg, DEFAULT_WINDOW_S).unwrap(),
            ];
            let (rep, log) = play(
                &setup(&r, h.clone(), 40),
                agents,
                &seats,
                Some(Vec::new()),
                None,
            )
            .expect("match through the endpoint");
            (rep, String::from_utf8(log.unwrap()).unwrap())
        };
        let (a, log) = run();
        let (b, _) = run();
        assert_eq!((a.checksum, a.ticks), (b.checksum, b.ticks));
        assert!(a.windows >= 10, "too short: {} windows", a.windows);
        for p in 0..2 {
            let s = &a.stats[p];
            assert_eq!(s.decisions, a.windows);
            assert_eq!((s.invalid_replies, s.timeouts), (0, 0), "p{p}");
            assert!(s.commands >= 10, "p{p} gave only {} commands", s.commands);
            assert!(
                s.rejected * 4 <= s.commands,
                "p{p}: {} of {} rejected",
                s.rejected,
                s.commands
            );
        }
        assert!(
            a.built.iter().all(|&n| n > 0),
            "both bots built: {:?}",
            a.built
        );
        // and the recording replays without the endpoint
        assert_eq!(replay_text(&log).expect("replay").checksum, a.checksum);
    }
}
