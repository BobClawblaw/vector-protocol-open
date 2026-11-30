//! `game-ai`: the source game's own AI, played from its doctrine
//! (`doctrine.json`, see `doctrine.rs`) and the observation text alone, like
//! every other seat. Stateless: each reply is a pure function of the text.
//!
//! - Each idle commander or fabber takes the highest-priority fabber build
//!   whose builders include it, that it can build, that is under its
//!   instance limit (foundations some builder is working on) and whose
//!   conditions hold, placed by the build's placement type: metal extractors
//!   on the nearest free metal spot (to home, or to the builder), others in
//!   rings round home (outer rings first for perimeter builds).
//! - Each finished factory with fewer than two queued trains its
//!   highest-priority factory build whose conditions hold; equal priorities
//!   take turns by window, as the source picks among them.
//! - The unit pool (army units near home) forms platoons: the
//!   highest-priority platoon build whose conditions hold and whose template
//!   slots fill (each slot up to its max, at least its min) takes those units
//!   to its target. Raids go for economy, attacks for the nearest known
//!   enemy structure, scouts for the far side.
//!
//! Approximations, because one planet and one observation are all there is:
//! - multi-planet, orbital, nuke and teleporter tests are false; the enemy
//!   is always present (`AloneOnPlanet` false); no naval deployment;
//! - personality: `PreventsWaste` only (no tutorial or slow-expansion tags);
//! - metal efficiency is read from the stock (no demand figure is given):
//!   1 + (metal - 2 x income) / (10 x income); energy efficiency is
//!   (income + stock / 10) / demand; storage is the commander's 1500 plus
//!   20000 per metal storage;
//! - `HaveEcoForAdvanced` is a metal income of 60/s; a basic fabber is
//!   needed below two plus one per 30/s of income; `NeedBasic*Factory` is
//!   false (the doctrine then builds basic factories while the economy is
//!   basic), `NeedAdvanced*Factory` is true once the economy is advanced and
//!   none of that kind stands;
//! - threats are the dps of seen enemies, by layer; a target near the enemy
//!   home whose commander is unseen counts our own commander's dps there
//!   (the factions mirror); `CanAttackWithPoolUnits*` holds when the
//!   platoon's dps (scaled by health) beats the threat at its target;
//! - no assisting (the sim has no assist order).
//!
//! Additions the doctrine does not state: the pool defends a threatened
//! base, the commander only builds within 420 units of home, and a platoon
//! in the field that is idle presses on while it can win, else comes home.

use crate::bots::{
    DEFEND_RADIUS, Decision, ENEMY_HOME, EXPAND_RADIUS, GAP, SLOT_RINGS, SLOTS_PER_RING, WAVE_DEG,
    deg, half_size, pos, round1,
};
use crate::doctrine::{Build, Conditions, Doctrine, PlatoonBuild, Test};
use std::collections::{BTreeMap, BTreeSet};
use vp_protocol::text::{Entity, Seen};
use vp_protocol::{Command, Orders};

const HOME: (f32, f32) = (0.0, 52.0);
const ENEMY_BASE: (f32, f32) = (0.0, -52.0);

/// World units from home that count as the base.
const BASE_RADIUS: f32 = 170.0;
/// World units round a target whose enemies defend it.
const THREAT_RADIUS: f32 = 120.0;
/// Metal income (per second) that counts as an advanced economy.
const ECO_FOR_ADVANCED: f32 = 50.0;
/// Basic fabbers the doctrine's `MetMinBasicFabberCount` asks for.
const MIN_FABBERS: usize = 2;
const PLANET_RADIUS: f32 = vp_sim::map::BASE_X as f32;
/// Where scouts look, in turn: the far side, off the line between the bases.
const SCOUT_POINTS: [(f32, f32); 6] = [
    (40.0, 120.0),
    (40.0, -120.0),
    (-25.0, 150.0),
    (-25.0, -150.0),
    (60.0, 180.0),
    (15.0, 180.0),
];

enum Value {
    Bool(bool),
    Num(f64),
    Unknown,
}

pub fn decide(s: &Seen) -> Option<Decision> {
    let d = Doctrine::get()?;
    let mut g = GameAi {
        d,
        s,
        thoughts: Vec::new(),
        commands: Vec::new(),
        claimed: Vec::new(),
        started: BTreeMap::new(),
        unknown: BTreeSet::new(),
        builder: None,
        factory: None,
        pool: Vec::new(),
        platoon: Vec::new(),
        target: None,
    };
    g.construct();
    g.produce();
    let (pool, field) = g.platoons();
    if !g.unknown.is_empty() {
        let names: Vec<&str> = g.unknown.iter().map(String::as_str).collect();
        g.think(format!(
            "tests read as false (not modelled): {}",
            names.join(", ")
        ));
    }
    let intent = format!(
        "game AI: {pool} in the pool, {field} in the field, {} factories, {} extractors",
        g.s.structures
            .iter()
            .filter(|e| e.role == "factory")
            .count(),
        g.s.structures
            .iter()
            .filter(|e| e.def.contains("metal_extractor"))
            .count()
    );
    Some(Decision {
        thoughts: g.thoughts,
        orders: Orders {
            intent,
            note: String::new(),
            commands: g.commands,
        },
    })
}

struct GameAi<'a> {
    d: &'a Doctrine,
    s: &'a Seen,
    thoughts: Vec<String>,
    commands: Vec<Command>,
    /// Sites taken this window, with their half-sizes.
    claimed: Vec<((f32, f32), f32)>,
    /// Foundations ordered this window, by def.
    started: BTreeMap<String, i64>,
    unknown: BTreeSet<String>,
    // what the tests being evaluated are about
    builder: Option<&'a Entity>,
    factory: Option<&'a Entity>,
    pool: Vec<&'a Entity>,
    platoon: Vec<&'a Entity>,
    target: Option<(f32, f32)>,
}

fn compare(x: f64, op: &str, v: f64) -> bool {
    match op {
        "<" => x < v,
        "<=" => x <= v,
        ">" => x > v,
        ">=" => x >= v,
        "==" => x == v,
        "!=" => x != v,
        _ => false,
    }
}

impl<'a> GameAi<'a> {
    fn think(&mut self, t: String) {
        self.thoughts.push(t);
    }

    fn upd(&self) -> f32 {
        self.s.units_per_degree.max(1.0)
    }

    fn window(&self) -> usize {
        (self.s.tick / 200) as usize
    }

    fn staging(&self) -> (f32, f32) {
        (round1(HOME.0 + 40.0 / self.upd()), round1(HOME.1 - 40.0 / self.upd()))
    }

    fn types(&self, def: &str) -> &'a [String] {
        self.d.def(def).map(|u| u.types.as_slice()).unwrap_or(&[])
    }

    fn own(&self) -> impl Iterator<Item = &'a Entity> + use<'a> {
        self.s.units.iter().chain(self.s.structures.iter())
    }

    fn home_dist(&self, p: (f32, f32)) -> f32 {
        deg(p, HOME) * self.upd()
    }

    fn is_air(&self, e: &Entity) -> bool {
        self.d.def(&e.def).is_some_and(|u| u.is_air || u.is_orbital)
    }

    fn cost(&self, def: &str) -> f32 {
        self.s
            .buildable
            .iter()
            .find(|b| b.def == def)
            .map(|b| b.cost)
            .or_else(|| self.d.def(def).map(|u| u.cost.to_f64() as f32))
            .unwrap_or(f32::MAX)
    }

    fn metal_efficiency(&self) -> f32 {
        let i = self.s.metal_income.max(0.1);
        1.0 + (self.s.metal - 2.0 * i) / (10.0 * i)
    }

    fn energy_efficiency(&self) -> f32 {
        if self.s.energy_demand <= 0.0 {
            return 10.0;
        }
        (self.s.energy_income + self.s.energy / 10.0) / self.s.energy_demand
    }

    fn basic_fabbers(&self, advanced: bool) -> usize {
        let tier = if advanced {
            "UNITTYPE_Advanced"
        } else {
            "UNITTYPE_Basic"
        };
        self.s
            .units
            .iter()
            .filter(|u| u.role == "fabber" && self.types(&u.def).iter().any(|t| t == tier))
            .count()
    }

    /// The nearest seen enemy mobile within the defence radius of home.
    fn threat_at_home(&self) -> Option<(f32, f32)> {
        self.s
            .enemies
            .iter()
            .filter(|e| e.role != "structure" && e.role != "factory")
            .filter(|e| self.home_dist(pos(e)) <= DEFEND_RADIUS)
            .min_by(|a, b| {
                self.home_dist(pos(a))
                    .total_cmp(&self.home_dist(pos(b)))
                    .then(a.id.cmp(&b.id))
            })
            .map(pos)
    }

    /// Damage per second of a kind of force: enemy or ours, near home or
    /// anywhere. `Land`/`Surface`/`AntiSurface` count ground-hitting weapons
    /// of units that are not aircraft, `Air` aircraft, `AntiAir` weapons that
    /// hit air, `Naval` ships; orbital, nuke and economy threats are 0.
    fn threat(&self, kind: &str, enemy: bool, base_only: bool) -> f32 {
        let list: Vec<&Entity> = if enemy {
            self.s.enemies.iter().collect()
        } else {
            self.own().collect()
        };
        list.into_iter()
            .filter(|e| !base_only || self.home_dist(pos(e)) <= BASE_RADIUS)
            .filter(|e| match kind {
                "Land" | "Surface" | "AntiSurface" => {
                    !self.is_air(e) && e.moves_in != "water" && e.role != "commander"
                }
                "Air" => self.is_air(e),
                "AntiAir" => e.hits.iter().any(|h| h == "air"),
                "Naval" => e.moves_in == "water",
                _ => false,
            })
            .map(|e| e.dps)
            .sum()
    }

    fn count(&self, expr: Option<&vp_sim::roster::BuildExpr>, near_home: Option<f32>) -> f64 {
        let Some(expr) = expr else { return 0.0 };
        self.own()
            .filter(|e| near_home.is_none_or(|r| self.home_dist(pos(e)) <= r))
            .filter(|e| expr.matches(self.types(&e.def)))
            .count() as f64
    }

    /// What one test reads, for the builder, factory or platoon in hand.
    fn value(&self, t: &Test) -> Value {
        use Value::*;
        let s = self.s;
        let alias_def = || self.d.alias_def(&t.string0).map(str::to_string);
        match t.kind.as_str() {
            "UnitCountOnPlanet" | "UnitCount" => Num(self.count(t.types0.as_ref(), None)),
            "UnitCountInBase" => Num(self.count(t.types0.as_ref(), Some(BASE_RADIUS))),
            "UnitCountPerPlanetRadius" => {
                Num(self.count(t.types0.as_ref(), None) * 1000.0 / PLANET_RADIUS as f64)
            }
            "UnitRatioOnPlanet" => {
                let a = self.count(t.types0.as_ref(), None);
                let b = self.count(t.types1.as_ref(), None);
                Num(if b > 0.0 {
                    a / b
                } else if a > 0.0 {
                    f64::INFINITY
                } else {
                    0.0
                })
            }
            "UnitCountAroundBase" => {
                // value0 is the radius, value1 the count compared
                let Some(expr) = t.types0.as_ref() else {
                    return Unknown;
                };
                let list: Vec<&Entity> = if t.string0 == "Enemy" {
                    s.enemies.iter().collect()
                } else {
                    self.own().collect()
                };
                let n = list
                    .into_iter()
                    .filter(|e| self.home_dist(pos(e)) as f64 <= t.value0)
                    .filter(|e| expr.matches(self.types(&e.def)))
                    .count() as f64;
                Bool(compare(n, t.compare.as_deref().unwrap_or(">="), t.value1))
            }
            "UnitPoolCount" => {
                let Some(expr) = t.types0.as_ref() else {
                    return Unknown;
                };
                Num(self
                    .pool
                    .iter()
                    .filter(|e| expr.matches(self.types(&e.def)))
                    .count() as f64)
            }
            "AloneOnPlanet" | "HaveFullPlanetIntel" => Bool(false),
            "EnemyPresenceOnPlanet" | "EnemySurfacePresenceOnPlanet" => Bool(true),
            "EnemyAirPresenceOnPlanet" => Bool(s.enemies.iter().any(|e| self.is_air(e))),
            "HasPersonalityTag" => Bool(t.string0 == "PreventsWaste"),
            "HaveEcoForAdvanced" => Bool(s.metal_income >= ECO_FOR_ADVANCED),
            "CanDeployLandFromBase" => Bool(true),
            "CanDeployNavalFromBase" => Bool(false),
            "CanAffordBuildDemand" => {
                Bool(self.metal_efficiency() >= 1.0 && self.energy_efficiency() >= 1.0)
            }
            "CanAffordPotentialDrain" => match alias_def() {
                Some(def) => Bool(self.cost(&def) <= s.metal + s.metal_income * 30.0),
                None => Unknown,
            },
            "CanFindPlaceToBuild" => match alias_def() {
                Some(def) if def.contains("metal_extractor") => {
                    Bool(self.metal_spot(false).is_some())
                }
                Some(def) => Bool(self.site(&def, false).is_some()),
                None => Unknown,
            },
            "CanFindMetalSpotToBuildBasic" | "CanFindMetalSpotToBuildAdvanced" => {
                Bool(self.metal_spot(false).is_some())
            }
            "UnableToExpand" => Bool(self.metal_spot(false).is_none()),
            "BaseThreatened" => Bool(self.threat_at_home().is_some()),
            "CurrentMetalEfficiency" | "PotentialMetalEfficiency" => {
                Num(self.metal_efficiency() as f64)
            }
            "CurrentEnergyEfficiency" | "PotentialEnergyEfficiency" => {
                Num(self.energy_efficiency() as f64)
            }
            "MetalStorageFrac" => {
                let stores = s
                    .structures
                    .iter()
                    .filter(|e| e.def.contains("metal_storage") && !e.building)
                    .count();
                Num((s.metal / (1500.0 + 20000.0 * stores as f32)) as f64)
            }
            "MetalStorageToProductionRatio" => Num((s.metal / s.metal_income.max(0.1)) as f64),
            "EnergyStorageToProductionRatio" => Num((s.energy / s.energy_income.max(0.1)) as f64),
            "HaveSeenEnemyUnits" => match t.types0.as_ref() {
                Some(expr) => Bool(s.enemies.iter().any(|e| expr.matches(self.types(&e.def)))),
                None => Unknown,
            },
            "PlanetThreat" | "SystemThreat" => Num(self.threat(&t.string0, true, false) as f64),
            "BaseThreat" => Num(self.threat(&t.string0, true, true) as f64),
            "PlanetHighestEnemyArmyThreatRatio" | "BaseThreatRatio" => {
                let base = t.kind == "BaseThreatRatio";
                let theirs = self.threat(&t.string0, true, base);
                let ours = self.threat(&t.string1, false, base);
                Num(if ours > 0.0 {
                    (theirs / ours) as f64
                } else if theirs > 0.0 {
                    f64::INFINITY
                } else {
                    0.0
                })
            }
            "DesireMetal" => Bool(self.metal_efficiency() <= self.energy_efficiency()),
            "DesireEnergy" => Bool(self.energy_efficiency() < 1.2),
            "NeedBasicBotFabber" | "NeedBasicVehicleFabber" | "NeedBasicAirFabber" => {
                Bool(self.basic_fabbers(false) < MIN_FABBERS + (s.metal_income / 30.0) as usize)
            }
            "NeedAdvancedBotFabber" | "NeedAdvancedVehicleFabber" | "NeedAdvancedAirFabber" => {
                Bool(s.metal_income >= ECO_FOR_ADVANCED && self.basic_fabbers(true) < MIN_FABBERS)
            }
            "MetMinBasicFabberCount" => Bool(self.basic_fabbers(false) >= MIN_FABBERS),
            "NeedBasicBotFactory"
            | "NeedBasicVehicleFactory"
            | "NeedBasicAirFactory"
            | "NeedBasicNavalFactory" => Bool(false),
            "NeedAdvancedBotFactory" | "NeedAdvancedVehicleFactory" | "NeedAdvancedAirFactory" => {
                let kind = if t.kind.contains("Bot") {
                    "bot_factory_adv"
                } else if t.kind.contains("Air") {
                    "air_factory_adv"
                } else {
                    "vehicle_factory_adv"
                };
                Bool(
                    s.metal_income >= ECO_FOR_ADVANCED
                        && !s.structures.iter().any(|e| e.def.contains(kind)),
                )
            }
            "FactoryHasOpenSlot" => match self.factory {
                Some(f) => Bool(f.queued < 2),
                None => Unknown,
            },
            "FactorySlotsEmpty" => match self.factory {
                Some(f) => Bool(f.queued == 0),
                None => Unknown,
            },
            "DistFromMainBase" => match self.builder {
                Some(b) => Num(self.home_dist(pos(b)) as f64),
                None => Unknown,
            },
            "DistFromNearestEnemyThreat" => match self.builder {
                Some(b) => Num(s
                    .enemies
                    .iter()
                    .filter(|e| e.dps > 0.0)
                    .map(|e| (deg(pos(e), pos(b)) * self.upd()) as f64)
                    .fold(1e9, f64::min)),
                None => Unknown,
            },
            "CanAttackWithPoolUnitsLand"
            | "CanAttackWithPoolUnitsBomber"
            | "CanAttackWithPoolUnitsFighter" => Bool(self.can_attack()),
            _ => Unknown,
        }
    }

    fn passes(&mut self, t: &Test) -> bool {
        match self.value(t) {
            Value::Bool(b) => b == t.expect,
            Value::Num(x) => {
                let r = match t.compare.as_deref() {
                    Some(op) => compare(x, op, t.value0),
                    None => x != 0.0,
                };
                r == t.expect
            }
            Value::Unknown => {
                self.unknown.insert(t.kind.clone());
                false
            }
        }
    }

    fn holds(&mut self, c: &Conditions) -> bool {
        c.is_empty() || c.iter().any(|alt| alt.iter().all(|t| self.passes(t)))
    }

    // ---- construction ------------------------------------------------------

    /// Whether `builder` may build `def` (its `buildable_types`), and the
    /// observation lists `def` as buildable.
    fn can_build(&self, builder: &str, def: &str) -> bool {
        let (Some(b), Some(u)) = (self.d.def(builder), self.d.def(def)) else {
            return false;
        };
        b.buildable.matches(&u.types) && self.s.buildable.iter().any(|x| x.def == def)
    }

    /// Foundations of `def` some builder of ours is working on, plus those
    /// ordered this window.
    fn under_way(&self, def: &str) -> i64 {
        let working: BTreeSet<u32> = self.s.units.iter().filter_map(|u| u.order_target).collect();
        self.s
            .structures
            .iter()
            .filter(|e| e.def == def && e.building && working.contains(&e.id))
            .count() as i64
            + self.started.get(def).copied().unwrap_or(0)
    }

    fn reach(&self) -> f32 {
        match self.builder {
            Some(b) if b.role == "commander" => EXPAND_RADIUS,
            _ => f32::MAX,
        }
    }

    /// The nearest free metal spot, to the builder (`from_builder`) or home,
    /// within the builder's reach, not crowded by a building of ours nor
    /// within reach of a seen armed enemy.
    fn metal_spot(&self, from_builder: bool) -> Option<(f32, f32)> {
        let upd = self.upd();
        let from = match self.builder {
            Some(b) if from_builder => pos(b),
            _ => (0.0, 0.0),
        };
        let reach = self.reach();
        self.s
            .metal_spots
            .iter()
            .filter(|(_, _, taken)| !taken)
            .map(|&(lat, lon, _)| (lat, lon))
            .filter(|&p| self.home_dist(p) <= reach)
            .filter(|&p| {
                self.s.structures.iter().all(|e| {
                    let d = deg(pos(e), p) * upd;
                    if e.def.contains("metal_extractor") {
                        d > 7.0
                    } else {
                        d > half_size(&e.def) + 10.0 + GAP
                    }
                })
            })
            .filter(|&p| self.claimed.iter().all(|(c, _)| deg(*c, p) * upd > 7.0))
            .filter(|&p| {
                self.s
                    .enemies
                    .iter()
                    .filter(|e| e.dps > 0.0)
                    .all(|e| deg(pos(e), p) * upd > THREAT_RADIUS)
            })
            .min_by(|a, b| deg(*a, from).total_cmp(&deg(*b, from)))
    }

    /// The first ring slot round home where `def` stays clear of our
    /// buildings, of this window's claims and of metal spots; outer rings
    /// first on the `perimeter`. As in the other bots, after a refusal the
    /// search turns round each ring by the window number.
    fn site(&self, def: &str, perimeter: bool) -> Option<(f32, f32)> {
        let upd = self.upd();
        let size = half_size(def);
        let turn = if self.s.rejected.is_empty() {
            0
        } else {
            1 + self.window()
        };
        let mut rings = SLOT_RINGS.to_vec();
        if perimeter {
            rings.reverse();
        }
        for ring in rings {
            if ring > self.reach() {
                continue;
            }
            for k in 0..SLOTS_PER_RING {
                let a = ((k + turn) % SLOTS_PER_RING) as f32 * std::f32::consts::TAU
                    / SLOTS_PER_RING as f32;
                let p = (
                    round1(HOME.0 + ring * a.cos() / upd),
                    round1(HOME.1 + ring * a.sin() / upd),
                );
                let clear = self
                    .s
                    .structures
                    .iter()
                    .all(|s| deg(pos(s), p) * upd > size + half_size(&s.def) + GAP)
                    && self
                        .claimed
                        .iter()
                        .all(|(c, h)| deg(*c, p) * upd > size + h + GAP)
                    && self
                        .s
                        .metal_spots
                        .iter()
                        .all(|&(lat, lon, _)| deg((lat, lon), p) * upd > size + 10.0 + GAP);
                if clear {
                    return Some(p);
                }
            }
        }
        None
    }

    fn place(&self, b: &Build) -> Option<(f32, f32)> {
        if b.def.contains("metal_extractor") {
            self.metal_spot(b.placement == "FromBuilder")
        } else {
            self.site(&b.def, b.placement.contains("Perimeter"))
        }
    }

    fn construct(&mut self) {
        let d = self.d;
        let builders: Vec<&'a Entity> = self
            .s
            .units
            .iter()
            .filter(|u| (u.role == "commander" || u.role == "fabber") && u.order == "idle")
            .collect();
        for u in builders {
            self.builder = Some(u);
            let mut options: Vec<&'a Build> = d
                .fabber_builds
                .iter()
                .filter(|b| b.builders.iter().any(|a| d.is(a, &u.def)))
                .filter(|b| self.can_build(&u.def, &b.def))
                .collect();
            options.sort_by(|a, b| b.priority.total_cmp(&a.priority));
            let mut chosen = None;
            for b in options {
                if b.instances >= 0 && self.under_way(&b.def) >= b.instances {
                    continue;
                }
                if !self.holds(&b.conditions) {
                    continue;
                }
                if let Some(at) = self.place(b) {
                    chosen = Some((b, at));
                    break;
                }
            }
            match chosen {
                Some((b, at)) => {
                    self.think(format!(
                        "#{} {}: \"{}\" (priority {}) -> {} at ({:.1}, {:.1})",
                        u.id, u.def, b.name, b.priority, b.def, at.0, at.1
                    ));
                    self.claimed.push((at, half_size(&b.def)));
                    *self.started.entry(b.def.clone()).or_insert(0) += 1;
                    self.commands.push(Command::Build {
                        fabber: u.id,
                        def: b.def.clone(),
                        lat: at.0,
                        lon: at.1,
                        replace: false,
                    });
                }
                None => self.think(format!("#{} {}: no build order holds", u.id, u.def)),
            }
        }
        self.builder = None;
    }

    // ---- production --------------------------------------------------------

    fn produce(&mut self) {
        let d = self.d;
        let staging = self.staging();
        let factories: Vec<&'a Entity> = self
            .s
            .structures
            .iter()
            .filter(|e| e.role == "factory" && !e.building)
            .collect();
        // builds limited to one at a time go to one factory per window
        let mut single: BTreeSet<&str> = BTreeSet::new();
        for f in factories {
            self.commands.push(Command::Rally {
                factory: f.id,
                lat: staging.0,
                lon: staging.1,
            });
            if f.queued >= 2 {
                continue;
            }
            self.factory = Some(f);
            let mut options: Vec<&'a Build> = d
                .factory_builds
                .iter()
                .filter(|b| b.builders.iter().any(|a| d.is(a, &f.def)))
                .filter(|b| self.can_build(&f.def, &b.def))
                .collect();
            options.sort_by(|a, b| b.priority.total_cmp(&a.priority));
            let mut passing: Vec<&'a Build> = Vec::new();
            for b in options {
                if passing.first().is_some_and(|p| p.priority > b.priority) {
                    break;
                }
                if b.instances == 1 && single.contains(b.def.as_str()) {
                    continue;
                }
                if self.holds(&b.conditions) {
                    passing.push(b);
                }
            }
            self.factory = None;
            if passing.is_empty() {
                self.think(format!("factory #{} {}: no build order holds", f.id, f.def));
                continue;
            }
            let b = passing[(self.window() + f.id as usize) % passing.len()];
            if b.instances == 1 {
                single.insert(b.def.as_str());
            }
            self.think(format!(
                "factory #{} {}: \"{}\" (priority {}, {} of {} at that priority) -> train {}",
                f.id,
                f.def,
                b.name,
                b.priority,
                passing
                    .iter()
                    .position(|p| std::ptr::eq(*p, b))
                    .unwrap_or(0)
                    + 1,
                passing.len(),
                b.def
            ));
            self.commands.push(Command::Train {
                factory: f.id,
                def: b.def.clone(),
                count: 1,
                repeat: None,
                replace: false,
            });
        }
    }

    // ---- platoons ----------------------------------------------------------

    fn strength(units: &[&Entity]) -> f32 {
        units.iter().map(|u| u.dps * u.hp_pct / 100.0).sum()
    }

    /// The enemy dps defending `at`: seen armed enemies round it, and the
    /// enemy commander near its home when it is not in sight.
    fn defence(&self, at: (f32, f32)) -> f32 {
        let upd = self.upd();
        let seen: f32 = self
            .s
            .enemies
            .iter()
            .filter(|e| deg(pos(e), at) * upd <= THREAT_RADIUS)
            .map(|e| e.dps)
            .sum();
        let commander_seen = self.s.enemies.iter().any(|e| e.role == "commander");
        let near_home = deg(at, ENEMY_HOME) * upd <= BASE_RADIUS;
        let commander = if near_home && !commander_seen {
            self.s
                .units
                .iter()
                .find(|u| u.role == "commander")
                .map(|u| u.dps)
                .unwrap_or(0.0)
        } else {
            0.0
        };
        seen + commander
    }

    fn can_attack(&self) -> bool {
        match self.target {
            Some(at) => Self::strength(&self.platoon) > self.defence(at),
            None => false,
        }
    }

    fn centre(units: &[&Entity]) -> (f32, f32) {
        if units.is_empty() {
            return (0.0, 0.0);
        }
        let n = units.len() as f32;
        (
            units.iter().map(|u| u.lat).sum::<f32>() / n,
            units.iter().map(|u| u.lon).sum::<f32>() / n,
        )
    }

    /// The far side's metal spots: ours turned by the mirror, plus the
    /// enemy extractors in sight.
    fn raid_points(&self) -> Vec<(f32, f32)> {
        let mut points: Vec<(f32, f32)> = self
            .s
            .enemies
            .iter()
            .filter(|e| e.def.contains("metal_extractor"))
            .map(pos)
            .collect();
        points.extend(self.s.metal_spots.iter().take(12).map(|&(lat, lon, _)| {
            let lon = if lon > 0.0 { lon - 180.0 } else { lon + 180.0 };
            (lat, round1(lon))
        }));
        points
    }

    fn attack_target(&self, from: (f32, f32)) -> (f32, f32) {
        self.s
            .enemies
            .iter()
            .filter(|e| e.role == "structure" || e.role == "factory")
            .min_by(|a, b| {
                deg(pos(a), from)
                    .total_cmp(&deg(pos(b), from))
                    .then(a.id.cmp(&b.id))
            })
            .map(pos)
            .unwrap_or(ENEMY_BASE)
    }

    /// Where a platoon of this build goes.
    fn platoon_target(&self, p: &PlatoonBuild, from: (f32, f32)) -> Option<(f32, f32)> {
        match p.task.as_str() {
            "Scout" => Some(SCOUT_POINTS[self.window() % SCOUT_POINTS.len()]),
            "FighterAttack" => self
                .s
                .enemies
                .iter()
                .filter(|e| self.is_air(e))
                .min_by(|a, b| deg(pos(a), from).total_cmp(&deg(pos(b), from)))
                .map(pos),
            _ if p.name.contains("Raid") => {
                let points = self.raid_points();
                // seen extractors first, else the mirrored spots in turn
                let seen = self
                    .s
                    .enemies
                    .iter()
                    .filter(|e| e.def.contains("metal_extractor"))
                    .count();
                if seen > 0 {
                    points[..seen]
                        .iter()
                        .min_by(|a, b| deg(**a, from).total_cmp(&deg(**b, from)))
                        .copied()
                } else if points.is_empty() {
                    None
                } else {
                    Some(points[self.window() % points.len()])
                }
            }
            _ => Some(self.attack_target(from)),
        }
    }

    /// Platoons of this build already out: distinct destinations of units
    /// in the field headed for a point of its kind.
    fn out(&self, p: &PlatoonBuild, field: &[&Entity]) -> i64 {
        let upd = self.upd();
        let kind: Vec<(f32, f32)> = match p.task.as_str() {
            "Scout" => SCOUT_POINTS.to_vec(),
            _ if p.name.contains("Raid") => self.raid_points(),
            _ => return 0,
        };
        let dests: BTreeSet<(i32, i32)> = field
            .iter()
            .filter_map(|u| u.order_to)
            .filter(|t| kind.iter().any(|k| deg(*k, *t) * upd <= 20.0))
            .map(|t| ((t.0 * 10.0) as i32, (t.1 * 10.0) as i32))
            .collect();
        dests.len() as i64
    }

    /// Fill a template's slots from the pool, in slot order.
    fn fill(&self, template: &str) -> Option<Vec<&'a Entity>> {
        let slots = self.d.templates.get(template)?;
        let mut taken: Vec<&'a Entity> = Vec::new();
        for slot in slots {
            let mut n = 0;
            for u in &self.pool {
                if slot.max.is_some_and(|m| n >= m) {
                    break;
                }
                if !taken.iter().any(|t| t.id == u.id) && slot.types.matches(self.types(&u.def)) {
                    taken.push(u);
                    n += 1;
                }
            }
            if n < slot.min {
                return None;
            }
        }
        (!taken.is_empty()).then_some(taken)
    }

    fn send(&mut self, ids: Vec<u32>, to: (f32, f32), attack: bool, why: String) {
        if ids.is_empty() {
            return;
        }
        self.think(format!(
            "{} {} units to ({:.1}, {:.1}): {why}",
            if attack { "attack-move" } else { "move" },
            ids.len(),
            to.0,
            to.1
        ));
        self.commands.push(Command::Move {
            ids,
            lat: to.0,
            lon: to.1,
            attack_move: attack,
        });
    }

    /// Form platoons from the pool and keep the field moving. Returns the
    /// pool and field sizes.
    fn platoons(&mut self) -> (usize, usize) {
        let d = self.d;
        let home = HOME;
        let army: Vec<&'a Entity> = self
            .s
            .units
            .iter()
            .filter(|u| u.role != "commander" && u.role != "fabber")
            .collect();
        let (pool, field): (Vec<&'a Entity>, Vec<&'a Entity>) = army.into_iter().partition(|u| {
            deg(pos(u), home) <= WAVE_DEG && u.order_to.is_none_or(|t| deg(t, home) <= WAVE_DEG)
        });
        let sizes = (pool.len(), field.len());
        self.pool = pool;

        if let Some(at) = self.threat_at_home() {
            let ids = self.pool.iter().map(|u| u.id).collect();
            self.send(
                ids,
                at,
                true,
                "the base is threatened: the pool defends".into(),
            );
            self.pool.clear();
        }

        let mut builds: Vec<&'a PlatoonBuild> = d
            .platoon_builds
            .iter()
            .filter(|p| {
                matches!(
                    p.task.as_str(),
                    "LandAttack" | "Scout" | "FighterAttack" | "BomberAttack"
                )
            })
            .collect();
        builds.sort_by(|a, b| b.priority.total_cmp(&a.priority));
        loop {
            let mut formed = None;
            for p in &builds {
                if p.instances >= 0 && self.out(p, &field) >= p.instances {
                    continue;
                }
                let Some(units) = self.fill(&p.template) else {
                    continue;
                };
                self.platoon = units;
                self.target = self.platoon_target(p, Self::centre(&self.platoon));
                if self.target.is_some() && self.holds(&p.conditions) {
                    formed = Some((*p, self.target.unwrap()));
                    break;
                }
            }
            let Some((p, at)) = formed else { break };
            let units = std::mem::take(&mut self.platoon);
            let ids: Vec<u32> = units.iter().map(|u| u.id).collect();
            self.pool.retain(|u| !ids.contains(&u.id));
            let why = format!(
                "\"{}\" (priority {}): {} units, strength {:.0} vs {:.0} defending",
                p.name,
                p.priority,
                units.len(),
                Self::strength(&units),
                self.defence(at)
            );
            self.send(ids, at, true, why);
            // its destination is not in the text until next window: form no
            // more of a limited kind now
            if p.instances >= 0 {
                builds.retain(|b| b.name != p.name);
            }
        }
        self.platoon.clear();
        self.target = None;

        // the pool's remainder waits at staging
        let staging = self.staging();
        let upd = self.upd();
        let idle: Vec<u32> = self
            .pool
            .iter()
            .filter(|u| u.order == "idle" && deg(pos(u), staging) * upd > 20.0)
            .map(|u| u.id)
            .collect();
        self.send(idle, staging, true, "the pool gathers at staging".into());

        // platoons in the field that stopped: press on while they can win
        let idle: Vec<&'a Entity> = field
            .iter()
            .copied()
            .filter(|u| u.order == "idle")
            .collect();
        if !idle.is_empty() {
            let at = self.attack_target(Self::centre(&idle));
            let ids = idle.iter().map(|u| u.id).collect();
            if Self::strength(&idle) > self.defence(at) {
                self.send(ids, at, true, "target reached: press on".into());
            } else {
                self.send(
                    ids,
                    staging,
                    false,
                    "too weak to press on: back to the pool".into(),
                );
            }
        }
        sizes
    }
}
