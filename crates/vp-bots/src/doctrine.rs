//! The source game's AI doctrine (`assets/generated/doctrine.json`) and the
//! unit roster, loaded once for the `game-ai` player.
//!
//! The doctrine is data: build orders for fabbers and factories, each with a
//! priority, the builders that may take it, a limit on how many run at once
//! and its conditions (an OR of AND-lists of named tests); platoon builds
//! with their own conditions; and platoon templates, the slots a platoon
//! fills from the unit pool. `game_ai` evaluates the tests.

use std::collections::BTreeMap;
use std::sync::OnceLock;
use vp_sim::roster::{BuildExpr, Roster, UnitDef};

/// One named test of a build condition, with its arguments.
pub struct Test {
    pub kind: String,
    /// The result the condition wants (`boolean`, default true).
    pub expect: bool,
    /// `compare0` (`<`, `<=`, `>`, `>=`, `==`) for numeric tests.
    pub compare: Option<String>,
    pub value0: f64,
    pub value1: f64,
    pub string0: String,
    pub string1: String,
    pub types0: Option<BuildExpr>,
    pub types1: Option<BuildExpr>,
}

/// Alternatives, each a list of tests that must all pass.
pub type Conditions = Vec<Vec<Test>>;

/// Who an alias names: one unit, or every unit whose types match.
pub enum Alias {
    Def(String),
    Types(BuildExpr),
}

pub struct Build {
    pub name: String,
    pub builders: Vec<String>,
    /// The def it builds.
    pub def: String,
    pub priority: f64,
    /// How many may be under way at once; -1 for any number.
    pub instances: i64,
    pub conditions: Conditions,
    /// `FromMainBaseCenter` places near home, `FromBuilder` near the builder,
    /// `FromMainBasePerimeter` on the edge of the base.
    pub placement: String,
}

pub struct PlatoonBuild {
    pub name: String,
    pub task: String,
    pub priority: f64,
    pub instances: i64,
    pub template: String,
    pub conditions: Conditions,
}

pub struct Slot {
    pub types: BuildExpr,
    pub min: usize,
    pub max: Option<usize>,
}

pub struct Doctrine {
    pub roster: Roster,
    pub aliases: BTreeMap<String, Alias>,
    pub fabber_builds: Vec<Build>,
    pub factory_builds: Vec<Build>,
    pub platoon_builds: Vec<PlatoonBuild>,
    pub templates: BTreeMap<String, Vec<Slot>>,
}

impl Doctrine {
    /// The doctrine and roster from `VP_DOCTRINE` and `VP_ROSTER`, else from
    /// `assets/generated/` (relative to the working directory, then to this
    /// workspace). None when either cannot be read.
    pub fn get() -> Option<&'static Doctrine> {
        static D: OnceLock<Result<Doctrine, String>> = OnceLock::new();
        let d = D.get_or_init(|| {
            let doctrine = read("VP_DOCTRINE", "doctrine.json")?;
            let roster = read("VP_ROSTER", "roster.json")?;
            Doctrine::parse(&doctrine, &roster)
        });
        match d {
            Ok(d) => Some(d),
            Err(e) => {
                eprintln!("game-ai unavailable: {e}");
                None
            }
        }
    }

    pub fn parse(doctrine: &str, roster: &str) -> Result<Doctrine, String> {
        let roster = Roster::from_json(roster)?;
        let v: serde_json::Value = serde_json::from_str(doctrine).map_err(|e| e.to_string())?;
        let mut aliases = BTreeMap::new();
        for (name, a) in v["aliases"].as_object().into_iter().flatten() {
            if let Some(spec) = a["spec_id"].as_str() {
                aliases.insert(name.clone(), Alias::Def(spec_def(spec)));
            } else if let Some(t) = a["unit_types"].as_str() {
                aliases.insert(name.clone(), Alias::Types(BuildExpr::parse(t)));
            }
        }
        let builds = |key: &str| -> Vec<Build> {
            v[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|b| {
                    let spec = b["resolved"]["spec"].as_str()?;
                    Some(Build {
                        name: b["name"].as_str().unwrap_or("").to_string(),
                        builders: strings(&b["builders"]),
                        def: spec_def(spec),
                        priority: b["priority"].as_f64().unwrap_or(0.0),
                        instances: b["instance_count"].as_i64().unwrap_or(-1),
                        conditions: conditions(&b["build_conditions"]),
                        placement: b["placement_rules"]["placement_type"]
                            .as_str()
                            .or(b["base_sort"].as_str())
                            .unwrap_or("FromMainBaseCenter")
                            .to_string(),
                    })
                })
                .collect()
        };
        let fabber_builds = builds("fabber_builds");
        let factory_builds = builds("factory_builds");
        let platoon_builds = v["platoon_builds"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| PlatoonBuild {
                name: p["name"].as_str().unwrap_or("").to_string(),
                task: p["task_type"].as_str().unwrap_or("").to_string(),
                priority: p["priority"].as_f64().unwrap_or(0.0),
                instances: p["instance_count"].as_i64().unwrap_or(-1),
                template: p["to_build"].as_str().unwrap_or("").to_string(),
                conditions: conditions(&p["build_conditions"]),
            })
            .collect();
        let mut templates = BTreeMap::new();
        for (name, t) in v["platoon_templates"].as_object().into_iter().flatten() {
            let slots = t["slots"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| Slot {
                    types: BuildExpr::parse(s["unit_types"].as_str().unwrap_or("")),
                    min: s["min_count"].as_u64().unwrap_or(0) as usize,
                    max: s["max_count"].as_u64().map(|m| m as usize),
                })
                .collect();
            templates.insert(name.clone(), slots);
        }
        Ok(Doctrine {
            roster,
            aliases,
            fabber_builds,
            factory_builds,
            platoon_builds,
            templates,
        })
    }

    pub fn def(&self, id: &str) -> Option<&UnitDef> {
        self.roster.get(id)
    }

    /// Whether the unit `def` is one of `alias`.
    pub fn is(&self, alias: &str, def: &str) -> bool {
        match self.aliases.get(alias) {
            Some(Alias::Def(d)) => d == def,
            Some(Alias::Types(e)) => self.def(def).is_some_and(|u| e.matches(&u.types)),
            None => false,
        }
    }

    /// The def a single-unit alias names.
    pub fn alias_def(&self, alias: &str) -> Option<&str> {
        match self.aliases.get(alias)? {
            Alias::Def(d) => Some(d),
            Alias::Types(_) => None,
        }
    }
}

/// `/units/land/bot_factory/bot_factory.json` -> `land/bot_factory`.
fn spec_def(spec: &str) -> String {
    let s = spec.trim_start_matches('/').trim_start_matches("units/");
    let mut parts = s.split('/');
    match (parts.next(), parts.next()) {
        (Some(a), Some(b)) => format!("{a}/{b}"),
        _ => s.to_string(),
    }
}

fn strings(v: &serde_json::Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_string))
        .collect()
}

fn conditions(v: &serde_json::Value) -> Conditions {
    let text = |t: &serde_json::Value, k: &str| t[k].as_str().unwrap_or("").to_string();
    let types = |t: &serde_json::Value, k: &str| t[k].as_str().map(BuildExpr::parse);
    v.as_array()
        .into_iter()
        .flatten()
        .map(|alt| {
            alt.as_array()
                .into_iter()
                .flatten()
                .map(|t| Test {
                    kind: text(t, "test_type"),
                    expect: t["boolean"].as_bool().unwrap_or(true),
                    compare: t["compare0"].as_str().map(str::to_string),
                    value0: t["value0"].as_f64().unwrap_or(0.0),
                    value1: t["value1"].as_f64().unwrap_or(0.0),
                    string0: text(t, "string0"),
                    string1: text(t, "string1"),
                    types0: types(t, "unit_type_string0"),
                    types1: types(t, "unit_type_string1"),
                })
                .collect()
        })
        .collect()
}

fn read(var: &str, file: &str) -> Result<String, String> {
    let mut paths = match std::env::var(var) {
        Ok(p) => vec![p],
        Err(_) => vec![
            format!("assets/generated/{file}"),
            format!(
                "{}/../../assets/generated/{file}",
                env!("CARGO_MANIFEST_DIR")
            ),
        ],
    };
    if std::env::var(var).is_err()
        && let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        paths.insert(
            1,
            dir.join(format!("assets/generated/{file}"))
                .to_string_lossy()
                .to_string(),
        );
        if let Some(parent) = dir.parent() {
            paths.insert(
                2,
                parent
                    .join(format!("Resources/assets/generated/{file}"))
                    .to_string_lossy()
                    .to_string(),
            );
        }
    }
    for p in &paths {
        if let Ok(s) = std::fs::read_to_string(p) {
            return Ok(s);
        }
    }
    Err(format!("cannot read {}", paths.join(" or ")))
}
