//! Fixed-orientation C&C broadcast auto-director (`--director` / `F` key):
//!
//! Designed for crystal-clear tactical readability on the flat 2.5D battlefield:
//! - **ZERO camera rotation:** Cyan is ALWAYS on the left (`-X`), Amber is
//!   ALWAYS on the right (`+X`), looking cleanly north (`Vec3::NEG_Z`) at a
//!   crisp ~52-degree C&C isometric pitch so viewers NEVER lose spatial bearing.
//! - **Strict combat-first priority:** live weapon fire, projectile impacts,
//!   and unit/structure/commander kills always outrank quiet Uplinks and parked
//!   armies, dynamically zooming (`320..560`) to keep both opposing armies and
//!   all weapon arcs cleanly inside the frame.
//! - **Periodic Full-Map Strategic Overview:** pulls smoothly out (`1100`) to
//!   show the entire `1400 × 920` battlefield, both bases, all 5 Uplinks, and
//!   every front at once before gliding back down into the fiercest clash.

use crate::planet::{HALF_X, HALF_Z, body_offset, entity_bevy_pos, on_surface, to_bevy};
use crate::{CameraRig, Playback, Tracking, place};
use bevy::prelude::*;
use vp_sim::sim::Order;

/// Live target for the secondary Multi-Panel Picture-in-Picture camera (`CAM 2`).
#[derive(Clone, Debug)]
pub struct SecondFront {
    pub focus: Vec3,
    pub dist: f32,
    pub label: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShotKind {
    FullMap,
    TeamBase(usize),
    TeamArmy(usize),
    Uplink(usize),
    Combat,
    Victory,
}

#[derive(Resource)]
pub struct DirectorState {
    initialized: bool,
    kind: ShotKind,
    dwell: f32,
    min_dwell: f32,
    last_team: Option<usize>,
    recent_pos: Vec<Vec2>,
    shot_count: u32,
    dolly_delta: f32,
    grace_announced: bool,
    /// Rolling recent weapon-fire, impact & kill heat `(world_pos, weight, age_secs)`.
    heat: Vec<(Vec3, f32, f32)>,
    /// Active smooth XZ pan transition.
    trans_from_pos: Vec2,
    trans_to_pos: Vec2,
    trans_from_dist: f32,
    trans_to_dist: f32,
    trans_from_pitch: f32,
    trans_to_pitch: f32,
    trans_arc_lift: f32,
    trans_t: f32,
    trans_dur: f32,
    /// Live tracked target position, zoom, and pitch.
    goal_pos: Vec2,
    goal_dist: f32,
    goal_pitch: f32,
    /// Subtle smooth broadcast-drone yaw sway around north (-Z), preserving left/right bearing.
    cur_yaw: f32,
    /// Smooth Picture-in-Picture secondary camera (`CAM 2`) tracking a second active front.
    pub second_front: Option<SecondFront>,
    pip_pos: Vec2,
    pip_dist: f32,
    pip_hold: f32,
}

impl Default for DirectorState {
    fn default() -> Self {
        Self {
            initialized: false,
            kind: ShotKind::FullMap,
            dwell: 0.0,
            min_dwell: 8.5,
            last_team: None,
            recent_pos: Vec::new(),
            shot_count: 0,
            dolly_delta: -18.0,
            grace_announced: false,
            heat: Vec::new(),
            trans_from_pos: Vec2::ZERO,
            trans_to_pos: Vec2::ZERO,
            trans_from_dist: 440.0,
            trans_to_dist: 440.0,
            trans_from_pitch: 0.90,
            trans_to_pitch: 0.90,
            trans_arc_lift: 0.0,
            trans_t: 1.0,
            trans_dur: 1.4,
            goal_pos: Vec2::ZERO,
            goal_dist: 440.0,
            goal_pitch: 0.90,
            cur_yaw: 0.0,
            second_front: None,
            pip_pos: Vec2::ZERO,
            pip_dist: 460.0,
            pip_hold: 0.0,
        }
    }
}

impl DirectorState {
    pub fn reset(&mut self) {
        self.initialized = false;
        self.grace_announced = false;
        self.recent_pos.clear();
        self.heat.clear();
        self.last_team = None;
        self.second_front = None;
        self.pip_hold = 0.0;
    }

    pub fn heat_entries(&self) -> &[(Vec3, f32, f32)] {
        &self.heat
    }

    fn begin_cut(&mut self, rig: &CameraRig, c: &Candidate, system_mode: bool) {
        let from_pos = Vec2::new(rig.focus.x, rig.focus.z);
        let to_pos = clamp_focus_mode(Vec2::new(c.pos.x, c.pos.z), c.dist, system_mode);
        let span = from_pos.distance(to_pos);
        let swoop = ((span - 140.0) / 900.0).clamp(0.0, 1.0);
        // Gentle altitude lift during long cross-map glides so the viewer sees
        // where the battle sits relative to the rest of the battlefield.
        let arc_lift = if swoop > 0.06 { swoop * 230.0 } else { 0.0 };
        let dur = (1.45 + swoop * 0.90).clamp(1.35, 2.35);

        self.kind = c.kind;
        self.dwell = 0.0;
        self.min_dwell = c.dwell;
        self.dolly_delta = match c.kind {
            ShotKind::FullMap | ShotKind::Victory => 45.0,
            ShotKind::Combat => -18.0,
            _ => -14.0,
        };
        if let Some(t) = c.team {
            self.last_team = Some(t);
        }
        self.recent_pos.push(to_pos);
        if self.recent_pos.len() > 3 {
            self.recent_pos.remove(0);
        }

        let entry_dist = (c.dist - self.dolly_delta * 0.5).max(300.0);
        self.trans_from_pos = from_pos;
        self.trans_to_pos = to_pos;
        self.trans_from_dist = rig.distance;
        self.trans_to_dist = entry_dist;
        self.trans_from_pitch = rig.pitch;
        self.trans_to_pitch = c.pitch;
        self.trans_arc_lift = arc_lift;
        self.trans_t = 0.0;
        self.trans_dur = dur;
        self.goal_pos = to_pos;
        self.goal_dist = c.dist;
        self.goal_pitch = c.pitch;
    }
}

struct Candidate {
    kind: ShotKind,
    pos: Vec3,
    dist: f32,
    pitch: f32,
    dwell: f32,
    team: Option<usize>,
    score: f32,
}

fn clamp_focus_mode(p: Vec2, dist: f32, system_mode: bool) -> Vec2 {
    if system_mode {
        return Vec2::new(p.x.clamp(-2400.0, 2400.0), p.y.clamp(-1800.0, 1800.0));
    }
    // Keep camera inside the playable battlefield; when zoomed way out for
    // FullMap, center near `(0, 0)` so edges stay cleanly framed.
    let margin_x = (dist * 0.45).min(HALF_X * 0.85);
    let margin_z = (dist * 0.28).min(HALF_Z * 0.85);
    let max_x = (HALF_X - margin_x).max(0.0);
    let max_z = (HALF_Z - margin_z).max(0.0);
    Vec2::new(p.x.clamp(-max_x, max_x), p.y.clamp(-max_z, max_z))
}

/// Find ALL active combat & siege zones (live fire, target locks, impacts, kills,
/// and opposing squads converging).
fn battle_candidates(
    pb: &Playback,
    tracking: &Tracking,
    heat: &[(Vec3, f32, f32)],
) -> Vec<Candidate> {
    let world = &pb.replayer.world;
    if world.in_grace() {
        return Vec::new();
    }
    let frac = pb.acc.clamp(0.0, 1.0);
    // `(pos, weight, is_cmd, has_real_fire)`
    let mut seeds: Vec<(Vec3, f32, bool, bool)> = Vec::new();

    // 0. High-drama strategic events (Nukes, Drop Pods, Impulse Planet-Smash, Solaris Beam)
    let sys = world.system_mode;
    for n in &world.nukes {
        let p = entity_bevy_pos(n.target_body, n.to, sys);
        seeds.push((p, 48.0, true, true));
    }
    for dp in &world.drop_pods {
        let p = entity_bevy_pos(dp.target_body, dp.to, sys);
        seeds.push((p, 26.0, false, true));
    }
    if let Some(smash) = &world.planet_smash {
        let p = body_offset(smash.target_body, sys);
        seeds.push((p, 80.0, true, true));
    }
    if let Some(laser) = &world.annihilaser {
        let p = body_offset(laser.target_body, sys);
        seeds.push((p, 80.0, true, true));
    }

    // 1. Live firing & target-locked units
    for e in &world.entities {
        let def = &world.roster.units[e.def];
        if def.weapons.is_empty() {
            continue;
        }
        let Some(tid) = e.target else { continue };
        let (Some(ta), Some(tb)) = (tracking.0.get(&e.id), tracking.0.get(&tid)) else {
            continue;
        };
        let pa = place(ta, frac);
        let pb_pos = place(tb, frac);
        let is_cmd = def.is_commander
            || world
                .entity(tid)
                .is_some_and(|te| world.roster.units[te.def].is_commander);
        let w = if is_cmd {
            16.0
        } else if def.tier >= 2 {
            4.2
        } else {
            2.0
        };
        seeds.push(((pa + pb_pos) * 0.5, w, is_cmd, true));
    }

    // 2. Rolling recent shot, impact & kill heat
    for &(hp, hw, age) in heat {
        let decay = (1.0 - age / 6.0).clamp(0.0, 1.0);
        if decay > 0.08 {
            seeds.push((hp, hw * decay, false, true));
        }
    }

    // 3. Imminent clashes (fallback right before first volley)
    let mut mobile_by_team: [Vec<Vec3>; 2] = [Vec::new(), Vec::new()];
    for e in &world.entities {
        let def = &world.roster.units[e.def];
        if def.is_structure || def.is_fabber {
            continue;
        }
        if let Some(t) = tracking.0.get(&e.id) {
            mobile_by_team[t.owner % 2].push(place(t, frac));
        }
    }
    for u in &world.uplinks {
        let upos = entity_bevy_pos(u.body, u.pos, sys);
        let n0 = mobile_by_team[0]
            .iter()
            .filter(|p| p.distance_squared(upos) <= 185.0 * 185.0)
            .count();
        let n1 = mobile_by_team[1]
            .iter()
            .filter(|p| p.distance_squared(upos) <= 185.0 * 185.0)
            .count();
        if n0 >= 2 && n1 >= 2 {
            let cap = (n0.min(n1) * 2).min(24) as f32;
            seeds.push((upos, cap * 0.45, false, false));
        }
    }
    let step0 = (mobile_by_team[0].len() / 40).max(1);
    let step1 = (mobile_by_team[1].len() / 40).max(1);
    for p0 in mobile_by_team[0].iter().step_by(step0) {
        for p1 in mobile_by_team[1].iter().step_by(step1) {
            if p0.distance_squared(*p1) <= 170.0 * 170.0 {
                seeds.push(((*p0 + *p1) * 0.5, 0.8, false, false));
                break;
            }
        }
    }

    if seeds.is_empty() {
        return Vec::new();
    }

    let mut zones: Vec<Candidate> = Vec::new();
    let mut used = vec![false; seeds.len()];
    let mut order: Vec<usize> = (0..seeds.len()).collect();
    order.sort_by(|&a, &b| {
        seeds[b]
            .3
            .cmp(&seeds[a].3)
            .then_with(|| seeds[b].1.total_cmp(&seeds[a].1))
    });

    for idx in order {
        if used[idx] {
            continue;
        }
        let seed_pos = seeds[idx].0;
        let mut sum = Vec3::ZERO;
        let mut wsum = 0.0f32;
        let mut fire_wsum = 0.0f32;
        let mut count = 0usize;
        let mut has_cmd = false;
        for (j, &(p, w, cmd, is_fire)) in seeds.iter().enumerate() {
            if p.distance_squared(seed_pos) <= 210.0 * 210.0 {
                used[j] = true;
                sum += p * w;
                wsum += w;
                if is_fire {
                    fire_wsum += w;
                }
                count += 1;
                has_cmd |= cmd;
            }
        }
        if count < 2 && !has_cmd && fire_wsum < 6.0 {
            continue;
        }
        let center = on_surface(sum / wsum.max(1.0), 0.0);
        let mut team_cnt = [0usize; 2];
        let mut max_dx = 0.0f32;
        let mut max_dz = 0.0f32;
        for t in tracking.0.values() {
            let p = place(t, frac);
            let dx = (p.x - center.x).abs();
            let dz = (p.z - center.z).abs();
            if dx <= 240.0 && dz <= 185.0 {
                team_cnt[t.owner % 2] += 1;
                max_dx = max_dx.max(dx);
                max_dz = max_dz.max(dz);
            }
        }
        let total_here = team_cnt[0] + team_cnt[1];
        let both_present = team_cnt[0] >= 1 && team_cnt[1] >= 1;
        if fire_wsum < 5.0 && !both_present && !has_cmd {
            continue;
        }

        let near_uplink = world
            .uplinks
            .iter()
            .any(|u| entity_bevy_pos(u.body, u.pos, world.system_mode).distance(center) <= 170.0);

        // Fit opposing armies closely with cinematic 3/4 RTS framing so animated units & VFX shine!
        let span = (max_dx * 0.80).max(max_dz * 1.20);
        let dist = (span * 0.95 + 175.0).clamp(200.0, 360.0);
        let bystander_bonus = (total_here as f32).min(55.0) * 0.65;
        let base = if fire_wsum >= 5.0 { 420.0 } else { 290.0 };
        let score = base
            + fire_wsum.min(180.0) * 4.5
            + (wsum - fire_wsum).min(40.0) * 1.5
            + bystander_bonus
            + if both_present { 45.0 } else { 0.0 }
            + if near_uplink && fire_wsum >= 5.0 {
                30.0
            } else {
                0.0
            }
            + if has_cmd { 120.0 } else { 0.0 };

        zones.push(Candidate {
            kind: ShotKind::Combat,
            pos: center,
            dist,
            pitch: 0.72,
            dwell: if fire_wsum >= 25.0 || has_cmd {
                12.5
            } else {
                10.0
            },
            team: None,
            score,
        });
    }
    zones.sort_by(|a, b| b.score.total_cmp(&a.score));
    zones
}

fn uplink_candidates(pb: &Playback, tracking: &Tracking) -> Vec<Candidate> {
    let world = &pb.replayer.world;
    if world.in_grace() {
        return Vec::new();
    }
    let frac = pb.acc.clamp(0.0, 1.0);
    let mut out = Vec::new();
    for (idx, u) in world.uplinks.iter().enumerate() {
        let upos = entity_bevy_pos(u.body, u.pos, world.system_mode);
        let ctrl = u.control.to_f64().abs() as f32;
        let mut near = [0usize; 2];
        let mut unit_sum = Vec3::ZERO;
        for e in &world.entities {
            if let Some(t) = tracking.0.get(&e.id) {
                let p = place(t, frac);
                if p.distance_squared(upos) <= 185.0 * 185.0 {
                    near[t.owner % 2] += 1;
                    unit_sum += p;
                }
            }
        }
        let total = near[0] + near[1];
        let contested = near[0] >= 2 && near[1] >= 2;
        let capturing = ctrl > 1.0 && ctrl < 99.0;
        if !contested && !capturing && total < 12 {
            continue;
        }
        let score = if contested {
            (225.0 + (total as f32).min(45.0) * 1.6 + if capturing { 25.0 } else { 0.0 })
                .min(310.0)
        } else if capturing {
            (135.0 + (total as f32).min(30.0) * 1.5).min(185.0)
        } else {
            (75.0 + (total as f32).min(25.0) * 1.0).min(105.0)
        };
        let dom = if near[0] >= near[1] { 0 } else { 1 };
        let squad_mid = unit_sum / total.max(1) as f32;
        let center = on_surface(upos * 0.55 + squad_mid * 0.45, 0.0);
        let dist = (220.0 + (total as f32).sqrt() * 8.0).clamp(225.0, 325.0);
        out.push(Candidate {
            kind: ShotKind::Uplink(idx),
            pos: center,
            dist,
            pitch: 0.74,
            dwell: if contested { 10.0 } else { 7.0 },
            team: Some(dom),
            score,
        });
    }
    out
}

fn base_candidate(pb: &Playback, tracking: &Tracking, team: usize) -> Option<Candidate> {
    let world = &pb.replayer.world;
    let frac = pb.acc.clamp(0.0, 1.0);
    let home = to_bevy(world.map.starts[team % 2]);

    let mut sum = Vec3::ZERO;
    let mut wsum = 0.0f32;
    let mut active_facs = 0usize;
    let mut t2_facs = 0usize;
    let mut structs_near = 0usize;

    for e in &world.entities {
        if e.owner.0 as usize != team {
            continue;
        }
        let Some(t) = tracking.0.get(&e.id) else {
            continue;
        };
        let p = place(t, frac);
        if p.distance(home) > 220.0 {
            continue;
        }
        let def = &world.roster.units[e.def];
        let w = if def.is_factory && !e.under_construction {
            structs_near += 1;
            if !e.queue.is_empty() {
                active_facs += 1;
                if def.tier >= 2 {
                    t2_facs += 1;
                    9.0
                } else {
                    5.5
                }
            } else {
                2.5
            }
        } else if def.is_commander {
            4.5
        } else if def.is_structure {
            structs_near += 1;
            1.2
        } else {
            0.7
        };
        sum += p * w;
        wsum += w;
    }

    let center = if wsum > 0.0 {
        on_surface(sum / wsum, 0.0)
    } else {
        on_surface(home, 0.0)
    };
    let dist = (225.0 + structs_near as f32 * 1.1).clamp(235.0, 315.0);
    let activity = active_facs as f32 * 10.0 + t2_facs as f32 * 18.0 + structs_near as f32 * 0.8;
    let score = if world.in_grace() {
        125.0 + activity
    } else {
        45.0 + activity * 0.4
    };
    Some(Candidate {
        kind: ShotKind::TeamBase(team),
        pos: center,
        dist,
        pitch: 0.74,
        dwell: if world.in_grace() { 7.5 } else { 7.0 },
        team: Some(team),
        score,
    })
}

fn army_candidate(pb: &Playback, tracking: &Tracking, team: usize) -> Option<Candidate> {
    let world = &pb.replayer.world;
    let frac = pb.acc.clamp(0.0, 1.0);
    let home = to_bevy(world.map.starts[team % 2]);
    let mut mobile: Vec<(Vec3, f32)> = Vec::new();
    for e in &world.entities {
        let def = &world.roster.units[e.def];
        if e.owner.0 as usize != team || def.is_structure || def.is_commander || def.is_fabber {
            continue;
        }
        if let Some(t) = tracking.0.get(&e.id) {
            let p = place(t, frac);
            if p.distance(home) >= 95.0 {
                let tier_w = if def.tier >= 2 { 2.0 } else { 1.0 };
                let move_w = match e.order {
                    Order::AttackMove(_) | Order::Attack(_) => 2.0,
                    Order::MoveTo(_) => 1.4,
                    _ => 0.25,
                };
                mobile.push((p, tier_w * move_w));
            }
        }
    }
    if mobile.len() < 6 {
        return None;
    }
    let mut best: Option<(Vec3, usize, f32)> = None;
    for &(seed, _) in &mobile {
        let mut sum = Vec3::ZERO;
        let mut wsum = 0.0f32;
        let mut count = 0usize;
        for &(p, w) in &mobile {
            if p.distance_squared(seed) <= 170.0 * 170.0 {
                sum += p * w;
                wsum += w;
                count += 1;
            }
        }
        if count >= 6 {
            let center = on_surface(sum / wsum.max(1.0), 0.0);
            let score = (95.0 + wsum.min(45.0) * 1.4 + center.distance(home).min(900.0) * 0.03)
                .min(185.0);
            if best.is_none_or(|b| score > b.2) {
                best = Some((center, count, score));
            }
        }
    }
    let (pos, count, score) = best?;
    let dist = (225.0 + (count as f32).sqrt() * 9.0).clamp(235.0, 325.0);
    Some(Candidate {
        kind: ShotKind::TeamArmy(team),
        pos,
        dist,
        pitch: 0.90,
        dwell: 8.5,
        team: Some(team),
        score,
    })
}

/// Full-battlefield strategic overview: frames the entire `1400 × 920` arena
/// (or the entire 4-planet Solar System in `--system` mode) at once!
fn full_map_candidate(system_mode: bool) -> Candidate {
    if system_mode {
        Candidate {
            kind: ShotKind::FullMap,
            pos: Vec3::ZERO,
            dist: 3400.0,
            pitch: 1.08,
            dwell: 7.0,
            team: None,
            score: 265.0,
        }
    } else {
        Candidate {
            kind: ShotKind::FullMap,
            pos: on_surface(Vec3::ZERO, 0.0),
            dist: 1060.0,
            pitch: 1.06,
            dwell: 6.5,
            team: None,
            score: 255.0,
        }
    }
}

fn live_shot_update(
    dir_state: &DirectorState,
    pb: &Playback,
    tracking: &Tracking,
    battles: &[Candidate],
) -> Option<(Vec2, Option<f32>)> {
    let world = &pb.replayer.world;
    match dir_state.kind {
        ShotKind::Combat => battles
            .iter()
            .filter(|b| Vec2::new(b.pos.x, b.pos.z).distance(dir_state.goal_pos) < 260.0)
            .max_by(|a, b| a.score.total_cmp(&b.score))
            .map(|b| (Vec2::new(b.pos.x, b.pos.z), Some(b.dist))),
        ShotKind::Uplink(uidx) => world.uplinks.get(uidx).map(|u| {
            let upos = to_bevy(u.pos);
            (Vec2::new(upos.x, upos.z), None)
        }),
        ShotKind::TeamBase(team) => {
            base_candidate(pb, tracking, team).map(|c| (Vec2::new(c.pos.x, c.pos.z), None))
        }
        ShotKind::TeamArmy(team) => army_candidate(pb, tracking, team).and_then(|c| {
            let p = Vec2::new(c.pos.x, c.pos.z);
            (p.distance(dir_state.goal_pos) < 280.0).then_some((p, None))
        }),
        _ => None,
    }
}

fn choose_next_shot(
    dir_state: &DirectorState,
    pb: &Playback,
    tracking: &Tracking,
    battles: &[Candidate],
) -> Candidate {
    let mut cands: Vec<Candidate> = Vec::new();
    for b in battles {
        cands.push(Candidate {
            kind: b.kind,
            pos: b.pos,
            dist: b.dist,
            pitch: b.pitch,
            dwell: b.dwell,
            team: b.team,
            score: b.score,
        });
    }
    cands.extend(uplink_candidates(pb, tracking));
    for team in [0, 1] {
        if let Some(a) = army_candidate(pb, tracking, team) {
            cands.push(a);
        }
        if let Some(b) = base_candidate(pb, tracking, team) {
            cands.push(b);
        }
    }
    if dir_state.shot_count % 4 == 3 && !pb.replayer.world.in_grace() {
        cands.push(full_map_candidate(pb.replayer.world.system_mode));
    }

    for c in &mut cands {
        let p2 = Vec2::new(c.pos.x, c.pos.z);
        if let (Some(lt), Some(ct)) = (dir_state.last_team, c.team) {
            if ct != lt {
                c.score += 24.0;
            } else {
                c.score -= 16.0;
            }
        }
        for (i, &prev) in dir_state.recent_pos.iter().enumerate() {
            if p2.distance(prev) < 160.0 {
                c.score -= (i + 1) as f32 * 24.0;
            }
        }
    }

    cands
        .into_iter()
        .max_by(|a, b| a.score.total_cmp(&b.score))
        .unwrap_or_else(|| full_map_candidate(pb.replayer.world.system_mode))
}

/// Feed live fired shots, projectile impacts, and unit/structure/commander kills
/// into the director's rolling combat heatmap.
pub fn record_heat(
    mut dir_state: ResMut<DirectorState>,
    fired: Res<crate::fire::Fired>,
    impacts: Res<crate::fire::Impacts>,
    mut death_vis: ResMut<crate::details::DeathVisuals>,
) {
    for f in &fired.0 {
        let mid = (f.from + f.to) * 0.5;
        dir_state.heat.push((mid, 2.0, 0.0));
    }
    for &(pos, _, splash) in &impacts.0 {
        let w = 2.5 + splash.min(12.0) * 0.45;
        dir_state.heat.push((pos, w, 0.0));
    }
    for (pos, w) in death_vis.recent_deaths.drain(..) {
        dir_state.heat.push((pos, w, 0.0));
    }
    if dir_state.heat.len() > 900 {
        let drop = dir_state.heat.len() - 900;
        dir_state.heat.drain(0..drop);
    }
}

/// Update `rig` along the fixed-orientation flat C&C broadcast camera.
pub fn step(
    rig: &mut CameraRig,
    dir_state: &mut DirectorState,
    pb: &Playback,
    tracking: &Tracking,
    dt: f32,
) {
    let world = &pb.replayer.world;
    let sys = world.system_mode;

    for (_, _, age) in &mut dir_state.heat {
        *age += dt;
    }
    dir_state.heat.retain(|(_, _, age)| *age < 6.0);

    // Keep Cyan always on the left and Amber always on the right, with a subtle
    // cinematic broadcast-drone yaw drift (+-3.7 deg) on close combat/base shots!
    let target_yaw = if dir_state.kind == ShotKind::FullMap || sys {
        0.0
    } else {
        (dir_state.dwell * 0.24 + dir_state.shot_count as f32 * 1.1).sin() * 0.065
    };
    dir_state.cur_yaw += (target_yaw - dir_state.cur_yaw) * (dt * 1.4).min(1.0);
    rig.forward = Quat::from_rotation_y(dir_state.cur_yaw) * Vec3::NEG_Z;

    if !dir_state.initialized {
        dir_state.initialized = true;
        // Start with a clean panoramic establishing shot of the whole battlefield,
        // or Cyan's established base during Build Phase.
        let start = if sys {
            full_map_candidate(true)
        } else if world.in_grace() {
            base_candidate(pb, tracking, 0).unwrap_or_else(|| full_map_candidate(false))
        } else {
            full_map_candidate(false)
        };
        let p2 = clamp_focus_mode(Vec2::new(start.pos.x, start.pos.z), start.dist, sys);
        rig.focus = if sys {
            Vec3::new(p2.x, 0.0, p2.y)
        } else {
            on_surface(Vec3::new(p2.x, 0.0, p2.y), 0.0)
        };
        rig.distance = start.dist;
        rig.pitch = start.pitch;
        dir_state.kind = start.kind;
        dir_state.dwell = 0.0;
        dir_state.min_dwell = start.dwell;
        dir_state.last_team = start.team;
        dir_state.recent_pos.push(p2);
        dir_state.dolly_delta = -14.0;
        dir_state.goal_pos = p2;
        dir_state.goal_dist = start.dist;
        dir_state.goal_pitch = start.pitch;
        dir_state.trans_t = 1.0;
    }

    dir_state.dwell += dt;
    let battles = battle_candidates(pb, tracking, &dir_state.heat);

    // 1. Victory finale: frame the climactic ongoing battle / Commander Kill first!
    if pb.replayer.done() && dir_state.kind != ShotKind::Victory {
        let spot = battles
            .first()
            .map(|b| Candidate {
                kind: ShotKind::Victory,
                pos: b.pos,
                dist: (b.dist + 55.0).clamp(420.0, 620.0),
                pitch: 0.94,
                dwell: 99.0,
                team: b.team,
                score: 999.0,
            })
            .unwrap_or_else(|| Candidate {
                kind: ShotKind::Victory,
                pos: Vec3::ZERO,
                dist: if sys { 2900.0 } else { 980.0 },
                pitch: 1.04,
                dwell: 99.0,
                team: None,
                score: 999.0,
            });
        dir_state.begin_cut(rig, &spot, sys);
    }

    let border_just_dropped =
        !world.in_grace() && !dir_state.grace_announced && world.tick >= vp_sim::GRACE_TICKS;
    if border_just_dropped {
        dir_state.grace_announced = true;
    }

    let active_local_battle = dir_state.kind == ShotKind::Combat
        && battles.iter().any(|b| {
            Vec2::new(b.pos.x, b.pos.z).distance(dir_state.goal_pos) < 260.0 && b.score >= 440.0
        });
    let hottest_battle = battles.first().map(|b| b.score).unwrap_or(0.0);
    let effective_dwell = if active_local_battle {
        (dir_state.min_dwell + 4.0).min(16.0)
    } else if dir_state.kind == ShotKind::Combat && hottest_battle >= 440.0 {
        4.5
    } else {
        dir_state.min_dwell
    };

    let urgent_battle = hottest_battle >= 440.0
        && dir_state.kind != ShotKind::Combat
        && dir_state.dwell >= 3.0;
    let time_to_cut = dir_state.dwell >= effective_dwell && dir_state.kind != ShotKind::Victory;

    if urgent_battle || border_just_dropped || time_to_cut {
        dir_state.shot_count += 1;
        let next = if border_just_dropped {
            full_map_candidate(sys)
        } else {
            choose_next_shot(dir_state, pb, tracking, &battles)
        };
        dir_state.begin_cut(rig, &next, sys);
    }

    // 2. Track live hotspot center & zoom smoothly
    if let Some((live_pos, opt_dist)) = live_shot_update(dir_state, pb, tracking, &battles) {
        let d = opt_dist.unwrap_or(dir_state.goal_dist);
        let clamped = clamp_focus_mode(live_pos, d, sys);
        dir_state.goal_pos = clamped;
        dir_state.trans_to_pos = clamped;
        if let Some(nd) = opt_dist {
            dir_state.goal_dist = nd;
        }
    }

    // 3. Smooth quintic XZ pan transition OR calm steady spring-damped tracking
    if dir_state.trans_t < 1.0 {
        dir_state.trans_t = (dir_state.trans_t + dt / dir_state.trans_dur).min(1.0);
        let t = dir_state.trans_t;
        let s = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
        let p = dir_state.trans_from_pos.lerp(dir_state.trans_to_pos, s);
        rig.focus = if sys {
            Vec3::new(p.x, 0.0, p.y)
        } else {
            on_surface(Vec3::new(p.x, 0.0, p.y), 0.0)
        };
        let base_dist =
            dir_state.trans_from_dist + (dir_state.trans_to_dist - dir_state.trans_from_dist) * s;
        let arc = (std::f32::consts::PI * s).sin() * dir_state.trans_arc_lift;
        rig.distance = base_dist + arc;
        let base_pitch = dir_state.trans_from_pitch
            + (dir_state.trans_to_pitch - dir_state.trans_from_pitch) * s;
        rig.pitch = base_pitch.clamp(0.60, 1.15);
    } else {
        let cur = Vec2::new(rig.focus.x, rig.focus.z);
        let k_pos = (dt * 2.2).min(1.0);
        let next = cur.lerp(dir_state.goal_pos, k_pos);
        rig.focus = if sys {
            Vec3::new(next.x, 0.0, next.y)
        } else {
            on_surface(Vec3::new(next.x, 0.0, next.y), 0.0)
        };

        let frac_d = ((dir_state.dwell - dir_state.trans_dur)
            / (dir_state.min_dwell - dir_state.trans_dur).max(2.0))
            .clamp(0.0, 1.0);
        let smooth_frac = frac_d * frac_d * (3.0 - 2.0 * frac_d);
        let max_d = if sys { 3600.0 } else { 1180.0 };
        let target_dist = (dir_state.goal_dist + dir_state.dolly_delta * (smooth_frac - 0.5))
            .clamp(300.0, max_d);
        let target_pitch = dir_state.goal_pitch.clamp(0.60, 1.15);

        let k_cam = (dt * 1.6).min(1.0);
        rig.distance += (target_dist - rig.distance) * k_cam;
        rig.pitch += (target_pitch - rig.pitch) * k_cam;
    }

    // 4. Multi-Panel Picture-in-Picture (`CAM 2`): track the #2 hottest distinct
    // front (or another active planet / inbound nuke / drop-pod drop) smoothly!
    let cam1_xz = Vec2::new(rig.focus.x, rig.focus.z);
    let mut picked: Option<(Vec2, f32, String)> = None;
    if let Some(n) = world.nukes.first() {
        let p = entity_bevy_pos(n.target_body, n.to, sys);
        let p2 = Vec2::new(p.x, p.z);
        if p2.distance(cam1_xz) > 260.0 {
            picked = Some((p2, 460.0, "CAM 2 | NUKE TARGET".into()));
        }
    }
    if picked.is_none()
        && let Some(dp) = world.drop_pods.first()
    {
        let p = entity_bevy_pos(dp.target_body, dp.to, sys);
        let p2 = Vec2::new(p.x, p.z);
        if p2.distance(cam1_xz) > 260.0 {
            picked = Some((p2, 420.0, "CAM 2 | DROP PODS".into()));
        }
    }
    if picked.is_none() {
        // Find hottest battle distinct from Cam 1 (at least 360u away)
        if let Some(b2) = battles.iter().find(|b| {
            b.score >= 300.0 && Vec2::new(b.pos.x, b.pos.z).distance(cam1_xz) >= 360.0
        }) {
            let p2 = clamp_focus_mode(Vec2::new(b2.pos.x, b2.pos.z), b2.dist, sys);
            let label = if sys {
                let mut best_b = "FRONT 2";
                let mut best_d = f32::MAX;
                for body in &world.bodies {
                    let off = body_offset(body.id, true);
                    let d = p2.distance(Vec2::new(off.x, off.z));
                    if d < best_d {
                        best_d = d;
                        best_b = body.name;
                    }
                }
                format!("CAM 2 | {}", best_b.to_uppercase())
            } else if p2.y < -120.0 {
                "CAM 2 | NORTH FLANK".into()
            } else if p2.y > 120.0 {
                "CAM 2 | SOUTH FLANK".into()
            } else if p2.x < -220.0 {
                "CAM 2 | CYAN BASE".into()
            } else if p2.x > 220.0 {
                "CAM 2 | AMBER BASE".into()
            } else {
                "CAM 2 | SECOND FRONT".into()
            };
            picked = Some((p2, b2.dist.clamp(380.0, 520.0), label));
        }
    }
    if picked.is_none() && sys {
        // In Solar System mode, keep Cam 2 watching Forge Moon or the opposing homeworld!
        let moon_off = body_offset(2, true);
        let moon_xz = Vec2::new(moon_off.x, moon_off.z);
        if moon_xz.distance(cam1_xz) > 600.0 {
            picked = Some((moon_xz, 760.0, "CAM 2 | FORGE MOON".into()));
        } else {
            let h1 = body_offset(1, true);
            picked = Some((Vec2::new(h1.x, h1.z), 680.0, "CAM 2 | HELIOS PRIME".into()));
        }
    }

    if let Some((target_p2, target_d, label)) = picked {
        if dir_state.second_front.is_none() {
            dir_state.pip_pos = target_p2;
            dir_state.pip_dist = target_d;
        } else {
            let kp = (dt * 2.4).min(1.0);
            dir_state.pip_pos = dir_state.pip_pos.lerp(target_p2, kp);
            dir_state.pip_dist += (target_d - dir_state.pip_dist) * kp;
        }
        dir_state.pip_hold = 4.5;
        let focus = if sys {
            Vec3::new(dir_state.pip_pos.x, 0.0, dir_state.pip_pos.y)
        } else {
            on_surface(Vec3::new(dir_state.pip_pos.x, 0.0, dir_state.pip_pos.y), 0.0)
        };
        dir_state.second_front = Some(SecondFront {
            focus,
            dist: dir_state.pip_dist,
            label,
        });
    } else if dir_state.pip_hold > 0.0 {
        dir_state.pip_hold = (dir_state.pip_hold - dt).max(0.0);
        if dir_state.pip_hold <= 0.0 {
            dir_state.second_front = None;
        }
    }
}
