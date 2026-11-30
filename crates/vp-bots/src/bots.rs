//! The baseline players. Each decides from the observation text alone, the
//! same text a language model in its seat receives, so it plays under the
//! same fog of war. Every decision is a pure function of that text: no state
//! is kept between windows, so a bot can be restarted mid-match, serve any
//! number of matches at once, and repeats itself exactly on the same input.
//!
//! - `reference`: the template agent. Two extractors, two energy plants, one
//!   factory, then waves of six bots at the enemy home.
//! - `bot-easy`: a small economy (3 extractors, 1 factory), defends home and
//!   sends waves of six straight at the enemy home.
//! - `bot-hard`: expands to 10 extractors and 3 factories, sends growing
//!   waves at the nearest enemy structure it has seen, pulls badly damaged
//!   units out and falls back when a wave is down to its last two.
//!
//! - `game-ai`: the source game's own AI, from its doctrine (`game_ai.rs`).
//!
//! The commander never joins an attack: losing it loses the match.

use vp_protocol::text::{Entity, Seen};
use vp_protocol::{Command, Orders};

pub const MODELS: [&str; 4] = ["bot-easy", "bot-hard", "reference", "game-ai"];

/// What a bot decided and why, one line per decision.
pub struct Decision {
    pub thoughts: Vec<String>,
    pub orders: Orders,
}

pub(crate) const ENEMY_HOME: (f32, f32) = (0.0, 180.0);

/// How far from home (world units) the commander walks to claim metal.
pub(crate) const EXPAND_RADIUS: f32 = 280.0;
/// Enemies this close to home (world units) trigger the defence.
pub(crate) const DEFEND_RADIUS: f32 = 110.0;
/// Rough building half-size in world units, by def: the text gives no
/// footprints, but a factory's pad is about 40 x 55 and the rest are small.
pub(crate) fn half_size(def: &str) -> f32 {
    if def.contains("factory") { 36.0 } else { 12.0 }
}
/// World units kept free between two buildings' half-sizes.
pub(crate) const GAP: f32 = 8.0;
/// Rings of build slots around home (world units), and slots per ring.
pub(crate) const SLOT_RINGS: [f32; 8] = [30.0, 50.0, 72.0, 94.0, 116.0, 140.0, 165.0, 190.0];
pub(crate) const SLOTS_PER_RING: usize = 12;
/// Units this far from home (degrees) and headed further out are a wave.
pub(crate) const WAVE_DEG: f32 = 20.0;

/// Great-circle distance in degrees.
pub(crate) fn deg(a: (f32, f32), b: (f32, f32)) -> f32 {
    let (la1, lo1) = ((a.0 as f64).to_radians(), (a.1 as f64).to_radians());
    let (la2, lo2) = ((b.0 as f64).to_radians(), (b.1 as f64).to_radians());
    let h = ((la2 - la1) / 2.0).sin().powi(2)
        + la1.cos() * la2.cos() * ((lo2 - lo1) / 2.0).sin().powi(2);
    (2.0 * h.sqrt().clamp(0.0, 1.0).asin()).to_degrees() as f32
}

pub(crate) fn pos(e: &Entity) -> (f32, f32) {
    (e.lat, e.lon)
}

pub(crate) fn round1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

pub fn decide(model: &str, s: &Seen) -> Option<Decision> {
    if model == "game-ai" {
        return crate::game_ai::decide(s);
    }
    let mut b = Bot {
        s,
        hard: model == "bot-hard",
        thoughts: Vec::new(),
        commands: Vec::new(),
    };
    match model {
        "reference" => b.reference(),
        "bot-easy" | "bot-hard" => b.play(),
        _ => return None,
    }
    let army = b.army().len();
    let intent = format!(
        "{army} combat units, {} factories, {} extractors",
        b.count("factory"),
        b.count("metal_extractor")
    );
    Some(Decision {
        thoughts: b.thoughts,
        orders: Orders {
            intent,
            note: String::new(),
            commands: b.commands,
        },
    })
}

struct Bot<'a> {
    s: &'a Seen,
    hard: bool,
    thoughts: Vec<String>,
    commands: Vec<Command>,
}

impl Bot<'_> {
    fn think(&mut self, t: String) {
        self.thoughts.push(t);
    }

    fn upd(&self) -> f32 {
        self.s.units_per_degree.max(1.0)
    }

    fn count(&self, def_part: &str) -> usize {
        self.s
            .structures
            .iter()
            .filter(|e| e.def.contains(def_part))
            .count()
    }

    fn commander(&self) -> Option<&Entity> {
        let id = self.s.commander?;
        self.s.units.iter().find(|u| u.id == id)
    }

    fn army(&self) -> Vec<&Entity> {
        self.s
            .units
            .iter()
            .filter(|u| u.role != "commander" && u.role != "fabber" && u.dps > 0.0)
            .collect()
    }

    fn cost(&self, def: &str) -> Option<f32> {
        self.s
            .buildable
            .iter()
            .find(|b| b.def == def)
            .map(|b| b.cost)
    }

    /// The nearest free metal spot within reach, in our own half.
    fn free_metal(&self) -> Option<(f32, f32)> {
        let reach = EXPAND_RADIUS / self.upd();
        self.s
            .metal_spots
            .iter()
            .filter(|(_, _, taken)| !taken)
            .map(|&(lat, lon, _)| (lat, lon))
            .filter(|&p| deg(p, (0.0, 0.0)) <= reach && deg(p, (0.0, 0.0)) < deg(p, ENEMY_HOME))
            // not under a foundation of ours, nor crowded by another building
            .find(|&p| {
                self.s.structures.iter().all(|e| {
                    let d = deg(pos(e), p) * self.upd();
                    if e.def.contains("metal_extractor") {
                        d > 7.0
                    } else {
                        d > half_size(&e.def) + 10.0 + GAP
                    }
                })
            })
    }

    /// The first build slot around home, nearest first, where `def` stays
    /// clear of our buildings and of metal spots (so extractors still fit).
    /// After a refused build the search starts further round each ring, by
    /// the window number, so a slot the map does not allow is not tried
    /// forever. None when every slot is taken.
    fn slot(&self, def: &str) -> Option<(f32, f32)> {
        let upd = self.upd();
        let size = half_size(def);
        let turn = if self.s.rejected.is_empty() {
            0
        } else {
            1 + (self.s.tick / 200) as usize
        };
        for ring in SLOT_RINGS {
            for k in 0..SLOTS_PER_RING {
                // front (north, toward the enemy over the pole) first
                let a = ((k + turn) % SLOTS_PER_RING) as f32 * std::f32::consts::TAU
                    / SLOTS_PER_RING as f32;
                let p = (round1(ring * a.cos() / upd), round1(ring * a.sin() / upd));
                let clear = self
                    .s
                    .structures
                    .iter()
                    .all(|s| deg(pos(s), p) * upd > size + half_size(&s.def) + GAP)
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

    fn build(&mut self, fabber: u32, def: &str, at: (f32, f32), why: &str) {
        self.think(format!("build {def} at ({:.1}, {:.1}): {why}", at.0, at.1));
        self.commands.push(Command::Build {
            fabber,
            def: def.to_string(),
            lat: at.0,
            lon: at.1,
            replace: false,
        });
    }

    fn move_to(&mut self, ids: Vec<u32>, to: (f32, f32), attack: bool, why: &str) {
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

    // ---- reference ---------------------------------------------------------

    fn reference(&mut self) {
        let staging = (6.0, 0.0);
        let plan = [
            ("land/metal_extractor", 2),
            ("land/energy_plant", 2),
            ("land/bot_factory", 1),
        ];
        if let Some(c) = self.commander().filter(|c| c.order == "idle").map(|c| c.id) {
            let target = plan.iter().find(|(def, want)| {
                self.s.structures.iter().filter(|e| &e.def == def).count() < *want
            });
            match target {
                Some((def, _)) if def.contains("metal_extractor") => match self.free_metal() {
                    Some(p) => self.build(c, def, p, "next item of the opening"),
                    None => self.think("no free metal spot in reach".into()),
                },
                Some((def, _)) => match self.slot(def) {
                    Some(p) => self.build(c, def, p, "next item of the opening"),
                    None => self.think(format!("no room near home for {def}")),
                },
                None => self.think("opening complete; the commander waits".into()),
            }
        }
        self.produce(staging, 6);
        let army: Vec<(u32, bool)> = self
            .army()
            .iter()
            .map(|u| (u.id, u.order == "idle"))
            .collect();
        let idle: Vec<u32> = army.iter().filter(|a| a.1).map(|a| a.0).collect();
        if army.len() >= 6 {
            self.move_to(
                idle,
                ENEMY_HOME,
                true,
                "six or more bots: attack the enemy home",
            );
        } else {
            self.move_to(idle, staging, true, "gather at staging");
        }
    }

    /// Keep every finished factory busy and rallied to `staging`.
    fn produce(&mut self, staging: (f32, f32), batch: u32) {
        let factories: Vec<(u32, String, u32)> = self
            .s
            .structures
            .iter()
            .filter(|e| e.role == "factory" && !e.building)
            .map(|e| (e.id, e.def.clone(), e.queued))
            .collect();
        for (id, def, queued) in factories {
            let want = if def.contains("air_factory") {
                "air/fighter"
            } else if def.contains("naval_factory") {
                "sea/destroyer"
            } else if def.contains("vehicle_factory") {
                "land/tank_light_laser"
            } else if def.contains("factory_adv") {
                "land/assault_bot_adv"
            } else {
                "land/assault_bot"
            };
            if queued == 0 {
                self.think(format!(
                    "factory #{id} is idle: train {} x {want}",
                    batch.min(2)
                ));
                self.commands.push(Command::Train {
                    factory: id,
                    def: want.to_string(),
                    count: batch.min(2),
                    repeat: None,
                    replace: false,
                });
            }
            self.commands.push(Command::Rally {
                factory: id,
                lat: staging.0,
                lon: staging.1,
            });
        }
    }

    // ---- easy and hard -----------------------------------------------------

    fn play(&mut self) {
        let staging = (
            round1((60.0 + 10.0 * self.hard as u8 as f32) / self.upd()),
            0.0,
        );
        self.construct();
        self.produce(staging, 2);
        self.fight(staging);
    }

    /// The commander's next construction, when it is idle.
    fn construct(&mut self) {
        let Some(c) = self.commander().filter(|c| c.order == "idle").map(|c| c.id) else {
            return;
        };
        let mex = "land/metal_extractor";
        let energy = "land/energy_plant";
        let factory = "land/bot_factory";
        let opening: &[&str] = if self.hard {
            &[mex, energy, factory, mex, factory]
        } else {
            &[mex, energy, factory]
        };
        // the first opening item not yet standing, counting repeats
        let mut need = std::collections::BTreeMap::new();
        for def in opening {
            let n = need.entry(*def).or_insert(0);
            *n += 1;
            if self.s.structures.iter().filter(|e| e.def == *def).count() < *n {
                if *def == mex {
                    match self.free_metal() {
                        Some(p) => return self.build(c, def, p, "opening"),
                        None => continue, // skip rather than stall the opening
                    }
                }
                match self.slot(def) {
                    Some(p) => return self.build(c, def, p, "opening"),
                    None => continue,
                }
            }
        }
        let (max_mex, max_fac) = if self.hard { (10, 3) } else { (3, 1) };
        let (n_mex, n_energy, n_fac) = (
            self.count("metal_extractor"),
            self.count("energy_plant"),
            self.count("bot_factory"),
        );
        if n_mex < max_mex
            && let Some(p) = self.free_metal()
        {
            return self.build(
                c,
                mex,
                p,
                &format!("expand ({n_mex} of {max_mex} extractors)"),
            );
        }
        if n_energy * 2 < n_mex
            && let Some(p) = self.slot(energy)
        {
            return self.build(c, energy, p, "energy for the extractors");
        }
        if n_fac < max_fac
            && self.cost(factory).is_some_and(|cost| self.s.metal >= cost)
            && let Some(p) = self.slot(factory)
        {
            return self.build(
                c,
                factory,
                p,
                &format!("another factory ({n_fac} of {max_fac})"),
            );
        }
        self.think("nothing to build: the commander stays home".into());
    }

    fn wave_size(&self) -> usize {
        if self.hard {
            // grows by two every five minutes, like a bot that learns
            (6 + 2 * (self.s.game_time_s / 300.0) as usize).min(14)
        } else {
            6
        }
    }

    fn fight(&mut self, staging: (f32, f32)) {
        let upd = self.upd();
        let home_pt = (0.0, 0.0);
        let army: Vec<Entity> = self.army().into_iter().cloned().collect();
        // a wave: out past the staging area or ordered there
        let in_wave = |u: &Entity| {
            deg(pos(u), home_pt) > WAVE_DEG
                || u.order_to.is_some_and(|t| deg(t, home_pt) > WAVE_DEG)
        };
        let (mut wave, home): (Vec<Entity>, Vec<Entity>) = army.into_iter().partition(in_wave);

        if self.hard {
            let hurt: Vec<u32> = wave
                .iter()
                .filter(|u| u.hp_pct < 25.0 && u.order != "move")
                .map(|u| u.id)
                .collect();
            self.move_to(hurt.clone(), staging, false, "badly damaged: pull out");
            wave.retain(|u| !hurt.contains(&u.id));
            if !wave.is_empty() && wave.len() <= 2 {
                let back = wave.iter().map(|u| u.id).collect();
                self.move_to(
                    back,
                    staging,
                    false,
                    "the wave is down to its last units: fall back",
                );
                wave.clear();
            }
        }

        let threat = self
            .s
            .enemies
            .iter()
            .filter(|e| e.role != "structure" && e.role != "factory")
            .find(|e| deg(pos(e), home_pt) * upd <= DEFEND_RADIUS)
            .map(pos);
        let home_ids: Vec<u32> = home.iter().map(|u| u.id).collect();
        if let Some(at) = threat {
            self.move_to(home_ids, at, true, "enemies near home: defend");
        } else if wave.is_empty() && home.len() >= self.wave_size() {
            let dest = self.target(&home);
            let why = format!(
                "{} gathered (wave of {}): launch",
                home.len(),
                self.wave_size()
            );
            self.move_to(home_ids, dest, true, &why);
        } else {
            let idle: Vec<u32> = home
                .iter()
                .filter(|u| u.order == "idle" && deg(pos(u), staging) * upd > 20.0)
                .map(|u| u.id)
                .collect();
            let why = format!("gather at staging ({} of {})", home.len(), self.wave_size());
            self.move_to(idle, staging, true, &why);
        }
        // wave units that reached their target go on to the next one
        let idle_wave: Vec<u32> = wave
            .iter()
            .filter(|u| u.order == "idle")
            .map(|u| u.id)
            .collect();
        if !idle_wave.is_empty() {
            let dest = self.target(&wave);
            self.move_to(idle_wave, dest, true, "target reached: press on");
        }
    }

    /// Where a wave goes: easy always at the enemy home; hard contests the
    /// nearest unowned Uplink first when holding fewer than 3, else attacks
    /// the nearest enemy structure in sight or the enemy home.
    fn target(&self, group: &[Entity]) -> (f32, f32) {
        if !self.hard || group.is_empty() {
            return ENEMY_HOME;
        }
        let centre = (
            group.iter().map(|u| u.lat).sum::<f32>() / group.len() as f32,
            group.iter().map(|u| u.lon).sum::<f32>() / group.len() as f32,
        );
        let owned_uplinks = self
            .s
            .uplinks
            .iter()
            .filter(|u| u.owner == "you")
            .count();
        if owned_uplinks < 3
            && let Some(u) = self
                .s
                .uplinks
                .iter()
                .filter(|u| u.owner != "you")
                .min_by(|a, b| {
                    deg((a.lat, a.lon), centre)
                        .total_cmp(&deg((b.lat, b.lon), centre))
                        .then(a.index.cmp(&b.index))
                })
        {
            return (u.lat, u.lon);
        }
        self.s
            .enemies
            .iter()
            .filter(|e| e.role == "structure" || e.role == "factory")
            .min_by(|a, b| {
                deg(pos(a), centre)
                    .total_cmp(&deg(pos(b), centre))
                    .then(a.id.cmp(&b.id))
            })
            .map(pos)
            .unwrap_or(ENEMY_HOME)
    }
}
