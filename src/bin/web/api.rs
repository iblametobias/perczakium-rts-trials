use super::{ServerState, create_state};
use perczakium_rts_trials::{
    example::TEAM_COUNT,
    game::{BuildingTask, BuildingType, Command, TeamMember, Unit},
    map::Tile,
    sim_math::{SimScalar, SimVec2},
};
use std::sync::{Arc, Mutex};

fn field_value<'a>(
    body: &'a serde_json::Value,
    key: &str,
) -> Result<&'a serde_json::Value, String> {
    body.get(key)
        .ok_or_else(|| format!("missing field '{key}'"))
}

fn number_field(body: &serde_json::Value, key: &str) -> Result<f64, String> {
    field_value(body, key)?
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("invalid number in '{key}'"))
}

fn integer_field(body: &serde_json::Value, key: &str) -> Result<usize, String> {
    field_value(body, key)?
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| format!("invalid integer in '{key}'"))
}

fn bool_field(body: &serde_json::Value, key: &str) -> Result<bool, String> {
    field_value(body, key)?
        .as_bool()
        .ok_or_else(|| format!("invalid boolean in '{key}'"))
}

fn optional<T>(
    body: &serde_json::Value,
    key: &str,
    default: T,
    parse: impl FnOnce(&serde_json::Value, &str) -> Result<T, String>,
) -> Result<T, String> {
    if body.get(key).is_some() {
        parse(body, key)
    } else {
        Ok(default)
    }
}

fn ids_field(body: &serde_json::Value, key: &str) -> Result<Vec<hecs::Entity>, String> {
    let values = field_value(body, key)?
        .as_array()
        .ok_or_else(|| format!("'{key}' must be an array"))?;
    if values.len() > 5_000 {
        return Err("too many entity IDs".into());
    }
    values
        .iter()
        .map(|value| {
            value
                .as_str()
                .and_then(|v| v.parse::<u64>().ok())
                .and_then(hecs::Entity::from_bits)
                .ok_or_else(|| format!("invalid entity id in '{key}'"))
        })
        .collect()
}

fn world_position(
    body: &serde_json::Value,
    world_width: i32,
    world_height: i32,
) -> Result<SimVec2, String> {
    let x = number_field(body, "x")?;
    let y = number_field(body, "y")?;
    if !x.is_finite() || !y.is_finite() {
        return Err("coordinates must be finite".to_owned());
    }
    let x = (x as f32).clamp(0.0, world_width as f32);
    let y = (y as f32).clamp(0.0, world_height as f32);
    Ok(SimVec2::new(
        SimScalar::strict_from_num(x),
        SimScalar::strict_from_num(y),
    ))
}

fn selected_entities(state: &ServerState, team: usize, ids: &[hecs::Entity]) -> Vec<hecs::Entity> {
    let owner = state.world.teams[team];
    let world = &state.world.game.entities;
    ids.iter()
        .copied()
        .filter(|&id| {
            world.satisfies::<&Unit>(id) && world.get::<&TeamMember>(id).is_ok_and(|t| t.0 == owner)
        })
        .collect()
}

pub(super) fn handle_api(
    path: &str,
    body: &str,
    state: &Arc<Mutex<ServerState>>,
) -> Result<String, String> {
    let json: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    if !json.is_object() {
        return Err("expected JSON object".into());
    }
    let body = &json;
    let mut state = state
        .lock()
        .map_err(|_| "simulation state lock poisoned".to_owned())?;
    match path {
        "/api/config" => {
            let total_units = integer_field(body, "units")?;
            let map_preset = integer_field(body, "mapPreset")?;
            let portrait = bool_field(body, "portrait")?;
            if !(400..=10_000).contains(&total_units) || total_units % 4 != 0 {
                return Err("units must be between 400 and 10000 and divisible by 4".to_owned());
            }
            if map_preset > 4 {
                return Err("mapPreset must be between 0 and 4".to_owned());
            }
            let players = optional(body, "players", TEAM_COUNT, integer_field)?;
            if !(1..=TEAM_COUNT).contains(&players) {
                return Err("invalid player count".into());
            }
            *state = create_state(total_units, map_preset, portrait, players, state.sandbox);
            Ok("{\"ok\":true}".to_owned())
        }
        "/api/order" => {
            let team = integer_field(body, "team")?;
            if team >= TEAM_COUNT {
                return Err("team must be between 0 and 3".to_owned());
            }
            let destination = world_position(body, state.world_width, state.world_height)?;
            let append = bool_field(body, "append")?;
            let ids = ids_field(body, "units")?;
            let units = selected_entities(&state, team, &ids);
            let owner = state.world.teams[team];
            if !state.world.game.is_active(owner) {
                return Err("team is not active".into());
            }
            let attack = optional(body, "attack", false, bool_field)?;
            let command = if optional(body, "patrol", false, bool_field)? {
                Command::Patrol {
                    units,
                    destination,
                    append,
                }
            } else if attack {
                Command::AttackMove {
                    units,
                    destination,
                    append,
                }
            } else if let Some(target) = state.world.game.attack_target_at(
                owner,
                destination,
                SimScalar::strict_from_num(
                    optional(body, "reach", 4.0, number_field)?.clamp(0.0, 100.0),
                ),
            ) {
                Command::AttackTarget {
                    units,
                    target,
                    append,
                }
            } else {
                Command::Order {
                    units,
                    destination,
                    append,
                }
            };
            state
                .world
                .game
                .queue_next_command(command)
                .map_err(|error| error.to_string())?;
            Ok("{\"ok\":true}".to_owned())
        }
        "/api/cycle" => {
            if !state.sandbox {
                return Err("sandbox only".into());
            }
            state.world.cycle_tasks();
            Ok("{\"ok\":true}".to_owned())
        }
        "/api/build" => {
            let team = integer_field(body, "team")?;
            if team >= TEAM_COUNT {
                return Err("select a team first".to_owned());
            }
            let kind = u8::try_from(integer_field(body, "kind")?)
                .ok()
                .and_then(BuildingType::from_code)
                .ok_or("unknown building type")?;
            // Do not clamp out-of-map building requests into valid locations.
            let x = number_field(body, "x")?;
            let y = number_field(body, "y")?;
            if !(0.0..=f64::from(state.world_width)).contains(&x)
                || !(0.0..=f64::from(state.world_height)).contains(&y)
            {
                return Err("building outside map".to_owned());
            }
            let center = world_position(body, state.world_width, state.world_height)?;
            if !state.world.game.can_place_building_kind(center, kind) {
                return Err("building footprint is blocked".to_owned());
            }
            let team = state.world.teams[team];
            if !state.world.game.is_active(team) {
                return Err("team is not active".into());
            }
            if !state.world.game.building_available(team, kind) {
                return Err("building unavailable or not enough resources".to_owned());
            }
            state
                .world
                .game
                .queue_next_command(Command::PlaceBuilding { team, center, kind })
                .map_err(|error| error.to_string())?;
            Ok("{\"ok\":true}".to_owned())
        }
        "/api/rally" | "/api/delete-buildings" => {
            let team = integer_field(body, "team")?;
            if team >= TEAM_COUNT {
                return Err("select a team first".into());
            }
            let team = state.world.teams[team];
            if !state.world.game.is_active(team) {
                return Err("team is not active".into());
            }
            let buildings = ids_field(body, "buildings")?;
            let command = if path == "/api/rally" {
                Command::Rally {
                    team,
                    buildings,
                    destination: world_position(body, state.world_width, state.world_height)?,
                }
            } else {
                Command::DeleteBuildings { team, buildings }
            };
            state
                .world
                .game
                .queue_next_command(command)
                .map_err(|error| error.to_string())?;
            Ok("{\"ok\":true}".to_owned())
        }
        "/api/building-task" => {
            let team = integer_field(body, "team")?;
            if team >= TEAM_COUNT {
                return Err("select a team first".to_owned());
            }
            let team = state.world.teams[team];
            let buildings = ids_field(body, "buildings")?;
            let task = u8::try_from(integer_field(body, "task")?)
                .ok()
                .and_then(BuildingTask::from_code)
                .ok_or("unknown task")?;
            let count = integer_field(body, "count")?;
            if !(1..=10).contains(&count) {
                return Err("count must be 1 through 10".to_owned());
            }
            if !buildings
                .iter()
                .any(|&id| state.world.game.can_queue_task(team, id, task))
            {
                return Err(
                    "building unavailable, population cap reached, or not enough resources"
                        .to_owned(),
                );
            }
            state
                .world
                .game
                .queue_next_command(Command::QueueBuildingTasks {
                    team,
                    buildings,
                    task,
                    count: count as u8,
                })
                .map_err(|error| error.to_string())?;
            Ok("{\"ok\":true}".to_owned())
        }
        "/api/cancel-task" => {
            let team = integer_field(body, "team")?;
            if team >= TEAM_COUNT {
                return Err("select a team first".into());
            }
            let team = state.world.teams[team];
            let buildings = ids_field(body, "buildings")?;
            let count = integer_field(body, "count")?;
            if !(1..=10).contains(&count) {
                return Err("count must be 1 through 10".into());
            }
            state
                .world
                .game
                .queue_next_command(Command::CancelBuildingTasks {
                    team,
                    buildings,
                    count: count as u8,
                })
                .map_err(|error| error.to_string())?;
            Ok("{\"ok\":true}".to_owned())
        }
        "/api/tile" => {
            if !state.sandbox {
                return Err("sandbox only".into());
            }
            let position = world_position(body, state.world_width, state.world_height)?;
            let tile = if bool_field(body, "wall")? {
                Tile::Wall
            } else {
                Tile::Open
            };
            state
                .world
                .game
                .queue_next_command(Command::SetTile { position, tile })
                .map_err(|error| error.to_string())?;
            Ok("{\"ok\":true}".to_owned())
        }
        "/api/clear" | "/api/hold" => {
            let team = integer_field(body, "team")?;
            if team >= TEAM_COUNT {
                return Err("team must be between 0 and 3".to_owned());
            }
            let ids = ids_field(body, "units")?;
            let units = selected_entities(&state, team, &ids);
            state
                .world
                .game
                .queue_next_command(if path == "/api/hold" {
                    Command::HoldPosition { units }
                } else {
                    Command::ClearOrders { units }
                })
                .map_err(|error| error.to_string())?;
            Ok("{\"ok\":true}".to_owned())
        }
        _ => Err("unknown API endpoint".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_json_and_missing_task_are_rejected() {
        let state = Arc::new(Mutex::new(create_state(400, 0, false, 1, false)));
        assert!(
            handle_api(
                "/api/config",
                r#"{"units":400oops,"mapPreset":0,"portrait":false}"#,
                &state
            )
            .is_err()
        );
        assert!(
            handle_api(
                "/api/config",
                r#"{"units":400,"mapPreset":0,"portrait":false,"players":"1"}"#,
                &state
            )
            .is_err()
        );
        let body = r#"{"team":0,"buildings":[],"count":1}"#;
        assert_eq!(
            handle_api("/api/building-task", body, &state).unwrap_err(),
            "missing field 'task'"
        );
    }

    #[test]
    fn browser_ids_keep_full_entity_generation() {
        let id = hecs::Entity::from_bits((1u64 << 60) | 42).unwrap();
        let body = format!("{{\"units\":[\"{}\"]}}", id.to_bits().get());
        assert_eq!(
            ids_field(&serde_json::from_str(&body).unwrap(), "units").unwrap(),
            vec![id]
        );
        assert!(ids_field(&serde_json::json!({"units":[42]}), "units").is_err());
    }
}
