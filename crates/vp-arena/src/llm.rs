//! OpenAI-compatible chat driver: turns an observation into a model request and
//! parses the reply back into `Orders`.
//!
//! Endpoints come from the cluster config, never from hard-coded URLs.

use crate::cluster::{ClusterConfig, Endpoint};
use crate::console::{Console, Stream};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::time::{Duration, Instant};
use vp_protocol::{Observation, Orders, render_text};

#[derive(Clone, Debug)]
struct IntelEntry {
    def: String,
    lat: f32,
    lon: f32,
    seen_at_s: f32,
}

pub struct LlmAgent {
    pub name: String,
    endpoint: Endpoint,
    pub temperature: f32,
    pub max_tokens: u32,
    pub enable_thinking: Option<bool>,
    retries: u32,
    window_s: u32,
    /// Cross-turn strategy scratchpad echoed back to the model next window.
    last_note: String,
    /// Fog-of-war enemy memory: entity id -> last seen position & timestamp.
    intel: BTreeMap<u32, IntelEntry>,
    pub calls: u32,
    pub invalid: u32,
    pub failures: u32,
    pub total_ms: u64,
    /// Token usage as reported by the endpoint's `usage` block (0 if it sends none).
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    /// Where the reasoning and reply stream to as they arrive.
    pub console: Option<Console>,
}

/// Build the system prompt for a given decision window length.
/// Every seat receives this exact prompt (and its digest is recorded in
/// replay headers and tournament reports).
pub fn system_prompt(window_s: u32) -> String {
    format!(
        r#"You command an army in Vector Protocol, a strategic RTS fought on a flat 2.5D battlefield.
The game is turn-based: the clock pauses every {window_s} seconds of game time and both players
submit orders simultaneously. Reply with ONE JSON object (no prose, no markdown fences):

{{"intent":"<short summary>","note":"<optional brief plan for next turn>","commands":[...]}}

COORDINATES: flat 2.5D arena with Cartesian (lat, lon) coordinates in your own frame
(lat -46..+46, lon -70..+70; 1 degree = 10 world units). Your home base is at (0, 52), the
central Uplink #0 is at (0, 0), and the enemy home base is at (0, -52). During the 2-minute
build phase you stay in your own half (lon >= 0); once the barrier drops, push straight across
lon = 0 or flank north/south (lat ±28) to capture Uplinks and assault the enemy base. Twin
navigable naval lakes sit at (33, 18.5) and (-33, -18.5).

COMMANDS (use actual numeric entity ids shown as #N in your observation — check YOU for your commander id):
  {{"cmd":"build","fabber":<id>,"def":"land/metal_extractor","lat":0.7,"lon":38.6}}
  {{"cmd":"resume","fabber":<id>,"target":<struct_id>}}
  {{"cmd":"cancel","target":<struct_id>}}
  {{"cmd":"train","factory":<id>,"def":"land/assault_bot","count":4,"repeat":true,"replace":false}}
  {{"cmd":"repeat","factory":<id>,"enabled":true}}
  {{"cmd":"rally","factory":<id>,"lat":0.0,"lon":20.0}}
  {{"cmd":"move_group","group":"idle_combat","lat":0.0,"lon":0.0,"attack_move":true}}
  {{"cmd":"move","ids":[<id1>,<id2>],"lat":21.0,"lon":-25.0,"attack_move":true}}
  {{"cmd":"attack","ids":[<id1>,<id2>],"target":<enemy_id>}}
  {{"cmd":"set_stance","ids":[<id1>],"stance":"defensive","retreat_hp_pct":35}}
  {{"cmd":"repair","fabber":<id>,"target":<friendly_id>}}
  {{"cmd":"reclaim","fabber":<id>,"wreck":<wreck_id>}}
  {{"cmd":"guard","ids":[<id1>],"target":<friendly_id>}}
  {{"cmd":"patrol","ids":[<id1>],"lat":28.0,"lon":0.0}}
  {{"cmd":"launch_nuke","launcher":<id>,"lat":0.0,"lon":-52.0}}
  {{"cmd":"link_teleporter","a":<tele1>,"b":<tele2>}}
  {{"cmd":"airlift","transport":<id>,"unit":<unit_id>,"lat":0.0,"lon":-25.0}}
  {{"cmd":"launch_pods","cannon":<id>,"lat":0.0,"lon":-40.0}}
  {{"cmd":"transfer","ids":[<orbital_id>],"body":2}}
  {{"cmd":"launch_planet","source_body":2,"target_body":1}}
  {{"cmd":"fire_annihilaser","source_body":2,"target_body":1}}
  {{"cmd":"stop","ids":[<id1>]}}

RULES & MECHANICS:
- Fabber build queues, multi-fabber assist & factory assist: issuing multiple "build" commands to a
  fabber queues them in order (max 12 queued per fabber, `bq N`; pass "replace":true to abort).
  Multiple fabbers CAN assist the same foundation via "resume": their build power (`bp`, metal/s)
  stacks! Your Commander has massive `35/s` build power (3.5x a T1 fabber): walk it out safely inside
  your base perimeter during Build Phase (00:00-02:00) to turbo-build Energy Plants, assist your T2
  factory foundation via `resume`, or `guard` your highest-priority factory to boost production!
  Fabbers ordered to "guard" a completed factory assist its unit production speed!
- Field Repair & Wreckage Reclaim: idle fabbers, Commanders, and mobile Suture/Aegis Medic combat fabbers
  automatically repair wounded allies (energy-only, FREE of metal!) and reclaim metal from nearby
  WRECKS. Use "guard" to have Suture/Aegis Medic follow and heal your frontline tanks mid-battle, or pair
  `retreat_hp_pct` with home fabbers so wounded tanks retreat, repair, and rejoin the fight!
- T2 Factory Tech Tree: each T2 factory requires its matching T1 fabber (`land/fabrication_bot` ->
  `land/bot_factory_adv`, `land/fabrication_vehicle` -> `land/vehicle_factory_adv`,
  `air/fabrication_aircraft` -> `air/air_factory_adv`). The Commander CANNOT build T2 factories.
  Train a `land/fabrication_vehicle` or `air/fabrication_aircraft` first if you want T2 vehicles/air.
  Always check BUILDABLE's "by ..." tag to verify which builder/factory can construct each def.
- Placement: metal extractors must sit on a listed free METAL SPOT. For factories and other land
  structures, pick from CLEAR BUILD SITES (non-extractors automatically nudge off metal spots and
  overlaps).
- Economy & Storage Caps: metal and energy are capped (`metal X/CAP`, `energy X/CAP`); build
  `land/metal_storage` (+2500 M) or `land/energy_storage` (+45k E) if banking hits cap. Watch
  "energy (+income/s, demand/s)": heavy artillery (`land/artillery_long`, `land/artillery_short`, `land/tactical_missile_launcher`, `orbital/orbital_laser`)
  also drains energy per shot, and if energy hits 0 all builders/factories throttle down!
- Factory queues & rallies: "train" APPENDS to a factory's queue unless you pass "replace":true
  (check `queue N [repeat] (...)` on each factory before adding duplicates). Set "repeat":true for
  continuous production. Factory rally points automatically issue `attack_move` to newly built units.
- Army control & stances: prefer "move_group" (groups: all_combat, idle_combat, land_combat,
  air_combat, naval_combat, idle_land, or a unit def). `guard` escorts allies (or assists a factory);
  `patrol` loops attack-move; `defensive` stance leashes chases within 12 degrees; `hold` never chases.
- Combat, Radar, Stealth & Special Weapons:
  * Check UNIT TYPES for `hp`, `dps`, `range`, `min`, `splash`, `spd`, `sight`, and `hits`.
  * `land/bot_bomb` (Spark Detonator), `land/land_mine`, and `sea/sea_mine` self-destruct on detonation for massive AoE.
  * Radars (`land/radar`, `land/radar_adv`, `orbital/radar_satellite`) reveal anonymous `RADAR CONTACTS` far beyond visual sight;
    submarines and mines stay stealthy outside close sight/sonar.
  * Strategic Nukes (`land/nuke_launcher`, `sea/nuclear_sub`) stockpile warheads (`ammo N`); fire with
    `launch_nuke` (15s flight), and counter with `land/anti_nuke_launcher` (auto-intercepts within 31 deg!).
  * Teleporters (`land/teleporter`) auto-pair (or `link_teleporter`) and warp ground armies across the
    map (or across planets in System mode!) for 500 energy per unit.
  * `air/transport` (Osprey) airlifts ground units via `airlift`; `land/unit_cannon` loads up to 12
    light units via `train` and fires ballistic drop pods anywhere via `launch_pods`.
  * Orbital Layer: `orbital/orbital_launcher` builds orbital fighters (`orbital/orbital_fighter`), recon satellites
    (`orbital/radar_satellite`), orbital fabbers (`orbital/orbital_fabrication_bot`), and orbital laser platforms (`orbital/orbital_laser`);
    counter orbital threats from ground with `orbital/ion_defense` (Starward Ion Cannon).
  * In SOLAR SYSTEM mode (`SOLAR SYSTEM PLANETS` shown): your homeworld and the enemy homeworld are
    SEPARATE PLANETS! Check `PLANET:` for your home body vs enemy home body!
    - Your home Teleporter is ALREADY LINKED to your forward beachhead on **Forge Moon (body #2)**:
      rally your home factories or `move` ground armies onto your home Teleporter to warp reinforcements
      instantly across space onto Forge Moon to seize all 3 Moon Uplinks!
    - Use `{{"cmd":"transfer","ids":[<id1>,...],"body":2}}` (or `body:3` / enemy home body) to fly your
      `orbital/orbital_fighter`, `orbital/orbital_laser`, `orbital/orbital_fabrication_bot`, and
      `orbital/orbital_lander` ships between planets!
    - Send your `orbital/orbital_fabrication_bot` to **Titan Gas Giant (body #3)** to build `orbital/mining_platform`
      (Aether Harvester: +36 M/s & +9000 E/s!), or build `orbital/orbital_factory` + `orbital/orbital_laser` to raid
      the enemy homeworld from orbit, or build 3 `orbital/delta_v_engine` (Impulse Thruster) on **Forge Moon (body #2)**
      and call `launch_planet` to SMASH THE MOON INTO THE ENEMY HOMEWORLD!

STRATEGIC PHASES & VICTORY CONDITIONS:
- ESTABLISHED STARTER BASE: Both sides begin with an identical fortified base: Commander, 4 Metal
  Extractors, 4 Energy Plants, Bot + Vehicle + Air Factories, 2 Laser Turrets, 2 AA Towers,
  2 Fabrication Bots (can start `land/bot_factory_adv` immediately; train `land/fabrication_vehicle`
  first before starting `land/vehicle_factory_adv`), and a starter garrison (4 Light Tanks,
  4 Assault Bots, 2 Fighters).
- UNIT CAP ({cap} MOBILE UNITS MAX): Factories pause automatically once you reach {cap} mobile
  units (`units X/{cap}`, which counts ALL mobile units including Commander, fabbers, and scouts;
  do not overbuild fabbers). Do NOT spam swarms of cheap T1 assault bots! Tech to T2 Advanced
  Factories early: each T2 factory must be STARTED by its matching T1 fabber (`bot_factory_adv` by
  `land/fabrication_bot`, `vehicle_factory_adv` by `land/fabrication_vehicle`, `air_factory_adv` by
  `air/fabrication_aircraft`), and once placed, your Commander and ANY fabber can assist it via
  `resume`! Spend your {cap}-unit cap on high-value combined-arms squads: heavy tanks (Pulsar,
  Paladin, Cinder), artillery (Scorpion), T2 bots (Centurion, Longbow sniper, Quiver missiles),
  gunships (Mantis), bombers (Vortex), and AA escorts.
- 2-MINUTE BUILD & TECH PHASE (00:00-02:00): During the first 2 minutes, both sides are protected
  by a hemisphere peace barrier (cannot cross lon < 0, weapons hold fire, Uplinks locked). Expand
  metal/energy, train extra fabbers to assist a T2 Advanced Factory, and stage squads for 02:00.
- VICTORY CONDITIONS (any of three):
  1. COMMANDER KILL: destroy the enemy commander (protect yours; losing it loses immediately!).
  2. DOMINATION: 5 neutral Uplinks sit across the battlefield (see UPLINKS; unlock at 02:00). Any
     mobile unit (land, air, naval, or fabber) within 4.5 degrees (45u) captures an Uplink at 10%/s
     (10s neutral->owned, 20s enemy->owned). Capture is boolean presence: 1 unit captures as fast as
     20, and any enemy unit inside 4.5 degrees freezes capture. Each owned Uplink grants 13 degrees
     (130u) vision PLUS +6 metal/s and +300 energy/s! Holding 4 or more Uplinks for 300 consecutive
     seconds (5:00) wins the match.
  3. SCORE CAP (40:00): highest score wins = enemy value destroyed + standing asset cost + Uplink
     control score + 10% banked metal. Kills within 18 degrees (180u) of your own home earn ZERO
     score, so passive defense cannot win: expand, tech to T2 combined arms, contest Uplinks, and attack.

- Every entity ID in JSON must be a plain integer (e.g. `33`, never `#33`), and only `build` structures currently listed in BUILDABLE (train `land/fabrication_vehicle` first before starting `land/vehicle_factory_adv`, `air/fabrication_aircraft` before `air/air_factory_adv`).
- Use the optional "note" field (1-2 short sentences) to remember your multi-turn strategy; it will
be echoed back to you on the next turn as YOUR LAST NOTE."#,
        cap = vp_sim::UNIT_CAP,
    )
}

pub fn prompt_hash(window_s: u32) -> String {
    vp_protocol::replay::text_hash(&system_prompt(window_s))
}

impl LlmAgent {
    pub fn new(name: &str, cfg: &ClusterConfig, window_s: u32) -> Result<LlmAgent, String> {
        let endpoint = cfg
            .endpoint(name)
            .ok_or_else(|| format!("no agent '{name}' in cluster config"))?
            .clone();
        // Fair benchmark: every model plays with the same sampling settings and
        // the same output budget, so per-endpoint overrides are refused.
        if endpoint.temperature.is_some() || endpoint.max_tokens.is_some() {
            return Err(format!(
                "agent '{name}' sets its own temperature/max_tokens; benchmark seats share [defaults]"
            ));
        }
        Ok(LlmAgent {
            name: name.to_string(),
            temperature: cfg.defaults.temperature.unwrap_or(0.6),
            max_tokens: cfg.defaults.max_tokens.unwrap_or(16384),
            enable_thinking: endpoint.enable_thinking,
            retries: cfg.defaults.retries.unwrap_or(1),
            window_s,
            last_note: String::new(),
            intel: BTreeMap::new(),
            endpoint,
            calls: 0,
            invalid: 0,
            failures: 0,
            total_ms: 0,
            prompt_tokens: 0,
            completion_tokens: 0,
            console: None,
        })
    }

    pub fn avg_ms(&self) -> f64 {
        if self.calls == 0 {
            0.0
        } else {
            self.total_ms as f64 / self.calls as f64
        }
    }

    fn chat(&mut self, messages: &Value, timeout: Duration) -> Result<String, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global((!timeout.is_zero()).then_some(timeout))
            .build()
            .into();
        let url = format!(
            "{}/chat/completions",
            self.endpoint.base_url.trim_end_matches('/')
        );
        let mut body = json!({
            "model": self.endpoint.model,
            "messages": messages,
            "temperature": self.temperature,
            "max_tokens": self.max_tokens,
            // Streamed so the console shows the reasoning as it is produced;
            // the final chunk carries the token usage.
            "stream": true,
            "stream_options": {"include_usage": true},
        });
        if let Some(think) = self.enable_thinking {
            body["chat_template_kwargs"] = json!({ "enable_thinking": think });
        }
        let mut req = agent.post(&url).header("content-type", "application/json");
        if let Some(key) = &self.endpoint.api_key {
            req = req.header("authorization", format!("Bearer {key}"));
        }
        let mut resp = req.send_json(body).map_err(|e| format!("request: {e}"))?;
        let mut content = String::new();
        let mut usage = Value::Null;
        let reader = BufReader::new(resp.body_mut().as_reader());
        for line in reader.lines() {
            let line = line.map_err(|e| format!("stream: {e}"))?;
            let Some(data) = line.strip_prefix("data:").map(str::trim) else {
                continue;
            };
            if data == "[DONE]" {
                break;
            }
            let chunk: Value =
                serde_json::from_str(data).map_err(|e| format!("decode: {e}: {data}"))?;
            if chunk["usage"].is_object() {
                usage = chunk["usage"].clone();
            }
            let delta = &chunk["choices"][0]["delta"];
            // Servers name the reasoning channel differently.
            let thinking = delta["reasoning_content"]
                .as_str()
                .or_else(|| delta["reasoning"].as_str())
                .unwrap_or("");
            let text = delta["content"].as_str().unwrap_or("");
            if let Some(c) = self.console.as_mut() {
                c.stream(Stream::Thinking, thinking);
                c.stream(Stream::Reply, text);
            }
            content.push_str(text);
        }
        self.prompt_tokens += usage["prompt_tokens"].as_u64().unwrap_or(0);
        self.completion_tokens += usage["completion_tokens"].as_u64().unwrap_or(0);
        if content.is_empty() {
            return Err("the reply had no content".into());
        }
        Ok(content)
    }

    fn update_intel(&mut self, obs: &Observation) -> String {
        let now = obs.game_time_s;
        for e in &obs.known_enemy {
            self.intel.insert(
                e.id,
                IntelEntry {
                    def: e.def.clone(),
                    lat: e.lat,
                    lon: e.lon,
                    seen_at_s: now,
                },
            );
        }
        // Prune intel older than 3 minutes.
        self.intel.retain(|_, v| now - v.seen_at_s <= 180.0);
        let visible_ids: Vec<u32> = obs.known_enemy.iter().map(|e| e.id).collect();
        let mut remembered: Vec<(u32, &IntelEntry)> = self
            .intel
            .iter()
            .filter(|(id, _)| !visible_ids.contains(id))
            .map(|(&id, v)| (id, v))
            .collect();
        remembered.sort_by(|a, b| b.1.seen_at_s.total_cmp(&a.1.seen_at_s));
        remembered.truncate(10);
        if remembered.is_empty() {
            return String::new();
        }
        let mut s = String::from("\nLAST SEEN ENEMIES (fog-of-war memory, currently out of sight):\n");
        for (id, e) in remembered {
            s.push_str(&format!(
                "  #{id} {} last seen at ({:.1},{:.1}) {:.0}s ago\n",
                e.def,
                e.lat,
                e.lon,
                (now - e.seen_at_s).max(0.0)
            ));
        }
        s
    }

    /// Ask the model for orders. Returns `Some((orders, parse_errors))` on a
    /// usable reply (even if individual commands were malformed, valid commands
    /// are preserved), or `None` on transport failure / unparseable root JSON.
    pub fn ask(
        &mut self,
        obs: &Observation,
        timeout: Duration,
    ) -> Option<(Orders, Vec<String>)> {
        let intel_block = self.update_intel(obs);
        let mut user = render_text(obs);
        if !intel_block.is_empty() {
            user.push_str(&intel_block);
        }
        if !self.last_note.is_empty() {
            user.push_str(&format!("\nYOUR LAST NOTE: {}\n", self.last_note));
        }
        let sys = system_prompt(self.window_s);
        let mut messages = json!([
            {"role": "system", "content": sys},
            {"role": "user", "content": user},
        ]);
        self.calls += 1;
        let start = Instant::now();

        let mut attempt = 0;
        let mut dropped = 0;
        loop {
            match self.chat(&messages, timeout) {
                Ok(reply) => {
                    self.total_ms += start.elapsed().as_millis() as u64;
                    match parse_orders_tolerant(&reply) {
                        Ok((orders, errs)) => {
                            if !orders.note.is_empty() {
                                self.last_note = orders.note.clone();
                            }
                            return Some((orders, errs));
                        }
                        Err(reason) => {
                            self.invalid += 1;
                            if let Some(c) = self.console.as_mut() {
                                c.problem(&format!("reply is not a usable orders object: {reason}"));
                            }
                            if attempt == self.retries {
                                eprintln!("[{}] unusable reply: {}", self.name, truncate(&reply));
                                return None;
                            }
                            attempt += 1;
                            messages.as_array_mut().unwrap().push(json!({
                                "role": "assistant",
                                "content": reply,
                            }));
                            messages.as_array_mut().unwrap().push(json!({
                                "role": "user",
                                "content": format!("Your reply could not be parsed ({reason}). Reply with ONLY a valid JSON object matching {{\"intent\":\"...\",\"commands\":[...]}}."),
                            }));
                        }
                    }
                }
                Err(e) => {
                    let wait = timeout.is_zero().then(|| BACKOFF.get(dropped)).flatten();
                    let note = match wait {
                        Some(s) => format!("request failed: {e}; trying again in {s} s"),
                        None => format!("request failed: {e}"),
                    };
                    if let Some(c) = self.console.as_mut() {
                        c.problem(&note);
                    }
                    eprintln!("[{}] {note}", self.name);
                    if let Some(&s) = wait {
                        dropped += 1;
                        std::thread::sleep(Duration::from_secs(s));
                        continue;
                    }
                    self.failures += 1;
                    self.total_ms += start.elapsed().as_millis() as u64;
                    return None;
                }
            }
        }
    }
}

/// Seconds to wait before each retry of a failed request (turn-based only).
const BACKOFF: [u64; 3] = [2, 5, 10];

fn truncate(s: &str) -> String {
    if s.len() <= 200 {
        s.to_string()
    } else {
        let mut end = 200;
        while !s.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        format!("{}…", &s[..end])
    }
}

/// Extract the first balanced top-level `{...}` JSON object, properly ignoring
/// braces inside JSON string literals and respecting `\"` escapes.
/// Also recovers replies where the model dropped only the final closing `}` after `]`.
fn extract_json_object(text: &str) -> Option<String> {
    let start = text.find('{')?;
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for (i, ch) in text[start..].char_indices() {
        if in_str {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(text[start..start + i + 1].to_string());
                }
            }
            _ => {}
        }
    }
    // Common LLM slip: dropped the single final closing `}` after `"commands":[...]`.
    if depth == 1 && !in_str && text[start..].trim_end().ends_with(']') {
        return Some(format!("{}}}", text[start..].trim_end()));
    }
    None
}

/// Pull a JSON object out of a model reply, tolerating `<think>` blocks,
/// code fences, stray prose, minor LLM JSON slips (bare `#id`, stray quote after
/// number, missing final `}`), and individual malformed commands.
fn parse_orders_tolerant(reply: &str) -> Result<(Orders, Vec<String>), String> {
    let reply = reply
        .rsplit_once("</think>")
        .map_or(reply, |(_, after)| after);
    let text = strip_fences(reply);
    let json = match extract_json_object(text) {
        Some(j) => j,
        None => {
            let cleaned = vp_protocol::sanitize_llm_json(text);
            match extract_json_object(&cleaned) {
                Some(j) => j,
                None => {
                    // Truncated reply (e.g. cut off mid-command or missing `]}`):
                    // salvage all complete valid commands inside `"commands":[...]`.
                    if let Some(salvaged) = Orders::salvage_commands(text)
                        .or_else(|| Orders::salvage_commands(&cleaned))
                    {
                        return Ok(salvaged);
                    }
                    return Err("no JSON object found".to_string());
                }
            }
        }
    };
    Orders::parse_tolerant(&json)
}

fn strip_fences(s: &str) -> &str {
    if let Some(i) = s.find("```") {
        let after = &s[i + 3..];
        let after = after.strip_prefix("json").unwrap_or(after);
        if let Some(j) = after.find("```") {
            return after[..j].trim();
        }
        return after.trim();
    }
    s.trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fenced_noisy_and_braced_string_replies() {
        let a = "```json\n{\"intent\":\"go {fast}\",\"note\":\"hold north\",\"commands\":[{\"cmd\":\"stop\",\"ids\":[1]}]}\n```";
        let (o, e) = parse_orders_tolerant(a).unwrap();
        assert_eq!(o.commands.len(), 1);
        assert_eq!(o.intent, "go {fast}");
        assert_eq!(o.note, "hold north");
        assert!(e.is_empty());

        let b = "Sure! Here are orders: {\"intent\":\"x\",\"commands\":[]} Hope that helps.";
        assert_eq!(parse_orders_tolerant(b).unwrap().0.commands.len(), 0);
        assert!(parse_orders_tolerant("no json here").is_err());

        let c = "<think>maybe {\"intent\":\"wrong\"}</think>{\"intent\":\"right\",\"commands\":[]}";
        assert_eq!(parse_orders_tolerant(c).unwrap().0.intent, "right");

        // Partial recovery: 1 bad command does not wipe out valid commands!
        let d = r#"{"intent":"build","commands":[{"cmd":"build","fabber":1,"def":"land/metal_extractor","lat":1.0,"lon":2.0},{"cmd":"resume","target":8}]}"#;
        let (o, errs) = parse_orders_tolerant(d).unwrap();
        assert_eq!(o.commands.len(), 1);
        assert_eq!(errs.len(), 1);

        // Missing single final closing brace after `]` (real Ornith slip)
        let e = r#"{"intent":"push","commands":[{"cmd":"move_group","group":"all_combat","lat":0.0,"lon":2.0}]"#;
        let (o, errs) = parse_orders_tolerant(e).unwrap();
        assert_eq!(o.commands.len(), 1);
        assert!(errs.is_empty());

        // Stray quote after numeric literal before `}` (real Qwen38 slip)
        let f = r#"{"intent":"hold","commands":[{"cmd":"move","ids":[67],"lat":-15.0,"lon":-20.0"},{"cmd":"stop","ids":[2]}]}"#;
        let (o, errs) = parse_orders_tolerant(f).unwrap();
        assert_eq!(o.commands.len(), 2);
        assert!(errs.is_empty());

        // Truncated reply cut off mid-command (real GLM Seed 42 slip)
        let g = r#"{"intent":"rebuild","note":"trim queue","commands":[{"cmd":"train","factory":24,"def":"air/bomber","count":8,"repeat":true,"replace":true},{"cmd":"build","fabber":2,"def":"land/energy_plant","lat":-13.2,"lon":46.7},{"command"#;
        let (o, errs) = parse_orders_tolerant(g).unwrap();
        assert_eq!(o.intent, "rebuild");
        assert_eq!(o.note, "trim queue");
        assert_eq!(o.commands.len(), 2);
        assert!(errs.is_empty());

        // Missing `]}` with unbalanced quote in trailing command (real GLM Seed 43 slip)
        let h = r#"{"intent":"hold","commands":[{"cmd":"cancel","target":19},{"cmd":"resume","fabber":33,"target":679},{"cmd":"move","ids":[851],"lat":0.0,"2.0,"attack_move":true}]}"#;
        let (o, _errs) = parse_orders_tolerant(h).unwrap();
        assert_eq!(o.commands.len(), 2);

        // Missing quote on key `"lon:-8.0,` (real Ornith Seed 107 w76 slip)
        let i = r#"{"intent":"contest","commands":[{"cmd":"move_group","group":"all_combat","lat":-28.0,"lon:-8.0,"attack_move":true},{"cmd":"train","factory":76,"def":"land/bot_sniper","count":6,"repeat":true,"replace":false}]}"#;
        let (o, errs) = parse_orders_tolerant(i).unwrap();
        assert_eq!(o.commands.len(), 2);
        assert!(errs.is_empty());

        // Transposed `]}` at end `...true]}}` (real Ornith Seed 104 w3 slip)
        let j = r#"{"intent":"push","commands":[{"cmd":"move_group","group":"idle_combat","lat":0.0,"lon":0.0,"attack_move":true]}}"#;
        let (o, errs) = parse_orders_tolerant(j).unwrap();
        assert_eq!(o.commands.len(), 1);
        assert!(errs.is_empty());
    }
}
