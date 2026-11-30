//! Vector Protocol agent interface: observation and command schema.
//!
//! An agent receives one observation per decision window and returns a batch of
//! commands. Everything is plain JSON so any language or model can play; the
//! simulation validates every command and reports errors back to the agent
//! instead of silently dropping them.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use vp_sim::map::{self, MAP_HALF_X, MAP_HALF_Y, Medium, Terrain};
use vp_sim::roster::{Site, layer};
use vp_sim::sim::{
    DOMINATION_TICKS, DOMINATION_UPLINKS, Event, MAX_TICKS, Order, PlayerId, Stance,
    TICKS_PER_SECOND, UPLINK_ENERGY_RATE, UPLINK_METAL_RATE, UPLINK_SIGHT, World,
};
use vp_sim::{Fixed, V3};

pub mod replay;
pub mod text;

pub const PROTOCOL_VERSION: u32 = 4;

/// World units per coordinate unit (`lat` = Y / 10, `lon` = X / 10).
pub const COORD_SCALE: f64 = 10.0;
pub const SECTOR_ROWS: usize = 12;
pub const SECTOR_COLS: usize = 24;

/// World units per coordinate unit on the flat battlefield.
pub fn units_per_degree() -> f64 {
    COORD_SCALE
}

/// Seats see the battlefield in their own rotated frame: your home is at
/// `(0, +52)`, the central Uplink #0 is `(0, 0)`, and the enemy home is at
/// `(0, -52)`. Seat 1's frame is rotated 180 degrees (`map::mirror`), so both
/// seats read identical numbers for mirrored positions.
fn seat_frame(me: PlayerId, p: V3) -> V3 {
    if me.0 % 2 == 1 { map::mirror(p) } else { p }
}

/// Flat battlefield coordinates `(lat, lon) = (y / 10, x / 10)` in `me`'s frame.
pub fn to_lat_lon(me: PlayerId, p: V3) -> (f64, f64) {
    let [x, y, _] = seat_frame(me, p).to_f64();
    (y / COORD_SCALE, x / COORD_SCALE)
}

/// The ground-plane point at `(lat, lon)` in `me`'s frame. Computed in fixed
/// point so replays of recorded commands are exact on every platform.
pub fn from_lat_lon(me: PlayerId, lat: f32, lon: f32) -> V3 {
    let x = Fixed::from_f64(lon as f64 * COORD_SCALE);
    let y = Fixed::from_f64(lat as f64 * COORD_SCALE);
    seat_frame(me, map::surface(V3::new(x, y, Fixed::ZERO)))
}

fn round1(v: f64) -> f32 {
    ((v * 10.0).round() / 10.0) as f32
}

#[derive(Debug, Serialize)]
pub struct PlayerView {
    pub metal: f32,
    pub metal_cap: f32,
    pub energy: f32,
    pub energy_cap: f32,
    pub metal_income_per_s: f32,
    pub metal_demand_per_s: f32,
    pub energy_income_per_s: f32,
    pub energy_demand_per_s: f32,
    pub score: f32,
    pub uplinks_owned: usize,
    pub units: usize,
    pub structures: usize,
    pub commander_id: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct WreckView {
    pub id: u32,
    #[serde(skip_serializing_if = "is_zero_u8")]
    pub body: u8,
    pub lat: f32,
    pub lon: f32,
    pub metal: f32,
}

#[derive(Debug, Serialize)]
pub struct RadarContactView {
    #[serde(skip_serializing_if = "is_zero_u8")]
    pub body: u8,
    pub lat: f32,
    pub lon: f32,
    pub layer: &'static str,
}

#[derive(Debug, Serialize)]
pub struct BodyView {
    pub id: u8,
    pub name: &'static str,
    pub kind: &'static str,
    pub destroyed: bool,
    pub your_units: usize,
    pub enemy_visible: usize,
}

#[derive(Debug, Serialize)]
pub struct UplinkView {
    pub index: usize,
    pub lat: f32,
    pub lon: f32,
    /// `"you"`, `"enemy"`, or `"neutral"`.
    pub owner: &'static str,
    /// Control percentage in your frame: +100 yours, -100 enemy, 0 neutral.
    pub control_pct: i32,
}

#[derive(Debug, Serialize)]
pub struct UnitView {
    pub id: u32,
    #[serde(skip_serializing_if = "is_zero_u8")]
    pub body: u8,
    pub def: String,
    pub name: String,
    pub lat: f32,
    pub lon: f32,
    pub hp_pct: f32,
    pub order: String,
    /// Where a move or attack-move order leads (lat, lon).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_to: Option<(f32, f32)>,
    /// The entity an attack or build order is aimed at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_target: Option<u32>,
    /// Factories: units waiting in the build queue.
    pub queued: u32,
    /// Factories: whether the production queue repeats.
    pub repeat_queue: bool,
    /// Factories: compact summary of queued unit types (e.g. `4x land/assault_bot`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub queue_summary: String,
    /// Fabbers: additional foundations queued after the active build.
    pub build_queued: u32,
    /// Stockpiled strategic missiles (nukes / anti-nuke interceptors).
    #[serde(skip_serializing_if = "is_zero_u8")]
    pub ammo_stock: u8,
    /// Loaded drop-pods inside a `land/unit_cannon`.
    #[serde(skip_serializing_if = "is_zero_u8")]
    pub pod_count: u8,
    /// Paired teleporter id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked_to: Option<u32>,
    /// Number of units currently stowed inside a transport.
    #[serde(skip_serializing_if = "is_zero_u8")]
    pub cargo_count: u8,
    /// Unfinished structures: the fabber id currently assigned/queued to build it, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assigned_builder: Option<u32>,
    pub under_construction: bool,
    /// commander | fabber | factory | air_defense | recon | offense | structure
    pub role: String,
    pub max_hp: f32,
    /// Best per-shot damage x shots/second, ignoring armour multipliers.
    pub dps: f32,
    pub range: f32,
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub min_range: f32,
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub splash_radius: f32,
    pub speed: f32,
    pub sight: f32,
    pub anti_air: bool,
    pub armor_type: String,
    /// land | amphibious (land and lake beds) | water | air
    pub moves_in: String,
    /// Layers its weapons can hit: land, surface, underwater, seafloor, air, orbital.
    pub hits: Vec<&'static str>,
    /// Fabbers: how far beyond its own and the site's bodies its build arm
    /// reaches; it walks there before building.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_range: Option<f32>,
    /// Fabbers/factories: metal/s construction rate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_power: Option<f32>,
    /// aggressive | defensive | hold
    pub stance: &'static str,
    pub retreat_hp_pct: u8,
}

#[derive(Debug, Serialize)]
pub struct BuildableView {
    pub def: String,
    pub name: String,
    pub cost: f32,
    pub tier: u8,
    pub is_structure: bool,
    /// Seconds to build with a standard build arm; derived from cost / build rate.
    pub build_time_s: f32,
    pub role: String,
    /// Structures: where they may stand (land | land_or_water | water).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<&'static str>,
    /// Which of your currently standing builder/factory defs can build this.
    pub builders: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct CommandHelp {
    pub cmd: &'static str,
    pub args: &'static str,
    pub note: &'static str,
}

#[derive(Debug, Serialize)]
pub struct SpotView {
    pub lat: f32,
    pub lon: f32,
    /// An extractor (either side's) already stands here.
    pub taken: bool,
}

#[derive(Debug, Serialize)]
pub struct Observation {
    pub protocol_version: u32,
    pub player: u8,
    pub tick: u32,
    pub game_time_s: f32,
    pub time_remaining_s: f32,
    /// Remaining seconds of the 5-minute opening build/economy grace period (0 once live).
    pub grace_remaining_s: f32,
    pub you: PlayerView,
    /// World units per degree of arc (weapon ranges and sight are in world units).
    pub units_per_degree: f32,
    /// 12 latitude bands (north pole first) of 24 longitude sectors, 15 degrees
    /// each, starting at longitude -180: `.` open, `#` rock, `~` water,
    /// `o` metal, `U` uplink, `A` your mobile units, `S` your structures, `E` enemy.
    pub sectors: Vec<String>,
    /// Five neutral control nodes; holding 4+ for 300s wins by domination.
    pub uplinks: Vec<UplinkView>,
    pub domination_you_s: f32,
    pub domination_enemy_s: f32,
    pub domination_target_s: f32,
    pub domination_uplinks_needed: usize,
    /// The metal spots nearest your home, closest first; build
    /// `land/metal_extractor` on one.
    pub metal_spots: Vec<SpotView>,
    /// Verified-clear `(lat, lon)` slots near home where factories and structures fit.
    pub clear_sites: Vec<(f32, f32)>,
    /// Reclaimable metal wreckage piles visible on the battlefield.
    pub wrecks: Vec<WreckView>,
    /// Anonymous enemy contacts detected by radar outside visual sight.
    pub radar_contacts: Vec<RadarContactView>,
    /// Planetary bodies in multi-planet Interplanetary Warfare mode (`--system`).
    pub bodies: Vec<BodyView>,
    pub system_mode: bool,
    /// Unit def ids your current factories and fabbers can build.
    pub buildable: Vec<BuildableView>,
    pub own_units: Vec<UnitView>,
    pub own_structures: Vec<UnitView>,
    pub known_enemy: Vec<UnitView>,
    pub events: Vec<String>,
    /// Commands rejected last window, with reasons, so the agent can correct.
    pub command_errors: Vec<String>,
    pub commands: Vec<CommandHelp>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    Move {
        ids: Vec<u32>,
        lat: f32,
        lon: f32,
        #[serde(default)]
        attack_move: bool,
    },
    /// Move or attack-move a whole group of combat units by filter
    /// (`all_combat`, `idle_combat`, `land_combat`, `air_combat`, `naval_combat`,
    /// `idle_land`, `idle_air`, `idle_naval`, or a unit def id/suffix).
    MoveGroup {
        group: String,
        lat: f32,
        lon: f32,
        #[serde(default)]
        attack_move: bool,
    },
    Attack {
        ids: Vec<u32>,
        target: u32,
    },
    Build {
        fabber: u32,
        def: String,
        lat: f32,
        lon: f32,
        /// False (default) appends to the fabber's build queue; true replaces
        /// its active build and clears its queue.
        #[serde(default, skip_serializing_if = "is_false")]
        replace: bool,
    },
    /// Send a fabber back to one of your unfinished foundations (queues by default).
    /// `target: 0` (or null/omitted) assists the highest-cost/nearest unfinished foundation.
    Resume {
        fabber: u32,
        #[serde(default)]
        target: u32,
        #[serde(default, skip_serializing_if = "is_false")]
        replace: bool,
    },
    /// Cancel an unfinished foundation of yours (refunds 50% spent metal).
    Cancel { target: u32 },
    Train {
        factory: u32,
        def: String,
        #[serde(default = "one")]
        count: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repeat: Option<bool>,
        /// False (default) appends to the factory's queue; true clears the
        /// existing queue first before queueing the new units.
        #[serde(default, skip_serializing_if = "is_false")]
        replace: bool,
    },
    /// Toggle a factory's repeating production queue.
    Repeat { factory: u32, enabled: bool },
    Rally {
        factory: u32,
        lat: f32,
        lon: f32,
    },
    /// Set autonomous stance (`aggressive`, `defensive`, `hold`) and optional
    /// auto-retreat HP percentage (`0` disables, `10..=80` retreats toward home).
    SetStance {
        ids: Vec<u32>,
        stance: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retreat_hp_pct: Option<u8>,
    },
    /// Repair a damaged friendly unit/structure (or assist a friendly factory).
    Repair {
        #[serde(default)]
        fabber: u32,
        #[serde(default)]
        target: u32,
    },
    /// Reclaim metal from a battlefield wreckage pile id (0 or omitted = nearest visible wreck).
    Reclaim {
        #[serde(default)]
        fabber: u32,
        #[serde(default)]
        wreck: u32,
    },
    /// Escort a friendly unit (follow & defend, repair if fabber) or assist a friendly factory.
    Guard { ids: Vec<u32>, target: u32 },
    /// Patrol continuously back and forth between current position and `(lat, lon)`.
    Patrol { ids: Vec<u32>, lat: f32, lon: f32 },
    /// Launch a stockpiled strategic nuclear missile from a nuke launcher or nuclear sub.
    LaunchNuke { launcher: u32, lat: f32, lon: f32 },
    /// Link two completed friendly teleporters so ground units warp between them.
    LinkTeleporter { a: u32, b: u32 },
    /// Order a transport (`air/transport` or `orbital/orbital_lander`) to pick up `unit` and airlift it to `(lat, lon)`.
    Airlift {
        transport: u32,
        unit: u32,
        lat: f32,
        lon: f32,
    },
    /// Fire loaded drop pods from a `land/unit_cannon` toward `(lat, lon)`.
    LaunchPods { cannon: u32, lat: f32, lon: f32 },
    /// Transfer interplanetary ships/landers to planetary body `body`.
    Transfer { ids: Vec<u32>, body: u8 },
    /// Ignite 3+ Impulse Thrusters on `source_body` to smash it into `target_body`!
    LaunchPlanet { source_body: u8, target_body: u8 },
    /// Fire 3+ Solaris Beam Nodes on `source_body` at `target_body`!
    FireAnnihilaser { source_body: u8, target_body: u8 },
    Stop {
        ids: Vec<u32>,
    },
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero_f32(v: &f32) -> bool {
    *v <= 0.0
}

fn one() -> u32 {
    1
}

/// An agent's reply for one window.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Orders {
    /// Free text shown to spectators; ignored by the simulation.
    pub intent: String,
    /// Optional short strategy scratchpad echoed back to the model next window.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub commands: Vec<Command>,
}

/// Strict serde deserializer (used for replay logs and tests); also accepts
/// common model variants (`{"build": {...}}`, `"type"` for `"def"`, bare
/// number for `ids`).
impl<'de> Deserialize<'de> for Orders {
    fn deserialize<D>(d: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Raw {
            #[serde(default)]
            intent: String,
            #[serde(default)]
            note: String,
            #[serde(default)]
            commands: Vec<serde_json::Value>,
        }
        let raw = Raw::deserialize(d)?;
        let mut commands = Vec::with_capacity(raw.commands.len());
        for v in raw.commands {
            commands.push(normalise_command(v).map_err(serde::de::Error::custom)?);
        }
        Ok(Orders {
            intent: raw.intent,
            note: raw.note,
            commands,
        })
    }
}

/// Repair minor syntax slips LLMs occasionally emit inside JSON replies
/// Repair common LLM JSON slips so minor formatting typos do not drop a turn
/// (outside string literals only):
/// - bare `#` prefixes on unit IDs (`"fabber":#68`, `[#37,#39]`)
/// - unary `+` on positive numbers (`"lon":+3.0`)
/// - leading zeros on numbers (`"lat":00.0`, `"lon":-00.5`, `"target":007`)
/// - stray closing quote after a number (`"lon":2.0"}` or `"lon":-7.4",`)
/// - missing/misplaced closing quote before `:` on a key (`"lon:-8.0`, `"lon:0.0"`, `"lon:"-12.0"`)
/// - bare `"#id"` sequence inside a command object (`{"cmd":"move","#46","#48",...}`)
/// - trailing commas before `}` or `]`
/// - unquoted ASCII object keys (`{lat:1.0,lon:-18.0}`)
/// - missing `"cmd":` key on a command verb (`{"guard","ids":[...]}` -> `{"cmd":"guard","ids":[...]}`)
/// - misplaced `]` inside a command object (`...true]}` / `...true]}}`) and dropped outer `]}`
pub fn sanitize_llm_json(src: &str) -> String {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(n + 16);
    let mut i = 0;
    let mut in_str = false;
    let mut esc = false;
    let mut last_sig: u8 = 0; // last significant non-whitespace byte emitted outside string
    let mut stack: Vec<u8> = Vec::new();
    while i < n {
        let b = bytes[i];
        if in_str {
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
                last_sig = b'"';
            }
            i += ch.len_utf8();
            continue;
        }
        // Outside a string literal:
        // 1. Bare `#123` ID prefix -> strip `#`
        if b == b'#' && i + 1 < n && bytes[i + 1].is_ascii_digit() {
            i += 1;
            continue;
        }
        // 2. Unary `+3.0` after `:`, `[`, `,` -> strip `+`
        if b == b'+'
            && matches!(last_sig, b':' | b'[' | b',')
            && i + 1 < n
            && bytes[i + 1].is_ascii_digit()
        {
            i += 1;
            continue;
        }
        // 2b. Leading zeros on numeric literals after `:`, `[`, `,`, `-`
        // (`00.0` -> `0.0`, `-00.5` -> `-0.5`, `007` -> `7`).
        if b == b'0'
            && matches!(last_sig, b':' | b'[' | b',' | b'-')
            && i + 1 < n
            && bytes[i + 1].is_ascii_digit()
        {
            i += 1;
            continue;
        }
        // 3. Stray closing quote after a number before `,`, `}`, `]` (`"lon":2.0"}`)
        if b == b'"' && last_sig.is_ascii_digit() {
            let mut j = i + 1;
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < n && matches!(bytes[j], b',' | b'}' | b']') {
                i += 1;
                continue;
            }
        }
        // 3b. Shorthand `{"guard","ids":...}` -> `{"cmd":"guard","ids":...}`
        if b == b'"' && last_sig == b'{' {
            let mut j = i + 1;
            while j < n && (bytes[j].is_ascii_alphabetic() || bytes[j] == b'_') {
                j += 1;
            }
            if j > i + 1 && j < n && bytes[j] == b'"' {
                let mut k = j + 1;
                while k < n && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k < n && bytes[k] == b',' {
                    out.push_str("\"cmd\":");
                    out.push_str(&src[i..=j]);
                    last_sig = b'"';
                    i = j + 1;
                    continue;
                }
            }
        }
        // 3c. Bare `"#46","#48",...` sequence inside an object (omitted `"ids":[...]`)
        if b == b'"' && last_sig == b',' && stack.last() == Some(&b'{') {
            let mut p = i;
            let mut ids: Vec<&str> = Vec::new();
            let mut valid_seq = false;
            loop {
                while p < n && bytes[p].is_ascii_whitespace() {
                    p += 1;
                }
                if p + 2 < n && bytes[p] == b'"' && bytes[p + 1] == b'#' && bytes[p + 2].is_ascii_digit() {
                    let d_start = p + 2;
                    let mut d_end = d_start;
                    while d_end < n && bytes[d_end].is_ascii_digit() {
                        d_end += 1;
                    }
                    if d_end < n && bytes[d_end] == b'"' {
                        let mut after = d_end + 1;
                        while after < n && bytes[after].is_ascii_whitespace() {
                            after += 1;
                        }
                        if after < n && matches!(bytes[after], b',' | b'}') {
                            ids.push(&src[d_start..d_end]);
                            p = after;
                            valid_seq = true;
                            if bytes[p] == b',' {
                                // Peek if next token is also `"#<digits>"`.
                                let mut q = p + 1;
                                while q < n && bytes[q].is_ascii_whitespace() {
                                    q += 1;
                                }
                                if q + 2 < n
                                    && bytes[q] == b'"'
                                    && bytes[q + 1] == b'#'
                                    && bytes[q + 2].is_ascii_digit()
                                {
                                    p = q;
                                    continue;
                                }
                            }
                        }
                    }
                }
                break;
            }
            if valid_seq && !ids.is_empty() {
                out.push_str("\"ids\":[");
                for (k, id) in ids.iter().enumerate() {
                    if k > 0 {
                        out.push(',');
                    }
                    out.push_str(id);
                }
                out.push(']');
                last_sig = b']';
                i = p;
                continue;
            }
        }
        // 3d. Missing/misplaced closing quote on an object key before `:`
        // (`"lon:-8.0,`, `"lon:0.0"`, `"lon:"-12.0"` -> `"lon":...`).
        if b == b'"' && matches!(last_sig, b'{' | b',') && stack.last() == Some(&b'{') {
            let mut j = i + 1;
            if j < n && (bytes[j].is_ascii_alphabetic() || bytes[j] == b'_') {
                while j < n && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                    j += 1;
                }
                if j > i + 1 && j < n && bytes[j] == b':' {
                    out.push('"');
                    out.push_str(&src[i + 1..j]);
                    out.push_str("\":");
                    last_sig = b':';
                    i = j + 1;
                    // If `:` is immediately followed by a stray unclosed `"` before a bare number
                    // (e.g. `"lon:"-12.0,` with no closing quote), drop that stray `"`.
                    if i < n && bytes[i] == b'"' {
                        let mut k = i + 1;
                        if k < n && matches!(bytes[k], b'-' | b'+') {
                            k += 1;
                        }
                        let dig_start = k;
                        while k < n && (bytes[k].is_ascii_digit() || bytes[k] == b'.') {
                            k += 1;
                        }
                        if k > dig_start && k < n && matches!(bytes[k], b',' | b'}' | b']') {
                            i += 1;
                        }
                    }
                    continue;
                }
            }
        }
        // 4. Trailing comma before `}` or `]`
        if b == b',' {
            let mut j = i + 1;
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < n && matches!(bytes[j], b'}' | b']') {
                i += 1;
                continue;
            }
        }
        // 5. Unquoted ASCII identifier key after `{` or `,` (`{lat:1.0,lon:-18.0}`)
        if matches!(last_sig, b'{' | b',') && (b.is_ascii_alphabetic() || b == b'_') {
            let mut j = i;
            while j < n && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            let mut k = j;
            while k < n && bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < n && bytes[k] == b':' {
                out.push('"');
                out.push_str(&src[i..j]);
                out.push('"');
                last_sig = b'"';
                i = j;
                continue;
            }
        }
        // 6. Container-stack bracket mismatch repair:
        // - Stray `]` inside an object (`...true]}` or `...true]}}` or `...617]},{...}`)
        // - `}` closing an outer `{` while an inner `[` is still open -> emit `]` first
        if b == b']' && stack.last() == Some(&b'{') {
            let mut j = i + 1;
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= n || matches!(bytes[j], b'}' | b',') {
                i += 1;
                continue;
            }
        }
        if b == b'}' && stack.last() == Some(&b'[') && stack.len() >= 2 && stack[stack.len() - 2] == b'{' {
            stack.pop();
            out.push(']');
            stack.pop();
            out.push('}');
            last_sig = b'}';
            i += 1;
            continue;
        }
        let ch = src[i..].chars().next().unwrap();
        out.push(ch);
        if b == b'"' {
            in_str = true;
        } else if !b.is_ascii_whitespace() {
            if b == b'{' || b == b'[' {
                stack.push(b);
            } else if (b == b'}' && stack.last() == Some(&b'{'))
                || (b == b']' && stack.last() == Some(&b'['))
            {
                stack.pop();
            }
            last_sig = b;
        }
        i += ch.len_utf8();
    }
    // 7. Auto-close dropped outer `]`/`}` at EOF when the last command object already closed cleanly.
    if !in_str && matches!(last_sig, b'}' | b']') && !stack.is_empty() {
        while let Some(open) = stack.pop() {
            out.push(if open == b'{' { '}' } else { ']' });
        }
    }
    out
}

/// Extract a JSON string field value `"<key>" : "<val>"` from raw/truncated text.
fn extract_json_string_field(raw: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let start = raw.find(&needle)?;
    let bytes = raw.as_bytes();
    let mut i = start + needle.len();
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b':' {
        return None;
    }
    i += 1;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'"' {
        return None;
    }
    let val_start = i;
    i += 1;
    let mut esc = false;
    while i < bytes.len() {
        let b = bytes[i];
        if esc {
            esc = false;
        } else if b == b'\\' {
            esc = true;
        } else if b == b'"' {
            return serde_json::from_str::<String>(&raw[val_start..=i]).ok();
        }
        i += 1;
    }
    None
}

impl Orders {
    /// Salvage valid commands from a truncated or partially corrupted JSON
    /// orders reply (e.g. cut-off trailing command, missing `]}`, or one
    /// garbled command object inside `"commands":[...]`). Returns `Some` if at
    /// least one valid command was recovered.
    pub fn salvage_commands(raw: &str) -> Option<(Orders, Vec<String>)> {
        let cmd_pos = raw.find("\"commands\"")?;
        let bytes = raw.as_bytes();
        let mut i = cmd_pos + "\"commands\"".len();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b':' {
            return None;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'[' {
            return None;
        }
        i += 1;

        let mut commands = Vec::new();
        let mut parse_errors = Vec::new();
        let mut idx = 0usize;
        while i < bytes.len() {
            // Advance to next `{` or closing `]`.
            while i < bytes.len() && bytes[i] != b'{' && bytes[i] != b']' {
                i += 1;
            }
            if i >= bytes.len() || bytes[i] == b']' {
                break;
            }
            let obj_start = i;
            let mut depth = 0i32;
            let mut in_str = false;
            let mut esc = false;
            let mut obj_end = None;
            while i < bytes.len() {
                let b = bytes[i];
                if in_str {
                    if esc {
                        esc = false;
                    } else if b == b'\\' {
                        esc = true;
                    } else if b == b'"' {
                        in_str = false;
                    }
                } else {
                    match b {
                        b'"' => in_str = true,
                        b'{' => depth += 1,
                        b'}' => {
                            depth -= 1;
                            if depth == 0 {
                                obj_end = Some(i);
                                i += 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                i += 1;
            }
            let Some(end) = obj_end else {
                // Truncated final command object at EOF: stop cleanly and keep all earlier valid commands.
                break;
            };
            let slice = &raw[obj_start..=end];
            let parsed = serde_json::from_str::<serde_json::Value>(slice)
                .or_else(|_| serde_json::from_str::<serde_json::Value>(&sanitize_llm_json(slice)));
            match parsed {
                Ok(v) => match normalise_command(v) {
                    Ok(cmd) => commands.push(cmd),
                    Err(e) => parse_errors.push(format!("command {idx} malformed: {e}")),
                },
                Err(e) => parse_errors.push(format!("command {idx} malformed: {e}")),
            }
            idx += 1;
        }

        if commands.is_empty() {
            return None;
        }
        let intent = extract_json_string_field(raw, "intent").unwrap_or_default();
        let note: String = extract_json_string_field(raw, "note")
            .unwrap_or_default()
            .chars()
            .take(320)
            .collect();
        Some((
            Orders {
                intent,
                note,
                commands,
            },
            parse_errors,
        ))
    }

    /// Parse a model JSON object with **per-command fault tolerance**: if one
    /// command in `commands` is malformed (e.g., missing a required field) or
    /// the tail of `commands` was truncated/corrupted, the valid commands still
    /// execute and a descriptive error is returned for each skipped command so
    /// the model can correct it next turn.
    pub fn parse_tolerant(json: &str) -> Result<(Orders, Vec<String>), String> {
        let cleaned = sanitize_llm_json(json);
        let val: serde_json::Value = match serde_json::from_str(json)
            .or_else(|_| serde_json::from_str(&cleaned))
        {
            Ok(v) => v,
            Err(e) => {
                if let Some(salvaged) = Self::salvage_commands(json)
                    .or_else(|| Self::salvage_commands(&cleaned))
                {
                    return Ok(salvaged);
                }
                return Err(format!("invalid JSON: {e}"));
            }
        };
        let obj = val
            .as_object()
            .ok_or_else(|| "reply root must be a JSON object".to_string())?;
        let intent = obj
            .get("intent")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let note = obj
            .get("note")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(320)
            .collect::<String>();
        let mut commands = Vec::new();
        let mut parse_errors = Vec::new();
        if let Some(arr) = obj.get("commands").and_then(|v| v.as_array()) {
            for (i, item) in arr.iter().enumerate() {
                match normalise_command(item.clone()) {
                    Ok(cmd) => commands.push(cmd),
                    Err(e) => parse_errors.push(format!("command {i} malformed: {e}")),
                }
            }
        } else if obj.contains_key("commands") && !obj["commands"].is_null() {
            return Err("'commands' must be a JSON array".into());
        } else if !obj.contains_key("intent") && !obj.contains_key("commands") {
            return Err("JSON object must contain 'commands' (and optionally 'intent')".into());
        }
        Ok((
            Orders {
                intent,
                note,
                commands,
            },
            parse_errors,
        ))
    }
}

fn coerce_u32(v: &serde_json::Value) -> Option<serde_json::Value> {
    match v {
        serde_json::Value::Number(_) => Some(v.clone()),
        serde_json::Value::String(s) => s
            .trim()
            .trim_start_matches('#')
            .parse::<u32>()
            .ok()
            .map(|n| serde_json::Value::Number(n.into())),
        _ => None,
    }
}

fn coerce_f32(v: &serde_json::Value) -> Option<serde_json::Value> {
    match v {
        serde_json::Value::Number(_) => Some(v.clone()),
        serde_json::Value::String(s) => s
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .and_then(serde_json::Number::from_f64)
            .map(serde_json::Value::Number),
        _ => None,
    }
}

fn normalise_fields(m: &mut serde_json::Map<String, serde_json::Value>) {
    use serde_json::Value;
    if let Some(Value::String(c)) = m.get("cmd").cloned() {
        let lower = c.trim().to_ascii_lowercase();
        if lower == "finish" || lower == "assist" {
            m.insert("cmd".to_string(), Value::String("resume".to_string()));
        }
    }
    let is_reclaim = m.get("cmd").and_then(|v| v.as_str()) == Some("reclaim");
    let is_repair = m.get("cmd").and_then(|v| v.as_str()) == Some("repair");
    let is_resume = m.get("cmd").and_then(|v| v.as_str()) == Some("resume");
    let is_build = m.get("cmd").and_then(|v| v.as_str()) == Some("build");
    if is_reclaim && !m.contains_key("wreck") {
        if let Some(t) = m.remove("target") {
            m.insert("wreck".to_string(), t);
        }
    }
    if is_reclaim || is_repair {
        for opt_key in ["fabber", "target", "wreck"] {
            if m.get(opt_key).is_some_and(Value::is_null) {
                m.remove(opt_key);
            }
        }
    }
    if is_resume && m.get("target").is_some_and(Value::is_null) {
        m.remove("target");
    }
    if is_build && !m.contains_key("lat") && !m.contains_key("lon") {
        // Sentinel outside valid map bounds (-46..46, -70..70): lets mobile-unit
        // `build` orders reach apply() factory delegation while structures still
        // get a clean error requiring lat/lon.
        m.insert("lat".to_string(), serde_json::json!(999.0));
        m.insert("lon".to_string(), serde_json::json!(999.0));
    }
    if let Some(t) = m.remove("type") {
        m.entry("def".to_string()).or_insert(t);
    }
    if let Some(t) = m.remove("unit_type") {
        m.entry("def".to_string()).or_insert(t);
    }
    if let Some(id) = m.remove("id") {
        if !m.contains_key("ids") {
            m.insert("ids".to_string(), id);
        }
    }
    if let Some(ids) = m.get("ids").cloned() {
        match ids {
            Value::Number(_) | Value::String(_) => {
                if let Some(n) = coerce_u32(&ids) {
                    m.insert("ids".to_string(), Value::Array(vec![n]));
                }
            }
            Value::Array(arr) => {
                let fixed: Vec<Value> = arr
                    .into_iter()
                    .filter(|x| !x.is_null())
                    .map(|x| coerce_u32(&x).unwrap_or(x))
                    .collect();
                m.insert("ids".to_string(), Value::Array(fixed));
            }
            _ => {}
        }
    }
    for key in [
        "fabber",
        "factory",
        "target",
        "wreck",
        "transport",
        "unit",
        "launcher",
        "cannon",
        "a",
        "b",
        "count",
        "retreat_hp_pct",
        "body",
        "source_body",
        "target_body",
    ] {
        if let Some(v) = m.get(key).cloned()
            && let Some(n) = coerce_u32(&v)
        {
            m.insert(key.to_string(), n);
        }
    }
    for fkey in ["lat", "lon"] {
        if let Some(v) = m.get(fkey).cloned()
            && let Some(n) = coerce_f32(&v)
        {
            m.insert(fkey.to_string(), n);
        }
    }
    for bkey in ["repeat", "replace", "attack_move", "enabled"] {
        if let Some(Value::Number(n)) = m.get(bkey).cloned()
            && let Some(i) = n.as_i64()
        {
            m.insert(bkey.to_string(), Value::Bool(i != 0));
        }
    }
}

fn normalise_command(v: serde_json::Value) -> Result<Command, String> {
    use serde_json::Value;
    let obj = v
        .as_object()
        .ok_or_else(|| format!("command is not an object: {v}"))?;
    if obj.contains_key("cmd") {
        let mut m = obj.clone();
        normalise_fields(&mut m);
        return serde_json::from_value(Value::Object(m)).map_err(|e| e.to_string());
    }
    if obj.len() == 1 {
        let (name, inner) = obj.iter().next().unwrap();
        if let Some(inner_obj) = inner.as_object() {
            let mut m = inner_obj.clone();
            normalise_fields(&mut m);
            m.insert("cmd".to_string(), Value::String(name.clone()));
            return serde_json::from_value(Value::Object(m)).map_err(|e| e.to_string());
        }
    }
    Err(format!("unrecognised command shape: {v}"))
}

#[derive(Debug, Serialize)]
pub struct CommandError {
    pub index: usize,
    pub error: String,
}

fn order_name(o: &Order) -> &'static str {
    match o {
        Order::Idle => "idle",
        Order::MoveTo(..) => "move",
        Order::AttackMove(..) => "attack_move",
        Order::Attack(_) => "attack",
        Order::Build(_) => "build",
        Order::Repair(_) => "repair",
        Order::Reclaim(_) => "reclaim",
        Order::Guard(_) => "guard",
        Order::Patrol(..) => "patrol",
        Order::AirliftLoad(..) => "airlift_load",
        Order::AirliftDrop(_) => "airlift_drop",
    }
}

fn role_of(d: &vp_sim::roster::UnitDef) -> &'static str {
    if d.is_commander {
        "commander"
    } else if d.is_factory {
        "factory"
    } else if d.is_fabber {
        "fabber"
    } else if d.is_air_defense {
        "air_defense"
    } else if d.is_recon {
        "recon"
    } else if d.is_structure {
        "structure"
    } else if d.is_offense {
        "offense"
    } else {
        "unit"
    }
}

fn unit_view(
    w: &World,
    me: PlayerId,
    e: &vp_sim::sim::Entity,
    assigned: &BTreeMap<u32, u32>,
) -> UnitView {
    let d = &w.roster.units[e.def];
    let hp_pct = if e.max_hp.raw() > 0 {
        (e.hp.to_f64() / e.max_hp.to_f64() * 100.0).clamp(0.0, 100.0) as f32
    } else {
        0.0
    };
    let mut dps = Fixed::ZERO;
    let mut range = Fixed::ZERO;
    let mut min_range = Fixed::ZERO;
    let mut splash_radius = Fixed::ZERO;
    let mut anti_air = false;
    for wp in &d.weapons {
        let dmg = wp
            .ammo
            .iter()
            .map(|a| a.damage)
            .fold(Fixed::ZERO, |m, x| m.max(x));
        let splash = wp
            .ammo
            .iter()
            .map(|a| a.splash_radius)
            .fold(Fixed::ZERO, |m, x| m.max(x));
        let d_ps = dmg * wp.shots_per_second;
        if d_ps > dps {
            dps = d_ps;
        }
        range = range.max(wp.range);
        if wp.min_range > Fixed::ZERO {
            min_range = min_range.max(wp.min_range);
        }
        splash_radius = splash_radius.max(splash);
        anti_air |= wp.targets_air();
    }
    let queue_summary = if e.owner == me && !e.queue.is_empty() {
        let mut counts: Vec<(usize, u32)> = Vec::new();
        for qi in &e.queue {
            if let Some(entry) = counts.iter_mut().find(|(di, _)| *di == qi.def) {
                entry.1 += 1;
            } else {
                counts.push((qi.def, 1));
            }
        }
        counts
            .into_iter()
            .map(|(di, n)| format!("{n}x {}", w.roster.units[di].id))
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        String::new()
    };
    let (lat, lon) = to_lat_lon(me, e.pos);
    let at = |p: V3| {
        let (lat, lon) = to_lat_lon(me, p);
        (round1(lat), round1(lon))
    };
    let (order_to, order_target) = match e.order {
        Order::MoveTo(p) | Order::AttackMove(p) | Order::Patrol(_, p) | Order::AirliftDrop(p) => {
            (Some(at(p)), None)
        }
        Order::Attack(id)
        | Order::Build(id)
        | Order::Repair(id)
        | Order::Reclaim(id)
        | Order::Guard(id)
        | Order::AirliftLoad(id, _) => (None, Some(id)),
        Order::Idle => (None, None),
    };
    UnitView {
        id: e.id,
        body: e.body,
        def: d.id.clone(),
        name: d.name.clone(),
        lat: round1(lat),
        lon: round1(lon),
        hp_pct,
        order: order_name(&e.order).to_string(),
        order_to,
        order_target,
        queued: e.queue.len() as u32,
        repeat_queue: e.repeat_queue,
        queue_summary,
        build_queued: live_build_queue_len(w, e) as u32,
        ammo_stock: e.ammo_stock,
        pod_count: e.pod_magazine.len() as u8,
        linked_to: e.linked_to,
        cargo_count: e.cargo.len() as u8,
        assigned_builder: if e.under_construction && e.owner == me {
            assigned.get(&e.id).copied()
        } else {
            None
        },
        under_construction: e.under_construction,
        role: role_of(d).to_string(),
        max_hp: e.max_hp.to_f64() as f32,
        dps: dps.to_f64() as f32,
        range: range.to_f64() as f32,
        min_range: min_range.to_f64() as f32,
        splash_radius: splash_radius.to_f64() as f32,
        speed: d.speed.to_f64() as f32,
        sight: d.sight.to_f64() as f32,
        anti_air,
        armor_type: d.armor_type.clone(),
        moves_in: match d.medium {
            Medium::Land => "land",
            Medium::Amphibious => "amphibious",
            Medium::Water => "water",
            Medium::Free => "air",
        }
        .to_string(),
        hits: layer_names(d.weapons.iter().fold(0, |m, w| m | w.layers)),
        build_range: (d.build_range > Fixed::ZERO && !d.is_structure)
            .then(|| d.build_range.to_f64() as f32),
        build_power: (d.build_power > Fixed::ZERO).then(|| d.build_power.to_f64() as f32),
        stance: e.stance.as_str(),
        retreat_hp_pct: e.retreat_hp_pct,
    }
}

fn site_name(s: Site) -> &'static str {
    match s {
        Site::Land => "land",
        Site::LandOrWater => "land_or_water",
        Site::Water => "water",
    }
}

fn layer_names(bits: u8) -> Vec<&'static str> {
    [
        (layer::LAND, "land"),
        (layer::SURFACE, "surface"),
        (layer::UNDERWATER, "underwater"),
        (layer::SEAFLOOR, "seafloor"),
        (layer::AIR, "air"),
        (layer::ORBITAL, "orbital"),
    ]
    .into_iter()
    .filter(|(b, _)| bits & b != 0)
    .map(|(_, n)| n)
    .collect()
}

/// Whether point `pos` on `body` is currently inside the visual sight radius of
/// any of `me`'s entities or owned Uplinks (radars grant radar blips beyond 160u).
pub fn in_sight_on_body(w: &World, me: PlayerId, body: u8, pos: V3) -> bool {
    let uplink_r2 = Fixed::from_int(UPLINK_SIGHT * UPLINK_SIGHT);
    if w.uplinks
        .iter()
        .any(|u| u.body == body && u.owner == Some(me) && pos.dist2(u.pos) <= uplink_r2)
    {
        return true;
    }
    w.entities.iter().any(|own| {
        if own.owner != me || own.body != body || own.hp <= Fixed::ZERO {
            return false;
        }
        let d = &w.roster.units[own.def];
        let sight = if d.radar_range > Fixed::ZERO {
            d.sight.min(Fixed::from_int(160))
        } else {
            d.sight
        };
        pos.dist2(own.pos) <= sight * sight
    })
}

/// Whether point `pos` on Body 0 is currently inside visual sight (back-compat helper).
pub fn in_sight(w: &World, me: PlayerId, pos: V3) -> bool {
    in_sight_on_body(w, me, 0, pos)
}

/// Enemy entities currently inside visual sight (or close sonar/visual range for
/// stealth submarines and buried mines).
pub fn visible_enemies(w: &World, me: PlayerId) -> Vec<u32> {
    let mut out = Vec::new();
    let close_r2 = Fixed::from_int(85 * 85);
    let sonar_r2 = Fixed::from_int(140 * 140);
    for enemy in &w.entities {
        if enemy.owner == me || enemy.hp <= Fixed::ZERO {
            continue;
        }
        let ed = &w.roster.units[enemy.def];
        if ed.is_stealth {
            let detected = w.entities.iter().any(|own| {
                if own.owner != me || own.body != enemy.body || own.hp <= Fixed::ZERO {
                    return false;
                }
                let od = &w.roster.units[own.def];
                let r2 = if od.is_naval || od.is_recon {
                    sonar_r2
                } else {
                    close_r2
                };
                own.pos.dist2(enemy.pos) <= r2
            });
            if detected {
                out.push(enemy.id);
            }
        } else if in_sight_on_body(w, me, enemy.body, enemy.pos) {
            out.push(enemy.id);
        }
    }
    out
}

/// Non-stealth enemies outside visual sight but detected by any owned radar structure/satellite.
fn radar_contacts(w: &World, me: PlayerId, visible: &[u32]) -> Vec<RadarContactView> {
    let mut out = Vec::new();
    let radars: Vec<(u8, V3, Fixed)> = w
        .entities
        .iter()
        .filter(|e| e.owner == me && !e.under_construction && e.hp > Fixed::ZERO)
        .filter_map(|e| {
            let r = w.roster.units[e.def].radar_range;
            (r > Fixed::ZERO).then_some((e.body, e.pos, r * r))
        })
        .collect();
    if radars.is_empty() {
        return out;
    }
    for enemy in &w.entities {
        if enemy.owner == me || enemy.hp <= Fixed::ZERO || visible.contains(&enemy.id) {
            continue;
        }
        let ed = &w.roster.units[enemy.def];
        if ed.is_stealth {
            continue;
        }
        if radars
            .iter()
            .any(|&(b, p, r2)| b == enemy.body && enemy.pos.dist2(p) <= r2)
        {
            let (lat, lon) = to_lat_lon(me, enemy.pos);
            let layer = if ed.is_orbital {
                "orbital"
            } else if ed.is_air {
                "air"
            } else if ed.is_naval {
                "naval"
            } else {
                "land"
            };
            out.push(RadarContactView {
                body: enemy.body,
                lat: round1(lat),
                lon: round1(lon),
                layer,
            });
            if out.len() >= 24 {
                break;
            }
        }
    }
    out
}

fn sector_of(me: PlayerId, p: V3) -> (usize, usize) {
    let (lat, lon) = to_lat_lon(me, p);
    let max_lat = MAP_HALF_Y as f64 / COORD_SCALE;
    let max_lon = MAP_HALF_X as f64 / COORD_SCALE;
    let row = ((max_lat - lat) / (2.0 * max_lat) * SECTOR_ROWS as f64)
        .floor()
        .clamp(0.0, SECTOR_ROWS as f64 - 1.0) as usize;
    let col = ((lon + max_lon) / (2.0 * max_lon) * SECTOR_COLS as f64)
        .floor()
        .clamp(0.0, SECTOR_COLS as f64 - 1.0) as usize;
    (row, col)
}

fn sector_rows(w: &World, me: PlayerId, visible: &[u32]) -> Vec<String> {
    let mut grid = vec![vec!['.'; SECTOR_COLS]; SECTOR_ROWS];
    let max_lat = MAP_HALF_Y as f64 / COORD_SCALE;
    let max_lon = MAP_HALF_X as f64 / COORD_SCALE;
    let dlat = (2.0 * max_lat) / SECTOR_ROWS as f64;
    let dlon = (2.0 * max_lon) / SECTOR_COLS as f64;
    // terrain: sample a 3x3 grid in each sector; rock outranks water
    for (row, line) in grid.iter_mut().enumerate() {
        for (col, ch) in line.iter_mut().enumerate() {
            for a in [0.2, 0.5, 0.8] {
                for b in [0.2, 0.5, 0.8] {
                    let lat = max_lat - (row as f64 + a) * dlat;
                    let lon = -max_lon + (col as f64 + b) * dlon;
                    match w.map.terrain(from_lat_lon(me, lat as f32, lon as f32)) {
                        Terrain::Cliff => *ch = '#',
                        Terrain::Water if *ch != '#' => *ch = '~',
                        _ => {}
                    }
                }
            }
        }
    }
    for s in &w.map.metal_spots {
        let (r, c) = sector_of(me, s.pos);
        if grid[r][c] == '.' {
            grid[r][c] = 'o';
        }
    }
    for u in &w.uplinks {
        let (r, c) = sector_of(me, u.pos);
        grid[r][c] = 'U';
    }
    let rank = |c: char| match c {
        'E' => 4,
        'U' => 3,
        'S' => 2,
        'A' => 1,
        _ => 0,
    };
    for e in &w.entities {
        let mark = if e.owner == me {
            if w.roster.units[e.def].is_structure {
                'S'
            } else {
                'A'
            }
        } else if visible.contains(&e.id) {
            'E'
        } else {
            continue;
        };
        let (r, c) = sector_of(me, e.pos);
        if rank(mark) > rank(grid[r][c]) {
            grid[r][c] = mark;
        }
    }
    grid.into_iter().map(|l| l.into_iter().collect()).collect()
}

/// Aggregate and filter events for `me`: no fog-of-war leaks, no cross-player
/// resource leaks, and repeated events within a window collapse into counts.
fn collect_events(w: &World, me: PlayerId, window_events: &[Event]) -> Vec<String> {
    let name = |def: usize| w.roster.units[def].name.as_str();
    let mut order: Vec<String> = Vec::new();
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    let mut low_res = false;
    let mut add = |msg: String| {
        let c = counts.entry(msg.clone()).or_insert(0);
        if *c == 0 {
            order.push(msg);
        }
        *c += 1;
    };
    for ev in window_events {
        match ev {
            Event::UnitComplete { owner, def } if *owner == me => {
                add(format!("you finished training {}", name(*def)));
            }
            Event::StructureComplete { owner, def } if *owner == me => {
                add(format!("you finished {}", name(*def)));
            }
            Event::EntityDestroyed {
                owner,
                def,
                at,
                killer,
            } => {
                if *owner == me {
                    add(format!("you lost {}", name(*def)));
                } else if *killer == Some(me) || in_sight(w, me, *at) {
                    add(format!("the enemy lost {}", name(*def)));
                }
            }
            Event::UnderAttack { owner, at } if *owner == me => {
                let (lat, lon) = to_lat_lon(me, *at);
                add(format!(
                    "you are under attack near lat {lat:.0} lon {lon:.0}"
                ));
            }
            Event::InsufficientResources { owner } if *owner == me => {
                low_res = true;
            }
            Event::UplinkCaptured { owner, index } => {
                if *owner == me {
                    add(format!("you captured Uplink #{index}"));
                } else {
                    add(format!("the enemy captured Uplink #{index}"));
                }
            }
            Event::NukeLaunched { owner, target } => {
                let (lat, lon) = to_lat_lon(me, *target);
                if *owner == me {
                    add(format!("NUKE LAUNCHED toward ({lat:.0},{lon:.0})"));
                } else {
                    add(format!("WARNING: ENEMY NUKE LAUNCHED toward ({lat:.0},{lon:.0})!"));
                }
            }
            Event::NukeIntercepted { owner, at } => {
                let (lat, lon) = to_lat_lon(me, *at);
                if *owner == me {
                    add(format!("your Anti-Nuke intercepted an enemy nuke at ({lat:.0},{lon:.0})!"));
                } else {
                    add(format!("enemy Anti-Nuke intercepted your nuke at ({lat:.0},{lon:.0})"));
                }
            }
            Event::NukeDetonated { at, .. } => {
                let (lat, lon) = to_lat_lon(me, *at);
                add(format!("NUCLEAR DETONATION at ({lat:.0},{lon:.0})!"));
            }
            Event::PodsLaunched { owner, target, count } => {
                let (lat, lon) = to_lat_lon(me, *target);
                if *owner == me {
                    add(format!("launched {count} drop pods toward ({lat:.0},{lon:.0})"));
                } else {
                    add(format!("enemy launched {count} drop pods toward ({lat:.0},{lon:.0})"));
                }
            }
            Event::PlanetSmashLaunched { owner, source_body, target_body } => {
                if *owner == me {
                    add(format!("IMPULSE LAUNCHED: body #{source_body} crashing into body #{target_body}!"));
                } else {
                    add(format!("WARNING: ENEMY IMPULSE SMASHING body #{source_body} into body #{target_body}!"));
                }
            }
            Event::AnnihilaserFired { source_body, target_body, .. } => {
                add(format!("SOLARIS BEAM CHARGING on body #{source_body} targeting body #{target_body}!"));
            }
            Event::PlanetAnnihilated { body, .. } => {
                add(format!("PLANET #{body} ANNIHILATED!"));
            }
            _ => {}
        }
    }
    let mut out: Vec<String> = order
        .into_iter()
        .map(|msg| {
            let n = counts[&msg];
            if n > 1 { format!("{msg} x{n}") } else { msg }
        })
        .collect();
    if low_res {
        out.push("insufficient metal/energy: build/production throttled".into());
    }
    out
}

/// Priority score for ordering `buildable` so essential economy, factories,
/// fabbers, combat units and defenses are always listed first and never cut off.
fn buildable_priority(u: &vp_sim::roster::UnitDef) -> (u8, u8, &str) {
    let cat = if u.id.contains("metal_extractor") || u.id.contains("energy_plant") {
        0
    } else if u.is_factory {
        1
    } else if u.is_fabber {
        2
    } else if u.is_offense || u.is_air_defense || u.is_recon {
        3
    } else if u.is_structure && !u.weapons.is_empty() {
        4
    } else if u.is_structure {
        5
    } else {
        6
    };
    (u.tier, cat, u.id.as_str())
}

/// Units that only apply to multi-planet Interplanetary Warfare mode (`--system`)
/// are hidden when playing on a single Flat 2.5D arena; ALL 12 systems are active!
fn is_hidden_for_mode(u: &vp_sim::roster::UnitDef, system_mode: bool) -> bool {
    if system_mode {
        return false;
    }
    matches!(
        u.id.as_str(),
        "orbital/delta_v_engine"
            | "land/control_module"
            | "orbital/mining_platform"
            | "orbital/orbital_lander"
    )
}

fn buildable_defs(w: &World, me: PlayerId) -> Vec<BuildableView> {
    let mut by_id: BTreeMap<String, BuildableView> = BTreeMap::new();
    for e in &w.entities {
        if e.owner != me || e.under_construction {
            continue;
        }
        let d = &w.roster.units[e.def];
        if !(d.is_factory || d.build_power > Fixed::ZERO) {
            continue;
        }
        let rate = d.build_power.max(Fixed::from_int(10));
        for u in &w.roster.units {
            if u.is_commander || is_hidden_for_mode(u, w.system_mode) {
                continue;
            }
            if d.buildable.matches(&u.types) {
                let entry = by_id.entry(u.id.clone()).or_insert_with(|| BuildableView {
                    def: u.id.clone(),
                    name: u.name.clone(),
                    cost: u.cost.to_f64() as f32,
                    tier: u.tier,
                    is_structure: u.is_structure,
                    build_time_s: u.cost.div(rate).to_f64() as f32,
                    role: role_of(u).to_string(),
                    site: u.is_structure.then(|| site_name(u.site)),
                    builders: Vec::new(),
                });
                if !entry.builders.contains(&d.id) {
                    entry.builders.push(d.id.clone());
                }
            }
        }
    }
    let mut out: Vec<BuildableView> = by_id.into_values().collect();
    out.sort_by(|a, b| {
        let ua = &w.roster.units[w.roster.by_id[&a.def]];
        let ub = &w.roster.units[w.roster.by_id[&b.def]];
        buildable_priority(ua).cmp(&buildable_priority(ub))
    });
    out.truncate(64);
    out
}

/// Up to 8 verified-clear `(lat, lon)` build slots near `me`'s home where even
/// the widest T1 factory (`vehicle_factory`, placement 30, footprint 18) fits
/// clear of rock, water, all metal spots (even once extractors stand on them),
/// existing buildings, AND every other listed build slot simultaneously.
fn clear_build_sites(w: &World, me: PlayerId) -> Vec<(f32, f32)> {
    let Some(sample_fac) = w
        .roster
        .index("land/vehicle_factory")
        .or_else(|| w.roster.index("land/bot_factory"))
    else {
        return Vec::new();
    };
    let fac_def = &w.roster.units[sample_fac];
    let mex_fp = w
        .roster
        .index("land/metal_extractor")
        .map(|i| w.roster.units[i].footprint)
        .unwrap_or(Fixed::from_int(7));
    // Exact clearance against a future metal extractor + rounding margin, and
    // against another T1 factory placed at a sibling listed site in the same turn.
    let spot_gap = fac_def.placement + mex_fp + Fixed::from_int(4);
    let min_gap = fac_def.placement + fac_def.footprint + Fixed::from_int(6);
    let home = w.map.starts[me.0 as usize % w.map.starts.len()];
    let mut out: Vec<(f32, f32)> = Vec::new();
    let mut chosen: Vec<V3> = Vec::new();
    for ring in [46, 76, 108, 142, 176] {
        let r = Fixed::from_int(ring);
        for k in 0..16 {
            let deg = k * 360 / 16;
            let (s, c) = Fixed::from_ratio(deg * 355, 180 * 113).sin_cos();
            // North (toward enemy over the pole) first.
            let raw_p = map::offset(home, r * s, r * c);
            let (lat, lon) = to_lat_lon(me, raw_p);
            let (rlat, rlon) = (round1(lat), round1(lon));
            // Validate the exact rounded coordinate the agent will send back!
            let p = from_lat_lon(me, rlat, rlon);
            if !w.site_clear(sample_fac, p) {
                continue;
            }
            if w.map
                .metal_spots
                .iter()
                .any(|m| m.pos.dist2(p) < spot_gap * spot_gap)
            {
                continue;
            }
            if chosen.iter().any(|c| c.dist2(p) < min_gap * min_gap) {
                continue;
            }
            chosen.push(p);
            out.push((rlat, rlon));
            if out.len() >= 8 {
                return out;
            }
        }
    }
    out
}

/// Build the per-window observation for one player. Pass the events drained for
/// this window with [`drain_events`] so both players see the same history.
pub fn observe(w: &mut World, me: PlayerId, window_events: &[Event]) -> Observation {
    let cmd_errors = std::mem::take(&mut w.command_errors[me.0 as usize]);
    let visible = visible_enemies(w, me);
    // Map each unfinished structure id -> first fabber currently assigned or queued for it.
    let mut assigned: BTreeMap<u32, u32> = BTreeMap::new();
    for e in &w.entities {
        if e.owner != me || e.under_construction {
            continue;
        }
        if let Order::Build(tid) = e.order {
            assigned.entry(tid).or_insert(e.id);
        }
        for &tid in &e.build_queue {
            assigned.entry(tid).or_insert(e.id);
        }
    }
    let own_units: Vec<UnitView> = w
        .entities
        .iter()
        .filter(|e| e.owner == me && !w.roster.units[e.def].is_structure)
        .map(|e| unit_view(w, me, e, &assigned))
        .collect();
    let own_structures: Vec<UnitView> = w
        .entities
        .iter()
        .filter(|e| e.owner == me && w.roster.units[e.def].is_structure)
        .map(|e| unit_view(w, me, e, &assigned))
        .collect();
    let known_enemy: Vec<UnitView> = visible
        .iter()
        .filter_map(|id| w.entity(*id))
        .map(|e| unit_view(w, me, e, &assigned))
        .collect();
    let events = collect_events(w, me, window_events);

    let uplinks: Vec<UplinkView> = w
        .uplinks
        .iter()
        .enumerate()
        .map(|(index, u)| {
            let (lat, lon) = to_lat_lon(me, u.pos);
            let sign = if me.0 == 0 { 1 } else { -1 };
            let control_pct = (u.control.to_f64().round() as i32 * sign).clamp(-100, 100);
            let owner = match u.owner {
                Some(o) if o == me => "you",
                Some(_) => "enemy",
                None => "neutral",
            };
            UplinkView {
                index,
                lat: round1(lat),
                lon: round1(lon),
                owner,
                control_pct,
            }
        })
        .collect();
    let uplinks_owned = uplinks.iter().filter(|u| u.owner == "you").count();
    let me_i = me.0 as usize;
    let opp_i = 1 - me_i.min(1);
    let (m_cap, e_cap) = w.storage_caps(me);
    let home = w.map.starts[me_i % w.map.starts.len()];
    let mut visible_wrecks: Vec<(Fixed, WreckView)> = w
        .wrecks
        .iter()
        .filter(|wr| wr.metal > Fixed::ZERO && in_sight_on_body(w, me, wr.body, wr.pos))
        .map(|wr| {
            let (lat, lon) = to_lat_lon(me, wr.pos);
            (
                wr.pos.dist2(home),
                WreckView {
                    id: wr.id,
                    body: wr.body,
                    lat: round1(lat),
                    lon: round1(lon),
                    metal: wr.metal.to_f64() as f32,
                },
            )
        })
        .collect();
    visible_wrecks.sort_by_key(|(d2, wv)| (*d2, wv.id));
    let wrecks: Vec<WreckView> = visible_wrecks.into_iter().take(16).map(|(_, wv)| wv).collect();
    let radar_contacts = radar_contacts(w, me, &visible);
    let bodies: Vec<BodyView> = w
        .bodies
        .iter()
        .map(|b| BodyView {
            id: b.id,
            name: b.name,
            kind: b.kind.as_str(),
            destroyed: b.destroyed,
            your_units: w
                .entities
                .iter()
                .filter(|e| e.owner == me && e.body == b.id && e.hp > Fixed::ZERO)
                .count(),
            enemy_visible: visible
                .iter()
                .filter(|&&id| w.entity(id).is_some_and(|e| e.body == b.id))
                .count(),
        })
        .collect();
    let p = &w.players[me_i];
    Observation {
        protocol_version: PROTOCOL_VERSION,
        player: me.0,
        tick: w.tick,
        game_time_s: w.tick as f32 / TICKS_PER_SECOND as f32,
        time_remaining_s: MAX_TICKS.saturating_sub(w.tick) as f32 / TICKS_PER_SECOND as f32,
        grace_remaining_s: w.grace_remaining_ticks() as f32 / TICKS_PER_SECOND as f32,
        you: PlayerView {
            metal: p.metal.to_f64() as f32,
            metal_cap: m_cap.to_f64() as f32,
            energy: p.energy.to_f64() as f32,
            energy_cap: e_cap.to_f64() as f32,
            metal_income_per_s: p.metal_income.to_f64() as f32,
            metal_demand_per_s: p.metal_demand.to_f64() as f32,
            energy_income_per_s: p.energy_income.to_f64() as f32,
            energy_demand_per_s: p.energy_demand.to_f64() as f32,
            score: w.score(p).to_f64() as f32,
            uplinks_owned,
            units: own_units.len(),
            structures: own_structures.len(),
            commander_id: p.commander,
        },
        units_per_degree: units_per_degree() as f32,
        sectors: sector_rows(w, me, &visible),
        uplinks,
        domination_you_s: w.domination_ticks[me_i.min(1)] as f32 / TICKS_PER_SECOND as f32,
        domination_enemy_s: w.domination_ticks[opp_i] as f32 / TICKS_PER_SECOND as f32,
        domination_target_s: DOMINATION_TICKS as f32 / TICKS_PER_SECOND as f32,
        domination_uplinks_needed: DOMINATION_UPLINKS,
        metal_spots: metal_spot_views(w, me),
        clear_sites: clear_build_sites(w, me),
        wrecks,
        radar_contacts,
        bodies,
        system_mode: w.system_mode,
        buildable: buildable_defs(w, me),
        own_units,
        own_structures,
        known_enemy,
        events,
        command_errors: cmd_errors,
        commands: vec![
            CommandHelp {
                cmd: "move",
                args: "ids[], lat, lon, attack_move?",
                note: "move or attack-move specific unit ids",
            },
            CommandHelp {
                cmd: "move_group",
                args: "group, lat, lon, attack_move?",
                note: "command a group (all_combat, idle_combat, land_combat, air_combat, naval_combat, idle_land, or a unit def)",
            },
            CommandHelp {
                cmd: "attack",
                args: "ids[], target",
                note: "focus-fire an entity id",
            },
            CommandHelp {
                cmd: "build",
                args: "fabber, def, lat, lon, replace?",
                note: "queue a structure on a fabber (replace:true aborts current queue)",
            },
            CommandHelp {
                cmd: "resume",
                args: "fabber, target, replace?",
                note: "send a fabber to finish an unfinished foundation",
            },
            CommandHelp {
                cmd: "cancel",
                args: "target",
                note: "cancel an unfinished foundation of yours (50% metal refund)",
            },
            CommandHelp {
                cmd: "train",
                args: "factory, def, count?, repeat?, replace?",
                note: "queue units in a factory (repeat:true loops; replace:true clears old queue first)",
            },
            CommandHelp {
                cmd: "repeat",
                args: "factory, enabled",
                note: "toggle repeating production on a factory",
            },
            CommandHelp {
                cmd: "rally",
                args: "factory, lat, lon",
                note: "set a factory rally point",
            },
            CommandHelp {
                cmd: "set_stance",
                args: "ids[], stance, retreat_hp_pct?",
                note: "set aggressive/defensive/hold stance and optional retreat HP%",
            },
            CommandHelp {
                cmd: "stop",
                args: "ids[]",
                note: "cancel current orders and fabber build queues",
            },
        ],
    }
}

/// Up to 32 buildable metal spots nearest the seat's home, closest first.
/// Filters out spots where a metal extractor cannot fit on terrain (e.g. clipped
/// by a lake shoreline or rock massif) and enemy-hemisphere spots during the
/// 5-minute opening build phase so agents never waste turns on unbuildable spots.
fn metal_spot_views(w: &World, me: PlayerId) -> Vec<SpotView> {
    let home = w.map.starts[me.0 as usize % w.map.starts.len()];
    let taken = w.taken_metal_spots();
    let mex_def = w.roster.index("land/metal_extractor");
    let in_grace = w.in_grace();
    let mut idx: Vec<usize> = (0..w.map.metal_spots.len())
        .filter(|&i| {
            let pos = w.map.metal_spots[i].pos;
            if in_grace {
                let own_half = if me.0 % 2 == 0 {
                    pos.x >= Fixed::ZERO
                } else {
                    pos.x <= Fixed::ZERO
                };
                if !own_half {
                    return false;
                }
            }
            if let Some(di) = mex_def {
                taken.contains(&i) || w.site_clear(di, pos)
            } else {
                true
            }
        })
        .collect();
    // Free spots first (nearest home), then taken spots so LLMs never mis-pair coords across taken rows.
    idx.sort_by_key(|&i| (taken.contains(&i), w.map.metal_spots[i].pos.dist2(home), i));
    idx.into_iter()
        .take(32)
        .map(|i| {
            let (lat, lon) = to_lat_lon(me, w.map.metal_spots[i].pos);
            SpotView {
                lat: round1(lat),
                lon: round1(lon),
                taken: taken.contains(&i),
            }
        })
        .collect()
}

/// Resolve a unit def by full id, common human shorthand alias, or bare basename
/// (so typos like `land/air_factory` or `land/fabber` resolve cleanly).
fn resolve_def(w: &World, name: &str) -> Option<usize> {
    let raw = name.trim();
    if let Some(i) = w.roster.index(raw) {
        return Some(i);
    }
    let lower = raw.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    let mapped = match base {
        "fabber" | "fab_bot" | "bot_fabber" => "land/fabrication_bot",
        "adv_fabber" | "fabber_adv" | "adv_fabrication_bot" => "land/fabrication_bot_adv",
        "combat_fabber" | "suture" => "land/fabrication_bot_combat",
        "aegis_medic" | "medic" => "land/fabrication_bot_combat_adv",
        "fab_vehicle" | "vehicle_fabber" => "land/fabrication_vehicle",
        "fab_air" | "air_fabber" => "air/fabrication_aircraft",
        "adv_bot_factory" => "land/bot_factory_adv",
        "adv_vehicle_factory" => "land/vehicle_factory_adv",
        "adv_air_factory" => "air/air_factory_adv",
        "adv_naval_factory" => "sea/naval_factory_adv",
        "mex" | "extractor" => "land/metal_extractor",
        "adv_mex" | "adv_metal_extractor" => "land/metal_extractor_adv",
        "pg" | "power" | "power_plant" | "energy" => "land/energy_plant",
        "adv_power" | "adv_energy_plant" => "land/energy_plant_adv",
        "striker" => "land/assault_bot",
        "centurion" => "land/assault_bot_adv",
        "vector" | "light_tank" => "land/tank_light_laser",
        "cinder" => "land/tank_armor",
        "paladin" => "land/tank_heavy_armor",
        "pulsar" => "land/tank_laser_adv",
        "scorpion" => "land/tank_heavy_mortar",
        "spark" | "detonator" => "land/bot_bomb",
        "grenadier" | "lobber" => "land/bot_grenadier",
        "dart" => "land/bot_aa",
        "whirlwind" => "land/aa_missile_vehicle",
        "longbow" | "sniper" => "land/bot_sniper",
        "quiver" => "land/bot_tactical_missile",
        "wasp" => "air/bomber",
        "vortex" => "air/bomber_adv",
        "talon" => "air/fighter",
        "raptor" => "air/fighter_adv",
        "mantis" => "air/gunship",
        "glint" => "air/air_scout",
        "laser_tower" | "laser_turret" | "turret" => "land/laser_defense_single",
        "aa_tower" | "aa_turret" | "flak" => "land/air_defense",
        _ => "",
    };
    if !mapped.is_empty()
        && let Some(i) = w.roster.index(mapped)
    {
        return Some(i);
    }
    let suffix = format!("/{base}");
    w.roster
        .units
        .iter()
        .position(|u| u.id == lower || u.id.ends_with(&suffix))
}

/// Whether placing a non-extractor structure `di` at `pos` would overlap a T1
/// or T2 metal extractor on any untaken metal spot.
fn blocks_metal_spot(w: &World, di: usize, pos: V3) -> bool {
    let new = &w.roster.units[di];
    if new.id.contains("metal_extractor") {
        return false;
    }
    let mut mex_fp = Fixed::from_int(9);
    let mut mex_pl = Fixed::from_int(9);
    for id in ["land/metal_extractor", "land/metal_extractor_adv"] {
        if let Some(mi) = w.roster.index(id) {
            let md = &w.roster.units[mi];
            mex_fp = mex_fp.max(md.footprint);
            mex_pl = mex_pl.max(md.placement);
        }
    }
    let min_gap = (new.placement + mex_fp).max(new.footprint + mex_pl) + Fixed::ONE;
    let min_gap2 = min_gap * min_gap;
    let taken = w.taken_metal_spots();
    w.map
        .metal_spots
        .iter()
        .enumerate()
        .any(|(i, m)| !taken.contains(&i) && m.pos.dist2(pos) < min_gap2)
}

/// Human-like RTS build-ghost snap: if a non-extractor structure's requested
/// position overlaps another building, clips rock/water, or sits on top of a
/// free metal deposit, search concentric mirror-symmetric rings (up to 96 world
/// units — wide enough to step cleanly around existing T1/T2 factories) for the
/// nearest valid spot (preferring spots that keep all free metal deposits open,
/// and respecting the opening build-phase hemisphere barrier).
fn snap_build_pos(w: &World, me: PlayerId, di: usize, pos: V3) -> Option<V3> {
    let d = &w.roster.units[di];
    if d.id.contains("metal_extractor") {
        return None;
    }
    let in_hemisphere = |p: V3| {
        !w.in_grace()
            || if me.0 % 2 == 0 {
                p.x >= Fixed::ZERO
            } else {
                p.x <= Fixed::ZERO
            }
    };
    let rings = [8, 16, 24, 34, 46, 60, 76, 96];
    // Pass 1: clean spot that does not block any untaken metal deposit.
    for ring in rings {
        let r = Fixed::from_int(ring);
        for k in 0..16 {
            let deg = k * 360 / 16;
            let (s, c) = Fixed::from_ratio(deg * 355, 180 * 113).sin_cos();
            let cand = map::offset(pos, r * s, r * c);
            if in_hemisphere(cand) && w.site_clear(di, cand) && !blocks_metal_spot(w, di, cand) {
                return Some(cand);
            }
        }
    }
    // Pass 2: fallback if completely boxed in by metal spots and terrain.
    for ring in rings {
        let r = Fixed::from_int(ring);
        for k in 0..16 {
            let deg = k * 360 / 16;
            let (s, c) = Fixed::from_ratio(deg * 355, 180 * 113).sin_cos();
            let cand = map::offset(pos, r * s, r * c);
            if in_hemisphere(cand) && w.site_clear(di, cand) {
                return Some(cand);
            }
        }
    }
    None
}

/// Count only still-unfinished, alive foundations in a fabber's build queue.
fn live_build_queue_len(w: &World, e: &vp_sim::sim::Entity) -> usize {
    e.build_queue
        .iter()
        .filter(|&&tid| {
            w.entity(tid)
                .is_some_and(|t| t.under_construction && t.hp > Fixed::ZERO)
        })
        .count()
}

/// If the requested fabber's 12-slot build queue is full (or it cannot build `di`,
/// or it was just destroyed), find another owned fabber capable of building `di`
/// with room in its queue (mirror-fair: sorted by queue length, squared distance,
/// then entity id; keeps the Commander within 350u so it is never pulled across
/// the map for overflow).
fn fallback_fabber(w: &World, me: PlayerId, busy_id: u32, di: usize, pos: V3) -> Option<u32> {
    let target_def = &w.roster.units[di];
    let mut cands: Vec<(usize, Fixed, u32)> = w
        .entities
        .iter()
        .filter(|e| {
            e.owner == me
                && e.id != busy_id
                && !e.under_construction
                && live_build_queue_len(w, e) < 12
        })
        .filter(|e| {
            let b = &w.roster.units[e.def];
            b.build_power > Fixed::ZERO
                && !b.is_structure
                && b.buildable.matches(&target_def.types)
        })
        .filter_map(|e| {
            let d2 = e.pos.dist2(pos);
            let max_r = if w.roster.units[e.def].is_commander {
                Fixed::from_int(350)
            } else {
                Fixed::from_int(1400)
            };
            (d2 <= max_r * max_r).then_some((live_build_queue_len(w, e), d2, e.id))
        })
        .collect();
    cands.sort_by_key(|&(q, d2, id)| (q, d2, id));
    cands.first().map(|&(_, _, id)| id)
}

/// Find a live owned fabber/commander on `body` that can ASSIST/RESUME an
/// existing foundation of `di` (or repair/reclaim nearby), with room in its queue.
fn fallback_assister(
    w: &World,
    me: PlayerId,
    busy_id: u32,
    body: u8,
    orbital_only: bool,
    pos: V3,
) -> Option<u32> {
    let mut cands: Vec<(usize, Fixed, u32)> = w
        .entities
        .iter()
        .filter(|e| {
            e.owner == me
                && e.body == body
                && e.id != busy_id
                && !e.under_construction
                && live_build_queue_len(w, e) < 12
        })
        .filter(|e| {
            let b = &w.roster.units[e.def];
            (b.is_fabber || b.is_commander || b.is_combat_fabber)
                && !b.is_structure
                && b.is_orbital == orbital_only
        })
        .filter_map(|e| {
            let d2 = e.pos.dist2(pos);
            let max_r = if w.roster.units[e.def].is_commander {
                Fixed::from_int(350)
            } else {
                Fixed::from_int(1400)
            };
            (d2 <= max_r * max_r).then_some((live_build_queue_len(w, e), d2, e.id))
        })
        .collect();
    cands.sort_by_key(|&(q, d2, id)| (q, d2, id));
    cands.first().map(|&(_, _, id)| id)
}

/// Clear error distinguishing destroyed/nonexistent IDs from enemy-owned IDs,
/// plus a short list of live owned fabbers/factories so the LLM stops retrying dead IDs.
fn owned_or_dead_err(w: &World, me: PlayerId, id: u32, kind: &str) -> String {
    match w.entity(id) {
        Some(e) if e.owner != me => format!("{kind} #{id} belongs to the enemy"),
        _ => {
            let live: Vec<String> = w
                .entities
                .iter()
                .filter(|e| e.owner == me && !e.under_construction)
                .filter(|e| {
                    let d = &w.roster.units[e.def];
                    if kind == "factory" {
                        d.is_factory
                    } else {
                        d.is_fabber || d.is_commander || d.is_combat_fabber
                    }
                })
                .take(5)
                .map(|e| format!("#{} ({})", e.id, w.roster.units[e.def].id))
                .collect();
            if live.is_empty() {
                format!("{kind} #{id} no longer exists (destroyed)")
            } else {
                format!(
                    "{kind} #{id} no longer exists (destroyed) — live {kind}s: {}",
                    live.join(", ")
                )
            }
        }
    }
}

/// List which mobile fabber def(s) in the roster can start `di` (for helpful rejection hints).
fn required_builders_hint(w: &World, di: usize) -> String {
    let target = &w.roster.units[di];
    let mut makers: Vec<&str> = w
        .roster
        .units
        .iter()
        .filter(|u| {
            u.is_fabber
                && !u.is_commander
                && !u.is_structure
                && !u.id.starts_with("commanders/")
                && u.buildable.matches(&target.types)
        })
        .map(|u| u.id.as_str())
        .collect();
    makers.sort();
    makers.dedup();
    makers.truncate(3);
    if makers.is_empty() {
        String::new()
    } else {
        format!(
            " — requires {} to start (train one first; once placed, any fabber can assist via resume)",
            makers.join(" or ")
        )
    }
}

/// True when `u` is a real unit-producing factory (excludes silos/planet engines
/// whose `buildable_types` is `None` / `BuildExpr::Any`).
fn is_unit_factory(u: &vp_sim::roster::UnitDef) -> bool {
    u.is_factory
        && !matches!(u.buildable, vp_sim::roster::BuildExpr::Any)
        && !u.is_nuke_launcher
        && !u.is_anti_nuke
        && !u.is_planet_engine
}

/// List which factory def(s) in the roster can train mobile unit `di`.
fn required_factories_hint(w: &World, di: usize) -> String {
    let target = &w.roster.units[di];
    let mut facs: Vec<&str> = w
        .roster
        .units
        .iter()
        .filter(|u| is_unit_factory(u) && u.buildable.matches(&target.types))
        .map(|u| u.id.as_str())
        .collect();
    facs.sort();
    facs.dedup();
    facs.truncate(3);
    if facs.is_empty() {
        String::new()
    } else {
        format!(" - requires {} to train", facs.join(" or "))
    }
}

fn is_known_group(w: &World, group: &str) -> bool {
    let g = group.trim().to_ascii_lowercase();
    let g_def = g.strip_prefix("def:").unwrap_or(&g);
    matches!(
        g.as_str(),
        "all_combat"
            | "all"
            | "army"
            | "idle_combat"
            | "idle"
            | "land_combat"
            | "land"
            | "all_land"
            | "land_all"
            | "idle_land"
            | "idle_land_combat"
            | "air_combat"
            | "air"
            | "all_air"
            | "idle_air"
            | "idle_air_combat"
            | "naval_combat"
            | "naval"
            | "sea"
            | "all_naval"
            | "idle_naval"
            | "orbital_combat"
            | "orbital"
    ) || resolve_def(w, g_def).is_some()
}

fn select_group(w: &World, me: PlayerId, group: &str) -> Vec<u32> {
    let g = group.trim().to_ascii_lowercase();
    let g_def = g.strip_prefix("def:").unwrap_or(&g);
    let def_match = resolve_def(w, g_def);
    w.entities
        .iter()
        .filter(|e| {
            if e.owner != me || e.under_construction {
                return false;
            }
            let d = &w.roster.units[e.def];
            if d.is_structure || d.is_commander || d.is_fabber || d.weapons.is_empty() {
                return false;
            }
            let idle = matches!(e.order, Order::Idle);
            match g.as_str() {
                "all_combat" | "all" | "army" => true,
                "idle_combat" | "idle" => idle,
                "land_combat" | "land" | "all_land" | "land_all" => {
                    matches!(d.medium, Medium::Land | Medium::Amphibious)
                }
                "idle_land" | "idle_land_combat" => {
                    idle && matches!(d.medium, Medium::Land | Medium::Amphibious)
                }
                "air_combat" | "air" | "all_air" => d.is_air,
                "idle_air" | "idle_air_combat" => idle && d.is_air,
                "naval_combat" | "naval" | "sea" | "all_naval" => d.medium == Medium::Water,
                "idle_naval" => idle && d.medium == Medium::Water,
                "orbital_combat" | "orbital" => d.is_orbital,
                _ => def_match.is_some_and(|di| e.def == di),
            }
        })
        .map(|e| e.id)
        .collect()
}

fn nearest_free_metal_spot(w: &World, me: PlayerId, di: usize, near: V3) -> Option<V3> {
    let taken = w.taken_metal_spots();
    let max_r2 = Fixed::from_int(360 * 360);
    let mut best: Option<(Fixed, V3)> = None;
    for (i, spot) in w.map.metal_spots.iter().enumerate() {
        if taken.contains(&i) {
            continue;
        }
        if !w.grace_step_ok(me, spot.pos, spot.pos) {
            continue;
        }
        if !w.site_fits_terrain(di, spot.pos) || !w.site_clear(di, spot.pos) {
            continue;
        }
        let d2 = spot.pos.dist2(near);
        if d2 <= max_r2 && best.is_none_or(|(bd, _)| d2 < bd) {
            best = Some((d2, spot.pos));
        }
    }
    best.map(|(_, p)| p)
}

fn nearest_damaged_ally(w: &World, me: PlayerId, body: u8, near: V3) -> Option<u32> {
    let mut cands: Vec<(u8, Fixed, u32)> = w
        .entities
        .iter()
        .filter(|e| e.owner == me && e.body == body && !e.under_construction && e.hp < e.max_hp && e.hp > Fixed::ZERO)
        .map(|e| {
            let prio = if w.roster.units[e.def].is_commander { 0 } else { 1 };
            (prio, e.pos.dist2(near), e.id)
        })
        .collect();
    cands.sort_by_key(|&(p, d2, id)| (p, d2, id));
    cands.first().map(|&(_, _, id)| id)
}

fn nearest_visible_wreck(w: &World, me: PlayerId, body: u8, near: V3) -> Option<u32> {
    let mut cands: Vec<(Fixed, u32)> = w
        .wrecks
        .iter()
        .filter(|wr| wr.body == body && wr.metal > Fixed::ZERO && in_sight_on_body(w, me, wr.body, wr.pos))
        .map(|wr| (wr.pos.dist2(near), wr.id))
        .collect();
    cands.sort_by_key(|&(d2, id)| (d2, id));
    cands.first().map(|&(_, id)| id)
}

fn has_enemy_id(w: &World, me: PlayerId, ids: &[u32]) -> bool {
    ids.iter()
        .any(|id| w.entity(*id).is_some_and(|e| e.owner != me))
}

/// Remove and return everything that happened since the last window.
pub fn drain_events(w: &mut World) -> Vec<Event> {
    std::mem::take(&mut w.events)
}

/// Apply a batch of commands, returning one error entry per rejected command.
pub fn apply(w: &mut World, me: PlayerId, orders: &Orders) -> Vec<CommandError> {
    let mut errors = Vec::new();
    for (i, cmd) in orders.commands.iter().enumerate() {
        let result: Result<(), String> = match cmd {
            Command::Move {
                ids,
                lat,
                lon,
                attack_move,
            } => {
                let owned: Vec<u32> = ids
                    .iter()
                    .copied()
                    .filter(|id| w.entity(*id).map(|e| e.owner == me).unwrap_or(false))
                    .collect();
                if owned.is_empty() {
                    if has_enemy_id(w, me, ids) {
                        Err("move ids belong to the enemy".into())
                    } else {
                        // All listed units were destroyed since last window: harmless no-op.
                        Ok(())
                    }
                } else {
                    w.order_move(&owned, from_lat_lon(me, *lat, *lon), *attack_move);
                    Ok(())
                }
            }
            Command::MoveGroup {
                group,
                lat,
                lon,
                attack_move,
            } => {
                let ids = select_group(w, me, group);
                if ids.is_empty() {
                    if is_known_group(w, group) {
                        // Routine sweep (e.g. idle_combat) when 0 units currently match: no-op.
                        Ok(())
                    } else {
                        Err(format!(
                            "unknown group {group:?} (use all_combat, idle_combat, land_combat, air_combat, naval_combat, idle_land, or a unit def)"
                        ))
                    }
                } else {
                    w.order_move(&ids, from_lat_lon(me, *lat, *lon), *attack_move);
                    Ok(())
                }
            }
            Command::Attack { ids, target } => {
                let owned: Vec<u32> = ids
                    .iter()
                    .copied()
                    .filter(|id| w.entity(*id).map(|e| e.owner == me).unwrap_or(false))
                    .collect();
                if owned.is_empty() {
                    if has_enemy_id(w, me, ids) {
                        Err("attack ids belong to the enemy".into())
                    } else {
                        Ok(())
                    }
                } else if w.entity(*target).map(|e| e.owner != me).unwrap_or(false) {
                    w.order_attack(&owned, *target);
                    Ok(())
                } else if w.entity(*target).is_none() {
                    // Target died between windows: harmless no-op.
                    Ok(())
                } else {
                    Err(format!("target #{target} is your own unit"))
                }
            }
            Command::Build {
                fabber,
                def,
                lat,
                lon,
                replace,
            } => {
                if let Some(di) = resolve_def(w, def) {
                    // If LLM accidentally called `build` on a mobile unit def,
                    // route to an owned factory that can train it!
                    if !w.roster.units[di].is_structure {
                        let fac = w
                            .entities
                            .iter()
                            .filter(|e| {
                                e.owner == me
                                    && !e.under_construction
                                    && is_unit_factory(&w.roster.units[e.def])
                                    && w.roster.units[e.def]
                                        .buildable
                                        .matches(&w.roster.units[di].types)
                            })
                            .min_by_key(|e| (e.queue.len(), e.id))
                            .map(|e| e.id);
                        if let Some(fid) = fac {
                            w.order_produce_opt(fid, di, 1, false)
                        } else {
                            Err(format!(
                                "{} is a mobile unit - use cmd:\"train\" on a factory, not \"build\"{}",
                                w.roster.units[di].id,
                                required_factories_hint(w, di)
                            ))
                        }
                    } else if lat.abs() > 180.0 || lon.abs() > 180.0 {
                        Err(format!(
                            "build of structure {} requires numeric lat and lon coordinates",
                            w.roster.units[di].id
                        ))
                    } else {
                        let pos = from_lat_lon(me, *lat, *lon);
                        let req = w.entity(*fabber);
                        if req.is_some_and(|e| e.owner != me) {
                            Err(owned_or_dead_err(w, me, *fabber, "fabber"))
                        } else {
                            // Determine builder: if requested fabber was just destroyed,
                            // is 0, cannot start `di`, or has a full 12-slot build queue (when not replacing),
                            // seamlessly hand the job to a nearby eligible live fabber.
                            let existing_foundation = req.and_then(|e| {
                                w.foundation_at_on_body(me, e.body, di, pos)
                            });
                            let builder = if req.is_none() {
                                match fallback_fabber(w, me, *fabber, di, pos) {
                                    Some(b) => Ok(b),
                                    None => Err(owned_or_dead_err(w, me, *fabber, "fabber")),
                                }
                            } else if let Some(_fid) = existing_foundation {
                                // Assisting an existing foundation: any fabber works, only delegate if queue full or non-fabber.
                                let e = req.unwrap();
                                let b = &w.roster.units[e.def];
                                let is_fab = b.is_fabber || b.is_commander || b.is_combat_fabber;
                                if !is_fab || (!*replace && live_build_queue_len(w, e) >= 12) {
                                    let td = &w.roster.units[di];
                                    let orb = td.is_orbital && !td.types.iter().any(|t| t == "UNITTYPE_Land");
                                    Ok(fallback_assister(w, me, *fabber, e.body, orb, pos).unwrap_or(*fabber))
                                } else {
                                    Ok(*fabber)
                                }
                            } else {
                                let e = req.unwrap();
                                let b = &w.roster.units[e.def];
                                let is_fab = b.build_power > Fixed::ZERO && !b.is_structure;
                                let can_build =
                                    is_fab && b.buildable.matches(&w.roster.units[di].types);
                                let queue_full = !*replace && live_build_queue_len(w, e) >= 12;
                                if !can_build || queue_full {
                                    Ok(fallback_fabber(w, me, *fabber, di, pos).unwrap_or(*fabber))
                                } else {
                                    Ok(*fabber)
                                }
                            };
                            match builder {
                                Err(e) => Err(e),
                                Ok(builder) => {
                                    let b_body = w.entity(builder).map(|e| e.body).unwrap_or(0);
                                    let build_pos = if w.foundation_at_on_body(me, b_body, di, pos).is_none()
                                        && blocks_metal_spot(w, di, pos)
                                    {
                                        snap_build_pos(w, me, di, pos).unwrap_or(pos)
                                    } else {
                                        pos
                                    };
                                    match w.order_build_opt(builder, di, build_pos, *replace) {
                                        Ok(_) => Ok(()),
                                        Err(e)
                                            if e.contains("that metal spot already has an extractor")
                                                || e.contains("metal extractor must be placed on a metal spot") =>
                                        {
                                            if let Some(alt) = nearest_free_metal_spot(w, me, di, build_pos) {
                                                w.order_build_opt(builder, di, alt, *replace).map(|_| ())
                                            } else if e.contains("that metal spot already has an extractor") {
                                                // Already claimed this turn: no-op instead of spam.
                                                Ok(())
                                            } else {
                                                Err(e)
                                            }
                                        }
                                        Err(e)
                                            if e.contains("overlaps another structure")
                                                || e.contains("must be built clear of rock")
                                                || e.contains("must be built afloat") =>
                                        {
                                            if let Some(snapped) = snap_build_pos(w, me, di, build_pos) {
                                                w.order_build_opt(builder, di, snapped, *replace)
                                                    .map(|_| ())
                                            } else {
                                                Err(e)
                                            }
                                        }
                                        Err(e) if e.contains("cannot build") => {
                                            Err(format!("{e}{}", required_builders_hint(w, di)))
                                        }
                                        Err(e) => Err(e),
                                    }
                                }
                            }
                        }
                    }
                } else {
                    Err(format!("unknown unit def {def}"))
                }
            }
            Command::Resume {
                fabber,
                target,
                replace,
            } => {
                let req = w.entity(*fabber);
                // When target is 0 (null/omitted), pick the highest-cost unfinished
                // friendly foundation on the fabber's body (e.g. a T2 factory queued
                // earlier in the exact same turn).
                let resolved_target = if *target == 0 {
                    let (body, near) = req
                        .filter(|e| e.owner == me)
                        .map(|e| (e.body, e.pos))
                        .unwrap_or((0, w.map.starts[me.0 as usize]));
                    w.entities
                        .iter()
                        .filter(|e| {
                            e.owner == me
                                && e.body == body
                                && e.under_construction
                                && e.hp > Fixed::ZERO
                        })
                        .min_by_key(|e| {
                            (
                                std::cmp::Reverse(w.roster.units[e.def].cost.raw()),
                                e.pos.dist2(near),
                                std::cmp::Reverse(e.id),
                            )
                        })
                        .map(|e| e.id)
                } else {
                    Some(*target)
                };
                if req.is_some_and(|e| e.owner != me) {
                    Err(owned_or_dead_err(w, me, *fabber, "fabber"))
                } else if let Some(tid) = resolved_target
                    && let Some((t_owner, t_body, t_def, t_pos, t_uc, t_damaged)) = w
                        .entity(tid)
                        .map(|e| (e.owner, e.body, e.def, e.pos, e.under_construction, e.hp < e.max_hp))
                {
                    if t_owner != me {
                        Err(format!("#{tid} belongs to the enemy"))
                    } else if !t_uc {
                        // Already finished! If damaged, repair it; otherwise harmless no-op.
                        if t_damaged {
                            let is_fab = req.is_some_and(|e| {
                                let d = &w.roster.units[e.def];
                                (d.is_fabber || d.is_commander || d.is_combat_fabber) && !d.is_structure
                            });
                            let b = if is_fab {
                                Some(*fabber)
                            } else {
                                fallback_assister(w, me, *fabber, t_body, false, t_pos)
                            };
                            if let Some(b) = b {
                                w.order_repair(b, tid)
                            } else {
                                Ok(())
                            }
                        } else {
                            Ok(())
                        }
                    } else {
                        let td = &w.roster.units[t_def];
                        let orb = td.is_orbital && !td.types.iter().any(|ty| ty == "UNITTYPE_Land");
                        let is_fab = req.is_some_and(|e| {
                            let d = &w.roster.units[e.def];
                            (d.is_fabber || d.is_commander || d.is_combat_fabber) && !d.is_structure
                        });
                        let builder = if !is_fab {
                            fallback_assister(w, me, *fabber, t_body, orb, t_pos)
                                .ok_or_else(|| owned_or_dead_err(w, me, *fabber, "fabber"))
                                .map(Some)
                        } else if !*replace && live_build_queue_len(w, req.unwrap()) >= 12 {
                            // Overflow to another assister with room; if every eligible
                            // assister already has 12 live foundations queued, treat as a
                            // harmless no-op instead of spamming queue-full errors.
                            Ok(fallback_assister(w, me, *fabber, t_body, orb, t_pos))
                        } else {
                            Ok(Some(*fabber))
                        };
                        match builder {
                            Ok(Some(b)) => w.order_resume_opt(b, tid, *replace),
                            Ok(None) => Ok(()),
                            Err(e) => Err(e),
                        }
                    }
                } else {
                    // Foundation was destroyed or cancelled since last window: no-op.
                    Ok(())
                }
            }
            Command::Cancel { target } => match w.entity(*target).map(|e| (e.owner, e.def, e.under_construction)) {
                None => Ok(()), // Already destroyed or cancelled: no-op.
                Some((owner, _, _)) if owner != me => {
                    Err(format!("#{target} belongs to the enemy"))
                }
                Some((_, def_idx, uc)) => {
                    let d = &w.roster.units[def_idx];
                    if d.is_structure {
                        if uc {
                            w.order_cancel(me, *target)
                        } else if d.is_factory {
                            // LLM called cancel on a finished factory to clear/pause its
                            // training queue during an economy crisis: honour it cleanly!
                            w.order_clear_factory_queue(me, *target)
                        } else {
                            // Already finished building before cancel ran: no-op.
                            Ok(())
                        }
                    } else if d.is_fabber || d.is_commander || d.is_combat_fabber {
                        // LLM called cancel on a fabber/commander to clear its build queue:
                        // honour it cleanly via stop!
                        w.order_stop(me, &[*target]);
                        Ok(())
                    } else {
                        Err(format!(
                            "#{target} is not an unfinished structure or fabber (use \"stop\" for mobile units)"
                        ))
                    }
                }
            },
            Command::Train {
                factory,
                def,
                count,
                repeat,
                replace,
            } => {
                if w.entity(*factory).is_none() {
                    Ok(()) // Factory destroyed between windows: no-op.
                } else if w.entity(*factory).is_some_and(|e| e.owner != me) {
                    Err(owned_or_dead_err(w, me, *factory, "factory"))
                } else if let Some(di) = resolve_def(w, def) {
                    if w.roster.units[di].is_structure {
                        // LLM tried to `train` a structure (e.g. bot_factory_adv) at a factory:
                        // delegate to a nearby eligible fabber if one exists!
                        let fpos = w.entity(*factory).map(|e| e.pos).unwrap_or(V3::ZERO);
                        if let Some(b) = fallback_fabber(w, me, 0, di, fpos) {
                            let build_pos = snap_build_pos(w, me, di, fpos).unwrap_or(fpos);
                            w.order_build_opt(b, di, build_pos, false).map(|_| ())
                        } else {
                            Err(format!(
                                "{} is a structure (use cmd:\"build\" with a fabber, not \"train\"){}",
                                w.roster.units[di].id,
                                required_builders_hint(w, di)
                            ))
                        }
                    } else {
                        let req_can = w.entity(*factory).is_some_and(|e| {
                            let fd = &w.roster.units[e.def];
                            is_unit_factory(fd) && fd.buildable.matches(&w.roster.units[di].types)
                        });
                        let fac_id = if req_can {
                            *factory
                        } else {
                            // Auto-delegate to another owned completed factory that can train `di`.
                            w.entities
                                .iter()
                                .filter(|e| {
                                    e.owner == me
                                        && !e.under_construction
                                        && is_unit_factory(&w.roster.units[e.def])
                                        && w.roster.units[e.def]
                                            .buildable
                                            .matches(&w.roster.units[di].types)
                                })
                                .min_by_key(|e| (e.queue.len(), e.id))
                                .map(|e| e.id)
                                .unwrap_or(*factory)
                        };
                        let res = w.order_produce_opt(fac_id, di, (*count).clamp(1, 20), *replace);
                        if res.is_ok()
                            && let Some(rep) = repeat
                        {
                            let _ = w.order_repeat(fac_id, *rep);
                        }
                        res.map_err(|e| {
                            if e.contains("cannot build") {
                                format!("{e}{}", required_factories_hint(w, di))
                            } else {
                                e
                            }
                        })
                    }
                } else {
                    Err(format!("unknown unit def {def}"))
                }
            }
            Command::Repeat { factory, enabled } => {
                if w.entity(*factory).is_none() {
                    Ok(())
                } else if w.entity(*factory).is_some_and(|e| e.owner != me) {
                    Err(owned_or_dead_err(w, me, *factory, "factory"))
                } else {
                    w.order_repeat(*factory, *enabled)
                }
            }
            Command::Rally { factory, lat, lon } => {
                if w.entity(*factory).is_none() {
                    Ok(())
                } else if w.entity(*factory).is_some_and(|e| e.owner != me) {
                    Err(owned_or_dead_err(w, me, *factory, "factory"))
                } else {
                    w.set_rally(*factory, from_lat_lon(me, *lat, *lon));
                    Ok(())
                }
            }
            Command::SetStance {
                ids,
                stance,
                retreat_hp_pct,
            } => {
                let owned: Vec<u32> = ids
                    .iter()
                    .copied()
                    .filter(|id| w.entity(*id).map(|e| e.owner == me).unwrap_or(false))
                    .collect();
                if owned.is_empty() {
                    if has_enemy_id(w, me, ids) {
                        Err("set_stance ids belong to the enemy".into())
                    } else {
                        Ok(())
                    }
                } else if let Some(st) = Stance::parse(stance) {
                    w.order_stance(&owned, st, *retreat_hp_pct);
                    Ok(())
                } else {
                    Err(format!(
                        "unknown stance {stance:?} (use aggressive, defensive, or hold)"
                    ))
                }
            }
            Command::Repair { fabber, target } => {
                let req = w.entity(*fabber);
                if req.is_some_and(|e| e.owner != me) {
                    Err(owned_or_dead_err(w, me, *fabber, "fabber"))
                } else {
                    let is_fab = req.is_some_and(|e| {
                        let d = &w.roster.units[e.def];
                        (d.is_fabber || d.is_commander || d.is_combat_fabber) && !d.is_structure
                    });
                    let ref_body = req.map(|e| e.body).unwrap_or(0);
                    let ref_pos = req
                        .map(|e| e.pos)
                        .unwrap_or_else(|| w.map.starts[me.0 as usize % w.map.starts.len()]);
                    let resolved_target: Result<Option<u32>, String> = if *target == 0 {
                        Ok(nearest_damaged_ally(w, me, ref_body, ref_pos))
                    } else {
                        match w.entity(*target) {
                            Some(t) if t.owner == me && t.hp < t.max_hp => Ok(Some(*target)),
                            Some(t) if t.owner == me => Ok(None), // Already full HP: no-op.
                            None => Ok(nearest_damaged_ally(w, me, ref_body, ref_pos)),
                            Some(_) => Err(format!("#{target} belongs to the enemy")),
                        }
                    };
                    match resolved_target {
                        Err(e) => Err(e),
                        Ok(Some(tid)) => {
                            let (tb, tp) = w
                                .entity(tid)
                                .map(|e| (e.body, e.pos))
                                .unwrap_or((ref_body, ref_pos));
                            let b = if is_fab {
                                Some(*fabber)
                            } else {
                                fallback_assister(w, me, *fabber, tb, false, tp)
                            };
                            if let Some(b) = b {
                                w.order_repair(b, tid)
                            } else {
                                Ok(())
                            }
                        }
                        Ok(None) => Ok(()),
                    }
                }
            }
            Command::Reclaim { fabber, wreck } => {
                let req = w.entity(*fabber);
                if req.is_some_and(|e| e.owner != me) {
                    Err(owned_or_dead_err(w, me, *fabber, "fabber"))
                } else {
                    let is_fab = req.is_some_and(|e| {
                        let d = &w.roster.units[e.def];
                        (d.is_fabber || d.is_commander || d.is_combat_fabber) && !d.is_structure
                    });
                    let ref_body = req.map(|e| e.body).unwrap_or(0);
                    let ref_pos = req
                        .map(|e| e.pos)
                        .unwrap_or_else(|| w.map.starts[me.0 as usize % w.map.starts.len()]);
                    let resolved_wreck = if *wreck != 0 && w.wrecks.iter().any(|wr| wr.id == *wreck) {
                        Some(*wreck)
                    } else {
                        nearest_visible_wreck(w, me, ref_body, ref_pos)
                    };
                    if let Some(wid) = resolved_wreck {
                        let (wb, wp) = w
                            .wrecks
                            .iter()
                            .find(|wr| wr.id == wid)
                            .map(|wr| (wr.body, wr.pos))
                            .unwrap_or((ref_body, ref_pos));
                        let b = if is_fab {
                            Some(*fabber)
                        } else {
                            fallback_assister(w, me, *fabber, wb, false, wp)
                        };
                        if let Some(b) = b {
                            w.order_reclaim(b, wid)
                        } else {
                            Ok(())
                        }
                    } else {
                        // Wreck already reclaimed or none visible: no-op.
                        Ok(())
                    }
                }
            }
            Command::Guard { ids, target } => {
                let owned: Vec<u32> = ids
                    .iter()
                    .copied()
                    .filter(|id| w.entity(*id).map(|e| e.owner == me).unwrap_or(false))
                    .collect();
                if owned.is_empty() {
                    if has_enemy_id(w, me, ids) {
                        Err("guard ids belong to the enemy".into())
                    } else {
                        Ok(())
                    }
                } else if w.entity(*target).is_none() {
                    Ok(())
                } else {
                    w.order_guard(me, &owned, *target)
                }
            }
            Command::Patrol { ids, lat, lon } => {
                let owned: Vec<u32> = ids
                    .iter()
                    .copied()
                    .filter(|id| w.entity(*id).map(|e| e.owner == me).unwrap_or(false))
                    .collect();
                if owned.is_empty() {
                    if has_enemy_id(w, me, ids) {
                        Err("patrol ids belong to the enemy".into())
                    } else {
                        Ok(())
                    }
                } else {
                    w.order_patrol(&owned, from_lat_lon(me, *lat, *lon));
                    Ok(())
                }
            }
            Command::LaunchNuke { launcher, lat, lon } => w
                .order_launch_nuke(me, *launcher, from_lat_lon(me, *lat, *lon))
                .map(|_| ()),
            Command::LinkTeleporter { a, b } => w.order_link_teleporter(me, *a, *b),
            Command::Airlift {
                transport,
                unit,
                lat,
                lon,
            } => w.order_airlift(me, *transport, *unit, from_lat_lon(me, *lat, *lon)),
            Command::LaunchPods { cannon, lat, lon } => w
                .order_launch_pods(me, *cannon, from_lat_lon(me, *lat, *lon))
                .map(|_| ()),
            Command::Transfer { ids, body } => match w.order_transfer(me, ids, *body) {
                Ok(_) => Ok(()),
                Err(_) if ids.iter().all(|id| w.entity(*id).is_none()) => Ok(()),
                Err(e) => Err(e),
            },
            Command::LaunchPlanet {
                source_body,
                target_body,
            } => w.order_launch_planet(me, *source_body, *target_body),
            Command::FireAnnihilaser {
                source_body,
                target_body,
            } => w.order_fire_annihilaser(me, *source_body, *target_body),
            Command::Stop { ids } => {
                w.order_stop(me, ids);
                Ok(())
            }
        };
        if let Err(e) = result {
            let msg = format!("command {i}: {e}");
            if let Some(slot) = w.command_errors.get_mut(me.0 as usize) {
                slot.push(msg.clone());
            }
            errors.push(CommandError {
                index: i,
                error: msg,
            });
        }
    }
    errors
}

/// Push malformed-command parse errors into `World::command_errors` so the
/// agent sees them in `REJECTED LAST WINDOW` next turn.
pub fn record_parse_errors(w: &mut World, me: PlayerId, errs: &[String]) {
    if let Some(slot) = w.command_errors.get_mut(me.0 as usize) {
        slot.extend(errs.iter().cloned());
    }
}

/// The observation as the plain text every seat's model is given. Static unit
/// stats are factored into `UNIT TYPES` once per observation (cutting prompt
/// tokens by >65% on large armies), while [`text::parse`] hydrates every
/// entity back field-for-field.
pub fn render_text(o: &Observation) -> String {
    let mut s = String::new();
    s.push_str(&format!(
        "TICK {} ({:.0}s elapsed, {:.0}s remaining)\n",
        o.tick, o.game_time_s, o.time_remaining_s
    ));
    if o.grace_remaining_s > 0.0 {
        let grace_min = vp_sim::GRACE_TICKS / (60 * TICKS_PER_SECOND);
        s.push_str(&format!(
            "BUILD PHASE: {:.0}s remaining — expand metal/energy, tech up to T2 factories, fortify borders & stage combined-arms squads; combat, border crossing, and Uplinks unlock at {:02}:00\n",
            o.grace_remaining_s, grace_min
        ));
    }
    s.push_str(&format!(
        "YOU: metal {:.0}/{:.0} (+{:.1}/s, demand {:.1}/s), energy {:.0}/{:.0} (+{:.1}/s, demand {:.1}/s), score {:.0}, {}/{} units, {} structures, commander {}\n",
        o.you.metal,
        o.you.metal_cap,
        o.you.metal_income_per_s,
        o.you.metal_demand_per_s,
        o.you.energy,
        o.you.energy_cap,
        o.you.energy_income_per_s,
        o.you.energy_demand_per_s,
        o.you.score,
        o.you.units,
        vp_sim::UNIT_CAP,
        o.you.structures,
        o.you
            .commander_id
            .map_or("none".to_string(), |id| format!("#{id}"))
    ));
    if o.system_mode {
        let my_home = o.player % 2;
        let enemy_home = 1 - my_home;
        s.push_str(&format!(
            "PLANET: INTERPLANETARY SOLAR SYSTEM (4 planets; 1 degree = {:.1} world units)! YOUR homeworld is body #{my_home}, ENEMY homeworld is body #{enemy_home}, CONTESTED FORGE MOON is body #2 (3 Uplinks + Impulse/Solaris sites + linked beachhead teleporter!), TITAN GAS GIANT is body #3 (send Orbital Fabber to build Aether Harvester mining platforms!). Move home armies into your linked home Teleporter to warp straight onto Forge Moon (body #2), or use `transfer` to send orbital fighters/lasers/fabbers to body #2, #3, or enemy homeworld #{enemy_home}!\n",
            o.units_per_degree
        ));
    } else {
        s.push_str(&format!(
            "PLANET: flat 2.5D battlefield; positions are flat (lat, lon) coords in your frame (lat -46..+46, lon -70..+70); your home is (0, 52), center Uplink #0 is (0, 0), enemy home is (0, -52); 1 degree = {:.1} world units (ranges and sight are in world units)\n",
            o.units_per_degree
        ));
    }
    s.push_str("SECTORS (rows lat +46..-46, columns lon -70..+70; . open, # rock, ~ water, o metal, U uplink, A yours, S your structures, E enemy):\n");
    for (i, row) in o.sectors.iter().enumerate() {
        let top = (MAP_HALF_Y as f64 / COORD_SCALE
            - (i as f64 * (2.0 * MAP_HALF_Y as f64 / COORD_SCALE) / SECTOR_ROWS as f64))
            .round() as i32;
        s.push_str(&format!("{:>4} {}\n", top, row));
    }
    s.push_str(&format!(
        "UPLINKS ({}hold {}+ for {:.0}s to win by domination; +{} metal/s & +{} energy/s each; dom timer you {:.0}s / enemy {:.0}s):\n",
        if o.grace_remaining_s > 0.0 { "LOCKED during build phase; " } else { "" },
        o.domination_uplinks_needed,
        o.domination_target_s,
        UPLINK_METAL_RATE,
        UPLINK_ENERGY_RATE,
        o.domination_you_s,
        o.domination_enemy_s
    ));
    for u in &o.uplinks {
        s.push_str(&format!(
            "  #{} at ({:.1},{:.1}) owner {} ({}%)\n",
            u.index, u.lat, u.lon, u.owner, u.control_pct
        ));
    }
    s.push_str("METAL SPOTS nearest home (lat,lon; build metal_extractor here):\n");
    for spot in &o.metal_spots {
        s.push_str(&format!(
            "  {:.1},{:.1}{}\n",
            spot.lat,
            spot.lon,
            if spot.taken { " taken" } else { "" }
        ));
    }
    if !o.clear_sites.is_empty() {
        s.push_str("CLEAR BUILD SITES near home (valid for factories/structures):\n");
        for &(lat, lon) in &o.clear_sites {
            s.push_str(&format!("  {lat:.1},{lon:.1}\n"));
        }
    }
    if o.system_mode {
        s.push_str("SOLAR SYSTEM PLANETS (use `transfer` for orbital/interplanetary ships, `link_teleporter` across planets, `launch_planet` with 3 Impulse Thrusters, `fire_annihilaser` with 3 Solaris Nodes):\n");
        for b in &o.bodies {
            s.push_str(&format!(
                "  body #{} \"{}\" [{}]{} yours {} visible_enemy {}\n",
                b.id,
                b.name,
                b.kind,
                if b.destroyed { " DESTROYED" } else { "" },
                b.your_units,
                b.enemy_visible
            ));
        }
    }
    if !o.radar_contacts.is_empty() {
        s.push_str("RADAR CONTACTS (anonymous blips beyond visual sight):\n");
        for rc in &o.radar_contacts {
            s.push_str(&format!(
                "  {} contact at ({:.1},{:.1}){}\n",
                rc.layer,
                rc.lat,
                rc.lon,
                if o.system_mode {
                    format!(" body #{}", rc.body)
                } else {
                    String::new()
                }
            ));
        }
    }
    if !o.wrecks.is_empty() {
        s.push_str("WRECKS (reclaimable metal via fabber or combat medic):\n");
        for wr in &o.wrecks {
            s.push_str(&format!(
                "  #{} at ({:.1},{:.1}) metal {:.0}\n",
                wr.id, wr.lat, wr.lon, wr.metal
            ));
        }
    }

    // Factor per-def stats into UNIT TYPES so large armies don't repeat stats
    // on every unit line.
    let mut types: BTreeMap<&str, &UnitView> = BTreeMap::new();
    for u in o.own_units.iter().chain(&o.known_enemy) {
        types.entry(u.def.as_str()).or_insert(u);
    }
    if !types.is_empty() {
        s.push_str("UNIT TYPES (stats for units and visible enemies below):\n");
        for u in types.values() {
            s.push_str(&format!(
                "  {} \"{}\" [{}] hp {:.0} dps {:.0} range {:.0}{}{} hits {} moves {} spd {:.0} sight {:.0}{}{} armor {}\n",
                u.def,
                u.name,
                u.role,
                u.max_hp,
                u.dps,
                u.range,
                if u.min_range > 0.0 {
                    format!(" min {:.0}", u.min_range)
                } else {
                    String::new()
                },
                if u.splash_radius > 0.0 {
                    format!(" splash {:.0}", u.splash_radius)
                } else {
                    String::new()
                },
                if u.hits.is_empty() {
                    "nothing".to_string()
                } else {
                    u.hits.join("/")
                },
                u.moves_in,
                u.speed,
                u.sight,
                u.build_range
                    .map(|r| format!(" builds within {r:.0}"))
                    .unwrap_or_default(),
                u.build_power
                    .map(|bp| format!(" bp {bp:.0}/s"))
                    .unwrap_or_default(),
                u.armor_type
            ));
        }
    }

    // Quick strategic army summary (ignored by text::parse, high signal for LLMs).
    let mut combat_counts: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for u in &o.own_units {
        if u.role != "commander" && u.role != "fabber" && u.dps > 0.0 {
            let entry = combat_counts.entry(u.def.as_str()).or_insert((0, 0));
            entry.0 += 1;
            if u.order == "idle" {
                entry.1 += 1;
            }
        }
    }
    if !combat_counts.is_empty() {
        let parts: Vec<String> = combat_counts
            .iter()
            .map(|(def, (tot, idle))| format!("{tot} {def} ({idle} idle)"))
            .collect();
        s.push_str(&format!("ARMY SUMMARY: {}\n", parts.join(", ")));
    }

    s.push_str("UNITS (use move_group to command armies; fabbers queue up to 12 builds; bq N/12 — if FULL, use replace:true or stop):\n");
    for u in &o.own_units {
        s.push_str(&format!("  {}", compact_unit_line(u, true)));
        if u.build_queued > 0 {
            if u.build_queued >= 12 {
                s.push_str(&format!(" bq {}/12 FULL", u.build_queued));
            } else {
                s.push_str(&format!(" bq {}/12", u.build_queued));
            }
        }
        if u.stance != "aggressive" {
            s.push_str(&format!(" stance {}", u.stance));
        }
        if u.retreat_hp_pct > 0 {
            s.push_str(&format!(" retreat {}%", u.retreat_hp_pct));
        }
        if u.ammo_stock > 0 {
            s.push_str(&format!(" ammo {}", u.ammo_stock));
        }
        if u.cargo_count > 0 {
            s.push_str(&format!(" carrying {}", u.cargo_count));
        }
        if o.system_mode {
            s.push_str(&format!(" body #{}", u.body));
        }
        s.push('\n');
    }

    s.push_str("STRUCTURES (unfinished shows assigned builder or 'abandoned'; multiple fabbers can assist via resume):\n");
    for u in &o.own_structures {
        s.push_str(&format!(
            "  {}{}{} queue {}{}{} dps {:.0} range {:.0}",
            full_entity_line(u, true),
            if u.under_construction {
                " unfinished"
            } else {
                ""
            },
            if u.under_construction {
                match u.assigned_builder {
                    Some(b) => format!(" by #{b}"),
                    None => " abandoned".to_string(),
                }
            } else {
                String::new()
            },
            u.queued,
            if u.repeat_queue { " repeat" } else { "" },
            if u.queue_summary.is_empty() {
                String::new()
            } else {
                format!(" ({})", u.queue_summary)
            },
            u.dps,
            u.range
        ));
        if u.ammo_stock > 0 {
            s.push_str(&format!(" ammo {}", u.ammo_stock));
        }
        if u.pod_count > 0 {
            s.push_str(&format!(" pods {}/12", u.pod_count));
        }
        if let Some(link) = u.linked_to {
            s.push_str(&format!(" linked #{link}"));
        }
        if o.system_mode {
            s.push_str(&format!(" body #{}", u.body));
        }
        s.push('\n');
    }

    s.push_str("BUILDABLE (all available; 'by ...' lists which builder/factory can build it):\n");
    for b in &o.buildable {
        s.push_str(&format!(
            "  {} [{}] cost {:.0} {:.0}s{}{} \n",
            b.def,
            b.role,
            b.cost,
            b.build_time_s,
            b.site.map(|s| format!(" on {s}")).unwrap_or_default(),
            if b.builders.is_empty() {
                String::new()
            } else {
                format!(" by {}", b.builders.join(","))
            }
        ));
    }

    s.push_str("VISIBLE ENEMY:\n");
    if o.known_enemy.is_empty() {
        s.push_str("  none\n");
    }
    for u in &o.known_enemy {
        s.push_str(&format!("  {}\n", compact_unit_line(u, false)));
    }
    if !o.events.is_empty() {
        s.push_str("EVENTS:\n");
        for e in &o.events {
            s.push_str(&format!("  {e}\n"));
        }
    }
    if !o.command_errors.is_empty() {
        s.push_str("REJECTED LAST WINDOW:\n");
        for e in &o.command_errors {
            s.push_str(&format!("  {e}\n"));
        }
    }
    s
}

/// Compact `#id def at (lat,lon) hp N% [order ...]` (hydrated via `UNIT TYPES`).
fn compact_unit_line(u: &UnitView, own: bool) -> String {
    let mut s = format!(
        "#{} {} at ({:.1},{:.1}) hp {:.0}%",
        u.id, u.def, u.lat, u.lon, u.hp_pct
    );
    if own {
        s.push_str(&match (u.order_to, u.order_target) {
            (Some((lat, lon)), _) => format!(" order {} to ({lat:.1},{lon:.1})", u.order),
            (None, Some(id)) => format!(" order {} #{id}", u.order),
            (None, None) => format!(" order {}", u.order),
        });
    }
    s
}

/// Full `#id def "name" [role] at (lat,lon) hp N% order ...` for structures.
fn full_entity_line(u: &UnitView, own: bool) -> String {
    let mut s = format!(
        "#{} {} \"{}\" [{}] at ({:.1},{:.1}) hp {:.0}%",
        u.id, u.def, u.name, u.role, u.lat, u.lon, u.hp_pct
    );
    if own {
        s.push_str(&match (u.order_to, u.order_target) {
            (Some((lat, lon)), _) => format!(" order {} to ({lat:.1},{lon:.1})", u.order),
            (None, Some(id)) => format!(" order {} #{id}", u.order),
            (None, None) => format!(" order {}", u.order),
        });
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_roundtrip() {
        let json = r#"{"intent":"expand then attack","note":"take north uplink","commands":[{"cmd":"train","factory":3,"def":"land/assault_bot","count":2,"repeat":true},{"cmd":"move_group","group":"idle_combat","lat":90.0,"lon":0.0,"attack_move":true}]}"#;
        let o: Orders = serde_json::from_str(json).unwrap();
        assert_eq!(o.commands.len(), 2);
        assert_eq!(o.note, "take north uplink");
        assert_eq!(
            serde_json::from_str::<Orders>(&serde_json::to_string(&o).unwrap()).unwrap(),
            o
        );
    }

    #[test]
    fn tolerant_parser_keeps_valid_commands_when_one_is_malformed() {
        let json = r#"{"intent":"mix","commands":[{"cmd":"build","fabber":1,"def":"land/metal_extractor","lat":1.8,"lon":3.2},{"cmd":"resume","target":8},{"cmd":"move_group","group":"idle_combat","lat":90,"lon":0,"attack_move":true}]}"#;
        let (orders, errs) = Orders::parse_tolerant(json).unwrap();
        assert_eq!(orders.commands.len(), 2);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("command 1 malformed"));
    }

    /// Both seats name mirrored points with the same numbers, exactly.
    #[test]
    fn seat_frames_mirror() {
        for (lat, lon) in [(0.0, 0.0), (12.5, -40.0), (-40.0, 65.0), (44.0, 3.0)] {
            let a = from_lat_lon(PlayerId(0), lat, lon);
            let b = from_lat_lon(PlayerId(1), lat, lon);
            assert_eq!(b, map::mirror(a));
            let (la, lo) = to_lat_lon(PlayerId(0), a);
            assert!((la - lat as f64).abs() < 1e-3 && (lo - lon as f64).abs() < 1e-3);
        }
        let home = from_lat_lon(
            PlayerId(1),
            0.0,
            (vp_sim::map::BASE_X as f64 / COORD_SCALE) as f32,
        );
        assert!(home.dist2(V3::ints(-vp_sim::map::BASE_X, 0, 0)) < Fixed::ONE);
    }
}
