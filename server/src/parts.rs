//! Pure derivation: opaque paperdoll body JSON -> MechSpec (stats, per-vessel
//! HP, budget legality). The client enforces paperdoll laws; the server only
//! walks and counts, so structural nonsense is simply rejected numerically.

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{ARMOR_MAX_PER_VESSEL, ARMOR_PLATE_COST, ARMOR_PLATE_HP, BUDGET, CORE_HP, ENERGY_BASE, ENERGY_CAP, ENERGY_PER_MODULE, FUEL_TANK_COST, FUEL_TANK_HP, HEAD_HP, PACK_HP, POWER_MODULE_COST, SHIELD_GEN_COST, SHIELD_GEN_HP, WEAPON_VESSEL_HP};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chassis {
    Biped,
    Quad,
    Tracked,
}

impl Chassis {
    pub fn leg_vessels(&self) -> &'static [&'static str] {
        match self {
            Chassis::Biped => &["leg-l", "leg-r"],
            Chassis::Quad => &["leg-fl", "leg-fr", "leg-bl", "leg-br"],
            Chassis::Tracked => &["treads"],
        }
    }

    pub fn cost(&self) -> i64 {
        match self {
            Chassis::Biped => 300,
            Chassis::Quad => 350,
            Chassis::Tracked => 350,
        }
    }

    pub fn leg_hp(&self) -> i64 {
        match self {
            Chassis::Biped => 150,
            Chassis::Quad => 100,
            Chassis::Tracked => 400,
        }
    }

    pub fn top_speed(&self) -> f64 {
        match self {
            Chassis::Biped => 14.0,
            Chassis::Quad => 10.0,
            Chassis::Tracked => 7.0,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Chassis::Biped => "biped",
            Chassis::Quad => "quad",
            Chassis::Tracked => "tracked",
        }
    }

    fn legs_alive(&self, alive: &BTreeSet<String>) -> usize {
        self.leg_vessels().iter().filter(|v| alive.contains(**v)).count()
    }

    /// Current top speed given the set of still-alive vessels.
    pub fn speed(&self, alive: &BTreeSet<String>) -> f64 {
        let legs = self.legs_alive(alive);
        match self {
            Chassis::Biped => match legs {
                2 => 14.0,
                1 => 7.0,
                _ => 1.5,
            },
            Chassis::Quad => {
                if legs == 0 { 1.5 } else { 10.0 * legs as f64 / 4.0 }
            }
            Chassis::Tracked => {
                // destroyed treads crawl instead of bricking the mech
                if legs == 0 { 1.0 } else { 7.0 }
            }
        }
    }

    pub fn dash_allowed(&self, alive: &BTreeSet<String>) -> bool {
        match self {
            Chassis::Biped => self.legs_alive(alive) == 2,
            Chassis::Quad => self.legs_alive(alive) == 4,
            Chassis::Tracked => false,
        }
    }

    /// Shift-dash impulse: bipeds dash hard, quads dash softer, treads don't.
    pub fn dash_impulse(&self) -> f64 {
        match self {
            Chassis::Biped => crate::model::DASH_IMPULSE,
            Chassis::Quad => 22.0,
            Chassis::Tracked => 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeaponKind {
    Mg,
    Cannon,
    Rocket,
    Blade,
    Burst,
    Laser,
    Smg,
    Aegis,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeaponClass {
    /// Consumes ammo; dry weapons click.
    Ballistic,
    /// Draws the shared battery.
    Energy,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectileStats {
    pub speed: f64,
    pub splash_radius: f64,
    pub splash_damage: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponStats {
    pub damage: i64,
    pub refire_ms: u64,
    pub projectile: Option<ProjectileStats>,
}

impl WeaponKind {
    pub fn from_str(s: &str) -> Option<WeaponKind> {
        match s {
            "mg" => Some(WeaponKind::Mg),
            "cannon" => Some(WeaponKind::Cannon),
            "rocket" => Some(WeaponKind::Rocket),
            "blade" => Some(WeaponKind::Blade),
            "burst" => Some(WeaponKind::Burst),
            "laser" => Some(WeaponKind::Laser),
            "smg" => Some(WeaponKind::Smg),
            "aegis" => Some(WeaponKind::Aegis),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            WeaponKind::Mg => "mg",
            WeaponKind::Cannon => "cannon",
            WeaponKind::Rocket => "rocket",
            WeaponKind::Blade => "blade",
            WeaponKind::Burst => "burst",
            WeaponKind::Laser => "laser",
            WeaponKind::Smg => "smg",
            WeaponKind::Aegis => "aegis",
        }
    }

    pub fn cost(&self) -> i64 {
        match self {
            WeaponKind::Mg => 150,
            WeaponKind::Cannon => 250,
            WeaponKind::Rocket => 300,
            WeaponKind::Blade => 250,
            WeaponKind::Burst => 200,
            WeaponKind::Laser => 350,
            WeaponKind::Smg => 150,
            WeaponKind::Aegis => 300,
        }
    }

    pub fn class(&self) -> WeaponClass {
        match self {
            WeaponKind::Blade | WeaponKind::Laser | WeaponKind::Aegis => WeaponClass::Energy,
            _ => WeaponClass::Ballistic,
        }
    }

    /// Magazine size for ballistic weapons; None for energy weapons.
    pub fn ammo_max(&self) -> Option<i64> {
        match self {
            WeaponKind::Mg => Some(300),
            WeaponKind::Smg => Some(400),
            WeaponKind::Burst => Some(90),
            WeaponKind::Cannon => Some(30),
            WeaponKind::Rocket => Some(12),
            _ => None,
        }
    }

    pub fn stats(&self) -> WeaponStats {
        match self {
            WeaponKind::Mg => WeaponStats { damage: 8, refire_ms: 100, projectile: None },
            WeaponKind::Cannon => WeaponStats { damage: 60, refire_ms: 1200, projectile: None },
            WeaponKind::Rocket => WeaponStats {
                damage: 50,
                refire_ms: 1500,
                projectile: Some(ProjectileStats { speed: 30.0, splash_radius: 6.0, splash_damage: 25 }),
            },
            WeaponKind::Blade => WeaponStats { damage: 80, refire_ms: 800, projectile: None },
            // burst: 3 slugs per trigger pull, each a real projectile —
            // shotgun-flavored brawler (42/volley up close, wide spread)
            WeaponKind::Burst => WeaponStats {
                damage: 14,
                refire_ms: 500,
                projectile: Some(ProjectileStats { speed: 60.0, splash_radius: 0.0, splash_damage: 0 }),
            },
            // laser damage is charge-scaled in the sim; this is the floor
            WeaponKind::Laser => WeaponStats { damage: 20, refire_ms: 500, projectile: None },
            WeaponKind::Smg => WeaponStats { damage: 4, refire_ms: 60, projectile: None },
            WeaponKind::Aegis => WeaponStats { damage: 0, refire_ms: 6000, projectile: None },
        }
    }
}

pub const ARM_SLOTS: [&str; 2] = ["arm-l", "arm-r"];

#[derive(Debug, Clone)]
pub struct MechSpec {
    pub chassis: Chassis,
    pub cost: i64,
    pub vessel_hp: BTreeMap<String, i64>,
    /// Positional: slot 0 = arm-l, slot 1 = arm-r. Fixed so client fire
    /// slots always agree with the server, whatever is equipped.
    pub weapons: [Option<WeaponKind>; 2],
    /// Armor plates per vessel — tracked so destroyed vessels drop them.
    pub armor: BTreeMap<String, u32>,
    /// Battery capacity from base + power/battery modules in the core.
    pub energy_max: f64,
    /// Garage power modules slow the mech down (they are heavy).
    pub power_modules: u32,
}

pub fn derive_spec(body: &serde_json::Value) -> Result<MechSpec, String> {
    let vessels = body
        .get("vessels")
        .and_then(|v| v.as_object())
        .ok_or("body has no vessels")?;
    if !vessels.contains_key("core") {
        return Err("body has no core vessel".to_string());
    }

    // chassis is inferred from which locomotion vessels exist
    let has = |n: &str| vessels.contains_key(n);
    let chassis = if has("treads") {
        Chassis::Tracked
    } else if has("leg-fl") || has("leg-fr") || has("leg-bl") || has("leg-br") {
        Chassis::Quad
    } else if has("leg-l") || has("leg-r") {
        Chassis::Biped
    } else {
        return Err("body has no locomotion vessels".to_string());
    };

    // every deployable frame must carry its soft precision targets — a body
    // that omits them would dodge blinding (head) and grounding (pack)
    if !has("head") {
        return Err("body has no head vessel (sensor head is mandatory)".to_string());
    }
    if !has("pack") {
        return Err("body has no pack vessel (thruster pack is mandatory)".to_string());
    }
    // every mech is crewed: the core must contain a crew element whose
    // EMBEDDED BODY (paperdoll ContainedElement.body) carries a pilot vessel.
    // Free of charge — a pilot is not equipment.
    let crewed = vessels
        .get("core")
        .and_then(|c| c.get("contains"))
        .and_then(|c| c.as_array())
        .is_some_and(|els| {
            els.iter().any(|el| {
                el.get("kind").and_then(|k| k.as_str()) == Some("crew")
                    && el
                        .get("body")
                        .and_then(|b| b.get("vessels"))
                        .and_then(|v| v.as_object())
                        .is_some_and(|v| v.contains_key("pilot"))
            })
        });
    if !crewed {
        return Err("core carries no crew element with an embedded pilot body".to_string());
    }

    let mut vessel_hp: BTreeMap<String, i64> = BTreeMap::new();
    let mut weapons: [Option<WeaponKind>; 2] = [None, None];
    let mut armor_map: BTreeMap<String, u32> = BTreeMap::new();
    let mut power_modules: u32 = 0;
    let mut battery_modules: u32 = 0;
    let mut cost = chassis.cost();

    for (name, vessel) in vessels {
        // structural hubs exist only to satisfy paperdoll's 4-port-per-vessel
        // limit; they carry no HP and are not hit targets
        if name == "hips" || name == "rear" {
            continue;
        }
        let base = if name == "core" {
            CORE_HP
        } else if name == "head" {
            HEAD_HP
        } else if name == "pack" {
            PACK_HP
        } else if name == "shield-gen" {
            cost += SHIELD_GEN_COST;
            SHIELD_GEN_HP
        } else if name == "fuel-tank" {
            cost += FUEL_TANK_COST;
            FUEL_TANK_HP
        } else if chassis.leg_vessels().contains(&name.as_str()) {
            chassis.leg_hp()
        } else {
            // any other vessel is a weapon arm; it must carry exactly one weapon
            WEAPON_VESSEL_HP
        };

        let mut armor = 0usize;
        let mut vessel_weapon: Option<WeaponKind> = None;
        if let Some(contains) = vessel.get("contains").and_then(|c| c.as_array()) {
            for el in contains {
                match el.get("kind").and_then(|k| k.as_str()) {
                    Some("module") => match el.get("type").and_then(|t| t.as_str()) {
                        Some("power") => power_modules += 1,
                        Some("battery") => battery_modules += 1,
                        _ => {}
                    },
                    Some("armor") => armor += 1,
                    Some("weapon") => {
                        let kind = el
                            .get("type")
                            .and_then(|t| t.as_str())
                            .and_then(WeaponKind::from_str)
                            .ok_or_else(|| format!("unknown weapon in {name}"))?;
                        if vessel_weapon.replace(kind).is_some() {
                            return Err(format!("vessel {name} carries more than one weapon"));
                        }
                    }
                    _ => {}
                }
            }
        }
        if armor > ARMOR_MAX_PER_VESSEL {
            return Err(format!("vessel {name} exceeds {ARMOR_MAX_PER_VESSEL} armor plates"));
        }
        cost += armor as i64 * ARMOR_PLATE_COST;
        vessel_hp.insert(name.clone(), base + armor as i64 * ARMOR_PLATE_HP);
        if armor > 0 {
            armor_map.insert(name.clone(), armor as u32);
        }
        if let Some(kind) = vessel_weapon {
            let Some(slot) = ARM_SLOTS.iter().position(|a| a == name) else {
                return Err(format!("weapon outside an arm hardpoint: {name}"));
            };
            cost += kind.cost();
            weapons[slot] = Some(kind);
        }
    }

    if power_modules > 2 {
        return Err("more than 2 power modules".to_string());
    }
    cost += power_modules as i64 * POWER_MODULE_COST;
    if cost > BUDGET {
        return Err(format!("build costs {cost}, budget is {BUDGET}"));
    }
    let energy_max =
        (ENERGY_BASE + (power_modules + battery_modules) as f64 * ENERGY_PER_MODULE).min(ENERGY_CAP);

    Ok(MechSpec { chassis, cost, vessel_hp, weapons, armor: armor_map, energy_max, power_modules })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    /// The standard crew element: a pilot with an embedded life-support
    /// body — mirrors the client's buildMech exactly.
    pub fn crew_element() -> serde_json::Value {
        json!({
            "kind": "crew", "type": "pilot", "id": "pilot",
            "body": {
                "root": "pilot",
                "vessels": {
                    "pilot": {"ports": {"bottom": {"vessel": "life-support", "side": "top"}}},
                    "life-support": {"ports": {"top": {"vessel": "pilot", "side": "bottom"}}}
                }
            }
        })
    }

    pub fn body(chassis: &str, weapons: &[&str], armor: &[(&str, usize)]) -> serde_json::Value {
        let mut vessels = serde_json::Map::new();
        let mut core_ports = serde_json::Map::new();
        let leg_names: Vec<&str> = match chassis {
            "biped" => vec!["leg-l", "leg-r"],
            "quad" => vec!["leg-fl", "leg-fr", "leg-bl", "leg-br"],
            "tracked" => vec!["treads"],
            _ => vec![],
        };
        let armor_of = |v: &str| -> Vec<serde_json::Value> {
            let n = armor.iter().find(|(av, _)| *av == v).map(|(_, n)| *n).unwrap_or(0);
            (0..n).map(|i| json!({"kind":"armor","type":"plate","id":format!("{v}-plate-{i}")})).collect()
        };
        for (i, leg) in leg_names.iter().enumerate() {
            core_ports.insert(format!("mount-leg-{i}"), json!({"vessel": leg, "side": "top"}));
            vessels.insert(leg.to_string(), json!({
                "ports": {"top": {"vessel": "core", "side": format!("mount-leg-{i}")}},
                "contains": armor_of(leg)
            }));
        }
        for (i, w) in weapons.iter().enumerate() {
            let arm = if i == 0 { "arm-l" } else { "arm-r" };
            core_ports.insert(format!("mount-{arm}"), json!({"vessel": arm, "side": "in"}));
            vessels.insert(arm.to_string(), json!({
                "ports": {"in": {"vessel": "core", "side": format!("mount-{arm}")}},
                "contains": [{"kind":"weapon","type": w, "id": format!("{arm}-{w}")}]
            }));
        }
        let mut core_contains = armor_of("core");
        core_contains.push(crew_element());
        vessels.insert("core".to_string(), json!({"ports": core_ports, "contains": core_contains}));
        // head + pack are mandatory (derive_spec rejects bodies without them)
        vessels.entry("head".to_string()).or_insert(json!({}));
        vessels.entry("pack".to_string()).or_insert(json!({}));
        json!({"root": "core", "vessels": vessels})
    }

    #[test]
    fn biped_spec_derives() {
        let spec = derive_spec(&body("biped", &["mg", "cannon"], &[])).unwrap();
        assert_eq!(spec.chassis, Chassis::Biped);
        assert_eq!(spec.cost, 300 + 150 + 250);
        assert_eq!(spec.vessel_hp["core"], 300);
        assert_eq!(spec.vessel_hp["leg-l"], 150);
        assert_eq!(spec.vessel_hp["leg-r"], 150);
        assert_eq!(spec.vessel_hp["arm-l"], 100);
        assert_eq!(spec.weapons, [Some(WeaponKind::Mg), Some(WeaponKind::Cannon)]);
    }

    #[test]
    fn quad_and_tracked_specs() {
        let q = derive_spec(&body("quad", &["rocket"], &[])).unwrap();
        assert_eq!(q.chassis, Chassis::Quad);
        assert_eq!(q.cost, 350 + 300);
        assert_eq!(q.vessel_hp["leg-fl"], 100);
        assert_eq!(q.vessel_hp.len(), 8); // core + 4 legs + arm-l + head + pack

        let t = derive_spec(&body("tracked", &[], &[])).unwrap();
        assert_eq!(t.chassis, Chassis::Tracked);
        assert_eq!(t.vessel_hp["treads"], 400);
    }

    #[test]
    fn armor_adds_hp_and_cost() {
        let spec = derive_spec(&body("biped", &["mg"], &[("core", 2), ("leg-l", 1)])).unwrap();
        assert_eq!(spec.vessel_hp["core"], 300 + 100);
        assert_eq!(spec.vessel_hp["leg-l"], 150 + 50);
        assert_eq!(spec.cost, 300 + 150 + 3 * 50);
    }

    #[test]
    fn rejects_bad_builds() {
        // over budget: quad + 2 rockets + 2 armor = 350+600+100 = 1050
        assert!(derive_spec(&body("quad", &["rocket", "rocket"], &[("core", 2)])).is_err());
        // exactly at budget is fine: quad + 2 rockets + 1 armor = 1000
        assert!(derive_spec(&body("quad", &["rocket", "rocket"], &[("core", 1)])).is_ok());
        // no locomotion
        assert!(derive_spec(&serde_json::json!({"root":"core","vessels":{"core":{}}})).is_err());
        // too much armor on one vessel
        assert!(derive_spec(&body("biped", &[], &[("core", 5)])).is_err());
        // garbage
        assert!(derive_spec(&serde_json::json!(null)).is_err());
        assert!(derive_spec(&serde_json::json!({"vessels": 3})).is_err());
    }

    #[test]
    fn structural_hubs_carry_no_hp() {
        let mut b = body("biped", &["mg"], &[]);
        b["vessels"]["hips"] = json!({});
        b["vessels"]["rear"] = json!({});
        let spec = derive_spec(&b).unwrap();
        assert!(!spec.vessel_hp.contains_key("hips"));
        assert!(!spec.vessel_hp.contains_key("rear"));
    }

    #[test]
    fn rejects_weapons_outside_arm_hardpoints() {
        let mut b = body("biped", &["mg", "mg"], &[]);
        b["vessels"]["arm-x"] = json!({"contains": [{"kind":"weapon","type":"mg","id":"x"}]});
        assert!(derive_spec(&b).is_err());
    }

    #[test]
    fn right_arm_only_lands_in_slot_one() {
        // regression: a lone right-arm weapon must be slot 1, matching the client
        let mut b = body("biped", &[], &[]);
        b["vessels"]["arm-r"] = json!({"contains": [{"kind":"weapon","type":"cannon","id":"c"}]});
        let spec = derive_spec(&b).unwrap();
        assert_eq!(spec.weapons, [None, Some(WeaponKind::Cannon)]);
    }

    #[test]
    fn head_and_pack_get_their_own_hp() {
        let spec = derive_spec(&body("biped", &["mg"], &[])).unwrap();
        assert_eq!(spec.vessel_hp["head"], 80);
        assert_eq!(spec.vessel_hp["pack"], 100);
    }

    #[test]
    fn bodies_missing_head_or_pack_are_rejected() {
        let mut no_head = body("biped", &["mg"], &[]);
        no_head["vessels"].as_object_mut().unwrap().remove("head");
        let err = derive_spec(&no_head).unwrap_err();
        assert!(err.contains("head"), "{err}");
        let mut no_pack = body("biped", &["mg"], &[]);
        no_pack["vessels"].as_object_mut().unwrap().remove("pack");
        let err = derive_spec(&no_pack).unwrap_err();
        assert!(err.contains("pack"), "{err}");
    }

    #[test]
    fn armor_map_tracks_plates_per_vessel() {
        let spec = derive_spec(&body("biped", &[], &[("core", 2), ("leg-l", 1)])).unwrap();
        assert_eq!(spec.armor.get("core"), Some(&2));
        assert_eq!(spec.armor.get("leg-l"), Some(&1));
        assert_eq!(spec.armor.get("leg-r"), None);
    }

    #[test]
    fn speed_degrades_per_chassis() {
        let alive_all = |names: &[&str]| names.iter().map(|s| s.to_string()).collect::<std::collections::BTreeSet<_>>();
        // biped
        assert_eq!(Chassis::Biped.speed(&alive_all(&["leg-l", "leg-r"])), 14.0);
        assert_eq!(Chassis::Biped.speed(&alive_all(&["leg-l"])), 7.0);
        assert_eq!(Chassis::Biped.speed(&alive_all(&[])), 1.5);
        assert!(Chassis::Biped.dash_allowed(&alive_all(&["leg-l", "leg-r"])));
        assert!(!Chassis::Biped.dash_allowed(&alive_all(&["leg-l"])));
        // quad
        assert_eq!(Chassis::Quad.speed(&alive_all(&["leg-fl", "leg-fr", "leg-bl", "leg-br"])), 10.0);
        assert_eq!(Chassis::Quad.speed(&alive_all(&["leg-fl", "leg-fr"])), 5.0);
        assert_eq!(Chassis::Quad.speed(&alive_all(&[])), 1.5);
        assert!(Chassis::Quad.dash_allowed(&alive_all(&["leg-fl", "leg-fr", "leg-bl", "leg-br"])));
        // tracked: destroyed treads crawl at 1.0 instead of freezing
        assert_eq!(Chassis::Tracked.speed(&alive_all(&["treads"])), 7.0);
        assert_eq!(Chassis::Tracked.speed(&alive_all(&[])), 1.0);
    }

    #[test]
    fn dash_per_chassis() {
        let alive_all = |names: &[&str]| names.iter().map(|s| s.to_string()).collect::<std::collections::BTreeSet<_>>();
        let quad_legs = alive_all(&["leg-fl", "leg-fr", "leg-bl", "leg-br"]);
        assert!(Chassis::Quad.dash_allowed(&quad_legs), "intact quads can dash");
        assert!(!Chassis::Quad.dash_allowed(&alive_all(&["leg-fl", "leg-fr", "leg-bl"])));
        assert_eq!(Chassis::Quad.dash_impulse(), 22.0);
        assert_eq!(Chassis::Biped.dash_impulse(), 30.0);
        assert!(!Chassis::Tracked.dash_allowed(&alive_all(&["treads"])));
        assert_eq!(Chassis::Tracked.dash_impulse(), 0.0);
    }

    #[test]
    fn shield_gen_and_fuel_tank_get_hp_and_cost() {
        let mut b = body("biped", &["mg"], &[]);
        b["vessels"]["pack"] = json!({"ports": {
            "left": {"vessel": "shield-gen", "side": "right"},
            "top": {"vessel": "fuel-tank", "side": "bottom"}
        }});
        b["vessels"]["shield-gen"] = json!({"ports": {"right": {"vessel": "pack", "side": "left"}}});
        b["vessels"]["fuel-tank"] = json!({"ports": {"bottom": {"vessel": "pack", "side": "top"}}});
        let spec = derive_spec(&b).unwrap();
        assert_eq!(spec.vessel_hp["shield-gen"], 80);
        assert_eq!(spec.vessel_hp["fuel-tank"], 120);
        // biped 300 + mg 150 + shield-gen 250 + fuel-tank 150 = 850
        assert_eq!(spec.cost, 850);
        // both together with heavier gear can bust the budget
        let mut over = body("biped", &["laser", "rocket"], &[]);
        over["vessels"]["shield-gen"] = json!({});
        assert!(derive_spec(&over).is_err(), "300+350+300+250 = 1200 > 1000");
    }

    #[test]
    fn uncrewed_bodies_are_rejected() {
        // strip the crew element out of an otherwise legal body
        let mut b = body("biped", &["mg"], &[]);
        let contains = b["vessels"]["core"]["contains"].as_array().unwrap().clone();
        let stripped: Vec<serde_json::Value> = contains
            .into_iter()
            .filter(|el| el.get("kind").and_then(|k| k.as_str()) != Some("crew"))
            .collect();
        b["vessels"]["core"]["contains"] = json!(stripped);
        let err = derive_spec(&b).unwrap_err();
        assert!(err.contains("crew"), "{err}");
        // a crew element WITHOUT an embedded pilot body is not enough
        let mut b2 = body("biped", &["mg"], &[]);
        b2["vessels"]["core"]["contains"] = json!([{"kind": "crew", "type": "pilot", "id": "pilot"}]);
        assert!(derive_spec(&b2).is_err());
        // and the pilot rides for free: crew adds no cost
        let spec = derive_spec(&body("biped", &[], &[])).unwrap();
        assert_eq!(spec.cost, 300);
    }

    #[test]
    fn weapon_stats_table() {
        assert_eq!(WeaponKind::Mg.stats(), WeaponStats { damage: 8, refire_ms: 100, projectile: None });
        assert_eq!(WeaponKind::Cannon.stats(), WeaponStats { damage: 60, refire_ms: 1200, projectile: None });
        let r = WeaponKind::Rocket.stats();
        assert_eq!((r.damage, r.refire_ms), (50, 1500));
        assert_eq!(r.projectile, Some(ProjectileStats { speed: 30.0, splash_radius: 6.0, splash_damage: 25 }));
    }
}
