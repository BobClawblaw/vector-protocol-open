//! Play mode: a human takes a seat.
//!
//! The arena plays every seat through an OpenAI-compatible chat endpoint, so
//! a human is one more endpoint: `--play` serves the seat's model (`human` by
//! default, `--listen 127.0.0.1:18891`) with `vp_bots::server::serve_with`,
//! and each request the arena sends is a turn. The viewer follows the match
//! log the arena records (`--live`), locked to the seat's fog of war, and
//! waits at the window the request is for; the player selects units and
//! gives the protocol's commands with the mouse and keys, then ends the turn,
//! which answers the request with one `Orders` document. The arena validates
//! and records the orders like any seat's, so replays re-simulate them.
//!
//! The controls are the source game's defaults (`keymap`): left click
//! selects (Shift adds), left drag box-selects units, right click is the
//! context order (attack a visible enemy, move, a factory's rally point). M
//! and A arm a move or attack-move for the next left click (Shift keeps it
//! armed), S stops. Z/X/C/V/B open the selection's build bar tabs, whose items
//! the digit and letter rows pick by place (a structure then follows the
//! cursor until a left click places it; a unit is queued, Shift: 5). Alt+C
//! selects the commander, F the idle fabbers, Shift/Ctrl+Shift+F1-F10 and
//! Ctrl+Z the source's selection groups, T follows the selection, the arrow
//! keys move the camera, -/= set the speed, Ctrl+Space goes to the fighting,
//! Escape backs out. Two keys are ours, for the turn: Enter ends it and
//! Backspace takes back the last order.

use crate::fog::Fog;
use crate::inspect::Selected;
use crate::keymap::{self, Grid, Tab};
use crate::{CameraRig, HudPlayer, Playback, TEAM, Tracking, on_surface, place, to_bevy};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};
use vp_protocol::{Command, Orders, from_lat_lon, text};
use vp_sim::fixed::Fixed;
use vp_sim::{PlayerId, V3, World, map};

/// The endpoint a human seat is served on, and which seat it is.
pub struct Options {
    /// The seat's model id, which is also its agent name in the cluster
    /// config and its seat label in the log.
    pub agent: String,
    pub listen: String,
    pub seat: Option<usize>,
}

impl Options {
    /// `--play [--as NAME] [--listen ADDR] [--seat 0|1]`, or None without `--play`.
    pub fn parse(args: &[String]) -> Result<Option<Options>, String> {
        if !args.iter().any(|a| a == "--play") {
            return Ok(None);
        }
        let val = |flag: &str| {
            args.iter()
                .position(|a| a == flag)
                .and_then(|i| args.get(i + 1))
                .cloned()
        };
        Ok(Some(Options {
            agent: val("--as").unwrap_or_else(|| "human".into()),
            listen: val("--listen").unwrap_or_else(|| "127.0.0.1:18891".into()),
            seat: match val("--seat").as_deref() {
                None => None,
                Some("0") => Some(0),
                Some("1") => Some(1),
                Some(v) => return Err(format!("--seat: expected 0 or 1, got {v}")),
            },
        }))
    }

    /// The seat this player takes: `--seat`, or the seat the log labels
    /// with the agent's name.
    pub fn seat_in(&self, log: &vp_protocol::replay::ReplayLog) -> Result<usize, String> {
        if let Some(s) = self.seat {
            return Ok(s);
        }
        log.header
            .seats
            .iter()
            .position(|s| s.label == self.agent)
            .ok_or_else(|| {
                format!(
                    "no seat in the log is played by '{}' (seats: {:?}); pass --seat",
                    self.agent,
                    log.header
                        .seats
                        .iter()
                        .map(|s| &s.label)
                        .collect::<Vec<_>>()
                )
            })
    }
}

/// One request from the arena: the observation, and where the orders go.
pub struct Asked {
    prompt: String,
    reply: mpsc::Sender<String>,
}

/// What the endpoint answers when the player has closed the viewer.
const LEFT: &str = r#"{"intent":"the player has left","commands":[]}"#;

/// Serve the seat and wait for the arena's first request: once it comes, the
/// arena has written the log's header, so the viewer can open the log.
pub fn listen(opts: &Options) -> Result<(mpsc::Receiver<Asked>, Asked), String> {
    let listener = std::net::TcpListener::bind(&opts.listen)
        .map_err(|e| format!("cannot listen on {}: {e}", opts.listen))?;
    let (tx, rx) = mpsc::channel::<Asked>();
    let tx = Mutex::new(tx);
    let decide = Arc::new(move |_model: &str, prompt: &str| {
        let (reply, answer) = mpsc::channel();
        let asked = Asked {
            prompt: prompt.to_string(),
            reply,
        };
        let content = match tx.lock().map(|t| t.send(asked)) {
            Ok(Ok(())) => answer.recv().unwrap_or_else(|_| LEFT.into()),
            _ => LEFT.into(),
        };
        vp_bots::server::Reply {
            thinking: String::new(),
            content,
        }
    });
    let models = vec![opts.agent.clone()];
    std::thread::spawn(move || vp_bots::server::serve_with(listener, models, decide));
    println!(
        "vp-viewer: seat '{}' served on http://{}/v1; waiting for the arena's first turn",
        opts.agent, opts.listen
    );
    let first = rx
        .recv()
        .map_err(|_| "the endpoint stopped before the first turn".to_string())?;
    Ok((rx, first))
}

struct Turn {
    seen: text::Seen,
    reply: mpsc::Sender<String>,
}

#[derive(Resource)]
pub struct Play {
    pub seat: usize,
    rx: Mutex<mpsc::Receiver<Asked>>,
    turn: Option<Turn>,
    /// Orders given this turn, sent when the turn ends.
    orders: Vec<Command>,
    selection: Vec<u32>,
    /// The structure being placed (a roster index).
    placing: Option<usize>,
    /// The open build bar tab.
    tab: Option<Tab>,
    /// A command armed for the next left click (M, A).
    mode: Option<Mode>,
    /// The camera follows the selection (T).
    track: bool,
    left_down: Option<Vec2>,
    right_down: Option<Vec2>,
    turns_sent: u32,
    /// A short message for the player (why an order was not taken).
    note: String,
}

impl Play {
    pub fn new(seat: usize, rx: mpsc::Receiver<Asked>, first: Asked) -> Play {
        let mut p = Play {
            seat,
            rx: Mutex::new(rx),
            turn: None,
            orders: Vec::new(),
            selection: Vec::new(),
            placing: None,
            tab: None,
            mode: None,
            track: false,
            left_down: None,
            right_down: None,
            turns_sent: 0,
            note: String::new(),
        };
        p.take(first);
        p
    }

    fn me(&self) -> PlayerId {
        PlayerId(self.seat as u8)
    }

    fn take(&mut self, asked: Asked) {
        match text::parse(&asked.prompt) {
            Ok(seen) => {
                self.turn = Some(Turn {
                    seen,
                    reply: asked.reply,
                })
            }
            Err(e) => {
                // never leave the arena waiting on a turn the viewer cannot read
                self.note = format!("could not read the observation ({e}); passed the turn");
                let _ = asked.reply.send(r#"{"intent":"","commands":[]}"#.into());
            }
        }
    }

    /// The turn, once the replay stands at the moment it was asked for.
    fn ready<'a>(&'a self, pb: &Playback) -> Option<&'a Turn> {
        self.turn
            .as_ref()
            .filter(|t| pb.replayer.world.tick == t.seen.tick && !pb.replayer.done())
    }

    fn end_turn(&mut self) {
        let Some(turn) = self.turn.take() else { return };
        let orders = Orders {
            intent: summary(&self.orders),
            note: String::new(),
            commands: std::mem::take(&mut self.orders),
        };
        let json = serde_json::to_string(&orders).expect("orders serialise");
        let _ = turn.reply.send(json);
        self.placing = None;
        self.mode = None;
        self.turns_sent += 1;
        self.note.clear();
    }

    /// Give an order. Moves, attacks and stops replace the selected units'
    /// earlier ones this turn (the sim keeps only the last).
    fn order(&mut self, cmd: Command) {
        let ids: Vec<u32> = match &cmd {
            Command::Move { ids, .. } | Command::Attack { ids, .. } | Command::Stop { ids } => {
                ids.clone()
            }
            _ => Vec::new(),
        };
        if !ids.is_empty() {
            self.orders.retain_mut(|c| match c {
                Command::Move { ids: old, .. }
                | Command::Attack { ids: old, .. }
                | Command::Stop { ids: old } => {
                    old.retain(|i| !ids.contains(i));
                    !old.is_empty()
                }
                _ => true,
            });
        }
        match &cmd {
            // Fabbers now queue multiple builds cleanly! Only explicit
            // `replace: true` replaces earlier builds on that fabber this turn.
            Command::Build {
                fabber,
                replace: true,
                ..
            }
            | Command::Resume {
                fabber,
                replace: true,
                ..
            } => self.orders.retain(|c| {
                !matches!(c, Command::Build { fabber: f, .. } | Command::Resume { fabber: f, .. } if f == fabber)
            }),
            Command::Rally { factory, .. } => self
                .orders
                .retain(|c| !matches!(c, Command::Rally { factory: f, .. } if f == factory)),
            Command::Train {
                factory,
                def,
                count,
                ..
            } => {
                for c in &mut self.orders {
                    if let Command::Train {
                        factory: f,
                        def: d,
                        count: n,
                        ..
                    } = c
                        && f == factory
                        && d == def
                    {
                        *n = (*n + count).min(20);
                        return;
                    }
                }
            }
            _ => {}
        }
        self.orders.push(cmd);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Move,
    Attack,
}

/// The intent sent with the orders: what kinds of order the player gave.
fn summary(cmds: &[Command]) -> String {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for c in cmds {
        let k = match c {
            Command::Move { .. } => "move",
            Command::MoveGroup { .. } => "move_group",
            Command::Attack { .. } => "attack",
            Command::Build { .. } => "build",
            Command::Resume { .. } => "resume",
            Command::Cancel { .. } => "cancel",
            Command::Train { .. } => "train",
            Command::Repeat { .. } => "repeat",
            Command::Rally { .. } => "rally",
            Command::SetStance { .. } => "stance",
            Command::Repair { .. } => "repair",
            Command::Reclaim { .. } => "reclaim",
            Command::Guard { .. } => "guard",
            Command::Patrol { .. } => "patrol",
            Command::LaunchNuke { .. } => "launch_nuke",
            Command::LinkTeleporter { .. } => "link_teleporter",
            Command::Airlift { .. } => "airlift",
            Command::LaunchPods { .. } => "launch_pods",
            Command::Transfer { .. } => "transfer",
            Command::LaunchPlanet { .. } => "launch_planet",
            Command::FireAnnihilaser { .. } => "fire_annihilaser",
            Command::Stop { .. } => "stop",
        };
        match counts.iter_mut().find(|(n, _)| *n == k) {
            Some((_, n)) => *n += 1,
            None => counts.push((k, 1)),
        }
    }
    if counts.is_empty() {
        return "human: no new orders".into();
    }
    let parts: Vec<String> = counts.iter().map(|(k, n)| format!("{k} x{n}")).collect();
    format!("human: {}", parts.join(", "))
}

/// Run a viewer system only when nobody is playing (inspection by click and
/// the fog-of-war toggle are the player's own controls in play mode).
pub fn watching(play: Option<Res<Play>>) -> bool {
    play.is_none()
}

pub struct PlayPlugin;

impl Plugin for PlayPlugin {
    fn build(&self, app: &mut App) {
        // the arrow keys move the camera, as in the source; WASD are its
        // build and selection keys
        app.insert_resource(Grid::load())
            .insert_resource(crate::CameraKeys {
                pan: [
                    KeyCode::ArrowUp,
                    KeyCode::ArrowDown,
                    KeyCode::ArrowRight,
                    KeyCode::ArrowLeft,
                ],
                turn: None,
                director: None,
                grid: None,
            })
            .add_systems(Startup, spawn_panel)
            .add_systems(
                Update,
                (
                    receive,
                    mouse,
                    keys,
                    draw,
                    panel,
                    mask_hud.after(crate::hud),
                    // the director follows fighting the seat may not see
                    no_director.after(crate::camera_control),
                )
                    .chain()
                    .after(crate::advance),
            );
    }
}

fn receive(mut play: ResMut<Play>) {
    let asked = play.rx.lock().ok().and_then(|rx| rx.try_recv().ok());
    if let Some(a) = asked {
        play.take(a);
    }
}

/// Move the camera's focus across the flat battlefield, keeping forward level.
fn look_at(rig: &mut CameraRig, p: Vec3) {
    rig.focus = on_surface(p, 0.0);
    rig.forward = Vec3::new(rig.forward.x, 0.0, rig.forward.z).normalize_or(Vec3::NEG_Z);
}

fn no_director(mut rig: ResMut<CameraRig>) {
    rig.director = false;
}

// ---------------------------------------------------------------- geometry

/// Flat battlefield coordinates `(lat, lon)` in `seat`'s frame for a viewer point.
fn lat_lon(seat: usize, p: Vec3) -> (f32, f32) {
    let (la, lo) = vp_protocol::to_lat_lon(PlayerId(seat as u8), crate::planet::from_bevy(p));
    let round = |v: f64| ((v * 100.0).round() / 100.0) as f32;
    (round(la), round(lo))
}

/// Where a ray meets the flat `y = 0` ground plane, if it does.
fn ground(ray: Ray3d) -> Option<Vec3> {
    let (o, d) = (ray.origin, *ray.direction);
    if d.y.abs() <= 1e-5 {
        return None;
    }
    let t = -o.y / d.y;
    (t > 0.0).then(|| on_surface(o + d * t, 0.0))
}

/// The nearest visible thing under the ray, by its body sphere (as the
/// inspector picks).
fn under(ray: Ray3d, pb: &Playback, tracking: &Tracking, fog: &Fog) -> Option<u32> {
    let (o, dir) = (ray.origin, *ray.direction);
    let limit = ground(ray).map_or(f32::MAX, |g| (g - o).length());
    let frac = pb.acc.clamp(0.0, 1.0);
    let mut best: Option<(f32, u32)> = None;
    for (&id, t) in tracking.0.iter().filter(|(id, _)| !fog.hidden.contains(id)) {
        let p = place(t, frac);
        let centre = p + Vec3::Y * t.size * 0.4;
        let r = (t.size * 0.65).max(2.5);
        let v = centre - o;
        let along = v.dot(dir);
        if along <= 0.0 || along > limit + r {
            continue;
        }
        if v.length_squared() - along * along <= r * r && best.is_none_or(|(d, _)| along < d) {
            best = Some((along, id));
        }
    }
    best.map(|(_, id)| id)
}

/// Whether a structure may go at (lat, lon), by the checks `World::order_build`
/// makes, and where it would stand (extractors snap onto their spot).
fn site(w: &World, me: PlayerId, def: usize, lat: f32, lon: f32) -> (V3, Result<(), String>) {
    let pos = map::surface(from_lat_lon(me, lat, lon));
    let u = &w.roster.units[def];
    let pos = if u.id.ends_with("metal_extractor") || u.id.ends_with("metal_extractor_adv") {
        match w.map.spot_near(pos, Fixed::from_int(16)) {
            None => return (pos, Err("extractors go on a metal spot".into())),
            // our own unfinished extractor: the order resumes it
            Some(s) if w.foundation_at(me, def, w.map.metal_spots[s].pos).is_some() => {
                return (w.map.metal_spots[s].pos, Ok(()));
            }
            Some(s) if w.taken_metal_spots().contains(&s) => {
                return (w.map.metal_spots[s].pos, Err("that spot is taken".into()));
            }
            Some(s) => w.map.metal_spots[s].pos,
        }
    } else {
        pos
    };
    if w.foundation_at(me, def, pos).is_some() {
        return (pos, Ok(()));
    }
    if !w.site_fits_terrain(def, pos) {
        let r = match u.site {
            vp_sim::roster::Site::Land => "needs open ground",
            vp_sim::roster::Site::LandOrWater => "needs open ground or open water",
            vp_sim::roster::Site::Water => "needs open water",
        };
        return (pos, Err(r.into()));
    }
    if !w.site_clear(def, pos) {
        return (pos, Err("overlaps another structure".into()));
    }
    (pos, Ok(()))
}

// ---------------------------------------------------------------- menu

/// One thing the selection can build or train, where it sits on the build bar.
#[derive(Clone, Copy)]
struct Entry {
    def: usize,
    tab: Tab,
    row: usize,
    col: usize,
}

impl Entry {
    fn key(&self) -> Option<KeyCode> {
        keymap::item_key(self.row, self.col)
    }
}

/// What the selection can build or train.
struct Menu {
    /// The fabber that builds, or the factories that train.
    fabber: Option<u32>,
    factories: Vec<u32>,
    entries: Vec<Entry>,
}

impl Menu {
    /// The tabs that hold something, in the build bar's order.
    fn tabs(&self) -> Vec<Tab> {
        Tab::ALL
            .into_iter()
            .filter(|t| self.entries.iter().any(|e| e.tab == *t))
            .collect()
    }

    fn in_tab(&self, tab: Tab) -> Vec<Entry> {
        let mut v: Vec<Entry> = self
            .entries
            .iter()
            .filter(|e| e.tab == tab)
            .copied()
            .collect();
        v.sort_by_key(|e| (e.row, e.col));
        v
    }
}

/// The tab a unit the build bar does not place goes on, after its keyed rows.
fn fallback_tab(u: &vp_sim::roster::UnitDef) -> Tab {
    if u.is_structure {
        if u.is_factory {
            Tab::Factory
        } else if u.weapons.is_empty() {
            Tab::Utility
        } else {
            Tab::Combat
        }
    } else if u.is_orbital {
        Tab::Orbital
    } else if u.is_air {
        Tab::Air
    } else if u.is_naval {
        Tab::Sea
    } else if u.types.iter().any(|t| t == "UNITTYPE_Bot") {
        Tab::Bot
    } else {
        Tab::Vehicle
    }
}

fn menu(play: &Play, w: &World, grid: &Grid) -> Menu {
    let me = play.me();
    let offered: Vec<&str> = play
        .turn
        .as_ref()
        .map(|t| t.seen.buildable.iter().map(|b| b.def.as_str()).collect())
        .unwrap_or_default();
    let mine = |id: &u32| {
        w.entity(*id)
            .filter(|e| e.owner == me && !e.under_construction)
    };
    let fabber = play.selection.iter().copied().find(|id| {
        mine(id).is_some_and(|e| {
            let d = &w.roster.units[e.def];
            !d.is_structure && d.build_power > Fixed::ZERO
        })
    });
    let factories: Vec<u32> = play
        .selection
        .iter()
        .copied()
        .filter(|id| mine(id).is_some_and(|e| w.roster.units[e.def].is_factory))
        .collect();
    let builder = fabber.or(factories.first().copied());
    let mut entries = Vec::new();
    if let Some(b) = builder.and_then(|id| w.entity(id)) {
        let bd = &w.roster.units[b.def];
        let mut extra: HashMap<Tab, usize> = HashMap::new();
        let mut defs: Vec<usize> = (0..w.roster.units.len())
            .filter(|&i| {
                let u = &w.roster.units[i];
                !u.is_commander
                    && u.is_structure == fabber.is_some()
                    && bd.buildable.matches(&u.types)
                    && (offered.is_empty() || offered.contains(&u.id.as_str()))
            })
            .collect();
        defs.sort_by_key(|&i| (w.roster.units[i].tier, w.roster.units[i].cost));
        for def in defs {
            let u = &w.roster.units[def];
            let (tab, row, col) = match grid.0.get(&u.id) {
                Some(&cell) => cell,
                None => {
                    // past the keyed rows, in cost order
                    let tab = fallback_tab(u);
                    let n = extra.entry(tab).or_default();
                    *n += 1;
                    (tab, 3 + (*n - 1) / 8, (*n - 1) % 8)
                }
            };
            entries.push(Entry { def, tab, row, col });
        }
    }
    Menu {
        fabber,
        factories: if fabber.is_some() {
            Vec::new()
        } else {
            factories
        },
        entries,
    }
}

/// Pick an entry: place a structure, or queue units at every selected
/// factory that can train them (Shift: five).
fn choose(play: &mut Play, w: &World, m: &Menu, def: usize, five: bool) {
    if m.fabber.is_some() {
        play.placing = Some(def);
        return;
    }
    let u = &w.roster.units[def];
    for &f in &m.factories {
        let fd = &w.roster.units[w.entity(f).map_or(0, |e| e.def)];
        if fd.buildable.matches(&u.types) {
            play.order(Command::Train {
                factory: f,
                def: u.id.clone(),
                count: if five { 5 } else { 1 },
                repeat: None,
                replace: false,
            });
        }
    }
}

// ---------------------------------------------------------------- input

const TAB_SLOTS: usize = 10;
const ITEM_SLOTS: usize = 40;

#[derive(Component)]
struct PlayPanel;
#[derive(Component)]
struct PanelHead;
#[derive(Component)]
struct PanelBody;
#[derive(Component)]
struct PanelOrders;
/// A tab button, by its place among the selection's tabs.
#[derive(Component)]
struct TabSlot(usize);
/// An item button, by its place in the open tab.
#[derive(Component)]
struct ItemSlot(usize);
#[derive(Component)]
struct DragBox;

fn spawn_panel(mut commands: Commands) {
    let cell = |c: Color| {
        (
            Node {
                padding: UiRect::axes(px(6), px(2)),
                margin: UiRect::all(px(1)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(c),
            children![crate::text("", 13.0, Color::srgb(0.85, 0.92, 1.0))],
        )
    };
    let row = || Node {
        flex_direction: FlexDirection::Row,
        flex_wrap: FlexWrap::Wrap,
        margin: UiRect::vertical(px(3)),
        ..default()
    };
    let tabs = commands
        .spawn(row())
        .with_children(|p| {
            for i in 0..TAB_SLOTS {
                p.spawn((TabSlot(i), cell(Color::srgba(0.16, 0.2, 0.3, 0.9))));
            }
        })
        .id();
    let items = commands
        .spawn(row())
        .with_children(|p| {
            for i in 0..ITEM_SLOTS {
                p.spawn((ItemSlot(i), cell(Color::srgba(0.1, 0.16, 0.24, 0.9))));
            }
        })
        .id();
    let head = commands
        .spawn((PanelHead, crate::text("", 18.0, Color::WHITE)))
        .id();
    let body = commands
        .spawn((
            PanelBody,
            crate::text("", 14.0, Color::srgb(0.85, 0.9, 1.0)),
        ))
        .id();
    let orders = commands
        .spawn((
            PanelOrders,
            crate::text("", 14.0, Color::srgb(0.85, 0.9, 1.0)),
        ))
        .id();
    commands
        .spawn((
            PlayPanel,
            Node {
                position_type: PositionType::Absolute,
                left: px(12),
                bottom: px(46),
                width: px(500),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(px(10)),
                border: UiRect::left(px(3)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.01, 0.02, 0.04, 0.82)),
            BorderColor::all(Color::WHITE),
        ))
        .add_children(&[head, body, tabs, items, orders]);
    commands.spawn((
        DragBox,
        Node {
            position_type: PositionType::Absolute,
            border: UiRect::all(px(1)),
            display: Display::None,
            ..default()
        },
        BorderColor::all(Color::srgba(0.6, 1.0, 0.7, 0.9)),
        BackgroundColor(Color::srgba(0.6, 1.0, 0.7, 0.08)),
    ));
}

/// A UI node's rectangle in logical window pixels.
fn rect(node: &ComputedNode, at: &UiGlobalTransform) -> Rect {
    let k = node.inverse_scale_factor();
    Rect::from_center_size(at.translation * k, node.size() * k)
}

/// Give the order the mouse asked for at a point: `attack` on an enemy, or
/// a move (an attack-move with `attack_move`) or rally point on the ground.
fn order_at(
    play: &mut Play,
    world: &World,
    target: Option<u32>,
    ground_at: Option<Vec3>,
    attack_move: bool,
) {
    let me = play.me();
    let kind = |id: &u32, f: &dyn Fn(&vp_sim::roster::UnitDef) -> bool| {
        world
            .entity(*id)
            .is_some_and(|e| e.owner == me && f(&world.roster.units[e.def]))
    };
    let mobile: Vec<u32> = play
        .selection
        .iter()
        .copied()
        .filter(|id| kind(id, &|d| !d.is_structure))
        .collect();
    let factories: Vec<u32> = play
        .selection
        .iter()
        .copied()
        .filter(|id| kind(id, &|d| d.is_factory))
        .collect();
    match (target, ground_at) {
        (Some(t), _) if !mobile.is_empty() => play.order(Command::Attack {
            ids: mobile,
            target: t,
        }),
        (_, Some(g)) => {
            let (lat, lon) = lat_lon(play.seat, g);
            if !mobile.is_empty() {
                play.order(Command::Move {
                    ids: mobile,
                    lat,
                    lon,
                    attack_move,
                });
            }
            for f in factories {
                play.order(Command::Rally {
                    factory: f,
                    lat,
                    lon,
                });
            }
        }
        _ => {}
    }
}

fn mouse(
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cams: Query<(&Camera, &GlobalTransform), With<crate::MainCamera>>,
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    fog: Res<Fog>,
    grid: Res<Grid>,
    mut play: ResMut<Play>,
    mut inspected: ResMut<Selected>,
    panel: Query<(&ComputedNode, &UiGlobalTransform), With<PlayPanel>>,
    tab_slots: Query<(&TabSlot, &Node, &ComputedNode, &UiGlobalTransform)>,
    item_slots: Query<(&ItemSlot, &Node, &ComputedNode, &UiGlobalTransform)>,
    mut drag: Query<&mut Node, (With<DragBox>, Without<TabSlot>, Without<ItemSlot>)>,
) {
    let (Ok(window), Ok((cam, cam_t))) = (windows.single(), cams.single()) else {
        return;
    };
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let world = &pb.replayer.world;
    let seat = play.seat;
    let me = play.me();
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let ready = play.ready(&pb).is_some();

    // The panel takes its own clicks: a tab opens, an item is picked.
    let over_panel = panel
        .single()
        .is_ok_and(|(n, t)| rect(n, t).contains(cursor));
    if over_panel {
        if buttons.just_pressed(MouseButton::Left) && ready {
            let hit = |n: &Node, c: &ComputedNode, t: &UiGlobalTransform| {
                n.display != Display::None && rect(c, t).contains(cursor)
            };
            let m = menu(&play, world, &grid);
            if let Some((TabSlot(i), ..)) = tab_slots.iter().find(|(_, n, c, t)| hit(n, c, t)) {
                let tab = m.tabs().get(*i).copied();
                play.tab = if play.tab == tab { None } else { tab };
            }
            if let (Some(tab), Some((ItemSlot(i), ..))) = (
                play.tab,
                item_slots.iter().find(|(_, n, c, t)| hit(n, c, t)),
            ) && let Some(e) = m.in_tab(tab).get(*i)
            {
                choose(&mut play, world, &m, e.def, shift);
            }
        }
        play.left_down = None;
        return;
    }
    // ...and so does the inspector (bottom right, as `inspect::pick` keeps it).
    let over_inspector = inspected.0.is_some()
        && cursor.x > window.width() - 560.0
        && cursor.y > window.height() * 0.45;

    if buttons.just_pressed(MouseButton::Left) && !over_inspector {
        play.left_down = Some(cursor);
    }
    if buttons.just_pressed(MouseButton::Right) {
        play.right_down = Some(cursor);
    }
    let Ok(mut boxn) = drag.single_mut() else {
        return;
    };
    let commanding = play.placing.is_some() || play.mode.is_some();
    if let Some(start) = play.left_down
        && buttons.pressed(MouseButton::Left)
        && !commanding
        && start.distance(cursor) > 6.0
    {
        let r = Rect::from_corners(start, cursor);
        boxn.display = Display::Flex;
        boxn.left = px(r.min.x);
        boxn.top = px(r.min.y);
        boxn.width = px(r.width());
        boxn.height = px(r.height());
    } else {
        boxn.display = Display::None;
    }

    if buttons.just_released(MouseButton::Left)
        && let Some(start) = play.left_down.take()
    {
        let Ok(ray) = cam.viewport_to_world(cam_t, cursor) else {
            return;
        };
        if let Some(def) = play.placing {
            // place the structure
            let (Some(fabber), Some(g)) = (menu(&play, world, &grid).fabber, ground(ray)) else {
                return;
            };
            if !ready {
                return;
            }
            let (lat, lon) = lat_lon(seat, g);
            let (_, ok) = site(world, me, def, lat, lon);
            match ok {
                Ok(()) => {
                    play.order(Command::Build {
                        fabber,
                        def: world.roster.units[def].id.clone(),
                        lat,
                        lon,
                        replace: false,
                    });
                    if !shift {
                        play.placing = None;
                    }
                    play.note.clear();
                }
                Err(e) => play.note = format!("cannot build there: {e}"),
            }
        } else if let Some(mode) = play.mode {
            // a command mode (M, A) takes the click as its target
            if !ready {
                return;
            }
            let target = under(ray, &pb, &tracking, &fog)
                .filter(|id| world.entity(*id).is_some_and(|e| e.owner != me));
            let target = target.filter(|_| mode == Mode::Attack);
            order_at(&mut play, world, target, ground(ray), mode == Mode::Attack);
            if !shift {
                play.mode = None;
            }
        } else if start.distance(cursor) > 6.0 {
            // box select own units (not structures) facing the camera
            let r = Rect::from_corners(start, cursor);
            let picked = on_screen(
                world,
                &tracking,
                &pb,
                cam,
                cam_t,
                me,
                |p| r.contains(p),
                |d| !d.is_structure,
            );
            if !shift {
                play.selection.clear();
            }
            for id in picked {
                if !play.selection.contains(&id) {
                    play.selection.push(id);
                }
            }
            play.tab = None;
            inspected.0 = play.selection.first().copied();
        } else {
            match under(ray, &pb, &tracking, &fog) {
                Some(id) if world.entity(id).is_some_and(|e| e.owner == me) => {
                    if shift {
                        if let Some(i) = play.selection.iter().position(|x| *x == id) {
                            play.selection.remove(i);
                        } else {
                            play.selection.push(id);
                        }
                    } else {
                        play.selection = vec![id];
                    }
                    play.tab = None;
                    inspected.0 = Some(id);
                }
                // an enemy: inspect it, keep the selection
                Some(id) => inspected.0 = Some(id),
                None => {
                    if !shift {
                        play.selection.clear();
                        play.tab = None;
                    }
                    inspected.0 = play.selection.first().copied();
                }
            }
        }
    }

    // Right click: cancels a placement or command mode, else the context
    // order (attack an enemy, move, rally). A right drag orbits the camera.
    if buttons.just_released(MouseButton::Right)
        && let Some(start) = play.right_down.take()
        && start.distance(cursor) <= 4.0
    {
        if play.placing.take().is_some() || play.mode.take().is_some() {
            return;
        }
        let Ok(ray) = cam.viewport_to_world(cam_t, cursor) else {
            return;
        };
        if !ready || play.selection.is_empty() {
            return;
        }
        let target = under(ray, &pb, &tracking, &fog)
            .filter(|id| world.entity(*id).is_some_and(|e| e.owner != me));
        order_at(&mut play, world, target, ground(ray), false);
    }
}

/// Own things on screen (facing the camera, inside the window) whose screen
/// position passes `inside` and whose def passes `want`, by id.
fn on_screen(
    world: &World,
    tracking: &Tracking,
    pb: &Playback,
    cam: &Camera,
    cam_t: &GlobalTransform,
    me: PlayerId,
    inside: impl Fn(Vec2) -> bool,
    want: impl Fn(&vp_sim::roster::UnitDef) -> bool,
) -> Vec<u32> {
    let eye = cam_t.translation();
    let frac = pb.acc.clamp(0.0, 1.0);
    let mut picked: Vec<u32> = tracking
        .0
        .iter()
        .filter(|(id, _)| {
            world
                .entity(**id)
                .is_some_and(|e| e.owner == me && want(&world.roster.units[e.def]))
        })
        .filter_map(|(&id, t)| {
            let p = place(t, frac);
            ((eye - p).y > -10.0)
                .then(|| cam.world_to_viewport(cam_t, p).ok())
                .flatten()
                .filter(|s| inside(*s))
                .map(|_| id)
        })
        .collect();
    picked.sort_unstable();
    picked
}

/// The source game's selection keys, by their default bindings.
#[derive(Clone, Copy)]
enum Pick {
    IdleFabbers,
    Factories,
    IdleFactories,
    Combat,
    Land,
    Air,
    Naval,
    Matching,
}

fn combat(d: &vp_sim::roster::UnitDef) -> bool {
    !d.is_structure && !d.is_commander && !d.is_fabber && !d.weapons.is_empty()
}

fn select_keys(keys: &ButtonInput<KeyCode>) -> Option<(Pick, bool)> {
    use KeyCode::*;
    let shift = keys.any_pressed([ShiftLeft, ShiftRight]);
    let ctrl = keys.any_pressed([ControlLeft, ControlRight]);
    let alt = keys.any_pressed([AltLeft, AltRight]);
    let p = |k| keys.just_pressed(k);
    // (pick, on screen only)
    match (ctrl, shift, alt) {
        (false, false, false) if p(KeyF) => Some((Pick::IdleFabbers, false)),
        (false, true, false) if p(F1) => Some((Pick::Factories, false)),
        (false, true, false) if p(F2) => Some((Pick::IdleFactories, false)),
        (false, true, false) if p(F3) => Some((Pick::Factories, true)),
        (false, true, false) if p(F4) => Some((Pick::IdleFactories, true)),
        (false, true, false) if p(F5) => Some((Pick::Combat, true)),
        (true, true, false) if p(F6) => Some((Pick::Combat, false)),
        (true, true, false) if p(F7) => Some((Pick::Land, false)),
        (true, true, false) if p(F8) => Some((Pick::Air, true)),
        (true, true, false) if p(F9) => Some((Pick::Air, false)),
        (true, true, false) if p(F10) => Some((Pick::Naval, true)),
        (true, true, false) if p(F4) => Some((Pick::Naval, false)),
        (true, false, false) if p(KeyZ) => Some((Pick::Matching, true)),
        _ => None,
    }
}

fn keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut pb: ResMut<Playback>,
    mut play: ResMut<Play>,
    mut inspected: ResMut<Selected>,
    mut rig: ResMut<CameraRig>,
    grid: Res<Grid>,
    tracking: Res<Tracking>,
    fog: Res<Fog>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cams: Query<(&Camera, &GlobalTransform), With<crate::MainCamera>>,
) {
    let Ok(window) = windows.single() else { return };
    // keys pressed in a console window are that window's
    if !window.focused {
        return;
    }
    use KeyCode::*;
    let shift = keys.any_pressed([ShiftLeft, ShiftRight]);
    let ctrl = keys.any_pressed([ControlLeft, ControlRight]);
    let alt = keys.any_pressed([AltLeft, AltRight]);
    let plain = !ctrl && !alt;
    let me = play.me();
    {
        let world = &pb.replayer.world;
        // drop what has died or is no longer ours
        play.selection
            .retain(|id| world.entity(*id).is_some_and(|e| e.owner == me));
    }

    // game speed and pause, as the source binds them
    if keys.just_pressed(Minus) || keys.just_pressed(Equal) {
        let i = crate::SPEEDS
            .iter()
            .position(|s| (*s - pb.speed).abs() < 1e-3)
            .unwrap_or(2);
        let i = if keys.just_pressed(Minus) {
            i.saturating_sub(1)
        } else {
            (i + 1).min(crate::SPEEDS.len() - 1)
        };
        pb.speed = crate::SPEEDS[i];
    }
    if keys.just_pressed(Pause) {
        pb.paused = !pb.paused;
    }
    let world = &pb.replayer.world;

    if keys.just_pressed(Escape) {
        if play.placing.take().is_none() && play.mode.take().is_none() && play.tab.take().is_none()
        {
            play.selection.clear();
            inspected.0 = None;
        }
    }
    // Alt+C selects the commander
    if alt
        && keys.just_pressed(KeyC)
        && let Some(c) = world.players[play.seat].commander
    {
        play.selection = vec![c];
        play.tab = None;
        inspected.0 = Some(c);
    }
    // T (or Shift+T) follows the selection with the camera; the arrow keys let go
    if !ctrl && keys.just_pressed(KeyT) && play.tab.is_none() {
        play.track = !play.track;
    }
    if keys.any_pressed([ArrowUp, ArrowDown, ArrowLeft, ArrowRight]) {
        play.track = false;
    }
    // Ctrl+Space goes to the fighting: an own unit with a target in sight
    if ctrl && keys.just_pressed(Space) {
        let fight = world.entities.iter().find(|e| {
            e.owner == me
                && e.target
                    .is_some_and(|t| world.entity(t).is_some() && !fog.hidden.contains(&t))
        });
        if let Some(e) = fight {
            look_at(&mut rig, on_surface(to_bevy(e.pos), 0.0));
            play.track = false;
        }
    }
    if play.track && !play.selection.is_empty() {
        let frac = pb.acc.clamp(0.0, 1.0);
        let sum: Vec3 = play
            .selection
            .iter()
            .filter_map(|id| tracking.0.get(id))
            .map(|t| place(t, frac))
            .sum();
        if sum != Vec3::ZERO {
            look_at(&mut rig, on_surface(sum, 0.0));
        }
    }
    // selection keys
    if play.tab.is_none()
        && let Some((pick, screen)) = select_keys(&keys)
        && let Ok((cam, cam_t)) = cams.single()
    {
        let size = Vec2::new(window.width(), window.height());
        let inside = |p: Vec2| !screen || Rect::from_corners(Vec2::ZERO, size).contains(p);
        let matching: Vec<usize> = play
            .selection
            .iter()
            .filter_map(|id| world.entity(*id).map(|e| e.def))
            .collect();
        let idle = |id: &u32| {
            world
                .entity(*id)
                .is_some_and(|e| matches!(e.order, vp_sim::sim::Order::Idle) && e.queue.is_empty())
        };
        let mut ids = on_screen(
            world,
            &tracking,
            &pb,
            cam,
            cam_t,
            me,
            inside,
            |d| match pick {
                Pick::IdleFabbers => d.is_fabber && !d.is_structure && !d.is_commander,
                Pick::Factories | Pick::IdleFactories => d.is_factory,
                Pick::Combat => combat(d),
                Pick::Land => combat(d) && !d.is_air && !d.is_naval && !d.is_orbital,
                Pick::Air => combat(d) && d.is_air,
                Pick::Naval => combat(d) && d.is_naval,
                Pick::Matching => true,
            },
        );
        match pick {
            Pick::IdleFabbers | Pick::IdleFactories => ids.retain(idle),
            Pick::Matching => {
                ids.retain(|id| world.entity(*id).is_some_and(|e| matching.contains(&e.def)))
            }
            _ => {}
        }
        play.selection = ids;
        inspected.0 = play.selection.first().copied();
    }

    if play.ready(&pb).is_none() {
        return;
    }
    if plain && (keys.just_pressed(Enter) || keys.just_pressed(NumpadEnter)) {
        play.end_turn();
        return;
    }
    if plain && keys.just_pressed(Backspace) {
        play.orders.pop();
    }
    let m = menu(&play, world, &grid);
    // a tab key opens (or closes) that tab of the selection's build bar
    if plain && !shift {
        let tab = m
            .tabs()
            .into_iter()
            .find(|t| keys.just_pressed(t.key()) && t.structures() == m.fabber.is_some());
        if let Some(tab) = tab {
            play.tab = if play.tab == Some(tab) {
                None
            } else {
                Some(tab)
            };
            return;
        }
    }
    // inside an open tab the letters and digits pick items
    if let Some(tab) = play.tab {
        if !plain {
            return;
        }
        let entry = m
            .in_tab(tab)
            .into_iter()
            .find(|e| e.key().is_some_and(|k| keys.just_pressed(k)));
        if let Some(e) = entry {
            choose(&mut play, world, &m, e.def, shift);
        }
        return;
    }
    if !plain || play.selection.is_empty() {
        return;
    }
    if keys.just_pressed(KeyM) {
        play.mode = Some(Mode::Move);
    }
    if keys.just_pressed(KeyA) {
        play.mode = Some(Mode::Attack);
    }
    if keys.just_pressed(KeyS) {
        let ids = play.selection.clone();
        play.order(Command::Stop { ids });
    }
}

// ---------------------------------------------------------------- drawing

fn ring(gizmos: &mut Gizmos, p: Vec3, r: f32, col: Color) {
    let up = Vec3::Y;
    let iso = Isometry3d::new(p + up * 0.5, Quat::from_rotation_arc(Vec3::Z, up));
    gizmos.circle(iso, r, col).resolution(40);
}

/// A terrain-hugging line just above the flat ground relief.
fn arc(gizmos: &mut Gizmos, a: Vec3, b: Vec3, col: Color) {
    let n = (a.distance(b) / 14.0).clamp(1.0, 64.0) as usize;
    let pts = (0..=n).map(|i| on_surface(a.lerp(b, i as f32 / n as f32), 1.0));
    gizmos.linestrip(pts, col);
}

fn draw(
    play: Res<Play>,
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cams: Query<(&Camera, &GlobalTransform), With<crate::MainCamera>>,
    mut gizmos: Gizmos,
) {
    let world = &pb.replayer.world;
    let me = play.me();
    let frac = pb.acc.clamp(0.0, 1.0);
    let pos = |id: u32| tracking.0.get(&id).map(|t| (place(t, frac), t.size));
    let own = TEAM[play.seat % 2];
    for &id in &play.selection {
        if let Some((p, s)) = pos(id) {
            ring(&mut gizmos, p, s * 0.75 + 2.5, own.with_alpha(0.9));
        }
    }
    let at = |lat: f32, lon: f32| on_surface(to_bevy(from_lat_lon(me, lat, lon)), 0.0);
    let go = Color::srgba(0.5, 1.0, 0.6, 0.85);
    let fight = Color::srgba(1.0, 0.6, 0.2, 0.85);
    let hit = Color::srgba(1.0, 0.3, 0.25, 0.9);
    for c in &play.orders {
        match c {
            Command::Move {
                ids,
                lat,
                lon,
                attack_move,
            } => {
                let g = at(*lat, *lon);
                let col = if *attack_move { fight } else { go };
                ring(&mut gizmos, g, 6.0, col);
                for id in ids {
                    if let Some((p, _)) = pos(*id) {
                        arc(&mut gizmos, p, g, col);
                    }
                }
            }
            Command::Attack { ids, target } => {
                if let Some((q, s)) = pos(*target) {
                    ring(&mut gizmos, q, s * 0.75 + 3.0, hit);
                    for id in ids {
                        if let Some((p, _)) = pos(*id) {
                            arc(&mut gizmos, p, q, hit);
                        }
                    }
                }
            }
            Command::Build {
                fabber,
                def,
                lat,
                lon,
                ..
            } => {
                let Some(d) = world.roster.index(def) else {
                    continue;
                };
                let (spot, ok) = site(world, me, d, *lat, *lon);
                let g = on_surface(to_bevy(spot), 0.0);
                let r = world.roster.units[d].placement.to_f64() as f32;
                ring(
                    &mut gizmos,
                    g,
                    r.max(3.0),
                    if ok.is_ok() { go } else { hit },
                );
                if let Some((p, _)) = pos(*fabber) {
                    arc(&mut gizmos, p, g, go.with_alpha(0.5));
                }
            }
            Command::Resume { fabber, target, .. } => {
                if let (Some((p, _)), Some((q, s))) = (pos(*fabber), pos(*target)) {
                    ring(&mut gizmos, q, s * 0.75 + 3.0, go);
                    arc(&mut gizmos, p, q, go.with_alpha(0.5));
                }
            }
            Command::Rally { factory, lat, lon } => {
                let g = at(*lat, *lon);
                ring(&mut gizmos, g, 4.0, own);
                if let Some((p, _)) = pos(*factory) {
                    arc(&mut gizmos, p, g, own.with_alpha(0.6));
                }
            }
            Command::Stop { .. }
            | Command::Train { .. }
            | Command::MoveGroup { .. }
            | Command::Cancel { .. }
            | Command::Repeat { .. }
            | Command::SetStance { .. }
            | Command::Repair { .. }
            | Command::Reclaim { .. }
            | Command::Guard { .. }
            | Command::Patrol { .. }
            | Command::LaunchNuke { .. }
            | Command::LinkTeleporter { .. }
            | Command::Airlift { .. }
            | Command::LaunchPods { .. }
            | Command::Transfer { .. }
            | Command::LaunchPlanet { .. }
            | Command::FireAnnihilaser { .. } => {}
        }
    }
    // the structure being placed follows the cursor
    let (Some(def), Ok(window), Ok((cam, cam_t))) = (play.placing, windows.single(), cams.single())
    else {
        return;
    };
    let Some(g) = window
        .cursor_position()
        .and_then(|c| cam.viewport_to_world(cam_t, c).ok())
        .and_then(ground)
    else {
        return;
    };
    let (lat, lon) = lat_lon(play.seat, g);
    let (spot, ok) = site(world, me, def, lat, lon);
    let r = world.roster.units[def].placement.to_f64() as f32;
    let col = if ok.is_ok() { go } else { hit };
    let g = on_surface(to_bevy(spot), 0.0);
    ring(&mut gizmos, g, r.max(3.0), col);
    ring(&mut gizmos, g, r.max(3.0) * 0.6, col.with_alpha(0.5));
}

fn describe(c: &Command, w: &World) -> String {
    let name = |id: u32| {
        w.entity(id)
            .map(|e| format!("#{id} {}", w.roster.units[e.def].name))
            .unwrap_or(format!("#{id}"))
    };
    let group = |ids: &[u32]| match ids {
        [one] => name(*one),
        _ => format!("{} units", ids.len()),
    };
    let short = |def: &str| def.rsplit('/').next().unwrap_or(def).to_string();
    match c {
        Command::Move {
            ids,
            lat,
            lon,
            attack_move,
        } => format!(
            "{} {} to ({lat:.1}, {lon:.1})",
            if *attack_move { "attack-move" } else { "move" },
            group(ids)
        ),
        Command::MoveGroup {
            group,
            lat,
            lon,
            attack_move,
        } => format!(
            "{} group {group} to ({lat:.1}, {lon:.1})",
            if *attack_move { "attack-move" } else { "move" }
        ),
        Command::Attack { ids, target } => format!("{} attack {}", group(ids), name(*target)),
        Command::Build {
            fabber,
            def,
            lat,
            lon,
            ..
        } => format!(
            "{} builds {} at ({lat:.1}, {lon:.1})",
            name(*fabber),
            short(def)
        ),
        Command::Resume { fabber, target, .. } => {
            format!("{} resumes {}", name(*fabber), name(*target))
        }
        Command::Cancel { target } => format!("cancel {}", name(*target)),
        Command::Train {
            factory,
            def,
            count,
            ..
        } => format!("{} trains {} x{count}", name(*factory), short(def)),
        Command::Repeat { factory, enabled } => {
            format!("{} repeat={enabled}", name(*factory))
        }
        Command::Rally { factory, lat, lon } => {
            format!("{} rally at ({lat:.1}, {lon:.1})", name(*factory))
        }
        Command::SetStance { ids, stance, .. } => format!("{} stance {stance}", group(ids)),
        Command::Repair { fabber, target } => format!("{} repairs {}", name(*fabber), name(*target)),
        Command::Reclaim { fabber, wreck } => format!("{} reclaims wreck #{wreck}", name(*fabber)),
        Command::Guard { ids, target } => format!("{} guard {}", group(ids), name(*target)),
        Command::Patrol { ids, lat, lon } => format!("{} patrol ({lat:.1}, {lon:.1})", group(ids)),
        Command::LaunchNuke { launcher, lat, lon } => format!("{} launch nuke ({lat:.1}, {lon:.1})", name(*launcher)),
        Command::LinkTeleporter { a, b } => format!("link teleporters #{a} <-> #{b}"),
        Command::Airlift { transport, unit, lat, lon } => format!("{} airlift {} -> ({lat:.1}, {lon:.1})", name(*transport), name(*unit)),
        Command::LaunchPods { cannon, lat, lon } => format!("{} launch pods ({lat:.1}, {lon:.1})", name(*cannon)),
        Command::Transfer { ids, body } => format!("{} transfer -> body #{body}", group(ids)),
        Command::LaunchPlanet { source_body, target_body } => format!("IMPULSE smash body #{source_body} -> #{target_body}"),
        Command::FireAnnihilaser { source_body, target_body } => format!("SOLARIS BEAM body #{source_body} -> #{target_body}"),
        Command::Stop { ids } => format!("stop {}", group(ids)),
    }
}

fn panel(
    play: Res<Play>,
    pb: Res<Playback>,
    mut head: Query<&mut Text, (With<PanelHead>, Without<PanelBody>, Without<PanelOrders>)>,
    mut body: Query<&mut Text, (With<PanelBody>, Without<PanelHead>, Without<PanelOrders>)>,
    mut orders: Query<&mut Text, (With<PanelOrders>, Without<PanelHead>, Without<PanelBody>)>,
    mut border: Query<&mut BorderColor, With<PlayPanel>>,
    grid: Res<Grid>,
    mut tab_slots: Query<(&TabSlot, &mut Node, &mut BackgroundColor, &Children), Without<ItemSlot>>,
    mut item_slots: Query<(&ItemSlot, &mut Node, &Children), Without<TabSlot>>,
    mut slot_text: Query<&mut Text, (Without<PanelHead>, Without<PanelBody>, Without<PanelOrders>)>,
    time: Res<Time>,
) {
    let world = &pb.replayer.world;
    let seat = play.seat;
    let ready = play.ready(&pb);
    let status = if let Some(o) = &world.outcome {
        match o {
            vp_sim::Outcome::Win(p) if p.0 as usize == seat => "VICTORY".to_string(),
            vp_sim::Outcome::Win(_) => "DEFEAT".to_string(),
            vp_sim::Outcome::Draw => "DRAW".to_string(),
        }
    } else if let Some(t) = ready {
        format!(
            "YOUR TURN  {}:{:02}   Enter ends it",
            t.seen.tick / vp_sim::TICKS_PER_SECOND / 60,
            t.seen.tick / vp_sim::TICKS_PER_SECOND % 60
        )
    } else if play.turn.is_some() {
        "catching up to your turn...".into()
    } else if play.turns_sent == 0 {
        "waiting for the arena...".into()
    } else {
        "turn sent: the opponent decides, then the window plays".into()
    };
    if let Ok(mut b) = border.single_mut() {
        let pulse = 0.6 + 0.4 * (time.elapsed_secs() * 4.0).sin().abs();
        *b = BorderColor::all(if ready.is_some() {
            TEAM[seat % 2].with_alpha(pulse)
        } else {
            Color::srgba(1.0, 1.0, 1.0, 0.3)
        });
    }
    if let Ok(mut h) = head.single_mut()
        && h.0 != status
    {
        h.0 = status;
    }

    let ps = &world.players[seat];
    let mut s = format!(
        "metal {:.0} (+{:.1}/s)   energy {:.0} (+{:.1}/s)\n",
        ps.metal.to_f64(),
        ps.metal_income.to_f64(),
        ps.energy.to_f64(),
        ps.energy_income.to_f64()
    );
    match play.selection.as_slice() {
        [] => s += "nothing selected: click or drag over your units\n",
        [id] => {
            if let Some(e) = world.entity(*id) {
                let d = &world.roster.units[e.def];
                s += &format!(
                    "selected #{id} {}  hp {:.0}%{}\n",
                    d.name,
                    100.0 * e.hp.to_f64() / e.max_hp.to_f64().max(1e-9),
                    if e.queue.is_empty() {
                        String::new()
                    } else {
                        format!("  queue {}", e.queue.len())
                    }
                );
            }
        }
        ids => s += &format!("selected {} units\n", ids.len()),
    }
    let m = menu(&play, world, &grid);
    if let Some(def) = play.placing {
        s += &format!(
            "placing {}: left click a site (Shift: keep placing), right click cancels\n",
            world.roster.units[def].name
        );
    } else if let Some(mode) = play.mode {
        s += match mode {
            Mode::Move => {
                "move: left click the ground (Shift: keep the mode), right click cancels\n"
            }
            Mode::Attack => {
                "attack: left click an enemy, or the ground to attack-move (Shift: keep the mode)\n"
            }
        };
    } else if let Some(tab) = play.tab {
        s += &format!(
            "{} tab: press an item's key or click it{}\n",
            tab.name().replace('_', " "),
            if m.fabber.is_some() {
                ", then click a site"
            } else {
                " (Shift: 5)"
            }
        );
    } else if m.fabber.is_some() {
        s += "build: open a tab with its key\n";
    } else if !m.factories.is_empty() {
        s += "train: open a tab with its key; right click sets the rally point\n";
    }
    if let Ok(mut b) = body.single_mut()
        && b.0 != s
    {
        b.0 = s;
    }
    let tabs = if play.placing.is_none() {
        m.tabs()
    } else {
        Vec::new()
    };
    for (TabSlot(i), mut node, mut bg, children) in &mut tab_slots {
        let tab = tabs.get(*i).copied();
        node.display = if tab.is_some() {
            Display::Flex
        } else {
            Display::None
        };
        let Some(tab) = tab else { continue };
        *bg = BackgroundColor(if play.tab == Some(tab) {
            TEAM[seat % 2].with_alpha(0.55)
        } else {
            Color::srgba(0.16, 0.2, 0.3, 0.9)
        });
        if let Some(&c) = children.first()
            && let Ok(mut t) = slot_text.get_mut(c)
        {
            let label = format!(
                "[{}] {}",
                keymap::label(tab.key()),
                tab.name().replace('_', " ")
            );
            if t.0 != label {
                t.0 = label;
            }
        }
    }
    let items = match play.tab {
        Some(tab) if play.placing.is_none() => m.in_tab(tab),
        _ => Vec::new(),
    };
    for (ItemSlot(i), mut node, children) in &mut item_slots {
        let entry = items.get(*i);
        node.display = if entry.is_some() {
            Display::Flex
        } else {
            Display::None
        };
        if let (Some(e), Some(&c)) = (entry, children.first())
            && let Ok(mut t) = slot_text.get_mut(c)
        {
            let u = &world.roster.units[e.def];
            let key = e
                .key()
                .map_or(String::new(), |k| format!("[{}] ", keymap::label(k)));
            let label = format!(
                "{key}{} {:.0}",
                u.id.rsplit('/').next().unwrap_or(&u.id),
                u.cost.to_f64()
            );
            if t.0 != label {
                t.0 = label;
            }
        }
    }

    let mut o = String::new();
    if !play.orders.is_empty() {
        o += "\norders this turn (Backspace takes back the last):\n";
        for c in &play.orders {
            o += &format!("  {}\n", describe(c, world));
        }
    } else if ready.is_some() {
        o += "\nno orders yet: Enter passes the turn\n";
    }
    if !play.note.is_empty() {
        o += &format!("\n! {}\n", play.note);
    }
    // what the sim rejected of the last turn (the next observation lists them too)
    let rejected = &world.command_errors[seat];
    if !rejected.is_empty() {
        o += "\nrejected last turn:\n";
        for e in rejected.iter().take(6) {
            o += &format!("  {e}\n");
        }
    }
    if let Some(t) = ready {
        let ev: Vec<&String> = t.seen.events.iter().rev().take(5).collect();
        if !ev.is_empty() {
            o += "\nlast window:\n";
            for e in ev.into_iter().rev() {
                o += &format!("  {e}\n");
            }
        }
    }
    o += "\nclick/drag select   right click move/attack   M move  A attack  S stop\nZ X C V B build tabs   Alt+C commander   F idle fabbers   T follow\narrows camera   -/= speed   Esc back   Enter end turn   Backspace undo";
    if let Ok(mut t) = orders.single_mut()
        && t.0 != o
    {
        t.0 = o;
    }
}

/// The seat sees the opponent's name and decision costs, not its economy or
/// its stated intent.
fn mask_hud(play: Res<Play>, pb: Res<Playback>, mut players: Query<(&mut Text, &HudPlayer)>) {
    let costs = pb.replayer.seat_totals();
    for (mut t, HudPlayer(p)) in &mut players {
        if *p == play.seat {
            continue;
        }
        let s = format!(
            "{}  {}\n(fog of war)\n\n{}",
            crate::TEAM_NAME[*p],
            crate::seat_label(&pb.log.header.seats[*p]),
            crate::decision_stats(costs.get(*p))
        );
        if t.0 != s {
            t.0 = s;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lat_lon_matches_the_protocol() {
        for seat in 0..2 {
            for (lat, lon) in [(0.0, 0.0), (12.5, -33.0), (-40.0, 62.0), (42.0, 52.0)] {
                let p = to_bevy(from_lat_lon(PlayerId(seat as u8), lat, lon));
                let (a, b) = lat_lon(seat, p);
                assert!(
                    (a - lat).abs() < 0.02 && (b - lon).abs() < 0.02,
                    "{seat}: {a},{b}"
                );
            }
        }
    }

    #[test]
    fn later_orders_replace_earlier_ones() {
        let (_tx, rx) = mpsc::channel();
        let (reply, _r) = mpsc::channel();
        let mut p = Play::new(
            0,
            rx,
            Asked {
                prompt: String::new(),
                reply,
            },
        );
        p.order(Command::Move {
            ids: vec![1, 2],
            lat: 1.0,
            lon: 1.0,
            attack_move: false,
        });
        p.order(Command::Stop { ids: vec![2] });
        p.order(Command::Train {
            factory: 7,
            def: "land/assault_bot".into(),
            count: 2,
            repeat: None,
            replace: false,
        });
        p.order(Command::Train {
            factory: 7,
            def: "land/assault_bot".into(),
            count: 5,
            repeat: None,
            replace: false,
        });
        assert_eq!(
            p.orders,
            vec![
                Command::Move {
                    ids: vec![1],
                    lat: 1.0,
                    lon: 1.0,
                    attack_move: false
                },
                Command::Stop { ids: vec![2] },
                Command::Train {
                    factory: 7,
                    def: "land/assault_bot".into(),
                    count: 7,
                    repeat: None,
                    replace: false,
                },
            ]
        );
        assert_eq!(summary(&p.orders), "human: move x1, stop x1, train x1");
    }

    fn world() -> World {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/generated/roster.json"
        );
        let roster = vp_sim::Roster::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut w = World::new(
            &vp_sim::MatchConfig {
                seed: 3,
                players: 2,
            },
            roster,
        );
        w.spawn_commanders("commanders/prime_chassis").unwrap();
        w
    }

    /// The observation text for a seat, as the arena would send it.
    fn asked(w: &mut World, seat: u8) -> (Asked, mpsc::Receiver<String>) {
        let obs = vp_protocol::observe(w, PlayerId(seat), &[]);
        let (reply, answer) = mpsc::channel();
        (
            Asked {
                prompt: vp_protocol::render_text(&obs),
                reply,
            },
            answer,
        )
    }

    /// What the panel offers and where it lets a structure go agree with what
    /// the sim then accepts, from both seats.
    #[test]
    fn placement_agrees_with_the_sim() {
        let mut w = world();
        for seat in 0..2usize {
            let me = PlayerId(seat as u8);
            let (first, answer) = asked(&mut w, seat as u8);
            let (_tx, rx) = mpsc::channel();
            let mut p = Play::new(seat, rx, first);
            let cmd = w.players[seat].commander.unwrap();
            p.selection = vec![cmd];
            let grid = Grid::load_from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets"));
            let m = menu(&p, &w, &grid);
            assert_eq!(m.fabber, Some(cmd));
            let at = |id: &str| {
                m.entries
                    .iter()
                    .find(|e| w.roster.units[e.def].id == id)
                    .map(|e| (e.tab, e.key()))
            };
            // the commander builds on structure tabs, and the source's own
            // keys pick the basics (when the source assets are staged)
            assert!(m.tabs().iter().all(|t| t.structures()));
            let mex = at("land/metal_extractor").expect("extractor offered");
            let fac = at("land/bot_factory").expect("bot factory offered");
            if !grid.0.is_empty() {
                assert_eq!(mex.0, Tab::Utility);
                assert_eq!(fac.0, Tab::Factory);
                assert!(mex.1.is_some() && fac.1.is_some());
            }
            let mex = w.roster.index("land/metal_extractor").unwrap();
            let factory = w.roster.index("land/bot_factory").unwrap();
            let spots = p.turn.as_ref().unwrap().seen.metal_spots.clone();
            let (lat, lon, _) = spots
                .into_iter()
                .find(|&(_, _, taken)| !taken)
                .expect("free metal spot");
            assert!(site(&w, me, mex, lat, lon).1.is_ok());
            // a land factory in the middle of the naval basin is refused by both
            assert!(site(&w, me, factory, 33.0, 18.5).1.is_err());
            p.order(Command::Build {
                fabber: cmd,
                def: "land/metal_extractor".into(),
                lat,
                lon,
                replace: false,
            });
            p.end_turn();
            let orders: Orders = serde_json::from_str(&answer.recv().unwrap()).unwrap();
            assert!(vp_protocol::apply(&mut w, me, &orders).is_empty());
            // our own unfinished extractor stands there now: building there
            // again resumes it, in the panel and in the sim
            assert!(site(&w, me, mex, lat, lon).1.is_ok());
            let again = Orders {
                intent: String::new(),
                note: String::new(),
                commands: vec![Command::Build {
                    fabber: cmd,
                    def: "land/metal_extractor".into(),
                    lat,
                    lon,
                    replace: false,
                }],
            };
            assert!(vp_protocol::apply(&mut w, me, &again).is_empty());
            // the other seat's extractor on it is refused by both
            let them = PlayerId(1 - me.0);
            let (tlat, tlon) = vp_protocol::to_lat_lon(
                them,
                w.map.metal_spots[w
                    .map
                    .spot_near(from_lat_lon(me, lat, lon), Fixed::from_int(16))
                    .unwrap()]
                .pos,
            );
            assert!(site(&w, them, mex, tlat as f32, tlon as f32).1.is_err());
            let bad = Orders {
                intent: String::new(),
                note: String::new(),
                commands: vec![Command::Build {
                    fabber: cmd,
                    def: "land/bot_factory".into(),
                    lat: 33.0,
                    lon: 18.5,
                    replace: false,
                }],
            };
            assert_eq!(vp_protocol::apply(&mut w, me, &bad).len(), 1);
        }
    }

    /// A turn over HTTP: the arena's request reaches the player, and the
    /// orders the player gives come back as the reply's content.
    #[test]
    fn a_turn_through_the_endpoint() {
        use std::io::{Read, Write};
        let opts = Options {
            agent: "human".into(),
            listen: "127.0.0.1:18899".into(),
            seat: Some(0),
        };
        let mut w = world();
        let prompt = vp_protocol::render_text(&vp_protocol::observe(&mut w, PlayerId(0), &[]));
        let body = serde_json::json!({
            "model": "human",
            "messages": [{"role": "user", "content": prompt}],
        })
        .to_string();
        let arena = std::thread::spawn(move || {
            // the endpoint is up once `listen` prints; retry until it is
            let mut s = loop {
                if let Ok(s) = std::net::TcpStream::connect("127.0.0.1:18899") {
                    break s;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            };
            write!(
                s,
                "POST /v1/chat/completions HTTP/1.1\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        });
        let (rx, first) = listen(&opts).unwrap();
        let mut p = Play::new(0, rx, first);
        assert_eq!(p.turn.as_ref().unwrap().seen.tick, 0);
        let cmd = w.players[0].commander.unwrap();
        p.order(Command::Stop { ids: vec![cmd] });
        p.end_turn();
        let reply = arena.join().unwrap();
        let v: serde_json::Value =
            serde_json::from_str(reply.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        let orders: Orders =
            serde_json::from_str(v["choices"][0]["message"]["content"].as_str().unwrap()).unwrap();
        assert_eq!(orders.commands, vec![Command::Stop { ids: vec![cmd] }]);
        assert_eq!(orders.intent, "human: stop x1");
    }
}
