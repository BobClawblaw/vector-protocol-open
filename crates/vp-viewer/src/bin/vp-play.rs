//! Vector Protocol's main menu: set up a round and launch it, or watch a
//! recorded one.
//!
//! The round setup picks the mode (human vs model, model vs model, bot vs
//! model, bot vs bot), each seat's agent from the cluster config, the seed,
//! planet, decision window, timeout, window cap and whether the match is kept
//! in `replays/`. Launching starts `vp-arena` (it waits for every seat's
//! endpoint, writes the per-seat console logs to `console/` and records the
//! match) and then turns this process into the live viewer, with one console
//! window per seat and, for a human seat, play mode. A bot seat needs
//! `vp-botd`; it is started if nothing serves it.
//!
//! The setup shows whether each model's endpoint answers (checked every few
//! seconds) and refuses to launch with a seat that is down. A seat with no
//! route to its host may be macOS Local Network privacy blocking this app;
//! that round's arena runs from a Terminal.app window, which checks again.
//!
//! Inside `Vector Protocol.app` the art and the tracked config come from the
//! bundle's Resources, and replays, consoles and `config/cluster.local.toml`
//! live in `~/Library/Application Support/Vector Protocol`.

use bevy::asset::RenderAssetUsages;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::post_process::bloom::{Bloom, BloomPrefilter};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, Face, TextureDimension, TextureFormat,
};
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use bevy::shader::ShaderRef;
use bevy::window::PrimaryWindow;
use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PLANETS: [&str; 7] = [
    "picked by the seed",
    "earth",
    "desert",
    "lava",
    "tropical",
    "moon",
    "ice_boss",
];
const BOTS: [&str; 4] = ["bot-easy", "bot-hard", "reference", "game-ai"];
const TIMEOUTS: [u64; 6] = [0, 30, 60, 120, 300, 600];
const MAX_WINDOWS: [u32; 7] = [0, 3, 10, 30, 60, 100, 150];
const CONSOLES: &str = "console";
const PER_PAGE: usize = 14;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Human,
    Bot,
    Model,
}

#[derive(Clone)]
struct Agent {
    name: String,
    base_url: String,
    api_key: Option<String>,
    kind: Kind,
}

/// Whether a model's endpoint answers `GET /v1/models`.
#[derive(Clone, PartialEq)]
enum Health {
    Checking,
    Up,
    Down(String),
    /// No route to the host: it is off, or macOS keeps this app off the LAN.
    NoRoute,
}

impl Health {
    fn note(&self) -> (String, Color) {
        match self {
            Health::Checking => ("checking...".into(), DIM),
            Health::Up => ("up".into(), Color::srgb(0.4, 0.9, 0.5)),
            Health::Down(why) => (format!("down: {why}"), Color::srgb(1.0, 0.45, 0.4)),
            Health::NoRoute => (
                "no route: host off, or Local Network blocked (will try from Terminal)".into(),
                AMBER,
            ),
        }
    }
}

/// Every model endpoint's health, refreshed by a background thread.
#[derive(Resource, Clone)]
struct Probes(Arc<Mutex<(u64, BTreeMap<String, Health>)>>);

impl Probes {
    fn get(&self, name: &str) -> Health {
        let g = self.0.lock().unwrap();
        g.1.get(name).cloned().unwrap_or(Health::Checking)
    }

    fn start(agents: &[Agent]) -> Probes {
        let probes = Probes(Arc::new(Mutex::new((0, BTreeMap::new()))));
        let models: Vec<Agent> = agents
            .iter()
            .filter(|a| a.kind == Kind::Model)
            .cloned()
            .collect();
        let shared = probes.clone();
        std::thread::spawn(move || {
            loop {
                for a in &models {
                    let h = probe(a);
                    let mut g = shared.0.lock().unwrap();
                    if g.1.get(&a.name) != Some(&h) {
                        g.1.insert(a.name.clone(), h);
                        g.0 += 1;
                    }
                }
                std::thread::sleep(Duration::from_secs(5));
            }
        });
        probes
    }
}

/// One `GET <base_url>/models` with short timeouts.
fn probe(a: &Agent) -> Health {
    let hp = host_port(&a.base_url);
    let Some(addr) = hp.to_socket_addrs().ok().and_then(|mut v| v.next()) else {
        return Health::Down(format!("unknown host {hp}"));
    };
    let mut tcp = match TcpStream::connect_timeout(&addr, Duration::from_secs(2)) {
        Ok(t) => t,
        Err(e) if e.raw_os_error() == Some(65) => return Health::NoRoute,
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
            return Health::Down(format!("nothing serves {hp}"));
        }
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
            return Health::Down(format!("{hp} does not answer"));
        }
        Err(e) => return Health::Down(e.to_string()),
    };
    let rest = a
        .base_url
        .split_once("://")
        .map_or(a.base_url.as_str(), |(_, r)| r);
    let path = rest
        .find('/')
        .map_or("", |i| &rest[i..])
        .trim_end_matches('/');
    let auth = a
        .api_key
        .as_ref()
        .map(|k| format!("Authorization: Bearer {k}\r\n"))
        .unwrap_or_default();
    let ask = format!("GET {path}/models HTTP/1.0\r\nHost: {hp}\r\n{auth}\r\n");
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(4)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(2)));
    let mut head = [0u8; 64];
    let n = match tcp
        .write_all(ask.as_bytes())
        .and_then(|_| tcp.read(&mut head))
    {
        Ok(n) => n,
        Err(e) => return Health::Down(format!("no reply: {e}")),
    };
    let line = String::from_utf8_lossy(&head[..n]);
    match line.split_whitespace().nth(1) {
        Some("200") => Health::Up,
        Some(code) => Health::Down(format!("HTTP {code}")),
        None => Health::Down("not an HTTP server".into()),
    }
}

const MODES: [(&str, [Kind; 2]); 4] = [
    ("Human vs model", [Kind::Human, Kind::Model]),
    ("Model vs model", [Kind::Model, Kind::Model]),
    ("Bot vs model", [Kind::Bot, Kind::Model]),
    ("Bot vs bot", [Kind::Bot, Kind::Bot]),
];

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Main,
    Setup,
    Replays,
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Mode,
    Seat(usize),
    Seed,
    Planet,
    Window,
    Timeout,
    MaxWindows,
    Record,
}

#[derive(Component, Clone, Copy)]
enum Action {
    Go(Screen),
    Step(Field, i64),
    Swap,
    Launch,
    Replay(usize),
    Page(i64),
    Quit,
}

#[derive(Resource)]
struct Menu {
    screen: Screen,
    agents: Vec<Agent>,
    mode: usize,
    /// Index into each seat's candidates.
    pick: [usize; 2],
    /// The mode's roles swapped between the seats.
    flipped: bool,
    seed: u64,
    planet: usize,
    window: u32,
    timeout: usize,
    max_windows: usize,
    record: bool,
    replays: Vec<PathBuf>,
    page: usize,
    status: String,
    dirty: bool,
    /// The setting the arrow keys change.
    focus: usize,
}

/// The setup screen's settings, top to bottom.
const FIELDS: [Field; 9] = [
    Field::Mode,
    Field::Seat(0),
    Field::Seat(1),
    Field::Seed,
    Field::Planet,
    Field::Window,
    Field::Timeout,
    Field::MaxWindows,
    Field::Record,
];

impl Menu {
    /// The agents a seat may take in the current mode.
    fn candidates(&self, seat: usize) -> Vec<&Agent> {
        let role = MODES[self.mode].1[seat ^ self.flipped as usize];
        self.agents
            .iter()
            .filter(|a| match role {
                // a human's opponent may be a model or a bot
                Kind::Model if MODES[self.mode].1.contains(&Kind::Human) => a.kind != Kind::Human,
                k => a.kind == k,
            })
            .collect()
    }

    fn seat(&self, seat: usize) -> Option<&Agent> {
        let c = self.candidates(seat);
        c.get(self.pick[seat] % c.len().max(1)).copied()
    }

    fn step(&mut self, f: Field, d: i64) {
        let cycle = |v: usize, n: usize| (v as i64 + d).rem_euclid(n.max(1) as i64) as usize;
        match f {
            Field::Mode => {
                self.mode = cycle(self.mode, MODES.len());
                self.pick = [0, 0];
            }
            Field::Seat(s) => self.pick[s] = cycle(self.pick[s], self.candidates(s).len()),
            Field::Seed => self.seed = (self.seed as i64 + d).clamp(1, 9999) as u64,
            Field::Planet => self.planet = cycle(self.planet, PLANETS.len()),
            Field::Window => self.window = (self.window as i64 + d).clamp(5, 20) as u32,
            Field::Timeout => self.timeout = cycle(self.timeout, TIMEOUTS.len()),
            Field::MaxWindows => self.max_windows = cycle(self.max_windows, MAX_WINDOWS.len()),
            Field::Record => self.record = !self.record,
        }
    }
}

fn main() {
    if use_app_bundle() {
        supervise();
    } else {
        find_project_root();
    }
    let agents = load_agents().unwrap_or_else(|e| {
        eprintln!("vp-play: {e}");
        Vec::new()
    });
    let probes = Probes::start(&agents);
    let mut menu = Menu {
        screen: Screen::Main,
        status: if agents.is_empty() {
            "no agents: config/cluster.toml was not found or is empty".into()
        } else {
            String::new()
        },
        agents,
        mode: 0,
        pick: [0, 0],
        flipped: false,
        seed: 3,
        planet: 0,
        window: 10,
        timeout: 0,
        max_windows: 0,
        record: true,
        replays: list_replays(),
        page: 0,
        dirty: true,
        focus: 0,
    };
    if let Ok(s) = std::env::var("VP_MENU_SCREEN") {
        match s.as_str() {
            "setup" => menu.screen = Screen::Setup,
            "replays" => menu.screen = Screen::Replays,
            _ => {}
        }
    }
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "Vector Protocol".into(),
            resolution: (1600, 900).into(),
            ..default()
        }),
        ..default()
    }));
    bevy::asset::embedded_asset!(app, "menu_atmo.wesl");
    app.add_plugins(MaterialPlugin::<MenuAtmoMaterial>::default())
        .insert_resource(ClearColor(Color::srgb(0.008, 0.013, 0.026)))
        .insert_resource(GlobalAmbientLight {
            color: Color::srgb(0.18, 0.28, 0.44),
            brightness: 70.0,
            ..default()
        })
        .insert_resource(menu)
        .insert_resource(probes)
        .add_systems(Startup, setup_backdrop)
        .add_systems(
            Update,
            (
                animate_backdrop,
                refresh,
                hover_ui,
                click,
                keys,
                build,
                maybe_screenshot,
            )
                .chain(),
        )
        .run();
}

/// Inside `Vector Protocol.app` (its Resources hold `assets/` and
/// `config/cluster.toml`): work in `~/Library/Application Support/Vector
/// Protocol`, which keeps replays, consoles and `config/cluster.local.toml`
/// and links the bundle's art and config, so every program started from here
/// (and the arena's Terminal window) finds them by the usual relative paths.
#[cfg(target_os = "macos")]
fn use_app_bundle() -> bool {
    let Some(res) = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.parent()?.join("Resources")))
    else {
        return false;
    };
    let Some(home) = std::env::var_os("HOME") else {
        return false;
    };
    if !res.join("assets").is_dir() {
        return false;
    }
    let data = Path::new(&home).join("Library/Application Support/Vector Protocol");
    if std::fs::create_dir_all(data.join("config")).is_err() {
        return false;
    }
    for (target, at) in [
        (res.join("assets"), data.join("assets")),
        (
            res.join("config/cluster.toml"),
            data.join("config/cluster.toml"),
        ),
    ] {
        if std::fs::read_link(&at).ok().as_ref() != Some(&target) {
            let _ = std::fs::remove_file(&at);
            let _ = std::os::unix::fs::symlink(&target, &at);
        }
    }
    // Seed bundled sample replays once on first run so Watch Replay is ready out of the box.
    let bundled_replays = res.join("replays");
    let user_replays = data.join("replays");
    if bundled_replays.is_dir() && !user_replays.exists() {
        if std::fs::create_dir_all(&user_replays).is_ok() {
            for entry in std::fs::read_dir(&bundled_replays)
                .into_iter()
                .flatten()
                .flatten()
            {
                let src = entry.path();
                if src.extension().is_some_and(|x| x == "vpr")
                    && let Some(name) = src.file_name()
                {
                    let _ = std::fs::copy(&src, user_replays.join(name));
                }
            }
        }
    }
    std::env::set_current_dir(&data).is_ok()
}

#[cfg(not(target_os = "macos"))]
fn use_app_bundle() -> bool {
    false
}

/// Run from the project (config, assets, replays) even when started from
/// Finder: the first ancestor of the executable that holds the config.
fn find_project_root() {
    if Path::new("config/cluster.toml").is_file() {
        return;
    }
    let exe = std::env::current_exe().unwrap_or_default();
    if let Some(root) = exe
        .ancestors()
        .find(|d| d.join("config/cluster.toml").is_file())
    {
        let _ = std::env::set_current_dir(root);
    }
}

/// The cluster config's agents (`config/cluster.toml`, with
/// `config/cluster.local.toml` over it, as the arena reads them).
fn load_agents() -> Result<Vec<Agent>, String> {
    let base = std::env::var("VP_CLUSTER_CONFIG").unwrap_or_else(|_| "config/cluster.toml".into());
    let mut table = BTreeMap::<String, (String, String, Option<String>)>::new();
    for path in [base.as_str(), "config/cluster.local.toml"] {
        let Ok(text) = std::fs::read_to_string(path) else {
            if path == base {
                return Err(format!("cannot read {path}"));
            }
            continue;
        };
        let v: toml::Table = text.parse().map_err(|e| format!("{path}: {e}"))?;
        for (name, a) in v
            .get("agents")
            .and_then(|a| a.as_table())
            .into_iter()
            .flatten()
        {
            let s = |k: &str| a.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
            let key = a.get("api_key").and_then(|x| x.as_str()).map(String::from);
            table.insert(name.clone(), (s("base_url"), s("model"), key));
        }
    }
    Ok(table
        .into_iter()
        .map(|(name, (base_url, model, api_key))| Agent {
            kind: if model == "human" {
                Kind::Human
            } else if BOTS.contains(&model.as_str()) {
                Kind::Bot
            } else {
                Kind::Model
            },
            name,
            base_url,
            api_key,
        })
        .collect())
}

/// `host:port` of an endpoint's base URL.
fn host_port(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let hp = rest.split('/').next().unwrap_or(rest);
    if hp.contains(':') {
        hp.to_string()
    } else {
        format!("{hp}:80")
    }
}

fn reachable(addr: &str, wait: Duration) -> bool {
    addr.to_socket_addrs()
        .ok()
        .and_then(|mut a| a.next())
        .is_some_and(|a| TcpStream::connect_timeout(&a, wait).is_ok())
}

fn sibling(name: &str) -> PathBuf {
    let bin = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(&bin)))
        .unwrap_or_else(|| PathBuf::from(bin))
}

fn log_file(name: &str) -> Stdio {
    std::fs::File::create(Path::new(CONSOLES).join(name)).map_or(Stdio::null(), Stdio::from)
}

/// Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
fn stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

/// Start the round: the arena in the background, then this process becomes
/// the live viewer. Returns why it could not start.
fn launch(m: &Menu) -> String {
    let (Some(a0), Some(a1)) = (m.seat(0), m.seat(1)) else {
        return "pick an agent for each seat".into();
    };
    let seats = [a0, a1];
    if seats.iter().all(|a| a.kind == Kind::Human) {
        return "one seat must be a model or a bot".into();
    }
    let _ = std::fs::create_dir_all(CONSOLES);
    let _ = std::fs::create_dir_all("replays");
    for a in seats {
        let addr = host_port(&a.base_url);
        match a.kind {
            Kind::Human => {
                if reachable(&addr, Duration::from_millis(300)) {
                    return format!("{addr} is in use: is another round still open?");
                }
            }
            Kind::Bot => {
                if !reachable(&addr, Duration::from_millis(500)) {
                    let started = Command::new(sibling("vp-botd"))
                        .arg(&addr)
                        .stdout(log_file("botd.log"))
                        .stderr(log_file("botd.err"))
                        .spawn();
                    if let Err(e) = started {
                        return format!("cannot start vp-botd: {e}");
                    }
                    let up = (0..30).any(|_| {
                        std::thread::sleep(Duration::from_millis(100));
                        reachable(&addr, Duration::from_millis(200))
                    });
                    if !up {
                        return format!("vp-botd did not come up on {addr}");
                    }
                }
            }
            Kind::Model => match probe(a) {
                Health::Up | Health::NoRoute | Health::Checking => {}
                Health::Down(why) => {
                    return format!("{} is down ({why}): pick another model", a.name);
                }
            },
        }
    }
    let path = if m.record {
        format!(
            "replays/{}-{}-vs-{}-seed{}.vpr",
            stamp(),
            a0.name,
            a1.name,
            m.seed
        )
    } else {
        "replays/last-round.vpr".into()
    };
    // the viewer must not read the last round's files before the arena
    // replaces them
    let _ = std::fs::remove_file(&path);
    for p in ["p0.log", "p1.log"] {
        let _ = std::fs::remove_file(Path::new(CONSOLES).join(p));
    }
    let mut arena = Command::new(sibling("vp-arena"));
    arena.args([
        m.seed.to_string(),
        "--agent0".into(),
        a0.name.clone(),
        "--agent1".into(),
        a1.name.clone(),
        "--record".into(),
        path.clone(),
        "--window".into(),
        m.window.to_string(),
        "--timeout".into(),
        TIMEOUTS[m.timeout].to_string(),
        "--console".into(),
        CONSOLES.into(),
        "--wait".into(),
        "120".into(),
    ]);
    if MAX_WINDOWS[m.max_windows] > 0 {
        arena.args([
            "--max-windows".into(),
            MAX_WINDOWS[m.max_windows].to_string(),
        ]);
    }
    // No route to a model's host may be macOS Local Network privacy keeping
    // this app (or the arena it starts) off the LAN; Terminal.app has that
    // access, so such a round's arena runs in a Terminal window, which checks
    // the seats again from there before the match.
    let models: Vec<&str> = seats
        .iter()
        .filter(|a| a.kind == Kind::Model)
        .map(|a| a.name.as_str())
        .collect();
    // macOS judges each program on its own: the menu may reach a host that
    // the arena it starts may not, so the arena itself checks the seats.
    let in_terminal = if cfg!(target_os = "macos") && !models.is_empty() {
        let check = Command::new(sibling("vp-arena"))
            .args(["--check-agents", &models.join(",")])
            .stderr(Stdio::null())
            .output();
        match check {
            Ok(out) if out.status.success() => false,
            Ok(out) => {
                let text = String::from_utf8_lossy(&out.stdout);
                let errors: Vec<&str> = text
                    .lines()
                    .filter_map(|l| l.strip_prefix("error "))
                    .collect();
                let blocked = |e: &&str| e.contains("os error 65") || e.contains("No route");
                match errors.iter().find(|e| !blocked(e)) {
                    Some(e) => return e.to_string(),
                    None => !errors.is_empty(),
                }
            }
            Err(e) => return format!("cannot start vp-arena: {e}"),
        }
    } else {
        false
    };
    let pid = if in_terminal {
        match spawn_in_terminal(&arena, &models) {
            Ok(pid) => pid,
            Err(e) => return e,
        }
    } else {
        let child = arena
            .stdout(log_file("arena.log"))
            .stderr(log_file("arena.err"))
            .spawn();
        match child {
            Ok(c) => c.id(),
            Err(e) => return format!("cannot start vp-arena: {e}"),
        }
    };
    let mut viewer = Command::new(sibling("vp-viewer"));
    viewer.args([
        path,
        "--live".into(),
        "--consoles".into(),
        CONSOLES.into(),
        "--arena-pid".into(),
        pid.to_string(),
        "--menu".into(),
    ]);
    if m.planet > 0 {
        viewer.args(["--planet", PLANETS[m.planet]]);
    }
    if let Some(seat) = seats.iter().position(|a| a.kind == Kind::Human) {
        viewer.args([
            "--play".into(),
            "--as".into(),
            seats[seat].name.clone(),
            "--listen".into(),
            host_port(&seats[seat].base_url),
            "--seat".into(),
            seat.to_string(),
        ]);
    }
    exec(viewer);
    "cannot start vp-viewer".into()
}

/// Run the arena in a Terminal.app window, its output shown there and still
/// written to `console/arena.log` and `arena.err`. The window first checks the
/// model seats from there (the menu could not tell a blocked seat from a down
/// one) and starts the match only if they all answer. Returns its process id.
fn spawn_in_terminal(arena: &Command, models: &[&str]) -> Result<u32, String> {
    let quote = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
    let dir = std::env::current_dir().map_err(|e| format!("no working directory: {e}"))?;
    let consoles = dir.join(CONSOLES);
    let pid_file = consoles.join("arena.pid");
    let check_file = consoles.join("arena.check");
    let _ = std::fs::remove_file(&pid_file);
    let _ = std::fs::remove_file(&check_file);
    let mut line = vec![quote(&arena.get_program().to_string_lossy())];
    line.extend(arena.get_args().map(|a| quote(&a.to_string_lossy())));
    let script = format!(
        "#!/bin/bash\ncd {dir}\n{arena} --check-agents {models} > {check}.tmp 2>&1\n\
         mv {check}.tmp {check}\ngrep -q '^error' {check} && {{ cat {check}; exit 1; }}\n\
         echo $$ > {pid}\nexec {cmd} > >(tee {log}) 2> >(tee {err} >&2)\n",
        dir = quote(&dir.to_string_lossy()),
        arena = line[0],
        models = quote(&models.join(",")),
        check = quote(&check_file.to_string_lossy()),
        pid = quote(&pid_file.to_string_lossy()),
        cmd = line.join(" "),
        log = quote(&consoles.join("arena.log").to_string_lossy()),
        err = quote(&consoles.join("arena.err").to_string_lossy()),
    );
    let path = consoles.join("arena.command");
    std::fs::write(&path, script).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
    let opened = Command::new("open")
        .args(["-a", "Terminal"])
        .arg(&path)
        .status();
    if !opened.is_ok_and(|s| s.success()) {
        return Err("cannot open Terminal.app to run the arena".into());
    }
    // each seat's check gives up after 5 s
    for _ in 0..300 {
        if let Some(pid) = std::fs::read_to_string(&pid_file)
            .ok()
            .and_then(|s| s.trim().parse().ok())
        {
            return Ok(pid);
        }
        if let Ok(said) = std::fs::read_to_string(&check_file)
            && let Some(e) = said.lines().find_map(|l| l.strip_prefix("error "))
        {
            return Err(format!("the arena cannot reach a seat: {e}"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("the arena's Terminal window did not start".into())
}

/// In the app, the first process stays `vp-play` for the whole session and
/// runs the menu (which turns into the viewer and back) as its child. macOS
/// grants Local Network access to the app's first process and judges every
/// program it starts by that process; if the menu itself turned into the
/// viewer, the arena it started would be judged as the viewer, which has no
/// approval, and lose its route to the models mid-round.
fn supervise() {
    const CHILD: &str = "VP_PLAY_CHILD";
    if std::env::var_os(CHILD).is_some() {
        return;
    }
    let Ok(me) = std::env::current_exe() else {
        return;
    };
    match Command::new(me)
        .args(std::env::args_os().skip(1))
        .env(CHILD, "1")
        .status()
    {
        Ok(s) => std::process::exit(s.code().unwrap_or(1)),
        Err(e) => eprintln!("vp-play: cannot start the menu: {e}"),
    }
}

#[cfg(unix)]
fn exec(mut cmd: Command) {
    use std::os::unix::process::CommandExt;
    let e = cmd.exec();
    eprintln!("vp-play: cannot start {:?}: {e}", cmd.get_program());
}

#[cfg(not(unix))]
fn exec(mut cmd: Command) {
    if cmd.spawn().is_ok() {
        std::process::exit(0);
    }
}

fn list_replays() -> Vec<PathBuf> {
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir("replays")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "vpr"))
        .map(|p| {
            let t = p
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            (t, p)
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|(_, p)| p).collect()
}

// ---------------------------------------------------------------- input

/// Redraw when an endpoint's health changes.
fn refresh(probes: Res<Probes>, mut menu: ResMut<Menu>, mut seen: Local<u64>) {
    let now = probes.0.lock().unwrap().0;
    if now != *seen {
        *seen = now;
        menu.dirty = true;
    }
}

fn rect(node: &ComputedNode, at: &UiGlobalTransform) -> Rect {
    let k = node.inverse_scale_factor();
    Rect::from_center_size(at.translation * k, node.size() * k)
}

fn click(
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    actions: Query<(&Action, &ComputedNode, &UiGlobalTransform)>,
    mut menu: ResMut<Menu>,
    mut exit: MessageWriter<AppExit>,
) {
    let back = buttons.just_pressed(MouseButton::Right);
    if !(buttons.just_pressed(MouseButton::Left) || back) {
        return;
    }
    let Some(cursor) = windows.single().ok().and_then(|w| w.cursor_position()) else {
        return;
    };
    let Some((&action, ..)) = actions.iter().find(|(_, n, t)| rect(n, t).contains(cursor)) else {
        return;
    };
    run(&mut menu, action, back, &mut exit);
}

fn run(menu: &mut Menu, action: Action, back: bool, exit: &mut MessageWriter<AppExit>) {
    menu.dirty = true;
    match action {
        Action::Go(s) => {
            menu.screen = s;
            menu.status.clear();
            if s == Screen::Replays {
                menu.replays = list_replays();
                menu.page = 0;
            }
        }
        // a right click steps a setting back
        Action::Step(f, d) => menu.step(f, if back { -d } else { d }),
        Action::Swap => {
            menu.flipped = !menu.flipped;
            menu.pick.swap(0, 1);
        }
        Action::Launch => {
            menu.status = "starting the round...".into();
            menu.status = launch(menu);
        }
        Action::Replay(i) => {
            if let Some(p) = menu.replays.get(i) {
                let mut viewer = Command::new(sibling("vp-viewer"));
                viewer.arg(p).arg("--menu");
                exec(viewer);
                menu.status = format!("cannot open {}", p.display());
            }
        }
        Action::Page(d) => {
            let pages = menu.replays.len().div_ceil(PER_PAGE).max(1);
            menu.page = (menu.page as i64 + d).clamp(0, pages as i64 - 1) as usize;
        }
        Action::Quit => {
            exit.write(AppExit::Success);
        }
    }
}

/// The menu works from the keyboard too: P plays, R lists replays, Escape
/// goes back; in the setup Up/Down pick a setting, Left/Right change it,
/// S swaps the seats and Enter launches.
fn keys(keys: Res<ButtonInput<KeyCode>>, mut menu: ResMut<Menu>, mut exit: MessageWriter<AppExit>) {
    let pressed = |k: KeyCode| keys.just_pressed(k);
    let action = match menu.screen {
        _ if pressed(KeyCode::Escape) => Some(match menu.screen {
            Screen::Main => Action::Quit,
            _ => Action::Go(Screen::Main),
        }),
        Screen::Main if pressed(KeyCode::KeyP) || pressed(KeyCode::Enter) => {
            Some(Action::Go(Screen::Setup))
        }
        Screen::Main if pressed(KeyCode::KeyR) => Some(Action::Go(Screen::Replays)),
        Screen::Setup if pressed(KeyCode::Enter) => Some(Action::Launch),
        Screen::Setup if pressed(KeyCode::KeyS) => Some(Action::Swap),
        Screen::Setup if pressed(KeyCode::ArrowLeft) => Some(Action::Step(FIELDS[menu.focus], -1)),
        Screen::Setup if pressed(KeyCode::ArrowRight) => Some(Action::Step(FIELDS[menu.focus], 1)),
        Screen::Replays if pressed(KeyCode::ArrowLeft) => Some(Action::Page(-1)),
        Screen::Replays if pressed(KeyCode::ArrowRight) => Some(Action::Page(1)),
        _ => None,
    };
    if menu.screen == Screen::Setup {
        if pressed(KeyCode::ArrowUp) {
            menu.focus = (menu.focus + FIELDS.len() - 1) % FIELDS.len();
            menu.dirty = true;
        }
        if pressed(KeyCode::ArrowDown) {
            menu.focus = (menu.focus + 1) % FIELDS.len();
            menu.dirty = true;
        }
    }
    if let Some(a) = action {
        run(&mut menu, a, false, &mut exit);
    }
}

// ---------------------------------------------------------------- 3D orbital backdrop

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
struct MenuAtmoMaterial {
    #[uniform(0)]
    color: Vec4,
    #[uniform(1)]
    sun_dir: Vec4,
}

impl Material for MenuAtmoMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://vp_play/bin/menu_atmo.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Add
    }

    fn specialize(
        _pipeline: &bevy::pbr::MaterialPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: bevy::pbr::MaterialPipelineKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = Some(Face::Front);
        if let Some(ds) = &mut descriptor.depth_stencil {
            ds.depth_write_enabled = Some(false);
        }
        Ok(())
    }
}

#[derive(Component)]
struct SpinPlanet(f32);

#[derive(Component)]
struct SpinRing {
    speed: f32,
    axis: Vec3,
}

#[derive(Component)]
struct MenuCam;

fn hash3(x: i32, y: i32, z: i32) -> f32 {
    let mut n = (x.wrapping_mul(374_761_393))
        .wrapping_add(y.wrapping_mul(668_265_263))
        .wrapping_add(z.wrapping_mul(2_147_483_647));
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) as u32) as f32 / u32::MAX as f32
}

fn smooth3(p: Vec3) -> f32 {
    let f = p.floor();
    let t = p - f;
    let u = t * t * (Vec3::splat(3.0) - t * 2.0);
    let (ix, iy, iz) = (f.x as i32, f.y as i32, f.z as i32);
    let mut acc = 0.0;
    for dz in 0..=1 {
        let wz = if dz == 0 { 1.0 - u.z } else { u.z };
        for dy in 0..=1 {
            let wy = if dy == 0 { 1.0 - u.y } else { u.y };
            for dx in 0..=1 {
                let wx = if dx == 0 { 1.0 - u.x } else { u.x };
                acc += hash3(ix + dx, iy + dy, iz + dz) * wx * wy * wz;
            }
        }
    }
    acc
}

fn fbm3(mut p: Vec3, octaves: usize) -> f32 {
    let (mut sum, mut amp, mut norm) = (0.0, 0.55, 0.0);
    for _ in 0..octaves {
        sum += smooth3(p) * amp;
        norm += amp;
        p = p * 2.07 + Vec3::new(13.7, -7.3, 5.1);
        amp *= 0.5;
    }
    sum / norm
}

/// Bake procedural equirectangular diffuse, normal, roughness, emissive (night
/// bases and cities), and cloud textures for the menu's spinning 3D planet.
fn bake_menu_planet() -> (Image, Image, Image, Image, Image) {
    let (w, h) = (1024usize, 512usize);
    let mut elev_buf = vec![0.0f32; w * h];
    let mut detail_buf = vec![0.0f32; w * h];
    let mut diff = Vec::with_capacity(w * h * 4);
    let mut norm = Vec::with_capacity(w * h * 4);
    let mut rough = Vec::with_capacity(w * h * 4);
    let mut emis = Vec::with_capacity(w * h * 4);
    let mut clouds = Vec::with_capacity(w * h * 4);

    let seat0 = Vec3::new(0.86, 0.14, 0.49).normalize();
    let seat1 = Vec3::new(-0.86, 0.14, -0.49).normalize();
    let uplinks = [
        Vec3::new(0.0, 0.92, 0.39).normalize(),
        Vec3::new(0.45, 0.42, 0.78).normalize(),
        Vec3::new(-0.45, 0.42, -0.78).normalize(),
        Vec3::new(0.55, -0.35, -0.76).normalize(),
        Vec3::new(-0.55, -0.35, 0.76).normalize(),
    ];

    let mut min_e = f32::INFINITY;
    let mut max_e = f32::NEG_INFINITY;
    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32;
        let lat = (0.5 - v) * std::f32::consts::PI;
        let (slat, clat) = lat.sin_cos();
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            let lon = (u - 0.5) * std::f32::consts::TAU;
            let (slon, clon) = lon.sin_cos();
            let dir = Vec3::new(clat * clon, slat, clat * slon);

            let base = fbm3(dir * 2.25 + Vec3::new(1.7, -0.9, 2.8), 5);
            let ridge = 1.0 - (fbm3(dir * 5.8 + Vec3::new(-4.2, 2.1, 3.5), 3) * 2.0 - 1.0).abs();
            let elev = base * 0.78 + ridge * ridge * 0.22;
            let detail = fbm3(dir * 13.0 + Vec3::new(-3.1, 4.2, 1.7), 3);
            min_e = min_e.min(elev);
            max_e = max_e.max(elev);
            elev_buf[y * w + x] = elev;
            detail_buf[y * w + x] = detail;
        }
    }
    let span = (max_e - min_e).max(1e-4);
    for e in &mut elev_buf {
        *e = (*e - min_e) / span;
    }
    let sea_level = 0.48;

    let u8c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32;
        let lat = (0.5 - v) * std::f32::consts::PI;
        let (slat, clat) = lat.sin_cos();
        let ym = y.saturating_sub(1);
        let yp = (y + 1).min(h - 1);
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            let lon = (u - 0.5) * std::f32::consts::TAU;
            let (slon, clon) = lon.sin_cos();
            let dir = Vec3::new(clat * clon, slat, clat * slon);

            let idx = y * w + x;
            let elev = elev_buf[idx];
            let detail = detail_buf[idx];
            let temp = (1.0 - lat.abs() / std::f32::consts::FRAC_PI_2) + (detail - 0.5) * 0.20;

            let (r, g, b, rgh);
            let (mut er, mut eg, mut eb) = (0.0f32, 0.0f32, 0.0f32);

            if elev < sea_level {
                let d = ((sea_level - elev) / sea_level).clamp(0.0, 1.0);
                // Deep cobalt ocean with vivid turquoise continental shelves
                r = 0.02 + (1.0 - d).powf(3.0) * 0.08;
                g = 0.09 + (1.0 - d).powf(2.2) * 0.36;
                b = 0.22 + (1.0 - d).powf(1.8) * 0.44;
                rgh = 0.22 + d * 0.10;
            } else {
                let alt = ((elev - sea_level) / (1.0 - sea_level)).clamp(0.0, 1.0);
                if temp < 0.22 || alt > 0.72 {
                    // Crisp polar ice & snow-capped alpine peaks
                    r = 0.74 + detail * 0.18;
                    g = 0.80 + detail * 0.15;
                    b = 0.88 + detail * 0.10;
                    rgh = 0.76;
                } else if alt < 0.055 {
                    // Warm sandy shoreline
                    r = 0.58 + detail * 0.14;
                    g = 0.52 + detail * 0.11;
                    b = 0.34 + detail * 0.08;
                    rgh = 0.86;
                } else if temp > 0.62 && detail > 0.45 {
                    // Arid ochre/rust highlands
                    r = 0.56 + detail * 0.16;
                    g = 0.39 + detail * 0.13;
                    b = 0.22 + detail * 0.08;
                    rgh = 0.88;
                } else {
                    // Rich emerald forests & rugged slate mountains
                    let rock = ((alt - 0.42) / 0.30).clamp(0.0, 1.0);
                    let fr = 0.11 + detail * 0.10;
                    let fg = 0.30 + (1.0 - alt) * 0.16 + detail * 0.09;
                    let fb = 0.13 + detail * 0.06;
                    r = fr * (1.0 - rock) + (0.38 + detail * 0.12) * rock;
                    g = fg * (1.0 - rock) + (0.37 + detail * 0.11) * rock;
                    b = fb * (1.0 - rock) + (0.36 + detail * 0.10) * rock;
                    rgh = 0.84;
                }
                // Tactical urban/industrial glow grids on coastal plains
                if alt > 0.04 && alt < 0.40 && temp > 0.26 {
                    let urban = fbm3(dir * 22.0 + Vec3::new(4.0, 1.0, -2.0), 2);
                    if urban > 0.61 {
                        let k = ((urban - 0.61) / 0.16).clamp(0.0, 1.0).powi(2);
                        if dir.x >= 0.0 {
                            er += k * 0.18;
                            eg += k * 0.82;
                            eb += k * 1.0;
                        } else {
                            er += k * 1.0;
                            eg += k * 0.54;
                            eb += k * 0.12;
                        }
                    }
                }
            }

            // Crisp tangent-space terrain relief normals on land, smooth on ocean
            let xm = (x + w - 1) % w;
            let xp = (x + 1) % w;
            let hl = elev_buf[y * w + xm].max(sea_level);
            let hr = elev_buf[y * w + xp].max(sea_level);
            let hu = elev_buf[ym * w + x].max(sea_level);
            let hd = elev_buf[yp * w + x].max(sea_level);
            let strength = if elev >= sea_level { 9.0 } else { 0.35 };
            let nrm = Vec3::new((hl - hr) * strength, (hd - hu) * strength, 1.0).normalize();
            norm.extend_from_slice(&[
                u8c(nrm.x * 0.5 + 0.5),
                u8c(nrm.y * 0.5 + 0.5),
                u8c(nrm.z * 0.5 + 0.5),
                255,
            ]);

            // Glowing Cyan & Amber orbital command bases + Uplink pulse nodes
            let d0 = dir.distance(seat0);
            if d0 < 0.11 {
                let k = (1.0 - d0 / 0.11).powi(2);
                er += k * 0.20;
                eg += k * 0.95;
                eb += k * 1.0;
            }
            let d1 = dir.distance(seat1);
            if d1 < 0.11 {
                let k = (1.0 - d1 / 0.11).powi(2);
                er += k * 1.0;
                eg += k * 0.58;
                eb += k * 0.14;
            }
            for u_pos in &uplinks {
                let du = dir.distance(*u_pos);
                if du < 0.055 {
                    let k = (1.0 - du / 0.055).powi(2);
                    er += k * 0.55;
                    eg += k * 0.88;
                    eb += k * 1.0;
                }
            }

            diff.extend_from_slice(&[u8c(r), u8c(g), u8c(b), 255]);
            let met = if elev < sea_level { 0.18 } else { 0.04 };
            rough.extend_from_slice(&[0, u8c(rgh), u8c(met), 255]);
            emis.extend_from_slice(&[u8c(er), u8c(eg), u8c(eb), 255]);

            // Wispy atmospheric cloud bands (kept subtle so continents shine through)
            let swirl = Vec3::new(dir.x * 2.6, dir.y * 5.2, dir.z * 2.6);
            let cn = fbm3(swirl + Vec3::new(7.1, -2.3, 9.4), 4);
            let ca = ((cn - 0.55) / 0.22).clamp(0.0, 1.0).powf(1.5) * 0.52;
            clouds.extend_from_slice(&[240, 248, 255, u8c(ca)]);
        }
    }

    let make = |data: Vec<u8>, fmt: TextureFormat| {
        Image::new(
            Extent3d {
                width: w as u32,
                height: h as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            data,
            fmt,
            RenderAssetUsages::RENDER_WORLD,
        )
    };
    (
        make(diff, TextureFormat::Rgba8UnormSrgb),
        make(norm, TextureFormat::Rgba8Unorm),
        make(rough, TextureFormat::Rgba8Unorm),
        make(emis, TextureFormat::Rgba8UnormSrgb),
        make(clouds, TextureFormat::Rgba8UnormSrgb),
    )
}

fn starfield_mesh() -> Mesh {
    let mut pos = Vec::new();
    let mut norm = Vec::new();
    let mut cols = Vec::new();
    let mut idx = Vec::new();
    let mut s: u64 = 0x5645_4354_4f52_5052;
    let mut next = || {
        s = s
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((s >> 40) as f32) / ((1u32 << 24) as f32)
    };
    for i in 0..2400u32 {
        let z = next() * 2.0 - 1.0;
        let a = next() * std::f32::consts::TAU;
        let r = (1.0 - z * z).max(0.0).sqrt();
        let dir = Vec3::new(r * a.cos(), z, r * a.sin());
        let p = dir * 95.0;
        let right = dir.any_orthonormal_vector();
        let up = dir.cross(right);
        let sz = 0.045 + next().powi(4) * 0.11;
        let bright = 0.42 + next().powi(2) * 1.05;
        let tint = next();
        let col = if tint < 0.2 {
            [bright * 0.72, bright * 0.92, bright * 1.15, 1.0]
        } else if tint > 0.85 {
            [bright * 1.12, bright * 0.88, bright * 0.68, 1.0]
        } else {
            [bright, bright, bright * 1.04, 1.0]
        };
        let b = i * 4;
        for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            pos.push((p + (right * dx + up * dy) * sz).to_array());
            norm.push((-dir).to_array());
            cols.push(col);
        }
        idx.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
    }
    let mut m = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    m.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, norm);
    m.insert_attribute(Mesh::ATTRIBUTE_COLOR, cols);
    m.insert_indices(Indices::U32(idx));
    m
}

fn setup_backdrop(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut atmo_mats: ResMut<Assets<MenuAtmoMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    // 3D Camera with HDR Bloom + ACES-like TonyMcMapface tonemapping.
    // Planet sits at origin; camera looks slightly left so the planet sits
    // heroically in the right two-thirds of the main menu frame.
    commands.spawn((
        MenuCam,
        Camera3d::default(),
        Tonemapping::TonyMcMapface,
        Bloom {
            intensity: 0.24,
            low_frequency_boost: 0.45,
            prefilter: BloomPrefilter {
                threshold: 0.95,
                threshold_softness: 0.4,
            },
            ..Bloom::NATURAL
        },
        Transform::from_xyz(-2.25, 1.25, 9.4).looking_at(Vec3::new(-1.55, -0.05, 0.0), Vec3::Y),
    ));

    // Heroic side-on sun light carving a dramatic day/night terminator.
    let sun_dir = Vec3::new(0.76, 0.36, 0.54).normalize();
    commands.spawn((
        DirectionalLight {
            illuminance: 22_000.0,
            color: Color::srgb(1.0, 0.95, 0.88),
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::default().looking_to(-sun_dir, Vec3::Y),
    ));
    // Cool cyan rim bounce light on the dark hemisphere.
    commands.spawn((
        DirectionalLight {
            illuminance: 2_600.0,
            color: Color::srgb(0.28, 0.62, 0.95),
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::default().looking_to(sun_dir, Vec3::Y),
    ));

    // Procedural spinning planet + normal relief + clouds + Fresnel atmosphere halo.
    let (diff, norm, rough, emis, clouds) = bake_menu_planet();
    let planet_mat = mats.add(StandardMaterial {
        base_color_texture: Some(images.add(diff)),
        normal_map_texture: Some(images.add(norm)),
        metallic_roughness_texture: Some(images.add(rough)),
        emissive: LinearRgba::rgb(2.4, 2.4, 2.4),
        emissive_texture: Some(images.add(emis)),
        perceptual_roughness: 1.0,
        metallic: 1.0,
        reflectance: 0.55,
        ..default()
    });
    let tilt = Quat::from_rotation_z(-0.26) * Quat::from_rotation_x(0.18);
    let mut planet_mesh = Sphere::new(3.0).mesh().uv(128, 64);
    let _ = planet_mesh.generate_tangents();
    commands.spawn((
        SpinPlanet(0.055),
        Mesh3d(meshes.add(planet_mesh)),
        MeshMaterial3d(planet_mat),
        Transform::from_rotation(tilt),
        NotShadowCaster,
    ));

    let cloud_mat = mats.add(StandardMaterial {
        base_color: Color::srgba(0.95, 0.98, 1.0, 0.80),
        base_color_texture: Some(images.add(clouds)),
        alpha_mode: AlphaMode::Blend,
        perceptual_roughness: 0.95,
        ..default()
    });
    commands.spawn((
        SpinPlanet(0.078),
        Mesh3d(meshes.add(Sphere::new(3.045).mesh().uv(96, 48))),
        MeshMaterial3d(cloud_mat),
        Transform::from_rotation(tilt),
        NotShadowCaster,
    ));

    // Glowing Fresnel Rayleigh atmosphere shell.
    commands.spawn((
        Mesh3d(meshes.add(Sphere::new(3.22).mesh().uv(96, 48))),
        MeshMaterial3d(atmo_mats.add(MenuAtmoMaterial {
            color: Vec4::new(0.24, 0.72, 1.0, 1.15),
            sun_dir: Vec4::new(sun_dir.x, sun_dir.y, sun_dir.z, 0.0),
        })),
        NotShadowCaster,
    ));

    // Dual smooth high-resolution holographic orbital command rings (Cyan & Amber).
    let cyan_ring_mat = mats.add(StandardMaterial {
        base_color: Color::srgba(0.18, 0.9, 1.0, 0.65),
        emissive: LinearRgba::rgb(0.45, 2.2, 2.8),
        unlit: true,
        alpha_mode: AlphaMode::Add,
        ..default()
    });
    let amber_ring_mat = mats.add(StandardMaterial {
        base_color: Color::srgba(1.0, 0.62, 0.16, 0.52),
        emissive: LinearRgba::rgb(2.4, 1.25, 0.28),
        unlit: true,
        alpha_mode: AlphaMode::Add,
        ..default()
    });
    commands.spawn((
        SpinRing {
            speed: 0.12,
            axis: Vec3::Y,
        },
        Mesh3d(meshes.add(Torus::new(3.92, 3.955).mesh().major_resolution(160).minor_resolution(16))),
        MeshMaterial3d(cyan_ring_mat.clone()),
        Transform::from_rotation(Quat::from_rotation_x(0.42) * Quat::from_rotation_z(-0.28)),
        NotShadowCaster,
    ));
    commands.spawn((
        SpinRing {
            speed: -0.09,
            axis: Vec3::Y,
        },
        Mesh3d(meshes.add(Torus::new(4.42, 4.45).mesh().major_resolution(160).minor_resolution(16))),
        MeshMaterial3d(amber_ring_mat.clone()),
        Transform::from_rotation(Quat::from_rotation_x(-0.52) * Quat::from_rotation_z(0.36)),
        NotShadowCaster,
    ));

    // Subtle orbiting tactical beacons on the cyan & amber trajectories.
    let node_mesh = meshes.add(Sphere::new(0.065).mesh().uv(16, 10));
    for (idx, (rad, mat, rot)) in [
        (
            3.94,
            cyan_ring_mat,
            Quat::from_rotation_x(0.42) * Quat::from_rotation_z(-0.28),
        ),
        (
            4.44,
            amber_ring_mat,
            Quat::from_rotation_x(-0.52) * Quat::from_rotation_z(0.36),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let pivot = commands
            .spawn((
                SpinRing {
                    speed: if idx == 0 { 0.34 } else { -0.26 },
                    axis: Vec3::Y,
                },
                Transform::from_rotation(rot),
                Visibility::default(),
            ))
            .id();
        for k in 0..3 {
            let ang = k as f32 * std::f32::consts::TAU / 3.0 + idx as f32 * 0.9;
            let sat = commands
                .spawn((
                    Mesh3d(node_mesh.clone()),
                    MeshMaterial3d(mat.clone()),
                    Transform::from_xyz(ang.cos() * rad, 0.0, ang.sin() * rad),
                    NotShadowCaster,
                ))
                .id();
            commands.entity(pivot).add_child(sat);
        }
    }

    // Deep-space starfield backdrop.
    commands.spawn((
        SpinPlanet(0.005),
        Mesh3d(meshes.add(starfield_mesh())),
        MeshMaterial3d(mats.add(StandardMaterial {
            base_color: Color::WHITE,
            unlit: true,
            cull_mode: None,
            double_sided: true,
            ..default()
        })),
        NotShadowCaster,
    ));
}

fn animate_backdrop(
    time: Res<Time>,
    menu: Res<Menu>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut planets: Query<(&SpinPlanet, &mut Transform), Without<MenuCam>>,
    mut rings: Query<(&SpinRing, &mut Transform), (Without<SpinPlanet>, Without<MenuCam>)>,
    mut cam: Query<&mut Transform, With<MenuCam>>,
) {
    let dt = time.delta_secs().min(0.05);
    let t = time.elapsed_secs();
    for (s, mut tf) in &mut planets {
        tf.rotate_local_y(dt * s.0);
    }
    for (r, mut tf) in &mut rings {
        tf.rotate_local_axis(Dir3::new_unchecked(r.axis.normalize()), dt * r.speed);
    }
    if let Ok(mut tf) = cam.single_mut() {
        let mut mx = 0.0f32;
        let mut my = 0.0f32;
        if let Ok(win) = windows.single()
            && let Some(pos) = win.cursor_position()
        {
            mx = (pos.x / win.width().max(1.0) - 0.5) * 0.45;
            my = (0.5 - pos.y / win.height().max(1.0)) * 0.28;
        }
        // Frame the planet on the right on Main, centered subtly behind glass on Setup/Replays.
        let (target_pos, target_look) = match menu.screen {
            Screen::Main => (
                Vec3::new(-2.15 + mx + (t * 0.22).sin() * 0.14, 1.15 + my + (t * 0.17).cos() * 0.09, 9.2),
                Vec3::new(-1.55, -0.05, 0.0),
            ),
            Screen::Setup | Screen::Replays => (
                Vec3::new(mx * 0.6, 1.35 + my * 0.6, 10.6),
                Vec3::new(0.0, -0.1, 0.0),
            ),
        };
        let k = (dt * 4.0).clamp(0.0, 1.0);
        tf.translation = tf.translation.lerp(target_pos, k);
        let desired = tf.looking_at(target_look, Vec3::Y).rotation;
        tf.rotation = tf.rotation.slerp(desired, k);
    }
}

fn maybe_screenshot(
    mut commands: Commands,
    mut frames: Local<u32>,
    mut done: Local<bool>,
    mut exit: MessageWriter<AppExit>,
) {
    let Ok(path) = std::env::var("VP_MENU_SHOT") else {
        return;
    };
    *frames += 1;
    if *done {
        if *frames >= 28 {
            exit.write(AppExit::Success);
        }
        return;
    }
    if *frames >= 18 {
        *done = true;
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(path));
    }
}

// ---------------------------------------------------------------- drawing

#[derive(Component)]
struct Root;

#[derive(Component, Clone, Copy)]
struct HoverStyle {
    bg: Color,
    bg_hover: Color,
    border: Color,
    border_hover: Color,
}

const INK: Color = Color::srgb(0.90, 0.95, 1.0);
const DIM: Color = Color::srgb(0.56, 0.66, 0.78);
const CYAN: Color = Color::srgb(0.18, 0.90, 1.0);
const AMBER: Color = Color::srgb(1.0, 0.62, 0.16);
const GREEN: Color = Color::srgb(0.32, 0.92, 0.58);
const PANEL_BG: Color = Color::srgba(0.024, 0.044, 0.084, 0.84);
const PANEL_BORDER: Color = Color::srgba(0.24, 0.76, 1.0, 0.28);

fn hover_ui(
    windows: Query<&Window, With<PrimaryWindow>>,
    mut items: Query<(
        &HoverStyle,
        &ComputedNode,
        &UiGlobalTransform,
        &mut BackgroundColor,
        &mut BorderColor,
    )>,
) {
    let cursor = windows.single().ok().and_then(|w| w.cursor_position());
    for (style, node, tf, mut bg, mut border) in &mut items {
        let hit = cursor.is_some_and(|c| rect(node, tf).contains(c));
        bg.0 = if hit { style.bg_hover } else { style.bg };
        *border = BorderColor::all(if hit {
            style.border_hover
        } else {
            style.border
        });
    }
}

fn text(s: impl Into<String>, size: f32, color: Color) -> (Text, TextFont, TextColor) {
    (
        Text::new(s),
        TextFont::from_font_size(size),
        TextColor(color),
    )
}

fn button_styled(
    commands: &mut Commands,
    action: Action,
    label: &str,
    hint: &str,
    wide: bool,
    primary: bool,
) -> Entity {
    let style = if primary {
        HoverStyle {
            bg: Color::srgba(0.06, 0.24, 0.36, 0.90),
            bg_hover: Color::srgba(0.10, 0.36, 0.52, 0.96),
            border: Color::srgba(0.22, 0.88, 1.0, 0.75),
            border_hover: Color::srgba(0.45, 0.96, 1.0, 1.0),
        }
    } else {
        HoverStyle {
            bg: Color::srgba(0.05, 0.09, 0.16, 0.84),
            bg_hover: Color::srgba(0.09, 0.17, 0.28, 0.94),
            border: Color::srgba(0.32, 0.62, 0.92, 0.34),
            border_hover: Color::srgba(0.28, 0.86, 1.0, 0.78),
        }
    };
    let mut e = commands.spawn((
        action,
        style,
        Node {
            padding: UiRect::axes(px(if wide { 18 } else { 14 }), px(if wide { 12 } else { 8 })),
            margin: UiRect::all(px(4)),
            min_width: px(if wide { 360 } else { 0 }),
            column_gap: px(10),
            justify_content: if wide && !hint.is_empty() {
                JustifyContent::SpaceBetween
            } else {
                JustifyContent::Center
            },
            align_items: AlignItems::Center,
            border: UiRect {
                left: px(if primary { 4 } else { 2 }),
                right: px(1),
                top: px(1),
                bottom: px(1),
            },
            ..default()
        },
        BackgroundColor(style.bg),
        BorderColor::all(style.border),
    ));
    e.with_children(|p| {
        p.spawn(text(
            label,
            if wide { 19.0 } else { 17.0 },
            if primary { Color::WHITE } else { INK },
        ));
        if !hint.is_empty() {
            p.spawn(text(hint, 13.0, if primary { CYAN } else { DIM }));
        }
    });
    e.id()
}

fn button(commands: &mut Commands, action: Action, label: &str, wide: bool) -> Entity {
    button_styled(commands, action, label, "", wide, false)
}

/// A setting: its name, `<` value `>` (a click on the value steps it on, a
/// right click steps it back).
fn setting(
    commands: &mut Commands,
    field: Field,
    name: &str,
    value: &str,
    note: &str,
    note_color: Color,
    color: Color,
    focused: bool,
) -> Entity {
    let less = button(commands, Action::Step(field, -1), "<", false);
    let more = button(commands, Action::Step(field, 1), ">", false);
    let value = commands
        .spawn((
            Action::Step(field, 1),
            Node {
                width: px(390),
                padding: UiRect::axes(px(12), px(7)),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(px(1)),
                ..default()
            },
            BackgroundColor(Color::srgba(
                0.18,
                0.65,
                0.95,
                if focused { 0.16 } else { 0.04 },
            )),
            BorderColor::all(Color::srgba(
                0.24,
                0.85,
                1.0,
                if focused { 0.55 } else { 0.12 },
            )),
        ))
        .with_children(|p| {
            p.spawn(text(value, 18.0, color));
            if !note.is_empty() {
                p.spawn(text(note, 12.5, note_color));
            }
        })
        .id();
    let label = commands
        .spawn((
            Node {
                width: px(200),
                ..default()
            },
            children![text(name, 16.5, if focused { INK } else { DIM })],
        ))
        .id();
    commands
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            margin: UiRect::vertical(px(2)),
            ..default()
        })
        .add_children(&[label, less, value, more])
        .id()
}

fn build(
    mut commands: Commands,
    mut menu: ResMut<Menu>,
    probes: Res<Probes>,
    roots: Query<Entity, With<Root>>,
) {
    if !menu.dirty {
        return;
    }
    menu.dirty = false;
    for r in &roots {
        commands.entity(r).despawn();
    }

    match menu.screen {
        Screen::Main => {
            // Asymmetric tactical command deck on the left; live 3D planet owns the right.
            let replay_hint = match menu.replays.len() {
                0 => "[R]".to_string(),
                1 => "1 replay  [R]".to_string(),
                n => format!("{n} replays  [R]"),
            };

            let play_btn = button_styled(
                &mut commands,
                Action::Go(Screen::Setup),
                "PLAY A ROUND",
                "[P / ENTER]",
                true,
                true,
            );
            let replays_btn = button_styled(
                &mut commands,
                Action::Go(Screen::Replays),
                "WATCH REPLAYS",
                &replay_hint,
                true,
                false,
            );
            let quit_btn = button_styled(
                &mut commands,
                Action::Quit,
                "QUIT",
                "[ESC]",
                true,
                false,
            );

            // Live cluster endpoint telemetry strip on the main screen.
            let model_rows: Vec<(String, String, Color)> = menu
                .agents
                .iter()
                .filter(|a| a.kind == Kind::Model)
                .map(|a| {
                    let (tag, col) = match probes.get(&a.name) {
                        Health::Up => ("ONLINE".into(), GREEN),
                        Health::NoRoute => ("TERMINAL".into(), AMBER),
                        Health::Checking => ("PROBING...".into(), DIM),
                        Health::Down(_) => ("OFFLINE".into(), Color::srgb(0.95, 0.42, 0.42)),
                    };
                    (a.name.clone(), tag, col)
                })
                .collect();

            let status_msg = menu.status.clone();
            let bot_count = menu.agents.iter().filter(|a| a.kind == Kind::Bot).count();

            let panel = commands
                .spawn((
                    Node {
                        width: px(468),
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::axes(px(34), px(32)),
                        margin: UiRect::left(px(72)),
                        border: UiRect {
                            left: px(3),
                            right: px(1),
                            top: px(1),
                            bottom: px(1),
                        },
                        ..default()
                    },
                    BackgroundColor(PANEL_BG),
                    BorderColor::all(PANEL_BORDER),
                ))
                .with_children(|p| {
                    // Top rules / protocol eyebrow badge
                    p.spawn((
                        Node {
                            padding: UiRect::axes(px(10), px(4)),
                            margin: UiRect::bottom(px(18)),
                            align_self: AlignSelf::FlexStart,
                            border: UiRect::all(px(1)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.12, 0.72, 0.96, 0.14)),
                        BorderColor::all(Color::srgba(0.22, 0.86, 1.0, 0.45)),
                        children![text("RULES v6  //  PROTOCOL v4  //  20 HZ FIXED-POINT", 11.5, CYAN)],
                    ));

                    // Split high-contrast title
                    p.spawn((
                        Node {
                            flex_direction: FlexDirection::Column,
                            margin: UiRect::bottom(px(12)),
                            ..default()
                        },
                        children![
                            text("VECTOR", 58.0, Color::WHITE),
                            text("PROTOCOL", 58.0, CYAN),
                        ],
                    ));

                    // Dual Cyan / Amber team accent divider
                    p.spawn((
                        Node {
                            width: px(180),
                            height: px(3),
                            flex_direction: FlexDirection::Row,
                            margin: UiRect::bottom(px(14)),
                            ..default()
                        },
                        children![
                            (
                                Node {
                                    width: percent(62),
                                    height: percent(100),
                                    ..default()
                                },
                                BackgroundColor(CYAN),
                            ),
                            (
                                Node {
                                    width: percent(38),
                                    height: percent(100),
                                    ..default()
                                },
                                BackgroundColor(AMBER),
                            ),
                        ],
                    ));

                    // Subtitle
                    p.spawn((
                        Node {
                            margin: UiRect::bottom(px(26)),
                            ..default()
                        },
                        children![text(
                            "Spherical-planet RTS benchmark for language models, bots & humans.",
                            15.5,
                            DIM,
                        )],
                    ));
                })
                .add_children(&[play_btn, replays_btn, quit_btn])
                .with_children(|p| {
                    // Cluster & Bot Telemetry Box
                    p.spawn((
                        Node {
                            margin: UiRect::top(px(24)),
                            padding: UiRect::axes(px(14), px(12)),
                            flex_direction: FlexDirection::Column,
                            border: UiRect::all(px(1)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.015, 0.028, 0.055, 0.78)),
                        BorderColor::all(Color::srgba(0.4, 0.65, 0.95, 0.2)),
                    ))
                    .with_children(|t| {
                        t.spawn((
                            Node {
                                margin: UiRect::bottom(px(8)),
                                justify_content: JustifyContent::SpaceBetween,
                                flex_direction: FlexDirection::Row,
                                ..default()
                            },
                            children![
                                text("SEAT TELEMETRY", 11.5, CYAN),
                                text(format!("{bot_count} local bots ready"), 11.5, DIM),
                            ],
                        ));
                        if model_rows.is_empty() {
                            t.spawn(text("No LLM endpoints in cluster config", 13.0, DIM));
                        } else {
                            for (name, tag, col) in &model_rows {
                                t.spawn((
                                    Node {
                                        flex_direction: FlexDirection::Row,
                                        justify_content: JustifyContent::SpaceBetween,
                                        margin: UiRect::vertical(px(2)),
                                        ..default()
                                    },
                                    children![
                                        text(name.clone(), 13.5, INK),
                                        text(tag.clone(), 12.0, *col),
                                    ],
                                ));
                            }
                        }
                    });

                    if !status_msg.is_empty() {
                        p.spawn((
                            Node {
                                margin: UiRect::top(px(12)),
                                ..default()
                            },
                            children![text(status_msg, 14.0, Color::srgb(1.0, 0.55, 0.45))],
                        ));
                    }
                })
                .id();

            // Subtle bottom-right orbital telemetry caption over the 3D planet.
            let corner = commands
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        right: px(32),
                        bottom: px(24),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::FlexEnd,
                        ..default()
                    },
                    children![
                        text("PLANET RADIUS 800  //  5 UPLINKS  //  25:00 CAP", 12.0, Color::srgba(0.65, 0.82, 0.96, 0.65)),
                        text("CYAN SEAT 0 (0, 0)  vs  AMBER SEAT 1 (0, 180)", 11.5, Color::srgba(0.55, 0.68, 0.82, 0.55)),
                    ],
                ))
                .id();

            commands
                .spawn((
                    Root,
                    Node {
                        width: percent(100),
                        height: percent(100),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::FlexStart,
                        ..default()
                    },
                ))
                .add_children(&[panel, corner]);
        }
        Screen::Setup => {
            let mut items: Vec<Entity> = Vec::new();
            items.push(
                commands
                    .spawn((
                        Node {
                            flex_direction: FlexDirection::Row,
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Baseline,
                            width: percent(100),
                            margin: UiRect::bottom(px(6)),
                            ..default()
                        },
                        children![
                            text("ROUND SETUP", 30.0, Color::WHITE),
                            text("VECTOR PROTOCOL  //  RULES v6", 12.5, CYAN),
                        ],
                    ))
                    .id(),
            );
            items.push(
                commands
                    .spawn((
                        Node {
                            margin: UiRect::bottom(px(14)),
                            ..default()
                        },
                        children![text(
                            "Up/Down select  |  Left/Right or click change (right-click: back)  |  S swap  |  Enter launch",
                            13.0,
                            DIM,
                        )],
                    ))
                    .id(),
            );
            let m = &*menu;
            let seat_value = |s: usize| match m.seat(s) {
                Some(a) => match a.kind {
                    Kind::Human => (
                        a.name.clone(),
                        format!("you, at the viewer ({})", a.base_url),
                    ),
                    Kind::Bot => (a.name.clone(), format!("baseline bot ({})", a.base_url)),
                    Kind::Model => {
                        let (h, _) = probes.get(&a.name).note();
                        (a.name.clone(), format!("{}  {h}", a.base_url))
                    }
                },
                None => ("(none configured)".into(), String::new()),
            };
            let seat_color = |s: usize| match m.seat(s) {
                Some(a) if a.kind == Kind::Model => probes.get(&a.name).note().1,
                _ => DIM,
            };
            let (s0, n0) = seat_value(0);
            let (s1, n1) = seat_value(1);
            let rows = [
                (
                    Field::Mode,
                    "Mode",
                    MODES[m.mode].0.to_string(),
                    String::new(),
                    INK,
                ),
                (Field::Seat(0), "Cyan (seat 0)", s0, n0, CYAN),
                (Field::Seat(1), "Amber (seat 1)", s1, n1, AMBER),
                (
                    Field::Seed,
                    "Seed",
                    m.seed.to_string(),
                    "the map and its polar mirror".into(),
                    INK,
                ),
                (
                    Field::Planet,
                    "Planet",
                    PLANETS[m.planet].to_string(),
                    "biome palette in the viewer".into(),
                    INK,
                ),
                (
                    Field::Window,
                    "Decision window",
                    format!("{} s", m.window),
                    "game time between simultaneous turns".into(),
                    INK,
                ),
                (
                    Field::Timeout,
                    "Timeout",
                    match TIMEOUTS[m.timeout] {
                        0 => "none (turn-based)".into(),
                        t => format!("{t} s per window"),
                    },
                    "a missed window gives no new orders".into(),
                    INK,
                ),
                (
                    Field::MaxWindows,
                    "Max windows",
                    match MAX_WINDOWS[m.max_windows] {
                        0 => "no limit (to the 25:00 cap)".into(),
                        n => format!("stop after {n}"),
                    },
                    String::new(),
                    INK,
                ),
                (
                    Field::Record,
                    "Recording",
                    if m.record {
                        "kept in replays/"
                    } else {
                        "not kept"
                    }
                    .to_string(),
                    String::new(),
                    INK,
                ),
            ];
            let focus = FIELDS[menu.focus];
            for (field, name, value, note, color) in rows {
                let note_color = match field {
                    Field::Seat(seat) => seat_color(seat),
                    _ => DIM,
                };
                let row = setting(
                    &mut commands,
                    field,
                    name,
                    &value,
                    &note,
                    note_color,
                    color,
                    field == focus,
                );
                items.push(row);
            }
            let back = button_styled(&mut commands, Action::Go(Screen::Main), "Back", "[ESC]", false, false);
            let swap = button_styled(&mut commands, Action::Swap, "Swap seats", "[S]", false, false);
            let go = button_styled(&mut commands, Action::Launch, "LAUNCH MATCH", "[ENTER]", false, true);
            items.push(
                commands
                    .spawn(Node {
                        flex_direction: FlexDirection::Row,
                        margin: UiRect::top(px(18)),
                        ..default()
                    })
                    .add_children(&[back, swap, go])
                    .id(),
            );
            if !menu.status.is_empty() {
                items.push(
                    commands
                        .spawn((
                            text(menu.status.clone(), 15.0, Color::srgb(1.0, 0.55, 0.45)),
                            Node {
                                margin: UiRect::top(px(12)),
                                max_width: px(760),
                                ..default()
                            },
                        ))
                        .id(),
                );
            }
            let card = commands
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        padding: UiRect::axes(px(34), px(26)),
                        border: UiRect::all(px(1)),
                        ..default()
                    },
                    BackgroundColor(PANEL_BG),
                    BorderColor::all(PANEL_BORDER),
                ))
                .add_children(&items)
                .id();
            commands
                .spawn((
                    Root,
                    Node {
                        width: percent(100),
                        height: percent(100),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                ))
                .add_children(&[card]);
        }
        Screen::Replays => {
            let mut items: Vec<Entity> = Vec::new();
            items.push(
                commands
                    .spawn((
                        Node {
                            flex_direction: FlexDirection::Row,
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Baseline,
                            width: px(560),
                            margin: UiRect::bottom(px(14)),
                            ..default()
                        },
                        children![
                            text("REPLAY ARCHIVE", 28.0, Color::WHITE),
                            text("newest first", 13.0, CYAN),
                        ],
                    ))
                    .id(),
            );
            let start = menu.page * PER_PAGE;
            let shown: Vec<(usize, String)> = menu
                .replays
                .iter()
                .enumerate()
                .skip(start)
                .take(PER_PAGE)
                .map(|(i, p)| {
                    (
                        i,
                        p.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    )
                })
                .collect();
            if shown.is_empty() {
                items.push(
                    commands
                        .spawn(text("no replays in replays/", 17.0, DIM))
                        .id(),
                );
            }
            for (i, name) in shown {
                items.push(button_styled(
                    &mut commands,
                    Action::Replay(i),
                    &name,
                    "WATCH",
                    true,
                    false,
                ));
            }
            let pages = menu.replays.len().div_ceil(PER_PAGE).max(1);
            let prev = button(&mut commands, Action::Page(-1), "<", false);
            let page = commands
                .spawn((
                    Node {
                        margin: UiRect::axes(px(12), px(0)),
                        ..default()
                    },
                    children![text(format!("page {} of {pages}", menu.page + 1), 15.0, DIM)],
                ))
                .id();
            let next = button(&mut commands, Action::Page(1), ">", false);
            let back = button_styled(&mut commands, Action::Go(Screen::Main), "Back", "[ESC]", false, false);
            items.push(
                commands
                    .spawn(Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        margin: UiRect::top(px(14)),
                        ..default()
                    })
                    .add_children(&[back, prev, page, next])
                    .id(),
            );
            if !menu.status.is_empty() {
                items.push(
                    commands
                        .spawn((
                            text(menu.status.clone(), 15.0, Color::srgb(1.0, 0.55, 0.45)),
                            Node {
                                margin: UiRect::top(px(12)),
                                ..default()
                            },
                        ))
                        .id(),
                );
            }
            let card = commands
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        padding: UiRect::axes(px(34), px(26)),
                        border: UiRect::all(px(1)),
                        ..default()
                    },
                    BackgroundColor(PANEL_BG),
                    BorderColor::all(PANEL_BORDER),
                ))
                .add_children(&items)
                .id();
            commands
                .spawn((
                    Root,
                    Node {
                        width: percent(100),
                        height: percent(100),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                ))
                .add_children(&[card]);
        }
    }
}
