//! T keeps the camera on the selected unit (on from the start with
//! `--select`, so screenshots can frame one unit).

use crate::inspect::Selected;
use crate::{CameraRig, Playback, Tracking};
use bevy::prelude::*;

#[derive(Resource)]
pub struct Follow(pub bool);

fn follow(
    keys: Res<ButtonInput<KeyCode>>,
    mut on: ResMut<Follow>,
    selected: Res<Selected>,
    pb: Res<Playback>,
    tracking: Res<Tracking>,
    rig: Option<ResMut<CameraRig>>,
) {
    if keys.just_pressed(KeyCode::KeyT) {
        on.0 = !on.0;
    }
    let (true, Some(id), Some(mut rig)) = (on.0, selected.0, rig) else {
        return;
    };
    if let Some(t) = tracking.0.get(&id) {
        rig.focus = crate::place(t, pb.acc.clamp(0.0, 1.0));
    }
}

pub struct FollowPlugin;

impl Plugin for FollowPlugin {
    fn build(&self, app: &mut App) {
        let start = std::env::args().any(|a| a == "--select");
        app.insert_resource(Follow(start)).add_systems(
            Update,
            follow
                .after(crate::sync_entities)
                .before(crate::camera_control),
        );
    }
}
