//! Match recording and replay.
//!
//! A replay log is JSON lines:
//!
//! 1. one `header` record: seed, map digest, roster digest, commander, decision
//!    window, window cap, and what sat in each seat;
//! 2. one `window` record per decision window: the tick, the world checksum at
//!    the start of the window, and the orders each seat returned (`null` for
//!    a seat that timed out or replied with unparseable orders);
//! 3. one `end` record: windows played, final tick, outcome, final checksum, and
//!    an FNV-1a hash over every preceding line.
//!
//! Replaying rebuilds the world from the header, checks that the map and
//! roster are the ones recorded, feeds the recorded orders back in at each
//! window and checks the window checksum before any seat acts. Any mismatch,
//! a missing `end` record, a hash mismatch or a log that runs out of windows
//! before the match does is an error naming where it went wrong.

use crate::{Orders, apply, drain_events, observe};
use serde::{Deserialize, Serialize};
use std::io::Write;
use vp_sim::{MatchConfig, PlayerId, Roster, World};

pub const FORMAT: &str = "vp-replay";
pub const VERSION: u32 = 3;

/// Who sat in a seat when the match was recorded. Every seat plays through
/// a chat endpoint and its orders are stored per window, so a replay never
/// re-runs any player's code. `label` (the agent's name) is informational.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Seat {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enable_thinking: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Header {
    pub format: String,
    pub version: u32,
    pub seed: u64,
    pub players: u8,
    pub commander: String,
    pub window_ticks: u32,
    pub max_windows: Option<u32>,
    pub roster_hash: String,
    pub map_hash: String,
    pub seats: Vec<Seat>,
    /// `vp_sim::RULES_VERSION` of the build that recorded the match (0 in
    /// logs from before it existed).
    #[serde(default)]
    pub rules: u32,
    /// `vp_protocol::PROTOCOL_VERSION` used for observations/commands.
    #[serde(default)]
    pub protocol_version: u32,
    /// Digest of the system prompt sent to LLM seats (empty if not set).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt_hash: String,
    /// True when recorded in multi-planet Interplanetary Warfare mode (`--system`).
    #[serde(default)]
    pub system_mode: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowRecord {
    /// 1-based window number.
    pub n: u32,
    pub tick: u32,
    /// World checksum at the start of the window, before any seat acts.
    pub checksum: String,
    /// One entry per seat.
    pub orders: Vec<Option<Orders>>,
    /// Per-seat cost of this window's decision (`None` when not measured).
    /// Informational only: replay never reads it, and logs without it still load.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stats: Vec<Option<SeatStats>>,
}

/// What one external seat's decision cost in one window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SeatStats {
    /// Wall-clock time from sending the observation to having orders.
    pub ms: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub commands: u32,
    pub rejected: u32,
}

/// Running totals of `SeatStats` up to some window, plus the latest window's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SeatTotals {
    pub decisions: u32,
    pub total: SeatStats,
    pub last: SeatStats,
}

impl SeatTotals {
    /// Completion tokens per second of decision time, over the whole match so far.
    pub fn tokens_per_s(&self) -> f64 {
        if self.total.ms == 0 {
            0.0
        } else {
            self.total.completion_tokens as f64 * 1000.0 / self.total.ms as f64
        }
    }

    /// The same for the latest decision only.
    pub fn last_tokens_per_s(&self) -> f64 {
        if self.last.ms == 0 {
            0.0
        } else {
            self.last.completion_tokens as f64 * 1000.0 / self.last.ms as f64
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EndRecord {
    pub windows: u32,
    pub ticks: u32,
    pub outcome: String,
    /// How the match ended (`commander`, `domination`, `elimination`, `score`, `draw`, `unfinished`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub win_reason: String,
    pub checksum: String,
    /// FNV-1a 64 over every preceding line, each including its `\n`.
    pub log_hash: String,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Line {
    Header(Header),
    Window(WindowRecord),
    End(EndRecord),
}

/// A fully parsed and integrity-checked log.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplayLog {
    pub header: Header,
    pub windows: Vec<WindowRecord>,
    pub end: EndRecord,
}

pub fn hex(v: u64) -> String {
    format!("{v:016x}")
}

struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
    fn bytes(&mut self, b: &[u8]) {
        for &x in b {
            self.0 ^= x as u64;
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }
}

/// Digest of the roster file the match ran with.
pub fn roster_hash(roster_json: &str) -> String {
    let mut h = Fnv::new();
    h.bytes(roster_json.as_bytes());
    hex(h.0)
}

/// Digest of the generated planet: terrain features, metal spots and starts.
pub fn map_hash(w: &World) -> String {
    let mut h = Fnv::new();
    let v3 = |h: &mut Fnv, p: vp_sim::V3| {
        h.u64(p.x.raw() as u64);
        h.u64(p.y.raw() as u64);
        h.u64(p.z.raw() as u64);
    };
    for f in &w.map.features {
        v3(&mut h, f.centre);
        h.u64(f.radius.raw() as u64);
        h.bytes(&[f.kind as u8]);
    }
    for s in &w.map.metal_spots {
        v3(&mut h, s.pos);
        h.u64(s.remaining.raw() as u64);
    }
    for p in &w.map.starts {
        v3(&mut h, *p);
    }
    for u in &w.map.uplinks {
        v3(&mut h, *u);
    }
    hex(h.0)
}

/// Digest of any string (such as the LLM system prompt).
pub fn text_hash(s: &str) -> String {
    let mut h = Fnv::new();
    h.bytes(s.as_bytes());
    hex(h.0)
}

/// Writes a log line by line, hashing as it goes, so a crashed match leaves a
/// log that is recognisably truncated rather than one that looks complete.
pub struct Recorder<W: Write> {
    out: W,
    hash: Fnv,
}

impl<W: Write> Recorder<W> {
    pub fn new(out: W, header: &Header) -> Result<Recorder<W>, String> {
        let mut r = Recorder {
            out,
            hash: Fnv::new(),
        };
        r.line(&Line::Header(header.clone()))?;
        Ok(r)
    }

    fn line(&mut self, l: &Line) -> Result<(), String> {
        let mut s = serde_json::to_string(l).map_err(|e| format!("replay encode: {e}"))?;
        s.push('\n');
        self.hash.bytes(s.as_bytes());
        self.out
            .write_all(s.as_bytes())
            .and_then(|_| self.out.flush())
            .map_err(|e| format!("replay write: {e}"))
    }

    pub fn window(&mut self, w: &WindowRecord) -> Result<(), String> {
        self.line(&Line::Window(w.clone()))
    }

    /// Writes the `end` record (its `log_hash` is filled in here) and returns
    /// the writer.
    pub fn finish(mut self, mut end: EndRecord) -> Result<W, String> {
        end.log_hash = hex(self.hash.0);
        self.line(&Line::End(end))?;
        Ok(self.out)
    }
}

impl ReplayLog {
    /// Serialise with a correct hash.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut r = Recorder::new(Vec::new(), &self.header).expect("in-memory write");
        for w in &self.windows {
            r.window(w).expect("in-memory write");
        }
        r.finish(self.end.clone()).expect("in-memory write")
    }

    pub fn parse(text: &str) -> Result<ReplayLog, String> {
        let (header, windows, end) = Self::parse_records(text)?;
        let end = end.ok_or_else(|| {
            format!(
                "replay log is truncated: no end record after window {} (the match was not recorded to the end)",
                windows.len()
            )
        })?;
        Ok(ReplayLog {
            header,
            windows,
            end,
        })
    }

    /// Parse a log that may still be being written: every complete record so
    /// far, and whether the match has ended. A half-written last line is left
    /// for the next read. Until the end record arrives, `end` holds the window
    /// count so far and an empty outcome.
    pub fn parse_open(text: &str) -> Result<(ReplayLog, bool), String> {
        let complete = &text[..text.rfind('\n').map_or(0, |i| i + 1)];
        let (header, windows, end) = Self::parse_records(complete)?;
        let finished = end.is_some();
        let end = end.unwrap_or(EndRecord {
            windows: windows.len() as u32,
            ticks: 0,
            outcome: String::new(),
            win_reason: String::new(),
            checksum: String::new(),
            log_hash: String::new(),
        });
        Ok((
            ReplayLog {
                header,
                windows,
                end,
            },
            finished,
        ))
    }

    fn parse_records(text: &str) -> Result<(Header, Vec<WindowRecord>, Option<EndRecord>), String> {
        let mut hash = Fnv::new();
        let mut header: Option<Header> = None;
        let mut windows: Vec<WindowRecord> = Vec::new();
        let mut end: Option<EndRecord> = None;
        let complete_last_line = text.ends_with('\n');
        let lines: Vec<&str> = text.split_terminator('\n').collect();
        if lines.is_empty() {
            return Err("replay log is empty".into());
        }
        for (i, raw) in lines.iter().enumerate() {
            let lineno = i + 1;
            if end.is_some() {
                return Err(format!("line {lineno}: data after the end record"));
            }
            let truncated_here = i + 1 == lines.len() && !complete_last_line;
            let rec: Line = serde_json::from_str(raw).map_err(|e| {
                if truncated_here {
                    format!(
                        "replay log is truncated: line {lineno} is cut off mid-record ({e}); \
                         the match was not recorded to the end"
                    )
                } else {
                    format!("line {lineno}: corrupt record: {e}")
                }
            })?;
            match rec {
                Line::Header(h) => {
                    if header.is_some() || lineno != 1 {
                        return Err(format!("line {lineno}: unexpected second header"));
                    }
                    if h.format != FORMAT {
                        return Err(format!("line 1: not a replay log (format {:?})", h.format));
                    }
                    if h.version != VERSION {
                        return Err(format!(
                            "line 1: replay format version {} is not supported (expected {VERSION})",
                            h.version
                        ));
                    }
                    if h.rules != vp_sim::RULES_VERSION {
                        return Err(format!(
                            "line 1: recorded under simulation rules {}{} but this build plays rules {}; \
                             the match cannot be replayed (record it again)",
                            h.rules,
                            if h.rules == 0 {
                                " (from before rules were versioned)"
                            } else {
                                ""
                            },
                            vp_sim::RULES_VERSION
                        ));
                    }
                    if h.seats.len() != h.players as usize {
                        return Err(format!(
                            "line 1: header lists {} seats for {} players",
                            h.seats.len(),
                            h.players
                        ));
                    }
                    header = Some(h);
                }
                Line::Window(w) => {
                    let h = header
                        .as_ref()
                        .ok_or_else(|| format!("line {lineno}: window before the header"))?;
                    let expect = windows.len() as u32 + 1;
                    if w.n != expect {
                        return Err(format!(
                            "line {lineno}: window {} out of sequence (expected window {expect})",
                            w.n
                        ));
                    }
                    if w.orders.len() != h.players as usize {
                        return Err(format!(
                            "line {lineno}: window {} has orders for {} seats, header has {}",
                            w.n,
                            w.orders.len(),
                            h.players
                        ));
                    }
                    windows.push(w);
                }
                Line::End(e) => {
                    if header.is_none() {
                        return Err(format!("line {lineno}: end record before the header"));
                    }
                    if e.log_hash != hex(hash.0) {
                        return Err(format!(
                            "replay log is corrupt: content hash {} does not match the recorded {} \
                             (the file was edited or damaged)",
                            hex(hash.0),
                            e.log_hash
                        ));
                    }
                    if e.windows as usize != windows.len() {
                        return Err(format!(
                            "line {lineno}: end record claims {} windows, log holds {}",
                            e.windows,
                            windows.len()
                        ));
                    }
                    end = Some(e);
                }
            }
            hash.bytes(raw.as_bytes());
            hash.bytes(b"\n");
        }
        let header = header.ok_or("replay log has no header")?;
        Ok((header, windows, end))
    }

    pub fn load(path: &str) -> Result<ReplayLog, String> {
        let text =
            std::fs::read_to_string(path).map_err(|e| format!("cannot read replay {path}: {e}"))?;
        ReplayLog::parse(&text).map_err(|e| format!("{path}: {e}"))
    }
}

/// Steps a recorded match one tick at a time, for viewers.
///
/// It follows the arena's window sequence exactly (checksum, drain events,
/// every seat observed, then each seat's recorded orders applied in seat
/// order) and checks every window checksum against the log, so a
/// viewer can never show a match that differs from the one recorded.
pub struct Replayer {
    pub world: World,
    pub log: ReplayLog,
    windows: u32,
    stopped: bool,
}

impl Replayer {
    pub fn new(log: ReplayLog, roster: Roster) -> Result<Replayer, String> {
        let h = &log.header;
        let cfg = MatchConfig {
            seed: h.seed,
            players: h.players,
        };
        let world = if h.system_mode {
            let mut w = World::new_system(&cfg, roster);
            w.spawn_system_bases(&h.commander)?;
            w
        } else {
            let mut w = World::new(&cfg, roster);
            w.spawn_commanders(&h.commander)?;
            w
        };
        if map_hash(&world) != h.map_hash {
            return Err(format!(
                "map mismatch: seed {} generated map {} but the log recorded {}",
                h.seed,
                map_hash(&world),
                h.map_hash
            ));
        }
        Ok(Replayer {
            world,
            log,
            windows: 0,
            stopped: false,
        })
    }

    /// True once the match is decided or the recorded window cap is reached.
    pub fn done(&self) -> bool {
        self.stopped || self.world.outcome.is_some()
    }

    /// Windows started so far (1-based number of the current window).
    pub fn windows(&self) -> u32 {
        self.windows
    }

    /// Advance one tick. Returns an error if the replay diverges from the log.
    pub fn step(&mut self) -> Result<(), String> {
        if self.done() {
            return Ok(());
        }
        let h = &self.log.header;
        if self.world.tick.is_multiple_of(h.window_ticks) {
            if h.max_windows.is_some_and(|m| self.windows >= m) {
                self.stopped = true;
                return Ok(());
            }
            self.windows += 1;
            let n = self.windows;
            let rec = self.log.windows.get(n as usize - 1).ok_or_else(|| {
                format!(
                    "replay log is short: it ends after window {}",
                    self.log.windows.len()
                )
            })?;
            let checksum = hex(self.world.checksum());
            if rec.tick != self.world.tick || rec.checksum != checksum {
                return Err(format!(
                    "replay diverged at window {n}: recorded tick {} checksum {}, replay has tick {} checksum {checksum}",
                    rec.tick, rec.checksum, self.world.tick
                ));
            }
            let events = drain_events(&mut self.world);
            // Simultaneous turns, as in the arena: every seat is observed from
            // the window-start world before any orders are applied.
            let seats = h.seats.len();
            for pid in 0..seats {
                observe(&mut self.world, PlayerId(pid as u8), &events);
            }
            for pid in 0..seats {
                if let Some(orders) = &rec.orders[pid] {
                    apply(&mut self.world, PlayerId(pid as u8), orders);
                }
            }
        }
        self.world.step();
        Ok(())
    }

    /// Decision cost per seat up to the current window (empty totals for logs
    /// recorded before stats were kept).
    pub fn seat_totals(&self) -> Vec<SeatTotals> {
        let mut out = vec![SeatTotals::default(); self.log.header.players as usize];
        for w in self.log.windows.iter().take(self.windows as usize) {
            for (i, st) in w.stats.iter().enumerate() {
                let (Some(st), Some(t)) = (st, out.get_mut(i)) else {
                    continue;
                };
                t.decisions += 1;
                t.total.ms += st.ms;
                t.total.prompt_tokens += st.prompt_tokens;
                t.total.completion_tokens += st.completion_tokens;
                t.total.commands += st.commands;
                t.total.rejected += st.rejected;
                t.last = *st;
            }
        }
        out
    }

    /// The most recent non-empty intent each seat had sent by the current tick.
    pub fn intents(&self) -> Vec<Option<&str>> {
        let mut out = vec![None; self.log.header.players as usize];
        for w in self.log.windows.iter().take(self.windows as usize) {
            for (i, o) in w.orders.iter().enumerate() {
                if let Some(o) = o.as_ref().filter(|o| !o.intent.is_empty()) {
                    out[i] = Some(o.intent.as_str());
                }
            }
        }
        out
    }
}
