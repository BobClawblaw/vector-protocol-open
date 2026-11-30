//! Agent consoles in the viewer's own windows: one window per seat that
//! follows the console log the arena writes for it (`vp-arena --console DIR`,
//! `DIR/p<seat>.log`), so the back-and-forth with each agent is watched
//! without terminal tabs: the observation it was sent, its reasoning and reply
//! as they stream in, the parsed orders, what the sim rejected, and the cost
//! of each window. The log files stay the record; these windows only read them.
//!
//! `--consoles DIR` opens them. The text is selectable by line: drag (or
//! click, Shift-click) to select, Cmd/Ctrl+C copies, Cmd/Ctrl+A selects all;
//! the buttons copy the selection, the decision window in view, or the whole
//! log. The wheel scrolls; End (or the button) follows the end again.

use bevy::camera::RenderTarget;
use bevy::input::mouse::{AccumulatedMouseMotion, MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowRef};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

const FONT: f32 = 13.0;
/// The default font is monospace: each character is this wide.
const CHAR_W: f32 = FONT * 0.6;
const ROW_H: f32 = 16.0;
/// Height of the button bar above the text.
const BAR_H: f32 = 30.0;
const PAD: f32 = 8.0;
/// Text rows kept as nodes per window (enough for a tall screen).
const MAX_ROWS: usize = 90;

/// `--consoles DIR`, or None.
pub fn dir(args: &[String]) -> Option<PathBuf> {
    args.iter()
        .position(|a| a == "--consoles")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
}

pub struct ConsolePlugin {
    pub dir: PathBuf,
    /// Each seat's label, for the window titles.
    pub seats: Vec<String>,
}

impl Plugin for ConsolePlugin {
    fn build(&self, app: &mut App) {
        let (dir, seats) = (self.dir.clone(), self.seats.clone());
        app.add_systems(Startup, move |mut commands: Commands| {
            for (seat, label) in seats.iter().enumerate() {
                open(&mut commands, seat, label, dir.join(format!("p{seat}.log")));
            }
        })
        .add_systems(
            Update,
            (follow, input, show).chain().before(crate::camera_control),
        );
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Ink {
    Plain,
    Thinking,
    Reply,
    Orders,
    Problem,
    Cost,
}

impl Ink {
    fn color(self, bold: bool) -> Color {
        match self {
            Ink::Plain if bold => Color::WHITE,
            Ink::Plain => Color::srgb(0.78, 0.82, 0.88),
            Ink::Thinking => Color::srgb(0.95, 0.82, 0.35),
            Ink::Reply => Color::srgb(1.0, 1.0, 1.0),
            Ink::Orders => Color::srgb(0.45, 0.95, 0.5),
            Ink::Problem => Color::srgb(1.0, 0.42, 0.38),
            Ink::Cost => Color::srgb(0.4, 0.88, 0.95),
        }
    }
}

struct Line {
    text: String,
    ink: Ink,
    bold: bool,
}

/// One displayed row: part of a line, wrapped to the window's width.
struct Row {
    line: usize,
    start: usize,
    end: usize,
}

#[derive(Component)]
struct Console {
    path: PathBuf,
    read: u64,
    /// Bytes read past the last complete character.
    pending: Vec<u8>,
    lines: Vec<Line>,
    /// The colour state the log's escape codes have set.
    ink: Ink,
    bold: bool,
    rows: Vec<Row>,
    cols: usize,
    top: usize,
    follow: bool,
    /// Selected rows: (anchor, end), inclusive either way round.
    selection: Option<(usize, usize)>,
    dragging: bool,
    note: String,
    note_age: f32,
    since_read: f32,
}

#[derive(Component)]
struct RowSlot {
    window: Entity,
    i: usize,
}

#[derive(Component, Clone, Copy, PartialEq)]
enum Button {
    Selection,
    Window,
    All,
    End,
}

#[derive(Component)]
struct BarNote(Entity);

fn open(commands: &mut Commands, seat: usize, label: &str, path: PathBuf) {
    let window = commands
        .spawn((
            Window {
                title: format!("p{seat} console: {label}"),
                resolution: (820, 900).into(),
                ..default()
            },
            Console {
                path,
                read: 0,
                pending: Vec::new(),
                lines: vec![Line {
                    text: String::new(),
                    ink: Ink::Plain,
                    bold: false,
                }],
                ink: Ink::Plain,
                bold: false,
                rows: Vec::new(),
                cols: 0,
                top: 0,
                follow: true,
                selection: None,
                dragging: false,
                note: String::new(),
                note_age: 0.0,
                since_read: 1.0,
            },
        ))
        .id();
    let camera = commands
        .spawn((
            Camera2d,
            Camera {
                order: 10 + seat as isize,
                clear_color: ClearColorConfig::Custom(Color::srgb(0.02, 0.025, 0.035)),
                ..default()
            },
            RenderTarget::Window(WindowRef::Entity(window)),
        ))
        .id();
    let button = |b: Button, label: &str| {
        (
            b,
            Node {
                padding: UiRect::axes(px(8), px(3)),
                margin: UiRect::right(px(6)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.12, 0.17, 0.25)),
            children![crate::text(label, 13.0, Color::srgb(0.85, 0.92, 1.0))],
        )
    };
    let root = commands
        .spawn((
            UiTargetCamera(camera),
            Node {
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                padding: UiRect::horizontal(px(PAD)),
                ..default()
            },
        ))
        .id();
    let bar = commands
        .spawn((
            Node {
                height: px(BAR_H),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                ..default()
            },
            children![
                button(Button::Selection, "Copy selection (Cmd+C)"),
                button(Button::Window, "Copy window"),
                button(Button::All, "Copy all"),
                button(Button::End, "Follow (End)"),
            ],
        ))
        .id();
    let note = commands
        .spawn((
            BarNote(window),
            crate::text("", 13.0, Color::srgb(0.5, 1.0, 0.6)),
        ))
        .id();
    commands.entity(bar).add_child(note);
    let body = commands
        .spawn(Node {
            flex_direction: FlexDirection::Column,
            overflow: Overflow::clip(),
            flex_grow: 1.0,
            ..default()
        })
        .id();
    for i in 0..MAX_ROWS {
        let row = commands
            .spawn((
                RowSlot { window, i },
                Node {
                    height: px(ROW_H),
                    flex_shrink: 0.0,
                    display: Display::None,
                    ..default()
                },
                BackgroundColor(Color::NONE),
                Text::new(""),
                TextFont::from_font_size(FONT),
                TextColor(Color::WHITE),
                TextLayout::no_wrap(),
            ))
            .id();
        commands.entity(body).add_child(row);
    }
    commands.entity(root).add_children(&[bar, body]);
}

impl Console {
    /// Read what the arena has written since the last look. A file that got
    /// shorter was started again (a new match): read it from the top.
    fn read_more(&mut self) {
        let Ok(mut f) = std::fs::File::open(&self.path) else {
            return;
        };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.read {
            *self = Console {
                path: self.path.clone(),
                read: 0,
                pending: Vec::new(),
                lines: vec![Line {
                    text: String::new(),
                    ink: Ink::Plain,
                    bold: false,
                }],
                ink: Ink::Plain,
                bold: false,
                rows: Vec::new(),
                cols: self.cols,
                top: 0,
                follow: true,
                selection: None,
                dragging: false,
                note: String::new(),
                note_age: 0.0,
                since_read: 0.0,
            };
        }
        if len == self.read || f.seek(SeekFrom::Start(self.read)).is_err() {
            return;
        }
        let mut buf = Vec::new();
        if f.take(len - self.read).read_to_end(&mut buf).is_err() {
            return;
        }
        self.read += buf.len() as u64;
        self.pending.extend(buf);
        let text = match std::str::from_utf8(&self.pending) {
            Ok(s) => s.to_string(),
            Err(e) => {
                let ok = e.valid_up_to();
                String::from_utf8_lossy(&self.pending[..ok]).into_owned()
            }
        };
        self.pending.drain(..text.len());
        let first_changed = self.lines.len() - 1;
        self.append(&text);
        self.rewrap_from(first_changed);
    }

    /// Add text to the log, splitting lines and following its colour codes.
    fn append(&mut self, text: &str) {
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\x1b' => {
                    let mut code = String::new();
                    for d in chars.by_ref() {
                        if d.is_ascii_alphabetic() {
                            break;
                        }
                        code.push(d);
                    }
                    for n in code.trim_start_matches('[').split(';') {
                        match n {
                            "0" | "" => (self.ink, self.bold) = (Ink::Plain, false),
                            "1" => self.bold = true,
                            "33" => self.ink = Ink::Thinking,
                            "97" => self.ink = Ink::Reply,
                            "32" => self.ink = Ink::Orders,
                            "31" => self.ink = Ink::Problem,
                            "36" => self.ink = Ink::Cost,
                            _ => {}
                        }
                    }
                    let last = self.lines.last_mut().expect("a current line");
                    if last.text.is_empty() {
                        (last.ink, last.bold) = (self.ink, self.bold);
                    }
                }
                '\n' => self.lines.push(Line {
                    text: String::new(),
                    ink: self.ink,
                    bold: self.bold,
                }),
                '\r' => {}
                c => self.lines.last_mut().expect("a current line").text.push(c),
            }
        }
    }

    /// Re-wrap lines from `from` on (rows before it stay as they are).
    fn rewrap_from(&mut self, from: usize) {
        let keep = self
            .rows
            .iter()
            .position(|r| r.line >= from)
            .unwrap_or(self.rows.len());
        self.rows.truncate(keep);
        let cols = self.cols.max(20);
        for (i, line) in self.lines.iter().enumerate().skip(from) {
            let ends: Vec<usize> = line
                .text
                .char_indices()
                .map(|(b, _)| b)
                .chain(std::iter::once(line.text.len()))
                .collect();
            let chars = ends.len() - 1;
            let mut at = 0;
            loop {
                let next = (at + cols).min(chars);
                self.rows.push(Row {
                    line: i,
                    start: ends[at],
                    end: ends[next],
                });
                if next >= chars {
                    break;
                }
                at = next;
            }
        }
    }

    fn row_text(&self, r: &Row) -> &str {
        &self.lines[r.line].text[r.start..r.end]
    }

    /// The text of rows `a..=b`, wrapped rows joined back into their lines.
    fn copy_rows(&self, a: usize, b: usize) -> String {
        let mut s = String::new();
        for i in a..=b.min(self.rows.len().saturating_sub(1)) {
            let r = &self.rows[i];
            s.push_str(self.row_text(r));
            let line_ends = self.rows.get(i + 1).is_none_or(|n| n.line != r.line);
            if line_ends && i < b {
                s.push('\n');
            }
        }
        s
    }

    /// The decision window around row `at`: from its `━━ window` heading to
    /// the next one.
    fn window_rows(&self, at: usize) -> Option<(usize, usize)> {
        let head = |r: &Row| r.start == 0 && self.lines[r.line].text.starts_with("━━ window");
        let start = (0..=at.min(self.rows.len().checked_sub(1)?))
            .rev()
            .find(|&i| head(&self.rows[i]))?;
        let end = (start + 1..self.rows.len())
            .find(|&i| head(&self.rows[i]))
            .map_or(self.rows.len() - 1, |i| i - 1);
        Some((start, end))
    }

    fn copy(&mut self, text: String, what: &str) {
        let n = text.lines().count();
        self.note = match arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
            Ok(()) => format!("copied {what} ({n} lines)"),
            Err(e) => format!("copy failed: {e}"),
        };
        self.note_age = 0.0;
    }
}

fn follow(mut consoles: Query<(&mut Console, &Window)>, time: Res<Time>) {
    for (mut c, window) in &mut consoles {
        let cols = (((window.width() - 2.0 * PAD - 14.0) / CHAR_W) as usize).max(20);
        if cols != c.cols {
            c.cols = cols;
            c.rewrap_from(0);
        }
        c.since_read += time.delta_secs();
        if c.since_read >= 0.2 {
            c.since_read = 0.0;
            c.read_more();
        }
        c.note_age += time.delta_secs();
    }
}

/// A UI node's rectangle in its window's logical pixels.
fn rect(node: &ComputedNode, at: &UiGlobalTransform) -> Rect {
    let k = node.inverse_scale_factor();
    Rect::from_center_size(at.translation * k, node.size() * k)
}

fn input(
    mut consoles: Query<(Entity, &mut Console, &Window), Without<PrimaryWindow>>,
    primary: Query<&Window, (With<PrimaryWindow>, Without<Console>)>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut wheel: MessageReader<MouseWheel>,
    mut motion: ResMut<AccumulatedMouseMotion>,
    bar: Query<(
        &Button,
        &ComputedNode,
        &UiGlobalTransform,
        &ComputedUiTargetCamera,
    )>,
    targets: Query<&RenderTarget>,
) {
    // Route each scroll event strictly to the window macOS delivered it to, so
    // background or stale-cursor console windows never steal world zoom.
    for ev in wheel.read() {
        if let Ok((_, mut c, window)) = consoles.get_mut(ev.window) {
            let visible = (((window.height() - BAR_H) / ROW_H) as usize).clamp(1, MAX_ROWS);
            let last_top = c.rows.len().saturating_sub(visible);
            let lines = match ev.unit {
                MouseScrollUnit::Line => ev.y * 3.0,
                MouseScrollUnit::Pixel => ev.y / ROW_H,
            };
            if lines != 0.0 {
                let top = (c.top as f32 - lines).round().clamp(0.0, last_top as f32) as usize;
                c.top = top;
                c.follow = top >= last_top;
            }
        }
    }

    let primary_owns = primary
        .single()
        .ok()
        .is_some_and(|p| p.focused && p.cursor_position().is_some());
    let cmd = keys.any_pressed([
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
    ]);
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    for (win, mut c, window) in &mut consoles {
        let visible = (((window.height() - BAR_H) / ROW_H) as usize).clamp(1, MAX_ROWS);
        let last_top = c.rows.len().saturating_sub(visible);
        if let Some(cursor) = window.cursor_position()
            && (window.focused || !primary_owns)
        {
            // the pointer is over this console: the planet camera keeps still
            motion.delta = Vec2::ZERO;
            let row = c.top + ((cursor.y - BAR_H).max(0.0) / ROW_H) as usize;
            let row = row.min(c.rows.len().saturating_sub(1));
            if buttons.just_pressed(MouseButton::Left) {
                let pressed = bar.iter().find(|(_, n, t, cam)| {
                    cam.get().and_then(|e| targets.get(e).ok()).is_some_and(
                        |t| matches!(t, RenderTarget::Window(WindowRef::Entity(w)) if *w == win),
                    ) && rect(n, t).contains(cursor)
                });
                match pressed.map(|(b, ..)| *b) {
                    Some(Button::Selection) => {
                        if let Some((a, b)) = c.selection {
                            let text = c.copy_rows(a.min(b), a.max(b));
                            c.copy(text, "selection");
                        }
                    }
                    Some(Button::Window) => {
                        let at = c.selection.map_or(c.top, |(a, b)| a.min(b));
                        if let Some((a, b)) = c.window_rows(at) {
                            let text = c.copy_rows(a, b);
                            c.copy(text, "decision window");
                        }
                    }
                    Some(Button::All) => {
                        let n = c.rows.len();
                        let text = c.copy_rows(0, n.saturating_sub(1));
                        c.copy(text, "whole log");
                    }
                    Some(Button::End) => c.follow = true,
                    None if cursor.y > BAR_H => {
                        c.selection = match (shift, c.selection) {
                            (true, Some((a, _))) => Some((a, row)),
                            _ => Some((row, row)),
                        };
                        c.dragging = true;
                    }
                    None => {}
                }
            }
            if c.dragging && buttons.pressed(MouseButton::Left) {
                // dragging past the edges scrolls
                if cursor.y < BAR_H + ROW_H && c.top > 0 {
                    c.top -= 1;
                    c.follow = false;
                } else if cursor.y > window.height() - ROW_H && c.top < last_top {
                    c.top += 1;
                }
                if let Some((a, _)) = c.selection {
                    c.selection = Some((a, row));
                }
            }
        }
        if buttons.just_released(MouseButton::Left) {
            c.dragging = false;
        }
        if !window.focused {
            continue;
        }
        if cmd
            && keys.just_pressed(KeyCode::KeyC)
            && let Some((a, b)) = c.selection
        {
            let text = c.copy_rows(a.min(b), a.max(b));
            c.copy(text, "selection");
        }
        if cmd && keys.just_pressed(KeyCode::KeyA) && !c.rows.is_empty() {
            c.selection = Some((0, c.rows.len() - 1));
        }
        if keys.just_pressed(KeyCode::End) {
            c.follow = true;
        }
        if keys.just_pressed(KeyCode::Home) {
            (c.top, c.follow) = (0, false);
        }
        if keys.just_pressed(KeyCode::PageUp) {
            c.top = c.top.saturating_sub(visible);
            c.follow = false;
        }
        if keys.just_pressed(KeyCode::PageDown) {
            c.top = (c.top + visible).min(last_top);
            c.follow = c.top >= last_top;
        }
    }
}

fn show(
    mut consoles: Query<(&mut Console, &Window)>,
    mut rows: Query<(
        &RowSlot,
        &mut Node,
        &mut Text,
        &mut TextColor,
        &mut BackgroundColor,
    )>,
    mut notes: Query<(&BarNote, &mut Text), Without<RowSlot>>,
) {
    for (mut c, window) in &mut consoles {
        let visible = (((window.height() - BAR_H) / ROW_H) as usize).clamp(1, MAX_ROWS);
        if c.follow {
            c.top = c.rows.len().saturating_sub(visible);
        }
        c.top = c.top.min(c.rows.len().saturating_sub(1));
    }
    for (slot, mut node, mut text, mut color, mut bg) in &mut rows {
        let Ok((c, window)) = consoles.get(slot.window) else {
            continue;
        };
        let visible = (((window.height() - BAR_H) / ROW_H) as usize).clamp(1, MAX_ROWS);
        let i = c.top + slot.i;
        let row = (slot.i < visible).then(|| c.rows.get(i)).flatten();
        let display = if row.is_some() {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
        let Some(r) = row else { continue };
        let s = c.row_text(r);
        if text.0 != s {
            text.0 = s.to_string();
        }
        let line = &c.lines[r.line];
        let ink = line.ink.color(line.bold);
        if color.0 != ink {
            color.0 = ink;
        }
        let selected = c
            .selection
            .is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&i));
        let shade = if selected {
            Color::srgba(0.3, 0.5, 0.9, 0.45)
        } else {
            Color::NONE
        };
        if bg.0 != shade {
            bg.0 = shade;
        }
    }
    for (BarNote(w), mut t) in &mut notes {
        let Ok((c, _)) = consoles.get(*w) else {
            continue;
        };
        let s = if c.note_age < 3.0 {
            c.note.clone()
        } else if !c.follow {
            "scrolled back: End follows".into()
        } else {
            String::new()
        };
        if t.0 != s {
            t.0 = s;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn console(cols: usize) -> Console {
        Console {
            path: PathBuf::new(),
            read: 0,
            pending: Vec::new(),
            lines: vec![Line {
                text: String::new(),
                ink: Ink::Plain,
                bold: false,
            }],
            ink: Ink::Plain,
            bold: false,
            rows: Vec::new(),
            cols,
            top: 0,
            follow: true,
            selection: None,
            dragging: false,
            note: String::new(),
            note_age: 0.0,
            since_read: 0.0,
        }
    }

    /// Colour codes are dropped, wrapped rows copy back as their lines, and a
    /// decision window is found by its heading.
    #[test]
    fn copies_what_the_log_says() {
        let log = "\n\x1b[1m━━ window 1 · 0:00 ━━\x1b[0m\nTICK 0\n\x1b[33m\x1b[1mthinking\x1b[0m\x1b[33m\nfirst build an extractor on the nearest metal spot, then energy\n\x1b[0m\x1b[36m0.9s · 2 commands, 0 rejected\x1b[0m\n\n\x1b[1m━━ window 2 · 0:10 ━━\x1b[0m\nTICK 200\n";
        let mut c = console(20);
        c.append(log);
        c.rewrap_from(0);
        let plain = "\n━━ window 1 · 0:00 ━━\nTICK 0\nthinking\nfirst build an extractor on the nearest metal spot, then energy\n0.9s · 2 commands, 0 rejected\n\n━━ window 2 · 0:10 ━━\nTICK 200\n";
        assert_eq!(c.copy_rows(0, c.rows.len() - 1), plain);
        let long = c
            .lines
            .iter()
            .position(|l| l.text.starts_with("first"))
            .unwrap();
        assert!(c.rows.iter().filter(|r| r.line == long).count() > 1);
        assert!(c.lines[long].ink == Ink::Thinking);
        assert!(c.lines.iter().any(|l| l.ink == Ink::Cost));
        let at = c.rows.iter().position(|r| r.line == long).unwrap();
        let (a, b) = c.window_rows(at).unwrap();
        assert_eq!(
            c.copy_rows(a, b),
            "━━ window 1 · 0:00 ━━\nTICK 0\nthinking\nfirst build an extractor on the nearest metal spot, then energy\n0.9s · 2 commands, 0 rejected\n"
        );
        // text that arrives in pieces (a streamed reply) joins the open line
        let mut d = console(80);
        for piece in ["TICK", " 0\nrep", "ly"] {
            let from = d.lines.len() - 1;
            d.append(piece);
            d.rewrap_from(from);
        }
        assert_eq!(d.copy_rows(0, d.rows.len() - 1), "TICK 0\nreply");
    }
}
