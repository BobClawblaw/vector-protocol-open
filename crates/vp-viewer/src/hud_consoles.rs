//! In-frame broadcast LLM console overlays (`--hud-consoles DIR`):
//!
//! Parses `DIR/p0.log` and `DIR/p1.log` written by `vp-arena` by decision window
//! (`━━ window N · M:SS ━━`) and renders sleek Cyan & Amber live reasoning/orders
//! terminals docked at the bottom-left and bottom-right of the main viewport,
//! synchronized to the replay's current decision window and streaming progressively
//! across each window so viewers can literally watch both LLMs think and issue
//! commands in real time in recorded videos and replays.

use crate::{Playback, TEAM};
use bevy::prelude::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use vp_sim::TICKS_PER_SECOND;

/// Parse `--hud-consoles DIR`, if present.
pub fn dir(args: &[String]) -> Option<PathBuf> {
    args.iter()
        .position(|a| a == "--hud-consoles")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
}

#[derive(Clone, Debug, Default)]
struct WindowLog {
    thought: String,
    orders: Vec<String>,
    rejected: Vec<String>,
    cost: String,
}

#[derive(Resource)]
pub struct HudConsoles {
    seats: [BTreeMap<usize, WindowLog>; 2],
    labels: [String; 2],
}

impl HudConsoles {
    pub fn load(dir: &std::path::Path, labels: [String; 2]) -> Self {
        let seats = [0, 1].map(|seat| {
            let path = dir.join(format!("p{seat}.log"));
            match std::fs::read_to_string(&path) {
                Ok(raw) => {
                    let parsed = parse_console_log(&raw);
                    eprintln!(
                        "hud-consoles: loaded {} windows for p{seat} from {}",
                        parsed.len(),
                        path.display()
                    );
                    parsed
                }
                Err(e) => {
                    eprintln!("hud-consoles: could not read {}: {e}", path.display());
                    BTreeMap::new()
                }
            }
        });
        Self { seats, labels }
    }
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for d in chars.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

/// Format a raw JSON order line into a crisp, human-readable terminal command.
fn compact_order(raw: &str) -> String {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim()) else {
        return raw.trim().to_string();
    };
    let cmd = v["cmd"].as_str().unwrap_or("?");
    fn short_def(d: &str) -> &str {
        d.rsplit('/').next().unwrap_or(d)
    }
    match cmd {
        "build" => {
            let f = v["fabber"].as_u64().unwrap_or(0);
            let d = short_def(v["def"].as_str().unwrap_or("?"));
            let lat = v["lat"].as_f64().unwrap_or(0.0);
            let lon = v["lon"].as_f64().unwrap_or(0.0);
            format!("> build #{f} {d} ({lat:.0},{lon:.0})")
        }
        "train" => {
            let f = v["factory"].as_u64().unwrap_or(0);
            let d = short_def(v["def"].as_str().unwrap_or("?"));
            let n = v["count"].as_u64().unwrap_or(1);
            let rep = if v["repeat"].as_bool() == Some(true) {
                " [repeat]"
            } else {
                ""
            };
            format!("> train #{f} {d} x{n}{rep}")
        }
        "move_group" => {
            let g = v["group"].as_str().unwrap_or("army");
            let lat = v["lat"].as_f64().unwrap_or(0.0);
            let lon = v["lon"].as_f64().unwrap_or(0.0);
            let atk = if v["attack_move"].as_bool() == Some(true) {
                " [atk]"
            } else {
                ""
            };
            format!("> move_group {g} -> ({lat:.0},{lon:.0}){atk}")
        }
        "move" => {
            let n = v["ids"].as_array().map(|a| a.len()).unwrap_or(0);
            let lat = v["lat"].as_f64().unwrap_or(0.0);
            let lon = v["lon"].as_f64().unwrap_or(0.0);
            let atk = if v["attack_move"].as_bool() == Some(true) {
                " [atk]"
            } else {
                ""
            };
            format!("> move {n}u -> ({lat:.0},{lon:.0}){atk}")
        }
        "rally" => {
            let f = v["factory"].as_u64().unwrap_or(0);
            let lat = v["lat"].as_f64().unwrap_or(0.0);
            let lon = v["lon"].as_f64().unwrap_or(0.0);
            format!("> rally #{f} -> ({lat:.0},{lon:.0})")
        }
        "attack" => {
            let n = v["ids"].as_array().map(|a| a.len()).unwrap_or(0);
            let t = v["target"].as_u64().unwrap_or(0);
            format!("> attack {n}u -> #{t}")
        }
        "resume" => {
            let f = v["fabber"].as_u64().unwrap_or(0);
            let t = v["target"].as_u64().unwrap_or(0);
            format!("> resume #{f} on #{t}")
        }
        "cancel" => {
            let t = v["target"].as_u64().unwrap_or(0);
            format!("> cancel #{t}")
        }
        "repeat" => {
            let f = v["factory"].as_u64().unwrap_or(0);
            let on = v["enabled"].as_bool().unwrap_or(false);
            format!("> repeat #{f} = {on}")
        }
        "set_stance" => {
            let n = v["ids"].as_array().map(|a| a.len()).unwrap_or(0);
            let st = v["stance"].as_str().unwrap_or("?");
            format!("> stance {n}u = {st}")
        }
        "stop" => {
            let n = v["ids"].as_array().map(|a| a.len()).unwrap_or(0);
            format!("> stop {n}u")
        }
        _ => format!("> {cmd}"),
    }
}

fn parse_console_log(raw: &str) -> BTreeMap<usize, WindowLog> {
    let clean = strip_ansi(raw);
    let mut out = BTreeMap::new();
    for part in clean.split("━━ window ").skip(1) {
        let Some((head_line, body)) = part.split_once('\n') else {
            continue;
        };
        let num_str: String = head_line.chars().take_while(|c| c.is_ascii_digit()).collect();
        let Ok(win_idx) = num_str.parse::<usize>() else {
            continue;
        };

        // Extract optional chain-of-thought (`thinking` section)
        let mut thinking_text = String::new();
        if let Some(ti) = body.find("\nthinking\n") {
            let rest = &body[ti + "\nthinking\n".len()..];
            let end = rest
                .find("\nreply\n")
                .or_else(|| rest.find("\norders:"))
                .unwrap_or(rest.len());
            thinking_text = rest[..end].trim().to_string();
        }

        // Extract `intent` and `note` from the JSON reply block
        let mut intent = String::new();
        let mut note = String::new();
        if let Some(ri) = body.find("\nreply\n") {
            let rest = &body[ri + "\nreply\n".len()..];
            let end = rest.find("\norders:").unwrap_or(rest.len());
            let reply_chunk = rest[..end].trim();
            if let (Some(a), Some(b)) = (reply_chunk.find('{'), reply_chunk.rfind('}'))
                && a < b
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(&reply_chunk[a..=b])
            {
                if let Some(s) = v["intent"].as_str() {
                    intent = s.trim().to_string();
                }
                if let Some(s) = v["note"].as_str() {
                    note = s.trim().to_string();
                }
            }
        }

        // Compose the clearest, highest-signal thought stream for the terminal
        let thought = if !thinking_text.is_empty() {
            thinking_text
        } else if !note.is_empty() && !intent.is_empty() {
            format!("{intent}\n[plan] {note}")
        } else if !note.is_empty() {
            note
        } else {
            intent
        };

        // Extract issued orders, rejections, and cost summary
        let mut orders = Vec::new();
        let mut rejected = Vec::new();
        let mut cost = String::new();
        let mut in_orders = false;
        for line in body.lines() {
            if let Some(rest) = line.strip_prefix("orders:") {
                in_orders = true;
                if thought.is_empty() && !rest.trim().is_empty() {
                    // handled below if needed
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("rejected ") {
                in_orders = false;
                let msg = rest.split_once(": ").map(|(_, m)| m).unwrap_or(rest);
                let short = msg.split_once(": ").map(|(_, m)| m).unwrap_or(msg);
                rejected.push(format!("! {}", short.trim()));
                continue;
            }
            if line.contains("tok/s") && line.contains("commands") {
                in_orders = false;
                cost = line.trim().to_string();
                continue;
            }
            if in_orders && line.starts_with("  {") {
                orders.push(compact_order(line));
            }
        }

        out.insert(
            win_idx,
            WindowLog {
                thought,
                orders,
                rejected,
                cost,
            },
        );
    }
    out
}

#[derive(Component)]
struct ConsoleHeader(usize);
#[derive(Component)]
struct ConsoleThought(usize);
#[derive(Component)]
struct ConsoleOrders(usize);
#[derive(Component)]
struct ConsoleErrors(usize);

fn spawn_overlay(mut commands: Commands, consoles: Res<HudConsoles>) {
    for (p, &team) in TEAM.iter().enumerate() {
        let bg = BackgroundColor(Color::srgba(0.015, 0.025, 0.045, 0.82));
        let side = if p == 0 {
            Node {
                left: px(12),
                ..default()
            }
        } else {
            Node {
                right: px(12),
                ..default()
            }
        };
        let accent_dim = team.with_alpha(0.78);
        let label = consoles.labels[p].clone();
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: px(36),
                width: px(415),
                height: px(252),
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip(),
                padding: UiRect::axes(px(10), px(7)),
                border: UiRect {
                    left: px(3),
                    top: px(1),
                    right: px(1),
                    bottom: px(1),
                },
                ..side
            },
            bg,
            BorderColor::all(accent_dim),
            children![
                (
                    ConsoleHeader(p),
                    Text::new(format!("{label} TERMINAL")),
                    TextFont::from_font_size(12.5),
                    TextColor(team),
                ),
                (
                    ConsoleThought(p),
                    Node {
                        margin: UiRect::top(px(5)),
                        ..default()
                    },
                    Text::new(""),
                    TextFont::from_font_size(12.0),
                    TextColor(Color::srgb(0.98, 0.88, 0.48)),
                ),
                (
                    ConsoleOrders(p),
                    Node {
                        margin: UiRect::top(px(6)),
                        ..default()
                    },
                    Text::new(""),
                    TextFont::from_font_size(11.5),
                    TextColor(Color::srgb(0.46, 0.96, 0.56)),
                ),
                (
                    ConsoleErrors(p),
                    Node {
                        margin: UiRect::top(px(4)),
                        ..default()
                    },
                    Text::new(""),
                    TextFont::from_font_size(11.0),
                    TextColor(Color::srgb(1.0, 0.45, 0.40)),
                ),
            ],
        ));
    }
}

fn wrap_lines(s: &str, width: usize, max_lines: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    for raw_line in s.lines() {
        let mut cur = String::new();
        for w in raw_line.split_whitespace() {
            if !cur.is_empty() && cur.len() + 1 + w.len() > width {
                lines.push(std::mem::take(&mut cur));
                if lines.len() >= max_lines {
                    break;
                }
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(w);
        }
        if !cur.is_empty() && lines.len() < max_lines {
            lines.push(cur);
        }
        if lines.len() >= max_lines {
            break;
        }
    }
    lines.join("\n")
}

fn update_overlay(
    pb: Res<Playback>,
    consoles: Res<HudConsoles>,
    mut headers: Query<(&ConsoleHeader, &mut Text), (Without<ConsoleThought>, Without<ConsoleOrders>, Without<ConsoleErrors>)>,
    mut thoughts: Query<(&ConsoleThought, &mut Text), (Without<ConsoleHeader>, Without<ConsoleOrders>, Without<ConsoleErrors>)>,
    mut orders_q: Query<(&ConsoleOrders, &mut Text), (Without<ConsoleHeader>, Without<ConsoleThought>, Without<ConsoleErrors>)>,
    mut errors_q: Query<(&ConsoleErrors, &mut Text), (Without<ConsoleHeader>, Without<ConsoleThought>, Without<ConsoleOrders>)>,
) {
    let win_ticks = pb.log.header.window_ticks.max(1);
    let tick = pb.replayer.world.tick;
    // Decision window 1 covers ticks 0..200, window 2 covers 200..400, etc.
    let win_idx = (tick / win_ticks) as usize + 1;
    let frac = ((tick % win_ticks) as f32 / win_ticks as f32).clamp(0.0, 1.0);
    let game_s = tick / TICKS_PER_SECOND;

    for p in 0..2 {
        let map = &consoles.seats[p];
        let entry = map
            .get(&win_idx)
            .or_else(|| map.range(..=win_idx).next_back().map(|(_, v)| v));

        let Some(w) = entry else { continue };

        // Crisp single-line ASCII header (Bevy's default FiraMono lacks '·' and '▌').
        let mut secs_part = "";
        let mut tps_part = "";
        let mut cmds_part = "";
        for part in w.cost.split('·').map(str::trim) {
            if part.ends_with('s') && !part.contains("tok/s") {
                secs_part = part;
            } else if part.contains("tok/s") {
                tps_part = part;
            } else if part.contains("commands") {
                cmds_part = part.split(',').next().unwrap_or(part).trim();
            }
        }
        let mut meta = Vec::new();
        if !secs_part.is_empty() {
            meta.push(secs_part);
        }
        if !tps_part.is_empty() {
            meta.push(tps_part);
        }
        if !cmds_part.is_empty() {
            meta.push(cmds_part);
        }
        let hdr = if meta.is_empty() {
            format!(
                "{} | w{} ({:02}:{:02})",
                consoles.labels[p].to_uppercase(),
                win_idx,
                game_s / 60,
                game_s % 60
            )
        } else {
            format!(
                "{} | w{} | {}",
                consoles.labels[p].to_uppercase(),
                win_idx,
                meta.join(" | ")
            )
        };

        // Keep strategic thought clearly readable immediately while streaming the tail!
        let wrapped_thought = wrap_lines(&w.thought, 52, 6);
        let reveal_t = (0.55 + frac * 1.4).clamp(0.55, 1.0);
        let chars: Vec<char> = wrapped_thought.chars().collect();
        let total_chars = chars.len();
        let take_n = ((total_chars as f32) * reveal_t).ceil() as usize;
        let mut shown_thought: String = chars.into_iter().take(take_n).collect();
        if take_n < total_chars {
            shown_thought.push('_');
        }

        // Reveal commands sequentially as the window unfolds (up to 6 visible lines)
        let total_orders = w.orders.len();
        let shown_orders_n = if total_orders == 0 {
            0
        } else {
            (((total_orders as f32) * (0.45 + frac * 0.95).clamp(0.45, 1.0)).ceil() as usize)
                .clamp(1, total_orders)
        };
        let start_o = shown_orders_n.saturating_sub(6);
        let mut order_lines: Vec<String> = w.orders[start_o..shown_orders_n]
            .iter()
            .map(|l| {
                if l.len() > 52 {
                    format!("{}...", &l[..49])
                } else {
                    l.clone()
                }
            })
            .collect();
        if total_orders > 6 && shown_orders_n < total_orders {
            order_lines.push(format!("  (+{} more)", total_orders - shown_orders_n));
        }
        let orders_text = order_lines.join("\n");

        let errors_text = if frac >= 0.35 && !w.rejected.is_empty() {
            w.rejected
                .iter()
                .take(2)
                .map(|e| {
                    if e.len() > 52 {
                        format!("{}...", &e[..49])
                    } else {
                        e.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            String::new()
        };

        for (h, mut t) in &mut headers {
            if h.0 == p && t.0 != hdr {
                t.0 = hdr.clone();
            }
        }
        for (th, mut t) in &mut thoughts {
            if th.0 == p && t.0 != shown_thought {
                t.0 = shown_thought.clone();
            }
        }
        for (o, mut t) in &mut orders_q {
            if o.0 == p && t.0 != orders_text {
                t.0 = orders_text.clone();
            }
        }
        for (er, mut t) in &mut errors_q {
            if er.0 == p && t.0 != errors_text {
                t.0 = errors_text.clone();
            }
        }
    }
}

pub struct HudConsolePlugin;

impl Plugin for HudConsolePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_overlay.after(crate::setup))
            .add_systems(Update, update_overlay.after(crate::hud));
    }
}
