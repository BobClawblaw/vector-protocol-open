//! Deterministic RTS simulation driven by the shipped game unit data.
//!
//! Everything here is integer fixed-point. Iteration order is always entity id
//! order, so a seed plus a command log reproduces a match exactly.

use crate::fixed::Fixed;
use crate::map::{self, Map, Medium, Terrain};
use crate::nav;
use crate::rng::Pcg32;
use crate::roster::{Roster, Site, UnitDef, layer};
use crate::vec3::V3;

pub const TICKS_PER_SECOND: u32 = 20;
/// 40-minute match cap (240 ten-second decision windows) so matches develop into
/// full T2/T3 combined-arms wars rather than ending in early T1 rushes.
pub const MAX_TICKS: u32 = 40 * 60 * TICKS_PER_SECOND;
/// 2-minute opening tech & expansion grace period: both sides start with an
/// equally established fortified base and use this window to expand, start T2
/// tech, and stage combined-arms armies before border crossing and Uplinks unlock.
pub const GRACE_TICKS: u32 = 2 * 60 * TICKS_PER_SECOND;
/// Maximum mobile (non-structure) units per player. Prevents 300-unit T1 ant
/// swarms and rewards teching up to high-value T2 tanks, artillery, and aircraft.
pub const UNIT_CAP: usize = 65;
/// A unit whose straight step rock or a structure refuses plans its route
/// again on ticks that are a multiple of this (half a second).
const REPLAN_TICKS: u32 = 10;
/// The cap score credits no kills within this many units of the killer's own
/// start (~21 degrees on R=500), so a side that only defends at home earns
/// nothing for it.
pub const HOME_RADIUS: i32 = 180;
/// Capture radius of a neutral Uplink control node, in world units.
pub const UPLINK_RADIUS: i32 = 45;
/// Vision radius granted by an owned Uplink.
pub const UPLINK_SIGHT: i32 = 130;
/// Strategic economic income granted per owned Uplink.
pub const UPLINK_METAL_RATE: i32 = 6;
pub const UPLINK_ENERGY_RATE: i32 = 300;
/// Number of the 5 Uplinks required to start the Domination timer.
pub const DOMINATION_UPLINKS: usize = 4;
/// Holding 4+ of the 5 Uplinks for 300 consecutive seconds (5:00) wins by domination.
pub const DOMINATION_TICKS: u32 = 300 * TICKS_PER_SECOND;
/// Maximum queued foundations per fabber.
const MAX_BUILD_QUEUE: usize = 12;
/// Base resource storage before building dedicated Metal/Energy Storage structures.
pub const BASE_METAL_STORAGE: i32 = 2500;
pub const BASE_ENERGY_STORAGE: i32 = 45000;
/// Maximum simultaneous reclaimable wreckage piles kept on the battlefield.
const MAX_WRECKS: usize = 120;
/// Maximum chase leash from a unit's anchor position when in `Stance::Defensive`.
const DEFENSIVE_LEASH: i32 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PlayerId(pub u8);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Win(PlayerId),
    Draw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinReason {
    CommanderKilled,
    Elimination,
    Domination,
    ScoreCap,
}

impl WinReason {
    pub fn as_str(self) -> &'static str {
        match self {
            WinReason::CommanderKilled => "commander",
            WinReason::Elimination => "elimination",
            WinReason::Domination => "domination",
            WinReason::ScoreCap => "score",
        }
    }
}

/// Autonomous tactical stance between decision windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stance {
    #[default]
    Aggressive,
    Defensive,
    Hold,
}

impl Stance {
    pub fn as_str(self) -> &'static str {
        match self {
            Stance::Aggressive => "aggressive",
            Stance::Defensive => "defensive",
            Stance::Hold => "hold",
        }
    }

    pub fn parse(s: &str) -> Option<Stance> {
        match s.to_ascii_lowercase().as_str() {
            "aggressive" | "aggro" | "offensive" | "attack" => Some(Stance::Aggressive),
            "defensive" | "defend" | "guard" => Some(Stance::Defensive),
            "hold" | "hold_position" => Some(Stance::Hold),
            _ => None,
        }
    }
}

/// Kind of celestial body in a match (FlatArena has a single Habitable body).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyKind {
    Habitable,
    MetalMoon,
    GasGiant,
}

impl BodyKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BodyKind::Habitable => "habitable",
            BodyKind::MetalMoon => "metal_moon",
            BodyKind::GasGiant => "gas_giant",
        }
    }
}

/// One planetary theater inside a match (`World::bodies`).
#[derive(Clone, Debug)]
pub struct PlanetBody {
    pub id: u8,
    pub name: &'static str,
    pub kind: BodyKind,
    /// Map & nav grid for this body (GasGiants are orbit-only).
    pub map: Map,
    /// Whether this body has been obliterated by an Impulse smash or Solaris Beam.
    pub destroyed: bool,
    /// Visual offset in the solar-system theater `(x, y)` in system units.
    pub system_pos: (i32, i32),
}

/// An interplanetary ship/lander transiting between two bodies.
#[derive(Clone, Debug)]
pub struct TransitFlight {
    pub id: u32,
    pub entity: Entity,
    pub from_body: u8,
    pub to_body: u8,
    pub elapsed: u32,
    pub flight_ticks: u32,
}

/// A moon propelled by Impulse Thruster engines on a collision course with a target planet.
#[derive(Clone, Debug)]
pub struct PlanetSmash {
    pub owner: PlayerId,
    pub source_body: u8,
    pub target_body: u8,
    pub elapsed: u32,
    pub flight_ticks: u32,
}

/// A Solaris Beam superweapon strike fired from Solaris Beam Nodes.
#[derive(Clone, Debug)]
pub struct AnnihilaserStrike {
    pub owner: PlayerId,
    pub source_body: u8,
    pub target_body: u8,
    pub elapsed: u32,
    pub charge_ticks: u32,
}

/// Live state of one neutral Uplink control node.
/// `control` runs from -100 (Player 1) through 0 (neutral) to +100 (Player 0),
/// so mirrored play always keeps `control` anti-symmetric.
#[derive(Clone, Copy, Debug)]
pub struct UplinkState {
    pub body: u8,
    pub pos: V3,
    pub owner: Option<PlayerId>,
    pub control: Fixed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    UnitComplete {
        owner: PlayerId,
        def: usize,
    },
    StructureComplete {
        owner: PlayerId,
        def: usize,
    },
    EntityDestroyed {
        owner: PlayerId,
        def: usize,
        at: V3,
        killer: Option<PlayerId>,
    },
    UnderAttack {
        owner: PlayerId,
        at: V3,
    },
    InsufficientResources {
        owner: PlayerId,
    },
    UplinkCaptured {
        owner: PlayerId,
        index: usize,
    },
    NukeLaunched {
        owner: PlayerId,
        target: V3,
    },
    NukeIntercepted {
        owner: PlayerId,
        at: V3,
    },
    NukeDetonated {
        owner: PlayerId,
        at: V3,
    },
    PodsLaunched {
        owner: PlayerId,
        target: V3,
        count: u32,
    },
    PodsLanded {
        owner: PlayerId,
        at: V3,
        count: u32,
    },
    PlanetSmashLaunched {
        owner: PlayerId,
        source_body: u8,
        target_body: u8,
    },
    PlanetAnnihilated {
        owner: PlayerId,
        body: u8,
    },
    AnnihilaserFired {
        owner: PlayerId,
        source_body: u8,
        target_body: u8,
    },
}

#[derive(Clone, Debug)]
pub enum Order {
    Idle,
    MoveTo(V3),
    AttackMove(V3),
    Attack(u32),
    /// Fabber constructing a structure entity that already exists.
    Build(u32),
    /// Fabber repairing a friendly unit/structure (or assisting a factory at full HP).
    Repair(u32),
    /// Fabber reclaiming metal from a wreckage pile id.
    Reclaim(u32),
    /// Escort a friendly unit (follow & defend, repair if fabber) or assist a friendly factory.
    Guard(u32),
    /// Loop attack-move between two waypoints `(from, to)`.
    Patrol(V3, V3),
    /// Air/orbital transport flying to pick up `unit_id` and drop at `dest`.
    AirliftLoad(u32, V3),
    /// Air/orbital transport carrying cargo to `dest` to unload.
    AirliftDrop(V3),
}

/// An in-flight strategic nuclear missile.
#[derive(Clone, Debug)]
pub struct NukeMissile {
    pub id: u32,
    pub owner: PlayerId,
    pub from: V3,
    pub to: V3,
    pub pos: V3,
    pub elapsed: u32,
    pub flight_ticks: u32,
    pub body: u8,
    pub target_body: u8,
}

/// An in-flight Unit Cannon drop-pod volley carrying light combat units.
#[derive(Clone, Debug)]
pub struct DropPodVolley {
    pub id: u32,
    pub owner: PlayerId,
    pub from: V3,
    pub to: V3,
    pub pos: V3,
    pub elapsed: u32,
    pub flight_ticks: u32,
    pub units: Vec<usize>,
    pub body: u8,
    pub target_body: u8,
}

/// Reclaimable metal wreckage left behind when a unit or structure is destroyed.
#[derive(Clone, Debug)]
pub struct Wreck {
    pub id: u32,
    pub body: u8,
    pub pos: V3,
    pub metal: Fixed,
    pub max_metal: Fixed,
    pub radius: Fixed,
}

#[derive(Clone, Debug)]
pub struct QueueItem {
    pub def: usize,
    pub progress: Fixed,
}

#[derive(Clone, Debug)]
pub struct Entity {
    pub id: u32,
    pub owner: PlayerId,
    pub def: usize,
    /// Planetary body index (`0` in single-arena Flat mode; `0..bodies.len()` in System mode).
    pub body: u8,
    /// On the body's surface (or orbital projection above it).
    pub pos: V3,
    pub hp: Fixed,
    pub max_hp: Fixed,
    pub order: Order,
    pub target: Option<u32>,
    pub queue: Vec<QueueItem>,
    /// Factories: when true, completed units are re-added to the back of `queue`.
    pub repeat_queue: bool,
    /// Fabbers: subsequent foundation entity ids to build after the current `Order::Build`.
    pub build_queue: Vec<u32>,
    /// Combat stance between decision windows.
    pub stance: Stance,
    /// Position anchored for `Stance::Defensive` chase leash.
    pub anchor: Option<V3>,
    /// Mobile units: auto-retreat toward home when HP drops below this percent (0 = disabled).
    pub retreat_hp_pct: u8,
    pub build_progress: Fixed,
    pub under_construction: bool,
    pub rally: Option<V3>,
    pub age: u32,
    /// Ticks until the primary weapon can fire again.
    pub cooldown: Fixed,
    /// Waypoints still to walk toward `path_goal` (land units; empty when the
    /// way is straight).
    pub path: Vec<V3>,
    /// The goal the current path was planned for.
    pub path_goal: Option<V3>,
    /// Stockpiled strategic missiles (nukes on launchers/subs, interceptors on anti-nukes).
    pub ammo_stock: u8,
    /// Metal progress toward fabricating the next missile/interceptor.
    pub ammo_progress: Fixed,
    /// Paired teleporter entity id (for `land/teleporter`).
    pub linked_to: Option<u32>,
    /// Cooldown ticks preventing immediate re-teleportation ping-pong.
    pub teleport_cd: u16,
    /// Stowed passenger entities carried inside a transport (`air/transport`, `orbital_lander`).
    pub cargo: Vec<Entity>,
    /// Loaded light unit defs inside a `land/unit_cannon` ready for drop-pod launch.
    pub pod_magazine: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct PlayerState {
    pub id: PlayerId,
    pub metal: Fixed,
    pub energy: Fixed,
    pub metal_income: Fixed,
    pub metal_demand: Fixed,
    pub energy_income: Fixed,
    pub energy_demand: Fixed,
    pub commander: Option<u32>,
    pub units_built: u32,
    pub units_lost: u32,
    pub value_destroyed: Fixed,
    /// Total uplink-ticks accumulated (each owned uplink adds 1 per tick).
    pub uplink_ticks: u32,
    /// Benchmark milestones.
    pub first_factory_tick: Option<u32>,
    pub peak_metal_income: Fixed,
    pub uplinks_captured: u32,
    pub max_tech_tier: u8,
}

#[derive(Clone, Debug)]
pub struct MatchConfig {
    pub seed: u64,
    pub players: u8,
}

pub struct World {
    pub tick: u32,
    pub map: Map,
    /// Planetary bodies in this match (`1` in Flat Arena mode, `4` in Solar System mode).
    pub bodies: Vec<PlanetBody>,
    /// True when running multi-planet Interplanetary Warfare mode (`--system`).
    pub system_mode: bool,
    pub roster: Roster,
    pub entities: Vec<Entity>,
    /// Reclaimable metal wreckage piles on the battlefield.
    pub wrecks: Vec<Wreck>,
    /// In-flight strategic nuclear missiles.
    pub nukes: Vec<NukeMissile>,
    /// In-flight Unit Cannon drop-pod volleys.
    pub drop_pods: Vec<DropPodVolley>,
    /// Interplanetary ships transiting between planetary bodies.
    pub transits: Vec<TransitFlight>,
    /// Active Impulse moon-smash trajectory, if launched.
    pub planet_smash: Option<PlanetSmash>,
    /// Active Solaris Beam strike, if fired.
    pub annihilaser: Option<AnnihilaserStrike>,
    pub players: Vec<PlayerState>,
    pub uplinks: Vec<UplinkState>,
    /// Consecutive ticks each player has held 3+ Uplinks.
    pub domination_ticks: [u32; 2],
    pub rng: Pcg32,
    pub outcome: Option<Outcome>,
    pub win_reason: Option<WinReason>,
    pub events: Vec<Event>,
    /// Rejected commands, per player, reported back in the next observation.
    pub command_errors: Vec<Vec<String>>,
    /// The shots fired in the last tick, for viewers to draw. Not part of the
    /// game state: nothing reads it back and the checksum leaves it out.
    pub shots: Vec<Shot>,
    /// Active repair / factory-assist beams `(fabber_id, target_id)` in the last tick (visual only).
    pub repair_beams: Vec<(u32, u32)>,
    /// Active reclaim beams `(fabber_id, wreck_pos)` in the last tick (visual only).
    pub reclaim_beams: Vec<(u32, V3)>,
    /// Teleporter warps `(from_pos, to_pos)` in the last tick (visual only).
    pub teleporter_flashes: Vec<(V3, V3)>,
    next_id: u32,
    /// Per-player throttle for `Event::UnderAttack` notifications.
    under_attack_cd: [u32; 2],
    /// cos/sin of the detour turns blocked units try: 30, 60 and 90 degrees.
    turns: [(Fixed, Fixed); 3],
}

/// One shot: who fired which of its weapons at whom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shot {
    pub attacker: u32,
    pub weapon: usize,
    pub target: u32,
}

/// Structures as obstacles for one tick of movement, bucketed by cell so a
/// moving unit only checks the buildings near it.
struct Solids {
    cell: Fixed,
    /// (cell, centre, body radius, entity id, is a structure)
    grid: Vec<((i64, i64, i64), V3, Fixed, u32, bool)>,
}

impl Solids {
    fn new(w: &World) -> Solids {
        // structures, and ground units where they stood at the start of the tick
        let items: Vec<(V3, Fixed, u32, bool)> = w
            .entities
            .iter()
            .filter(|e| w.roster.units[e.def].medium != Medium::Free)
            .map(|e| {
                let d = &w.roster.units[e.def];
                (e.pos, d.footprint, e.id, d.is_structure)
            })
            .collect();
        // a cell spans the widest footprint plus the widest moving body
        let body = w
            .roster
            .units
            .iter()
            .filter(|d| !d.is_structure)
            .map(|d| d.radius)
            .fold(Fixed::ZERO, |a, b| a.max(b));
        let cell = items
            .iter()
            .map(|i| i.1)
            .fold(Fixed::from_int(8), |a, b| a.max(b))
            + body;
        let mut s = Solids {
            cell,
            grid: Vec::new(),
        };
        s.grid = items
            .into_iter()
            .map(|(p, f, id, st)| (s.key(p), p, f, id, st))
            .collect();
        s.grid.sort_by_key(|g| (g.0, g.3));
        s
    }

    fn key(&self, p: V3) -> (i64, i64, i64) {
        let k = |c: Fixed| c.div(self.cell).floor();
        (k(p.x), k(p.y), k(p.z))
    }

    /// Whether unit `me`, a body of radius `r` stepping from `from` to `to`,
    /// pushes into a structure (or, with `units`, another ground unit): it
    /// overlaps one at `to` and is nearer its centre than at `from`, so a body
    /// already caught in an overlap can always step out of it.
    fn blocks(&self, from: V3, to: V3, r: Fixed, me: u32, units: bool) -> bool {
        let (kx, ky, kz) = self.key(to);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let k = (kx + dx, ky + dy, kz + dz);
                    let start = self.grid.partition_point(|g| g.0 < k);
                    for &(gk, c, f, id, structure) in &self.grid[start..] {
                        if gk != k {
                            break;
                        }
                        if id == me || !(structure || units) {
                            continue;
                        }
                        let min = f + r;
                        let d2 = to.dist2(c);
                        if d2 < min * min && d2 < from.dist2(c) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}

impl World {
    pub fn new(cfg: &MatchConfig, roster: Roster) -> World {
        let map = Map::generate(cfg.seed, cfg.players as usize);
        let players = (0..cfg.players)
            .map(|i| PlayerState {
                id: PlayerId(i),
                metal: Fixed::from_int(1500),
                energy: Fixed::from_int(15000),
                metal_income: Fixed::ZERO,
                metal_demand: Fixed::ZERO,
                energy_income: Fixed::ZERO,
                energy_demand: Fixed::ZERO,
                commander: None,
                units_built: 0,
                units_lost: 0,
                value_destroyed: Fixed::ZERO,
                uplink_ticks: 0,
                first_factory_tick: None,
                peak_metal_income: Fixed::ZERO,
                uplinks_captured: 0,
                max_tech_tier: 1,
            })
            .collect();
        let uplinks = map
            .uplinks
            .iter()
            .map(|&pos| UplinkState {
                body: 0,
                pos,
                owner: None,
                control: Fixed::ZERO,
            })
            .collect();
        let bodies = vec![PlanetBody {
            id: 0,
            name: "Arena",
            kind: BodyKind::Habitable,
            map: map.clone(),
            destroyed: false,
            system_pos: (0, 0),
        }];
        World {
            tick: 0,
            map,
            bodies,
            system_mode: false,
            roster,
            entities: Vec::new(),
            wrecks: Vec::new(),
            nukes: Vec::new(),
            drop_pods: Vec::new(),
            transits: Vec::new(),
            planet_smash: None,
            annihilaser: None,
            players,
            uplinks,
            domination_ticks: [0, 0],
            rng: Pcg32::new(cfg.seed),
            outcome: None,
            win_reason: None,
            events: Vec::new(),
            command_errors: (0..cfg.players).map(|_| Vec::new()).collect(),
            shots: Vec::new(),
            repair_beams: Vec::new(),
            reclaim_beams: Vec::new(),
            teleporter_flashes: Vec::new(),
            next_id: 1,
            under_attack_cd: [0, 0],
            turns: [30, 60, 90].map(|deg| {
                let (s, c) = Fixed::from_ratio(deg * 355, 180 * 113).sin_cos();
                (c, s)
            }),
        }
    }

    /// Create a 4-body mirror-symmetric **Interplanetary Warfare** solar system:
    /// - Body 0 (`Ares Prime`, Habitable): Cyan homeworld
    /// - Body 1 (`Helios Prime`, Habitable): Amber homeworld (exact mirror)
    /// - Body 2 (`Forge Moon`, MetalMoon): contested rich central moon with Uplinks, Impulse & Solaris sites
    /// - Body 3 (`Titan Gas Giant`, GasGiant): orbit-only high-yield Jig mining theater
    pub fn new_system(cfg: &MatchConfig, roster: Roster) -> World {
        let m0 = Map::generate(cfg.seed, cfg.players as usize);
        let m1 = Map::generate(cfg.seed, cfg.players as usize);
        let m2 = Map::generate(cfg.seed.wrapping_add(101), cfg.players as usize);
        let m3 = Map::generate(cfg.seed.wrapping_add(202), cfg.players as usize);
        let mut w = World::new(cfg, roster);
        w.system_mode = true;
        w.bodies = vec![
            PlanetBody {
                id: 0,
                name: "Ares Prime",
                kind: BodyKind::Habitable,
                map: m0,
                destroyed: false,
                system_pos: (-1800, 0),
            },
            PlanetBody {
                id: 1,
                name: "Helios Prime",
                kind: BodyKind::Habitable,
                map: m1,
                destroyed: false,
                system_pos: (1800, 0),
            },
            PlanetBody {
                id: 2,
                name: "Forge Moon",
                kind: BodyKind::MetalMoon,
                map: m2.clone(),
                destroyed: false,
                system_pos: (0, -1100),
            },
            PlanetBody {
                id: 3,
                name: "Titan Gas Giant",
                kind: BodyKind::GasGiant,
                map: m3,
                destroyed: false,
                system_pos: (0, 1100),
            },
        ];
        // Uplinks sit on Body 0 (1), Body 1 (1), and Body 2 Forge Moon (3) = 5 total!
        w.uplinks = vec![
            UplinkState {
                body: 2,
                pos: V3::ints(0, 0, 0),
                owner: None,
                control: Fixed::ZERO,
            },
            UplinkState {
                body: 2,
                pos: V3::ints(0, -240, 0),
                owner: None,
                control: Fixed::ZERO,
            },
            UplinkState {
                body: 2,
                pos: V3::ints(0, 240, 0),
                owner: None,
                control: Fixed::ZERO,
            },
            UplinkState {
                body: 0,
                pos: V3::ints(0, 0, 0),
                owner: None,
                control: Fixed::ZERO,
            },
            UplinkState {
                body: 1,
                pos: V3::ints(0, 0, 0),
                owner: None,
                control: Fixed::ZERO,
            },
        ];
        w
    }

    /// Spawn commanders + established starter bases + orbital launchpads on
    /// separate homeworlds (`Body 0` for Seat 0, `Body 1` for Seat 1) in System mode!
    pub fn spawn_system_bases(&mut self, commander_id: &str) -> Result<(), String> {
        let cmd_def = self
            .roster
            .index(commander_id)
            .ok_or_else(|| format!("unknown commander {commander_id}"))?;
        let starts = [self.bodies[0].map.starts[0], self.bodies[1].map.starts[1]];
        for pi in 0..self.players.len().min(2) {
            let pid = self.players[pi].id;
            let body = pi as u8;
            let base = starts[pi];
            let cid = self.spawn_on_body(pid, cmd_def, body, base, false);
            self.players[pi].commander = Some(cid);
            // Starter economy + factories + orbital launch infrastructure!
            if let Some(mex) = self.roster.index("land/metal_extractor") {
                for &s in self.bodies[pi].map.metal_spots.clone().iter() {
                    if s.pos.dist2(base) <= Fixed::from_int(60 * 60) {
                        self.spawn_on_body(pid, mex, body, s.pos, false);
                    }
                }
            }
            let structures: &[(&str, i32, i32)] = &[
                ("land/energy_plant", -52, -62),
                ("land/energy_plant", -18, -74),
                ("land/energy_plant", 18, -74),
                ("land/energy_plant", 52, -62),
                ("land/bot_factory", -42, 68),
                ("land/vehicle_factory", 42, 68),
                ("air/air_factory", 80, 0),
                ("orbital/orbital_launcher", -85, 0),
                ("orbital/ion_defense", 0, 96),
                ("land/laser_defense_single", -26, 94),
                ("land/laser_defense_single", 26, 94),
                ("land/air_defense", -76, -24),
            ];
            for &(def_id, e_off, n_off) in structures {
                let Some(di) = self.roster.index(def_id) else {
                    continue;
                };
                let p0 = map::offset(self.bodies[0].map.starts[0], Fixed::from_int(e_off), Fixed::from_int(n_off));
                let pos = if pi == 0 { p0 } else { map::mirror(p0) };
                self.spawn_on_body(pid, di, body, pos, false);
            }
            // Linked interplanetary Teleporter pair: Homeworld <-> Forge Moon (Body 2) beachhead!
            if let Some(tele_def) = self.roster.index("land/teleporter") {
                let p0 = map::offset(self.bodies[0].map.starts[0], Fixed::from_int(-72), Fixed::from_int(42));
                let home_pos = if pi == 0 { p0 } else { map::mirror(p0) };
                let moon_pos = if pi == 0 { V3::ints(420, 0, 0) } else { V3::ints(-420, 0, 0) };
                let t_home = self.spawn_on_body(pid, tele_def, body, home_pos, false);
                let t_moon = self.spawn_on_body(pid, tele_def, 2, moon_pos, false);
                if let Some(e) = self.entity_mut(t_home) {
                    e.linked_to = Some(t_moon);
                }
                if let Some(e) = self.entity_mut(t_moon) {
                    e.linked_to = Some(t_home);
                }
            }
            // Forward Forge Moon (Body 2) outpost so interplanetary ground + orbital clashes ignite immediately!
            let moon_base = if pi == 0 { V3::ints(420, 0, 0) } else { V3::ints(-420, 0, 0) };
            let moon_units: &[(&str, i32, i32)] = &[
                ("land/laser_defense_single", -35, 30),
                ("land/fabrication_bot", -20, -25),
                ("land/tank_light_laser", -45, -15),
                ("land/tank_light_laser", -45, 15),
                ("land/assault_bot", -55, -10),
                ("land/assault_bot", -55, 10),
                ("orbital/orbital_fighter", -30, 40),
            ];
            for &(def_id, dx, dy) in moon_units {
                let Some(di) = self.roster.index(def_id) else {
                    continue;
                };
                let off = if pi == 0 {
                    V3::ints(dx, dy, 0)
                } else {
                    V3::ints(-dx, -dy, 0)
                };
                self.spawn_on_body(pid, di, 2, moon_base + off, false);
            }
            // Starter mobile units + orbital expeditionary fleet on Homeworld!
            let units: &[(&str, i32, i32)] = &[
                ("land/fabrication_bot", -14, 0),
                ("land/fabrication_bot", 14, 0),
                ("land/tank_light_laser", -15, 92),
                ("land/tank_light_laser", 15, 92),
                ("land/assault_bot", -15, 102),
                ("land/assault_bot", 15, 102),
                ("orbital/orbital_fabrication_bot", -85, 18),
                ("orbital/orbital_lander", -85, -18),
                ("orbital/orbital_fighter", -65, 22),
                ("orbital/orbital_fighter", -65, -22),
            ];
            for &(def_id, e_off, n_off) in units {
                let Some(di) = self.roster.index(def_id) else {
                    continue;
                };
                let p0 = map::offset(self.bodies[0].map.starts[0], Fixed::from_int(e_off), Fixed::from_int(n_off));
                let pos = if pi == 0 { p0 } else { map::mirror(p0) };
                self.spawn_on_body(pid, di, body, pos, false);
            }
        }
        // Start with generous energy/metal so interplanetary expansion launches fast!
        for p in &mut self.players {
            p.metal = Fixed::from_int(2200);
            p.energy = Fixed::from_int(30000);
        }
        self.recompute_income();
        Ok(())
    }

    /// Spawn each player's commander at their start position without a starter base
    /// (used by isolated geometry unit tests that construct synthetic obstacle layouts).
    pub fn spawn_commanders_only(&mut self, commander_id: &str) -> Result<(), String> {
        let def = self
            .roster
            .index(commander_id)
            .ok_or_else(|| format!("unknown commander {commander_id}"))?;
        for i in 0..self.players.len() {
            let pid = self.players[i].id;
            let pos = self.map.starts[i.min(self.map.starts.len() - 1)];
            let id = self.spawn(pid, def, pos, false);
            self.players[i].commander = Some(id);
        }
        Ok(())
    }

    /// Spawn each player's commander and an identical, mirror-symmetric
    /// established starter base (4 extractors, 4 energy plants, bot/vehicle/air
    /// factories, perimeter laser & AA defenses, 2 fabbers, and a starter
    /// combined-arms garrison) so matches jump straight into strategic play.
    pub fn spawn_commanders(&mut self, commander_id: &str) -> Result<(), String> {
        self.spawn_commanders_only(commander_id)?;
        self.spawn_starter_bases();
        Ok(())
    }

    /// Populate each player's home 115u clear circle with a mirror-symmetric
    /// established C&C-style starter base whenever the full unit roster is loaded.
    fn spawn_starter_bases(&mut self) {
        if self.players.is_empty() || self.map.starts.is_empty() {
            return;
        }
        // Only activate when the full shipped roster is loaded (skip minimal mock rosters in unit tests).
        if self.roster.index("land/metal_extractor").is_none()
            || self.roster.index("land/bot_factory").is_none()
            || self.roster.index("land/energy_plant").is_none()
        {
            return;
        }
        let s0 = self.map.starts[0];
        let layout: &[(&str, i32, i32)] = &[
            // 4 home Metal Extractors (exact home metal spot offsets from Map::generate;
            // leaves a wide 60u central plaza & N/S/E/W boulevards around Commander at (0,0))
            ("land/metal_extractor", 36, 22),
            ("land/metal_extractor", -36, 22),
            ("land/metal_extractor", 34, -28),
            ("land/metal_extractor", -34, -28),
            // 4 Energy Plants in a clean rear power block (south of base)
            ("land/energy_plant", -52, -62),
            ("land/energy_plant", -18, -74),
            ("land/energy_plant", 18, -74),
            ("land/energy_plant", 52, -62),
            // 3 Production Factories (NW Bot, NE Vehicle with a 48u grand north highway
            // between them, and East Air tarmac)
            ("land/bot_factory", -42, 68),
            ("land/vehicle_factory", 42, 68),
            ("air/air_factory", 80, 0),
            // 4 Perimeter Defenses (2 Laser Turrets flanking the 44u north gate, 2 AA Towers)
            ("land/laser_defense_single", -26, 94),
            ("land/laser_defense_single", 26, 94),
            ("land/air_defense", -76, -24),
            ("land/air_defense", 0, -96),
            // 2 Fabrication Bots ready in the central plaza to expand & tech to T2 immediately
            ("land/fabrication_bot", -14, 0),
            ("land/fabrication_bot", 14, 0),
            // Starter combined-arms garrison staged on the grand north avenue
            ("land/tank_light_laser", -15, 92),
            ("land/tank_light_laser", -5, 92),
            ("land/tank_light_laser", 5, 92),
            ("land/tank_light_laser", 15, 92),
            ("land/assault_bot", -15, 102),
            ("land/assault_bot", -5, 102),
            ("land/assault_bot", 5, 102),
            ("land/assault_bot", 15, 102),
            ("air/fighter", 74, -18),
            ("air/fighter", 86, 18),
        ];
        let n_players = self.players.len();
        for &(def_name, east, north) in layout {
            let Some(di) = self.roster.index(def_name) else {
                continue;
            };
            let p0 = map::offset(s0, Fixed::from_int(east), Fixed::from_int(north));
            for pi in 0..n_players {
                let pid = self.players[pi].id;
                let pos = if pi == 0 { p0 } else { map::mirror(p0) };
                self.spawn(pid, di, pos, false);
            }
        }
        self.recompute_income();
    }

    /// Put a new entity of `def` at `pos` on Body 0 and return its id.
    pub fn spawn(&mut self, owner: PlayerId, def: usize, pos: V3, under_construction: bool) -> u32 {
        self.spawn_on_body(owner, def, 0, pos, under_construction)
    }

    /// Put a new entity of `def` at `pos` on planetary `body` and return its id.
    pub fn spawn_on_body(
        &mut self,
        owner: PlayerId,
        def: usize,
        body: u8,
        pos: V3,
        under_construction: bool,
    ) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let max_hp = self.roster.units[def].health;
        self.entities.push(Entity {
            id,
            owner,
            def,
            body,
            pos,
            hp: if under_construction {
                max_hp * Fixed::from_ratio(1, 10)
            } else {
                max_hp
            },
            max_hp,
            order: Order::Idle,
            target: None,
            queue: Vec::new(),
            repeat_queue: false,
            build_queue: Vec::new(),
            stance: Stance::Aggressive,
            anchor: Some(pos),
            retreat_hp_pct: 0,
            build_progress: Fixed::ZERO,
            under_construction,
            rally: None,
            age: 0,
            cooldown: Fixed::ZERO,
            path: Vec::new(),
            path_goal: None,
            ammo_stock: 0,
            ammo_progress: Fixed::ZERO,
            linked_to: None,
            teleport_cd: 0,
            cargo: Vec::new(),
            pod_magazine: Vec::new(),
        });
        id
    }

    pub fn entity(&self, id: u32) -> Option<&Entity> {
        self.entities.iter().find(|e| e.id == id)
    }

    fn entity_mut(&mut self, id: u32) -> Option<&mut Entity> {
        self.entities.iter_mut().find(|e| e.id == id)
    }

    fn def_of(&self, e: &Entity) -> &UnitDef {
        &self.roster.units[e.def]
    }

    /// Issue a move order. A group fans out into a square formation around the
    /// destination, spaced by its widest unit, laid out in the planet's local
    /// east/north frame (which mirrors exactly between the seats).
    pub fn order_move(&mut self, ids: &[u32], pos: V3, attack_move: bool) {
        let dest = map::surface(pos);
        let widest = ids
            .iter()
            .filter_map(|id| self.entity(*id))
            .map(|e| self.roster.units[e.def].radius)
            .fold(Fixed::from_int(2), |a, b| a.max(b));
        let spacing = widest * Fixed::from_int(2) + Fixed::from_int(2);
        let mut side = 1;
        while side * side < ids.len() {
            side += 1;
        }
        let half = Fixed::from_ratio(side as i32 - 1, 2);
        for (i, id) in ids.iter().enumerate() {
            let col = Fixed::from_int((i % side) as i32) - half;
            let row = half - Fixed::from_int((i / side) as i32);
            let target = if ids.len() == 1 {
                dest
            } else {
                map::offset(dest, col * spacing, row * spacing)
            };
            if let Some(e) = self.entity_mut(*id) {
                e.order = if attack_move {
                    Order::AttackMove(target)
                } else {
                    Order::MoveTo(target)
                };
                e.anchor = Some(target);
                e.target = None;
            }
        }
    }

    pub fn order_attack(&mut self, ids: &[u32], target: u32) {
        for id in ids {
            if let Some(e) = self.entity_mut(*id) {
                e.order = Order::Attack(target);
                e.target = Some(target);
            }
        }
    }

    /// Total metal and energy storage capacity for `owner` (base + completed storage structures).
    pub fn storage_caps(&self, owner: PlayerId) -> (Fixed, Fixed) {
        let mut m = Fixed::from_int(BASE_METAL_STORAGE);
        let mut e = Fixed::from_int(BASE_ENERGY_STORAGE);
        for ent in &self.entities {
            if ent.owner == owner && !ent.under_construction && ent.hp > Fixed::ZERO {
                let d = &self.roster.units[ent.def];
                m += d.metal_storage;
                e += d.energy_storage;
            }
        }
        (m, e)
    }

    /// Order `fabber` to repair a friendly unit/structure (or assist a friendly factory).
    pub fn order_repair(&mut self, fabber: u32, target: u32) -> Result<(), String> {
        let Some(f) = self.entity(fabber) else {
            return Err("no fabber".into());
        };
        let owner = f.owner;
        let fd = self.def_of(f);
        if fd.build_power <= Fixed::ZERO || fd.is_structure {
            return Err(format!("#{fabber} ({}) has no repair arm", fd.id));
        }
        let Some(t) = self.entity(target) else {
            return Err(format!("no unit/structure #{target}"));
        };
        if t.owner != owner || t.hp <= Fixed::ZERO {
            return Err(format!("#{target} is not your living unit/structure"));
        }
        if t.under_construction {
            return self.order_resume_opt(fabber, target, false);
        }
        if let Some(e) = self.entity_mut(fabber) {
            e.order = Order::Repair(target);
            e.target = None;
            e.path.clear();
            e.path_goal = None;
        }
        Ok(())
    }

    /// Order `fabber` to reclaim metal from wreckage pile `wreck_id`.
    pub fn order_reclaim(&mut self, fabber: u32, wreck_id: u32) -> Result<(), String> {
        let Some(f) = self.entity(fabber) else {
            return Err("no fabber".into());
        };
        let fd = self.def_of(f);
        if fd.build_power <= Fixed::ZERO || fd.is_structure {
            return Err(format!("#{fabber} ({}) has no reclaim arm", fd.id));
        }
        if !self.wrecks.iter().any(|w| w.id == wreck_id) {
            return Err(format!("no wreckage #{wreck_id}"));
        }
        if let Some(e) = self.entity_mut(fabber) {
            e.order = Order::Reclaim(wreck_id);
            e.target = None;
            e.path.clear();
            e.path_goal = None;
        }
        Ok(())
    }

    /// Order `ids` to guard/escort friendly `target` (combat units follow & defend;
    /// fabbers follow & repair mobile targets, or assist a friendly factory's build speed).
    pub fn order_guard(&mut self, owner: PlayerId, ids: &[u32], target: u32) -> Result<(), String> {
        let Some(t) = self.entity(target) else {
            return Err(format!("no friendly entity #{target}"));
        };
        if t.owner != owner || t.hp <= Fixed::ZERO {
            return Err(format!("#{target} is not yours"));
        }
        for &id in ids {
            if id == target {
                continue;
            }
            if let Some(e) = self.entity_mut(id)
                && e.owner == owner
            {
                e.order = Order::Guard(target);
                e.target = None;
                e.path.clear();
                e.path_goal = None;
            }
        }
        Ok(())
    }

    /// Order `ids` to patrol back and forth between their current position and `pos`.
    pub fn order_patrol(&mut self, ids: &[u32], pos: V3) {
        let dest = map::surface(pos);
        for &id in ids {
            if let Some(e) = self.entity_mut(id) {
                let start = e.pos;
                e.order = Order::Patrol(start, dest);
                e.anchor = Some(dest);
                e.target = None;
                e.path.clear();
                e.path_goal = None;
            }
        }
    }

    /// Launch a stockpiled strategic nuclear missile from `launcher` toward `dest`.
    pub fn order_launch_nuke(
        &mut self,
        owner: PlayerId,
        launcher: u32,
        dest: V3,
    ) -> Result<u32, String> {
        if self.in_grace() {
            return Err("cannot launch nukes during the 2-minute build phase".into());
        }
        let Some(li) = self.entities.iter().position(|e| e.id == launcher) else {
            return Err(format!("no launcher #{launcher}"));
        };
        if self.entities[li].owner != owner || self.entities[li].under_construction {
            return Err(format!("#{launcher} is not your completed launcher"));
        }
        if !self.roster.units[self.entities[li].def].is_nuke_launcher {
            return Err(format!("#{launcher} is not a nuclear missile launcher"));
        }
        if self.entities[li].ammo_stock == 0 {
            return Err(format!("#{launcher} has no nuclear missile stockpiled yet"));
        }
        self.entities[li].ammo_stock -= 1;
        let from = self.entities[li].pos;
        let to = map::surface(dest);
        let id = self.next_id;
        self.next_id += 1;
        self.nukes.push(NukeMissile {
            id,
            owner,
            from,
            to,
            pos: from,
            elapsed: 0,
            flight_ticks: 15 * TICKS_PER_SECOND,
            body: 0,
            target_body: 0,
        });
        self.events.push(Event::NukeLaunched { owner, target: to });
        Ok(id)
    }

    /// Link two completed friendly teleporters so ground units warp between them.
    pub fn order_link_teleporter(&mut self, owner: PlayerId, a: u32, b: u32) -> Result<(), String> {
        if a == b {
            return Err("cannot link a teleporter to itself".into());
        }
        let ok = |id: u32| {
            self.entity(id).is_some_and(|e| {
                e.owner == owner && !e.under_construction && self.roster.units[e.def].is_teleporter
            })
        };
        if !ok(a) || !ok(b) {
            return Err("both entities must be your completed teleporters".into());
        }
        if let Some(ea) = self.entity_mut(a) {
            ea.linked_to = Some(b);
        }
        if let Some(eb) = self.entity_mut(b) {
            eb.linked_to = Some(a);
        }
        Ok(())
    }

    /// Order a transport (`air/transport` or `orbital/orbital_lander`) to pick up
    /// friendly mobile `unit` and airlift it to `dest`.
    pub fn order_airlift(
        &mut self,
        owner: PlayerId,
        transport: u32,
        unit: u32,
        dest: V3,
    ) -> Result<(), String> {
        let Some(t) = self.entity(transport) else {
            return Err(format!("no transport #{transport}"));
        };
        if t.owner != owner || t.under_construction || !self.roster.units[t.def].is_transport {
            return Err(format!("#{transport} is not your transport"));
        }
        let to = map::surface(dest);
        if !t.cargo.is_empty() {
            if let Some(e) = self.entity_mut(transport) {
                e.order = Order::AirliftDrop(to);
                e.target = None;
            }
            return Ok(());
        }
        let Some(u) = self.entity(unit) else {
            return Err(format!("no unit #{unit} to airlift"));
        };
        let ud = &self.roster.units[u.def];
        if u.owner != owner || u.under_construction || ud.is_structure || ud.is_air || ud.is_orbital {
            return Err(format!("#{unit} cannot be airlifted"));
        }
        if let Some(e) = self.entity_mut(transport) {
            e.order = Order::AirliftLoad(unit, to);
            e.target = None;
        }
        Ok(())
    }

    /// Fire all light combat units loaded inside `land/unit_cannon` as ballistic drop pods.
    pub fn order_launch_pods(
        &mut self,
        owner: PlayerId,
        cannon: u32,
        dest: V3,
    ) -> Result<u32, String> {
        if self.in_grace() {
            return Err("cannot launch unit-cannon pods during the 2-minute build phase".into());
        }
        let Some(ci) = self.entities.iter().position(|e| e.id == cannon) else {
            return Err(format!("no unit cannon #{cannon}"));
        };
        if self.entities[ci].owner != owner || self.entities[ci].under_construction {
            return Err(format!("#{cannon} is not your completed unit cannon"));
        }
        if !self.roster.units[self.entities[ci].def].is_unit_cannon {
            return Err(format!("#{cannon} is not a unit cannon"));
        }
        if self.entities[ci].pod_magazine.is_empty() {
            return Err(format!("#{cannon} has no units loaded in its pod magazine"));
        }
        let units = std::mem::take(&mut self.entities[ci].pod_magazine);
        let count = units.len() as u32;
        let from = self.entities[ci].pos;
        let to = map::surface(dest);
        let id = self.next_id;
        self.next_id += 1;
        self.drop_pods.push(DropPodVolley {
            id,
            owner,
            from,
            to,
            pos: from,
            elapsed: 0,
            flight_ticks: 6 * TICKS_PER_SECOND,
            units,
            body: 0,
            target_body: 0,
        });
        self.events.push(Event::PodsLaunched {
            owner,
            target: to,
            count,
        });
        Ok(id)
    }

    /// Transfer interplanetary units (orbital fighters, orbital lasers, orbital fabbers,
    /// drop shuttles, recon satellites, heavy fighters) from their current planet to `target_body`.
    pub fn order_transfer(
        &mut self,
        owner: PlayerId,
        ids: &[u32],
        target_body: u8,
    ) -> Result<u32, String> {
        if (target_body as usize) >= self.bodies.len() || self.bodies[target_body as usize].destroyed
        {
            return Err(format!("body #{target_body} does not exist or is destroyed"));
        }
        let mut launched = 0u32;
        for &id in ids {
            let Some(idx) = self.entities.iter().position(|e| e.id == id) else {
                continue;
            };
            let e = &self.entities[idx];
            if e.owner != owner || e.under_construction || e.body == target_body {
                continue;
            }
            let d = &self.roster.units[e.def];
            if !d.is_interplanetary {
                continue;
            }
            let from_body = e.body;
            let mut ship = self.entities.remove(idx);
            ship.order = Order::Idle;
            ship.target = None;
            ship.path.clear();
            ship.path_goal = None;
            let tid = self.next_id;
            self.next_id += 1;
            self.transits.push(TransitFlight {
                id: tid,
                entity: ship,
                from_body,
                to_body: target_body,
                elapsed: 0,
                flight_ticks: 10 * TICKS_PER_SECOND,
            });
            launched += 1;
        }
        if launched == 0 {
            Err("no eligible interplanetary units to transfer".into())
        } else {
            Ok(launched)
        }
    }

    /// Ignite completed Impulse Thrusters (`orbital/delta_v_engine`, 3+ needed) on `source_body`
    /// to hurl that moon onto a collision course with `target_body`!
    pub fn order_launch_planet(
        &mut self,
        owner: PlayerId,
        source_body: u8,
        target_body: u8,
    ) -> Result<(), String> {
        if self.in_grace() {
            return Err("cannot smash planets during the build phase".into());
        }
        if self.planet_smash.is_some() {
            return Err("a planet smash is already in progress".into());
        }
        let sb = source_body as usize;
        let tb = target_body as usize;
        if sb >= self.bodies.len() || tb >= self.bodies.len() || sb == tb {
            return Err("invalid source/target body".into());
        }
        if self.bodies[sb].kind != BodyKind::MetalMoon || self.bodies[sb].destroyed || self.bodies[tb].destroyed {
            return Err("only an intact moon can be propelled into an intact target planet".into());
        }
        let engines = self
            .entities
            .iter()
            .filter(|e| {
                e.owner == owner
                    && e.body == source_body
                    && !e.under_construction
                    && e.hp > Fixed::ZERO
                    && self.roster.units[e.def].is_planet_engine
            })
            .count();
        if engines < 3 {
            return Err(format!("need 3 completed Impulse Thrusters on body #{source_body} (have {engines})"));
        }
        self.planet_smash = Some(PlanetSmash {
            owner,
            source_body,
            target_body,
            elapsed: 0,
            flight_ticks: 25 * TICKS_PER_SECOND,
        });
        self.events.push(Event::PlanetSmashLaunched {
            owner,
            source_body,
            target_body,
        });
        Ok(())
    }

    /// Fire the Solaris Beam superweapon (`land/control_module`, 3+ needed on a MetalMoon)
    /// to obliterate `target_body`!
    pub fn order_fire_annihilaser(
        &mut self,
        owner: PlayerId,
        source_body: u8,
        target_body: u8,
    ) -> Result<(), String> {
        if self.in_grace() {
            return Err("cannot fire Solaris Beam during the build phase".into());
        }
        if self.annihilaser.is_some() {
            return Err("Solaris Beam is already charging/firing".into());
        }
        let sb = source_body as usize;
        let tb = target_body as usize;
        if sb >= self.bodies.len() || tb >= self.bodies.len() || sb == tb || self.bodies[tb].destroyed {
            return Err("invalid target body".into());
        }
        let nodes = self
            .entities
            .iter()
            .filter(|e| {
                e.owner == owner
                    && e.body == source_body
                    && !e.under_construction
                    && e.hp > Fixed::ZERO
                    && self.roster.units[e.def].is_catalyst
            })
            .count();
        if nodes < 3 {
            return Err(format!("need 3 completed Solaris Beam Nodes on body #{source_body} (have {nodes})"));
        }
        self.annihilaser = Some(AnnihilaserStrike {
            owner,
            source_body,
            target_body,
            elapsed: 0,
            charge_ticks: 10 * TICKS_PER_SECOND,
        });
        self.events.push(Event::AnnihilaserFired {
            owner,
            source_body,
            target_body,
        });
        Ok(())
    }

    /// Whether a structure floats in orbital space (built by Orbital Fabber) vs on land/water.
    fn floats_in_orbit(d: &UnitDef) -> bool {
        d.is_orbital && d.types.iter().any(|t| t == "UNITTYPE_FabOrbBuild")
    }

    /// Whether a `def` structure's body at `pos` sits on terrain its spec
    /// allows: open ground, afloat, orbital space, or (for most structures) either land or water.
    pub fn site_fits_terrain(&self, def: usize, pos: V3) -> bool {
        let d = &self.roster.units[def];
        if Self::floats_in_orbit(d) {
            return true;
        }
        let on = |m: Medium| self.map.clear_for(pos, d.footprint, m);
        match d.site {
            Site::Land => on(Medium::Land),
            Site::LandOrWater => on(Medium::Land) || on(Medium::Water),
            Site::Water => on(Medium::Water),
        }
    }

    /// Whether a `def` structure fits at `pos`: its body sits on terrain its
    /// spec allows, and neither its placement area nor any other structure's
    /// (in the same orbital/ground layer) reaches the other's body.
    pub fn site_clear(&self, def: usize, pos: V3) -> bool {
        let new = &self.roster.units[def];
        let new_orb = Self::floats_in_orbit(new);
        self.site_fits_terrain(def, pos)
            && self.entities.iter().all(|e| {
                let d = &self.roster.units[e.def];
                if !d.is_structure || Self::floats_in_orbit(d) != new_orb {
                    return true;
                }
                let min = (new.placement + d.footprint).max(new.footprint + d.placement);
                e.pos.dist2(pos) >= min * min
            })
    }

    /// Whether `builder`'s arm reaches `target`: same planet and bodies within arm reach.
    pub fn in_build_range(&self, builder: &Entity, target: &Entity) -> bool {
        if builder.body != target.body {
            return false;
        }
        let b = self.def_of(builder);
        let reach = b.radius + b.build_range + self.def_of(target).footprint;
        builder.pos.dist2(target.pos) <= reach * reach
    }

    /// Place a structure foundation and have `fabber` construct it. If the
    /// fabber is already building something, this appends to its build queue
    /// instead of abandoning the in-progress structure (unless `replace` is
    /// true). Where the owner's own unfinished `def` already stands at `pos`,
    /// the fabber resumes/queues that foundation instead.
    pub fn order_build(&mut self, fabber: u32, def: usize, pos: V3) -> Result<u32, String> {
        self.order_build_opt(fabber, def, pos, false)
    }

    /// Like [`order_build`], with explicit control over whether to replace the
    /// fabber's current build & queue (`replace = true`) or append to its queue
    /// (`replace = false`).
    pub fn order_build_opt(
        &mut self,
        fabber: u32,
        def: usize,
        pos: V3,
        replace: bool,
    ) -> Result<u32, String> {
        let unit = &self.roster.units[def];
        if !unit.is_structure {
            return Err(format!("{} is not a structure", unit.id));
        }
        let pos = map::surface(pos);
        let (owner, builder_body) = self
            .entity(fabber)
            .map(|e| (e.owner, e.body))
            .ok_or("no fabber")?;
        if !self.grace_step_ok(owner, pos, pos) {
            return Err("cannot build in enemy hemisphere during the 2-minute build phase".into());
        }
        // Metal extractors must sit on a metal spot; they snap onto it.
        let extractor =
            unit.id.ends_with("metal_extractor") || unit.id.ends_with("metal_extractor_adv");
        let spot = if extractor {
            let Some(spot) = self.map.spot_near(pos, Fixed::from_int(16)) else {
                return Err("metal extractor must be placed on a metal spot".into());
            };
            Some(spot)
        } else {
            None
        };
        let pos = spot.map_or(pos, |i| self.map.metal_spots[i].pos);
        if let Some(id) = self.foundation_at_on_body(owner, builder_body, def, pos) {
            return self.order_resume_opt(fabber, id, replace).map(|()| id);
        }
        self.check_builder(fabber, def)?;
        self.prune_fabber_queue(fabber);
        if !replace {
            let qlen = self
                .entity(fabber)
                .map(|e| e.build_queue.len())
                .unwrap_or(0);
            if qlen >= MAX_BUILD_QUEUE {
                return Err(format!(
                    "fabber #{fabber} build queue is full ({MAX_BUILD_QUEUE} structures)"
                ));
            }
        }
        if spot.is_some_and(|i| self.taken_metal_spots().contains(&i)) {
            return Err("that metal spot already has an extractor".into());
        }
        if !self.site_fits_terrain(def, pos) {
            return Err(match self.roster.units[def].site {
                Site::Land => "must be built on open ground, clear of rock and water",
                Site::LandOrWater => {
                    "must be built clear of rock, wholly on ground or wholly afloat"
                }
                Site::Water => "must be built afloat, clear of rock and the shore",
            }
            .into());
        }
        if !self.site_clear(def, pos) {
            return Err("overlaps another structure".into());
        }
        let id = self.spawn_on_body(owner, def, builder_body, pos, true);
        if let Some(e) = self.entity_mut(fabber) {
            if replace {
                e.build_queue.clear();
                e.order = Order::Build(id);
            } else if matches!(e.order, Order::Build(_)) {
                e.build_queue.push(id);
            } else {
                e.order = Order::Build(id);
            }
        }
        Ok(id)
    }

    /// `owner`'s unfinished `def` standing at `pos` (within its body), which a
    /// build order there resumes.
    pub fn foundation_at(&self, owner: PlayerId, def: usize, pos: V3) -> Option<u32> {
        self.foundation_at_on_body(owner, 0, def, pos)
    }

    pub fn foundation_at_on_body(
        &self,
        owner: PlayerId,
        body: u8,
        def: usize,
        pos: V3,
    ) -> Option<u32> {
        let r = self.roster.units[def].footprint;
        self.entities
            .iter()
            .find(|e| {
                e.owner == owner
                    && e.body == body
                    && e.under_construction
                    && e.def == def
                    && e.pos.dist2(pos) <= r * r
            })
            .map(|e| e.id)
    }

    /// Have `fabber` resume/assist an unfinished foundation of its owner's.
    /// Any fabber or Commander on the same body and compatible layer can assist
    /// an already-placed foundation (including T2 factories started by another fabber).
    pub fn order_resume(&mut self, fabber: u32, target: u32) -> Result<(), String> {
        self.order_resume_opt(fabber, target, false)
    }

    pub fn order_resume_opt(
        &mut self,
        fabber: u32,
        target: u32,
        replace: bool,
    ) -> Result<(), String> {
        let (owner, fbody) = self
            .entity(fabber)
            .map(|e| (e.owner, e.body))
            .ok_or("no fabber")?;
        let t = self
            .entity(target)
            .ok_or_else(|| format!("no structure #{target}"))?;
        if t.owner != owner || !self.def_of(t).is_structure {
            return Err(format!("#{target} is not your structure"));
        }
        if !t.under_construction {
            return Err(format!("#{target} is already finished"));
        }
        if fbody != t.body {
            return Err(format!(
                "fabber #{fabber} is on body #{fbody} but #{target} is on body #{}",
                t.body
            ));
        }
        let def = t.def;
        self.check_assister(fabber, def)?;
        self.prune_fabber_queue(fabber);
        if let Some(e) = self.entity_mut(fabber) {
            if replace {
                e.build_queue.clear();
                e.order = Order::Build(target);
            } else if matches!(e.order, Order::Build(cur) if cur == target)
                || e.build_queue.contains(&target)
            {
                // Already assigned or queued for this foundation.
            } else if matches!(e.order, Order::Build(_)) {
                if e.build_queue.len() >= MAX_BUILD_QUEUE {
                    return Err(format!(
                        "fabber #{fabber} build queue is full ({MAX_BUILD_QUEUE} structures)"
                    ));
                }
                e.build_queue.push(target);
            } else {
                e.order = Order::Build(target);
            }
        }
        Ok(())
    }

    /// Cancel an unfinished foundation of `owner`'s, refunding 50% of spent
    /// metal and clearing any fabber orders pointing at it.
    pub fn order_cancel(&mut self, owner: PlayerId, target: u32) -> Result<(), String> {
        let Some(pos) = self.entities.iter().position(|e| e.id == target) else {
            return Err(format!("no structure #{target}"));
        };
        let e = &self.entities[pos];
        if e.owner != owner || !self.roster.units[e.def].is_structure {
            return Err(format!("#{target} is not your structure"));
        }
        if !e.under_construction {
            return Err(format!("#{target} is already finished"));
        }
        let refund = e.build_progress.div(Fixed::from_int(2));
        self.entities.remove(pos);
        if let Some(p) = self.players.get_mut(owner.0 as usize) {
            p.metal += refund;
        }
        for i in 0..self.entities.len() {
            self.entities[i].build_queue.retain(|&id| id != target);
            if matches!(self.entities[i].order, Order::Build(id) if id == target) {
                self.advance_fabber_queue(i);
            }
        }
        Ok(())
    }

    /// Clear a finished factory's production queue and disable repeat mode.
    pub fn order_clear_factory_queue(&mut self, owner: PlayerId, factory: u32) -> Result<(), String> {
        let Some(e) = self.entities.iter_mut().find(|e| e.id == factory) else {
            return Err("no such factory".into());
        };
        if e.owner != owner {
            return Err(format!("#{factory} belongs to the enemy"));
        }
        if !self.roster.units[e.def].is_factory {
            return Err(format!("#{factory} is not a factory"));
        }
        e.queue.clear();
        e.repeat_queue = false;
        e.build_progress = Fixed::ZERO;
        Ok(())
    }

    /// Remove completed, cancelled, or destroyed foundation IDs from `fabber`'s
    /// build queue so finished/dead entries never consume queue slots.
    pub fn prune_fabber_queue(&mut self, fabber: u32) {
        let Some(idx) = self.entities.iter().position(|e| e.id == fabber) else {
            return;
        };
        if self.entities[idx].build_queue.is_empty() {
            return;
        }
        let live: Vec<u32> = self.entities[idx]
            .build_queue
            .iter()
            .copied()
            .filter(|&tid| {
                self.entities
                    .iter()
                    .any(|e| e.id == tid && e.under_construction && e.hp > Fixed::ZERO)
            })
            .collect();
        self.entities[idx].build_queue = live;
    }

    /// Toggle whether a factory repeats its production queue indefinitely.
    pub fn order_repeat(&mut self, factory: u32, enabled: bool) -> Result<(), String> {
        let fdef = self
            .entity(factory)
            .map(|e| self.roster.units[e.def].is_factory);
        match fdef {
            Some(true) => {
                if let Some(e) = self.entity_mut(factory) {
                    e.repeat_queue = enabled;
                }
                Ok(())
            }
            Some(false) => Err(format!("#{factory} is not a factory")),
            None => Err("no such factory".into()),
        }
    }

    /// Set combat stance and optional auto-retreat HP threshold on units.
    pub fn order_stance(&mut self, ids: &[u32], stance: Stance, retreat_hp_pct: Option<u8>) {
        for &id in ids {
            if let Some(e) = self.entity_mut(id) {
                e.stance = stance;
                if stance == Stance::Defensive {
                    e.anchor = Some(e.pos);
                }
                if let Some(pct) = retreat_hp_pct {
                    e.retreat_hp_pct = pct.min(80);
                }
            }
        }
    }

    /// Stop units and clear any queued fabber builds.
    pub fn order_stop(&mut self, owner: PlayerId, ids: &[u32]) {
        for &id in ids {
            if let Some(e) = self.entities.iter_mut().find(|e| e.id == id && e.owner == owner) {
                e.order = Order::Idle;
                e.target = None;
                e.build_queue.clear();
                e.path.clear();
                e.path_goal = None;
            }
        }
    }

    /// Pop the next still-unfinished foundation from fabber `idx`'s build queue.
    fn advance_fabber_queue(&mut self, idx: usize) {
        loop {
            if self.entities[idx].build_queue.is_empty() {
                self.entities[idx].order = Order::Idle;
                return;
            }
            let next = self.entities[idx].build_queue.remove(0);
            if self
                .entities
                .iter()
                .any(|e| e.id == next && e.under_construction && e.hp > Fixed::ZERO)
            {
                self.entities[idx].order = Order::Build(next);
                self.entities[idx].path.clear();
                self.entities[idx].path_goal = None;
                return;
            }
        }
    }

    /// Whether `fabber` is a fabber whose build list holds `def` (required to START a new foundation).
    fn check_builder(&self, fabber: u32, def: usize) -> Result<(), String> {
        let f = self.entity(fabber).ok_or("no fabber")?;
        let fd = self.def_of(f);
        let unit = &self.roster.units[def];
        if !fd.is_fabber && !fd.is_commander && !fd.is_combat_fabber {
            return Err(format!("#{fabber} ({}) is not a fabber", fd.id));
        }
        if !fd.buildable.matches(&unit.types) {
            return Err(format!("{} cannot build {}", fd.id, unit.id));
        }
        Ok(())
    }

    /// Whether `fabber` can ASSIST/RESUME an already-placed foundation of `def`.
    /// Any mobile fabber, combat fabber, or Commander on the compatible layer
    /// (surface vs orbital-only) can weld & finish any friendly blueprint.
    fn check_assister(&self, fabber: u32, def: usize) -> Result<(), String> {
        let f = self.entity(fabber).ok_or("no fabber")?;
        let fd = self.def_of(f);
        let unit = &self.roster.units[def];
        if !fd.is_fabber && !fd.is_commander && !fd.is_combat_fabber {
            return Err(format!("#{fabber} ({}) is not a fabber", fd.id));
        }
        let orbital_only = unit.is_orbital && !unit.types.iter().any(|t| t == "UNITTYPE_Land");
        if orbital_only && !fd.is_orbital {
            return Err(format!("{} cannot assist orbital structure {}", fd.id, unit.id));
        }
        if fd.is_orbital && !unit.is_orbital {
            return Err(format!("{} cannot assist surface structure {}", fd.id, unit.id));
        }
        Ok(())
    }

    pub fn order_produce(&mut self, factory: u32, def: usize, count: u32) -> Result<(), String> {
        self.order_produce_opt(factory, def, count, false)
    }

    pub fn order_produce_opt(
        &mut self,
        factory: u32,
        def: usize,
        count: u32,
        replace: bool,
    ) -> Result<(), String> {
        let unit = &self.roster.units[def];
        let fdef = self
            .entity(factory)
            .map(|e| self.roster.units[e.def].clone());
        let Some(fdef) = fdef else {
            return Err("no such factory".into());
        };
        if !fdef.is_factory {
            return Err(format!("{} is not a factory", fdef.id));
        }
        if !fdef.buildable.matches(&unit.types) {
            return Err(format!("{} cannot build {}", fdef.id, unit.id));
        }
        if let Some(e) = self.entity_mut(factory) {
            if replace {
                e.queue.clear();
            }
            for _ in 0..count {
                e.queue.push(QueueItem {
                    def,
                    progress: Fixed::ZERO,
                });
            }
        }
        Ok(())
    }

    pub fn set_rally(&mut self, factory: u32, pos: V3) {
        if let Some(e) = self.entity_mut(factory) {
            e.rally = Some(map::surface(pos));
        }
    }

    fn recompute_income(&mut self) {
        for p in self.players.iter_mut() {
            p.metal_income = Fixed::ZERO;
            p.energy_income = Fixed::ZERO;
            p.energy_demand = Fixed::ZERO;
        }
        for e in &self.entities {
            if e.under_construction {
                continue;
            }
            let d = &self.roster.units[e.def];
            let p = &mut self.players[e.owner.0 as usize];
            let mut metal = d.metal_rate;
            if d.id.ends_with("metal_extractor") || d.id.ends_with("metal_extractor_adv") {
                let depleted = self
                    .map
                    .spot_near(e.pos, Fixed::ONE)
                    .map(|s| self.map.metal_spots[s].remaining <= Fixed::ZERO)
                    .unwrap_or(true);
                if depleted {
                    metal = Fixed::ZERO;
                }
            }
            p.metal_income += metal;
            p.energy_income += d.energy_rate;
            p.energy_demand += d.energy_use;
        }
        // Owned Uplinks provide strategic economic bonuses (+6 metal/s, +300 energy/s each).
        for u in &self.uplinks {
            if let Some(owner) = u.owner
                && let Some(p) = self.players.get_mut(owner.0 as usize)
            {
                p.metal_income += Fixed::from_int(UPLINK_METAL_RATE);
                p.energy_income += Fixed::from_int(UPLINK_ENERGY_RATE);
            }
        }
    }

    /// True during the 5-minute opening build/economy grace period.
    pub fn in_grace(&self) -> bool {
        self.tick < GRACE_TICKS
    }

    /// Remaining ticks of the opening build/economy grace period (0 once live).
    pub fn grace_remaining_ticks(&self) -> u32 {
        GRACE_TICKS.saturating_sub(self.tick)
    }

    /// During grace, units cannot cross the equator/meridian (`x = 0`) into the
    /// opponent's hemisphere; units already past may only step back toward home.
    /// Exact half-turn mirror symmetry: `mirror(x, y, z) = (-x, -y, z)`.
    pub fn grace_step_ok(&self, owner: PlayerId, from: V3, to: V3) -> bool {
        if !self.in_grace() || self.system_mode {
            return true;
        }
        if owner.0 % 2 == 0 {
            to.x >= Fixed::ZERO || to.x > from.x
        } else {
            to.x <= Fixed::ZERO || to.x < from.x
        }
    }

    fn drain_metal_spots(&mut self) {
        for s in self.map.metal_spots.iter_mut() {
            s.remaining = (s.remaining - Fixed::from_int(2)).max(Fixed::ZERO);
        }
    }

    /// The layer `e` occupies: aircraft and orbital units their own; ships on
    /// the surface and submarines below it; amphibious units on a lake bed
    /// when in water; structures afloat on the surface; the rest on land.
    pub fn layer_of(&self, e: &Entity) -> u8 {
        let d = self.def_of(e);
        let wet = || self.map.terrain(e.pos) == Terrain::Water;
        if d.is_orbital {
            layer::ORBITAL
        } else if d.is_air {
            layer::AIR
        } else if d.medium == Medium::Water {
            if d.underwater {
                layer::UNDERWATER
            } else {
                layer::SURFACE
            }
        } else if wet() {
            if d.is_structure {
                layer::SURFACE
            } else {
                layer::SEAFLOOR
            }
        } else {
            layer::LAND
        }
    }

    /// Can `weapon_owner` shoot `target`? Same body and one of its weapons reaches `target`'s layer.
    fn can_target(&self, weapon_owner: &Entity, target: &Entity) -> bool {
        if weapon_owner.body != target.body {
            return false;
        }
        let l = self.layer_of(target);
        self.def_of(weapon_owner)
            .weapons
            .iter()
            .any(|x| x.layers & l != 0)
    }

    fn best_weapon(&self, e: &Entity, target: &Entity) -> Option<usize> {
        if e.body != target.body {
            return None;
        }
        let d = self.def_of(e);
        let t = self.def_of(target);
        let mut best: Option<usize> = None;
        let mut best_score = Fixed::ZERO;
        let l = self.layer_of(target);
        let air_involved = d.is_air || d.is_orbital || t.is_air || t.is_orbital;
        let mut cliff_clear: Option<bool> = None;
        for (i, w) in d.weapons.iter().enumerate() {
            if w.layers & l == 0 {
                continue;
            }
            let d2 = target.pos.dist2(e.pos);
            if d2 > w.range * w.range {
                continue;
            }
            // artillery cannot hit things closer than its minimum range
            if d2 < w.min_range * w.min_range {
                continue;
            }
            // Rules v13: direct-fire ground/naval weapons cannot shoot through mountains;
            // artillery, missiles (`indirect`), and air/orbital units fire cleanly over peaks.
            if !w.indirect && !air_involved {
                let clear = *cliff_clear
                    .get_or_insert_with(|| self.map.line_clear_of_cliffs(e.pos, target.pos));
                if !clear {
                    continue;
                }
            }
            let dmg = w.damage_vs(&t.armor_type);
            if dmg <= Fixed::ZERO {
                continue;
            }
            let score = dmg * w.shots_per_second;
            if score > best_score {
                best_score = score;
                best = Some(i);
            }
        }
        best
    }

    fn acquire_target(&self, e: &Entity) -> Option<u32> {
        let d = self.def_of(e);
        let reach = d
            .weapons
            .iter()
            .map(|w| w.range)
            .fold(Fixed::ZERO, |a, b| a.max(b));
        if reach <= Fixed::ZERO {
            return None;
        }
        // Lower priority tier index wins (from the primary weapon's
        // `target_priorities` expressions); distance breaks ties.
        let mut best: Option<(u32, usize, Fixed)> = None;
        for other in &self.entities {
            if other.owner == e.owner || other.hp <= Fixed::ZERO {
                continue;
            }
            if !self.can_target(e, other) {
                continue;
            }
            let d2 = other.pos.dist2(e.pos);
            if d2 > reach * reach {
                continue;
            }
            if self.best_weapon(e, other).is_none() {
                continue;
            }
            let ot = &self.roster.units[other.def].types;
            let mut prio = usize::MAX;
            for w in &d.weapons {
                if w.layers & self.layer_of(other) == 0 || d2 > w.range * w.range {
                    continue;
                }
                if let Some(p) = w.target_priorities.iter().position(|ex| ex.matches(ot)) {
                    prio = prio.min(p);
                }
            }
            match best {
                Some((_, bp, bd)) if (bp, bd) <= (prio, d2) => {}
                _ => best = Some((other.id, prio, d2)),
            }
        }
        best.map(|(id, _, _)| id)
    }

    /// A route from `from` to `to` for a land unit of type `d` owned by
    /// `owner`: no waypoints when it can walk straight there, otherwise the
    /// straightened grid route (which, with `within` above zero, may stop that
    /// close to `to`), or None when the grid has no route.
    ///
    /// Seat 1 plans in seat 0's frame and mirrors the answer back, so the two
    /// seats' routes are exact mirror images even where equal-cost routes tie.
    pub fn plan_route(
        &self,
        owner: PlayerId,
        from: V3,
        to: V3,
        d: &UnitDef,
        within: Fixed,
    ) -> Option<Vec<V3>> {
        let flip = owner.0 % 2 == 1;
        let frame = |p: V3| if flip { map::mirror(p) } else { p };
        let (a, b) = (frame(from), frame(to));
        let (r, medium) = (d.radius, d.medium);
        // every structure, finished or not, is a disc to walk round
        let avoid: Vec<(V3, Fixed)> = self
            .entities
            .iter()
            .filter(|e| self.roster.units[e.def].is_structure)
            .map(|e| (frame(e.pos), self.roster.units[e.def].footprint + r))
            .collect();
        if nav::line_clear(&self.map, a, b, r, medium, &avoid) {
            return Some(Vec::new());
        }
        let route = self.map.nav.find(a, b, r, medium, within, &avoid)?;
        Some(
            nav::straighten(&self.map, a, &route, r, medium, &avoid)
                .into_iter()
                .map(frame)
                .collect(),
        )
    }

    /// Where unit `i` heading for `goal` should step next: its route's next
    /// waypoint, re-planning when the goal has moved, or the goal itself.
    /// With `within` above zero (a builder) the route may end short of the
    /// goal, and its last waypoint is walked to rather than the goal; with no
    /// route at all a builder gets None (it cannot reach its site), anyone
    /// else walks straight and leaves the rest to local steering.
    fn next_waypoint(&mut self, i: usize, goal: V3, within: Fixed) -> Option<V3> {
        let d = &self.roster.units[self.entities[i].def];
        if d.medium == Medium::Free {
            return Some(goal);
        }
        // a chased target may drift this far before the route is re-planned
        let drift = Fixed::from_int(24);
        let e = &self.entities[i];
        let stale = e.path_goal.is_none_or(|g| g.dist2(goal) > drift * drift);
        if stale {
            let path = self.plan_route(e.owner, e.pos, goal, d, within);
            if path.is_none() && within > Fixed::ZERO {
                return None;
            }
            let e = &mut self.entities[i];
            e.path = path.unwrap_or_default();
            e.path_goal = Some(goal);
        }
        // a waypoint counts as passed within one nav cell
        let reach = Fixed::from_int(8);
        let e = &mut self.entities[i];
        while e.path.len() > 1 && e.path[0].dist2(e.pos) <= reach * reach {
            e.path.remove(0);
        }
        Some(match e.path.first() {
            Some(&w) if e.path.len() > 1 || within > Fixed::ZERO => w,
            _ => goal,
        })
    }

    /// Whether a land unit may step from `from` to `to`: its body stays clear
    /// of whatever its medium may not enter, though a unit already
    /// touching them may still step onto walkable ground, and it does not
    /// push into a structure (or, with `units`, another ground unit).
    fn may_step(
        &self,
        from: V3,
        to: V3,
        d: &UnitDef,
        me: u32,
        units: bool,
        solids: &Solids,
    ) -> bool {
        let (r, medium) = (d.radius, d.medium);
        let ground = self.map.clear_for(to, r, medium)
            || (!self.map.clear_for(from, r, medium) && self.map.walkable(to, medium));
        ground && !solids.blocks(from, to, r, me, units)
    }

    /// Step along the surface toward `target`. Land units blocked by rock,
    /// water, a structure or another unit try turning 30, 60 and 90 degrees,
    /// left before right. A unit hemmed in only by other units waits; the
    /// result is false only when rock and buildings leave it no way on.
    fn move_towards(
        &mut self,
        idx: usize,
        target: V3,
        speed_per_tick: Fixed,
        solids: &Solids,
    ) -> bool {
        let (p, me, owner) = (
            self.entities[idx].pos,
            self.entities[idx].id,
            self.entities[idx].owner,
        );
        let d = &self.roster.units[self.entities[idx].def];
        let ok = |w: &World, next: V3, units: bool| {
            w.grace_step_ok(owner, p, next)
                && (d.medium == Medium::Free || w.may_step(p, next, d, me, units, solids))
        };
        let mut steps = Vec::with_capacity(8);
        if p.dist2(target) <= speed_per_tick * speed_per_tick {
            steps.push(target);
        }
        let dir = map::heading(p, target);
        let direct = map::surface(p + dir * speed_per_tick);
        steps.push(direct);
        let up = map::up();
        let side = up.cross(dir);
        for (c, s) in self.turns {
            for s in [s, -s] {
                steps.push(map::surface(p + (dir * c + side * s) * speed_per_tick));
            }
        }
        // Rock or a structure across the way: the route was planned before
        // that structure stood (or is too coarse), so plan again. Every unit
        // re-plans on the same ticks, which keeps the seats mirrored.
        if self.tick.is_multiple_of(REPLAN_TICKS) && !ok(self, direct, false) {
            self.entities[idx].path_goal = None;
        }
        if let Some(&next) = steps.iter().find(|&&n| ok(self, n, true)) {
            self.entities[idx].pos = next;
            return true;
        }
        steps.iter().any(|&n| ok(self, n, false))
    }

    /// Where a new `def` unit can leave a factory at `factory` whose walls
    /// are `gap` from its centre: on terrain it can stand in, clear of other
    /// bodies. Each side is tried in turn (`ahead` first, then left, right and
    /// behind), in rows across that side (centre, then left before right),
    /// stepping further out row by row. A naval factory's ships so find the
    /// water whichever way it faces.
    fn free_spot(&self, factory: V3, gap: Fixed, ahead: V3, def: usize) -> V3 {
        let d = &self.roster.units[def];
        let step = d.radius * Fixed::from_int(2) + Fixed::ONE;
        let up = map::up();
        let left = up.cross(ahead);
        let fits = |p: V3| {
            self.map.clear_for(p, d.radius, d.medium)
                && self.entities.iter().all(|e| {
                    let o = &self.roster.units[e.def];
                    let min = d.footprint + o.footprint;
                    (o.medium == Medium::Free) != (d.medium == Medium::Free)
                        || e.pos.dist2(p) >= min * min
                })
        };
        for dir in [ahead, left, -left, -ahead] {
            let side = up.cross(dir);
            let at = factory + dir * gap;
            for row in 0..6 {
                for k in [0, 1, -1, 2, -2, 3, -3] {
                    let p = map::surface(
                        at + dir * (step * Fixed::from_int(row))
                            + side * (step * Fixed::from_int(k)),
                    );
                    if fits(p) {
                        return p;
                    }
                }
            }
        }
        map::surface(factory + ahead * gap)
    }

    /// Push overlapping ground units apart, and out of structures. Pushes are
    /// worked out from one snapshot and applied together, so the result does
    /// not depend on which unit is processed first.
    fn separate(&mut self) {
        let solid = |w: &World, e: &Entity| w.roster.units[e.def].medium != Medium::Free;
        let reach = |w: &World, e: &Entity| w.roster.units[e.def].footprint;
        let cell = self
            .entities
            .iter()
            .filter(|e| solid(self, e))
            .map(|e| reach(self, e))
            .fold(Fixed::from_int(4), |a, b| a.max(b))
            * Fixed::from_int(2);
        let key = |p: V3| {
            let k = |c: Fixed| c.div(cell).floor();
            (k(p.x), k(p.y), k(p.z))
        };
        let mut grid: Vec<((i64, i64, i64), usize)> = self
            .entities
            .iter()
            .enumerate()
            .filter(|(_, e)| solid(self, e))
            .map(|(i, e)| (key(e.pos), i))
            .collect();
        grid.sort();
        let mut pushes: Vec<(usize, V3)> = Vec::new();
        for (i, e) in self.entities.iter().enumerate() {
            let d = &self.roster.units[e.def];
            if !solid(self, e) || d.is_structure || d.speed <= Fixed::ZERO || e.under_construction {
                continue;
            }
            let (kx, ky, kz) = key(e.pos);
            let ri = reach(self, e);
            let mut push = V3::ZERO;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let k = (kx + dx, ky + dy, kz + dz);
                        let start = grid.partition_point(|(gk, _)| *gk < k);
                        for &(gk, j) in &grid[start..] {
                            if gk != k {
                                break;
                            }
                            if j == i {
                                continue;
                            }
                            let o = &self.entities[j];
                            let min = ri + reach(self, o);
                            let d2 = e.pos.dist2(o.pos);
                            if d2 >= min * min {
                                continue;
                            }
                            let overlap = min - d2.sqrt();
                            let od = &self.roster.units[o.def];
                            // a structure does not give way; another unit takes half
                            let share = if od.is_structure || od.speed <= Fixed::ZERO {
                                overlap
                            } else {
                                overlap.div(Fixed::from_int(2))
                            };
                            let mut away = e.pos - o.pos;
                            if away.len2() <= Fixed::ZERO {
                                // stacked exactly: the older unit steps east
                                let east = map::frame(e.pos).0;
                                away = if e.id < o.id { east } else { -east };
                            }
                            push += away.with_len(share);
                        }
                    }
                }
            }
            if push != V3::ZERO {
                // never shove further than a unit moves in a tick
                let cap = d.speed.div(Fixed::from_int(TICKS_PER_SECOND as i32));
                if push.len2() > cap * cap {
                    push = push.with_len(cap);
                }
                pushes.push((i, push));
            }
        }
        for (i, push) in pushes {
            let p = self.entities[i].pos;
            let d = &self.roster.units[self.entities[i].def];
            let (r, medium) = (d.radius, d.medium);
            let owner = self.entities[i].owner;
            let next = map::surface(p + push);
            if self.grace_step_ok(owner, p, next)
                && (self.map.clear_for(next, r, medium)
                    || (!self.map.clear_for(p, r, medium) && self.map.walkable(next, medium)))
            {
                self.entities[i].pos = next;
            }
        }
    }

    /// Advance one tick.
    pub fn step(&mut self) {
        if self.outcome.is_some() {
            return;
        }
        for cd in &mut self.under_attack_cd {
            *cd = cd.saturating_sub(1);
        }
        self.recompute_income();
        self.drain_metal_spots();

        // ---- economy ------------------------------------------------------
        let tps = Fixed::from_int(TICKS_PER_SECOND as i32);
        let n_players = self.players.len();
        let caps: Vec<(Fixed, Fixed)> = (0..n_players)
            .map(|pi| self.storage_caps(PlayerId(pi as u8)))
            .collect();
        for (pi, p) in self.players.iter_mut().enumerate() {
            p.peak_metal_income = p.peak_metal_income.max(p.metal_income);
            p.metal_demand = Fixed::ZERO;
            p.metal = (p.metal + p.metal_income.div(tps)).min(caps[pi].0);
            p.energy += p.energy_income.div(tps);
            p.energy -= p.energy_demand.div(tps);
            p.energy = p.energy.max(Fixed::ZERO).min(caps[pi].1);
        }

        // Count mobile units per player so factories pause cleanly at UNIT_CAP
        // (eliminating 300-unit T1 ant swarms and rewarding T2 heavy combined arms).
        let mut unit_counts = vec![0usize; n_players];
        for e in &self.entities {
            if !self.roster.units[e.def].is_structure {
                unit_counts[e.owner.0 as usize] += 1;
            }
        }

        // Collect factory-assisting fabbers (Guard or Repair on a completed friendly
        // factory that is currently producing and below UNIT_CAP).
        let mut assist_bp = vec![Fixed::ZERO; self.entities.len()];
        let mut assist_be = vec![Fixed::ZERO; self.entities.len()];
        let mut assist_beams: Vec<(u32, u32)> = Vec::new();
        for i in 0..self.entities.len() {
            let e = &self.entities[i];
            if e.under_construction || e.hp <= Fixed::ZERO {
                continue;
            }
            let d = &self.roster.units[e.def];
            if d.build_power <= Fixed::ZERO || d.is_structure {
                continue;
            }
            let tid = match e.order {
                Order::Guard(id) | Order::Repair(id) => id,
                _ => continue,
            };
            if let Some(fi) = self.entities.iter().position(|x| x.id == tid) {
                let fac = &self.entities[fi];
                let fd = &self.roster.units[fac.def];
                let pi = fac.owner.0 as usize;
                if fac.owner == e.owner
                    && !fac.under_construction
                    && fd.is_factory
                    && !fac.queue.is_empty()
                    && fac.hp >= fac.max_hp
                    && unit_counts[pi] < UNIT_CAP
                    && self.in_build_range(e, fac)
                {
                    assist_bp[fi] += d.build_power;
                    assist_be[fi] += d.build_energy;
                    assist_beams.push((e.id, fac.id));
                }
            }
        }

        // Compute total active metal & energy demand across all working
        // factories (including assisting fabbers) and in-range builders so
        // energy is genuinely binding and under-powered economies throttle smoothly.
        let mut active_m = vec![Fixed::ZERO; n_players];
        let mut active_e = vec![Fixed::ZERO; n_players];
        for i in 0..self.entities.len() {
            let e = &self.entities[i];
            if e.under_construction {
                continue;
            }
            let pi = e.owner.0 as usize;
            let d = &self.roster.units[e.def];
            if !e.queue.is_empty() && d.build_power > Fixed::ZERO && unit_counts[pi] < UNIT_CAP {
                active_m[pi] += (d.build_power + assist_bp[i]).div(tps);
                active_e[pi] += (d.build_energy + assist_be[i]).div(tps);
            }
            if let Order::Build(target_id) = e.order
                && d.build_power > Fixed::ZERO
                && let Some(t) = self.entities.iter().find(|x| x.id == target_id)
                && t.under_construction
                && self.in_build_range(e, t)
            {
                active_m[pi] += d.build_power.div(tps);
                active_e[pi] += d.build_energy.div(tps);
            }
        }
        let mut eff = vec![Fixed::ONE; n_players];
        for pi in 0..n_players {
            self.players[pi].metal_demand = active_m[pi] * tps;
            self.players[pi].energy_demand += active_e[pi] * tps;
            let mut e_scale = Fixed::ONE;
            if active_m[pi] > Fixed::ZERO && self.players[pi].metal < active_m[pi] {
                e_scale = e_scale.min(self.players[pi].metal.div(active_m[pi]));
            }
            if active_e[pi] > Fixed::ZERO && self.players[pi].energy < active_e[pi] {
                e_scale = e_scale.min(self.players[pi].energy.div(active_e[pi]));
            }
            e_scale = e_scale.max(Fixed::ZERO).min(Fixed::ONE);
            eff[pi] = e_scale;
            if e_scale < Fixed::ONE {
                self.events.push(Event::InsufficientResources {
                    owner: PlayerId(pi as u8),
                });
            }
        }

        // ---- production ---------------------------------------------------
        // Carry each factory's own rally point so multiple factories keep
        // independent rallies.
        let mut spawned: Vec<(PlayerId, usize, u8, V3, Fixed, Option<V3>)> = Vec::new();
        for i in 0..self.entities.len() {
            if self.entities[i].under_construction || self.entities[i].queue.is_empty() {
                continue;
            }
            let owner = self.entities[i].owner;
            let pi = owner.0 as usize;
            if unit_counts[pi] >= UNIT_CAP {
                continue;
            }
            let def_idx = self.entities[i].def;
            let build_power = self.roster.units[def_idx].build_power + assist_bp[i];
            let build_energy = self.roster.units[def_idx].build_energy + assist_be[i];
            if build_power <= Fixed::ZERO {
                continue;
            }
            let item_def = self.entities[i].queue[0].def;
            let cost = self.roster.units[item_def].cost;
            let scale = eff[pi];
            if scale <= Fixed::ZERO {
                continue;
            }
            let rate = build_power.div(tps) * scale;
            let e_rate = build_energy.div(tps) * scale;
            let p = &mut self.players[pi];
            p.metal = (p.metal - rate).max(Fixed::ZERO);
            p.energy = (p.energy - e_rate).max(Fixed::ZERO);
            let e = &mut self.entities[i];
            e.queue[0].progress += rate;
            if e.queue[0].progress >= cost {
                let done = e.queue.remove(0);
                if e.repeat_queue {
                    e.queue.push(QueueItem {
                        def: done.def,
                        progress: Fixed::ZERO,
                    });
                }
                if self.roster.units[def_idx].is_unit_cannon {
                    if e.pod_magazine.len() < 12 {
                        e.pod_magazine.push(item_def);
                    }
                    let ps = &mut self.players[pi];
                    ps.units_built += 1;
                    ps.max_tech_tier = ps.max_tech_tier.max(self.roster.units[item_def].tier);
                    self.events.push(Event::UnitComplete {
                        owner,
                        def: item_def,
                    });
                } else {
                    let pos = e.pos;
                    let body = e.body;
                    let rally = e.rally;
                    let gap = self.roster.units[def_idx].footprint;
                    spawned.push((owner, item_def, body, pos, gap, rally));
                    unit_counts[pi] += 1;
                    let ps = &mut self.players[pi];
                    ps.units_built += 1;
                    ps.max_tech_tier = ps.max_tech_tier.max(self.roster.units[item_def].tier);
                    self.events.push(Event::UnitComplete {
                        owner,
                        def: item_def,
                    });
                }
            }
        }
        // Auto-stockpile strategic missiles on completed nuke launchers, nuclear subs,
        // and anti-nuke launchers (up to 4 nukes / 6 interceptors).
        for i in 0..self.entities.len() {
            if self.entities[i].under_construction || self.entities[i].hp <= Fixed::ZERO {
                continue;
            }
            let def_idx = self.entities[i].def;
            let d = &self.roster.units[def_idx];
            let (max_stock, missile_cost, bp) = if d.is_nuke_launcher {
                (4u8, Fixed::from_int(1800), d.build_power.max(Fixed::from_int(30)))
            } else if d.is_anti_nuke {
                (6u8, Fixed::from_int(450), d.build_power.max(Fixed::from_int(45)))
            } else {
                continue;
            };
            if self.entities[i].ammo_stock >= max_stock {
                continue;
            }
            let pi = self.entities[i].owner.0 as usize;
            let rate = bp.div(tps);
            let e_rate = rate * Fixed::from_int(25);
            if self.players[pi].metal >= rate && self.players[pi].energy >= e_rate {
                self.players[pi].metal -= rate;
                self.players[pi].energy -= e_rate;
                self.entities[i].ammo_progress += rate;
                if self.entities[i].ammo_progress >= missile_cost {
                    self.entities[i].ammo_progress -= missile_cost;
                    self.entities[i].ammo_stock += 1;
                }
            }
        }
        for (owner, def, body, pos, factory, rally) in spawned {
            // roll out of the factory toward the enemy, clear of its walls
            let enemy = self.map.starts[(1 - owner.0 as usize % 2).min(self.map.starts.len() - 1)];
            let gap = factory + Fixed::from_int(2) + self.roster.units[def].radius;
            let ahead = map::heading(pos, enemy);
            let out = if self.roster.units[def].is_orbital {
                pos
            } else {
                self.free_spot(pos, gap, ahead, def)
            };
            let id = self.spawn_on_body(owner, def, body, out, false);
            if let Some(r) = rally {
                if let Some(e) = self.entity_mut(id) {
                    e.order = Order::AttackMove(r);
                }
            }
        }

        // ---- construction -------------------------------------------------
        let mut completed: Vec<usize> = Vec::new();
        let mut advance_builders: Vec<usize> = Vec::new();
        for i in 0..self.entities.len() {
            if self.entities[i].under_construction {
                continue;
            }
            let Order::Build(target_id) = self.entities[i].order else {
                continue;
            };
            let Some(ti) = self.entities.iter().position(|e| e.id == target_id) else {
                advance_builders.push(i);
                continue;
            };
            if !self.entities[ti].under_construction {
                advance_builders.push(i);
                continue;
            }
            // still on its way (movement walks it there)
            if !self.in_build_range(&self.entities[i], &self.entities[ti]) {
                continue;
            }
            let owner = self.entities[i].owner;
            let pi = owner.0 as usize;
            let fab_def = self.entities[i].def;
            let build_power = self.roster.units[fab_def].build_power;
            let energy_need = self.roster.units[fab_def].build_energy;
            let target_def = self.entities[ti].def;
            let cost = self.roster.units[target_def].cost;
            let scale = eff[pi];
            if scale <= Fixed::ZERO {
                continue;
            }
            let rate = build_power.div(tps) * scale;
            let e_rate = energy_need.div(tps) * scale;
            let p = &mut self.players[pi];
            p.metal = (p.metal - rate).max(Fixed::ZERO);
            p.energy = (p.energy - e_rate).max(Fixed::ZERO);
            let prog = (self.entities[ti].build_progress + rate).min(cost);
            self.entities[ti].build_progress = prog;
            let frac = prog.div(cost);
            let hp = self.roster.units[target_def].health;
            self.entities[ti].hp =
                hp * (Fixed::from_ratio(1, 10) + frac * Fixed::from_ratio(9, 10));
            if prog >= cost && !completed.contains(&ti) {
                completed.push(ti);
            }
        }
        for i in advance_builders {
            self.advance_fabber_queue(i);
        }
        for ti in completed {
            self.entities[ti].under_construction = false;
            self.entities[ti].hp = self.entities[ti].max_hp;
            let done_id = self.entities[ti].id;
            let owner = self.entities[ti].owner;
            let def = self.entities[ti].def;
            let ps = &mut self.players[owner.0 as usize];
            ps.max_tech_tier = ps.max_tech_tier.max(self.roster.units[def].tier);
            if self.roster.units[def].is_factory && ps.first_factory_tick.is_none() {
                ps.first_factory_tick = Some(self.tick);
            }
            self.events.push(Event::StructureComplete { owner, def });
            // Auto-link newly completed teleporters to an unlinked friendly partner.
            if self.roster.units[def].is_teleporter {
                if let Some(partner_id) = self
                    .entities
                    .iter()
                    .find(|e| {
                        e.id != done_id
                            && e.owner == owner
                            && !e.under_construction
                            && e.linked_to.is_none()
                            && self.roster.units[e.def].is_teleporter
                    })
                    .map(|e| e.id)
                {
                    self.entities[ti].linked_to = Some(partner_id);
                    if let Some(p) = self.entity_mut(partner_id) {
                        p.linked_to = Some(done_id);
                    }
                }
            }
            for bi in 0..self.entities.len() {
                self.entities[bi].build_queue.retain(|&id| id != done_id);
                if matches!(self.entities[bi].order, Order::Build(id) if id == done_id) {
                    self.advance_fabber_queue(bi);
                }
            }
        }

        // ---- field repair & wreckage reclaim ------------------------------
        // Fabbers, Commanders, and Suture/Aegis Medic combat fabbers repair damaged
        // friendly units/structures (energy-only, free of metal) and reclaim
        // metal from nearby wreckage piles.
        self.repair_beams = assist_beams;
        self.reclaim_beams.clear();
        let mut repair_ops: Vec<(usize, usize, Fixed, Fixed)> = Vec::new();
        let mut reclaim_ops: Vec<(usize, u32, Fixed)> = Vec::new();
        let mut clear_order: Vec<usize> = Vec::new();
        for i in 0..self.entities.len() {
            let e = &self.entities[i];
            if e.under_construction || e.hp <= Fixed::ZERO {
                continue;
            }
            let d = &self.roster.units[e.def];
            if d.build_power <= Fixed::ZERO || d.is_structure {
                continue;
            }
            if matches!(e.order, Order::Build(_)) {
                continue;
            }
            if self.repair_beams.iter().any(|(fid, _)| *fid == e.id) {
                continue;
            }
            match e.order {
                Order::Repair(tid) => {
                    if let Some(ti) = self.entities.iter().position(|x| x.id == tid) {
                        let t = &self.entities[ti];
                        if t.owner != e.owner || t.hp <= Fixed::ZERO {
                            clear_order.push(i);
                        } else if !t.under_construction && t.hp < t.max_hp {
                            if self.in_build_range(e, t) {
                                repair_ops.push((i, ti, d.build_power, d.build_energy));
                            }
                        } else if !self.roster.units[t.def].is_factory {
                            clear_order.push(i);
                        }
                    } else {
                        clear_order.push(i);
                    }
                }
                Order::Reclaim(wid) => {
                    if let Some(w) = self.wrecks.iter().find(|w| w.id == wid) {
                        let reach = d.radius + d.build_range + w.radius;
                        if e.pos.dist2(w.pos) <= reach * reach {
                            reclaim_ops.push((i, wid, d.build_power));
                        }
                    } else {
                        clear_order.push(i);
                    }
                }
                Order::Guard(tid) => {
                    if let Some(ti) = self.entities.iter().position(|x| x.id == tid) {
                        let t = &self.entities[ti];
                        if t.owner == e.owner && !t.under_construction && t.hp < t.max_hp && self.in_build_range(e, t) {
                            repair_ops.push((i, ti, d.build_power, d.build_energy));
                            continue;
                        }
                    }
                    // Also auto-repair any nearby wounded ally while escorting.
                    let mut best: Option<(Fixed, Fixed, u32, usize)> = None;
                    for (ti, t) in self.entities.iter().enumerate() {
                        if t.id == e.id || t.owner != e.owner || t.under_construction || t.hp <= Fixed::ZERO || t.hp >= t.max_hp {
                            continue;
                        }
                        if self.in_build_range(e, t) {
                            let ratio = t.hp.div(t.max_hp.max(Fixed::ONE));
                            let d2 = e.pos.dist2(t.pos);
                            let key = (ratio, d2, t.id, ti);
                            if best.is_none_or(|b| (key.0, key.1, key.2) < (b.0, b.1, b.2)) {
                                best = Some(key);
                            }
                        }
                    }
                    if let Some((_, _, _, ti)) = best {
                        repair_ops.push((i, ti, d.build_power, d.build_energy));
                    }
                }
                Order::Idle | Order::Patrol(..) | Order::MoveTo(..) | Order::AttackMove(..) | Order::Attack(..) => {
                    let allow_auto = matches!(e.order, Order::Idle | Order::Patrol(..)) || d.is_combat_fabber;
                    if !allow_auto {
                        continue;
                    }
                    // 1. Priority: repair lowest-HP-ratio friendly unit/structure in arm reach.
                    let mut best_rep: Option<(Fixed, Fixed, u32, usize)> = None;
                    for (ti, t) in self.entities.iter().enumerate() {
                        if t.id == e.id || t.owner != e.owner || t.under_construction || t.hp <= Fixed::ZERO || t.hp >= t.max_hp {
                            continue;
                        }
                        if self.in_build_range(e, t) {
                            let ratio = t.hp.div(t.max_hp.max(Fixed::ONE));
                            let d2 = e.pos.dist2(t.pos);
                            let key = (ratio, d2, t.id, ti);
                            if best_rep.is_none_or(|b| (key.0, key.1, key.2) < (b.0, b.1, b.2)) {
                                best_rep = Some(key);
                            }
                        }
                    }
                    if let Some((_, _, _, ti)) = best_rep {
                        repair_ops.push((i, ti, d.build_power, d.build_energy));
                        continue;
                    }
                    // 2. Otherwise reclaim nearest metal wreck in arm reach (if below metal cap).
                    let pi = e.owner.0 as usize;
                    if self.players[pi].metal < caps[pi].0 {
                        let mut best_w: Option<(Fixed, u32)> = None;
                        for w in &self.wrecks {
                            if w.metal <= Fixed::ZERO {
                                continue;
                            }
                            let reach = d.radius + d.build_range + w.radius;
                            let d2 = e.pos.dist2(w.pos);
                            if d2 <= reach * reach && best_w.is_none_or(|b| (d2, w.id) < b) {
                                best_w = Some((d2, w.id));
                            }
                        }
                        if let Some((_, wid)) = best_w {
                            reclaim_ops.push((i, wid, d.build_power));
                        }
                    }
                }
                Order::Build(_) | Order::AirliftLoad(..) | Order::AirliftDrop(_) => {}
            }
        }
        for i in clear_order {
            self.entities[i].order = Order::Idle;
        }
        for (fi, ti, bp, be) in repair_ops {
            let owner = self.entities[fi].owner;
            let pi = owner.0 as usize;
            let e_need = be.div(tps);
            let scale = if e_need > Fixed::ZERO && self.players[pi].energy < e_need {
                self.players[pi].energy.div(e_need).max(Fixed::ZERO).min(Fixed::ONE)
            } else {
                Fixed::ONE
            };
            if scale <= Fixed::ZERO {
                continue;
            }
            self.players[pi].energy = (self.players[pi].energy - e_need * scale).max(Fixed::ZERO);
            let tdef = self.entities[ti].def;
            let cost = self.roster.units[tdef].cost.max(Fixed::from_int(50));
            let max_hp = self.entities[ti].max_hp;
            // Energy-only repair rate proportional to build_power / unit_cost (1.5x boost for combat medics).
            let mult = if self.roster.units[self.entities[fi].def].is_combat_fabber {
                Fixed::from_ratio(3, 2)
            } else {
                Fixed::ONE
            };
            let heal = max_hp * bp.div(cost).div(tps) * mult * scale;
            self.entities[ti].hp = (self.entities[ti].hp + heal).min(max_hp);
            self.repair_beams.push((self.entities[fi].id, self.entities[ti].id));
        }
        for (fi, wid, bp) in reclaim_ops {
            let owner = self.entities[fi].owner;
            let pi = owner.0 as usize;
            if let Some(w) = self.wrecks.iter_mut().find(|w| w.id == wid) {
                let take = bp.div(tps).min(w.metal);
                if take > Fixed::ZERO {
                    w.metal -= take;
                    self.players[pi].metal = (self.players[pi].metal + take).min(caps[pi].0);
                    self.reclaim_beams.push((self.entities[fi].id, w.pos));
                }
            }
        }
        self.wrecks.retain(|w| w.metal > Fixed::ZERO);

        // ---- auto-retreat (tactical threshold) ----------------------------
        for i in 0..self.entities.len() {
            let e = &self.entities[i];
            if e.under_construction || e.retreat_hp_pct == 0 || e.max_hp <= Fixed::ZERO {
                continue;
            }
            let d = &self.roster.units[e.def];
            if d.is_structure || d.speed <= Fixed::ZERO {
                continue;
            }
            let thresh = e.max_hp * Fixed::from_ratio(e.retreat_hp_pct as i32, 100);
            if e.hp < thresh && !matches!(e.order, Order::MoveTo(_)) {
                let home = self.map.starts[e.owner.0 as usize % self.map.starts.len()];
                self.entities[i].order = Order::MoveTo(home);
                self.entities[i].target = None;
            }
        }

        // ---- movement -----------------------------------------------------
        // Chase targets are read before anyone moves, so it does not matter
        // which side's units are processed first.
        let goals: Vec<Option<V3>> = self
            .entities
            .iter()
            .map(|e| match e.order {
                Order::MoveTo(t) | Order::AttackMove(t) | Order::Patrol(_, t) | Order::AirliftDrop(t) => Some(t),
                Order::AirliftLoad(uid, _) => self.entity(uid).map(|t| t.pos),
                Order::Attack(id) if e.stance != Stance::Hold => {
                    self.entity(id).and_then(|t| {
                        if e.stance == Stance::Defensive {
                            let anchor = e.anchor.unwrap_or(e.pos);
                            let leash2 = Fixed::from_int(DEFENSIVE_LEASH * DEFENSIVE_LEASH);
                            (t.pos.dist2(anchor) <= leash2).then_some(t.pos)
                        } else {
                            Some(t.pos)
                        }
                    })
                }
                // a builder walks until its arm reaches the foundation
                Order::Build(id) | Order::Repair(id) => self
                    .entity(id)
                    .filter(|t| !self.in_build_range(e, t))
                    .map(|t| t.pos),
                Order::Reclaim(wid) => self.wrecks.iter().find(|w| w.id == wid).and_then(|w| {
                    let d = &self.roster.units[e.def];
                    let reach = d.radius + d.build_range + w.radius;
                    (e.pos.dist2(w.pos) > reach * reach).then_some(w.pos)
                }),
                Order::Guard(id) => self.entity(id).and_then(|t| {
                    let td = &self.roster.units[t.def];
                    let ed = &self.roster.units[e.def];
                    if td.is_factory && ed.build_power > Fixed::ZERO {
                        (!self.in_build_range(e, t)).then_some(t.pos)
                    } else {
                        let follow = Fixed::from_int(22);
                        (e.pos.dist2(t.pos) > follow * follow).then_some(t.pos)
                    }
                }),
                _ => None,
            })
            .collect();
        let solids = Solids::new(self);
        for (i, goal) in goals.into_iter().enumerate() {
            if self.entities[i].under_construction {
                continue;
            }
            let def = self.entities[i].def;
            let speed = self.roster.units[def].speed;
            if speed <= Fixed::ZERO {
                continue;
            }
            // Clear Guard/Repair if the protected entity died.
            if let Order::Guard(tid) | Order::Repair(tid) = self.entities[i].order
                && self.entity(tid).is_none()
            {
                self.entities[i].order = Order::Idle;
                self.entities[i].path_goal = None;
                continue;
            }
            if let Order::Reclaim(wid) = self.entities[i].order
                && !self.wrecks.iter().any(|w| w.id == wid)
            {
                self.entities[i].order = Order::Idle;
                self.entities[i].path_goal = None;
                continue;
            }
            let Some(t) = goal else {
                self.entities[i].path_goal = None;
                continue;
            };
            let per_tick = speed.div(tps);
            let pos_before = self.entities[i].pos;
            // a builder's route only has to bring the site within arm's reach
            let within = match self.entities[i].order {
                Order::Build(id) | Order::Repair(id) => self.entity(id).map_or(Fixed::ZERO, |t| {
                    let d = &self.roster.units[def];
                    d.radius + d.build_range + self.def_of(t).footprint - Fixed::from_int(2)
                }),
                Order::Reclaim(wid) => self.wrecks.iter().find(|w| w.id == wid).map_or(Fixed::ZERO, |w| {
                    let d = &self.roster.units[def];
                    (d.radius + d.build_range + w.radius - Fixed::from_int(2)).max(Fixed::ZERO)
                }),
                _ => Fixed::ZERO,
            };
            // a builder with no way to its site, or walled off from it, gives
            // up that job and advances to the next queued build
            let Some(step_to) = self.next_waypoint(i, t, within) else {
                if matches!(self.entities[i].order, Order::Build(_)) {
                    self.advance_fabber_queue(i);
                } else if !matches!(self.entities[i].order, Order::Guard(_)) {
                    self.entities[i].order = Order::Idle;
                }
                continue;
            };
            let moved = self.move_towards(i, step_to, per_tick, &solids);
            if !moved && matches!(self.entities[i].order, Order::Build(_)) {
                self.advance_fabber_queue(i);
            }
            // Arrived; close enough that other units hold the spot (the step
            // brought it no nearer, so it would only circle there); or walled
            // in by rock and buildings with no way round.
            let near = self.roster.units[def].radius * Fixed::from_int(4) + per_tick;
            let d2 = self.entities[i].pos.dist2(t);
            let arrived =
                !moved || d2 <= per_tick * per_tick || (d2 <= near * near && d2 >= pos_before.dist2(t));
            if arrived {
                match self.entities[i].order {
                    Order::MoveTo(..) | Order::AttackMove(..) => {
                        self.entities[i].order = Order::Idle;
                    }
                    Order::Patrol(a, b) => {
                        self.entities[i].order = Order::Patrol(b, a);
                    }
                    _ => {}
                }
            }
        }
        self.separate();

        // ---- airlift load/unload ------------------------------------------
        let mut to_load: Vec<(u32, u32, V3)> = Vec::new();
        let mut to_drop: Vec<(u32, V3)> = Vec::new();
        for e in &self.entities {
            if e.under_construction || e.hp <= Fixed::ZERO {
                continue;
            }
            match e.order {
                Order::AirliftLoad(uid, dest) => {
                    if let Some(u) = self.entity(uid) {
                        let reach = Fixed::from_int(18);
                        if e.pos.dist2(u.pos) <= reach * reach {
                            to_load.push((e.id, uid, dest));
                        }
                    }
                }
                Order::AirliftDrop(dest) => {
                    let reach = Fixed::from_int(18);
                    if e.pos.dist2(dest) <= reach * reach {
                        to_drop.push((e.id, dest));
                    }
                }
                _ => {}
            }
        }
        for (tid, uid, dest) in to_load {
            if let Some(ui) = self.entities.iter().position(|e| e.id == uid) {
                let passenger = self.entities.remove(ui);
                if let Some(tr) = self.entity_mut(tid) {
                    tr.cargo.push(passenger);
                    tr.order = Order::AirliftDrop(dest);
                    tr.path.clear();
                    tr.path_goal = None;
                }
            }
        }
        for (tid, dest) in to_drop {
            let mut cargo = Vec::new();
            if let Some(tr) = self.entity_mut(tid) {
                cargo = std::mem::take(&mut tr.cargo);
                tr.order = Order::Idle;
                tr.path.clear();
                tr.path_goal = None;
            }
            for mut unit in cargo {
                let ahead = map::heading(dest, self.map.starts[1 - unit.owner.0 as usize % 2]);
                let spot = self.free_spot(dest, Fixed::from_int(4), ahead, unit.def);
                unit.pos = spot;
                unit.order = Order::Idle;
                unit.path.clear();
                unit.path_goal = None;
                self.entities.push(unit);
            }
        }

        // ---- teleporters --------------------------------------------------
        self.teleporter_flashes.clear();
        for e in &mut self.entities {
            e.teleport_cd = e.teleport_cd.saturating_sub(1);
        }
        let tele_links: Vec<(u32, PlayerId, u8, V3, u8, V3)> = self
            .entities
            .iter()
            .filter_map(|e| {
                if e.under_construction
                    || e.hp <= Fixed::ZERO
                    || !self.roster.units[e.def].is_teleporter
                {
                    return None;
                }
                let partner_id = e.linked_to?;
                let partner = self.entity(partner_id)?;
                if partner.under_construction || partner.hp <= Fixed::ZERO {
                    return None;
                }
                Some((e.id, e.owner, e.body, e.pos, partner.body, partner.pos))
            })
            .collect();
        if !tele_links.is_empty() {
            let tele_r2 = Fixed::from_int(26 * 26);
            let tele_cost = Fixed::from_int(500);
            let mut warps: Vec<(usize, V3, u8, V3)> = Vec::new();
            for (i, e) in self.entities.iter().enumerate() {
                if e.under_construction || e.hp <= Fixed::ZERO || e.teleport_cd > 0 {
                    continue;
                }
                let d = &self.roster.units[e.def];
                if d.is_structure || d.is_air || d.is_orbital || d.is_naval {
                    continue;
                }
                for &(_, owner, src_b, src, dst_b, dst) in &tele_links {
                    let aiming_here = !matches!(e.order, Order::Idle)
                        || e.anchor.is_some_and(|a| a.dist2(src) <= tele_r2);
                    if owner == e.owner && e.body == src_b && aiming_here && e.pos.dist2(src) <= tele_r2 {
                        warps.push((i, src, dst_b, dst));
                        break;
                    }
                }
            }
            for (i, src, dst_b, dst) in warps {
                let pi = self.entities[i].owner.0 as usize;
                if self.players[pi].energy >= tele_cost {
                    let def = self.entities[i].def;
                    let ahead = map::heading(dst, self.map.starts[1 - pi % 2]);
                    let exit = self.free_spot(dst, Fixed::from_int(14), ahead, def);
                    self.players[pi].energy -= tele_cost;
                    self.entities[i].body = dst_b;
                    self.entities[i].pos = exit;
                    self.entities[i].anchor = Some(exit);
                    self.entities[i].teleport_cd = 60;
                    self.entities[i].path.clear();
                    self.entities[i].path_goal = None;
                    self.teleporter_flashes.push((src, exit));
                }
            }
        }

        // ---- interplanetary transits, Impulse planet-smash & Solaris Beam ----
        let transits_in = std::mem::take(&mut self.transits);
        let mut surviving_transits = Vec::new();
        for mut tr in transits_in {
            tr.elapsed += 1;
            if tr.elapsed >= tr.flight_ticks {
                let mut ship = tr.entity;
                let dest_b = tr.to_body;
                if (dest_b as usize) < self.bodies.len() && !self.bodies[dest_b as usize].destroyed {
                    ship.body = dest_b;
                    let drop_pos = if ship.owner.0 % 2 == 0 {
                        V3::ints(120, 0, 0)
                    } else {
                        V3::ints(-120, 0, 0)
                    };
                    ship.pos = drop_pos;
                    // Auto-unload ground cargo when an orbital drop shuttle arrives on a habitable/moon planet!
                    let cargo = if self.bodies[dest_b as usize].kind != BodyKind::GasGiant {
                        std::mem::take(&mut ship.cargo)
                    } else {
                        Vec::new()
                    };
                    self.entities.push(ship);
                    for mut unit in cargo {
                        unit.body = dest_b;
                        unit.pos = drop_pos;
                        unit.order = Order::Idle;
                        unit.path.clear();
                        unit.path_goal = None;
                        self.entities.push(unit);
                    }
                }
            } else {
                surviving_transits.push(tr);
            }
        }
        self.transits = surviving_transits;

        if let Some(mut smash) = self.planet_smash.take() {
            smash.elapsed += 1;
            if smash.elapsed >= smash.flight_ticks {
                let tb = smash.target_body as usize;
                let sb = smash.source_body as usize;
                if tb < self.bodies.len() {
                    self.bodies[tb].destroyed = true;
                }
                if sb < self.bodies.len() {
                    self.bodies[sb].destroyed = true;
                }
                for e in &mut self.entities {
                    if e.body == smash.target_body || e.body == smash.source_body {
                        e.hp = Fixed::ZERO;
                    }
                }
                self.events.push(Event::PlanetAnnihilated {
                    owner: smash.owner,
                    body: smash.target_body,
                });
            } else {
                self.planet_smash = Some(smash);
            }
        }

        if let Some(mut laser) = self.annihilaser.take() {
            laser.elapsed += 1;
            if laser.elapsed >= laser.charge_ticks {
                let tb = laser.target_body as usize;
                if tb < self.bodies.len() {
                    self.bodies[tb].destroyed = true;
                }
                for e in &mut self.entities {
                    if e.body == laser.target_body {
                        e.hp = Fixed::ZERO;
                    }
                }
                self.events.push(Event::PlanetAnnihilated {
                    owner: laser.owner,
                    body: laser.target_body,
                });
            } else {
                self.annihilaser = Some(laser);
            }
        }

        // ---- combat -------------------------------------------------------
        // Weapons fire discrete shots on their own cooldown. Damage uses the
        // ammo's armor_damage_map against the target's armor type, which is the
        // game's real counter rule (e.g. AA does nothing to structures).
        // `cooldown` counts ticks: one passes per tick.
        for e in &mut self.entities {
            e.cooldown = (e.cooldown - Fixed::ONE).max(Fixed::ZERO);
        }
        // (attacker id, attacker owner, attacker def, weapon idx, target id)
        let mut shots: Vec<(u32, PlayerId, usize, usize, u32)> = Vec::new();
        self.shots.clear();
        if !self.in_grace() {
            for i in 0..self.entities.len() {
                if self.entities[i].under_construction || self.entities[i].hp <= Fixed::ZERO {
                    continue;
                }
                if self.entities[i].cooldown > Fixed::ZERO {
                    continue;
                }
                let att_d = &self.roster.units[self.entities[i].def];
                // Dedicated silos use explicit `launch_nuke` / auto-interception instead of hitscan.
                if att_d.is_anti_nuke || (att_d.is_nuke_launcher && att_d.is_structure) {
                    continue;
                }
                let explicit = match self.entities[i].order {
                    Order::Attack(t) => Some(t),
                    _ => None,
                };
                let mut target = explicit.or(self.entities[i].target);
                if let Some(t) = target {
                    let valid = self
                        .entity(t)
                        .map(|te| te.hp > Fixed::ZERO && te.owner != self.entities[i].owner)
                        .unwrap_or(false);
                    if !valid {
                        target = None;
                    }
                }
                if target.is_none() {
                    target = self.acquire_target(&self.entities[i]);
                }
                self.entities[i].target = target;
                let Some(tid) = target else { continue };
                let Some(ti) = self.entities.iter().position(|x| x.id == tid) else {
                    continue;
                };
                let Some(wi) = self.best_weapon(&self.entities[i], &self.entities[ti]) else {
                    continue;
                };
                // Heavy energy/artillery weapons require energy per shot.
                let eps = self.roster.units[self.entities[i].def].energy_per_shot;
                if eps > Fixed::ZERO {
                    let pi = self.entities[i].owner.0 as usize;
                    if self.players[pi].energy < eps {
                        continue;
                    }
                    self.players[pi].energy -= eps;
                }
                let rof = self.roster.units[self.entities[i].def].weapons[wi].shots_per_second;
                self.entities[i].cooldown = if rof > Fixed::ZERO {
                    tps.div(rof).max(Fixed::ONE)
                } else {
                    tps
                };
                shots.push((self.entities[i].id, self.entities[i].owner, self.entities[i].def, wi, tid));
                self.shots.push(Shot {
                    attacker: self.entities[i].id,
                    weapon: wi,
                    target: tid,
                });
            }
        }
        let mut last_killer: Vec<(u32, PlayerId)> = Vec::new();
        let mut self_destructed: Vec<u32> = Vec::new();
        for (att_id, att_owner, att_def, wi, tid) in shots {
            let weapon = self.roster.units[att_def].weapons[wi].clone();
            let is_suicide = self.roster.units[att_def].is_suicide;
            if is_suicide {
                self_destructed.push(att_id);
            }
            let Some(ti) = self.entities.iter().position(|e| e.id == tid) else {
                continue;
            };
            let armor = self.roster.units[self.entities[ti].def].armor_type.clone();
            let dmg = weapon.damage_vs(&armor);
            let (mut splash, mut radius) = weapon.splash_vs(&armor);
            if is_suicide && splash <= Fixed::ZERO {
                splash = dmg;
                radius = weapon
                    .ammo
                    .iter()
                    .map(|a| a.splash_radius)
                    .fold(Fixed::from_int(15), |m, r| m.max(r));
            }
            let tpos = self.entities[ti].pos;
            let towner = self.entities[ti].owner;
            if dmg > Fixed::ZERO {
                self.entities[ti].hp -= dmg;
                last_killer.push((tid, att_owner));
                let pi = towner.0 as usize;
                if pi < self.under_attack_cd.len() && self.under_attack_cd[pi] == 0 {
                    self.under_attack_cd[pi] = 60; // at most once every 3s per player
                    self.events.push(Event::UnderAttack {
                        owner: towner,
                        at: tpos,
                    });
                }
            }
            if radius > Fixed::ZERO && splash > Fixed::ZERO {
                // Splash only damages enemy entities, never friendly units.
                let victims: Vec<(usize, u32, String)> = self
                    .entities
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.id != tid && e.owner != att_owner && e.hp > Fixed::ZERO)
                    .filter(|(_, e)| e.pos.dist2(tpos) <= radius * radius)
                    .map(|(idx, e)| (idx, e.id, self.roster.units[e.def].armor_type.clone()))
                    .collect();
                for (idx, vid, victim_armor) in victims {
                    let sd = if is_suicide {
                        splash
                    } else {
                        weapon.splash_vs(&victim_armor).0
                    };
                    if sd > Fixed::ZERO {
                        self.entities[idx].hp -= sd;
                        last_killer.push((vid, att_owner));
                    }
                }
            }
        }
        // Suicide / proximity-mine units detonate once and are destroyed.
        for sid in self_destructed {
            if let Some(e) = self.entity_mut(sid) {
                e.hp = Fixed::ZERO;
            }
        }

        // ---- in-flight strategic nukes & anti-nuke interception -----------
        let mut surviving_nukes: Vec<NukeMissile> = Vec::new();
        let nukes_in = std::mem::take(&mut self.nukes);
        let intercept_r2 = Fixed::from_int(310 * 310);
        let blast_r2 = Fixed::from_int(150 * 150);
        let nuke_dmg = Fixed::from_int(33000);
        for mut n in nukes_in {
            n.elapsed += 1;
            let frac = Fixed::from_ratio(n.elapsed as i32, n.flight_ticks.max(1) as i32);
            n.pos = n.from + (n.to - n.from) * frac;
            // Check enemy completed anti-nuke launchers within 310u umbrella.
            let interceptor = self.entities.iter().position(|e| {
                e.owner != n.owner
                    && !e.under_construction
                    && e.hp > Fixed::ZERO
                    && e.ammo_stock > 0
                    && self.roster.units[e.def].is_anti_nuke
                    && (e.pos.dist2(n.pos) <= intercept_r2
                        || (n.elapsed * 4 >= n.flight_ticks * 3
                            && e.pos.dist2(n.to) <= intercept_r2))
            });
            if let Some(ai) = interceptor {
                let def_owner = self.entities[ai].owner;
                self.entities[ai].ammo_stock -= 1;
                self.events.push(Event::NukeIntercepted {
                    owner: def_owner,
                    at: n.pos,
                });
                continue;
            }
            if n.elapsed >= n.flight_ticks {
                self.events.push(Event::NukeDetonated {
                    owner: n.owner,
                    at: n.to,
                });
                for e in &mut self.entities {
                    if e.hp > Fixed::ZERO && e.pos.dist2(n.to) <= blast_r2 {
                        e.hp -= nuke_dmg;
                        last_killer.push((e.id, n.owner));
                    }
                }
            } else {
                surviving_nukes.push(n);
            }
        }
        self.nukes = surviving_nukes;

        // ---- in-flight unit-cannon drop pods ------------------------------
        let mut surviving_pods: Vec<DropPodVolley> = Vec::new();
        let pods_in = std::mem::take(&mut self.drop_pods);
        for mut volley in pods_in {
            volley.elapsed += 1;
            let frac = Fixed::from_ratio(volley.elapsed as i32, volley.flight_ticks.max(1) as i32);
            volley.pos = volley.from + (volley.to - volley.from) * frac;
            if volley.elapsed >= volley.flight_ticks {
                let count = volley.units.len() as u32;
                let enemy = self.map.starts[1 - volley.owner.0 as usize % 2];
                let ahead = map::heading(volley.to, enemy);
                for def in volley.units {
                    let spot = self.free_spot(volley.to, Fixed::from_int(6), ahead, def);
                    let id = self.spawn(volley.owner, def, spot, false);
                    if let Some(e) = self.entity_mut(id) {
                        e.order = Order::AttackMove(volley.to);
                    }
                }
                self.events.push(Event::PodsLanded {
                    owner: volley.owner,
                    at: volley.to,
                    count,
                });
            } else {
                surviving_pods.push(volley);
            }
        }
        self.drop_pods = surviving_pods;

        // ---- deaths -------------------------------------------------------
        let mut dead: Vec<(u32, PlayerId, usize, u8, V3, Option<PlayerId>, bool)> = Vec::new();
        for e in &self.entities {
            if e.hp <= Fixed::ZERO {
                let killer = last_killer
                    .iter()
                    .rev()
                    .find(|(id, _)| *id == e.id)
                    .map(|(_, k)| *k);
                dead.push((e.id, e.owner, e.def, e.body, e.pos, killer, e.under_construction));
            }
        }
        if !dead.is_empty() {
            let home2 = Fixed::from_int(HOME_RADIUS * HOME_RADIUS);
            for (id, owner, def, body, pos, killer, under_con) in &dead {
                let d = &self.roster.units[*def];
                let value = d.cost;
                self.events.push(Event::EntityDestroyed {
                    owner: *owner,
                    def: *def,
                    at: *pos,
                    killer: *killer,
                });
                self.players[owner.0 as usize].units_lost += 1;
                // Spawn reclaimable metal wreckage (40% of cost) for completed non-suicide/mine entities.
                if !*under_con && !d.is_suicide && !d.is_mine && value >= Fixed::from_int(40) {
                    let wreck_metal = value * Fixed::from_ratio(2, 5);
                    let wid = self.next_id;
                    self.next_id += 1;
                    self.wrecks.push(Wreck {
                        id: wid,
                        body: *body,
                        pos: *pos,
                        metal: wreck_metal,
                        max_metal: wreck_metal,
                        radius: d.footprint.max(d.radius).max(Fixed::from_int(3)),
                    });
                    if self.wrecks.len() > MAX_WRECKS {
                        self.wrecks.remove(0);
                    }
                }
                // credit the opponent with the value destroyed, unless it fell
                // inside the opponent's own base
                let opp = (1 - owner.0) as usize;
                let at_home = self
                    .map
                    .starts
                    .get(opp)
                    .is_some_and(|s| pos.dist2(*s) <= home2);
                if !at_home {
                    if let Some(p) = self.players.get_mut(opp) {
                        p.value_destroyed += value;
                    }
                }
                if self.players[owner.0 as usize].commander == Some(*id) {
                    self.players[owner.0 as usize].commander = None;
                }
            }
            self.entities.retain(|e| e.hp > Fixed::ZERO);
            // Prune destroyed foundation IDs from every fabber's build queue so
            // dead structures never linger as zombie queue slots.
            for e in &mut self.entities {
                if !e.build_queue.is_empty() {
                    e.build_queue
                        .retain(|tid| !dead.iter().any(|d| d.0 == *tid));
                }
            }
        }

        // ---- uplinks (contested mid-map control nodes, dormant during grace) ----
        if !self.in_grace() {
            let cap_r2 = Fixed::from_int(UPLINK_RADIUS * UPLINK_RADIUS);
            let step_cap = Fixed::from_ratio(1, 2); // 10%/s -> 10s neutral->owned, 20s flip
            let hundred = Fixed::from_int(100);
            let mut owned_counts = [0usize; 2];
            for (idx, u) in self.uplinks.iter_mut().enumerate() {
                let mut present = [false; 2];
                for e in &self.entities {
                    if e.under_construction || e.hp <= Fixed::ZERO {
                        continue;
                    }
                    if self.roster.units[e.def].is_structure {
                        continue;
                    }
                    if e.body == u.body && e.pos.dist2(u.pos) <= cap_r2 {
                        let pi = e.owner.0 as usize;
                        if pi < 2 {
                            present[pi] = true;
                        }
                    }
                }
                let prev_owner = u.owner;
                if present[0] && !present[1] {
                    u.control = (u.control + step_cap).min(hundred);
                    if u.control >= hundred {
                        u.owner = Some(PlayerId(0));
                    } else if u.control >= Fixed::ZERO && u.owner == Some(PlayerId(1)) {
                        u.owner = None;
                    }
                } else if present[1] && !present[0] {
                    u.control = (u.control - step_cap).max(-hundred);
                    if u.control <= -hundred {
                        u.owner = Some(PlayerId(1));
                    } else if u.control <= Fixed::ZERO && u.owner == Some(PlayerId(0)) {
                        u.owner = None;
                    }
                }
                if let Some(owner) = u.owner {
                    let pi = owner.0 as usize;
                    if pi < 2 {
                        owned_counts[pi] += 1;
                        self.players[pi].uplink_ticks += 1;
                    }
                    if prev_owner != Some(owner) {
                        if pi < self.players.len() {
                            self.players[pi].uplinks_captured += 1;
                        }
                        self.events.push(Event::UplinkCaptured { owner, index: idx });
                    }
                }
            }
            for pi in 0..2 {
                if owned_counts[pi] >= DOMINATION_UPLINKS {
                    self.domination_ticks[pi] += 1;
                } else {
                    self.domination_ticks[pi] = 0;
                }
            }
        }

        for e in &mut self.entities {
            e.age += 1;
        }

        // ---- victory ------------------------------------------------------
        let mut alive: Vec<bool> = vec![false; self.players.len()];
        for e in &self.entities {
            alive[e.owner.0 as usize] = true;
        }
        if self.players.len() >= 2 {
            let p0 = &self.players[0];
            let p1 = &self.players[1];
            if p0.commander.is_none() && p1.commander.is_some() {
                self.outcome = Some(Outcome::Win(PlayerId(1)));
                self.win_reason = Some(WinReason::CommanderKilled);
            } else if p1.commander.is_none() && p0.commander.is_some() {
                self.outcome = Some(Outcome::Win(PlayerId(0)));
                self.win_reason = Some(WinReason::CommanderKilled);
            } else if p0.commander.is_none() && p1.commander.is_none() {
                self.outcome = Some(Outcome::Draw);
                self.win_reason = Some(WinReason::CommanderKilled);
            } else if !alive[0] || !alive[1] {
                let winner = if !alive[0] { PlayerId(1) } else { PlayerId(0) };
                self.outcome = Some(Outcome::Win(winner));
                self.win_reason = Some(WinReason::Elimination);
            } else if self.domination_ticks[0] >= DOMINATION_TICKS {
                self.outcome = Some(Outcome::Win(PlayerId(0)));
                self.win_reason = Some(WinReason::Domination);
            } else if self.domination_ticks[1] >= DOMINATION_TICKS {
                self.outcome = Some(Outcome::Win(PlayerId(1)));
                self.win_reason = Some(WinReason::Domination);
            }
        }

        self.tick += 1;
        if self.tick >= MAX_TICKS && self.outcome.is_none() {
            self.outcome = Some(self.score_outcome());
            self.win_reason = Some(WinReason::ScoreCap);
        }
    }

    pub fn score(&self, p: &PlayerState) -> Fixed {
        let mut s = p.value_destroyed;
        for e in &self.entities {
            if e.owner == p.id {
                s += self.roster.units[e.def].cost;
            }
        }
        // 15 score per uplink-second held (3/4 per tick at 20 Hz).
        let uplink_score = Fixed::from_int(p.uplink_ticks as i32) * Fixed::from_ratio(3, 4);
        s + uplink_score + p.metal.div(Fixed::from_int(10))
    }

    fn score_outcome(&self) -> Outcome {
        if self.players.len() < 2 {
            return Outcome::Draw;
        }
        let a = self.score(&self.players[0]);
        let b = self.score(&self.players[1]);
        if a > b {
            Outcome::Win(PlayerId(0))
        } else if b > a {
            Outcome::Win(PlayerId(1))
        } else {
            Outcome::Draw
        }
    }

    pub fn checksum(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x0100_0000_01b3);
        };
        mix(self.tick as u64);
        for e in &self.entities {
            mix(e.id as u64);
            mix(e.owner.0 as u64);
            mix(e.def as u64);
            mix(e.pos.x.raw() as u64);
            mix(e.pos.y.raw() as u64);
            mix(e.pos.z.raw() as u64);
            mix(e.hp.raw() as u64);
            mix(e.ammo_stock as u64);
            mix(e.cargo.len() as u64);
            mix(e.pod_magazine.len() as u64);
        }
        for n in &self.nukes {
            mix(n.id as u64);
            mix(n.pos.x.raw() as u64);
            mix(n.pos.y.raw() as u64);
            mix(n.elapsed as u64);
        }
        for dp in &self.drop_pods {
            mix(dp.id as u64);
            mix(dp.pos.x.raw() as u64);
            mix(dp.pos.y.raw() as u64);
            mix(dp.elapsed as u64);
        }
        for p in &self.players {
            mix(p.metal.raw() as u64);
            mix(p.energy.raw() as u64);
            mix(p.uplink_ticks as u64);
        }
        for u in &self.uplinks {
            mix(u.control.raw() as u64);
            mix(u.owner.map_or(255, |o| o.0 as u64));
        }
        for &d in &self.domination_ticks {
            mix(d as u64);
        }
        for w in &self.wrecks {
            mix(w.id as u64);
            mix(w.pos.x.raw() as u64);
            mix(w.pos.y.raw() as u64);
            mix(w.metal.raw() as u64);
        }
        h
    }

    /// Metal spots with an extractor on them (finished or under construction),
    /// from either side. A destroyed extractor frees its spot.
    pub fn taken_metal_spots(&self) -> Vec<usize> {
        self.entities
            .iter()
            .filter(|e| self.roster.units[e.def].id.contains("metal_extractor"))
            .filter_map(|e| self.map.spot_near(e.pos, Fixed::ONE))
            .collect()
    }

    /// Units of a given owner that can fight.
    pub fn combat_units(&self, owner: PlayerId) -> Vec<u32> {
        self.entities
            .iter()
            .filter(|e| {
                e.owner == owner
                    && !e.under_construction
                    && !self.roster.units[e.def].weapons.is_empty()
                    && !self.roster.units[e.def].is_structure
            })
            .map(|e| e.id)
            .collect()
    }

    /// Fabbers (build-capable mobile units) of a given owner.
    pub fn fabbers(&self, owner: PlayerId) -> Vec<u32> {
        self.entities
            .iter()
            .filter(|e| {
                e.owner == owner
                    && !e.under_construction
                    && self.roster.units[e.def].build_power > Fixed::ZERO
                    && !self.roster.units[e.def].is_structure
            })
            .map(|e| e.id)
            .collect()
    }

    pub fn count_def(&self, owner: PlayerId, def: usize) -> usize {
        self.entities
            .iter()
            .filter(|e| e.owner == owner && e.def == def && !e.under_construction)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roster::Roster;

    /// Minimal roster so determinism can be tested without the generated assets.
    const ROSTER: &str = r#"{
      "units": [{
        "id": "commanders/prime_chassis",
        "display_name": "Commander",
        "health": 4000.0,
        "build_metal_cost": 3000.0,
        "armor_class": "heavy",
        "tier": 1,
        "unit_types": ["UNITTYPE_Commander", "UNITTYPE_Structure"],
        "move_speed": 8.0,
        "radius": 3.0,
        "sight": 120.0,
        "weapons": [],
        "build_arm": null,
        "production": {"metal": 0.0, "energy": 0.0},
        "consumption": {"metal": 0.0, "energy": 0.0},
        "buildable_types": "CmdBuild",
        "model": null,
        "is_commander": true
      }]
    }"#;

    fn run(seed: u64, x: i32, z: i32) -> u64 {
        let roster = Roster::from_json(ROSTER).expect("fixture roster");
        let mut w = World::new(&MatchConfig { seed, players: 2 }, roster);
        w.spawn_commanders("commanders/prime_chassis").expect("spawn");
        w.order_move(&[1], V3::ints(x, z, 300), false);
        for _ in 0..200 {
            w.step();
        }
        w.checksum()
    }

    #[test]
    fn same_seed_same_match() {
        assert_eq!(run(7, 300, 116), run(7, 300, 116));
    }

    #[test]
    fn different_orders_diverge() {
        // Perpendicular destinations: collinear ones end at the same point.
        assert_ne!(run(7, 300, 116), run(7, 116, 300));
    }
}
