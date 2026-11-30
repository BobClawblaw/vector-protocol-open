//! Deterministic scripted opponent. Exists to anchor ratings and to prove the
//! simulation runs end to end before any LLM is involved.
//!
//! Every decision window it:
//! - builds: works through a fixed opening, then keeps expanding (more
//!   extractors on free metal spots near home, energy, extra factories);
//! - produces: keeps every factory's queue busy and rallies to a staging point;
//! - fights in waves: units gather at staging and only leave together once the
//!   wave is big enough; a wave that loses most of its strength falls back, and
//!   badly damaged units pull out on their own (skill 1);
//! - defends: units at home answer enemies that come near the base.
//!
//! The commander never joins an attack: losing it loses the match.
//!
//! Turns are simultaneous: both seats [`decide`](ScriptedBot::decide) from the
//! same window-start world, then their orders are applied. A bot that read the
//! world after the other seat had already acted would see that seat's new
//! foundations a window early, and the seat that moves second would gain.

use crate::fixed::Fixed;
use crate::map;
use crate::sim::{Order, PlayerId, World};
use crate::vec3::V3;

/// Build slots around the base, as (east, north) offsets in the base's local
/// frame, which mirrors exactly between the seats. North is the front: the
/// way to the enemy leads over the pole.
const SLOTS: [(i32, i32); 8] = [
    (18, 10),
    (-18, 10),
    (0, -22),
    (18, -14),
    (-18, -14),
    (36, 0),
    (-36, 0),
    (0, 40),
];

/// How far from home (world units) the commander will walk to claim metal.
const EXPAND_RADIUS: i32 = 280;
/// Enemies this close to the base trigger the defence.
const DEFEND_RADIUS: i32 = 110;
/// What counts as "defending the enemy base" when skill 1 sizes up an attack.
const ENEMY_HOME_RADIUS: i32 = 160;

/// One order from a bot, applied to the world after both seats have decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BotOrder {
    Build {
        fabber: u32,
        def: usize,
        pos: V3,
    },
    Produce {
        factory: u32,
        def: usize,
        count: u32,
    },
    Rally {
        factory: u32,
        pos: V3,
    },
    Move {
        ids: Vec<u32>,
        pos: V3,
        attack_move: bool,
    },
}

/// Apply a bot's orders. Refused placements are dropped: the bot plans again
/// from scratch next window.
pub fn apply(w: &mut World, orders: &[BotOrder]) {
    for o in orders {
        match o {
            BotOrder::Build { fabber, def, pos } => {
                let _ = w.order_build(*fabber, *def, *pos);
            }
            BotOrder::Produce {
                factory,
                def,
                count,
            } => {
                let _ = w.order_produce(*factory, *def, *count);
            }
            BotOrder::Rally { factory, pos } => w.set_rally(*factory, *pos),
            BotOrder::Move {
                ids,
                pos,
                attack_move,
            } => w.order_move(ids, *pos, *attack_move),
        }
    }
}

/// One window of simultaneous turns for a set of bots.
pub fn take_turns(w: &mut World, bots: &mut [ScriptedBot]) {
    let orders: Vec<Vec<BotOrder>> = bots.iter_mut().map(|b| b.decide(w)).collect();
    for o in &orders {
        apply(w, o);
    }
}

pub struct ScriptedBot {
    pub owner: PlayerId,
    pub skill: u8,
    pub build_plan: Vec<&'static str>,
    pub next_build: usize,
    pub rally_offset: i32,
    /// Next free entry in `SLOTS` (wrapping outward) for non-extractor buildings.
    slot: usize,
    /// Units currently attacking, and how many there were at launch.
    wave: Vec<u32>,
    wave_launch: usize,
    waves_sent: usize,
    /// Where the current wave is headed.
    wave_target: V3,
}

impl ScriptedBot {
    pub fn new(owner: PlayerId, skill: u8) -> ScriptedBot {
        let build_plan = match skill {
            0 => vec![
                "land/metal_extractor",
                "land/energy_plant",
                "land/bot_factory",
            ],
            _ => vec![
                "land/metal_extractor",
                "land/energy_plant",
                "land/bot_factory",
                "land/metal_extractor",
                "land/bot_factory",
            ],
        };
        ScriptedBot {
            owner,
            skill,
            build_plan,
            next_build: 0,
            rally_offset: 60 + skill as i32 * 10,
            slot: 0,
            wave: Vec::new(),
            wave_launch: 0,
            waves_sent: 0,
            wave_target: V3::ZERO,
        }
    }

    fn base(&self, w: &World) -> V3 {
        w.map.starts[self.owner.0 as usize % w.map.starts.len()]
    }

    fn enemy_base(&self, w: &World) -> V3 {
        let idx = if w.map.starts.len() >= 2 {
            1 - self.owner.0 as usize % 2
        } else {
            0
        };
        w.map.starts[idx]
    }

    fn max_extractors(&self) -> usize {
        if self.skill == 0 { 3 } else { 10 }
    }

    fn max_factories(&self) -> usize {
        if self.skill == 0 { 1 } else { 3 }
    }

    fn wave_size(&self) -> usize {
        if self.skill == 0 {
            6
        } else {
            (6 + 2 * self.waves_sent).min(14)
        }
    }

    /// The next free building slot around the base, on open ground.
    fn next_slot(&mut self, w: &World, base: V3, unit: &str) -> V3 {
        let def = w.roster.index(unit);
        for _ in 0..SLOTS.len() * 4 {
            let (e, n) = SLOTS[self.slot % SLOTS.len()];
            let ring = 1 + (self.slot / SLOTS.len()) as i32;
            self.slot += 1;
            let p = map::offset(base, Fixed::from_int(e * ring), Fixed::from_int(n * ring));
            if def.is_some_and(|d| w.site_clear(d, p)) {
                return p;
            }
        }
        base
    }

    fn count_owned(&self, w: &World, pred: impl Fn(&str) -> bool) -> usize {
        w.entities
            .iter()
            .filter(|e| e.owner == self.owner && pred(&w.roster.units[e.def].id))
            .count()
    }

    /// Fighting strength of a group, Lanchester-style: total health x total
    /// damage per second, so a crowd of weak units counts for more than the sum
    /// of its parts. Both factors are scaled down to stay inside fixed point.
    fn power<'a>(w: &World, ids: impl Iterator<Item = &'a u32>) -> Fixed {
        let (mut hp, mut dps) = (Fixed::ZERO, Fixed::ZERO);
        for &id in ids {
            let Some(e) = w.entity(id) else { continue };
            hp += e.hp;
            dps += w.roster.units[e.def]
                .weapons
                .iter()
                .map(|wp| {
                    let dmg = wp
                        .ammo
                        .iter()
                        .map(|a| a.damage)
                        .fold(Fixed::ZERO, |m, d| m.max(d));
                    dmg * wp.shots_per_second
                })
                .max()
                .unwrap_or(Fixed::ZERO);
        }
        hp.div(Fixed::from_int(100)) * dps.div(Fixed::from_int(100))
    }

    /// Strength defending the enemy base: its armed units and armed structures nearby.
    fn enemy_home_power(&self, w: &World, enemy: V3) -> Fixed {
        let r2 = Fixed::from_int(ENEMY_HOME_RADIUS * ENEMY_HOME_RADIUS);
        let ids: Vec<u32> = w
            .entities
            .iter()
            .filter(|e| {
                e.owner != self.owner
                    && !e.under_construction
                    && !w.roster.units[e.def].weapons.is_empty()
                    && Self::dist2(e.pos, enemy) <= r2
            })
            .map(|e| e.id)
            .collect();
        Self::power(w, ids.iter())
    }

    /// Skill 1's raid target: the enemy structure farthest from the enemy
    /// commander (usually an outlying extractor), so raids hit the economy
    /// instead of the commander's guns. Ties go to the lowest id.
    fn raid_target(&self, w: &World) -> Option<V3> {
        let enemy_owner = PlayerId(1 - self.owner.0 % 2);
        let cmdr = w.players[enemy_owner.0 as usize]
            .commander
            .and_then(|c| w.entity(c))
            .map(|e| e.pos)?;
        let safe = Fixed::from_int(ENEMY_HOME_RADIUS * ENEMY_HOME_RADIUS);
        let mut best: Option<(Fixed, V3)> = None;
        for e in &w.entities {
            if e.owner != enemy_owner || !w.roster.units[e.def].is_structure {
                continue;
            }
            let d = Self::dist2(e.pos, cmdr);
            if d > safe && best.is_none_or(|(bd, _)| d > bd) {
                best = Some((d, e.pos));
            }
        }
        best.map(|(_, p)| p)
    }

    /// Where a new wave should go, or None to keep gathering.
    fn wave_destination(&self, w: &World, home: &[u32], enemy: V3) -> Option<V3> {
        if self.skill == 0 {
            return Some(enemy);
        }
        // Full assault only with an overwhelming edge; otherwise raid the economy.
        if Self::power(w, home.iter()) >= self.enemy_home_power(w, enemy) * Fixed::from_int(3) {
            return Some(enemy);
        }
        self.raid_target(w)
    }

    fn dist2(a: V3, b: V3) -> Fixed {
        a.dist2(b)
    }

    /// Pick the commander's next construction, or None to stay idle.
    fn next_construction(&mut self, w: &World, base: V3, enemy: V3) -> Option<(&'static str, V3)> {
        // spots with an extractor, or with another building in the way
        let mut blocked = w.taken_metal_spots();
        if let Some(mex) = w.roster.index("land/metal_extractor") {
            blocked.extend(
                (0..w.map.metal_spots.len())
                    .filter(|&i| !w.site_clear(mex, w.map.metal_spots[i].pos)),
            );
        }
        let free_metal = || {
            w.map
                .nearest_free_metal(&blocked, base)
                .map(|i| w.map.metal_spots[i].pos)
                .filter(|p| Self::dist2(*p, base) <= Fixed::from_int(EXPAND_RADIUS * EXPAND_RADIUS))
                // Own half only: seat 0 acts first each window, so racing for
                // contested spots would hand it a free advantage.
                .filter(|p| Self::dist2(*p, base) < Self::dist2(*p, enemy))
        };
        while self.next_build < self.build_plan.len() {
            let unit = self.build_plan[self.next_build];
            self.next_build += 1;
            if unit.contains("metal_extractor") {
                // No free spot nearby: skip it rather than stall the opening.
                if let Some(p) = free_metal() {
                    return Some((unit, p));
                }
            } else {
                return Some((unit, self.next_slot(w, base, unit)));
            }
        }
        let extractors = self.count_owned(w, |id| id.contains("metal_extractor"));
        let energy = self.count_owned(w, |id| id.contains("energy_plant"));
        let factories = self.count_owned(w, |id| id.contains("bot_factory"));
        if extractors < self.max_extractors()
            && let Some(p) = free_metal()
        {
            return Some(("land/metal_extractor", p));
        }
        if energy * 2 < extractors {
            return Some((
                "land/energy_plant",
                self.next_slot(w, base, "land/energy_plant"),
            ));
        }
        let factory_cost = w.roster.get("land/bot_factory").map(|d| d.cost)?;
        if factories < self.max_factories()
            && w.players[self.owner.0 as usize].metal >= factory_cost
        {
            return Some((
                "land/bot_factory",
                self.next_slot(w, base, "land/bot_factory"),
            ));
        }
        None
    }

    /// Decide this window's orders from `w` without changing it.
    pub fn decide(&mut self, w: &World) -> Vec<BotOrder> {
        let mut out: Vec<BotOrder> = Vec::new();
        let Some(commander) = w.players[self.owner.0 as usize].commander else {
            return out;
        };
        let order_move = |out: &mut Vec<BotOrder>, ids: &[u32], pos, attack_move| {
            out.push(BotOrder::Move {
                ids: ids.to_vec(),
                pos,
                attack_move,
            });
        };
        let base = self.base(w);
        let enemy = self.enemy_base(w);

        // ---- construction -------------------------------------------------
        let commander_idle = w
            .entity(commander)
            .map(|e| matches!(e.order, Order::Idle))
            .unwrap_or(false);
        if commander_idle
            && let Some((unit, pos)) = self.next_construction(w, base, enemy)
            && let Some(def) = w.roster.index(unit)
        {
            out.push(BotOrder::Build {
                fabber: commander,
                def,
                pos,
            });
        }

        // ---- production ---------------------------------------------------
        let factories: Vec<u32> = w
            .entities
            .iter()
            .filter(|e| {
                e.owner == self.owner
                    && !e.under_construction
                    && w.roster.units[e.def].is_factory
                    && w.roster.units[e.def].is_structure
            })
            .map(|e| e.id)
            .collect();
        let staging = map::offset(base, Fixed::ZERO, Fixed::from_int(self.rally_offset));
        for f in factories {
            let fdef = w.entity(f).map(|e| e.def).unwrap_or(0);
            let fname = w.roster.units[fdef].id.clone();
            let want = if fname.contains("factory_adv") {
                "land/assault_bot_adv"
            } else if fname.contains("air_factory") {
                "air/fighter"
            } else {
                "land/assault_bot"
            };
            if let Some(def) = w.roster.index(want) {
                let empty = w.entity(f).map(|e| e.queue.is_empty()).unwrap_or(true);
                if empty {
                    out.push(BotOrder::Produce {
                        factory: f,
                        def,
                        count: 2,
                    });
                }
            }
            out.push(BotOrder::Rally {
                factory: f,
                pos: staging,
            });
        }

        // ---- army ---------------------------------------------------------
        let army: Vec<u32> = w
            .combat_units(self.owner)
            .into_iter()
            .filter(|&id| id != commander)
            .collect();
        self.wave.retain(|id| army.contains(id));
        let hp_pct = |w: &World, id: u32| {
            w.entity(id)
                .map(|e| (e.hp * Fixed::from_int(100)).div(e.max_hp))
                .unwrap_or(Fixed::ZERO)
        };
        // Units given a move earlier this window are no longer idle.
        let is_idle = |w: &World, out: &[BotOrder], id: u32| {
            !out.iter()
                .any(|o| matches!(o, BotOrder::Move { ids, .. } if ids.contains(&id)))
                && w.entity(id)
                    .map(|e| matches!(e.order, Order::Idle))
                    .unwrap_or(false)
        };

        if self.skill >= 1 {
            // Badly damaged attackers pull out on their own.
            let hurt: Vec<u32> = self
                .wave
                .iter()
                .copied()
                .filter(|&id| hp_pct(w, id) < Fixed::from_int(25))
                .collect();
            if !hurt.is_empty() {
                order_move(&mut out, &hurt, staging, false);
                self.wave.retain(|id| !hurt.contains(id));
            }
            // A wave down to a third of its launch strength falls back to regroup.
            if !self.wave.is_empty() && self.wave.len() * 3 < self.wave_launch {
                let survivors = std::mem::take(&mut self.wave);
                order_move(&mut out, &survivors, staging, false);
            }
        }

        let home: Vec<u32> = army
            .iter()
            .copied()
            .filter(|id| !self.wave.contains(id))
            .collect();

        // Defence: the lowest-id enemy unit near the base, if any.
        let r2 = Fixed::from_int(DEFEND_RADIUS * DEFEND_RADIUS);
        let threat = w
            .entities
            .iter()
            .find(|e| {
                e.owner != self.owner
                    && !w.roster.units[e.def].is_structure
                    && Self::dist2(e.pos, base) <= r2
            })
            .map(|e| e.pos);

        if let Some(at) = threat {
            if !home.is_empty() {
                order_move(&mut out, &home, at, true);
            }
        } else if self.wave.is_empty()
            && home.len() >= self.wave_size()
            && let Some(dest) = self.wave_destination(w, &home, enemy)
        {
            // Launch the gathered army as one wave.
            order_move(&mut out, &home, dest, true);
            self.wave_target = dest;
            self.wave = home;
            self.wave_launch = self.wave.len();
            self.waves_sent += 1;
        } else {
            let idle_home: Vec<u32> = home
                .iter()
                .copied()
                .filter(|&id| is_idle(w, &out, id))
                .collect();
            if !idle_home.is_empty() {
                order_move(&mut out, &idle_home, staging, true);
            }
        }
        // A wave that reached its target moves on to the next one, or comes home.
        let idle_wave: Vec<u32> = self
            .wave
            .iter()
            .copied()
            .filter(|&id| is_idle(w, &out, id))
            .collect();
        if !idle_wave.is_empty() {
            let wave = self.wave.clone();
            match self.wave_destination(w, &wave, enemy) {
                Some(dest) => {
                    self.wave_target = dest;
                    order_move(&mut out, &idle_wave, dest, true);
                }
                None => {
                    let back = std::mem::take(&mut self.wave);
                    order_move(&mut out, &back, staging, true);
                }
            }
        }
        out
    }
}
