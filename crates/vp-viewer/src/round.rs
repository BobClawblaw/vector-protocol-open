//! A round started from the `vp-play` menu: the viewer owns the arena it was
//! launched with (`--arena-pid PID`) and stops it when the window closes, so
//! no match keeps a model busy unwatched; with `--menu`, M goes back to the
//! menu once the match is over.

use crate::Playback;
use bevy::prelude::*;

pub struct Options {
    pub arena: Option<u32>,
    pub menu: bool,
}

impl Options {
    pub fn parse(args: &[String]) -> Options {
        Options {
            arena: args
                .iter()
                .position(|a| a == "--arena-pid")
                .and_then(|i| args.get(i + 1))
                .and_then(|v| v.parse().ok()),
            menu: args.iter().any(|a| a == "--menu"),
        }
    }
}

/// Stops the arena when dropped (when the viewer's app returns).
pub struct ArenaGuard(pub Option<u32>);

impl Drop for ArenaGuard {
    fn drop(&mut self) {
        stop(self.0);
    }
}

/// Stop the round's arena, if it is still running.
fn stop(pid: Option<u32>) {
    if let Some(pid) = pid {
        #[cfg(unix)]
        let _ = std::process::Command::new("kill")
            .arg(pid.to_string())
            .status();
        #[cfg(windows)]
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"])
            .status();
    }
}

#[derive(Resource)]
struct Round {
    arena: Option<u32>,
}

#[derive(Component)]
struct MenuHint;

pub struct RoundPlugin {
    pub arena: Option<u32>,
}

impl Plugin for RoundPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Round { arena: self.arena })
            .add_systems(Startup, |mut commands: Commands| {
                commands.spawn((
                    MenuHint,
                    Node {
                        position_type: PositionType::Absolute,
                        top: percent(46),
                        width: percent(100),
                        justify_content: JustifyContent::Center,
                        display: Display::None,
                        ..default()
                    },
                    children![crate::text(
                        "M: back to the menu",
                        20.0,
                        Color::srgb(0.85, 0.92, 1.0)
                    )],
                ));
            })
            .add_systems(Update, back_to_menu);
    }
}

fn back_to_menu(
    pb: Res<Playback>,
    round: Res<Round>,
    keys: Res<ButtonInput<KeyCode>>,
    mut hint: Query<&mut Node, With<MenuHint>>,
) {
    let over = pb.replayer.done();
    if let Ok(mut n) = hint.single_mut() {
        n.display = if over { Display::Flex } else { Display::None };
    }
    if !(over && keys.just_pressed(KeyCode::KeyM)) {
        return;
    }
    stop(round.arena);
    let menu = std::env::current_exe().ok().and_then(|p| {
        p.parent()
            .map(|d| d.join(format!("vp-play{}", std::env::consts::EXE_SUFFIX)))
    });
    if let Some(menu) = menu {
        exec(std::process::Command::new(menu));
    }
}

/// Replace this process with `cmd` (the window closes and the menu's opens).
#[cfg(unix)]
pub fn exec(mut cmd: std::process::Command) {
    use std::os::unix::process::CommandExt;
    let e = cmd.exec();
    error!("cannot start {:?}: {e}", cmd.get_program());
}

#[cfg(not(unix))]
pub fn exec(mut cmd: std::process::Command) {
    if cmd.spawn().is_ok() {
        std::process::exit(0);
    }
}
