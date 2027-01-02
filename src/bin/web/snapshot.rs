use super::ServerState;
use perczakium_rts_trials::{
    game::{Building, BuildingType, Health, Position, TeamMember, Unit},
    sim_math::TICKS_PER_SECOND,
};

pub(super) fn snapshot_json(state: &mut ServerState) -> String {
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
        let kind = b.building_type().code();
        let rally = b.rally.map(|p| [p.x.to_num::<f32>(), p.y.to_num::<f32>()]);
        let queue: Vec<_> = b.tasks.iter().map(|task| task.0).collect();
        let offers: Vec<_> = state
            .world
            .game
            .available_abilities(b.team, b.id)
            .into_iter()
            .map(|task| {
                (
                    task.0,
                    b.task_cost(task),
                    task.stats().ui_slot,
                    state.world.game.task_ore_cost(task),
                )
            })
            .collect();
        let row = serde_json::json!({
            "team": team, "x": x, "y": y, "kind": kind, "id": b.id.to_bits().get().to_string(),
            "hp": b.health.current.to_num::<f32>(), "maxHp": b.health.max.to_num::<f32>(),
            "queueCount": queue.len(), "timer": b.timer, "size": b.footprint().to_num::<f32>(),
            "rally": rally, "construction": b.construction, "speedUpgrade": b.speed_upgrade,
            "cannonUnlocked": b.cannon_unlocked, "queue": queue, "offers": offers,
            "cap": b.unit_cap(state.world.game.building_unit_cap),
        });
        let _ = write!(json, "{row}");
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn buildings_have_named_fields_and_string_ids() {
        let mut state = super::super::create_state(400, 0, false, 1, false);
        let value: serde_json::Value = serde_json::from_str(&snapshot_json(&mut state)).unwrap();
        let buildings = value["buildings"].as_array().unwrap();
        assert_eq!(buildings.len(), 1);
        assert_eq!(buildings[0]["kind"], 2);
        assert!(buildings[0]["id"].is_string());
        assert!(buildings[0]["offers"].is_array());
        assert!(buildings[0]["queue"].is_array());
    }
}
