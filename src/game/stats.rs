//! Immutable ruleset. Parse decimal JSON directly into fixed point, never f64.
use super::{
    Attack, BuildingTask, BuildingType, Collider, Health, KineticBody, Mass, Position,
    PreviousPosition, Ranged, Resistance, Rotation, Tasks, TeamMember, Thrust, Unit, UnitKind,
    Velocity, VisionRange, Weapons, Worker,
};
use crate::{s, sim_math::*};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

#[derive(Debug, Clone)]
pub struct MovementStats {
    pub radius: SimScalar,
    pub speed: SimScalar,
    pub mass: SimScalar,
    pub resistance: SimScalar,
    pub formation_rank: u8,
    pub worker: bool,
    pub speed_research_multiplier: SimScalar,
}

#[derive(Debug, Clone)]
pub struct BuildingStats {
    pub footprint: i32,
    pub cost: u32,
    pub time: u32,
    pub rally: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbilityAction {
    Spawn(UnitKind),
    Technology(String),
    Upgrade(UnitKind),
}

#[derive(Debug, Clone)]
pub struct AbilityStats {
    pub id: BuildingTask,
    pub ui_slot: u8,
    pub priority: i32,
    pub requires: Vec<String>,
    pub time: u32,
    pub cost: u32,
    pub ore_cost: u32,
    pub action: AbilityAction,
}

#[derive(Debug, Clone)]
pub struct UnitStats {
    pub id: UnitKind,
    pub name: String,
    pub display_name: String,
    pub hp: SimScalar,
    pub armor: SimScalar,
    pub vision: SimScalar,
    pub movement: Option<MovementStats>,
    pub building: Option<BuildingStats>,
    pub weapons: Weapons,
    pub direct_attack: Option<Attack>,
    pub abilities: Vec<AbilityStats>,
}

impl UnitStats {
    /// Resolve slot conflicts after the caller applies contextual eligibility.
    pub fn visible_abilities(
        &self,
        mut eligible: impl FnMut(&AbilityStats) -> bool,
    ) -> Vec<BuildingTask> {
        let mut slots = BTreeMap::new();
        for a in &self.abilities {
            if !eligible(a) {
                continue;
            }
            let candidate = (a.priority, std::cmp::Reverse(a.id));
            if slots.get(&a.ui_slot).is_none_or(|old| candidate > *old) {
                slots.insert(a.ui_slot, candidate);
            }
        }
        slots.into_values().map(|(_, id)| id.0).collect()
    }

    pub(super) fn mobile_builder(&self, pos: SimVec2, team: TeamMember) -> hecs::EntityBuilder {
        let movement = self.movement.as_ref().expect("mobile stats");
        let drag = movement.resistance * movement.mass;
        let mut builder = hecs::EntityBuilder::new();
        builder.add_bundle((
            Unit,
            self.id,
            VisionRange(self.vision),
            Collider {
                radius: movement.radius,
            },
            Tasks::default(),
            Rotation::default(),
            Thrust(drag * movement.speed),
            Resistance(drag),
            team,
            Health::armored(self.hp, self.armor),
            self.weapons,
        ));
        builder.add_bundle(KineticBody {
            c_position: Position(pos),
            p_position: PreviousPosition(pos),
            c_velocity: Velocity::default(),
            mass: Mass(movement.mass),
        });
        if movement.worker {
            builder.add(Worker::default());
        }
        if !self.abilities.is_empty() {
            builder.add(super::Production::default());
        }
        builder
    }
    pub(super) fn building_builder(
        &self,
        kind: super::BuildingKind,
        team: hecs::Entity,
        min: SimVec2,
        construction: u32,
    ) -> hecs::EntityBuilder {
        let config = self.building.as_ref().expect("building stats");
        let mut builder = hecs::EntityBuilder::new();
        builder.add_bundle((
            super::Building { kind },
            self.id,
            Health::armored(self.hp, self.armor),
            TeamMember(team),
            super::Footprint {
                min,
                size: crate::map::TILE_SIZE * SimScalar::strict_from_num(config.footprint),
            },
            super::Construction(construction),
        ));
        if !self.abilities.is_empty() {
            builder.add(super::Production::default());
        }
        if config.rally {
            builder.add(super::RallyPoint::default());
        }
        if self.direct_attack.is_some() {
            builder.add(super::building::TowerCooldown::default());
        }
        builder
    }
}

pub struct StatsRegistry {
    units: BTreeMap<UnitKind, UnitStats>,
    abilities: BTreeMap<BuildingTask, (UnitKind, usize)>,
    pub fingerprint: u64,
}

type Result<T> = std::result::Result<T, String>;
fn req<'a>(v: &'a Value, key: &str) -> Result<&'a Value> {
    v.get(key).ok_or_else(|| format!("missing {key}"))
}
fn string(v: &Value) -> Result<&str> {
    v.as_str().ok_or_else(|| "expected string".into())
}
fn unsigned(v: &Value) -> Result<u32> {
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| "expected u32".into())
}
fn scalar(v: &Value) -> Result<SimScalar> {
    let n = if let Some(n) = v.as_number() {
        n.to_string()
    } else {
        string(v)?.to_owned()
    };
    n.parse()
        .map_err(|_| format!("invalid fixed-point decimal {n}"))
}
fn num(v: &Value, k: &str) -> Result<u32> {
    unsigned(req(v, k)?)
}
fn fixed(v: &Value, k: &str) -> Result<SimScalar> {
    scalar(req(v, k)?)
}
fn positive(v: &Value, k: &str) -> Result<SimScalar> {
    let n = fixed(v, k)?;
    if n <= s!(0) || n > WORLD_LIMIT {
        return Err(format!("{k} outside positive world range"));
    }
    Ok(n)
}
fn flag(v: &Value, k: &str, default: bool) -> Result<bool> {
    v.get(k).map_or(Ok(default), |b| {
        b.as_bool().ok_or_else(|| format!("invalid {k}"))
    })
}
fn array<'a>(v: &'a Value, k: &str) -> Result<&'a [Value]> {
    v.get(k).map_or(Ok(&[]), |a| {
        a.as_array()
            .map(Vec::as_slice)
            .ok_or_else(|| format!("invalid {k}"))
    })
}
fn attack(v: &Value) -> Result<Attack> {
    let range = req(v, "range")?;
    let a = Attack {
        damage: positive(v, "damage")?,
        reload: num(v, "reload")?,
        min_range: fixed(range, "min")?,
        range: positive(range, "max")?,
    };
    if a.reload == 0 || a.min_range < s!(0) || a.min_range > a.range {
        return Err("invalid attack range or reload".into());
    }
    Ok(a)
}

impl StatsRegistry {
    pub fn from_json(json: &str) -> Result<Self> {
        let root: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let rows = root
            .as_array()
            .ok_or("expected array of unit definitions")?;
        let mut names = BTreeMap::new();
        let mut ids = BTreeSet::new();
        for row in rows {
            let id = UnitKind(u8::try_from(num(row, "id")?).map_err(|_| "unit id exceeds 255")?);
            let name = string(req(row, "name")?)?;
            if name.is_empty() || !ids.insert(id) || names.insert(name, id).is_some() {
                return Err(format!("duplicate or empty unit id/name: {name}"));
            }
        }
        let mut units = BTreeMap::new();
        let mut abilities = BTreeMap::new();
        for row in rows {
            let name = string(req(row, "name")?)?;
            let id = names[name];
            let movement = row
                .get("movement")
                .map(|m| -> Result<_> {
                    Ok(MovementStats {
                        radius: positive(m, "radius")?,
                        speed: positive(m, "speed")?,
                        mass: positive(m, "mass")?,
                        resistance: positive(m, "resistance")?,
                        formation_rank: u8::try_from(num(m, "formation_rank")?)
                            .map_err(|_| "formation rank exceeds 255")?,
                        worker: flag(m, "worker", false)?,
                        speed_research_multiplier: m
                            .get("speed_research_multiplier")
                            .map_or(Ok(s!(1)), scalar)?,
                    })
                })
                .transpose()?;
            if let Some(m) = &movement {
                if m.radius > s!(4)
                    || m.speed > s!(400)
                    || m.mass > s!(100)
                    || m.resistance > s!(100)
                    || m.speed_research_multiplier < s!(1)
                    || m.speed_research_multiplier > s!(4)
                {
                    return Err(format!("{name}: movement outside supported bounds"));
                }
            }
            let building = row
                .get("building")
                .map(|b| -> Result<_> {
                    let footprint =
                        i32::try_from(num(b, "footprint")?).map_err(|_| "invalid footprint")?;
                    if !(1..=64).contains(&footprint) {
                        return Err("invalid footprint".into());
                    }
                    Ok(BuildingStats {
                        footprint,
                        cost: num(b, "cost")?,
                        time: num(b, "time")?,
                        rally: flag(b, "rally", false)?,
                    })
                })
                .transpose()?;
            if building.is_some() && !(6..=9).contains(&id.0) {
                return Err(format!("{name}: unsupported building role ID"));
            }
            if movement.is_some() == building.is_some() {
                return Err(format!(
                    "{name}: exactly one of movement or building is required"
                ));
            }
            let mut weapons = Weapons::default();
            let mut direct_attack = None;
            for a in array(row, "attack")? {
                let data = attack(a)?;
                match string(req(a, "type")?)? {
                    "melee" if movement.is_some() && weapons.melee.is_none() => {
                        weapons.melee = Some(data)
                    }
                    "ranged" if movement.is_some() && weapons.ranged.is_none() => {
                        let p = req(a, "projectile")?;
                        let ttl = num(p, "ttl")?;
                        if ttl == 0 {
                            return Err("projectile ttl must be positive".into());
                        }
                        weapons.ranged = Some(Ranged {
                            attack: data,
                            speed: positive(p, "speed")?,
                            radius: positive(p, "radius")?,
                            ttl,
                        });
                        weapons.splash = flag(a, "splash", false)?;
                    }
                    "direct" if building.is_some() && direct_attack.is_none() => {
                        direct_attack = Some(data)
                    }
                    _ => return Err(format!("{name}: unsupported or duplicate attack")),
                }
            }
            let mut actions = Vec::new();
            for a in array(row, "abilities")? {
                let code = u8::try_from(num(a, "id")?).map_err(|_| "ability id exceeds 255")?;
                let task = BuildingTask(code);
                let action_keys = ["spawn", "technology", "upgrade"];
                if action_keys.iter().filter(|k| a.get(**k).is_some()).count() != 1 {
                    return Err("ability requires exactly one action".into());
                }
                let target = |k| -> Result<UnitKind> {
                    let n = string(req(a, k)?)?;
                    names
                        .get(n)
                        .copied()
                        .ok_or_else(|| format!("unknown unit {n}"))
                };
                let action = if a.get("spawn").is_some() {
                    AbilityAction::Spawn(target("spawn")?)
                } else if a.get("upgrade").is_some() {
                    AbilityAction::Upgrade(target("upgrade")?)
                } else {
                    AbilityAction::Technology(string(req(a, "technology")?)?.to_owned())
                };
                let slot = u8::try_from(num(a, "ui_slot")?).map_err(|_| "invalid ui_slot")?;
                if slot >= 8 {
                    return Err("ui_slot must be 0..7".into());
                }
                let time = num(a, "time")?;
                if time == 0 {
                    return Err("ability time must be positive".into());
                }
                let priority =
                    i32::try_from(req(a, "priority")?.as_i64().ok_or("invalid priority")?)
                        .map_err(|_| "invalid priority")?;
                let requires = array(a, "requires")?
                    .iter()
                    .map(|v| string(v).map(str::to_owned))
                    .collect::<Result<Vec<_>>>()?;
                if abilities.insert(task, (id, actions.len())).is_some() {
                    return Err(format!("duplicate ability id {code}"));
                }
                actions.push(AbilityStats {
                    id: task,
                    ui_slot: slot,
                    priority,
                    requires,
                    time,
                    cost: num(a, "cost")?,
                    ore_cost: a.get("ore_cost").map_or(Ok(0), unsigned)?,
                    action,
                });
            }
            let vision = if movement.is_some() {
                positive(row, "vision")?
            } else {
                s!(0)
            };
            let display_name = name
                .split('_')
                .map(|word| {
                    let mut chars = word.chars();
                    chars.next().map_or_else(String::new, |c| {
                        c.to_uppercase().collect::<String>() + chars.as_str()
                    })
                })
                .collect::<Vec<_>>()
                .join(" ");
            units.insert(
                id,
                UnitStats {
                    id,
                    name: name.into(),
                    display_name,
                    hp: positive(row, "hp")?,
                    armor: row.get("armor").map_or(Ok(s!(0)), scalar)?.max(s!(0)),
                    vision,
                    movement,
                    building,
                    weapons,
                    direct_attack,
                    abilities: actions,
                },
            );
        }
        // Existing network IDs and gameplay roles must retain their identities.
        for (code, name) in [
            "infantry",
            "cannon",
            "worker",
            "scout",
            "heavy",
            "ranged",
            "warehouse",
            "producer",
            "headquarters",
            "tower",
        ]
        .into_iter()
        .enumerate()
        {
            let u = units
                .get(&UnitKind(code as u8))
                .ok_or_else(|| format!("missing built-in {name}"))?;
            if u.name != name || u.movement.is_some() != (code < 6) {
                return Err(format!("invalid built-in {name}"));
            }
        }
        if abilities
            .get(&BuildingTask::MakeUnit)
            .is_none_or(|(owner, _)| *owner != UnitKind(7))
        {
            return Err("missing producer infantry ability (id 0)".into());
        }
        if units[&UnitKind(9)].direct_attack.is_none() {
            return Err("tower requires a direct attack".into());
        }
        let technologies: BTreeSet<_> = units
            .values()
            .flat_map(|u| &u.abilities)
            .filter_map(|a| match &a.action {
                AbilityAction::Technology(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        for u in units.values() {
            for a in &u.abilities {
                if a.requires
                    .iter()
                    .any(|r| !technologies.contains(r.as_str()))
                {
                    return Err(format!("{}: unknown technology requirement", u.name));
                }
                match &a.action {
                    AbilityAction::Spawn(t) if units[t].movement.is_none() => {
                        return Err("spawn target must be mobile".into());
                    }
                    AbilityAction::Upgrade(t)
                        if u.movement.is_none() || units[t].movement.is_none() || *t == u.id =>
                    {
                        return Err("upgrade must transform into another mobile unit".into());
                    }
                    _ => {}
                }
            }
        }
        // FNV-1a over canonical JSON. Both peers hash the same rules, including future abilities.
        let fingerprint = root
            .to_string()
            .bytes()
            .fold(0xcbf29ce484222325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
            });
        Ok(Self {
            units,
            abilities,
            fingerprint,
        })
    }
    pub fn unit(&self, id: UnitKind) -> Option<&UnitStats> {
        self.units.get(&id)
    }
    pub fn by_name(&self, name: &str) -> Option<&UnitStats> {
        self.units.values().find(|u| u.name == name)
    }
    pub fn units(&self) -> impl Iterator<Item = &UnitStats> {
        self.units.values()
    }
    pub fn abilities(&self) -> impl Iterator<Item = &AbilityStats> {
        self.abilities.keys().map(|&id| self.ability(id).unwrap())
    }
    pub fn ability(&self, id: BuildingTask) -> Option<&AbilityStats> {
        let (u, i) = self.abilities.get(&id)?;
        Some(&self.units[u].abilities[*i])
    }
    pub fn ability_owner(&self, id: BuildingTask) -> Option<UnitKind> {
        self.abilities.get(&id).map(|(u, _)| *u)
    }
}

pub fn stats() -> &'static StatsRegistry {
    static REGISTRY: OnceLock<StatsRegistry> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let json = if let Some(path) = std::env::var_os("PERCZAKIUM_STATS") {
            std::fs::read_to_string(path).expect("read PERCZAKIUM_STATS")
        } else {
            match std::fs::read_to_string("data/units.json") {
                Ok(data) => data,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    include_str!("../../data/units.json").to_owned()
                }
                Err(e) => panic!("read data/units.json: {e}"),
            }
        };
        StatsRegistry::from_json(&json).expect("invalid unit stats")
    })
}

impl BuildingType {
    pub fn stats(self) -> &'static UnitStats {
        let id = match self {
            Self::Warehouse => 6,
            Self::Producer => 7,
            Self::Headquarters => 8,
            Self::Tower => 9,
        };
        stats().unit(UnitKind(id)).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const JSON: &str = include_str!("../../data/units.json");

    #[test]
    fn definitions_build_ecs_components() {
        let registry = StatsRegistry::from_json(JSON).unwrap();
        let mut world = hecs::World::new();
        let team = TeamMember(world.spawn(()));
        let scout = registry.by_name("scout").unwrap();
        let id = world.spawn(scout.mobile_builder(SimVec2::ZERO, team).build());
        assert_eq!(world.get::<&Health>(id).unwrap().max, s!(55));
        assert_eq!(world.get::<&Collider>(id).unwrap().radius, s!(1.2));
        assert_eq!(world.get::<&Mass>(id).unwrap().0, s!(0.65));
        assert_eq!(world.get::<&UnitKind>(id).unwrap().0, 3);
        assert!(!world.satisfies::<&super::super::Building>(id));
        let producer = registry.by_name("producer").unwrap();
        let b = world.spawn(
            producer
                .building_builder(
                    super::super::BuildingType::Producer.kind(20),
                    team.0,
                    SimVec2::ZERO,
                    0,
                )
                .build(),
        );
        assert!(world.satisfies::<(
            &super::super::Building,
            &super::super::Production,
            &super::super::RallyPoint
        )>(b));
        assert!(!world.satisfies::<&Unit>(b));
    }

    #[test]
    fn validates_duplicate_ids_mixed_components_and_unknown_targets() {
        let base: Value = serde_json::from_str(JSON).unwrap();
        let mut bad = base.clone();
        bad[1]["id"] = Value::from(0);
        assert!(StatsRegistry::from_json(&bad.to_string()).is_err());
        let mut bad = base.clone();
        bad[0]["building"] = base[6]["building"].clone();
        assert!(StatsRegistry::from_json(&bad.to_string()).is_err());
        let mut bad = base.clone();
        bad[7]["abilities"][0]["spawn"] = Value::from("unknown");
        assert!(StatsRegistry::from_json(&bad.to_string()).is_err());
        let mut bad = base.clone();
        bad[7]["abilities"][0]["requires"] = serde_json::json!(["unknown"]);
        assert!(StatsRegistry::from_json(&bad.to_string()).is_err());
    }

    #[test]
    fn extra_mobile_unit_and_upgrade_reference_need_no_new_rust_variant() {
        let mut root: Value = serde_json::from_str(JSON).unwrap();
        let mut armored = root[0].clone();
        armored["id"] = Value::from(10);
        armored["name"] = Value::from("armored_infantry");
        armored["hp"] = Value::from(200);
        root.as_array_mut().unwrap().push(armored);
        root[0]["abilities"] = serde_json::json!([{"id":8,"ui_slot":0,"priority":1,"time":10,"cost":15,"upgrade":"armored_infantry"}]);
        let registry = StatsRegistry::from_json(&root.to_string()).unwrap();
        assert_eq!(registry.by_name("armored_infantry").unwrap().hp, s!(200));
        assert_eq!(
            registry.ability(BuildingTask(8)).unwrap().action,
            AbilityAction::Upgrade(UnitKind(10))
        );
        assert_ne!(
            registry.fingerprint,
            StatsRegistry::from_json(JSON).unwrap().fingerprint
        );
    }

    #[test]
    fn slot_priority_and_stable_tie_break() {
        let mut root: Value = serde_json::from_str(JSON).unwrap();
        root[0]["abilities"] = serde_json::json!([
            {"id":8,"ui_slot":0,"priority":1,"time":10,"cost":15,"spawn":"scout"},
            {"id":9,"ui_slot":0,"priority":2,"time":10,"cost":15,"requires":["unlock_cannon"],"spawn":"heavy"},
            {"id":10,"ui_slot":0,"priority":2,"time":10,"cost":15,"requires":["unlock_cannon"],"spawn":"ranged"}
        ]);
        let registry = StatsRegistry::from_json(&root.to_string()).unwrap();
        let unit = registry.by_name("infantry").unwrap();
        assert_eq!(
            unit.visible_abilities(|a| a.requires.is_empty()),
            vec![BuildingTask(8)]
        );
        assert_eq!(unit.visible_abilities(|_| true), vec![BuildingTask(9)]);
    }

    #[test]
    fn upgrading_preserves_entity_id_and_health_fraction() {
        let mut game = super::super::Game::new(SimVec2::from_ints(320, 320));
        let team = TeamMember(game.spawn_team());
        let id = game.spawn_typed_unit(SimVec2::from_ints(100, 100), team, UnitKind::Infantry);
        game.entities.get::<&mut Health>(id).unwrap().current = s!(50);
        assert!(game.transform_unit(id, UnitKind::Heavy));
        assert_eq!(game.unit_kind(id), UnitKind::Heavy);
        assert_eq!(game.entities.get::<&Health>(id).unwrap().current, s!(110));
        assert_eq!(game.entities.get::<&TeamMember>(id).unwrap().0, team.0);
    }
}
