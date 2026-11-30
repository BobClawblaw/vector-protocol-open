//! Reads the observation text back. Every seat plays through a chat endpoint
//! and is shown [`render_text`](crate::render_text); a program behind such an
//! endpoint (the baseline bots) recovers what it needs with [`parse`], so it
//! knows exactly what a language model in its seat would know and no more.
//! Lines the parser does not know (a strategy note or scratchpad appended to
//! the prompt) are ignored.

use std::collections::BTreeMap;

/// Static per-def metadata parsed from `UNIT TYPES`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypeInfo {
    pub def: String,
    pub name: String,
    pub role: String,
    pub dps: f32,
    pub range: f32,
    pub hits: Vec<String>,
    pub moves_in: String,
    pub build_range: Option<f32>,
    pub armor_type: String,
}

/// One of your units, one of your structures, or a visible enemy.
#[derive(Clone, Debug, PartialEq)]
pub struct Entity {
    pub id: u32,
    pub def: String,
    pub name: String,
    pub role: String,
    pub lat: f32,
    pub lon: f32,
    pub hp_pct: f32,
    /// idle | move | attack_move | attack | build; empty for an enemy
    pub order: String,
    pub order_to: Option<(f32, f32)>,
    pub order_target: Option<u32>,
    pub building: bool,
    pub assigned_builder: Option<u32>,
    pub queued: u32,
    pub repeat_queue: bool,
    pub build_queued: u32,
    pub dps: f32,
    pub range: f32,
    /// Units only: the layers its weapons hit, what it moves in, its build reach.
    pub hits: Vec<String>,
    pub moves_in: String,
    pub build_range: Option<f32>,
    pub stance: String,
    pub retreat_hp_pct: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Buildable {
    pub def: String,
    pub role: String,
    pub cost: f32,
    pub build_time_s: f32,
    pub site: Option<String>,
    pub builders: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UplinkSeen {
    pub index: usize,
    pub lat: f32,
    pub lon: f32,
    pub owner: String,
    pub control_pct: i32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub tick: u32,
    pub game_time_s: f32,
    pub time_remaining_s: f32,
    pub grace_remaining_s: f32,
    pub metal: f32,
    pub metal_income: f32,
    pub metal_demand: f32,
    pub energy: f32,
    pub energy_income: f32,
    pub energy_demand: f32,
    pub score: f32,
    pub commander: Option<u32>,
    pub units_per_degree: f32,
    pub sectors: Vec<String>,
    pub uplinks: Vec<UplinkSeen>,
    pub domination_you_s: f32,
    pub domination_enemy_s: f32,
    /// (lat, lon, taken), nearest home first.
    pub metal_spots: Vec<(f32, f32, bool)>,
    pub clear_sites: Vec<(f32, f32)>,
    pub units: Vec<Entity>,
    pub structures: Vec<Entity>,
    pub buildable: Vec<Buildable>,
    pub enemies: Vec<Entity>,
    pub events: Vec<String>,
    pub rejected: Vec<String>,
}

/// A cursor over one line.
struct Cur<'a> {
    s: &'a str,
}

impl<'a> Cur<'a> {
    fn new(s: &'a str) -> Cur<'a> {
        Cur { s: s.trim_start() }
    }

    fn err(&self, what: &str) -> String {
        format!("expected {what} at {:?}", self.s)
    }

    fn lit(&mut self, t: &str) -> Result<(), String> {
        self.s = self
            .s
            .strip_prefix(t)
            .ok_or_else(|| self.err(&format!("{t:?}")))?
            .trim_start();
        Ok(())
    }

    fn try_lit(&mut self, t: &str) -> bool {
        self.lit(t).is_ok()
    }

    /// Up to the next space, or one of `stop`.
    fn word(&mut self, stop: &[char]) -> Result<&'a str, String> {
        let end = self
            .s
            .find(|c: char| c.is_whitespace() || stop.contains(&c))
            .unwrap_or(self.s.len());
        if end == 0 {
            return Err(self.err("a word"));
        }
        let (w, rest) = self.s.split_at(end);
        self.s = rest.trim_start();
        Ok(w)
    }

    fn num<T: std::str::FromStr>(&mut self, stop: &[char]) -> Result<T, String> {
        let w = self.word(stop)?;
        w.parse().map_err(|_| format!("not a number: {w:?}"))
    }

    fn between(&mut self, open: char, close: char) -> Result<&'a str, String> {
        let rest = self
            .s
            .strip_prefix(open)
            .ok_or_else(|| self.err(&format!("{open:?}")))?;
        let end = rest
            .find(close)
            .ok_or_else(|| self.err(&format!("{close:?}")))?;
        self.s = rest[end + close.len_utf8()..].trim_start();
        Ok(&rest[..end])
    }

    /// `(lat,lon)`
    fn pos(&mut self) -> Result<(f32, f32), String> {
        let inner = self.between('(', ')')?;
        let (a, b) = inner.split_once(',').ok_or_else(|| self.err("lat,lon"))?;
        let p = |v: &str| {
            v.trim()
                .parse::<f32>()
                .map_err(|_| format!("not a number: {v:?}"))
        };
        Ok((p(a)?, p(b)?))
    }

    fn id(&mut self) -> Result<u32, String> {
        self.lit("#")?;
        self.num(&[])
    }

    fn done(&self) -> bool {
        self.s.is_empty()
    }
}

fn parse_order(c: &mut Cur) -> Result<(String, Option<(f32, f32)>, Option<u32>), String> {
    let (mut order, mut order_to, mut order_target) = (String::new(), None, None);
    if c.try_lit("order") {
        order = c.word(&[])?.to_string();
        if c.try_lit("to") {
            order_to = Some(c.pos()?);
        } else if c.s.starts_with('#') {
            order_target = Some(c.id()?);
        }
    }
    Ok((order, order_to, order_target))
}

fn type_line(line: &str) -> Result<TypeInfo, String> {
    let mut c = Cur::new(line);
    let def = c.word(&[])?.to_string();
    let name = c.between('"', '"')?.to_string();
    let role = c.between('[', ']')?.to_string();
    if c.try_lit("hp") {
        let _: f32 = c.num(&[])?;
    }
    c.lit("dps")?;
    let dps = c.num(&[])?;
    c.lit("range")?;
    let range = c.num(&[])?;
    if c.try_lit("min") {
        let _: f32 = c.num(&[])?;
    }
    if c.try_lit("splash") {
        let _: f32 = c.num(&[])?;
    }
    c.lit("hits")?;
    let hits_s = c.word(&[])?;
    let hits = if hits_s == "nothing" {
        Vec::new()
    } else {
        hits_s.split('/').map(str::to_string).collect()
    };
    c.lit("moves")?;
    let moves_in = c.word(&[])?.to_string();
    if c.try_lit("spd") {
        let _: f32 = c.num(&[])?;
    }
    if c.try_lit("sight") {
        let _: f32 = c.num(&[])?;
    }
    let build_range = if c.try_lit("builds within") {
        Some(c.num(&[])?)
    } else {
        None
    };
    if c.try_lit("bp") {
        let _ = c.word(&[])?;
    }
    c.lit("armor")?;
    let armor_type = c.word(&[])?.to_string();
    Ok(TypeInfo {
        def,
        name,
        role,
        dps,
        range,
        hits,
        moves_in,
        build_range,
        armor_type,
    })
}

/// `#id def at (lat,lon) hp N% [order ...] [bq N] [stance S] [retreat N%]`
fn compact_unit_line(line: &str, types: &BTreeMap<String, TypeInfo>) -> Result<Entity, String> {
    let mut c = Cur::new(line);
    let id = c.id()?;
    let def = c.word(&[])?.to_string();
    c.lit("at")?;
    let (lat, lon) = c.pos()?;
    c.lit("hp")?;
    let hp_pct = c.num(&['%'])?;
    c.lit("%")?;
    let (order, order_to, order_target) = parse_order(&mut c)?;
    let mut build_queued = 0u32;
    let mut stance = "aggressive".to_string();
    let mut retreat_hp_pct = 0u8;
    while !c.done() {
        if c.try_lit("bq") {
            build_queued = c.num(&['/'])?;
            if c.try_lit("/") {
                let _ = c.word(&[]);
            }
            let _ = c.try_lit("FULL");
        } else if c.try_lit("stance") {
            stance = c.word(&[])?.to_string();
        } else if c.try_lit("retreat") {
            retreat_hp_pct = c.num(&['%'])?;
            let _ = c.try_lit("%");
        } else {
            break;
        }
    }
    let ti = types.get(&def);
    Ok(Entity {
        id,
        def,
        name: ti.map(|t| t.name.clone()).unwrap_or_default(),
        role: ti.map(|t| t.role.clone()).unwrap_or_default(),
        lat,
        lon,
        hp_pct,
        order,
        order_to,
        order_target,
        building: false,
        assigned_builder: None,
        queued: 0,
        repeat_queue: false,
        build_queued,
        dps: ti.map(|t| t.dps).unwrap_or(0.0),
        range: ti.map(|t| t.range).unwrap_or(0.0),
        hits: ti.map(|t| t.hits.clone()).unwrap_or_default(),
        moves_in: ti.map(|t| t.moves_in.clone()).unwrap_or_default(),
        build_range: ti.and_then(|t| t.build_range),
        stance,
        retreat_hp_pct,
    })
}

/// `#id def "name" [role] at (lat,lon) hp N% order ... [unfinished [by #F | abandoned]] queue N [repeat] dps D range R`
fn structure_line(line: &str) -> Result<Entity, String> {
    let mut c = Cur::new(line);
    let id = c.id()?;
    let def = c.word(&[])?.to_string();
    let name = c.between('"', '"')?.to_string();
    let role = c.between('[', ']')?.to_string();
    c.lit("at")?;
    let (lat, lon) = c.pos()?;
    c.lit("hp")?;
    let hp_pct = c.num(&['%'])?;
    c.lit("%")?;
    let (order, order_to, order_target) = parse_order(&mut c)?;
    let building = c.try_lit("unfinished");
    let mut assigned_builder = None;
    if building {
        if c.try_lit("by") {
            assigned_builder = Some(c.id()?);
        } else {
            let _ = c.try_lit("abandoned");
        }
    }
    c.lit("queue")?;
    let queued = c.num(&[])?;
    let repeat_queue = c.try_lit("repeat");
    if c.s.starts_with('(') {
        let _ = c.between('(', ')')?;
    }
    c.lit("dps")?;
    let dps = c.num(&[])?;
    c.lit("range")?;
    let range = c.num(&[])?;
    Ok(Entity {
        id,
        def,
        name,
        role,
        lat,
        lon,
        hp_pct,
        order,
        order_to,
        order_target,
        building,
        assigned_builder,
        queued,
        repeat_queue,
        build_queued: 0,
        dps,
        range,
        hits: Vec::new(),
        moves_in: String::new(),
        build_range: None,
        stance: "aggressive".into(),
        retreat_hp_pct: 0,
    })
}

fn uplink_line(line: &str) -> Result<UplinkSeen, String> {
    let mut c = Cur::new(line);
    let index = c.id()? as usize;
    c.lit("at")?;
    let (lat, lon) = c.pos()?;
    c.lit("owner")?;
    let owner = c.word(&[])?.to_string();
    let pct_str = c.between('(', ')')?;
    let control_pct: i32 = pct_str
        .trim_end_matches('%')
        .trim()
        .parse()
        .map_err(|_| format!("bad uplink pct {pct_str:?}"))?;
    Ok(UplinkSeen {
        index,
        lat,
        lon,
        owner,
        control_pct,
    })
}

fn buildable_line(line: &str) -> Result<Buildable, String> {
    let mut c = Cur::new(line);
    let def = c.word(&[])?.to_string();
    let role = c.between('[', ']')?.to_string();
    c.lit("cost")?;
    let cost = c.num(&[])?;
    let build_time_s = c.num(&['s'])?;
    c.lit("s")?;
    let site = if c.try_lit("on") {
        Some(c.word(&[])?.to_string())
    } else {
        None
    };
    let builders = if c.try_lit("by") {
        c.word(&[])?
            .split(',')
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .collect()
    } else {
        Vec::new()
    };
    Ok(Buildable {
        def,
        role,
        cost,
        build_time_s,
        site,
        builders,
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    None,
    Sectors,
    Uplinks,
    Metal,
    ClearSites,
    UnitTypes,
    Units,
    Structures,
    Buildable,
    Enemy,
    Events,
    Rejected,
}

/// Reads an observation rendered by [`render_text`](crate::render_text).
pub fn parse(text: &str) -> Result<Seen, String> {
    let mut seen = Seen::default();
    let mut types: BTreeMap<String, TypeInfo> = BTreeMap::new();
    let mut section = Section::None;
    let mut have_tick = false;
    for (n, line) in text.lines().enumerate() {
        let at = |e: String| format!("observation line {}: {e}", n + 1);
        // sector rows are indented by their latitude, not by two spaces
        if section == Section::Sectors {
            let mut c = Cur::new(line);
            if c.num::<i32>(&[]).is_ok() && !c.done() {
                seen.sectors.push(c.s.to_string());
                continue;
            }
        }
        let item = line.starts_with("  ");
        if !item {
            section = Section::None;
        }
        if let Some(rest) = line.strip_prefix("TICK ") {
            let mut c = Cur::new(rest);
            seen.tick = c.num(&[]).map_err(at)?;
            let mut c = Cur::new(c.between('(', ')').map_err(at)?);
            seen.game_time_s = c.num(&['s']).map_err(at)?;
            c.lit("s elapsed,").map_err(at)?;
            seen.time_remaining_s = c.num(&['s']).map_err(at)?;
            have_tick = true;
        } else if let Some(rest) = line.strip_prefix("BUILD PHASE: ") {
            let mut c = Cur::new(rest);
            if let Ok(s) = c.num::<f32>(&['s']) {
                seen.grace_remaining_s = s;
            }
        } else if let Some(rest) = line.strip_prefix("YOU: ") {
            let mut c = Cur::new(rest);
            (|| -> Result<(), String> {
                c.lit("metal")?;
                seen.metal = c.num(&['/'])?;
                if c.try_lit("/") {
                    let _: f32 = c.num(&[])?;
                }
                c.lit("(+")?;
                seen.metal_income = c.num(&['/'])?;
                c.lit("/s, demand")?;
                seen.metal_demand = c.num(&['/'])?;
                c.lit("/s), energy")?;
                seen.energy = c.num(&['/'])?;
                if c.try_lit("/") {
                    let _: f32 = c.num(&[])?;
                }
                c.lit("(+")?;
                seen.energy_income = c.num(&['/'])?;
                c.lit("/s, demand")?;
                seen.energy_demand = c.num(&['/'])?;
                c.lit("/s), score")?;
                seen.score = c.num(&[','])?;
                c.lit(",")?;
                c.num::<u32>(&['/'])?;
                if c.try_lit("/") {
                    c.num::<u32>(&[])?;
                }
                c.lit("units,")?;
                c.num::<u32>(&[])?;
                c.lit("structures, commander")?;
                seen.commander = if c.try_lit("none") {
                    None
                } else {
                    Some(c.id()?)
                };
                Ok(())
            })()
            .map_err(at)?;
        } else if let Some(rest) = line.strip_prefix("PLANET: ") {
            let i = rest
                .find("1 degree = ")
                .ok_or_else(|| at("no scale".into()))?;
            let mut c = Cur::new(&rest[i + "1 degree = ".len()..]);
            seen.units_per_degree = c.num(&[]).map_err(at)?;
        } else if line.starts_with("SECTORS") {
            section = Section::Sectors;
        } else if line.starts_with("UPLINKS") {
            if let Some(i) = line.find("dom timer you ") {
                let mut c = Cur::new(&line[i + "dom timer you ".len()..]);
                if let Ok(y) = c.num::<f32>(&['s']) {
                    seen.domination_you_s = y;
                    if c.try_lit("s / enemy")
                        && let Ok(e) = c.num::<f32>(&['s'])
                    {
                        seen.domination_enemy_s = e;
                    }
                }
            }
            section = Section::Uplinks;
        } else if line.starts_with("METAL SPOTS") {
            section = Section::Metal;
        } else if line.starts_with("CLEAR BUILD SITES") {
            section = Section::ClearSites;
        } else if line.starts_with("UNIT TYPES") {
            section = Section::UnitTypes;
        } else if line.starts_with("UNITS") {
            section = Section::Units;
        } else if line.starts_with("STRUCTURES") {
            section = Section::Structures;
        } else if line.starts_with("BUILDABLE") {
            section = Section::Buildable;
        } else if line.starts_with("VISIBLE ENEMY") {
            section = Section::Enemy;
        } else if line.starts_with("EVENTS") {
            section = Section::Events;
        } else if line.starts_with("REJECTED LAST WINDOW") {
            section = Section::Rejected;
        } else if item {
            let body = line.trim();
            match section {
                Section::Uplinks => seen.uplinks.push(uplink_line(body).map_err(at)?),
                Section::Metal => {
                    let (spot, taken) = match body.strip_suffix(" taken") {
                        Some(s) => (s, true),
                        None => (body, false),
                    };
                    let (a, b) = spot
                        .split_once(',')
                        .ok_or_else(|| at(format!("bad metal spot {body:?}")))?;
                    let p = |v: &str| {
                        v.parse::<f32>()
                            .map_err(|_| at(format!("bad number {v:?}")))
                    };
                    seen.metal_spots.push((p(a)?, p(b)?, taken));
                }
                Section::ClearSites => {
                    let (a, b) = body
                        .split_once(',')
                        .ok_or_else(|| at(format!("bad clear site {body:?}")))?;
                    let p = |v: &str| {
                        v.parse::<f32>()
                            .map_err(|_| at(format!("bad number {v:?}")))
                    };
                    seen.clear_sites.push((p(a)?, p(b)?));
                }
                Section::UnitTypes => {
                    let ti = type_line(body).map_err(at)?;
                    types.insert(ti.def.clone(), ti);
                }
                Section::Units => seen.units.push(compact_unit_line(body, &types).map_err(at)?),
                Section::Structures => seen.structures.push(structure_line(body).map_err(at)?),
                Section::Buildable => seen.buildable.push(buildable_line(body).map_err(at)?),
                Section::Enemy if body == "none" => {}
                Section::Enemy => seen
                    .enemies
                    .push(compact_unit_line(body, &types).map_err(at)?),
                Section::Events => seen.events.push(body.to_string()),
                Section::Rejected => seen.rejected.push(body.to_string()),
                Section::None | Section::Sectors => {}
            }
        }
    }
    if !have_tick {
        return Err("no observation in the message (no TICK line)".into());
    }
    Ok(seen)
}
