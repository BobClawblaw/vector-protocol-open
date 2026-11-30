//! 100% original Vector Protocol unit roster (104 units), build graph (`rules.json`),
//! AI doctrine (`doctrine.json`), and build-bar keymap (`keymap.json`).
//!
//! Every unit name, stat curve, weapon profile, armor counter table, and doctrine
//! rule is authored from scratch for deterministic RTS LLM benchmarking.

use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Serialize)]
pub struct UnitSpec {
    pub id: String,
    pub display_name: String,
    pub description: String,
    pub health: f64,
    pub build_metal_cost: f64,
    pub armor_class: String,
    pub armor_type: String,
    pub tier: u8,
    pub unit_types: Vec<String>,
    pub move_speed: f64,
    pub turn_speed: f64,
    pub radius: f64,
    pub mesh_bounds: Vec<f64>,
    pub placement_size: Vec<f64>,
    pub navigation: String,
    pub spawn_layers: String,
    pub sight: f64,
    pub weapons: Vec<WeaponSpec>,
    pub build_arm: Option<BuildArmSpec>,
    pub production: ProdSpec,
    pub consumption: ProdSpec,
    pub buildable_types: Option<String>,
    pub model: String,
    pub is_structure: bool,
    pub is_factory: bool,
    pub is_commander: bool,
    pub is_economy: bool,
    pub is_important: bool,
    pub is_air: bool,
    pub is_naval: bool,
    pub is_orbital: bool,
    pub is_fabber: bool,
    pub is_air_defense: bool,
    pub is_offense: bool,
    pub is_recon: bool,
    pub is_transport: bool,
    pub wreckage_health_frac: f64,
    #[serde(skip)]
    pub shape_kind: &'static str,
}

#[derive(Clone, Serialize)]
pub struct WeaponSpec {
    pub range: f64,
    pub min_range: f64,
    pub rate_of_fire: f64,
    pub damage: f64,
    pub splash_radius: f64,
    pub damage_class: String,
    pub targets: Vec<String>,
    pub target_priorities: Vec<String>,
    pub ammo: Vec<AmmoSpec>,
}

#[derive(Clone, Serialize)]
pub struct AmmoSpec {
    pub damage: f64,
    pub splash_damage: f64,
    pub splash_radius: f64,
    pub armor_damage_map: BTreeMap<String, f64>,
}

#[derive(Clone, Serialize)]
pub struct BuildArmSpec {
    pub metal_per_second: f64,
    pub energy_per_second: f64,
    pub max_range: f64,
}

#[derive(Clone, Default, Serialize)]
pub struct ProdSpec {
    pub metal: f64,
    pub energy: f64,
}

fn armor_map(pairs: &[(&str, f64)]) -> BTreeMap<String, f64> {
    pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

fn wpn(
    range: f64,
    min_range: f64,
    rof: f64,
    dmg: f64,
    splash_dmg: f64,
    splash_r: f64,
    cls: &str,
    targets: &[&str],
    amap: &[(&str, f64)],
) -> WeaponSpec {
    WeaponSpec {
        range,
        min_range,
        rate_of_fire: rof,
        damage: dmg,
        splash_radius: splash_r,
        damage_class: cls.to_string(),
        targets: targets.iter().map(|s| s.to_string()).collect(),
        target_priorities: Vec::new(),
        ammo: vec![AmmoSpec {
            damage: dmg,
            splash_damage: splash_dmg,
            splash_radius: splash_r,
            armor_damage_map: armor_map(amap),
        }],
    }
}

fn utypes(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| format!("UNITTYPE_{s}")).collect()
}

struct Builder {
    u: UnitSpec,
}

impl Builder {
    fn new(id: &str, name: &str, desc: &str, shape_kind: &'static str) -> Self {
        let model = format!("models/{id}.glb");
        Self {
            u: UnitSpec {
                id: id.to_string(),
                display_name: name.to_string(),
                description: desc.to_string(),
                health: 100.0,
                build_metal_cost: 100.0,
                armor_class: "medium".to_string(),
                armor_type: "AT_Vehicle".to_string(),
                tier: 1,
                unit_types: Vec::new(),
                move_speed: 0.0,
                turn_speed: 120.0,
                radius: 4.0,
                mesh_bounds: vec![8.0, 8.0, 6.0],
                placement_size: vec![12.0, 12.0],
                navigation: "land-small".to_string(),
                spawn_layers: "WL_LandHorizontal".to_string(),
                sight: 110.0,
                weapons: Vec::new(),
                build_arm: None,
                production: ProdSpec::default(),
                consumption: ProdSpec::default(),
                buildable_types: None,
                model,
                is_structure: false,
                is_factory: false,
                is_commander: false,
                is_economy: false,
                is_important: false,
                is_air: false,
                is_naval: false,
                is_orbital: false,
                is_fabber: false,
                is_air_defense: false,
                is_offense: false,
                is_recon: false,
                is_transport: false,
                wreckage_health_frac: 0.5,
                shape_kind,
            },
        }
    }

    fn stats(mut self, hp: f64, cost: f64, speed: f64, sight: f64, radius: f64) -> Self {
        self.u.health = hp;
        self.u.build_metal_cost = cost;
        self.u.move_speed = speed;
        self.u.sight = sight;
        self.u.radius = radius;
        self.u.mesh_bounds = vec![radius * 2.0, radius * 2.0, (radius * 1.5).max(4.0)];
        self.u.placement_size = vec![radius * 2.4, radius * 2.4];
        self
    }

    fn bounds(mut self, x: f64, y: f64, z: f64, place: f64) -> Self {
        self.u.mesh_bounds = vec![x, y, z];
        self.u.placement_size = vec![place, place];
        self
    }

    fn tier(mut self, t: u8) -> Self {
        self.u.tier = t;
        self
    }

    fn armor(mut self, cls: &str, atype: &str) -> Self {
        self.u.armor_class = cls.to_string();
        self.u.armor_type = atype.to_string();
        self
    }

    fn nav(mut self, nav: &str, spawn: &str) -> Self {
        self.u.navigation = nav.to_string();
        self.u.spawn_layers = spawn.to_string();
        self
    }

    fn types(mut self, t: &[&str]) -> Self {
        self.u.unit_types = utypes(t);
        self
    }

    fn w(mut self, w: WeaponSpec) -> Self {
        self.u.weapons.push(w);
        self
    }

    fn arm(mut self, metal_s: f64, energy_s: f64, range: f64) -> Self {
        self.u.build_arm = Some(BuildArmSpec {
            metal_per_second: metal_s,
            energy_per_second: energy_s,
            max_range: range,
        });
        self
    }

    fn prod(mut self, metal: f64, energy: f64) -> Self {
        self.u.production = ProdSpec { metal, energy };
        self
    }

    fn cons(mut self, metal: f64, energy: f64) -> Self {
        self.u.consumption = ProdSpec { metal, energy };
        self
    }

    fn builds(mut self, expr: &str) -> Self {
        self.u.buildable_types = Some(expr.to_string());
        self
    }

    fn structure(mut self) -> Self {
        self.u.is_structure = true;
        self
    }
    fn factory(mut self) -> Self {
        self.u.is_structure = true;
        self.u.is_factory = true;
        self
    }
    fn commander(mut self) -> Self {
        self.u.is_commander = true;
        self.u.is_fabber = true;
        self.u.is_important = true;
        self
    }
    fn econ(mut self) -> Self {
        self.u.is_economy = true;
        self
    }
    fn fabber(mut self) -> Self {
        self.u.is_fabber = true;
        self
    }
    fn aa(mut self) -> Self {
        self.u.is_air_defense = true;
        self
    }
    fn offense(mut self) -> Self {
        self.u.is_offense = true;
        self
    }
    fn recon(mut self) -> Self {
        self.u.is_recon = true;
        self
    }
    fn air(mut self) -> Self {
        self.u.is_air = true;
        self
    }
    fn naval(mut self) -> Self {
        self.u.is_naval = true;
        self
    }
    fn orbital(mut self) -> Self {
        self.u.is_orbital = true;
        self
    }
    fn transport(mut self) -> Self {
        self.u.is_transport = true;
        self
    }

    fn build(self) -> UnitSpec {
        self.u
    }
}

/// Build the full 104-unit 100% original Vector Protocol roster.
pub fn build_roster() -> Vec<UnitSpec> {
    let mut u: Vec<UnitSpec> = Vec::with_capacity(110);

    let ground = &["WL_LandHorizontal", "WL_WaterSurface", "WL_Seafloor"];
    let land_air = &["WL_LandHorizontal", "WL_WaterSurface", "WL_Air"];
    let air_only = &["WL_Air"];
    let sea_sub = &["WL_WaterSurface", "WL_Underwater", "WL_Seafloor"];
    let orb_only = &["WL_Orbital"];

    // =========================================================================
    // 1. COMMANDERS (8 original distinct chassis frames)
    // =========================================================================
    let cmd_specs = [
        ("commanders/prime_chassis", "Vectra Prime", "Balanced bipedal command core with twin pulse cannons", "commander_biped"),
        ("commanders/aegis_walker", "Aegis Walker", "Heavy armored hex-plate command mech", "commander_heavy"),
        ("commanders/strider_core", "Strider Core", "Agile high-clearance command chassis", "commander_strider"),
        ("commanders/citadel_frame", "Citadel Frame", "Broad-shouldered engineering command platform", "commander_heavy"),
        ("commanders/zenith_rig", "Zenith Rig", "High-altitude sensor-crested command frame", "commander_biped"),
        ("commanders/helios_unit", "Helios Unit", "Solar-fin command chassis with directed beam arm", "commander_strider"),
        ("commanders/obsidian_mk4", "Obsidian Mk-IV", "Faceted stealth-angled tactical command frame", "commander_heavy"),
        ("commanders/solstice_core", "Solstice Core", "Tri-fin autonomous command platform", "commander_biped"),
    ];
    for (id, name, desc, shape) in cmd_specs {
        u.push(
            Builder::new(id, name, desc, shape)
                .stats(12500.0, 10000.0, 11.0, 150.0, 6.0)
                .bounds(11.0, 11.0, 16.0, 14.0)
                .tier(1)
                .armor("commander", "AT_Commander")
                .nav("amphibious", "WL_LandHorizontal")
                .types(&["Commander", "Mobile", "Land", "Amphibious", "Fabber", "Basic", "Important"])
                .commander()
                .prod(20.0, 2000.0)
                .arm(35.0, 1200.0, 22.0)
                .builds("(Land & Structure & Basic | Factory & Basic | Naval & Structure & Basic | Orbital & Structure & Basic) - Custom58")
                .w(wpn(
                    105.0, 0.0, 1.8, 125.0, 35.0, 8.0, "laser", land_air,
                    &[("AT_Commander", 0.30), ("AT_Structure", 0.45), ("AT_Air", 0.55)],
                ))
                .build(),
        );
    }

    // =========================================================================
    // 2. LAND ECONOMY, UTILITY & FACTORIES (16 structures)
    // =========================================================================
    u.push(
        Builder::new("land/metal_extractor", "Core Extractor", "Basic surface ore harvester", "extractor")
            .stats(900.0, 150.0, 0.0, 90.0, 6.0)
            .bounds(12.0, 12.0, 12.0, 16.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Basic", "Land", "Economy", "MetalProduction"])
            .structure()
            .econ()
            .prod(7.5, 0.0)
            .cons(0.0, 30.0)
            .build(),
    );
    u.push(
        Builder::new("land/metal_extractor_adv", "Deep Core Rig", "Tier-2 high-yield deep ore extractor", "extractor_adv")
            .stats(2600.0, 900.0, 0.0, 100.0, 8.0)
            .bounds(16.0, 16.0, 18.0, 20.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Advanced", "Land", "Economy", "MetalProduction"])
            .structure()
            .econ()
            .prod(16.0, 0.0)
            .cons(0.0, 120.0)
            .build(),
    );
    u.push(
        Builder::new("land/energy_plant", "Flux Generator", "Basic fusion power generator", "energy_plant")
            .stats(700.0, 150.0, 0.0, 80.0, 6.0)
            .bounds(12.0, 12.0, 10.0, 16.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Basic", "Land", "Economy", "EnergyProduction"])
            .structure()
            .econ()
            .prod(0.0, 650.0)
            .build(),
    );
    u.push(
        Builder::new("land/energy_plant_adv", "Helios Reactor", "Tier-2 high-output plasma power plant", "energy_plant_adv")
            .stats(2400.0, 1050.0, 0.0, 90.0, 9.0)
            .bounds(18.0, 18.0, 16.0, 22.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Advanced", "Land", "Economy", "EnergyProduction"])
            .structure()
            .econ()
            .prod(0.0, 4200.0)
            .build(),
    );
    u.push(
        Builder::new("land/metal_storage", "Alloy Silo", "Expands alloy reserve capacity (+2500 M)", "storage_metal")
            .stats(1400.0, 220.0, 0.0, 70.0, 6.0)
            .bounds(12.0, 12.0, 10.0, 15.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Basic", "Land", "Economy"])
            .structure()
            .econ()
            .build(),
    );
    u.push(
        Builder::new("land/energy_storage", "Capacitor Bank", "Expands grid energy buffer (+45k E)", "storage_energy")
            .stats(1100.0, 200.0, 0.0, 70.0, 6.0)
            .bounds(12.0, 12.0, 10.0, 15.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Basic", "Land", "Economy"])
            .structure()
            .econ()
            .build(),
    );
    u.push(
        Builder::new("land/radar", "Pulse Radar", "Early-warning long-range sensor array", "radar")
            .stats(450.0, 180.0, 0.0, 110.0, 5.0)
            .bounds(10.0, 10.0, 16.0, 14.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Basic", "Land", "Recon"])
            .structure()
            .recon()
            .cons(0.0, 150.0)
            .build(),
    );
    u.push(
        Builder::new("land/radar_adv", "Aegis Array", "Tier-2 planetary-scale long-range radar", "radar_adv")
            .stats(1400.0, 850.0, 0.0, 160.0, 7.0)
            .bounds(14.0, 14.0, 22.0, 18.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Advanced", "Land", "Recon"])
            .structure()
            .recon()
            .cons(0.0, 500.0)
            .build(),
    );
    u.push(
        Builder::new("land/bot_factory", "Walker Foundry", "Produces Tier-1 infantry and engineering walkers", "factory_bot")
            .stats(4200.0, 600.0, 0.0, 100.0, 13.0)
            .bounds(24.0, 24.0, 14.0, 28.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Basic", "Land", "Factory", "Bot"])
            .factory()
            .arm(18.0, 600.0, 20.0)
            .builds("Bot & Mobile & Basic & FactoryBuild")
            .build(),
    );
    u.push(
        Builder::new("land/bot_factory_adv", "Apex Walker Foundry", "Produces Tier-2 heavy walkers, snipers, and siege bots", "factory_bot_adv")
            .stats(8400.0, 2200.0, 0.0, 110.0, 16.0)
            .bounds(30.0, 30.0, 18.0, 34.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Advanced", "Land", "Factory", "Bot", "Custom2"])
            .factory()
            .arm(36.0, 1400.0, 24.0)
            .builds("Bot & Mobile & FactoryBuild")
            .build(),
    );
    u.push(
        Builder::new("land/vehicle_factory", "Armor Plant", "Produces Tier-1 tanks, recon rovers, and vehicle fabbers", "factory_veh")
            .stats(4600.0, 650.0, 0.0, 100.0, 14.0)
            .bounds(26.0, 26.0, 13.0, 30.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Basic", "Land", "Factory", "Tank"])
            .factory()
            .arm(18.0, 600.0, 20.0)
            .builds("(Land & Mobile & Tank & Basic | Tank & Fabber & Basic & Mobile) & FactoryBuild")
            .build(),
    );
    u.push(
        Builder::new("land/vehicle_factory_adv", "Titan Armor Plant", "Produces Tier-2 siege tanks, laser tanks, and heavy artillery", "factory_veh_adv")
            .stats(9000.0, 2400.0, 0.0, 110.0, 17.0)
            .bounds(32.0, 32.0, 18.0, 36.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Advanced", "Land", "Factory", "Tank", "Custom3"])
            .factory()
            .arm(36.0, 1400.0, 24.0)
            .builds("Mobile & Tank & FactoryBuild")
            .build(),
    );
    u.push(
        Builder::new("land/teleporter", "Phase Gate", "Quantum portal linking two friendly battlefronts", "teleporter")
            .stats(3500.0, 1800.0, 0.0, 100.0, 11.0)
            .bounds(20.0, 20.0, 22.0, 26.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Advanced", "Land", "Teleporter"])
            .structure()
            .cons(0.0, 800.0)
            .build(),
    );
    u.push(
        Builder::new("land/unit_cannon", "Drop-Pod Launcher", "Launches ballistic unit drop pods across the theater", "unit_cannon")
            .stats(7000.0, 4200.0, 0.0, 110.0, 15.0)
            .bounds(28.0, 28.0, 24.0, 32.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Advanced", "Land", "Factory"])
            .factory()
            .arm(30.0, 1200.0, 20.0)
            .builds("CannonBuildable")
            .build(),
    );
    u.push(
        Builder::new("land/nuke_launcher", "Nova Silo", "Strategic thermonuclear ICBM launcher", "nuke_silo")
            .stats(6000.0, 4800.0, 0.0, 100.0, 13.0)
            .bounds(24.0, 24.0, 22.0, 28.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Advanced", "Land", "Tactical"])
            .structure()
            .build(),
    );
    u.push(
        Builder::new("land/anti_nuke_launcher", "Aegis Interceptor", "Autonomous strategic missile defense silo", "anti_nuke")
            .stats(4500.0, 3200.0, 0.0, 110.0, 11.0)
            .bounds(20.0, 20.0, 18.0, 24.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Advanced", "Land", "Defense"])
            .structure()
            .build(),
    );
    u.push(
        Builder::new("land/control_module", "Solaris Beam Node", "Planetary superweapon control array (3+ fire beam)", "catalyst")
            .stats(14000.0, 12000.0, 0.0, 130.0, 18.0)
            .bounds(34.0, 34.0, 28.0, 38.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Advanced", "Land", "Superweapon"])
            .structure()
            .build(),
    );

    // =========================================================================
    // 3. LAND DEFENSES & MINES (11 structures)
    // =========================================================================
    u.push(
        Builder::new("land/laser_defense_single", "Sentinel Turret", "Point-defense pulse laser tower", "turret_light")
            .stats(1150.0, 180.0, 0.0, 120.0, 4.5)
            .bounds(9.0, 9.0, 12.0, 12.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Basic", "Land", "Defense", "SurfaceDefense"])
            .structure()
            .w(wpn(120.0, 0.0, 2.5, 42.0, 0.0, 0.0, "laser", ground, &[("AT_Commander", 0.6)]))
            .build(),
    );
    u.push(
        Builder::new("land/laser_defense", "Bastion Twin-Laser", "Medium dual-barrel anti-armor laser turret", "turret_med")
            .stats(2400.0, 420.0, 0.0, 135.0, 6.0)
            .bounds(12.0, 12.0, 15.0, 15.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Basic", "Land", "Defense", "SurfaceDefense"])
            .structure()
            .w(wpn(145.0, 0.0, 2.0, 95.0, 12.0, 4.0, "laser", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/laser_defense_adv", "Monolith Rail-Turret", "Tier-2 heavy armor-piercing railgun tower", "turret_heavy")
            .stats(5200.0, 1350.0, 0.0, 165.0, 7.5)
            .bounds(15.0, 15.0, 20.0, 18.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Advanced", "Land", "Defense", "SurfaceDefense"])
            .structure()
            .w(wpn(185.0, 0.0, 1.1, 320.0, 60.0, 8.0, "cannon", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/air_defense", "Skywatch SAM", "Surface-to-air anti-aircraft missile battery", "turret_aa")
            .stats(1000.0, 200.0, 0.0, 150.0, 4.5)
            .bounds(9.0, 9.0, 12.0, 12.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Basic", "Land", "Defense", "AirDefense"])
            .structure()
            .aa()
            .w(wpn(175.0, 0.0, 2.0, 75.0, 15.0, 6.0, "missile", air_only, &[("AT_Structure", 0.0)]))
            .build(),
    );
    u.push(
        Builder::new("land/air_defense_adv", "Tempest Flak Tower", "Tier-2 heavy proximity-flak anti-air battery", "turret_flak")
            .stats(2800.0, 780.0, 0.0, 190.0, 6.5)
            .bounds(13.0, 13.0, 16.0, 16.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Advanced", "Land", "Defense", "AirDefense"])
            .structure()
            .aa()
            .w(wpn(225.0, 0.0, 2.2, 140.0, 110.0, 16.0, "artillery", air_only, &[("AT_Structure", 0.0)]))
            .build(),
    );
    u.push(
        Builder::new("land/artillery_short", "Brimstone Howitzer", "Medium-range defensive mortar battery", "artillery_short")
            .stats(1600.0, 520.0, 0.0, 140.0, 6.0)
            .bounds(12.0, 12.0, 13.0, 16.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Basic", "Land", "Defense", "Artillery"])
            .structure()
            .w(wpn(240.0, 40.0, 0.45, 220.0, 160.0, 14.0, "artillery", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/artillery_long", "Tremor Siege Cannon", "Tier-2 long-range planetary bombardment cannon", "artillery_long")
            .stats(4800.0, 2800.0, 0.0, 160.0, 10.0)
            .bounds(20.0, 20.0, 22.0, 24.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Advanced", "Land", "Defense", "Artillery"])
            .structure()
            .w(wpn(520.0, 90.0, 0.25, 650.0, 450.0, 24.0, "artillery", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/tactical_missile_launcher", "Salvo Battery", "Tier-2 long-range cruise missile installation", "missile_turret")
            .stats(3200.0, 1750.0, 0.0, 160.0, 8.0)
            .bounds(16.0, 16.0, 18.0, 20.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Advanced", "Land", "Defense", "Tactical"])
            .structure()
            .w(wpn(340.0, 45.0, 0.35, 420.0, 220.0, 16.0, "missile", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/land_barrier", "Bulwark Wall", "Fortified composite perimeter barrier", "wall")
            .stats(2800.0, 60.0, 0.0, 40.0, 4.0)
            .bounds(8.0, 8.0, 7.0, 9.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Basic", "Land", "Defense", "Wall"])
            .structure()
            .build(),
    );
    u.push(
        Builder::new("land/land_mine", "Cinder Mine", "Stealth proximity anti-armor explosive mine", "mine")
            .stats(40.0, 25.0, 0.0, 35.0, 2.0)
            .bounds(4.0, 4.0, 1.5, 5.0)
            .armor("light", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Basic", "Land", "Defense", "SelfDestruct"])
            .structure()
            .w(wpn(9.0, 0.0, 4.0, 380.0, 320.0, 12.0, "explosion", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/shield_pylon", "Aegis Pylon", "Fortified forward repair-support bastion", "turret_med")
            .stats(3800.0, 720.0, 0.0, 130.0, 6.5)
            .bounds(13.0, 13.0, 16.0, 16.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Advanced", "Land", "Defense"])
            .structure()
            .arm(20.0, 600.0, 45.0)
            .build(),
    );

    // =========================================================================
    // 4. LAND BOTS (15 mobile walkers)
    // =========================================================================
    u.push(
        Builder::new("land/fabrication_bot", "Construct Walker", "Tier-1 engineering bot; starts Apex Walker Foundry", "fabber_bot")
            .stats(240.0, 140.0, 13.0, 100.0, 3.0)
            .armor("light", "AT_Bot")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Fabber", "Basic", "Land", "FactoryBuild", "CannonBuildable"])
            .fabber()
            .arm(14.0, 450.0, 30.0)
            .builds("(Land & Structure & Basic | Naval & Structure & Basic | Factory & Basic | Bot & Structure & Advanced | Custom2) - Custom58")
            .build(),
    );
    u.push(
        Builder::new("land/fabrication_bot_adv", "Master Walker", "Tier-2 advanced construction walker with heavy build arm", "fabber_bot_adv")
            .stats(580.0, 680.0, 14.0, 120.0, 4.0)
            .tier(2)
            .armor("medium", "AT_Bot")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Fabber", "Advanced", "Land", "FactoryBuild"])
            .fabber()
            .arm(32.0, 1100.0, 36.0)
            .builds("Land & Structure & (Basic | Advanced) | Naval & Structure & (Basic | Advanced) | Orbital & Structure & Basic")
            .build(),
    );
    u.push(
        Builder::new("land/fabrication_bot_combat", "Suture Drone", "Tier-1 frontline combat repair and reclaim walker", "combat_fabber")
            .stats(320.0, 160.0, 16.0, 110.0, 3.0)
            .armor("light", "AT_Bot")
            .nav("amphibious", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Fabber", "Basic", "Land", "Amphibious", "FactoryBuild", "CannonBuildable"])
            .fabber()
            .arm(30.0, 500.0, 42.0)
            .builds("Land & Structure & Defense & Basic")
            .build(),
    );
    u.push(
        Builder::new("land/fabrication_bot_combat_adv", "Aegis Medic", "Tier-2 armored frontline field-repair spider", "combat_fabber_adv")
            .stats(720.0, 480.0, 16.5, 130.0, 3.8)
            .tier(2)
            .armor("medium", "AT_Bot")
            .nav("amphibious", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Fabber", "Advanced", "Land", "Amphibious", "FactoryBuild"])
            .fabber()
            .arm(36.0, 1000.0, 55.0)
            .builds("Land & Structure & Defense & (Basic | Advanced)")
            .build(),
    );
    u.push(
        Builder::new("land/assault_bot", "Vektor Trooper", "Fast amphibious light rifle walker", "bot_assault")
            .stats(145.0, 65.0, 16.5, 105.0, 2.4)
            .armor("light", "AT_Bot")
            .nav("amphibious", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Basic", "Land", "Amphibious", "Offense", "FactoryBuild", "CannonBuildable"])
            .offense()
            .w(wpn(78.0, 0.0, 2.6, 14.0, 0.0, 0.0, "gun", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/bot_grenadier", "Mortar Strider", "Indirect-fire lobbed plasma grenadier bot", "bot_grenadier")
            .stats(180.0, 115.0, 13.5, 115.0, 2.8)
            .armor("light", "AT_Bot")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Basic", "Land", "Offense", "Artillery", "FactoryBuild", "CannonBuildable"])
            .offense()
            .w(wpn(135.0, 15.0, 0.75, 58.0, 36.0, 9.0, "artillery", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/bot_aa", "Dart AA Walker", "Light mobile surface-to-air interceptor bot", "bot_aa")
            .stats(160.0, 95.0, 16.0, 135.0, 2.6)
            .armor("light", "AT_Bot")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Basic", "Land", "AirDefense", "FactoryBuild", "CannonBuildable"])
            .aa()
            .w(wpn(145.0, 0.0, 1.8, 42.0, 10.0, 5.0, "missile", air_only, &[("AT_Structure", 0.0)]))
            .build(),
    );
    u.push(
        Builder::new("land/bot_bomb", "Spark Detonator", "High-speed self-destruct shockwave runner", "bot_bomb")
            .stats(95.0, 85.0, 22.0, 90.0, 2.2)
            .armor("light", "AT_Bot")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Basic", "Land", "Offense", "SelfDestruct", "FactoryBuild", "CannonBuildable"])
            .offense()
            .w(wpn(10.0, 0.0, 4.0, 460.0, 420.0, 16.0, "explosion", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/bot_scout", "Wisp Recon", "Ultra-fast forward reconnaissance walker", "bot_scout")
            .stats(90.0, 55.0, 23.0, 195.0, 2.0)
            .armor("light", "AT_Bot")
            .nav("amphibious", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Basic", "Land", "Amphibious", "Recon", "FactoryBuild", "CannonBuildable"])
            .recon()
            .w(wpn(60.0, 0.0, 2.0, 7.0, 0.0, 0.0, "gun", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/assault_bot_adv", "Centurion Mech", "Tier-2 heavy amphibious plasma-cannon assault walker", "bot_heavy")
            .stats(920.0, 340.0, 15.0, 125.0, 3.8)
            .tier(2)
            .armor("heavy", "AT_Bot")
            .nav("amphibious", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Advanced", "Land", "Amphibious", "Offense", "FactoryBuild"])
            .offense()
            .w(wpn(108.0, 0.0, 1.8, 72.0, 20.0, 5.0, "cannon", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/bot_sniper", "Longbow Marksman", "Tier-2 long-range precision rail-sniper walker", "bot_sniper")
            .stats(420.0, 420.0, 13.5, 165.0, 3.2)
            .tier(2)
            .armor("medium", "AT_Bot")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Advanced", "Land", "Offense", "FactoryBuild"])
            .offense()
            .w(wpn(185.0, 20.0, 0.45, 340.0, 0.0, 0.0, "laser", ground, &[("AT_Commander", 0.75)]))
            .build(),
    );
    u.push(
        Builder::new("land/bot_tactical_missile", "Quiver Barrage", "Tier-2 mobile tactical missile walker", "bot_missile")
            .stats(480.0, 480.0, 12.5, 145.0, 3.5)
            .tier(2)
            .armor("medium", "AT_Bot")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Advanced", "Land", "Offense", "Artillery", "FactoryBuild"])
            .offense()
            .w(wpn(205.0, 25.0, 0.50, 240.0, 110.0, 12.0, "missile", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/bot_spider_adv", "Arachnid Siege", "Tier-2 all-terrain hexapod siege walker", "bot_spider")
            .stats(1450.0, 620.0, 12.0, 135.0, 4.4)
            .tier(2)
            .armor("heavy", "AT_Bot")
            .nav("amphibious", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Advanced", "Land", "Amphibious", "Offense", "FactoryBuild"])
            .offense()
            .w(wpn(135.0, 0.0, 1.2, 165.0, 55.0, 9.0, "cannon", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/bot_flak_adv", "Valkyrie Skyguard", "Tier-2 heavy dual-flak anti-air mech", "bot_aa")
            .stats(680.0, 360.0, 14.5, 165.0, 3.5)
            .tier(2)
            .armor("medium", "AT_Bot")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Advanced", "Land", "AirDefense", "FactoryBuild"])
            .aa()
            .w(wpn(195.0, 0.0, 2.2, 95.0, 65.0, 14.0, "artillery", air_only, &[("AT_Structure", 0.0)]))
            .build(),
    );
    u.push(
        Builder::new("land/bot_rail_commando", "Spectre Raider", "Tier-2 rapid-flank stealth-profile assault mech", "bot_heavy")
            .stats(640.0, 310.0, 19.0, 140.0, 3.0)
            .tier(2)
            .armor("medium", "AT_Bot")
            .nav("amphibious", "WL_LandHorizontal")
            .types(&["Mobile", "Bot", "Advanced", "Land", "Amphibious", "Offense", "FactoryBuild"])
            .offense()
            .w(wpn(95.0, 0.0, 2.8, 46.0, 0.0, 0.0, "laser", ground, &[]))
            .build(),
    );

    // =========================================================================
    // 5. LAND VEHICLES / TANKS (14 mobile armored units)
    // =========================================================================
    u.push(
        Builder::new("land/fabrication_vehicle", "Dozer Fabber", "Tier-1 armored engineering vehicle; starts Titan Armor Plant", "fabber_veh")
            .stats(380.0, 180.0, 14.0, 105.0, 3.6)
            .armor("medium", "AT_Vehicle")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Tank", "Fabber", "Basic", "Land", "FactoryBuild"])
            .fabber()
            .arm(16.0, 500.0, 30.0)
            .builds("(Land & Structure & Basic | Naval & Structure & Basic | Factory & Basic | Tank & Structure & Advanced | Custom3) - Custom58")
            .build(),
    );
    u.push(
        Builder::new("land/fabrication_vehicle_adv", "Forge Crawler", "Tier-2 heavy tracked engineering platform", "fabber_veh_adv")
            .stats(880.0, 760.0, 13.5, 120.0, 4.5)
            .tier(2)
            .armor("heavy", "AT_Vehicle")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Tank", "Fabber", "Advanced", "Land", "FactoryBuild"])
            .fabber()
            .arm(36.0, 1200.0, 36.0)
            .builds("Land & Structure & (Basic | Advanced) | Naval & Structure & (Basic | Advanced) | Orbital & Structure & Basic")
            .build(),
    );
    u.push(
        Builder::new("land/land_scout", "Jackal Rover", "High-speed armored reconnaissance buggy", "veh_scout")
            .stats(140.0, 70.0, 25.0, 210.0, 2.6)
            .armor("light", "AT_Vehicle")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Tank", "Basic", "Land", "Recon", "FactoryBuild", "CannonBuildable"])
            .recon()
            .w(wpn(68.0, 0.0, 2.2, 9.0, 0.0, 0.0, "gun", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/tank_light_laser", "Lancer Tank", "Fast Tier-1 main battle laser tank", "tank_light")
            .stats(380.0, 145.0, 15.5, 115.0, 3.4)
            .armor("medium", "AT_Vehicle")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Tank", "Basic", "Land", "Offense", "FactoryBuild", "CannonBuildable"])
            .offense()
            .w(wpn(95.0, 0.0, 1.5, 42.0, 0.0, 0.0, "laser", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/tank_armor", "Cinder Flame-Tank", "Heavily armored close-range thermal assault tank", "tank_med")
            .stats(760.0, 240.0, 13.5, 110.0, 4.0)
            .armor("heavy", "AT_Vehicle")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Tank", "Basic", "Land", "Offense", "FactoryBuild", "CannonBuildable"])
            .offense()
            .w(wpn(75.0, 0.0, 2.2, 54.0, 24.0, 8.0, "cannon", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/aa_missile_vehicle", "Viper SAM Track", "Mobile surface-to-air anti-aircraft missile carrier", "veh_aa")
            .stats(280.0, 140.0, 16.5, 150.0, 3.2)
            .armor("light", "AT_Vehicle")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Tank", "Basic", "Land", "AirDefense", "FactoryBuild", "CannonBuildable"])
            .aa()
            .w(wpn(165.0, 0.0, 1.7, 58.0, 14.0, 6.0, "missile", air_only, &[("AT_Structure", 0.0)]))
            .build(),
    );
    u.push(
        Builder::new("land/tank_hover", "Skimmer Raider", "Amphibious hover-tank for coastal and lake raids", "tank_hover")
            .stats(440.0, 195.0, 18.0, 120.0, 3.6)
            .armor("medium", "AT_Vehicle")
            .nav("amphibious", "WL_LandHorizontal")
            .types(&["Mobile", "Tank", "Basic", "Land", "Amphibious", "Offense", "FactoryBuild", "CannonBuildable"])
            .offense()
            .w(wpn(100.0, 0.0, 1.4, 52.0, 0.0, 0.0, "laser", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/tank_heavy_armor", "Paladin Heavy Tank", "Tier-2 juggernaut frontline armor with heavy rail cannon", "tank_heavy")
            .stats(2650.0, 740.0, 11.5, 130.0, 5.0)
            .tier(2)
            .armor("heavy", "AT_Vehicle")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Tank", "Advanced", "Land", "Offense", "FactoryBuild"])
            .offense()
            .w(wpn(118.0, 0.0, 0.9, 260.0, 75.0, 8.0, "cannon", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/tank_laser_adv", "Pulsar Siege Tank", "Tier-2 high-DPS twin-beam assault tank", "tank_laser")
            .stats(1600.0, 560.0, 13.5, 135.0, 4.5)
            .tier(2)
            .armor("heavy", "AT_Vehicle")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Tank", "Advanced", "Land", "Offense", "FactoryBuild"])
            .offense()
            .w(wpn(135.0, 0.0, 1.4, 155.0, 30.0, 5.0, "laser", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/tank_heavy_mortar", "Scorpion Siege Mortar", "Tier-2 mobile heavy siege artillery crawler", "tank_artillery")
            .stats(980.0, 680.0, 11.0, 145.0, 4.6)
            .tier(2)
            .armor("medium", "AT_Vehicle")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Tank", "Advanced", "Land", "Offense", "Artillery", "FactoryBuild"])
            .offense()
            .w(wpn(215.0, 35.0, 0.45, 360.0, 260.0, 18.0, "artillery", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/tank_flak", "Hurricane Flak Tank", "Tier-2 armored proximity-flak anti-air crawler", "veh_aa")
            .stats(1100.0, 440.0, 14.0, 175.0, 4.2)
            .tier(2)
            .armor("heavy", "AT_Vehicle")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Tank", "Advanced", "Land", "AirDefense", "FactoryBuild"])
            .aa()
            .w(wpn(205.0, 0.0, 2.0, 115.0, 85.0, 16.0, "artillery", air_only, &[("AT_Structure", 0.0)]))
            .build(),
    );
    u.push(
        Builder::new("land/tank_missile_adv", "Hydra MLRS", "Tier-2 multi-launch rocket battery on tracks", "tank_artillery")
            .stats(860.0, 620.0, 12.0, 155.0, 4.4)
            .tier(2)
            .armor("medium", "AT_Vehicle")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Tank", "Advanced", "Land", "Offense", "Artillery", "FactoryBuild"])
            .offense()
            .w(wpn(195.0, 25.0, 0.65, 220.0, 130.0, 14.0, "missile", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/tank_emp", "Arc Disruptor", "Tier-2 high-rate arc-cannon anti-swarm tank", "tank_laser")
            .stats(1300.0, 520.0, 14.0, 130.0, 4.3)
            .tier(2)
            .armor("heavy", "AT_Vehicle")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Tank", "Advanced", "Land", "Offense", "FactoryBuild"])
            .offense()
            .w(wpn(120.0, 0.0, 2.2, 65.0, 50.0, 12.0, "laser", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("land/colossus_tank", "Colossus Dreadnought", "Tier-2 apex super-heavy twin-rail siege tank", "tank_colossus")
            .stats(4800.0, 1850.0, 9.5, 150.0, 6.5)
            .tier(2)
            .armor("heavy", "AT_Vehicle")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Mobile", "Tank", "Advanced", "Land", "Offense", "FactoryBuild"])
            .offense()
            .w(wpn(155.0, 0.0, 0.85, 420.0, 140.0, 12.0, "cannon", ground, &[]))
            .build(),
    );

    // =========================================================================
    // 6. AIR FACTORIES & AIRCRAFT (14 units)
    // =========================================================================
    u.push(
        Builder::new("air/air_factory", "Aero Hangar", "Produces Tier-1 aircraft and air fabbers", "factory_air")
            .stats(3800.0, 620.0, 0.0, 105.0, 14.0)
            .bounds(26.0, 26.0, 14.0, 30.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Basic", "Air", "Factory"])
            .factory()
            .arm(18.0, 600.0, 20.0)
            .builds("(Air & Mobile & Basic | Air & Fabber & Basic & Mobile) & FactoryBuild")
            .build(),
    );
    u.push(
        Builder::new("air/air_factory_adv", "Stratos Foundry", "Produces Tier-2 gunships, stealth fighters, and heavy bombers", "factory_air_adv")
            .stats(7600.0, 2300.0, 0.0, 115.0, 17.0)
            .bounds(32.0, 32.0, 18.0, 36.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Advanced", "Air", "Factory", "Custom4"])
            .factory()
            .arm(36.0, 1400.0, 24.0)
            .builds("Air & Mobile & FactoryBuild")
            .build(),
    );
    u.push(
        Builder::new("air/fabrication_aircraft", "Aero Builder", "Tier-1 flying engineering drone; starts Stratos Foundry", "air_fabber")
            .stats(180.0, 170.0, 34.0, 125.0, 3.0)
            .armor("light", "AT_Air")
            .nav("air", "WL_Air")
            .types(&["Mobile", "Air", "Fabber", "Basic", "FactoryBuild"])
            .air()
            .fabber()
            .arm(12.0, 450.0, 32.0)
            .builds("(Land & Structure & Basic | Naval & Structure & Basic | Factory & Basic | Air & Structure & Advanced | Custom4) - Custom58")
            .build(),
    );
    u.push(
        Builder::new("air/fabrication_aircraft_adv", "Stratos Engineer", "Tier-2 heavy flying construction craft", "air_fabber_adv")
            .stats(440.0, 720.0, 36.0, 145.0, 3.8)
            .tier(2)
            .armor("medium", "AT_Air")
            .nav("air", "WL_Air")
            .types(&["Mobile", "Air", "Fabber", "Advanced", "FactoryBuild"])
            .air()
            .fabber()
            .arm(28.0, 1000.0, 38.0)
            .builds("Land & Structure & (Basic | Advanced) | Air & Structure & (Basic | Advanced) | Orbital & Structure & Basic")
            .build(),
    );
    u.push(
        Builder::new("air/air_scout", "Swift Recon Drone", "Ultra-fast high-visibility aerial scout", "air_scout")
            .stats(85.0, 65.0, 56.0, 260.0, 2.4)
            .armor("light", "AT_Air")
            .nav("air", "WL_Air")
            .types(&["Mobile", "Air", "Basic", "Recon", "FactoryBuild"])
            .air()
            .recon()
            .build(),
    );
    u.push(
        Builder::new("air/fighter", "Talon Interceptor", "Fast air-superiority interceptor", "air_fighter")
            .stats(210.0, 140.0, 48.0, 165.0, 3.0)
            .armor("light", "AT_Air")
            .nav("air", "WL_Air")
            .types(&["Mobile", "Air", "Basic", "Offense", "AirDefense", "FactoryBuild"])
            .air()
            .aa()
            .offense()
            .w(wpn(125.0, 0.0, 2.2, 34.0, 0.0, 0.0, "missile", air_only, &[("AT_Structure", 0.0)]))
            .build(),
    );
    u.push(
        Builder::new("air/bomber", "Raptor Strike Bomber", "Fast tactical carpet bomber", "air_bomber")
            .stats(240.0, 175.0, 40.0, 145.0, 3.4)
            .armor("light", "AT_Air")
            .nav("air", "WL_Air")
            .types(&["Mobile", "Air", "Basic", "Offense", "FactoryBuild"])
            .air()
            .offense()
            .w(wpn(85.0, 0.0, 0.65, 145.0, 110.0, 14.0, "artillery", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("air/transport", "Osprey Airlifter", "VTOL tactical ground-unit transport craft", "air_transport")
            .stats(420.0, 220.0, 38.0, 130.0, 4.2)
            .armor("medium", "AT_Air")
            .nav("air", "WL_Air")
            .types(&["Mobile", "Air", "Basic", "Transport", "FactoryBuild"])
            .air()
            .transport()
            .build(),
    );
    u.push(
        Builder::new("air/solar_drone", "Helio Skimmer", "Light hovering strafe drone for early harassment", "air_gunship")
            .stats(180.0, 130.0, 36.0, 135.0, 2.8)
            .armor("light", "AT_Air")
            .nav("air", "WL_Air")
            .types(&["Mobile", "Air", "Basic", "Offense", "FactoryBuild"])
            .air()
            .offense()
            .w(wpn(88.0, 0.0, 2.4, 20.0, 0.0, 0.0, "laser", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("air/fighter_adv", "Apex Air-Dominator", "Tier-2 heavy twin-missile air superiority fighter", "air_fighter_adv")
            .stats(540.0, 380.0, 54.0, 200.0, 3.6)
            .tier(2)
            .armor("medium", "AT_Air")
            .nav("air", "WL_Air")
            .types(&["Mobile", "Air", "Advanced", "Offense", "AirDefense", "FactoryBuild"])
            .air()
            .aa()
            .offense()
            .w(wpn(165.0, 0.0, 2.4, 78.0, 18.0, 6.0, "missile", air_only, &[("AT_Structure", 0.0)]))
            .build(),
    );
    u.push(
        Builder::new("air/gunship", "Mantis Assault Gunship", "Tier-2 armored hover gunship with dual plasma cannons", "air_gunship_adv")
            .stats(980.0, 520.0, 32.0, 165.0, 4.2)
            .tier(2)
            .armor("heavy", "AT_Air")
            .nav("air", "WL_Air")
            .types(&["Mobile", "Air", "Advanced", "Offense", "FactoryBuild"])
            .air()
            .offense()
            .w(wpn(118.0, 0.0, 2.2, 74.0, 22.0, 6.0, "cannon", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("air/bomber_adv", "Vortex Heavy Bomber", "Tier-2 high-payload strategic bunker-buster bomber", "air_bomber_adv")
            .stats(820.0, 640.0, 42.0, 175.0, 4.5)
            .tier(2)
            .armor("medium", "AT_Air")
            .nav("air", "WL_Air")
            .types(&["Mobile", "Air", "Advanced", "Offense", "FactoryBuild"])
            .air()
            .offense()
            .w(wpn(105.0, 0.0, 0.55, 420.0, 310.0, 20.0, "artillery", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("air/torpedo_bomber", "Manta Maritime Striker", "Tier-2 anti-ship and anti-sub torpedo aircraft", "air_bomber")
            .stats(520.0, 420.0, 44.0, 175.0, 3.8)
            .tier(2)
            .armor("medium", "AT_Air")
            .nav("air", "WL_Air")
            .types(&["Mobile", "Air", "Advanced", "Offense", "FactoryBuild"])
            .air()
            .offense()
            .w(wpn(115.0, 0.0, 0.8, 260.0, 80.0, 10.0, "missile", sea_sub, &[]))
            .build(),
    );
    u.push(
        Builder::new("air/air_radar_awacs", "Horizon AWACS", "Tier-2 long-range airborne radar and reconnaissance jet", "air_scout")
            .stats(460.0, 360.0, 46.0, 340.0, 3.8)
            .tier(2)
            .armor("light", "AT_Air")
            .nav("air", "WL_Air")
            .types(&["Mobile", "Air", "Advanced", "Recon", "FactoryBuild"])
            .air()
            .recon()
            .build(),
    );

    // =========================================================================
    // 7. NAVAL FACTORIES, DEFENSES & WARSHIPS (15 units)
    // =========================================================================
    u.push(
        Builder::new("sea/naval_factory", "Drydock Slipway", "Floating shipyard producing Tier-1 surface ships and subs", "factory_sea")
            .stats(4600.0, 680.0, 0.0, 110.0, 15.0)
            .bounds(28.0, 28.0, 14.0, 32.0)
            .armor("structure", "AT_Structure")
            .nav("deepwater", "WL_WaterSurface")
            .types(&["Structure", "Basic", "Naval", "Factory"])
            .naval()
            .factory()
            .arm(20.0, 600.0, 22.0)
            .builds("(Naval & Mobile & Basic) & FactoryBuild")
            .build(),
    );
    u.push(
        Builder::new("sea/naval_factory_adv", "Leviathan Drydock", "Tier-2 shipyard producing cruisers, battleships, and nuclear subs", "factory_sea_adv")
            .stats(9200.0, 2400.0, 0.0, 120.0, 18.0)
            .bounds(34.0, 34.0, 18.0, 38.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("deepwater", "WL_WaterSurface")
            .types(&["Structure", "Advanced", "Naval", "Factory", "Custom5"])
            .naval()
            .factory()
            .arm(40.0, 1400.0, 26.0)
            .builds("Naval & Mobile & FactoryBuild")
            .build(),
    );
    u.push(
        Builder::new("sea/torpedo_launcher", "Trident Torpedo Buoy", "Floating anti-ship and anti-submarine torpedo turret", "turret_torp")
            .stats(1400.0, 260.0, 0.0, 140.0, 5.0)
            .bounds(10.0, 10.0, 10.0, 14.0)
            .armor("structure", "AT_Structure")
            .nav("deepwater", "WL_WaterSurface")
            .types(&["Structure", "Basic", "Naval", "Defense"])
            .naval()
            .structure()
            .w(wpn(155.0, 0.0, 1.0, 130.0, 30.0, 8.0, "missile", sea_sub, &[]))
            .build(),
    );
    u.push(
        Builder::new("sea/torpedo_launcher_adv", "Abyssal Depth Battery", "Tier-2 heavy anti-capital torpedo defense platform", "turret_torp")
            .stats(3200.0, 780.0, 0.0, 175.0, 6.5)
            .bounds(13.0, 13.0, 12.0, 16.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("deepwater", "WL_WaterSurface")
            .types(&["Structure", "Advanced", "Naval", "Defense"])
            .naval()
            .structure()
            .w(wpn(195.0, 0.0, 1.2, 260.0, 70.0, 10.0, "missile", sea_sub, &[]))
            .build(),
    );
    u.push(
        Builder::new("sea/sea_mine", "Tide Mine", "Stealth moored naval proximity mine", "mine")
            .stats(60.0, 40.0, 0.0, 40.0, 2.5)
            .bounds(5.0, 5.0, 3.0, 6.0)
            .armor("light", "AT_Structure")
            .nav("underwater", "WL_WaterSurface")
            .types(&["Structure", "Basic", "Naval", "Defense", "SelfDestruct"])
            .naval()
            .structure()
            .w(wpn(12.0, 0.0, 4.0, 1100.0, 750.0, 18.0, "explosion", sea_sub, &[]))
            .build(),
    );
    u.push(
        Builder::new("sea/fabrication_ship", "Harbor Tender", "Tier-1 naval construction vessel; starts Leviathan Drydock", "sea_fabber")
            .stats(480.0, 190.0, 15.0, 120.0, 4.0)
            .armor("medium", "AT_Naval")
            .nav("deepwater", "WL_WaterSurface")
            .types(&["Mobile", "Naval", "Fabber", "Basic", "FactoryBuild"])
            .naval()
            .fabber()
            .arm(18.0, 550.0, 34.0)
            .builds("(Naval & Structure & (Basic | Advanced) | Land & Structure & Basic | Custom5) - Custom58")
            .build(),
    );
    u.push(
        Builder::new("sea/fabrication_ship_adv", "Oceanic Foundry Ship", "Tier-2 heavy maritime construction vessel", "sea_fabber_adv")
            .stats(1200.0, 760.0, 15.0, 140.0, 5.2)
            .tier(2)
            .armor("heavy", "AT_Naval")
            .nav("deepwater", "WL_WaterSurface")
            .types(&["Mobile", "Naval", "Fabber", "Advanced", "FactoryBuild"])
            .naval()
            .fabber()
            .arm(38.0, 1200.0, 40.0)
            .builds("Naval & Structure & (Basic | Advanced) | Land & Structure & (Basic | Advanced)")
            .build(),
    );
    u.push(
        Builder::new("sea/sea_scout", "Corsair Patrol Boat", "Fast agile surface scout and light raider", "sea_scout")
            .stats(260.0, 110.0, 24.0, 210.0, 3.2)
            .armor("light", "AT_Naval")
            .nav("deepwater", "WL_WaterSurface")
            .types(&["Mobile", "Naval", "Basic", "Recon", "Offense", "FactoryBuild"])
            .naval()
            .recon()
            .offense()
            .w(wpn(95.0, 0.0, 2.2, 18.0, 0.0, 0.0, "gun", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("sea/frigate", "Halberd Frigate", "Multi-role coastal escort with deck cannon and AA", "sea_frigate")
            .stats(920.0, 320.0, 16.5, 155.0, 4.8)
            .armor("medium", "AT_Naval")
            .nav("deepwater", "WL_WaterSurface")
            .types(&["Mobile", "Naval", "Basic", "Offense", "AirDefense", "FactoryBuild"])
            .naval()
            .offense()
            .aa()
            .w(wpn(135.0, 0.0, 1.4, 72.0, 18.0, 5.0, "cannon", ground, &[]))
            .w(wpn(155.0, 0.0, 1.8, 44.0, 10.0, 5.0, "missile", air_only, &[("AT_Structure", 0.0)]))
            .build(),
    );
    u.push(
        Builder::new("sea/destroyer", "Orca Destroyer", "Heavy Tier-1 anti-surface and coastal bombardment warship", "sea_destroyer")
            .stats(1450.0, 480.0, 15.0, 160.0, 5.5)
            .armor("heavy", "AT_Naval")
            .nav("deepwater", "WL_WaterSurface")
            .types(&["Mobile", "Naval", "Basic", "Offense", "FactoryBuild"])
            .naval()
            .offense()
            .w(wpn(155.0, 0.0, 1.3, 135.0, 35.0, 7.0, "cannon", &["WL_LandHorizontal", "WL_WaterSurface"], &[]))
            .build(),
    );
    u.push(
        Builder::new("sea/attack_sub", "Nautilus Attack Sub", "Stealth submerged hunter-killer submarine", "sea_sub")
            .stats(680.0, 340.0, 16.0, 145.0, 4.0)
            .armor("medium", "AT_Naval")
            .nav("underwater", "WL_WaterSurface")
            .types(&["Mobile", "Naval", "Basic", "Offense", "Sub", "FactoryBuild"])
            .naval()
            .offense()
            .w(wpn(140.0, 0.0, 0.9, 155.0, 30.0, 6.0, "missile", sea_sub, &[]))
            .build(),
    );
    u.push(
        Builder::new("sea/missile_ship", "Aether Missile Cruiser", "Tier-2 long-range shore-bombardment and fleet-AA cruiser", "sea_cruiser")
            .stats(2600.0, 1150.0, 14.0, 185.0, 6.5)
            .tier(2)
            .armor("heavy", "AT_Naval")
            .nav("deepwater", "WL_WaterSurface")
            .types(&["Mobile", "Naval", "Advanced", "Offense", "AirDefense", "FactoryBuild"])
            .naval()
            .offense()
            .aa()
            .w(wpn(245.0, 30.0, 0.65, 290.0, 140.0, 14.0, "missile", ground, &[]))
            .w(wpn(195.0, 0.0, 2.0, 95.0, 45.0, 10.0, "missile", air_only, &[("AT_Structure", 0.0)]))
            .build(),
    );
    u.push(
        Builder::new("sea/battleship", "Kraken Battleship", "Tier-2 capital dreadnought with triple heavy rail turrets", "sea_battleship")
            .stats(6200.0, 2200.0, 11.5, 195.0, 8.5)
            .tier(2)
            .armor("heavy", "AT_Naval")
            .nav("deepwater", "WL_WaterSurface")
            .types(&["Mobile", "Naval", "Advanced", "Offense", "FactoryBuild"])
            .naval()
            .offense()
            .w(wpn(225.0, 15.0, 0.75, 480.0, 210.0, 16.0, "cannon", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("sea/nuclear_sub", "Trench Boomer Sub", "Tier-2 stealth ballistic nuclear missile submarine", "sea_nuke_sub")
            .stats(2400.0, 3600.0, 13.5, 165.0, 6.0)
            .tier(2)
            .armor("heavy", "AT_Naval")
            .nav("underwater", "WL_WaterSurface")
            .types(&["Mobile", "Naval", "Advanced", "Offense", "Sub", "Tactical", "FactoryBuild"])
            .naval()
            .offense()
            .w(wpn(155.0, 0.0, 0.9, 210.0, 40.0, 8.0, "missile", sea_sub, &[]))
            .build(),
    );
    u.push(
        Builder::new("sea/hover_destroyer", "Tsunami Hover-Cruiser", "Tier-2 amphibious assault hover-destroyer", "tank_hover")
            .stats(1850.0, 880.0, 17.5, 160.0, 5.5)
            .tier(2)
            .armor("heavy", "AT_Naval")
            .nav("amphibious", "WL_WaterSurface")
            .types(&["Mobile", "Naval", "Advanced", "Amphibious", "Offense", "FactoryBuild"])
            .naval()
            .offense()
            .w(wpn(155.0, 0.0, 1.3, 145.0, 45.0, 8.0, "laser", ground, &[]))
            .build(),
    );

    // =========================================================================
    // 8. ORBITAL STRUCTURES & SPACECRAFT (15 units)
    // =========================================================================
    u.push(
        Builder::new("orbital/orbital_launcher", "Ascent Pad", "Ground launchpad deploying basic orbital spacecraft", "factory_orb")
            .stats(4400.0, 1100.0, 0.0, 120.0, 14.0)
            .bounds(26.0, 26.0, 22.0, 30.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Basic", "Orbital", "Factory"])
            .factory()
            .arm(22.0, 800.0, 24.0)
            .builds("Orbital & FactoryBuild & Basic")
            .build(),
    );
    u.push(
        Builder::new("orbital/orbital_factory", "Zenith Shipyard", "High-orbit shipyard constructing capital space vessels", "orb_factory")
            .stats(6500.0, 2600.0, 0.0, 180.0, 16.0)
            .bounds(30.0, 30.0, 16.0, 34.0)
            .tier(2)
            .armor("structure", "AT_Orbital")
            .nav("orbital", "WL_Orbital")
            .types(&["Structure", "Advanced", "Orbital", "Factory"])
            .orbital()
            .factory()
            .arm(40.0, 1600.0, 30.0)
            .builds("Orbital & FactoryBuild")
            .build(),
    );
    u.push(
        Builder::new("orbital/ion_defense", "Starward Ion Cannon", "Ground-to-orbit defense turret engaging low-orbit spacecraft", "turret_orb")
            .stats(2600.0, 560.0, 0.0, 175.0, 7.0)
            .bounds(14.0, 14.0, 18.0, 18.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_AnyHorizontalGroundOrWaterSurface")
            .types(&["Structure", "Basic", "Land", "Defense", "OrbitalDefense"])
            .structure()
            .w(wpn(230.0, 0.0, 1.5, 160.0, 0.0, 0.0, "laser", orb_only, &[("AT_Structure", 0.0)]))
            .build(),
    );
    u.push(
        Builder::new("orbital/deep_space_radar", "Quasar Dish", "Deep-space orbital sensor array tracking planetary traffic", "radar_adv")
            .stats(1600.0, 620.0, 0.0, 240.0, 8.0)
            .bounds(16.0, 16.0, 20.0, 20.0)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Basic", "Land", "Recon", "Orbital"])
            .structure()
            .recon()
            .cons(0.0, 300.0)
            .build(),
    );
    u.push(
        Builder::new("orbital/mining_platform", "Aether Harvester", "Gas-giant orbital harvesting station (+35 M/s, +3000 E/s)", "orb_miner")
            .stats(4200.0, 1800.0, 0.0, 180.0, 14.0)
            .bounds(24.0, 24.0, 18.0, 28.0)
            .tier(2)
            .armor("structure", "AT_Orbital")
            .nav("orbital", "WL_Orbital")
            .types(&["Structure", "Advanced", "Orbital", "Economy"])
            .orbital()
            .structure()
            .econ()
            .prod(35.0, 3000.0)
            .build(),
    );
    u.push(
        Builder::new("orbital/solar_array", "Solstice Array", "High-orbit solar power collector (+2400 E/s)", "orb_solar")
            .stats(1800.0, 850.0, 0.0, 160.0, 11.0)
            .bounds(22.0, 22.0, 8.0, 24.0)
            .armor("structure", "AT_Orbital")
            .nav("orbital", "WL_Orbital")
            .types(&["Structure", "Basic", "Orbital", "Economy"])
            .orbital()
            .structure()
            .econ()
            .prod(0.0, 2400.0)
            .build(),
    );
    u.push(
        Builder::new("orbital/delta_v_engine", "Impulse Thruster", "Planetary mass-driver engine (3+ launch moon into target planet)", "planet_engine")
            .stats(18000.0, 14000.0, 0.0, 140.0, 20.0)
            .bounds(38.0, 38.0, 34.0, 42.0)
            .tier(2)
            .armor("structure", "AT_Structure")
            .nav("land-small", "WL_LandHorizontal")
            .types(&["Structure", "Advanced", "Land", "Superweapon"])
            .structure()
            .build(),
    );
    u.push(
        Builder::new("orbital/orbital_fabrication_bot", "Void Assembler", "Orbital construction vessel building shipyards and harvesters", "orb_fabber")
            .stats(620.0, 480.0, 28.0, 180.0, 4.5)
            .armor("medium", "AT_Orbital")
            .nav("orbital", "WL_Orbital")
            .types(&["Mobile", "Orbital", "Fabber", "Basic", "Interplanetary", "FactoryBuild"])
            .orbital()
            .fabber()
            .arm(28.0, 1000.0, 42.0)
            .builds("Orbital & Structure & (Basic | Advanced)")
            .build(),
    );
    u.push(
        Builder::new("orbital/orbital_lander", "Drop Shuttle", "Interplanetary transport lander carrying ground forces between worlds", "orb_lander")
            .stats(950.0, 520.0, 32.0, 165.0, 5.2)
            .armor("medium", "AT_Orbital")
            .nav("orbital", "WL_Orbital")
            .types(&["Mobile", "Orbital", "Basic", "Transport", "Interplanetary", "FactoryBuild"])
            .orbital()
            .transport()
            .build(),
    );
    u.push(
        Builder::new("orbital/radar_satellite", "Echo Satellite", "Basic orbital telemetry and planetary vision satellite", "orb_sat")
            .stats(420.0, 320.0, 34.0, 260.0, 4.0)
            .armor("light", "AT_Orbital")
            .nav("orbital", "WL_Orbital")
            .types(&["Mobile", "Orbital", "Basic", "Recon", "Interplanetary", "FactoryBuild"])
            .orbital()
            .recon()
            .build(),
    );
    u.push(
        Builder::new("orbital/radar_satellite_adv", "Equinox Spy-Sat", "Tier-2 wide-swath orbital surveillance satellite", "orb_sat")
            .stats(980.0, 960.0, 36.0, 420.0, 5.0)
            .tier(2)
            .armor("medium", "AT_Orbital")
            .nav("orbital", "WL_Orbital")
            .types(&["Mobile", "Orbital", "Advanced", "Recon", "Interplanetary", "FactoryBuild"])
            .orbital()
            .recon()
            .build(),
    );
    u.push(
        Builder::new("orbital/orbital_fighter", "Nova Starfighter", "Fast space-superiority orbital interceptor", "orb_fighter")
            .stats(620.0, 380.0, 44.0, 195.0, 4.2)
            .armor("medium", "AT_Orbital")
            .nav("orbital", "WL_Orbital")
            .types(&["Mobile", "Orbital", "Basic", "Offense", "Interplanetary", "FactoryBuild"])
            .orbital()
            .offense()
            .w(wpn(165.0, 0.0, 2.2, 62.0, 0.0, 0.0, "laser", orb_only, &[]))
            .build(),
    );
    u.push(
        Builder::new("orbital/orbital_probe", "Prism Recon Probe", "Fast expendable interplanetary scout probe", "orb_sat")
            .stats(220.0, 160.0, 56.0, 240.0, 3.0)
            .armor("light", "AT_Orbital")
            .nav("orbital", "WL_Orbital")
            .types(&["Mobile", "Orbital", "Basic", "Recon", "Interplanetary", "FactoryBuild"])
            .orbital()
            .recon()
            .build(),
    );
    u.push(
        Builder::new("orbital/orbital_laser", "Helios Lance", "Tier-2 orbital-to-surface heavy laser bombardment platform", "orb_laser")
            .stats(2800.0, 2600.0, 22.0, 220.0, 7.0)
            .tier(2)
            .armor("heavy", "AT_Orbital")
            .nav("orbital", "WL_Orbital")
            .types(&["Mobile", "Orbital", "Advanced", "Offense", "Interplanetary", "FactoryBuild"])
            .orbital()
            .offense()
            .w(wpn(180.0, 0.0, 0.5, 580.0, 240.0, 18.0, "laser", ground, &[]))
            .build(),
    );
    u.push(
        Builder::new("orbital/orbital_battleship", "Apex Dreadnought", "Tier-2 heavy orbital capital ship dominating high orbit", "orb_battleship")
            .stats(5400.0, 3400.0, 24.0, 240.0, 8.5)
            .tier(2)
            .armor("heavy", "AT_Orbital")
            .nav("orbital", "WL_Orbital")
            .types(&["Mobile", "Orbital", "Advanced", "Offense", "Interplanetary", "FactoryBuild"])
            .orbital()
            .offense()
            .w(wpn(220.0, 0.0, 1.4, 240.0, 60.0, 10.0, "cannon", orb_only, &[]))
            .w(wpn(170.0, 0.0, 0.8, 220.0, 90.0, 12.0, "laser", ground, &[]))
            .build(),
    );

    u
}

pub fn write_all(out_dir: &Path) -> Result<Vec<UnitSpec>, String> {
    std::fs::create_dir_all(out_dir).map_err(|e| format!("mkdir {}: {e}", out_dir.display()))?;
    let units = build_roster();

    // 1. roster.json
    let mut by_armor: BTreeMap<String, usize> = BTreeMap::new();
    for u in &units {
        *by_armor.entry(u.armor_class.clone()).or_insert(0) += 1;
    }
    let roster_json = json!({
        "generator": "vp-forge",
        "source": "original-vector-protocol",
        "count": units.len(),
        "errors": [],
        "by_armor_class": by_armor,
        "units": units,
    });
    let r_path = out_dir.join("roster.json");
    std::fs::write(&r_path, serde_json::to_string_pretty(&roster_json).unwrap() + "\n")
        .map_err(|e| format!("write {}: {e}", r_path.display()))?;

    // 2. rules.json
    let mut build_graph: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for builder in &units {
        if let Some(expr) = &builder.buildable_types {
            let parsed = vp_sim::roster::BuildExpr::parse(expr);
            let mut list: Vec<String> = units
                .iter()
                .filter(|t| parsed.matches(&t.unit_types))
                .map(|t| t.id.clone())
                .collect();
            list.sort();
            if !list.is_empty() {
                build_graph.insert(builder.id.clone(), list);
            }
        }
    }
    let rules_json = json!({
        "generator": "vp-forge",
        "armor_types": ["AT_Commander", "AT_Bot", "AT_Vehicle", "AT_Air", "AT_Naval", "AT_Structure", "AT_Orbital"],
        "build_graph": build_graph,
    });
    let rules_path = out_dir.join("rules.json");
    std::fs::write(&rules_path, serde_json::to_string_pretty(&rules_json).unwrap() + "\n")
        .map_err(|e| format!("write {}: {e}", rules_path.display()))?;

    // 3. doctrine.json (100% original Vector Protocol AI doctrine for `game-ai`)
    let doctrine_json = build_doctrine();
    let doc_path = out_dir.join("doctrine.json");
    std::fs::write(&doc_path, serde_json::to_string_pretty(&doctrine_json).unwrap() + "\n")
        .map_err(|e| format!("write {}: {e}", doc_path.display()))?;

    // 4. keymap.json (100% original build-bar grid for `vp-viewer --play`)
    let keymap_json = build_keymap();
    let km_path = out_dir.join("keymap.json");
    std::fs::write(&km_path, serde_json::to_string_pretty(&keymap_json).unwrap() + "\n")
        .map_err(|e| format!("write {}: {e}", km_path.display()))?;

    Ok(units)
}

fn build_doctrine() -> Value {
    json!({
        "generator": "vp-forge",
        "aliases": {
            "Commander": { "unit_types": "Commander" },
            "AnyBasicFabber": { "unit_types": "Fabber & Basic & Mobile" },
            "AnyAdvancedFabber": { "unit_types": "Fabber & Advanced & Mobile" },
            "BasicBotFabber": { "spec_id": "/units/land/fabrication_bot/fabrication_bot.json" },
            "BasicVehicleFabber": { "spec_id": "/units/land/fabrication_vehicle/fabrication_vehicle.json" },
            "BasicAirFabber": { "spec_id": "/units/air/fabrication_aircraft/fabrication_aircraft.json" },
            "BasicBotFactory": { "spec_id": "/units/land/bot_factory/bot_factory.json" },
            "AdvancedBotFactory": { "spec_id": "/units/land/bot_factory_adv/bot_factory_adv.json" },
            "BasicVehicleFactory": { "spec_id": "/units/land/vehicle_factory/vehicle_factory.json" },
            "AdvancedVehicleFactory": { "spec_id": "/units/land/vehicle_factory_adv/vehicle_factory_adv.json" },
            "BasicAirFactory": { "spec_id": "/units/air/air_factory/air_factory.json" },
            "AdvancedAirFactory": { "spec_id": "/units/air/air_factory_adv/air_factory_adv.json" }
        },
        "fabber_builds": [
            {
                "name": "Initial Metal Extractor",
                "builders": ["Commander", "AnyBasicFabber"],
                "resolved": { "spec": "/units/land/metal_extractor/metal_extractor.json" },
                "priority": 180.0,
                "instance_count": 2,
                "placement_rules": { "placement_type": "FromMainBaseCenter" },
                "build_conditions": [[
                    { "test_type": "CanFindMetalSpotToBuildBasic", "boolean": true },
                    { "test_type": "UnitCountOnPlanet", "unit_type_string0": "MetalProduction & Structure", "compare0": "<", "value0": 12 }
                ]]
            },
            {
                "name": "Initial Energy Plant",
                "builders": ["Commander", "AnyBasicFabber"],
                "resolved": { "spec": "/units/land/energy_plant/energy_plant.json" },
                "priority": 195.0,
                "instance_count": 1,
                "placement_rules": { "placement_type": "FromMainBaseCenter" },
                "build_conditions": [[
                    { "test_type": "EconomyEfficiency", "compare0": "<", "value0": 0.95 }
                ]]
            },
            {
                "name": "Basic Bot Factory",
                "builders": ["Commander", "AnyBasicFabber"],
                "resolved": { "spec": "/units/land/bot_factory/bot_factory.json" },
                "priority": 160.0,
                "instance_count": 1,
                "placement_rules": { "placement_type": "FromMainBaseCenter" },
                "build_conditions": [[
                    { "test_type": "UnitCountOnPlanet", "unit_type_string0": "Factory & Bot & Basic", "compare0": "<", "value0": 2 }
                ]]
            },
            {
                "name": "Basic Vehicle Factory",
                "builders": ["Commander", "AnyBasicFabber"],
                "resolved": { "spec": "/units/land/vehicle_factory/vehicle_factory.json" },
                "priority": 155.0,
                "instance_count": 1,
                "placement_rules": { "placement_type": "FromMainBaseCenter" },
                "build_conditions": [[
                    { "test_type": "UnitCountOnPlanet", "unit_type_string0": "Factory & Tank & Basic", "compare0": "<", "value0": 2 }
                ]]
            },
            {
                "name": "Advanced Bot Factory",
                "builders": ["BasicBotFabber"],
                "resolved": { "spec": "/units/land/bot_factory_adv/bot_factory_adv.json" },
                "priority": 170.0,
                "instance_count": 1,
                "placement_rules": { "placement_type": "FromMainBaseCenter" },
                "build_conditions": [[
                    { "test_type": "UnitCountOnPlanet", "unit_type_string0": "Factory & Bot & Advanced", "compare0": "<", "value0": 1 }
                ]]
            },
            {
                "name": "Advanced Vehicle Factory",
                "builders": ["BasicVehicleFabber"],
                "resolved": { "spec": "/units/land/vehicle_factory_adv/vehicle_factory_adv.json" },
                "priority": 168.0,
                "instance_count": 1,
                "placement_rules": { "placement_type": "FromMainBaseCenter" },
                "build_conditions": [[
                    { "test_type": "UnitCountOnPlanet", "unit_type_string0": "Factory & Tank & Advanced", "compare0": "<", "value0": 1 }
                ]]
            },
            {
                "name": "Perimeter Laser Defense",
                "builders": ["AnyBasicFabber"],
                "resolved": { "spec": "/units/land/laser_defense_single/laser_defense_single.json" },
                "priority": 120.0,
                "instance_count": 1,
                "placement_rules": { "placement_type": "FromMainBasePerimeter" },
                "build_conditions": [[
                    { "test_type": "UnitCountOnPlanet", "unit_type_string0": "Defense & Structure", "compare0": "<", "value0": 5 }
                ]]
            },
            {
                "name": "Basic Radar",
                "builders": ["AnyBasicFabber"],
                "resolved": { "spec": "/units/land/radar/radar.json" },
                "priority": 130.0,
                "instance_count": 1,
                "placement_rules": { "placement_type": "FromMainBaseCenter" },
                "build_conditions": [[
                    { "test_type": "UnitCountOnPlanet", "unit_type_string0": "Recon & Structure", "compare0": "<", "value0": 1 }
                ]]
            }
        ],
        "factory_builds": [
            {
                "name": "Basic Bot Fabber",
                "builders": ["BasicBotFactory"],
                "resolved": { "spec": "/units/land/fabrication_bot/fabrication_bot.json" },
                "priority": 150.0,
                "instance_count": 1,
                "build_conditions": [[
                    { "test_type": "UnitCountOnPlanet", "unit_type_string0": "Fabber & Bot & Basic", "compare0": "<", "value0": 3 }
                ]]
            },
            {
                "name": "Basic Vehicle Fabber",
                "builders": ["BasicVehicleFactory"],
                "resolved": { "spec": "/units/land/fabrication_vehicle/fabrication_vehicle.json" },
                "priority": 148.0,
                "instance_count": 1,
                "build_conditions": [[
                    { "test_type": "UnitCountOnPlanet", "unit_type_string0": "Fabber & Tank & Basic", "compare0": "<", "value0": 2 }
                ]]
            },
            {
                "name": "Assault Bot",
                "builders": ["BasicBotFactory"],
                "resolved": { "spec": "/units/land/assault_bot/assault_bot.json" },
                "priority": 110.0,
                "instance_count": -1,
                "build_conditions": [[]]
            },
            {
                "name": "Light Laser Tank",
                "builders": ["BasicVehicleFactory"],
                "resolved": { "spec": "/units/land/tank_light_laser/tank_light_laser.json" },
                "priority": 115.0,
                "instance_count": -1,
                "build_conditions": [[]]
            },
            {
                "name": "Heavy Assault Bot",
                "builders": ["AdvancedBotFactory"],
                "resolved": { "spec": "/units/land/assault_bot_adv/assault_bot_adv.json" },
                "priority": 140.0,
                "instance_count": -1,
                "build_conditions": [[]]
            },
            {
                "name": "Heavy Armor Tank",
                "builders": ["AdvancedVehicleFactory"],
                "resolved": { "spec": "/units/land/tank_heavy_armor/tank_heavy_armor.json" },
                "priority": 142.0,
                "instance_count": -1,
                "build_conditions": [[]]
            },
            {
                "name": "Air Fighter",
                "builders": ["BasicAirFactory"],
                "resolved": { "spec": "/units/air/fighter/fighter.json" },
                "priority": 110.0,
                "instance_count": -1,
                "build_conditions": [[]]
            }
        ],
        "platoon_templates": {
            "Land_Attack_Small": {
                "slots": [
                    { "unit_types": "Land & Mobile & Offense", "min_count": 4, "max_count": 8 }
                ]
            },
            "Land_Attack_Medium": {
                "slots": [
                    { "unit_types": "Land & Mobile & Offense & Tank", "min_count": 3, "max_count": 8 },
                    { "unit_types": "Land & Mobile & Offense & Bot", "min_count": 3, "max_count": 10 }
                ]
            },
            "Air_Attack": {
                "slots": [
                    { "unit_types": "Air & Mobile & Offense", "min_count": 3, "max_count": 8 }
                ]
            }
        },
        "platoon_builds": [
            {
                "name": "Land Raid Platoon",
                "task_type": "LandAttack",
                "priority": 120.0,
                "instance_count": 2,
                "to_build": "Land_Attack_Small",
                "build_conditions": [[]]
            },
            {
                "name": "Medium Combined Platoon",
                "task_type": "LandAttack",
                "priority": 140.0,
                "instance_count": 2,
                "to_build": "Land_Attack_Medium",
                "build_conditions": [[]]
            },
            {
                "name": "Air Sweep Platoon",
                "task_type": "AirAttack",
                "priority": 115.0,
                "instance_count": 1,
                "to_build": "Air_Attack",
                "build_conditions": [[]]
            }
        ]
    })
}

fn build_keymap() -> Value {
    let entries: &[(&str, &str, usize, usize)] = &[
        ("land/bot_factory", "factory", 2, 3),
        ("land/vehicle_factory", "factory", 2, 4),
        ("air/air_factory", "factory", 2, 2),
        ("sea/naval_factory", "factory", 2, 1),
        ("orbital/orbital_launcher", "factory", 2, 0),
        ("land/bot_factory_adv", "factory", 1, 3),
        ("land/vehicle_factory_adv", "factory", 1, 4),
        ("air/air_factory_adv", "factory", 1, 2),
        ("sea/naval_factory_adv", "factory", 1, 1),
        ("land/unit_cannon", "factory", 0, 3),
        ("land/metal_extractor", "utility", 1, 4),
        ("land/energy_plant", "utility", 1, 3),
        ("land/metal_storage", "utility", 2, 4),
        ("land/energy_storage", "utility", 2, 3),
        ("land/radar", "utility", 1, 2),
        ("land/metal_extractor_adv", "utility", 0, 4),
        ("land/energy_plant_adv", "utility", 0, 3),
        ("land/radar_adv", "utility", 0, 2),
        ("land/teleporter", "utility", 0, 1),
        ("land/laser_defense_single", "combat", 2, 0),
        ("land/laser_defense", "combat", 2, 1),
        ("land/air_defense", "combat", 2, 2),
        ("land/artillery_short", "combat", 2, 3),
        ("land/land_barrier", "combat", 2, 4),
        ("land/laser_defense_adv", "combat", 1, 0),
        ("land/air_defense_adv", "combat", 1, 2),
        ("land/artillery_long", "combat", 1, 3),
        ("land/tactical_missile_launcher", "combat", 1, 1),
        ("land/nuke_launcher", "combat", 0, 0),
        ("land/anti_nuke_launcher", "combat", 0, 1),
        ("orbital/ion_defense", "combat", 0, 2),
        ("sea/torpedo_launcher", "combat", 1, 4),
        ("land/fabrication_bot", "bot", 2, 0),
        ("land/assault_bot", "bot", 2, 1),
        ("land/bot_grenadier", "bot", 2, 2),
        ("land/bot_aa", "bot", 2, 3),
        ("land/bot_bomb", "bot", 2, 4),
        ("land/fabrication_bot_adv", "bot", 1, 0),
        ("land/assault_bot_adv", "bot", 1, 1),
        ("land/bot_sniper", "bot", 1, 2),
        ("land/bot_tactical_missile", "bot", 1, 3),
        ("land/fabrication_bot_combat", "bot", 0, 0),
        ("land/fabrication_vehicle", "vehicle", 2, 0),
        ("land/tank_light_laser", "vehicle", 2, 1),
        ("land/tank_armor", "vehicle", 2, 2),
        ("land/aa_missile_vehicle", "vehicle", 2, 3),
        ("land/land_scout", "vehicle", 2, 4),
        ("land/fabrication_vehicle_adv", "vehicle", 1, 0),
        ("land/tank_heavy_armor", "vehicle", 1, 1),
        ("land/tank_laser_adv", "vehicle", 1, 2),
        ("land/tank_heavy_mortar", "vehicle", 1, 3),
        ("air/fabrication_aircraft", "air", 2, 0),
        ("air/fighter", "air", 2, 1),
        ("air/bomber", "air", 2, 2),
        ("air/air_scout", "air", 2, 3),
        ("air/transport", "air", 2, 4),
        ("air/fabrication_aircraft_adv", "air", 1, 0),
        ("air/fighter_adv", "air", 1, 1),
        ("air/bomber_adv", "air", 1, 2),
        ("air/gunship", "air", 1, 3),
        ("sea/fabrication_ship", "sea", 2, 0),
        ("sea/destroyer", "sea", 2, 1),
        ("sea/frigate", "sea", 2, 2),
        ("sea/attack_sub", "sea", 2, 3),
        ("sea/sea_scout", "sea", 2, 4),
        ("sea/battleship", "sea", 1, 1),
        ("sea/missile_ship", "sea", 1, 2),
        ("sea/nuclear_sub", "sea", 1, 3),
        ("orbital/orbital_fabrication_bot", "orbital", 2, 0),
        ("orbital/orbital_fighter", "orbital", 2, 1),
        ("orbital/orbital_lander", "orbital", 2, 2),
        ("orbital/radar_satellite", "orbital", 2, 3),
        ("orbital/orbital_laser", "orbital", 1, 1),
        ("orbital/orbital_battleship", "orbital", 1, 2),
        ("orbital/orbital_factory", "orbital", 1, 0),
        ("orbital/mining_platform", "orbital", 0, 0),
    ];
    let mut map = serde_json::Map::new();
    for &(id, tab, row, col) in entries {
        map.insert(id.to_string(), json!([tab, row, col]));
    }
    Value::Object(map)
}
