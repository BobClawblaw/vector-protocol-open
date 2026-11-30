//! Deterministic simulation core for Vector Protocol.
//!
//! No floats in gameplay code, no wall clock, no hash-map iteration order: the
//! same seed and command log always produce the same match on every platform.

pub mod bot;
pub mod fixed;
pub mod map;
pub mod nav;
pub mod rng;
pub mod roster;
pub mod sim;
pub mod vec3;

/// Version of the simulation and scripted-bot rules. Replays record it and
/// refuse to play under any other version, since replaying re-runs the sim
/// (and any scripted seat). Bump it with every change to how matches play
/// out; `tests/rules_version.rs` pins a match's checksum to it and fails
/// until you do.
pub const RULES_VERSION: u32 = 12;

pub use fixed::Fixed;
pub use roster::Roster;
pub use sim::{
    DOMINATION_TICKS, DOMINATION_UPLINKS, GRACE_TICKS, MAX_TICKS, MatchConfig, Outcome, PlayerId,
    Shot, Stance, TICKS_PER_SECOND, UNIT_CAP, UPLINK_ENERGY_RATE, UPLINK_METAL_RATE,
    UPLINK_RADIUS, UPLINK_SIGHT, UplinkState, WinReason, World,
};
pub use vec3::V3;
