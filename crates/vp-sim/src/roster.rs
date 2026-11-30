//! Unit roster loaded from the the shipped game asset extraction.
//!
//! Stats are converted to fixed-point at load time so gameplay never touches floats.

use crate::fixed::Fixed;
use crate::map::Medium;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArmorClass {
    Light,
    Heavy,
    Structure,
    Air,
}

impl ArmorClass {
    pub fn parse(s: &str) -> ArmorClass {
        match s {
            "air" => ArmorClass::Air,
            "structure" => ArmorClass::Structure,
            "heavy" => ArmorClass::Heavy,
            _ => ArmorClass::Light,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamageClass {
    Kinetic,
    Energy,
    Explosive,
}

impl DamageClass {
    pub fn parse(s: &str) -> DamageClass {
        match s {
            "energy" => DamageClass::Energy,
            "explosive" => DamageClass::Explosive,
            _ => DamageClass::Kinetic,
        }
    }
}

/// Damage multiplier against an armour class. This is the counter table the
/// design doc calls for: no single unit type answers everything.
pub fn damage_multiplier(dmg: DamageClass, armor: ArmorClass) -> Fixed {
    let (num, den) = match (dmg, armor) {
        (DamageClass::Kinetic, ArmorClass::Light) => (5, 4),
        (DamageClass::Kinetic, ArmorClass::Heavy) => (3, 4),
        (DamageClass::Kinetic, ArmorClass::Structure) => (1, 2),
        (DamageClass::Kinetic, ArmorClass::Air) => (1, 2),
        (DamageClass::Energy, ArmorClass::Light) => (9, 10),
        (DamageClass::Energy, ArmorClass::Heavy) => (1, 1),
        (DamageClass::Energy, ArmorClass::Structure) => (4, 5),
        (DamageClass::Energy, ArmorClass::Air) => (7, 10),
        (DamageClass::Explosive, ArmorClass::Light) => (6, 5),
        (DamageClass::Explosive, ArmorClass::Heavy) => (1, 1),
        (DamageClass::Explosive, ArmorClass::Structure) => (5, 4),
        (DamageClass::Explosive, ArmorClass::Air) => (1, 4),
    };
    Fixed::from_ratio(num, den)
}

/// One ammo type a weapon can fire, with the game's own armour counter table.
#[derive(Clone, Debug)]
pub struct Ammo {
    pub damage: Fixed,
    pub splash_damage: Fixed,
    pub splash_radius: Fixed,
    /// `armor_damage_map` from the ammo spec, keyed by armour type
    /// (`AT_Structure`, `AT_Commander`, ...). Absent entries mean 1.0.
    pub armor_map: Vec<(String, Fixed)>,
}

#[derive(Clone, Debug)]
pub struct Weapon {
    pub range: Fixed,
    pub min_range: Fixed,
    pub shots_per_second: Fixed,
    pub ammo: Vec<Ammo>,
    /// The layers this weapon can hit (`layer::*` bits), from the tool's
    /// `target_layers`.
    pub layers: u8,
    /// Ordered target priority expressions from the weapon tool spec (first match wins).
    pub target_priorities: Vec<BuildExpr>,
    /// True for artillery, mortars, grenadiers, and missile weapons that fire over mountains.
    pub indirect: bool,
}

/// The layers a unit can occupy and a weapon can target, as bits.
pub mod layer {
    pub const LAND: u8 = 1;
    pub const SURFACE: u8 = 2;
    pub const UNDERWATER: u8 = 4;
    pub const SEAFLOOR: u8 = 8;
    pub const AIR: u8 = 16;
    pub const ORBITAL: u8 = 32;

    /// The bits for one of the specs' `WL_*` layer names.
    pub fn parse(name: &str) -> u8 {
        match name {
            "WL_LandHorizontal" => LAND,
            "WL_WaterSurface" | "WL_DeepWater" => SURFACE,
            "WL_Underwater" => UNDERWATER,
            "WL_Seafloor" => SEAFLOOR,
            "WL_Air" => AIR,
            "WL_Orbital" | "Orbital" => ORBITAL,
            "WL_AnySurface" | "WL_AnyHorizontalGroundOrWaterSurface" => LAND | SURFACE,
            _ => 0,
        }
    }
}

/// Where a structure may be placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Site {
    Land,
    /// On land or afloat (most economy and defence structures).
    LandOrWater,
    /// Afloat only (naval factories, torpedo launchers).
    Water,
}

impl Weapon {
    pub fn targets_air(&self) -> bool {
        self.layers & layer::AIR != 0
    }

    /// Per-shot damage against a target with this armour type, applying the
    /// game's `armor_damage_map` (default multiplier 1.0 when not listed).
    pub fn damage_vs(&self, armor_type: &str) -> Fixed {
        let mut best = Fixed::ZERO;
        for a in &self.ammo {
            let mult = a
                .armor_map
                .iter()
                .find(|(k, _)| k == armor_type)
                .map(|(_, v)| *v)
                .unwrap_or(Fixed::ONE);
            let d = a.damage * mult;
            if d > best {
                best = d;
            }
        }
        best
    }

    /// Splash damage and radius against this armour type.
    pub fn splash_vs(&self, armor_type: &str) -> (Fixed, Fixed) {
        let mut best = Fixed::ZERO;
        let mut radius = Fixed::ZERO;
        for a in &self.ammo {
            let mult = a
                .armor_map
                .iter()
                .find(|(k, _)| k == armor_type)
                .map(|(_, v)| *v)
                .unwrap_or(Fixed::ONE);
            let d = a.splash_damage * mult;
            if d > best {
                best = d;
                radius = a.splash_radius;
            }
        }
        (best, radius)
    }
}

#[derive(Clone, Debug)]
pub struct UnitDef {
    pub id: String,
    pub name: String,
    pub health: Fixed,
    pub cost: Fixed,
    pub armor: ArmorClass,
    /// The game's armour type string (AT_Bot, AT_Vehicle, AT_Air, ...).
    pub armor_type: String,
    pub is_fabber: bool,
    pub is_air_defense: bool,
    pub is_offense: bool,
    pub is_recon: bool,
    pub tier: u8,
    pub speed: Fixed,
    pub radius: Fixed,
    /// How far from its centre the unit blocks others. Mobile units use their
    /// `radius`; structures (whose spec radius is a placeholder 1.0) use their
    /// model's ground footprint, between its inscribed and corner circles.
    pub footprint: Fixed,
    /// Half the larger side of the spec's `placement_size`: how much ground a
    /// structure reserves when placed (the footprint when the spec has none).
    pub placement: Fixed,
    /// What the unit may stand in, from the spec's navigation type (aircraft
    /// and orbital units: anywhere).
    pub medium: Medium,
    /// Moves below the water surface (the spec's `underwater` navigation).
    pub underwater: bool,
    /// For structures, where the spec's `spawn_layers` lets them be placed.
    pub site: Site,
    pub sight: Fixed,
    pub weapons: Vec<Weapon>,
    pub build_power: Fixed,
    pub build_energy: Fixed,
    /// How far the build arm reaches beyond the builder's and the target's
    /// bodies (the arm tool's `max_range`).
    pub build_range: Fixed,
    pub metal_rate: Fixed,
    pub energy_rate: Fixed,
    pub energy_use: Fixed,
    pub is_structure: bool,
    pub is_factory: bool,
    pub is_commander: bool,
    pub is_air: bool,
    pub is_naval: bool,
    pub is_orbital: bool,
    /// Suicide / proximity detonation unit (`bot_bomb`, `land_mine`, `sea_mine`).
    pub is_suicide: bool,
    pub is_mine: bool,
    /// Combat fabber (`Suture`, `Aegis Medic`) that auto-repairs & reclaims in the field.
    pub is_combat_fabber: bool,
    /// Extra metal/energy storage capacity granted while completed.
    pub metal_storage: Fixed,
    pub energy_storage: Fixed,
    /// Energy drained per shot for heavy energy/artillery/orbital weapons.
    pub energy_per_shot: Fixed,
    /// Radar detection radius (anonymous blips beyond visual sight).
    pub radar_range: Fixed,
    /// Concealed outside close sight / sonar (submarines, mines).
    pub is_stealth: bool,
    pub is_transport: bool,
    pub is_teleporter: bool,
    pub is_unit_cannon: bool,
    pub is_nuke_launcher: bool,
    pub is_anti_nuke: bool,
    pub is_interplanetary: bool,
    pub is_planet_engine: bool,
    pub is_catalyst: bool,
    pub is_mining_platform: bool,
    pub buildable: BuildExpr,
    pub model: Option<String>,
    pub types: Vec<String>,
}

#[derive(Clone, Debug)]
pub enum BuildExpr {
    Any,
    Never,
    Token(String),
    And(Box<BuildExpr>, Box<BuildExpr>),
    Or(Box<BuildExpr>, Box<BuildExpr>),
    Not(Box<BuildExpr>),
}

impl BuildExpr {
    /// Parse the game's `buildable_types` mini-language: `Bot & Mobile & Basic & FactoryBuild`,
    /// with `|` for OR, `-` for AND NOT, `!` for NOT and parentheses.
    pub fn parse(s: &str) -> BuildExpr {
        let tokens = tokenize(s);
        let mut p = Parser { tokens, pos: 0 };
        if p.tokens.is_empty() {
            return BuildExpr::Any;
        }
        let e = p.parse_or();
        e
    }

    pub fn matches(&self, types: &[String]) -> bool {
        match self {
            BuildExpr::Any => true,
            BuildExpr::Never => false,
            BuildExpr::Token(t) => types
                .iter()
                .any(|u| u.strip_prefix("UNITTYPE_").map(|x| x == t).unwrap_or(false)),
            BuildExpr::And(a, b) => a.matches(types) && b.matches(types),
            BuildExpr::Or(a, b) => a.matches(types) || b.matches(types),
            BuildExpr::Not(a) => !a.matches(types),
        }
    }
}

fn tokenize(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if c == '&' || c == '|' || c == '!' || c == '(' || c == ')' || c == '-' {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            out.push(c.to_string());
        } else if c.is_alphanumeric() || c == '_' {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

struct Parser {
    tokens: Vec<String>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&str> {
        self.tokens.get(self.pos).map(|s| s.as_str())
    }
    fn next(&mut self) -> Option<String> {
        let t = self.tokens.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }
    fn parse_or(&mut self) -> BuildExpr {
        let mut left = self.parse_and();
        while let Some(op) = self.peek() {
            if op == "|" || op == "-" {
                let neg = op == "-";
                self.next();
                let right = self.parse_and();
                left = if neg {
                    BuildExpr::And(Box::new(left), Box::new(BuildExpr::Not(Box::new(right))))
                } else {
                    BuildExpr::Or(Box::new(left), Box::new(right))
                };
            } else {
                break;
            }
        }
        left
    }
    fn parse_and(&mut self) -> BuildExpr {
        let mut left = self.parse_factor();
        while let Some(op) = self.peek() {
            if op == "&" {
                self.next();
                let right = self.parse_factor();
                left = BuildExpr::And(Box::new(left), Box::new(right));
            } else {
                break;
            }
        }
        left
    }
    fn parse_factor(&mut self) -> BuildExpr {
        match self.peek() {
            Some("!") => {
                self.next();
                BuildExpr::Not(Box::new(self.parse_factor()))
            }
            Some("(") => {
                self.next();
                let e = self.parse_or();
                if self.peek() == Some(")") {
                    self.next();
                }
                e
            }
            Some(_) => match self.next() {
                Some(t) => BuildExpr::Token(t),
                None => BuildExpr::Any,
            },
            None => BuildExpr::Any,
        }
    }
}

#[derive(Deserialize)]
struct RawRoster {
    units: Vec<RawUnit>,
}

#[derive(Deserialize)]
struct RawUnit {
    id: String,
    display_name: String,
    health: f64,
    build_metal_cost: f64,
    armor_class: String,
    tier: u8,
    unit_types: Vec<String>,
    move_speed: f64,
    radius: f64,
    #[serde(default)]
    mesh_bounds: Option<Vec<f64>>,
    #[serde(default)]
    placement_size: Option<Vec<f64>>,
    #[serde(default)]
    navigation: Option<String>,
    #[serde(default)]
    spawn_layers: Option<String>,
    sight: f64,
    weapons: Vec<RawWeapon>,
    build_arm: Option<RawBuildArm>,
    production: RawProd,
    consumption: RawProd,
    buildable_types: Option<String>,
    model: Option<String>,
    #[serde(default)]
    is_structure: bool,
    #[serde(default)]
    is_factory: bool,
    #[serde(default)]
    is_commander: bool,
    #[serde(default)]
    is_air: bool,
    #[serde(default)]
    is_naval: bool,
    #[serde(default)]
    is_orbital: bool,
    #[serde(default)]
    armor_type: Option<String>,
    #[serde(default)]
    is_fabber: bool,
    #[serde(default)]
    is_air_defense: bool,
    #[serde(default)]
    is_offense: bool,
    #[serde(default)]
    is_recon: bool,
}

#[derive(Deserialize)]
struct RawAmmo {
    #[serde(default)]
    damage: f64,
    #[serde(default)]
    splash_damage: f64,
    #[serde(default)]
    splash_radius: f64,
    #[serde(default)]
    armor_damage_map: BTreeMap<String, f64>,
}

#[derive(Deserialize)]
struct RawWeapon {
    range: f64,
    #[serde(default)]
    min_range: f64,
    rate_of_fire: f64,
    #[serde(default)]
    damage: f64,
    #[serde(default)]
    splash_radius: f64,
    #[serde(default)]
    damage_class: String,
    targets: Vec<String>,
    #[serde(default)]
    target_priorities: Vec<String>,
    #[serde(default)]
    ammo: Vec<RawAmmo>,
}

#[derive(Deserialize)]
struct RawBuildArm {
    metal_per_second: f64,
    energy_per_second: f64,
    #[serde(default)]
    max_range: f64,
}

#[derive(Deserialize, Default)]
struct RawProd {
    #[serde(default)]
    metal: f64,
    #[serde(default)]
    energy: f64,
}

#[derive(Clone)]
pub struct Roster {
    pub units: Vec<UnitDef>,
    pub by_id: BTreeMap<String, usize>,
}

impl Roster {
    pub fn from_json(json: &str) -> Result<Roster, String> {
        let raw: RawRoster = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut units = Vec::with_capacity(raw.units.len());
        for r in raw.units {
            let weapons = r
                .weapons
                .iter()
                .map(|w| {
                    let mut ammo: Vec<Ammo> = w
                        .ammo
                        .iter()
                        .map(|a| Ammo {
                            damage: Fixed::from_f64(a.damage),
                            splash_damage: Fixed::from_f64(a.splash_damage),
                            splash_radius: Fixed::from_f64(a.splash_radius),
                            armor_map: a
                                .armor_damage_map
                                .iter()
                                .map(|(k, v)| (k.clone(), Fixed::from_f64(*v)))
                                .collect(),
                        })
                        .collect();
                    if ammo.is_empty() {
                        ammo.push(Ammo {
                            damage: Fixed::from_f64(w.damage),
                            splash_damage: Fixed::ZERO,
                            splash_radius: Fixed::from_f64(w.splash_radius),
                            armor_map: Vec::new(),
                        });
                    }
                    let indirect = w.damage_class == "artillery"
                        || (w.damage_class == "missile"
                            && !r.id.contains("torpedo")
                            && !r.id.contains("_sub"));
                    Weapon {
                        range: Fixed::from_f64(w.range),
                        min_range: Fixed::from_f64(w.min_range),
                        shots_per_second: Fixed::from_f64(w.rate_of_fire),
                        ammo,
                        layers: w.targets.iter().fold(0, |m, t| m | layer::parse(t)),
                        target_priorities: w
                            .target_priorities
                            .iter()
                            .map(|expr| BuildExpr::parse(expr))
                            .collect(),
                        indirect,
                    }
                })
                .collect::<Vec<_>>();
            let mut weapons = weapons;
            if r.id == "sea/sea_mine" && weapons.is_empty() {
                weapons.push(Weapon {
                    range: Fixed::from_int(10),
                    min_range: Fixed::ZERO,
                    shots_per_second: Fixed::from_int(5),
                    ammo: vec![Ammo {
                        damage: Fixed::from_int(1200),
                        splash_damage: Fixed::from_int(800),
                        splash_radius: Fixed::from_int(18),
                        armor_map: Vec::new(),
                    }],
                    layers: layer::SURFACE | layer::UNDERWATER,
                    target_priorities: Vec::new(),
                    indirect: false,
                });
            }
            let fp = Fixed::from_f64(footprint(&r));
            let placement = match r.placement_size.as_deref() {
                Some([x, y, ..]) => Fixed::from_f64(x.max(*y) / 2.0).max(fp),
                _ => fp,
            };
            // Rules v13: strictly only flight (air/orbital) and naval units can traverse water;
            // all ground units route around lakes and coastlines.
            let medium = match r.navigation.as_deref() {
                _ if r.is_air || r.is_orbital => Medium::Free,
                Some("deepwater" | "underwater") => Medium::Water,
                _ if r.is_naval => Medium::Water,
                _ => Medium::Land,
            };
            let site = match layer::parse(r.spawn_layers.as_deref().unwrap_or("")) {
                layer::SURFACE => Site::Water,
                l if l == layer::LAND | layer::SURFACE => Site::LandOrWater,
                _ => Site::Land,
            };
            let underwater = r.navigation.as_deref() == Some("underwater");
            let is_mine = r.id == "land/land_mine" || r.id == "sea/sea_mine";
            let is_suicide = is_mine
                || r.id == "land/bot_bomb"
                || r.unit_types.iter().any(|t| t == "UNITTYPE_SelfDestruct");
            let is_combat_fabber =
                r.id == "land/fabrication_bot_combat" || r.id == "land/fabrication_bot_combat_adv";
            let metal_storage = if r.id == "land/metal_storage" {
                Fixed::from_int(2500)
            } else {
                Fixed::ZERO
            };
            let energy_storage = if r.id == "land/energy_storage" {
                Fixed::from_int(45000)
            } else {
                Fixed::ZERO
            };
            let energy_per_shot = match r.id.as_str() {
                "land/artillery_long" => Fixed::from_int(6000),
                "land/artillery_short" => Fixed::from_int(600),
                "land/tactical_missile_launcher" => Fixed::from_int(1500),
                "orbital/orbital_laser" => Fixed::from_int(8000),
                _ => Fixed::ZERO,
            };
            let radar_range = match r.id.as_str() {
                "land/radar" => Fixed::from_int(600),
                "land/radar_adv" => Fixed::from_int(1200),
                "orbital/deep_space_radar" => Fixed::from_int(800),
                "orbital/radar_satellite" => Fixed::from_int(500),
                "orbital/radar_satellite_adv" => Fixed::from_int(1000),
                _ => Fixed::ZERO,
            };
            let is_stealth = underwater || is_mine;
            let is_transport = r.id == "air/transport" || r.id == "orbital/orbital_lander";
            let is_teleporter = r.id == "land/teleporter";
            let is_unit_cannon = r.id == "land/unit_cannon";
            let is_nuke_launcher = r.id == "land/nuke_launcher" || r.id == "sea/nuclear_sub";
            let is_anti_nuke = r.id == "land/anti_nuke_launcher";
            let is_interplanetary = r.unit_types.iter().any(|t| t == "UNITTYPE_Interplanetary");
            let is_planet_engine = r.id == "orbital/delta_v_engine";
            let is_catalyst = r.id == "land/control_module";
            let is_mining_platform = r.id == "orbital/mining_platform";
            units.push(UnitDef {
                id: r.id.clone(),
                name: r.display_name,
                health: Fixed::from_f64(r.health),
                cost: Fixed::from_f64(r.build_metal_cost),
                armor: ArmorClass::parse(&r.armor_class),
                armor_type: r.armor_type.clone().unwrap_or_default(),
                is_fabber: r.is_fabber,
                is_air_defense: r.is_air_defense,
                is_offense: r.is_offense,
                is_recon: r.is_recon,
                tier: r.tier,
                speed: Fixed::from_f64(r.move_speed),
                radius: Fixed::from_f64(r.radius),
                footprint: fp,
                placement,
                medium,
                underwater,
                site,
                sight: Fixed::from_f64(r.sight),
                weapons,
                build_power: r
                    .build_arm
                    .as_ref()
                    .map(|b| Fixed::from_f64(b.metal_per_second))
                    .unwrap_or(Fixed::ZERO),
                build_energy: r
                    .build_arm
                    .as_ref()
                    .map(|b| Fixed::from_f64(b.energy_per_second))
                    .unwrap_or(Fixed::ZERO),
                build_range: r
                    .build_arm
                    .as_ref()
                    .map(|b| Fixed::from_f64(b.max_range))
                    .unwrap_or(Fixed::ZERO),
                metal_rate: Fixed::from_f64(r.production.metal),
                energy_rate: Fixed::from_f64(r.production.energy),
                energy_use: Fixed::from_f64(r.consumption.energy),
                is_structure: r.is_structure,
                is_factory: r.is_factory,
                is_commander: r.is_commander,
                is_air: r.is_air,
                is_naval: r.is_naval,
                is_orbital: r.is_orbital,
                is_suicide,
                is_mine,
                is_combat_fabber,
                metal_storage,
                energy_storage,
                energy_per_shot,
                radar_range,
                is_stealth,
                is_transport,
                is_teleporter,
                is_unit_cannon,
                is_nuke_launcher,
                is_anti_nuke,
                is_interplanetary,
                is_planet_engine,
                is_catalyst,
                is_mining_platform,
                buildable: BuildExpr::parse(r.buildable_types.as_deref().unwrap_or("")),
                model: r.model,
                types: r.unit_types,
            });
        }
        let mut by_id = BTreeMap::new();
        for (i, u) in units.iter().enumerate() {
            by_id.insert(u.id.clone(), i);
        }
        Ok(Roster { units, by_id })
    }

    pub fn get(&self, id: &str) -> Option<&UnitDef> {
        self.by_id.get(id).map(|i| &self.units[*i])
    }

    pub fn index(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }
}

/// Ground footprint radius (see `UnitDef::footprint`): the spec's physics
/// shape for structures is a box the size of `mesh_bounds`.
fn footprint(r: &RawUnit) -> f64 {
    match r.mesh_bounds.as_deref() {
        Some([x, y, ..]) if r.is_structure => {
            let inscribed = x.max(*y) / 2.0;
            let corner = (x * x + y * y).sqrt() / 2.0;
            ((inscribed + corner) / 2.0).max(r.radius)
        }
        _ => r.radius,
    }
}
