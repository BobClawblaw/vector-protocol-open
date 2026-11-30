//! Round-robin tournaments, host-aware parallel scheduling, resumability,
//! ratings with bootstrap 95% confidence intervals, and Markdown leaderboards.
//!
//! Every pair of entrants plays every seed in the pool from both seats, so a
//! seat or map advantage cancels out. Each match is recorded as a replay, and
//! `report.json` + `leaderboard.md` are rewritten after every match so a long
//! LLM run that stops part-way can resume cleanly.
//!
//! Ratings are a Bradley–Terry fit (minorise–maximise iterations) on wins and
//! draws, shown on the Elo scale (400 points = 10:1 odds, mean 1500). Unlike
//! running Elo the fit does not depend on match order, and it is computed from
//! the report alone, so `vp-arena --rate report.json` reproduces it exactly.

use crate::llm;
use crate::replay::{self, Seat};
use crate::{AgentSpec, MatchReport, MatchSetup, cluster, make_agent, play, seat_of};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use vp_sim::{Outcome, PlayerId, TICKS_PER_SECOND};

pub const FORMAT: &str = "vp-tournament";
pub const VERSION: u32 = 3;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entrant {
    pub name: String,
    /// The agent's name in the cluster config (a model or a `vp-botd` bot).
    pub spec: String,
}

impl Entrant {
    /// Parse `[name=]spec`. Without a name the spec doubles as one.
    pub fn parse(arg: &str) -> Result<Entrant, String> {
        let (name, spec) = match arg.split_once('=') {
            Some((n, s)) if !n.is_empty() && !n.contains(' ') && !n.contains(':') => (n, s),
            _ => (arg, arg),
        };
        let e = Entrant {
            name: name.to_string(),
            spec: spec.to_string(),
        };
        e.agent_spec()?;
        Ok(e)
    }

    pub fn agent_spec(&self) -> Result<AgentSpec, String> {
        let spec = AgentSpec::new(&self.spec);
        if spec.agent.is_empty() || spec.agent.contains(char::is_whitespace) {
            return Err(format!(
                "entrant {}: {:?} is not an agent name from the cluster config",
                self.name, self.spec
            ));
        }
        Ok(spec)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerRecord {
    pub entrant: usize,
    pub decisions: u32,
    pub commands: u32,
    pub rejected: u32,
    pub invalid_replies: u32,
    pub timeouts: u32,
    pub avg_decision_ms: f64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub units_built: u32,
    pub units_lost: u32,
    pub value_destroyed: f64,
    pub value_lost: f64,
    pub avg_metal_floated: f64,
    #[serde(default)]
    pub first_factory_s: Option<f64>,
    #[serde(default)]
    pub peak_metal_income: f64,
    #[serde(default)]
    pub uplinks_captured: u32,
    #[serde(default)]
    pub max_tech_tier: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatchRecord {
    pub seed: u64,
    /// Entrant index in seat 0 and seat 1.
    pub seats: [usize; 2],
    /// Winning entrant; `None` for a draw, an unfinished or a failed match.
    pub winner: Option<usize>,
    /// False when the match hit `--max-windows` before it was decided; such
    /// matches are listed with their metrics but not rated.
    pub finished: bool,
    /// Set when the match could not be played (agent failed to start, ...);
    /// such matches are listed but not rated.
    pub error: Option<String>,
    pub outcome: String,
    #[serde(default)]
    pub win_reason: String,
    pub ticks: u32,
    pub windows: u32,
    pub checksum: String,
    pub replay: Option<String>,
    pub players: Vec<PlayerRecord>,
}

impl MatchRecord {
    /// Counts toward ratings and W/D/L.
    pub fn rated(&self) -> bool {
        self.finished && self.error.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Standing {
    pub entrant: usize,
    pub name: String,
    pub rating: f64,
    #[serde(default)]
    pub rating_ci_low: f64,
    #[serde(default)]
    pub rating_ci_high: f64,
    /// Decided matches (finished, no error); W/D/L and the rating count only these.
    pub played: u32,
    pub wins: u32,
    pub draws: u32,
    pub losses: u32,
    #[serde(default)]
    pub wins_commander: u32,
    #[serde(default)]
    pub wins_domination: u32,
    #[serde(default)]
    pub wins_score: u32,
    /// Accepted commands / issued commands (1.0 when none were issued).
    pub command_validity: f64,
    pub invalid_replies: u32,
    pub timeouts: u32,
    pub avg_decision_ms: f64,
    pub tokens_per_decision: f64,
    pub avg_metal_floated: f64,
    /// Enemy value destroyed / own value lost (infinite trades are reported as the destroyed value).
    pub value_traded_ratio: f64,
    #[serde(default)]
    pub avg_first_factory_s: Option<f64>,
    #[serde(default)]
    pub avg_peak_metal_income: f64,
    #[serde(default)]
    pub avg_uplinks_captured: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub format: String,
    pub version: u32,
    pub roster_hash: String,
    /// `vp_sim::RULES_VERSION` the matches were played under.
    #[serde(default)]
    pub rules: u32,
    #[serde(default)]
    pub protocol_version: u32,
    #[serde(default)]
    pub prompt_hash: String,
    pub window_ticks: u32,
    pub max_windows: Option<u32>,
    pub seeds: Vec<u64>,
    pub entrants: Vec<Entrant>,
    #[serde(default)]
    pub seat_configs: Vec<Seat>,
    pub matches: Vec<MatchRecord>,
    pub standings: Vec<Standing>,
}

/// Parse `1,2,5-8` into a seed list.
pub fn parse_seeds(s: &str) -> Result<Vec<u64>, String> {
    let mut out = Vec::new();
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let bad = || format!("bad seed list entry {part:?}");
        match part.split_once('-') {
            Some((a, b)) => {
                let (a, b): (u64, u64) =
                    (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?);
                if a > b {
                    return Err(bad());
                }
                out.extend(a..=b);
            }
            None => out.push(part.parse().map_err(|_| bad())?),
        }
    }
    if out.is_empty() {
        return Err("empty seed list".into());
    }
    Ok(out)
}

/// The match schedule: every pair, every seed, both seats.
pub fn schedule(entrants: usize, seeds: &[u64]) -> Vec<(u64, [usize; 2])> {
    let mut out = Vec::new();
    for i in 0..entrants {
        for j in i + 1..entrants {
            for &seed in seeds {
                out.push((seed, [i, j]));
                out.push((seed, [j, i]));
            }
        }
    }
    out
}

fn record(seed: u64, seats: [usize; 2], r: &MatchReport, replay: Option<String>) -> MatchRecord {
    let winner = match r.outcome {
        Outcome::Win(PlayerId(p)) if r.finished => Some(seats[p as usize]),
        _ => None,
    };
    let windows = r.windows.max(1) as f64;
    let players = (0..2)
        .map(|p| {
            let s = &r.stats[p];
            PlayerRecord {
                entrant: seats[p],
                decisions: s.decisions,
                commands: s.commands,
                rejected: s.rejected,
                invalid_replies: s.invalid_replies,
                timeouts: s.timeouts,
                avg_decision_ms: s.avg_ms,
                prompt_tokens: s.prompt_tokens,
                completion_tokens: s.completion_tokens,
                units_built: r.built[p],
                units_lost: r.lost[p],
                value_destroyed: r.destroyed_value[p],
                value_lost: r.destroyed_value[1 - p],
                avg_metal_floated: s.metal_sampled / windows,
                first_factory_s: r.first_factory_s[p],
                peak_metal_income: r.peak_metal_income[p],
                uplinks_captured: r.uplinks_captured[p],
                max_tech_tier: r.max_tech_tier[p],
            }
        })
        .collect();
    MatchRecord {
        seed,
        seats,
        winner,
        finished: r.finished,
        error: None,
        outcome: if r.finished {
            format!("{:?}", r.outcome)
        } else {
            "Unfinished".into()
        },
        win_reason: if r.finished {
            r.win_reason.clone()
        } else {
            "unfinished".into()
        },
        ticks: r.ticks,
        windows: r.windows,
        checksum: replay::hex(r.checksum),
        replay,
        players,
    }
}

/// Bradley–Terry strengths on the Elo scale. Each entrant also gets one virtual
/// draw against a fixed 1500 anchor, which keeps an unbeaten or winless
/// entrant's rating finite and pulls entrants with few games toward the mean.
pub fn ratings(n: usize, matches: &[MatchRecord]) -> Vec<f64> {
    let rated: Vec<([usize; 2], Option<usize>)> = matches
        .iter()
        .filter(|m| m.rated())
        .map(|m| (m.seats, m.winner))
        .collect();
    ratings_from_pairs(n, &rated)
}

fn ratings_from_pairs(n: usize, pairs: &[([usize; 2], Option<usize>)]) -> Vec<f64> {
    let mut games = vec![vec![0.0f64; n]; n];
    let mut score = vec![0.5f64; n];
    for &(seats, winner) in pairs {
        let [a, b] = seats;
        games[a][b] += 1.0;
        games[b][a] += 1.0;
        match winner {
            Some(w) => score[w] += 1.0,
            None => {
                score[a] += 0.5;
                score[b] += 0.5;
            }
        }
    }
    let mut p = vec![1.0f64; n];
    for _ in 0..10_000 {
        let mut next = p.clone();
        for i in 0..n {
            let mut denom = 1.0 / (p[i] + 1.0); // the virtual game against the anchor
            for j in 0..n {
                if games[i][j] > 0.0 {
                    denom += games[i][j] / (p[i] + p[j]);
                }
            }
            next[i] = score[i] / denom;
        }
        let delta = next
            .iter()
            .zip(&p)
            .map(|(a, b)| (a.ln() - b.ln()).abs())
            .fold(0.0, f64::max);
        p = next;
        if delta < 1e-12 {
            break;
        }
    }
    p.iter().map(|v| 1500.0 + 400.0 * v.log10()).collect()
}

/// Deterministic seeded bootstrap 95% confidence intervals for Bradley–Terry ratings.
fn rating_cis(n: usize, matches: &[MatchRecord], base: &[f64]) -> Vec<(f64, f64)> {
    let mut rated: Vec<([usize; 2], Option<usize>)> = matches
        .iter()
        .filter(|m| m.rated())
        .map(|m| (m.seats, m.winner))
        .collect();
    // Canonical sort so CIs are order-independent too!
    rated.sort_by_key(|&(seats, w)| (seats[0], seats[1], w.unwrap_or(usize::MAX)));
    if rated.len() < 2 {
        return base.iter().map(|&r| (r, r)).collect();
    }
    let mut samples: Vec<Vec<f64>> = vec![Vec::with_capacity(200); n];
    let mut rng = vp_sim::rng::Pcg32::new(0x5650_4254_u64);
    let m = rated.len() as u32;
    let mut draw = Vec::with_capacity(rated.len());
    for _ in 0..200 {
        draw.clear();
        for _ in 0..rated.len() {
            draw.push(rated[rng.below(m) as usize]);
        }
        let r = ratings_from_pairs(n, &draw);
        for i in 0..n {
            samples[i].push(r[i]);
        }
    }
    samples
        .into_iter()
        .map(|mut v| {
            v.sort_by(f64::total_cmp);
            let lo = v[(v.len() as f64 * 0.025) as usize];
            let hi = v[((v.len() as f64 * 0.975) as usize).min(v.len() - 1)];
            (lo, hi)
        })
        .collect()
}

/// Standings, best rating first (ties by name, so the order is stable).
pub fn standings(entrants: &[Entrant], matches: &[MatchRecord]) -> Vec<Standing> {
    let rating = ratings(entrants.len(), matches);
    let cis = rating_cis(entrants.len(), matches, &rating);
    let mut out: Vec<Standing> = entrants
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let mut s = Standing {
                entrant: i,
                name: e.name.clone(),
                rating: rating[i],
                rating_ci_low: cis[i].0,
                rating_ci_high: cis[i].1,
                played: 0,
                wins: 0,
                draws: 0,
                losses: 0,
                wins_commander: 0,
                wins_domination: 0,
                wins_score: 0,
                command_validity: 1.0,
                invalid_replies: 0,
                timeouts: 0,
                avg_decision_ms: 0.0,
                tokens_per_decision: 0.0,
                avg_metal_floated: 0.0,
                value_traded_ratio: 0.0,
                avg_first_factory_s: None,
                avg_peak_metal_income: 0.0,
                avg_uplinks_captured: 0.0,
            };
            let (mut commands, mut rejected, mut decisions, mut tokens) = (0u64, 0u64, 0u64, 0u64);
            let (mut ms, mut floated, mut destroyed, mut lost) = (0.0, 0.0, 0.0, 0.0);
            let (mut fac_sum, mut fac_n) = (0.0, 0u32);
            let (mut peak_m, mut uplinks_cap) = (0.0, 0u64);
            // Behaviour metrics use every match that ran; results only decided ones.
            let mut ran = 0u32;
            for m in matches.iter().filter(|m| m.error.is_none()) {
                let Some(p) = m.players.iter().find(|p| p.entrant == i) else {
                    continue;
                };
                ran += 1;
                if m.rated() {
                    s.played += 1;
                    match m.winner {
                        Some(w) if w == i => {
                            s.wins += 1;
                            match m.win_reason.as_str() {
                                "commander" | "elimination" => s.wins_commander += 1,
                                "domination" => s.wins_domination += 1,
                                "score" => s.wins_score += 1,
                                _ => {}
                            }
                        }
                        Some(_) => s.losses += 1,
                        None => s.draws += 1,
                    }
                }
                commands += p.commands as u64;
                rejected += p.rejected as u64;
                decisions += p.decisions as u64;
                tokens += p.prompt_tokens + p.completion_tokens;
                ms += p.avg_decision_ms * p.decisions as f64;
                floated += p.avg_metal_floated;
                destroyed += p.value_destroyed;
                lost += p.value_lost;
                s.invalid_replies += p.invalid_replies;
                s.timeouts += p.timeouts;
                if let Some(ft) = p.first_factory_s {
                    fac_sum += ft;
                    fac_n += 1;
                }
                peak_m += p.peak_metal_income;
                uplinks_cap += p.uplinks_captured as u64;
            }
            if commands > 0 {
                s.command_validity = (commands - rejected.min(commands)) as f64 / commands as f64;
            }
            if decisions > 0 {
                s.avg_decision_ms = ms / decisions as f64;
                s.tokens_per_decision = tokens as f64 / decisions as f64;
            }
            if ran > 0 {
                s.avg_metal_floated = floated / ran as f64;
                s.avg_peak_metal_income = peak_m / ran as f64;
                s.avg_uplinks_captured = uplinks_cap as f64 / ran as f64;
            }
            if fac_n > 0 {
                s.avg_first_factory_s = Some(fac_sum / fac_n as f64);
            }
            s.value_traded_ratio = if lost > 0.0 {
                destroyed / lost
            } else {
                destroyed
            };
            s
        })
        .collect();
    out.sort_by(|a, b| {
        b.rating
            .total_cmp(&a.rating)
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

fn write_report(path: &std::path::Path, report: &Report) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(report).map_err(|e| format!("report encode: {e}"))?;
    std::fs::write(&tmp, text + "\n").map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("write {}: {e}", path.display()))?;
    let md_path = path.with_file_name("leaderboard.md");
    let _ = std::fs::write(&md_path, render_markdown(report));
    Ok(())
}

/// Generate a human-readable GitHub-flavored Markdown benchmark leaderboard.
pub fn render_markdown(report: &Report) -> String {
    let mut s = String::new();
    s.push_str("# Vector Protocol — Benchmark Leaderboard\n\n");
    s.push_str(&format!(
        "- **Rules**: v{} | **Protocol**: v{} | **Window**: {}s | **Seeds**: {:?} | **Matches**: {}\n",
        report.rules,
        report.protocol_version,
        report.window_ticks / TICKS_PER_SECOND,
        report.seeds,
        report.matches.len()
    ));
    if !report.prompt_hash.is_empty() {
        s.push_str(&format!("- **Prompt digest**: `{}`\n", report.prompt_hash));
    }
    s.push_str("\n## Standings\n\n");
    s.push_str("| Rank | Entrant | Elo (95% CI) | P | W-D-L | Win Mode (Cmd/Dom/Scr) | Cmd OK | Bad/TO | ms/dec | tok/dec | 1st Fac | Peak M/s | Uplinks | Trade |\n");
    s.push_str("|---:|---|---:|---:|:---:|:---:|---:|:---:|---:|---:|---:|---:|---:|---:|\n");
    for (rank, st) in report.standings.iter().enumerate() {
        let fac = st
            .avg_first_factory_s
            .map(|t| format!("{t:.0}s"))
            .unwrap_or_else(|| "—".into());
        s.push_str(&format!(
            "| {} | **{}** | {:.1} ({:.0}–{:.0}) | {} | {}-{}-{} | {}/{}/{} | {:.1}% | {}/{} | {:.0} | {:.0} | {} | {:.1} | {:.1} | {:.2} |\n",
            rank + 1,
            st.name,
            st.rating,
            st.rating_ci_low,
            st.rating_ci_high,
            st.played,
            st.wins,
            st.draws,
            st.losses,
            st.wins_commander,
            st.wins_domination,
            st.wins_score,
            100.0 * st.command_validity,
            st.invalid_replies,
            st.timeouts,
            st.avg_decision_ms,
            st.tokens_per_decision,
            fac,
            st.avg_peak_metal_income,
            st.avg_uplinks_captured,
            st.value_traded_ratio,
        ));
    }
    s.push_str("\n## Matches\n\n");
    s.push_str("| # | Seed | Seat 0 (Cyan) | Seat 1 (Amber) | Winner | Reason | Duration | Replay |\n");
    s.push_str("|---:|---:|---|---|---|---|---:|---|\n");
    for (i, m) in report.matches.iter().enumerate() {
        let a = &report.entrants[m.seats[0]].name;
        let b = &report.entrants[m.seats[1]].name;
        let win = match (&m.error, m.winner) {
            (Some(e), _) => format!("ERROR: {e}"),
            (None, Some(w)) => report.entrants[w].name.clone(),
            (None, None) => "Draw".into(),
        };
        let dur_s = m.ticks / TICKS_PER_SECOND;
        let rep = m.replay.as_deref().unwrap_or("—");
        s.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {}:{:02} | `{}` |\n",
            i + 1,
            m.seed,
            a,
            b,
            win,
            m.win_reason,
            dur_s / 60,
            dur_s % 60,
            rep
        ));
    }
    s
}

pub fn print_standings(report: &Report) {
    println!(
        "{:<4} {:<18} {:>7} {:>11} {:>3} {:>7} {:>7} {:>7} {:>7} {:>8} {:>7} {:>7}",
        "rank",
        "entrant",
        "rating",
        "95% CI",
        "P",
        "W-D-L",
        "cmd ok",
        "bad/to",
        "ms/dec",
        "tok/dec",
        "1stFac",
        "peakM/s"
    );
    for (rank, s) in report.standings.iter().enumerate() {
        let fac = s
            .avg_first_factory_s
            .map(|t| format!("{t:.0}s"))
            .unwrap_or_else(|| "-".into());
        println!(
            "{:<4} {:<18} {:>7.1} {:>11} {:>3} {:>7} {:>6.1}% {:>7} {:>7.0} {:>8.0} {:>7} {:>7.1}",
            rank + 1,
            s.name,
            s.rating,
            format!("{:.0}-{:.0}", s.rating_ci_low, s.rating_ci_high),
            s.played,
            format!("{}-{}-{}", s.wins, s.draws, s.losses),
            100.0 * s.command_validity,
            format!("{}/{}", s.invalid_replies, s.timeouts),
            s.avg_decision_ms,
            s.tokens_per_decision,
            fac,
            s.avg_peak_metal_income,
        );
    }
}

/// Exclusive lock key for an endpoint's host (bots on localhost `vp-botd` are
/// stateless and shareable across concurrent matches; remote LLM GPU servers
/// serve one match at a time so latencies stay clean).
fn host_lock_key(cfg: &cluster::ClusterConfig, spec: &AgentSpec) -> Option<String> {
    let ep = cfg.endpoint(&spec.agent)?;
    if ep.base_url.contains("127.0.0.1:18890") || ep.base_url.contains("localhost:18890") {
        None
    } else {
        Some(ep.base_url.clone())
    }
}

/// Play the full round robin, writing `out/report.json`, `out/leaderboard.md`
/// and `out/replays/*.vpr`. Automatically resumes from an existing compatible
/// `report.json` unless `fresh` is true, and runs disjoint endpoint pairs in
/// parallel when `parallel` is true.
pub fn run(
    setup: &MatchSetup,
    entrants: Vec<Entrant>,
    seeds: Vec<u64>,
    out: &std::path::Path,
    cfg: &cluster::ClusterConfig,
    parallel: bool,
    fresh: bool,
) -> Result<Report, String> {
    if entrants.len() < 2 {
        return Err("a tournament needs at least two entrants".into());
    }
    let replays = out.join("replays");
    std::fs::create_dir_all(&replays).map_err(|e| format!("create {}: {e}", replays.display()))?;
    let report_path = out.join("report.json");
    let window_s = setup.window_ticks / TICKS_PER_SECOND;
    let specs: Vec<AgentSpec> = entrants
        .iter()
        .map(|e| e.agent_spec())
        .collect::<Result<_, _>>()?;
    let seat_configs: Vec<Seat> = specs.iter().map(|s| seat_of(s, cfg)).collect();

    let mut existing_matches = Vec::new();
    let mut done_keys: HashSet<(u64, [usize; 2])> = HashSet::new();
    if !fresh && report_path.is_file() {
        if let Ok(txt) = std::fs::read_to_string(&report_path)
            && let Ok(prev) = serde_json::from_str::<Report>(&txt)
            && prev.format == FORMAT
            && prev.version == VERSION
            && prev.rules == vp_sim::RULES_VERSION
            && prev.window_ticks == setup.window_ticks
            && prev.entrants == entrants
            && prev.seeds == seeds
        {
            for m in prev.matches {
                if m.error.is_none() {
                    done_keys.insert((m.seed, m.seats));
                    existing_matches.push(m);
                }
            }
            if !existing_matches.is_empty() {
                println!(
                    "resuming tournament: keeping {} completed matches from {}",
                    existing_matches.len(),
                    report_path.display()
                );
            }
        }
    }

    let report = Arc::new(Mutex::new(Report {
        format: FORMAT.into(),
        version: VERSION,
        roster_hash: setup.roster_hash.clone(),
        rules: vp_sim::RULES_VERSION,
        protocol_version: vp_protocol::PROTOCOL_VERSION,
        prompt_hash: llm::prompt_hash(window_s),
        window_ticks: setup.window_ticks,
        max_windows: setup.max_windows,
        seeds: seeds.clone(),
        entrants: entrants.clone(),
        seat_configs,
        matches: existing_matches,
        standings: Vec::new(),
    }));
    {
        let mut r = report.lock().unwrap();
        r.standings = standings(&r.entrants, &r.matches);
        write_report(&report_path, &r)?;
    }

    let plan = schedule(entrants.len(), &seeds);
    let total = plan.len();
    let pending: Vec<(usize, u64, [usize; 2])> = plan
        .into_iter()
        .enumerate()
        .filter(|(_, (seed, seats))| !done_keys.contains(&(*seed, *seats)))
        .map(|(idx, (seed, seats))| (idx, seed, seats))
        .collect();

    if pending.is_empty() {
        println!("all {total} matches already completed.");
        return Ok(report.lock().unwrap().clone());
    }

    // Group remaining matches into waves of disjoint LLM hosts when `parallel` is enabled.
    let mut waves: Vec<Vec<(usize, u64, [usize; 2])>> = Vec::new();
    if !parallel {
        for item in pending {
            waves.push(vec![item]);
        }
    } else {
        let mut remaining = pending;
        while !remaining.is_empty() {
            let mut wave = Vec::new();
            let mut busy_hosts: HashSet<String> = HashSet::new();
            let mut next_rem = Vec::new();
            for item in remaining {
                let (_, _, seats) = item;
                let h0 = host_lock_key(cfg, &specs[seats[0]]);
                let h1 = host_lock_key(cfg, &specs[seats[1]]);
                let conflict = h0.as_ref().is_some_and(|h| busy_hosts.contains(h))
                    || h1.as_ref().is_some_and(|h| busy_hosts.contains(h));
                if !conflict && wave.len() < 4 {
                    if let Some(h) = h0 {
                        busy_hosts.insert(h);
                    }
                    if let Some(h) = h1 {
                        busy_hosts.insert(h);
                    }
                    wave.push(item);
                } else {
                    next_rem.push(item);
                }
            }
            waves.push(wave);
            remaining = next_rem;
        }
    }

    for wave in waves {
        std::thread::scope(|scope| {
            let handles: Vec<_> = wave
                .into_iter()
                .map(|(k, seed, seats)| {
                    let report = Arc::clone(&report);
                    let specs = &specs;
                    let entrants = &entrants;
                    let replays = &replays;
                    let report_path = &report_path;
                    scope.spawn(move || {
                        let names = seats.map(|e| entrants[e].name.clone());
                        let start = Instant::now();
                        let rec = (|| -> Result<MatchRecord, String> {
                            let agents = [
                                make_agent(&specs[seats[0]], cfg, window_s)?,
                                make_agent(&specs[seats[1]], cfg, window_s)?,
                            ];
                            let seat_info: [Seat; 2] =
                                [seat_of(&specs[seats[0]], cfg), seat_of(&specs[seats[1]], cfg)];
                            let file = format!("seed{seed}-{}v{}.vpr", seats[0], seats[1]);
                            let path = replays.join(&file);
                            let f = std::fs::File::create(&path)
                                .map_err(|e| format!("create {}: {e}", path.display()))?;
                            let match_console = out.join("consoles").join(format!("seed{seed}-{}v{}", seats[0], seats[1]));
                            let _ = std::fs::create_dir_all(&match_console);
                            let m = MatchSetup {
                                seed,
                                console: Some(match_console),
                                ..setup.clone()
                            };
                            let (r, _) = play(&m, agents, &seat_info, Some(f), None)?;
                            Ok(record(seed, seats, &r, Some(format!("replays/{file}"))))
                        })();
                        let rec = rec.unwrap_or_else(|e| MatchRecord {
                            seed,
                            seats,
                            winner: None,
                            finished: false,
                            error: Some(e),
                            outcome: "Error".into(),
                            win_reason: "error".into(),
                            ticks: 0,
                            windows: 0,
                            checksum: String::new(),
                            replay: None,
                            players: Vec::new(),
                        });
                        let result = match (&rec.error, rec.winner) {
                            (Some(e), _) => format!("ERROR {e}"),
                            (None, Some(w)) => {
                                format!("{} wins ({})", entrants[w].name, rec.win_reason)
                            }
                            (None, None) => format!("draw ({})", rec.win_reason),
                        };
                        println!(
                            "[{}/{}] seed {seed}: {} vs {} -> {result} ({} windows, {:.1}s)",
                            k + 1,
                            total,
                            names[0],
                            names[1],
                            rec.windows,
                            start.elapsed().as_secs_f64()
                        );
                        let mut rep = report.lock().unwrap();
                        rep.matches.push(rec);
                        rep.standings = standings(&rep.entrants, &rep.matches);
                        let _ = write_report(report_path, &rep);
                    })
                })
                .collect();
            for h in handles {
                h.join().expect("match thread");
            }
        });
    }

    let final_report = report.lock().unwrap().clone();
    write_report(&report_path, &final_report)?;
    Ok(final_report)
}

/// Recompute standings from a report and check them against the stored ones.
pub fn rate(path: &str) -> Result<(Report, bool), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let report: Report = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    if report.format != FORMAT || (report.version != VERSION && report.version != 2) {
        return Err(format!("{path}: not a {FORMAT} v{VERSION} report"));
    }
    let fresh = standings(&report.entrants, &report.matches);
    let same = fresh == report.standings;
    Ok((
        Report {
            standings: fresh,
            ..report
        },
        same,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(seats: [usize; 2], winner: Option<usize>) -> MatchRecord {
        MatchRecord {
            seed: 1,
            seats,
            winner,
            finished: true,
            error: None,
            outcome: String::new(),
            win_reason: "commander".into(),
            ticks: 0,
            windows: 1,
            checksum: String::new(),
            replay: None,
            players: seats
                .iter()
                .map(|&e| PlayerRecord {
                    entrant: e,
                    decisions: 10,
                    commands: 4,
                    rejected: 1,
                    invalid_replies: 0,
                    timeouts: 0,
                    avg_decision_ms: 100.0,
                    prompt_tokens: 0,
                    completion_tokens: 0,
                    units_built: 0,
                    units_lost: 0,
                    value_destroyed: 0.0,
                    value_lost: 0.0,
                    avg_metal_floated: 0.0,
                    first_factory_s: Some(45.0),
                    peak_metal_income: 34.0,
                    uplinks_captured: 1,
                    max_tech_tier: 1,
                })
                .collect(),
        }
    }

    #[test]
    fn unfinished_matches_are_not_rated() {
        let entrants = vec![
            Entrant::parse("a=bot-easy").unwrap(),
            Entrant::parse("b=bot-hard").unwrap(),
        ];
        let mut cut = m([0, 1], None);
        cut.finished = false;
        let st = standings(&entrants, &[cut]);
        assert!(
            st.iter()
                .all(|s| s.played == 0 && s.draws == 0 && s.rating == 1500.0)
        );
        assert!(st.iter().all(|s| (s.command_validity - 0.75).abs() < 1e-12));
    }

    #[test]
    fn seeds_parse() {
        assert_eq!(parse_seeds("1,3-5, 9").unwrap(), vec![1, 3, 4, 5, 9]);
        assert!(parse_seeds("5-3").is_err());
        assert!(parse_seeds("").is_err());
    }

    #[test]
    fn entrants_parse() {
        let e = Entrant::parse("big=ornith").unwrap();
        assert_eq!((e.name.as_str(), e.spec.as_str()), ("big", "ornith"));
        assert_eq!(
            Entrant::parse("llm:ornith")
                .unwrap()
                .agent_spec()
                .unwrap()
                .agent,
            "ornith"
        );
        assert_eq!(Entrant::parse("bot-hard").unwrap().name, "bot-hard");
        assert!(Entrant::parse("python3 examples/agent.py").is_err());
    }

    #[test]
    fn schedule_plays_both_seats() {
        let s = schedule(3, &[7, 8]);
        assert_eq!(s.len(), 3 * 2 * 2);
        assert!(s.contains(&(7, [0, 2])) && s.contains(&(7, [2, 0])));
    }

    #[test]
    fn ratings_order_and_symmetry() {
        let ms = vec![
            m([0, 1], Some(0)),
            m([1, 0], Some(0)),
            m([0, 2], Some(0)),
            m([1, 2], Some(1)),
        ];
        let r = ratings(3, &ms);
        assert!(r[0] > r[1] && r[1] > r[2], "{r:?}");
        let r = ratings(2, &[m([0, 1], Some(0)), m([1, 0], Some(1))]);
        assert!(
            (r[0] - r[1]).abs() < 1e-9 && (r[0] - 1500.0).abs() < 1e-9,
            "{r:?}"
        );
        let mut rev = ms.clone();
        rev.reverse();
        assert!(ratings(3, &ms).iter().all(|v| v.is_finite()));
        assert_eq!(ratings(3, &ms), ratings(3, &rev));
    }

    #[test]
    fn standings_survive_a_json_round_trip_and_render_markdown() {
        let entrants = vec![
            Entrant::parse("a=bot-easy").unwrap(),
            Entrant::parse("b=bot-hard").unwrap(),
        ];
        let ms = vec![m([0, 1], Some(1)), m([1, 0], None)];
        let st = standings(&entrants, &ms);
        assert_eq!(st[0].name, "b");
        assert_eq!((st[0].wins, st[0].draws, st[0].losses), (1, 1, 0));
        assert!((st[0].command_validity - 0.75).abs() < 1e-12);
        let report = Report {
            format: FORMAT.into(),
            version: VERSION,
            roster_hash: String::new(),
            rules: vp_sim::RULES_VERSION,
            protocol_version: vp_protocol::PROTOCOL_VERSION,
            prompt_hash: "abc".into(),
            window_ticks: 200,
            max_windows: None,
            seeds: vec![1],
            entrants: entrants.clone(),
            seat_configs: Vec::new(),
            matches: ms,
            standings: st,
        };
        let back: Report = serde_json::from_str(&serde_json::to_string(&report).unwrap()).unwrap();
        assert_eq!(standings(&back.entrants, &back.matches), report.standings);
        let md = render_markdown(&back);
        assert!(md.contains("Vector Protocol — Benchmark Leaderboard"));
        assert!(md.contains("**b**"));
    }
}
