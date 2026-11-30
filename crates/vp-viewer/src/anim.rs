//! Unit animation as the source game drives it. Each unit spec names an
//! animation tree (`model.animtree`, under `anim/anim_trees/`) and the clips
//! its nodes play (`model.animations`). A tree picks clips from the unit's
//! state (`unit_state`: being built or living), crossfades walk and idle
//! (`walk`, `fly`), and steps through sequences such as a factory's
//! build start, loop and end on conditions (`is_moving`, `has_build_target`,
//! `anim_complete`, ...). Its `skeleton_controls` turn the turret and pitch
//! bones toward the target (`procedural_aim`) and kick recoil bones back
//! when a weapon fires (`recoil`).
//!
//! The state comes from the replay: moving from the tracked positions, the
//! build target from the unit's order (a fabber in reach of a foundation, a
//! factory with a queue), firing from its target and this frame's shots.
//! The trees' aim poses (`aim_blend`) are not blended in; the procedural aim
//! carries the turning.

use crate::skin::{ModelLook, Rig};
use crate::{Playback, Tracking};
use bevy::animation::{AnimationClip, AnimationPlayer, RepeatAnimation};
use bevy::prelude::*;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use vp_sim::sim::Order;

// ---- specs ---------------------------------------------------------------

pub(crate) fn read_json(_rel: &str) -> Option<Value> {
    None
}

fn merge(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                merge(b.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (b, o) => *b = o.clone(),
    }
}

/// A unit spec with every `base_spec` above it merged in.
fn spec(rel: &str, depth: usize) -> Option<Value> {
    let own = read_json(rel)?;
    match own["base_spec"].as_str() {
        Some(base) if depth < 16 => {
            let mut v = spec(base, depth + 1).unwrap_or(Value::Null);
            merge(&mut v, &own);
            Some(v)
        }
        _ => Some(own),
    }
}

/// `units/<id>/<name>.json` for a roster id such as `land/bot_factory`.
pub fn spec_for(id: &str) -> Option<Value> {
    let name = id.rsplit('/').next()?;
    spec(&format!("units/{id}/{name}.json"), 0)
}

/// A clip name reduced to compare across the specs' and files' spellings:
/// `build_start_1`, `anim_buildStart01` and `buildStart1` all read `buildstart1`.
fn norm(name: &str) -> String {
    let lower = name.to_ascii_lowercase().replace('_', "");
    let lower = lower.strip_prefix("anim").unwrap_or(&lower).to_string();
    // drop leading zeros of trailing digit runs
    let mut out = String::new();
    let mut digits = String::new();
    for c in lower.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else {
            out.push_str(&digits);
            digits.clear();
            out.push(c);
        }
    }
    let trimmed = digits.trim_start_matches('0');
    out.push_str(if trimmed.is_empty() && !digits.is_empty() {
        "0"
    } else {
        trimmed
    });
    out
}

// ---- trees ---------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum Func {
    Moving,
    NotMoving,
    Complete,
    Build,
    NoBuild,
    NoBuildComplete,
    Firing,
    True,
    False,
}

impl Func {
    fn parse(s: &str) -> Func {
        match s {
            "is_moving" => Func::Moving,
            "not_moving" => Func::NotMoving,
            "anim_complete" => Func::Complete,
            "has_build_target" => Func::Build,
            "no_build_target" => Func::NoBuild,
            "no_build_target_and_anim_complete" => Func::NoBuildComplete,
            "is_firing" | "fired0" | "fired1" => Func::Firing,
            "true_func" | "has_energy" | "not_attached" => Func::True,
            _ => Func::False,
        }
    }
}

enum Node {
    Bind,
    Play {
        clip: usize,
        looping: bool,
        scale: bool,
    },
    /// `walk` and `fly`: the moving child while moving, else the idle one.
    Walk {
        idle: Box<Node>,
        moving: Box<Node>,
    },
    Toggle {
        func: Func,
        on: Box<Node>,
        off: Box<Node>,
    },
    Seq {
        id: usize,
        entries: Vec<Entry>,
        seek: Option<(Func, usize, usize)>,
    },
}

struct Entry {
    node: Node,
    next: Vec<(Func, usize, f32)>,
}

struct Parser<'a> {
    clips: &'a [String],
    named: HashMap<String, String>,
    next_id: usize,
}

impl Parser<'_> {
    /// The model's clip for an anim name: the spec's file for it, else the
    /// clip whose name matches.
    fn clip(&self, anim: &str) -> Option<usize> {
        let want = self.named.get(anim).cloned().unwrap_or_else(|| norm(anim));
        let names: Vec<String> = self.clips.iter().map(|c| norm(c)).collect();
        names
            .iter()
            .position(|n| *n == want)
            .or_else(|| names.iter().position(|n| n.starts_with(&want)))
    }

    fn node(&mut self, v: &Value, scale: bool) -> Node {
        match v["type"].as_str().unwrap_or("") {
            "playback" => match v["anim_name"].as_str().and_then(|a| self.clip(a)) {
                Some(clip) => Node::Play {
                    clip,
                    looping: v["looping"].as_bool().unwrap_or(true),
                    scale,
                },
                None => Node::Bind,
            },
            "walk" => Node::Walk {
                idle: Box::new(self.node(&v["node_idle"], false)),
                moving: Box::new(self.node(&v["node_walk"], true)),
            },
            "fly" => Node::Walk {
                idle: Box::new(self.node(&v["node_idle"], false)),
                moving: Box::new(self.node(&v["node_fly"], false)),
            },
            "aim_blend" => self.node(&v["child"], scale),
            "toggle" => Node::Toggle {
                func: Func::parse(v["func"].as_str().unwrap_or("")),
                on: Box::new(self.node(&v["node_0"], scale)),
                off: Box::new(self.node(&v["node_1"], scale)),
            },
            "slotted_build_target" => match v["slots"].get(0) {
                Some(slot) => self.node(slot, scale),
                None => Node::Bind,
            },
            "sequence" => {
                let list = v["entries"].as_array().cloned().unwrap_or_default();
                let names: Vec<&str> = list
                    .iter()
                    .map(|e| e["name"].as_str().unwrap_or(""))
                    .collect();
                let index = |n: &str| names.iter().position(|x| *x == n);
                let entries = list
                    .iter()
                    .map(|e| Entry {
                        node: self.node(
                            &e["node"],
                            e["scale_to_move_speed"].as_bool().unwrap_or(false),
                        ),
                        next: e["transitions"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|t| {
                                let f = &t["transition_forward"];
                                Some((
                                    Func::parse(f["func"].as_str()?),
                                    index(f["target"].as_str()?)?,
                                    f["duration"].as_f64().unwrap_or(0.15) as f32,
                                ))
                            })
                            .collect(),
                    })
                    .collect();
                let s = &v["transition_seek"];
                let seek = match (
                    s["func"].as_str(),
                    s["true_target"].as_str(),
                    s["false_target"].as_str(),
                ) {
                    (Some(f), Some(t), Some(e)) => {
                        Some((Func::parse(f), index(t).unwrap_or(0), index(e).unwrap_or(0)))
                    }
                    _ => None,
                };
                self.next_id += 1;
                Node::Seq {
                    id: self.next_id,
                    entries,
                    seek,
                }
            }
            _ => Node::Bind,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum When {
    Always,
    /// The source's `is_active`: aiming at something.
    Active,
    NotBeingBuilt,
}

struct Aim {
    bone: String,
    /// The bone's own axis it turns about: Z for yaw, X for pitch.
    axis: Vec3,
    when: When,
}

struct Recoil {
    bone: String,
    dist: f32,
    restore: f32,
}

/// What drives one model: its tree's living and being-built nodes, the
/// clip it dies with, its walk speed and skeleton controls.
pub struct UnitAnim {
    living: Node,
    being_built: Node,
    pub death: Option<usize>,
    walk_speed: f32,
    aims: Vec<Aim>,
    recoils: Vec<Recoil>,
}

impl UnitAnim {
    fn load(id: &str, clips: &[String]) -> Option<UnitAnim> {
        let spec = spec_for(id)?;
        let model = &spec["model"];
        let named = model["animations"]
            .as_object()
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| {
                        let stem = v.as_str()?.rsplit('/').next()?.trim_end_matches(".glb");
                        let clip = stem.find("_anim").map_or(stem, |i| &stem[i + 1..]);
                        Some((k.clone(), norm(clip)))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let tree = model["animtree"]
            .as_str()
            .and_then(read_json)
            .unwrap_or(Value::Null);
        let mut p = Parser {
            clips,
            named,
            next_id: 0,
        };
        let root = &tree["blend_root"];
        let (living, being_built, death) = if root["type"] == "unit_state" {
            let dead = match p.node(&root["nodes"]["dead"], false) {
                Node::Play { clip, .. } => Some(clip),
                _ => None,
            };
            (
                p.node(&root["nodes"]["living"], false),
                p.node(&root["nodes"]["being_built"], false),
                dead,
            )
        } else {
            (p.node(root, false), Node::Bind, None)
        };

        // weapons in tool order: the controls' `weapon_index` counts them
        let tools: Vec<&Value> = spec["tools"]
            .as_array()
            .map(|t| t.iter().collect())
            .unwrap_or_default();
        let weapons: Vec<&&Value> = tools
            .iter()
            .filter(|t| !t["spec_id"].as_str().unwrap_or("").contains("build_arm"))
            .collect();
        let mut aims = Vec::new();
        let mut recoils = Vec::new();
        for c in tree["skeleton_controls"].as_array().into_iter().flatten() {
            let (when, ctl) = match c["type"].as_str() {
                Some("fader") => (
                    match c["lerp_func"].as_str() {
                        Some("is_active") => When::Active,
                        _ => When::NotBeingBuilt,
                    },
                    &c["child"],
                ),
                _ => (When::Always, c),
            };
            match ctl["type"].as_str() {
                Some("procedural_aim") => {
                    let wi = ctl["weapon_index"].as_u64().unwrap_or(0) as usize;
                    let pitch = ctl["rotation_axis"] == "x";
                    let tool = weapons
                        .get(wi)
                        .or(weapons.first())
                        .copied()
                        .or(tools.first());
                    let bone = ctl["rotation_bone"]
                        .as_str()
                        .map(str::to_string)
                        .or_else(|| {
                            let key = if pitch { "pitch_bone" } else { "aim_bone" };
                            tool.and_then(|t| t[key].as_str()).map(str::to_string)
                        });
                    if let Some(bone) = bone {
                        aims.push(Aim {
                            bone,
                            axis: if pitch { Vec3::X } else { Vec3::Z },
                            when,
                        });
                    }
                }
                Some("recoil") => {
                    if let Some(bone) = ctl["bone"].as_str() {
                        recoils.push(Recoil {
                            bone: bone.to_string(),
                            dist: ctl["recoil_dist"].as_f64().unwrap_or(0.5) as f32,
                            restore: ctl["restore_time"].as_f64().unwrap_or(0.5) as f32,
                        });
                    }
                }
                _ => {}
            }
        }
        Some(UnitAnim {
            living,
            being_built,
            death,
            walk_speed: model["walk_speed"].as_f64().unwrap_or(0.0) as f32,
            aims,
            recoils,
        })
    }
}

/// Each model's animation setup, keyed by roster id.
#[derive(Resource, Default)]
pub struct Anims(HashMap<String, Option<Arc<UnitAnim>>>);

// ---- per-unit state ------------------------------------------------------

/// The named nodes under a model root, and each one's transform as the scene
/// spawned it (the bind pose).
#[derive(Component)]
pub struct Bones {
    pub by_name: HashMap<String, Entity>,
    rest: HashMap<Entity, Transform>,
}

impl Bones {
    pub fn get(&self, name: &str) -> Option<Entity> {
        self.by_name.get(name).copied()
    }
}

/// What the replay says the unit is doing this frame.
#[derive(Default, Clone)]
struct Input {
    moving: bool,
    /// Ground speed over the spec's walk speed, for clip rates.
    pace: f32,
    building: bool,
    firing: bool,
    being_built: bool,
    target: Option<Vec3>,
    fired: bool,
}

#[derive(Component)]
pub struct AnimState {
    anim: Arc<UnitAnim>,
    input: Input,
    /// Per sequence: the current entry and how long it has played (clip time).
    seq: HashMap<usize, (usize, f32, f32)>,
    /// Crossfade weights per clip, and the bind pose's.
    weight: HashMap<usize, f32>,
    bind: f32,
    fade: f32,
    /// Clips to restart from the top this frame.
    restart: Vec<usize>,
    /// Turn of each aim control, radians.
    aim: Vec<f32>,
    /// Each controlled bone's transform before this frame's controls.
    base: HashMap<Entity, Transform>,
    recoil: f32,
}

/// Find the named nodes once a model's scene has spawned.
pub fn find_bones(
    mut commands: Commands,
    roots: Query<Entity, (With<ModelLook>, Without<Bones>, With<Children>)>,
    children: Query<&Children>,
    names: Query<(&Name, &Transform)>,
) {
    for root in &roots {
        let mut by_name = HashMap::new();
        let mut rest = HashMap::new();
        let mut stack: Vec<Entity> = children
            .get(root)
            .map(|c| c.iter().collect())
            .unwrap_or_default();
        while let Some(e) = stack.pop() {
            if let Ok((n, t)) = names.get(e) {
                by_name.entry(n.as_str().to_string()).or_insert(e);
                rest.insert(e, *t);
            }
            if let Ok(c) = children.get(e) {
                stack.extend(c.iter());
            }
        }
        if !by_name.is_empty() {
            commands.entity(root).insert(Bones { by_name, rest });
        }
    }
}

/// Read each unit's state from the replay and step its tree.
#[allow(clippy::too_many_arguments)]
pub fn drive(
    mut commands: Commands,
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    time: Res<Time>,
    rate: Res<crate::skin::AnimationRate>,
    clips: Res<Assets<AnimationClip>>,
    mut anims: ResMut<Anims>,
    mut roots: Query<(&ModelLook, &Rig, Option<&mut AnimState>), With<Bones>>,
    mut players: Query<&mut AnimationPlayer>,
) {
    let world = &pb.replayer.world;
    let dt = time.delta_secs() * rate.0;
    let frac = pb.acc.clamp(0.0, 1.0);
    let fired: std::collections::HashSet<u32> = pb.shots.iter().map(|s| s.attacker).collect();
    for e in &world.entities {
        let Some(t) = tracking.0.get(&e.id) else {
            continue;
        };
        let Ok((look, rig, state)) = roots.get_mut(t.entity) else {
            continue;
        };
        let Some(model_clips) = &look.clips else {
            continue;
        };
        let def = &world.roster.units[e.def];

        let pos_of = |id: u32| tracking.0.get(&id).map(|o| crate::place(o, frac));
        let step = t.to.distance(t.from) * vp_sim::TICKS_PER_SECOND as f32;
        let mut input = Input {
            moving: step > 0.05,
            being_built: e.under_construction,
            ..default()
        };
        let anim = match &state {
            Some(s) => s.anim.clone(),
            None => {
                let entry = anims
                    .0
                    .entry(def.id.clone())
                    .or_insert_with(|| UnitAnim::load(&def.id, &model_clips.names).map(Arc::new));
                let Some(a) = entry.clone() else { continue };
                a
            }
        };
        input.pace = if anim.walk_speed > 0.0 {
            (step / anim.walk_speed).clamp(0.4, 2.5)
        } else {
            1.0
        };
        let build_target = match e.order {
            Order::Build(id) => world
                .entity(id)
                .filter(|b| b.under_construction && world.in_build_range(e, b))
                .map(|b| b.id),
            _ => None,
        };
        input.building = !e.under_construction
            && (build_target.is_some() || (def.is_factory && !e.queue.is_empty()));
        // a target killed this tick stays named until the next one
        let target = e.target.filter(|&id| world.entity(id).is_some());
        input.firing = target.is_some() && !def.weapons.is_empty();
        input.fired = fired.contains(&e.id);
        input.target = target.or(build_target).and_then(pos_of);

        let Some(mut st) = state else {
            let aim = vec![0.0; anim.aims.len()];
            commands.entity(t.entity).insert(AnimState {
                anim,
                input,
                seq: HashMap::new(),
                weight: HashMap::new(),
                bind: 1.0,
                fade: 0.2,
                restart: Vec::new(),
                aim,
                base: HashMap::new(),
                recoil: 0.0,
            });
            continue;
        };
        st.input = input;
        let durations: Vec<f32> = model_clips
            .handles
            .iter()
            .map(|h| clips.get(h).map_or(1.0, |c| c.duration()))
            .collect();
        step_tree(&mut st, dt, &durations);
        if st.input.fired {
            st.recoil = 1.0;
        }

        let Ok(mut player) = players.get_mut(rig.player) else {
            continue;
        };
        let restart = std::mem::take(&mut st.restart);
        for (i, node) in model_clips.nodes.iter().enumerate() {
            let w = st.weight.get(&i).copied().unwrap_or(0.0);
            if w <= 0.001 {
                if player.animation(*node).is_some() {
                    player.stop(*node);
                }
                continue;
            }
            let (looping, scale) = leaf_mode(&st.anim, i);
            let speed = rate.0 * if scale { st.input.pace } else { 1.0 };
            let a = player.play(*node);
            if restart.contains(&i) {
                a.replay();
            }
            a.set_weight(w).set_speed(speed).set_repeat(if looping {
                RepeatAnimation::Forever
            } else {
                RepeatAnimation::Never
            });
        }
    }
}

/// How a clip is played wherever the tree uses it: looping, and whether its
/// rate follows the ground speed.
fn leaf_mode(anim: &UnitAnim, clip: usize) -> (bool, bool) {
    fn find(n: &Node, clip: usize) -> Option<(bool, bool)> {
        match n {
            Node::Play {
                clip: c,
                looping,
                scale,
            } if *c == clip => Some((*looping, *scale)),
            Node::Walk { idle, moving } => find(idle, clip).or_else(|| find(moving, clip)),
            Node::Toggle { on, off, .. } => find(on, clip).or_else(|| find(off, clip)),
            Node::Seq { entries, .. } => entries.iter().find_map(|e| find(&e.node, clip)),
            _ => None,
        }
    }
    find(&anim.living, clip)
        .or_else(|| find(&anim.being_built, clip))
        .unwrap_or((true, false))
}

fn holds(f: Func, input: &Input, complete: bool) -> bool {
    match f {
        Func::Moving => input.moving,
        Func::NotMoving => !input.moving,
        Func::Complete => complete,
        Func::Build => input.building,
        Func::NoBuild => !input.building,
        Func::NoBuildComplete => !input.building && complete,
        Func::Firing => input.firing,
        Func::True => true,
        Func::False => false,
    }
}

/// Advance the sequences and set the crossfade weights the tree wants now.
fn step_tree(st: &mut AnimState, dt: f32, durations: &[f32]) {
    let anim = st.anim.clone();
    let root = if st.input.being_built {
        &anim.being_built
    } else {
        &anim.living
    };
    let mut want: HashMap<usize, f32> = HashMap::new();
    let mut bind = 0.0;
    let mut fade = st.fade;
    eval(
        root, 1.0, st, dt, durations, &mut want, &mut bind, &mut fade,
    );
    st.fade = fade;
    // crossfade toward what the tree wants
    let k = if fade <= 0.0 {
        1.0
    } else {
        (dt / fade).min(1.0)
    };
    let keys: Vec<usize> = st.weight.keys().chain(want.keys()).copied().collect();
    for c in keys {
        let goal = want.get(&c).copied().unwrap_or(0.0);
        let w = st.weight.entry(c).or_insert(0.0);
        *w += (goal - *w) * k;
    }
    st.weight.retain(|_, w| *w > 0.001);
    st.bind += (bind - st.bind) * k;
    // the clips' weights and the bind pose's share one whole
    let total: f32 = st.weight.values().sum::<f32>() + st.bind;
    if total > 0.0 {
        for w in st.weight.values_mut() {
            *w /= total;
        }
        st.bind /= total;
    }
}

#[allow(clippy::too_many_arguments)]
fn eval(
    n: &Node,
    w: f32,
    st: &mut AnimState,
    dt: f32,
    durations: &[f32],
    want: &mut HashMap<usize, f32>,
    bind: &mut f32,
    fade: &mut f32,
) {
    match n {
        Node::Bind => *bind += w,
        Node::Play { clip, .. } => *want.entry(*clip).or_insert(0.0) += w,
        Node::Walk { idle, moving } => {
            let child = if st.input.moving { moving } else { idle };
            *fade = 0.2;
            eval(child, w, st, dt, durations, want, bind, fade);
        }
        Node::Toggle { func, on, off } => {
            let child = if holds(*func, &st.input, false) {
                on
            } else {
                off
            };
            eval(child, w, st, dt, durations, want, bind, fade);
        }
        Node::Seq { id, entries, seek } => {
            if entries.is_empty() {
                *bind += w;
                return;
            }
            let start = match seek {
                Some((f, yes, no)) => {
                    if holds(*f, &st.input, false) {
                        *yes
                    } else {
                        *no
                    }
                }
                None => 0,
            };
            let (mut cur, mut played, mut fade_in) =
                *st.seq.entry(*id).or_insert((start, 1e3, 0.0));
            // clip time of the current entry
            let rate = match &entries[cur].node {
                Node::Play { scale: true, .. } => st.input.pace,
                _ => 1.0,
            };
            played += dt * rate;
            let length = match &entries[cur].node {
                Node::Play { clip, .. } => durations.get(*clip).copied().unwrap_or(0.0),
                _ => 0.0,
            };
            let complete = played >= length;
            if let Some(&(_, to, d)) = entries[cur]
                .next
                .iter()
                .find(|(f, ..)| holds(*f, &st.input, complete))
            {
                cur = to;
                played = 0.0;
                fade_in = d;
                if let Node::Play { clip, .. } = &entries[cur].node {
                    st.restart.push(*clip);
                }
            }
            st.seq.insert(*id, (cur, played, fade_in));
            *fade = fade_in;
            eval(&entries[cur].node, w, st, dt, durations, want, bind, fade);
        }
    }
}

// ---- pose ------------------------------------------------------------------

/// Before the clips are applied: put the controlled bones back as they were
/// before last frame's controls, so a bone no clip writes does not keep
/// turning.
pub fn restore(mut roots: Query<&mut AnimState>, mut bones: Query<&mut Transform>) {
    for mut st in &mut roots {
        for (e, t) in st.base.drain() {
            if let Ok(mut b) = bones.get_mut(e) {
                *b = t;
            }
        }
    }
}

/// After the clips: blend toward the bind pose by its weight, then turn the
/// aim bones toward the target and kick the recoil bones.
pub fn controls(
    time: Res<Time>,
    rate: Res<crate::skin::AnimationRate>,
    mut roots: Query<(&mut AnimState, &Bones, &GlobalTransform)>,
    mut locals: Query<&mut Transform>,
    globals: Query<&GlobalTransform>,
) {
    let dt = time.delta_secs() * rate.0;
    for (mut st, bones, root_g) in &mut roots {
        if st.bind > 0.001 {
            let b = st.bind.min(1.0);
            for (e, rest) in &bones.rest {
                if let Ok(mut t) = locals.get_mut(*e) {
                    t.translation = t.translation.lerp(rest.translation, b);
                    t.rotation = t.rotation.slerp(rest.rotation, b);
                }
            }
        }
        let anim = st.anim.clone();
        let active = st.input.target.is_some();
        let step_dt = dt.min(0.05);
        for (i, aim) in anim.aims.iter().enumerate() {
            let Some(bone) = bones.get(&aim.bone) else {
                continue;
            };
            let on = match aim.when {
                When::Always => active,
                When::Active => active,
                When::NotBeingBuilt => active && !st.input.being_built,
            };
            let Ok(g) = globals.get(bone) else { continue };
            let max = 4.0 * step_dt;
            // Keep angle normalized in [-PI, PI] so aiming always takes the
            // shortest turn and never winds up across multiple revolutions.
            let mut angle = st.aim[i].rem_euclid(std::f32::consts::TAU);
            if angle > std::f32::consts::PI {
                angle -= std::f32::consts::TAU;
            }
            if let (true, Some(target)) = (on, st.input.target) {
                let (_, rot, pivot) = g.to_scale_rotation_translation();
                let axis = (rot * aim.axis).normalize_or_zero();
                let root_fwd = root_g.rotation() * Vec3::Z;
                let root_up = root_g.rotation() * Vec3::Y;
                let is_pitch = aim.axis.x.abs() > 0.5;
                // Compute the bone's actual current forward direction INCLUDING
                // its current `angle`. Previously, units without a weapon muzzle
                // (every fabricator) used the unrotated root forward, which never
                // changed as the bone turned and caused them to spin endlessly.
                let t_raw = target - pivot;
                let v = if is_pitch {
                    let horiz = (t_raw - root_up * t_raw.dot(root_up))
                        .try_normalize()
                        .unwrap_or(root_fwd);
                    Quat::from_axis_angle(axis, angle) * horiz
                } else {
                    Quat::from_axis_angle(axis, angle) * root_fwd
                };
                let (v, t) = (v - axis * v.dot(axis), t_raw - axis * t_raw.dot(axis));
                if axis.length_squared() > 0.5 && v.length() > 1e-3 && t.length() > 1e-3 {
                    let delta = axis.dot(v.cross(t)).atan2(v.dot(t));
                    angle += delta.clamp(-max, max);
                }
                if is_pitch {
                    angle = angle.clamp(-0.75, 0.75);
                }
            } else {
                angle -= angle.clamp(-max, max);
            }
            st.aim[i] = angle;
            if angle.abs() > 1e-4
                && let Ok(mut t) = locals.get_mut(bone)
            {
                st.base.entry(bone).or_insert(*t);
                t.rotation *= Quat::from_axis_angle(aim.axis, angle);
            }
        }
        if st.recoil > 0.0 {
            for r in &anim.recoils {
                let Some(bone) = bones.get(&r.bone) else {
                    continue;
                };
                let (Ok(g), Ok(mut t)) = (globals.get(bone), locals.get_mut(bone)) else {
                    continue;
                };
                let back = -(root_g.rotation() * Vec3::Z);
                // the parent's frame: this bone's global without its own local
                let parent = g.affine() * t.compute_affine().inverse();
                let local = parent
                    .inverse()
                    .transform_vector3(back * r.dist * st.recoil);
                st.base.entry(bone).or_insert(*t);
                t.translation += local;
            }
            let restore = anim.recoils.first().map_or(0.5, |r| r.restore).max(0.05);
            st.recoil = (st.recoil - dt / restore).max(0.0);
        }
    }
}

/// A destroyed unit's model, left where it fell: it plays its death clip,
/// then sinks into the ground and is removed.
#[derive(Component)]
pub struct Fallen {
    tick: u32,
    size: f32,
    /// Where it fell, once its clip has started.
    at: Option<Vec3>,
}

/// Leave a destroyed unit's model as a corpse instead of removing it.
pub fn fall(commands: &mut Commands, root: Entity, tick: u32, size: f32) {
    commands.entity(root).insert(Fallen {
        tick,
        size,
        at: None,
    });
}

/// Seconds a corpse lies still after its clip, and spends sinking.
const LIE: f32 = 1.5;
const SINK: f32 = 2.0;

fn corpses(
    mut commands: Commands,
    pb: Res<Playback>,
    rate: Res<crate::skin::AnimationRate>,
    clips: Res<Assets<AnimationClip>>,
    mut q: Query<(
        Entity,
        &mut Fallen,
        &ModelLook,
        Option<&Rig>,
        Option<&mut AnimState>,
        &mut Transform,
    )>,
    mut players: Query<&mut AnimationPlayer>,
) {
    let world = &pb.replayer.world;
    for (root, mut fallen, look, rig, st, mut t) in &mut q {
        // game time since the death; seeking back before it removes the corpse
        let since = world.tick as f32 - fallen.tick as f32 + pb.acc.clamp(0.0, 1.0);
        let clip = st.as_ref().and_then(|s| s.anim.death);
        let (Some(clip), Some(rig), Some(mut st), Some(model_clips), true) =
            (clip, rig, st, look.clips.as_ref(), since >= 0.0)
        else {
            commands.entity(root).despawn();
            continue;
        };
        let since = since / vp_sim::TICKS_PER_SECOND as f32;
        let length = clips
            .get(&model_clips.handles[clip])
            .map_or(1.0, |c| c.duration());
        if since > length + LIE + SINK {
            commands.entity(root).despawn();
            continue;
        }
        let Ok(mut player) = players.get_mut(rig.player) else {
            continue;
        };
        if fallen.at.is_none() {
            fallen.at = Some(t.translation);
            player.stop_all();
            st.weight = HashMap::from([(clip, 1.0)]);
            st.bind = 0.0;
            st.input = Input::default();
            player
                .play(model_clips.nodes[clip])
                .set_repeat(RepeatAnimation::Never);
        }
        if let Some(a) = player.animation_mut(model_clips.nodes[clip]) {
            a.set_speed(rate.0);
        }
        // sink a little deeper than the model stands tall
        let sunk = ((since - length - LIE) / SINK).clamp(0.0, 1.0);
        let at = fallen.at.unwrap_or(t.translation);
        t.translation = at - at.normalize_or_zero() * fallen.size * 2.5 * sunk;
    }
}

/// Per-entity runtime state for smooth 60fps articulated procedural animation
/// across all multi-node `vp-forge` GLB models (`body`, `turret`, `barrel`,
/// `leg_l/r`, `leg_fl/fr/bl/br`, `arm_l/r`, `rotor_l/r`, `radar_dish`,
/// `spin_ring`, `spin_ring2`, `drill`, `gantry`).
#[derive(Component)]
pub struct ProcAnim {
    walk_phase: f32,
    move_blend: f32,
    turret_yaw: f32,
    barrel_pitch: f32,
    recoil: f32,
    rock: f32,
    rock_vel: f32,
    slope_pitch: f32,
    slope_roll: f32,
    spin: f32,
    bank: f32,
    gantry_phase: f32,
    prev_fwd: Vec3,
    last_pos: Vec3,
    still_time: f32,
    seed: f32,
}

impl ProcAnim {
    fn new(id: u32, pos: Vec3) -> Self {
        let seed = ((id.wrapping_mul(2654435761) >> 16) as f32 / 65535.0) * std::f32::consts::TAU;
        Self {
            walk_phase: seed,
            move_blend: 0.0,
            turret_yaw: 0.0,
            barrel_pitch: 0.0,
            recoil: 0.0,
            rock: 0.0,
            rock_vel: 0.0,
            slope_pitch: 0.0,
            slope_roll: 0.0,
            spin: seed,
            bank: 0.0,
            gantry_phase: seed,
            prev_fwd: Vec3::Z,
            last_pos: pos,
            still_time: 0.0,
            seed,
        }
    }
}

/// Smoothly animate every articulated multi-node unit and base structure every frame,
/// cleanly settling all movement on Game Over so nothing ever walks in place.
#[allow(clippy::too_many_arguments)]
pub fn procedural_animate(
    mut commands: Commands,
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    time: Res<Time>,
    rate: Res<crate::skin::AnimationRate>,
    mut fx: ResMut<crate::fx::Effects>,
    mut roots: Query<(&Bones, &GlobalTransform, Option<&mut ProcAnim>), With<ModelLook>>,
    mut locals: Query<&mut Transform>,
) {
    let dt = (time.delta_secs() * rate.0).min(0.06);
    let world = &pb.replayer.world;
    let frac = pb.acc.clamp(0.0, 1.0);
    let match_over = world.outcome.is_some() || pb.replayer.done();
    let fired: std::collections::HashSet<u32> = if match_over {
        std::collections::HashSet::new()
    } else {
        pb.shots.iter().map(|s| s.attacker).collect()
    };

    for e in &world.entities {
        let Some(tr) = tracking.0.get(&e.id) else {
            continue;
        };
        let Ok((bones, root_g, proc_opt)) = roots.get_mut(tr.entity) else {
            continue;
        };
        let root_pos = root_g.translation();
        let Some(mut pa) = proc_opt else {
            commands.entity(tr.entity).insert(ProcAnim::new(e.id, root_pos));
            continue;
        };

        let def = &world.roster.units[e.def];
        // Detect real world displacement so neither Game Over nor traffic-jammed units walk in place
        let frame_disp = root_pos.distance(pa.last_pos);
        pa.last_pos = root_pos;
        if frame_disp > 0.025 {
            pa.still_time = 0.0;
        } else {
            pa.still_time += time.delta_secs().min(0.05);
        }
        let speed = tr.to.distance(tr.from) * vp_sim::TICKS_PER_SECOND as f32;
        let is_moving = !match_over
            && !pb.paused
            && !e.under_construction
            && speed > 0.35
            && pa.still_time < 0.14;
        let target_blend = if is_moving { 1.0 } else { 0.0 };
        let blend_rate = if match_over { 12.0 } else { 9.0 };
        pa.move_blend += (target_blend - pa.move_blend) * (dt * blend_rate).min(1.0);
        if pa.move_blend < 0.01 {
            pa.move_blend = 0.0;
        }

        if !e.under_construction {
            if pa.move_blend > 0.01 {
                let stride_rate = (speed * 0.42).clamp(2.5, 11.5);
                pa.walk_phase = (pa.walk_phase + dt * stride_rate * pa.move_blend)
                    % std::f32::consts::TAU;
            }
            let spin_scale = if match_over { 0.35 } else { 1.0 };
            pa.spin = (pa.spin + dt * spin_scale) % 10000.0;
        }

        // Hydraulic firing recoil & spring-damped vehicle suspension rock
        if fired.contains(&e.id) {
            pa.recoil = 1.0;
            let heavy = def.is_commander || def.cost.to_f64() >= 180.0;
            pa.rock_vel += if heavy { 1.35 } else { 0.65 };
        }
        pa.recoil = (pa.recoil - dt * 4.5).max(0.0);
        // Damped harmonic oscillator for authentic chassis recoil kickback & settle
        let rock_acc = -pa.rock * 68.0 - pa.rock_vel * 11.5;
        pa.rock_vel += rock_acc * dt;
        pa.rock = (pa.rock + pa.rock_vel * dt).clamp(-0.14, 0.14);

        // Compute world forward & turn rate for aircraft banking and turret aiming
        let root_rot = root_g.rotation();
        let root_fwd = (root_rot * Vec3::Z).normalize_or_zero();
        let root_right = (root_rot * Vec3::X).normalize_or_zero();
        let root_up = (root_rot * Vec3::Y).normalize_or_zero();

        // Terrain-slope pitch & roll alignment for tracked/wheeled ground vehicles
        if !def.is_air && !def.is_naval && !def.is_structure && !e.under_construction {
            let span = (def.radius.to_f64() as f32 * 0.85).clamp(2.2, 6.5);
            let h_f = crate::terrain::relief(root_pos + root_fwd * span);
            let h_b = crate::terrain::relief(root_pos - root_fwd * span);
            let h_r = crate::terrain::relief(root_pos + root_right * span);
            let h_l = crate::terrain::relief(root_pos - root_right * span);
            let tgt_pitch = (-((h_f - h_b) / (2.0 * span)).atan()).clamp(-0.28, 0.28);
            let tgt_roll = (((h_r - h_l) / (2.0 * span)).atan()).clamp(-0.24, 0.24);
            let k = (dt * 7.5).min(1.0);
            pa.slope_pitch += (tgt_pitch - pa.slope_pitch) * k;
            pa.slope_roll += (tgt_roll - pa.slope_roll) * k;
        } else {
            pa.slope_pitch = 0.0;
            pa.slope_roll = 0.0;
        }

        if dt > 1e-4 {
            let turn_sin = root_up.dot(pa.prev_fwd.cross(root_fwd));
            let target_bank = if match_over {
                0.0
            } else {
                (-turn_sin / dt.max(0.016) * 0.22).clamp(-0.68, 0.68)
            };
            pa.bank += (target_bank - pa.bank) * (dt * 6.5).min(1.0);
            pa.prev_fwd = root_fwd;
        }

        // Aim target (enemy target, active construction, or repair/assist beam)
        let repair_target = if match_over {
            None
        } else {
            world
                .repair_beams
                .iter()
                .find(|&&(fid, _)| fid == e.id)
                .map(|&(_, tid)| tid)
        };
        let build_target = if match_over {
            None
        } else {
            match e.order {
                Order::Build(id) => world
                    .entity(id)
                    .filter(|b| b.under_construction && world.in_build_range(e, b))
                    .map(|b| b.id),
                _ => None,
            }
            .or(repair_target)
        };
        let is_building = build_target.is_some() && !e.under_construction && !match_over;
        let target_pos = if match_over {
            None
        } else {
            e.target
                .filter(|&id| world.entity(id).is_some())
                .or(build_target)
                .and_then(|id| tracking.0.get(&id).map(|o| crate::place(o, frac)))
        };

        let (desired_yaw, desired_pitch) = if let (false, Some(tp)) = (e.under_construction, target_pos) {
            let to = tp - root_pos;
            let flat = to - root_up * to.dot(root_up);
            let horiz = flat.length();
            let yaw = if horiz > 0.05 {
                let f = flat / horiz;
                root_right.dot(f).atan2(root_fwd.dot(f))
            } else {
                0.0
            };
            let elev = (-to.y.atan2(horiz.max(1.0))).clamp(-0.78, 0.22);
            (yaw, elev)
        } else if def.is_commander && !e.under_construction {
            // Expressive idle Commander tactical perimeter scan
            ((pa.spin * 0.42 + pa.seed).sin() * 0.36, 0.0)
        } else if def.is_structure && !def.weapons.is_empty() && !e.under_construction && !match_over {
            // Subtle alert sentry scan on idle defense turrets
            ((pa.spin * 0.55 + pa.seed).sin() * 0.52, -0.06)
        } else {
            (0.0, 0.0)
        };

        // Shortest-arc smooth turret rotation & vertical barrel elevation
        let mut diff = (desired_yaw - pa.turret_yaw).rem_euclid(std::f32::consts::TAU);
        if diff > std::f32::consts::PI {
            diff -= std::f32::consts::TAU;
        }
        let max_slew = 4.8 * dt;
        pa.turret_yaw += diff.clamp(-max_slew, max_slew);
        pa.barrel_pitch += (desired_pitch - pa.barrel_pitch) * (dt * 6.0).min(1.0);

        let set_part = |name: &str, locals: &mut Query<&mut Transform>, f: &dyn Fn(&Transform) -> Transform| {
            if let Some(ent) = bones.get(name)
                && let Some(rest) = bones.rest.get(&ent)
                && let Ok(mut t) = locals.get_mut(ent)
            {
                *t = f(rest);
            }
        };

        let is_biped = bones.get("leg_l").is_some();
        let is_spider = bones.get("leg_fl").is_some();
        let is_air = def.is_air;
        let is_naval = def.is_naval;

        // 1. True 2-joint bipedal legs (hip stride + natural knee flex during swing phase!)
        if is_biped {
            let swing = pa.walk_phase.sin() * 0.54 * pa.move_blend;
            let lift_l = pa.walk_phase.cos().max(0.0) * 0.24 * pa.move_blend;
            let lift_r = (-pa.walk_phase.cos()).max(0.0) * 0.24 * pa.move_blend;
            // Bend knee backward cleanly while lifting leg forward, snap straight on heel strike
            let knee_l = (pa.walk_phase.cos() + 0.15).max(0.0) * 0.68 * pa.move_blend;
            let knee_r = (-pa.walk_phase.cos() + 0.15).max(0.0) * 0.68 * pa.move_blend;
            set_part("leg_l", &mut locals, &|r| {
                let mut t = *r;
                t.translation.y += lift_l;
                t.rotation = r.rotation * Quat::from_rotation_x(swing);
                t
            });
            set_part("leg_r", &mut locals, &|r| {
                let mut t = *r;
                t.translation.y += lift_r;
                t.rotation = r.rotation * Quat::from_rotation_x(-swing);
                t
            });
            set_part("shin_l", &mut locals, &|r| {
                let mut t = *r;
                t.rotation = r.rotation * Quat::from_rotation_x(-knee_l);
                t
            });
            set_part("shin_r", &mut locals, &|r| {
                let mut t = *r;
                t.rotation = r.rotation * Quat::from_rotation_x(-knee_r);
                t
            });
        }

        // 2. Tetrapod spider legs (diagonal alternating scuttling gait)
        if is_spider {
            let s1 = pa.walk_phase.sin() * 0.36 * pa.move_blend;
            let l1 = pa.walk_phase.cos().max(0.0) * 0.22 * pa.move_blend;
            let l2 = (-pa.walk_phase.cos()).max(0.0) * 0.22 * pa.move_blend;
            for (nm, dir, lift) in [
                ("leg_fl", s1, l1),
                ("leg_br", s1, l1),
                ("leg_fr", -s1, l2),
                ("leg_bl", -s1, l2),
            ] {
                set_part(nm, &mut locals, &|r| {
                    let mut t = *r;
                    t.translation.y += lift;
                    t.rotation = r.rotation * Quat::from_rotation_y(dir);
                    t
                });
            }
        }

        // 3. Body motion: walker bob/lean/idle poise, terrain-hugging tank suspension & recoil rock,
        //    under-construction vertical nano-materialization, aircraft banking/hover, naval swell
        set_part("body", &mut locals, &|r| {
            let mut t = *r;
            if e.under_construction && def.is_structure {
                let prog = (e.build_progress.to_f64() as f32).clamp(0.08, 1.0);
                t.scale = Vec3::new(r.scale.x, r.scale.y * (0.14 + 0.86 * prog), r.scale.z);
            } else if is_biped || is_spider {
                let bob = (pa.walk_phase * 2.0).sin().abs() * 0.24 * pa.move_blend;
                let breathe_amp = if def.is_commander { 0.14 } else { 0.06 };
                let breathe = (pa.spin * 2.2 + pa.seed).sin() * breathe_amp * (1.0 - pa.move_blend);
                let lean = 0.08 * pa.move_blend + if is_building { 0.05 } else { 0.0 } - pa.rock * 0.45;
                let sway = pa.walk_phase.sin() * 0.045 * pa.move_blend;
                t.translation.y += bob + breathe;
                t.rotation = r.rotation * Quat::from_euler(EulerRot::YXZ, 0.0, lean, sway);
            } else if is_air {
                let hover = (pa.spin * 3.0 + pa.seed).sin() * 0.32;
                let pitch = if match_over { 0.0 } else { (speed * 0.004).clamp(0.0, 0.14) };
                t.translation.y += hover;
                t.rotation = r.rotation * Quat::from_euler(EulerRot::YXZ, 0.0, pitch, pa.bank);
            } else if is_naval {
                let roll = (pa.spin * 1.4 + pa.seed).sin() * 0.045;
                let pitch = (pa.spin * 1.9 + pa.seed).cos() * 0.025 - pa.rock * 0.35;
                t.rotation = r.rotation * Quat::from_euler(EulerRot::YXZ, 0.0, pitch, roll);
            } else if !def.is_structure {
                // Ground vehicles hug terrain slope + rock on hydraulic shocks when firing heavy cannons!
                let pitch = pa.slope_pitch - pa.rock;
                let roll = pa.slope_roll;
                t.rotation = r.rotation * Quat::from_euler(EulerRot::YXZ, 0.0, pitch, roll);
            }
            t
        });

        // 4. Independent turret / mech upper torso tracking + independent head perimeter scan
        set_part("turret", &mut locals, &|r| {
            let mut t = *r;
            let weld_sway = if is_building {
                (pa.spin * 1.6 + pa.seed).sin() * 0.10
            } else {
                0.0
            };
            t.rotation = r.rotation * Quat::from_rotation_y(pa.turret_yaw + weld_sway);
            t
        });
        set_part("head", &mut locals, &|r| {
            let mut t = *r;
            let head_yaw = if target_pos.is_some() {
                (pa.spin * 1.1 + pa.seed).sin() * 0.08
            } else {
                (pa.spin * 0.85 + pa.seed * 1.7).sin() * 0.38
            };
            let head_pitch = if is_building { 0.10 } else { (pa.spin * 1.6 + pa.seed).cos() * 0.04 };
            t.rotation = r.rotation * Quat::from_euler(EulerRot::YXZ, head_yaw, head_pitch, 0.0);
            t
        });

        // 5. Mech weapon & fabrication arms (sweeping nano-lathe when building, counter-swing walking, kick firing)
        if is_biped {
            let swing = pa.walk_phase.sin() * 0.34 * pa.move_blend;
            let aim_hold = if target_pos.is_some() { 0.25 } else { 1.0 };
            let kick = -pa.recoil * 0.24;
            let idle_poise = (pa.spin * 2.2 + pa.seed).sin() * 0.06 * (1.0 - pa.move_blend);
            set_part("arm_l", &mut locals, &|r| {
                let mut t = *r;
                if is_building {
                    let sweep_y = (pa.spin * 2.8 + pa.seed).sin() * 0.28;
                    let pitch_x = -0.34 + (pa.spin * 4.2 + pa.seed).cos() * 0.10;
                    t.rotation = r.rotation * Quat::from_euler(EulerRot::YXZ, sweep_y, pitch_x, 0.0);
                } else {
                    t.rotation = r.rotation * Quat::from_rotation_x(-swing * aim_hold + idle_poise);
                }
                t
            });
            set_part("arm_r", &mut locals, &|r| {
                let mut t = *r;
                t.rotation = r.rotation * Quat::from_rotation_x(swing * aim_hold + kick - idle_poise);
                t
            });
        }
        // Emit live incandescent welding sparks onto the target being constructed or repaired
        if is_building
            && !pb.paused
            && ((world.tick + e.id) % 3 == 0)
            && let Some(tp) = target_pos
        {
            let sweep = Vec3::new((pa.spin * 3.2 + pa.seed).sin() * 2.6, 3.2, (pa.spin * 2.4 + pa.seed).cos() * 2.6);
            fx.weld_spark(tp + sweep, e.owner.0 as usize);
        }

        // 6. Recoiling gun barrels with 3D vertical elevation pitch tracking
        let kick_dist = (def.radius.to_f64() as f32 * 0.28).clamp(0.35, 1.55) * pa.recoil;
        set_part("barrel", &mut locals, &|r| {
            let mut t = *r;
            t.translation.z -= kick_dist;
            t.rotation = r.rotation * Quat::from_rotation_x(pa.barrel_pitch);
            t
        });

        // 7. High-RPM VTOL lift rotors
        for (nm, dir) in [("rotor", 1.0f32), ("rotor_l", 1.0), ("rotor_r", -1.0)] {
            set_part(nm, &mut locals, &|r| {
                let mut t = *r;
                t.rotation = r.rotation * Quat::from_rotation_y(pa.spin * 22.0 * dir);
                t
            });
        }

        // 8. Continuous 360-degree radar dish sweep
        set_part("radar_dish", &mut locals, &|r| {
            let mut t = *r;
            t.rotation = r.rotation * Quat::from_rotation_y(pa.spin * 1.9);
            t
        });

        // 9. Counter-rotating glowing reactor / portal / orbital rings
        set_part("spin_ring", &mut locals, &|r| {
            let mut t = *r;
            t.rotation = r.rotation * Quat::from_rotation_y(pa.spin * 1.45);
            t
        });
        set_part("spin_ring2", &mut locals, &|r| {
            let mut t = *r;
            t.rotation = r.rotation
                * Quat::from_euler(EulerRot::YXZ, -pa.spin * 2.1, 0.28, (pa.spin * 1.1).sin() * 0.22);
            t
        });

        // 10. Pumping vertical core extractor drill + hydraulic steam vent wisps
        if bones.get("drill").is_some() {
            set_part("drill", &mut locals, &|r| {
                let mut t = *r;
                if !e.under_construction && !match_over {
                    t.translation.y += (pa.spin * 2.8).sin() * 0.65;
                    t.rotation = r.rotation * Quat::from_rotation_y(pa.spin * 2.6);
                }
                t
            });
            if !e.under_construction && !pb.paused && !match_over {
                let key = (e.id as u64) | (4u64 << 40);
                fx.push_fluid_point(key, root_pos + Vec3::Y * 4.2, crate::fx::FluidKind::SteamVent, 0.68);
            }
        }

        // 11. Active factory overhead fabrication gantry sweep + hydraulic head bob + solder steam
        if bones.get("gantry").is_some() {
            let active = def.is_factory && !e.queue.is_empty() && !e.under_construction && !match_over;
            if active {
                pa.gantry_phase = (pa.gantry_phase + dt * 1.85) % std::f32::consts::TAU;
            }
            let sweep = if active {
                pa.gantry_phase.sin() * (def.footprint.to_f64() as f32 * 0.34)
            } else {
                0.0
            };
            let bob_y = if active {
                (pa.gantry_phase * 2.0).cos() * 0.35
            } else {
                0.0
            };
            set_part("gantry", &mut locals, &|r| {
                let mut t = *r;
                t.translation.z += sweep;
                t.translation.y += bob_y;
                t
            });
            if active && !pb.paused {
                let key = (e.id as u64) | (4u64 << 40);
                fx.push_fluid_point(
                    key,
                    root_pos + Vec3::new(0.0, 5.2, sweep * 0.6),
                    crate::fx::FluidKind::SteamVent,
                    0.85,
                );
            }
        }

        // 12. Pulsing glowing jet thruster cones, aircraft contrails, & moving vehicle dust wakes
        set_part("thruster", &mut locals, &|r| {
            let mut t = *r;
            let pulse = 0.72 + 0.42 * (pa.spin * 28.0 + pa.seed).sin().abs();
            t.scale = Vec3::new(0.92 + 0.12 * pulse, 0.92 + 0.12 * pulse, pulse);
            t
        });
        if is_air && is_moving && !pb.paused {
            let tail = root_pos - root_fwd * (def.radius.to_f64() as f32 * 1.4);
            let key = (e.id as u64) | (1u64 << 40);
            fx.push_fluid_point(key, tail, crate::fx::FluidKind::Contrail, 0.78);
        } else if !is_air
            && !is_naval
            && !def.is_structure
            && !is_biped
            && !is_spider
            && is_moving
            && speed > 8.0
            && !pb.paused
            && crate::terrain::shore(root_pos) > 3.0
        {
            // Subtle curl-noise tread dust wakes kicked up behind fast rolling tanks & vehicles
            let tail = root_pos - root_fwd * (def.radius.to_f64() as f32 * 0.95) + Vec3::Y * 0.7;
            let key = (e.id as u64) | (5u64 << 40);
            let dust_scale = (def.radius.to_f64() as f32 * 0.24).clamp(0.65, 1.35);
            fx.push_fluid_point(key, tail, crate::fx::FluidKind::DustWake, dust_scale);
        }
    }
}

pub struct AnimPlugin;

impl Plugin for AnimPlugin {
    fn build(&self, app: &mut App) {
        use bevy::app::AnimationSystems;
        use bevy::transform::TransformSystems;
        app.init_resource::<Anims>()
            .add_systems(
                Update,
                (find_bones, drive, procedural_animate, corpses)
                    .chain()
                    .after(crate::sync_entities)
                    .after(crate::animation_rate)
                    .before(crate::collect_shots),
            )
            .add_systems(PostUpdate, restore.before(AnimationSystems))
            .add_systems(
                PostUpdate,
                controls
                    .after(AnimationSystems)
                    .before(TransformSystems::Propagate),
            );
    }
}
