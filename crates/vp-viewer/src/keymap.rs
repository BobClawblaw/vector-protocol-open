//! The source game's default controls, which play mode follows: its key
//! bindings (`webui/main/shared/js/api/settings.js` in the shipped assets) and
//! its build bar, where each unit sits on a tab at a row and column
//! (`HotkeyModel.SpecIdToGridMap` in `webui/main/shared/js/build.js`, read at
//! startup). A fabber's selection opens structure tabs, a factory's unit tabs;
//! inside a tab the item keys pick by row and column.

use bevy::prelude::{KeyCode, Resource};
use std::collections::HashMap;

/// A build bar tab, in the bar's order (`BuildSet.tabsTemplate`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Tab {
    Factory,
    Combat,
    Utility,
    Vehicle,
    Bot,
    Air,
    Sea,
    Orbital,
    OrbitalStructure,
    Ammo,
}

impl Tab {
    pub const ALL: [Tab; 10] = [
        Tab::Factory,
        Tab::Combat,
        Tab::Utility,
        Tab::Vehicle,
        Tab::Bot,
        Tab::Air,
        Tab::Sea,
        Tab::Orbital,
        Tab::OrbitalStructure,
        Tab::Ammo,
    ];

    fn parse(s: &str) -> Option<Tab> {
        Tab::ALL.into_iter().find(|t| t.name() == s)
    }

    pub fn name(self) -> &'static str {
        match self {
            Tab::Factory => "factory",
            Tab::Combat => "combat",
            Tab::Utility => "utility",
            Tab::Vehicle => "vehicle",
            Tab::Bot => "bot",
            Tab::Air => "air",
            Tab::Sea => "sea",
            Tab::Orbital => "orbital",
            Tab::OrbitalStructure => "orbital_structure",
            Tab::Ammo => "ammo",
        }
    }

    /// The key that opens it (`start_build_*`): structure tabs in the
    /// 'build structure' set, unit tabs in the 'build unit' set.
    pub fn key(self) -> KeyCode {
        match self {
            Tab::Ammo | Tab::Vehicle => KeyCode::KeyZ,
            Tab::Factory | Tab::Bot => KeyCode::KeyX,
            Tab::Combat | Tab::Air => KeyCode::KeyC,
            Tab::Utility | Tab::Sea => KeyCode::KeyV,
            Tab::OrbitalStructure | Tab::Orbital => KeyCode::KeyB,
        }
    }

    /// Structure tabs (a fabber's) rather than unit tabs (a factory's).
    pub fn structures(self) -> bool {
        matches!(
            self,
            Tab::Factory | Tab::Combat | Tab::Utility | Tab::OrbitalStructure | Tab::Ammo
        )
    }
}

/// The item keys by row and column (`build_item_*`). The source binds Y twice
/// in the second row (columns 6 and 7); column 6 keeps it.
pub const ITEM_KEYS: [[Option<KeyCode>; 8]; 3] = {
    use KeyCode::*;
    [
        [
            Some(Digit1),
            Some(Digit2),
            Some(Digit3),
            Some(Digit4),
            Some(Digit5),
            Some(Digit6),
            Some(Digit7),
            Some(Digit8),
        ],
        [
            Some(KeyQ),
            Some(KeyW),
            Some(KeyE),
            Some(KeyR),
            Some(KeyT),
            Some(KeyY),
            None,
            Some(KeyU),
        ],
        [
            Some(KeyA),
            Some(KeyS),
            Some(KeyD),
            Some(KeyF),
            Some(KeyG),
            Some(KeyH),
            Some(KeyJ),
            Some(KeyK),
        ],
    ]
};

/// The key for a build bar cell, if it has one.
pub fn item_key(row: usize, col: usize) -> Option<KeyCode> {
    ITEM_KEYS
        .get(row)
        .and_then(|r| r.get(col))
        .copied()
        .flatten()
}

/// A key as the panel prints it.
pub fn label(k: KeyCode) -> String {
    let s = format!("{k:?}");
    s.strip_prefix("Key")
        .or_else(|| s.strip_prefix("Digit"))
        .unwrap_or(&s)
        .to_string()
}

/// Where each unit sits on the build bar, by roster id: (tab, row, column).
#[derive(Resource, Default)]
pub struct Grid(pub HashMap<String, (Tab, usize, usize)>);

impl Grid {
    /// The grid from the staged source assets, or an empty one (every item
    /// then sits past the keyed rows) when they are not there.
    pub fn load() -> Grid {
        Grid::load_from(&std::env::var("VP_ASSETS_ROOT").unwrap_or_else(|_| "assets".into()))
    }

    /// The grid under an assets root (`generated/keymap.json`).
    pub fn load_from(root: &str) -> Grid {
        let path = format!("{root}/generated/keymap.json");
        std::fs::read_to_string(path)
            .map(|t| Grid::parse_json(&t))
            .unwrap_or_default()
    }

    pub fn parse_json(text: &str) -> Grid {
        let mut out = HashMap::new();
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(text)
            && let Some(obj) = v.as_object()
        {
            for (id, arr) in obj {
                let Some(a) = arr.as_array() else { continue };
                let tab = a.first().and_then(|x| x.as_str()).and_then(Tab::parse);
                let row = a.get(1).and_then(|x| x.as_u64()).map(|n| n as usize);
                let col = a.get(2).and_then(|x| x.as_u64()).map(|n| n as usize);
                if let (Some(tab), Some(row), Some(col)) = (tab, row, col) {
                    out.insert(id.clone(), (tab, row, col));
                }
            }
        }
        Grid(out)
    }

    /// Legacy line parser kept for unit tests.
    pub fn parse(text: &str) -> Grid {
        if text.trim_start().starts_with('{') {
            return Grid::parse_json(text);
        }
        let mut out = HashMap::new();
        for line in text.lines() {
            let Some(rest) = line.trim().strip_prefix("\"/units/") else {
                continue;
            };
            let Some((spec, rest)) = rest.split_once('"') else {
                continue;
            };
            let Some((id, _)) = spec.rsplit_once('/') else {
                continue;
            };
            let tab = rest
                .split_once("[\"")
                .and_then(|(_, r)| r.split_once('"'))
                .and_then(|(t, _)| Tab::parse(t));
            let num = |key: &str| -> Option<usize> {
                let after = rest.split_once(key)?.1.trim_start();
                let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
                digits.parse().ok()
            };
            if let (Some(tab), Some(row), Some(col)) = (tab, num("row:"), num("column:")) {
                out.insert(id.to_string(), (tab, row, col));
            }
        }
        Grid(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_build_bar() {
        let g = Grid::parse_json(
            r#"{
                "land/bot_factory": ["factory", 2, 3],
                "land/metal_extractor": ["utility", 1, 4],
                "air/fighter": ["air", 0, 1]
            }"#,
        );
        assert_eq!(g.0["land/bot_factory"], (Tab::Factory, 2, 3));
        assert_eq!(g.0["land/metal_extractor"], (Tab::Utility, 1, 4));
        assert_eq!(g.0["air/fighter"], (Tab::Air, 0, 1));
        assert_eq!(item_key(2, 3), Some(KeyCode::KeyF));
        assert_eq!(item_key(1, 4), Some(KeyCode::KeyT));
        assert_eq!(label(KeyCode::KeyT), "T");
        assert_eq!(label(KeyCode::Digit2), "2");
    }

    #[test]
    fn the_shipped_grid_covers_the_basics() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/generated/keymap.json"
        );
        let text = std::fs::read_to_string(path).expect("generated keymap.json");
        let g = Grid::parse_json(&text);
        for id in [
            "land/metal_extractor",
            "land/energy_plant",
            "land/bot_factory",
            "land/vehicle_factory",
            "air/air_factory",
            "sea/naval_factory",
        ] {
            assert!(g.0.contains_key(id), "{id} has no build bar cell");
        }
    }
}
