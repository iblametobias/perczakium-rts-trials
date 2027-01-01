use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use perczakium_rts_trials::{
    example::{Config, TEAM_COUNT, TestWorld},
    game::{Building, BuildingTask, BuildingType, Command, Health, Position, TeamMember, Unit},
    map::Tile,
    sim_math::{SimScalar, SimVec2, TICKS_PER_SECOND},
};

const DEFAULT_MAP_PRESET: usize = 2;

const INDEX_HTML: &str = include_str!("../../web/index.html");
const STYLE_CSS: &str = include_str!("../../web/style.css");

struct SimulationMetrics {
    window_started: Instant,
    ticks_in_window: u32,
    update_time_ms: f64,
    peak_update_ms: f64,
    sim_tps: f64,
    tick_avg_ms: f64,
    tick_peak_ms: f64,
}

impl SimulationMetrics {
    fn new() -> Self {
        Self {
            window_started: Instant::now(),
            ticks_in_window: 0,
            update_time_ms: 0.0,
            peak_update_ms: 0.0,
            sim_tps: 0.0,
            tick_avg_ms: 0.0,
            tick_peak_ms: 0.0,
        }
    }

    fn record_tick(&mut self, elapsed: Duration) {
        let update_ms = elapsed.as_secs_f64() * 1000.0;
        self.ticks_in_window += 1;
        self.update_time_ms += update_ms;
        self.peak_update_ms = self.peak_update_ms.max(update_ms);

        let now = Instant::now();
        let window_seconds = now.duration_since(self.window_started).as_secs_f64();
        if window_seconds >= 1.0 {
            self.sim_tps = self.ticks_in_window as f64 / window_seconds;
            self.tick_avg_ms = self.update_time_ms / self.ticks_in_window as f64;
            self.tick_peak_ms = self.peak_update_ms;
            self.window_started = now;
            self.ticks_in_window = 0;
            self.update_time_ms = 0.0;
            self.peak_update_ms = 0.0;
        }
    }
}

struct ServerState {
    world: TestWorld,
    world_width: i32,
    world_height: i32,
    metrics: SimulationMetrics,
    sandbox: bool,
}

fn map_dimensions(map_preset: usize, portrait: bool) -> (i32, i32) {
    let (width, height) = match map_preset {
        0 => (960, 544),
        1 => (1360, 768),
        2 => (1920, 1080),
        3 => (2720, 1528),
        4 => (3840, 2160),
        _ => unreachable!("map preset is validated by the API"),
    };
    if portrait {
        (height, width)
    } else {
        (width, height)
    }
}

fn create_state(
    total_units: usize,
    map_preset: usize,
    portrait: bool,
    players: usize,
    sandbox: bool,
) -> ServerState {
    let (world_width, world_height) = map_dimensions(map_preset, portrait);
    let world = TestWorld::with_players(
        Config {
            width: world_width,
            height: world_height,
            units_per_team: i32::try_from(total_units / TEAM_COUNT).expect("unit count fits i32"),
        },
        players,
        perczakium_rts_trials::example::fresh_seed(),
    );
    eprintln!(
        "Web server simulation: {} units on a {}x{} map",
        world.game.entities.query::<&Unit>().iter().count(),
        world_width,
        world_height
    );
    ServerState {
        world,
        world_width,
        world_height,
        metrics: SimulationMetrics::new(),
        sandbox,
    }
}

fn snapshot_json(state: &mut ServerState) -> String {
    let tiles = &state.world.game.map.tiles;
    let dimensions = tiles.get_size();
    let mut walls = String::with_capacity(tiles.get_tile_count());
    for tile in tiles {
        walls.push(char::from(b'0' + *tile as u8));
    }

    let mut units = Vec::new();
    for (entity, _, member, position, health, rotation, worker) in state
        .world
        .game
        .entities
        .query::<(
            hecs::Entity,
            &Unit,
            &TeamMember,
            &Position,
            Option<&Health>,
            &perczakium_rts_trials::game::Rotation,
            Option<&perczakium_rts_trials::game::Worker>,
        )>()
        .iter()
    {
        let Some(team) = state.world.teams.iter().position(|&t| t == member.0) else {
            continue;
        };
        let id = entity.to_bits().get();
        units.push((
            id,
            team,
            position.0.x.to_num::<f32>(),
            position.0.y.to_num::<f32>(),
            health.map_or(1.0, |h| h.current.to_num::<f32>() / h.max.to_num::<f32>()),
            state.world.game.unit_kind(entity).0,
            rotation.forward.x.to_num::<f32>(),
            rotation.forward.y.to_num::<f32>(),
            state
                .world
                .game
                .unit_speed(entity)
                .unwrap_or_default()
                .to_num::<f32>(),
            worker.map_or(0, |w| w.cargo),
            worker.map_or(0, |w| w.cargo_kind as u8),
        ));
    }
    units.sort_unstable_by_key(|unit| unit.0);

    let mut json = String::with_capacity(units.len() * 48 + walls.len() + 256);
    use std::fmt::Write as FmtWrite;
    let _ = write!(
        json,
        "{{\"tick\":{},\"width\":{},\"height\":{},\"worldWidth\":{},\"worldHeight\":{},\"stats\":{{\"simTps\":{:.2},\"tickAvgMs\":{:.3},\"tickPeakMs\":{:.3}}},\"walls\":\"{}\",\"units\":[",
        state.world.game.current_tick(),
        dimensions.x,
        dimensions.y,
        state.world_width,
        state.world_height,
        state.metrics.sim_tps,
        state.metrics.tick_avg_ms,
        state.metrics.tick_peak_ms,
        walls
    );
    for (index, (id, team, x, y, health, kind, dx, dy, speed, cargo, cargo_kind)) in
        units.into_iter().enumerate()
    {
        if index != 0 {
            json.push(',');
        }
        let _ = write!(
            json,
            "[\"{id}\",{team},{x:.3},{y:.3},{health:.4},{kind},{dx:.3},{dy:.3},{speed:.2},{cargo},{cargo_kind}]"
        );
    }
    json.push_str("],\"shots\":[");
    for (index, shot) in state.world.game.projectiles().iter().enumerate() {
        if index != 0 {
            json.push(',');
        }
        let x = shot.position.x.to_num::<f32>();
        let y = shot.position.y.to_num::<f32>();
        let _ = write!(json, "[{x:.3},{y:.3}]");
    }
    json.push_str("],\"buildings\":[");
    for (index, b) in state.world.game.buildings().enumerate() {
        if index != 0 {
            json.push(',');
        }
        let team = state
            .world
            .teams
            .iter()
            .position(|&t| t == b.team)
            .unwrap_or(0);
        let x = b.min.x.to_num::<f32>();
        let y = b.min.y.to_num::<f32>();
        let kind = match b.building_type() {
            BuildingType::Warehouse => 0,
            BuildingType::Producer => 1,
            BuildingType::Headquarters => 2,
            BuildingType::Tower => 3,
        };
        let rally = b.rally.map_or("null".to_owned(), |p| {
            format!("[{},{}]", p.x.to_num::<f32>(), p.y.to_num::<f32>())
        });
        let hp = b.health.current.to_num::<f32>();
        let max_hp = b.health.max.to_num::<f32>();
        let queue = b
            .tasks
            .iter()
            .map(|task| task.0.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let offers = state
            .world
            .game
            .available_abilities(b.team, b.id)
            .into_iter()
            .map(|task| {
                format!(
                    "[{},{},{},{}]",
                    task.0,
                    b.task_cost(task),
                    task.stats().ui_slot,
                    state.world.game.task_ore_cost(task)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let cap = b.unit_cap(state.world.game.building_unit_cap);
        let _ = write!(
            json,
            "[{team},{x},{y},{kind},\"{}\",{hp},{max_hp},{},{},{},{rally},{},{},{},[{queue}],[{offers}],{cap}]",
            b.id.to_bits().get(),
            b.tasks.len(),
            b.timer,
            b.footprint().to_num::<f32>(),
            b.construction,
            b.speed_upgrade,
            b.cannon_unlocked
        );
    }
    json.push_str("],\"deposits\":[");
    for (i, d) in state.world.game.deposits().iter().enumerate() {
        if i != 0 {
            json.push(',');
        }
        let _ = write!(
            json,
            "[{},{},{},{},{},{}]",
            d.position.x.to_num::<f32>(),
            d.position.y.to_num::<f32>(),
            d.remaining,
            d.kind as u8,
            d.approach().x.to_num::<f32>(),
            d.approach().y.to_num::<f32>()
        );
    }
    let ore = state
        .world
        .teams
        .map(|t| state.world.game.ore(t).to_string())
        .join(",");
    let resources = state
        .world
        .teams
        .map(|t| state.world.game.resources(t).to_string());
    let stats: serde_json::Map<String, serde_json::Value> = perczakium_rts_trials::game::stats().units().filter(|s| s.movement.is_some()).map(|s| {
        let kind = s.id;
        let w = kind.weapons();
        let attack = |a: perczakium_rts_trials::game::Attack| format!("[{},{},{},{}]", a.damage.to_num::<f32>(), a.range.to_num::<f32>(), a.reload as f32 / TICKS_PER_SECOND as f32, a.min_range.to_num::<f32>());
        let melee = w.melee.map_or("null".to_owned(), attack);
        let ranged = w.ranged.map_or("null".to_owned(), |r| attack(r.attack));
        let data = serde_json::json!({"name":kind.name(),"armor":s.armor.to_num::<f32>(),"maxHp":kind.health().to_num::<f32>(),
            "radius":kind.radius().to_num::<f32>(),"vision":kind.vision_range().to_num::<f32>(),
            "splash":w.splash,"worker":s.movement.as_ref().unwrap().worker,
            "melee":serde_json::from_str::<serde_json::Value>(&melee).unwrap(),
            "ranged":serde_json::from_str::<serde_json::Value>(&ranged).unwrap()});
        (kind.0.to_string(),data)
    }).collect();
    let stats = serde_json::Value::Object(stats);
    let registry = perczakium_rts_trials::game::stats();
    let task_stats: serde_json::Map<String, serde_json::Value> = registry.abilities().map(|a|
        (a.id.0.to_string(), serde_json::json!({"name":a.id.name(),"spawn":a.id.is_unit(),"slot":a.ui_slot,"time":a.time,"priority":a.priority}))).collect();
    let task_stats = serde_json::Value::Object(task_stats);
    let building_stats = [BuildingType::Warehouse,BuildingType::Producer,BuildingType::Headquarters,BuildingType::Tower].map(|b|
        serde_json::json!({"name":b.name(),"cost":b.cost(),"armor":b.stats().armor.to_num::<f32>(),"size":b.footprint().to_num::<f32>()}));
    let building_stats = serde_json::json!(building_stats);
    let mut mobile_abilities = serde_json::Map::new();
    for (id, member, production) in state
        .world
        .game
        .entities
        .query::<(
            hecs::Entity,
            &TeamMember,
            &perczakium_rts_trials::game::Production,
        )>()
        .with::<&Unit>()
        .iter()
    {
        let offers: Vec<_> = state
            .world
            .game
            .available_abilities(member.0, id)
            .into_iter()
            .map(|t| {
                serde_json::json!([
                    t.0,
                    t.stats().cost,
                    t.stats().ui_slot,
                    state.world.game.can_queue_task(member.0, id, t),
                    state.world.game.task_ore_cost(t)
                ])
            })
            .collect();
        let queue: Vec<_> = production.tasks.iter().map(|t| t.0).collect();
        mobile_abilities.insert(
            id.to_bits().get().to_string(),
            serde_json::json!({"offers":offers,"queue":queue,"timer":production.timer}),
        );
    }
    let mobile_abilities = serde_json::Value::Object(mobile_abilities);

    let winner = state
        .world
        .game
        .winner()
        .and_then(|t| state.world.teams.iter().position(|&id| id == t))
        .map_or("null".to_owned(), |i| i.to_string());
    let active = state
        .world
        .teams
        .map(|t| state.world.game.is_active(t).to_string())
        .join(",");
    let finished = state.world.game.match_finished();
    let _ = write!(
        json,
        "],\"winner\":{winner},\"finished\":{finished},\"active\":[{active}],\"sandbox\":{},\"buildingSize\":{},\"resources\":[{}],\"ore\":[{ore}],\"unitStats\":{stats},\"taskStats\":{task_stats},\"buildingStats\":{building_stats},\"mobileAbilities\":{mobile_abilities},\"teamCap\":{},\"ticksPerSecond\":{TICKS_PER_SECOND},\"towerStats\":[{},{},{}]}}",
        state.sandbox,
        Building::size().to_num::<f32>(),
        resources.join(","),
        state.world.game.building_unit_cap,
        Building::tower_attack().damage.to_num::<f32>(),
        Building::tower_attack().range.to_num::<f32>(),
        Building::tower_attack().reload as f32 / TICKS_PER_SECOND as f32
    );
    json
}

fn field_value<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    body.split_once(&needle)?
        .1
        .split_once(':')
        .map(|(_, value)| value.trim_start())
}

fn number_field(body: &str, key: &str) -> Result<f64, String> {
    let value = field_value(body, key).ok_or_else(|| format!("missing field '{key}'"))?;
    let end = value
        .find(|character: char| {
            !(character.is_ascii_digit() || matches!(character, '+' | '-' | '.' | 'e' | 'E'))
        })
        .unwrap_or(value.len());
    value[..end]
        .parse::<f64>()
        .map_err(|_| format!("invalid number in '{key}'"))
}

fn integer_field(body: &str, key: &str) -> Result<usize, String> {
    let value = field_value(body, key).ok_or_else(|| format!("missing field '{key}'"))?;
    let end = value
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(value.len());
    value[..end]
        .parse::<usize>()
        .map_err(|_| format!("invalid integer in '{key}'"))
}

fn bool_field(body: &str, key: &str) -> Result<bool, String> {
    let value = field_value(body, key).ok_or_else(|| format!("missing field '{key}'"))?;
    if value.starts_with("true") {
        Ok(true)
    } else if value.starts_with("false") {
        Ok(false)
    } else {
        Err(format!("invalid boolean in '{key}'"))
    }
}

fn ids_field(body: &str, key: &str) -> Result<Vec<hecs::Entity>, String> {
    let value = field_value(body, key).ok_or_else(|| format!("missing field '{key}'"))?;
    let array = value
        .strip_prefix('[')
        .ok_or_else(|| format!("'{key}' must be an array"))?;
    let end = array
        .find(']')
        .ok_or_else(|| format!("unterminated '{key}' array"))?;
    let values = array[..end].trim();
    if values.is_empty() {
        return Ok(Vec::new());
    }
    values
        .split(',')
        .map(|value| {
            let bits = value
                .trim()
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .and_then(|v| v.parse::<u64>().ok());
            bits.and_then(hecs::Entity::from_bits)
                .ok_or_else(|| format!("invalid entity id in '{key}'"))
        })
        .collect()
}

fn world_position(body: &str, world_width: i32, world_height: i32) -> Result<SimVec2, String> {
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

fn handle_api(path: &str, body: &str, state: &Arc<Mutex<ServerState>>) -> Result<String, String> {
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
            let players = integer_field(body, "players").unwrap_or(TEAM_COUNT);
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
            let attack = bool_field(body, "attack").unwrap_or(false);
            let command = if bool_field(body, "patrol").unwrap_or(false) {
                Command::Patrol { units, destination }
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
                    number_field(body, "reach").unwrap_or(4.0).clamp(0.0, 100.0),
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
            let kind = match integer_field(body, "kind")? {
                0 => BuildingType::Warehouse,
                1 => BuildingType::Producer,
                2 => BuildingType::Headquarters,
                3 => BuildingType::Tower,
                _ => return Err("unknown building type".to_owned()),
            };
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
            let task = u8::try_from(integer_field(body, "task").unwrap_or(0))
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

fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()
}

fn serve_connection(mut stream: TcpStream, state: Arc<Mutex<ServerState>>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(usize::MAX);
            }
        }
    }
    if content_length > 64 * 1024 {
        return write_response(
            &mut stream,
            "413 Payload Too Large",
            "text/plain; charset=utf-8",
            b"request body too large",
        );
    }
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body)?;
    drop(reader);

    match (method, path) {
        ("GET", "/") => write_response(
            &mut stream,
            "200 OK",
            "text/html; charset=utf-8",
            INDEX_HTML.as_bytes(),
        ),
        ("GET", "/style.css") => write_response(
            &mut stream,
            "200 OK",
            "text/css; charset=utf-8",
            STYLE_CSS.as_bytes(),
        ),
        ("GET", "/keybinds.js") => {
            let json = perczakium_rts_trials::keybinds::Keybinds::configured_json()
                .map_err(|e| std::io::Error::other(format!("keybinds.json: {e}")))?;
            let script = format!(
                "const KEYBINDS = {json};\n{}",
                include_str!("../../web/keybinds.js")
            );
            write_response(
                &mut stream,
                "200 OK",
                "application/javascript; charset=utf-8",
                script.as_bytes(),
            )
        }
        ("GET", "/api/state") => {
            let result = state
                .lock()
                .map(|mut state| snapshot_json(&mut state))
                .unwrap_or_else(|_| "{\"error\":\"simulation state lock poisoned\"}".to_owned());
            write_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                result.as_bytes(),
            )
        }
        ("POST", path) if path.starts_with("/api/") => {
            let body = String::from_utf8_lossy(&body);
            match handle_api(path, &body, &state) {
                Ok(result) => write_response(
                    &mut stream,
                    "200 OK",
                    "application/json; charset=utf-8",
                    result.as_bytes(),
                ),
                Err(error) => {
                    let escaped = error.replace('\\', "\\\\").replace('"', "\\\"");
                    let result = format!("{{\"error\":\"{escaped}\"}}");
                    write_response(
                        &mut stream,
                        "400 Bad Request",
                        "application/json; charset=utf-8",
                        result.as_bytes(),
                    )
                }
            }
        }
        ("OPTIONS", _) => write_response(&mut stream, "204 No Content", "text/plain", b""),
        _ => write_response(
            &mut stream,
            "404 Not Found",
            "text/plain; charset=utf-8",
            b"not found",
        ),
    }
}

fn main() -> std::io::Result<()> {
    let mut bind = "127.0.0.1:8080".to_owned();
    let mut sandbox = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--help" || arg == "-h" {
            println!(
                "Usage: cargo run --release --bin web -- [--bind ADDRESS] [--sandbox]\nDefault address: 127.0.0.1:8080"
            );
            return Ok(());
        }
        if arg == "--sandbox" {
            sandbox = true;
        } else if arg == "--bind" {
            bind = args.next().unwrap_or_else(|| "127.0.0.1:8080".to_owned());
        } else if let Some(value) = arg.strip_prefix("--bind=") {
            bind = value.to_owned();
        }
    }

    perczakium_rts_trials::keybinds::Keybinds::configured_json()
        .map_err(|e| std::io::Error::other(format!("keybinds.json: {e}")))?;
    let state = Arc::new(Mutex::new(create_state(
        Config::default().units_per_team as usize * TEAM_COUNT,
        DEFAULT_MAP_PRESET,
        false,
        TEAM_COUNT,
        sandbox,
    )));
    let simulation_state = Arc::clone(&state);
    thread::spawn(move || {
        let tick_duration = Duration::from_secs_f64(1.0 / TICKS_PER_SECOND as f64);
        let mut deadline = Instant::now();
        loop {
            match simulation_state.lock() {
                Ok(mut state) => {
                    let tick_started = Instant::now();
                    state.world.game.update();
                    state.metrics.record_tick(tick_started.elapsed());
                }
                Err(_) => return,
            }
            deadline += tick_duration;
            let now = Instant::now();
            if deadline > now {
                thread::sleep(deadline - now);
            } else {
                deadline = now;
            }
        }
    });

    let listener = TcpListener::bind(bind.as_str())?;
    let browser_address = if bind.starts_with("0.0.0.0:") {
        bind.replacen("0.0.0.0", "127.0.0.1", 1)
    } else {
        bind.clone()
    };
    println!("RTS browser viewer: http://{browser_address}");
    println!("Listening on {bind}. Press Ctrl+C to stop.");
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let state = Arc::clone(&state);
                thread::spawn(move || {
                    if let Err(error) = serve_connection(stream, state) {
                        eprintln!("HTTP connection failed: {error}");
                    }
                });
            }
            Err(error) => eprintln!("HTTP accept failed: {error}"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_ids_keep_full_entity_generation() {
        let id = hecs::Entity::from_bits((1u64 << 60) | 42).unwrap();
        let body = format!("{{\"units\":[\"{}\"]}}", id.to_bits().get());
        assert_eq!(ids_field(&body, "units").unwrap(), vec![id]);
        assert!(ids_field(r#"{"units":[42]}"#, "units").is_err());
    }
}
