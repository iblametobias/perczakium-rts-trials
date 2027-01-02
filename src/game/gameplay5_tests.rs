use super::*;
use crate::{map::FlowField, s};

#[test]
fn mixed_formation_uses_role_ranks_safe_slots_and_slowest_speed() {
    let mut g = Game::new(SimVec2::from_ints(320, 320));
    let team = TeamMember(g.spawn_team());
    let kinds = [
        UnitKind::Ranged,
        UnitKind::Cannon,
        UnitKind::Infantry,
        UnitKind::Heavy,
    ];
    let ids = kinds.map(|kind| {
        g.spawn_typed_unit(SimVec2::from_ints(40, 100 + 10 * kind.0 as i32), team, kind)
    });
    g.order(ids, SimVec2::from_ints(240, 120), false);
    let posts = ids.map(|id| g.entities.get::<&Tasks>(id).unwrap().post.unwrap());
    let order = &g.navigation.orders[&posts[0].order];
    assert!((order.pace - s!(10)).abs() < s!(0.01));
    assert_eq!(order.clearance, UnitKind::Cannon.radius());
    for a in 0..ids.len() {
        for b in a + 1..ids.len() {
            assert!(
                posts[a].position.distance(posts[b].position)
                    >= kinds[a].radius() + kinds[b].radius()
            );
        }
    }
    assert!(posts[3].position.dot(order.forward) > posts[0].position.dot(order.forward));
    assert!(posts[2].position.dot(order.forward) > posts[1].position.dot(order.forward));
    g.entities.despawn(ids[1]).unwrap();
    g.sweep_orders();
    assert!((g.navigation.orders[&posts[0].order].pace - s!(14)).abs() < s!(0.01));
}

#[test]
fn hold_and_patrol_replace_orders_and_patrol_cycles() {
    let mut g = Game::new(SimVec2::from_ints(320, 320));
    let team = TeamMember(g.spawn_team());
    let origin = SimVec2::from_ints(40, 40);
    let goal = SimVec2::from_ints(200, 200);
    let id = g.spawn_typed_unit(origin, team, UnitKind::Scout);
    g.patrol(vec![id], goal);
    let [first, second] = {
        let t = g.entities.get::<&Tasks>(id).unwrap();
        assert!(t.patrol);
        assert!(t.post.is_none());
        [t.queue[0], t.queue[1]]
    };
    for (order, destination) in [(first, goal), (second, origin)] {
        g.navigation.flows.insert(
            order,
            FlowField::new(&g.map, destination, &vec![0; g.map.tiles.get_tile_count()]),
        );
    }
    g.entities.get::<&mut Position>(id).unwrap().0 = goal;
    g.advance_tasks();
    assert_eq!(
        g.entities.get::<&Tasks>(id).unwrap().queue.front(),
        Some(&second)
    );
    g.entities.get::<&mut Position>(id).unwrap().0 = origin;
    g.advance_tasks();
    assert_eq!(
        g.entities.get::<&Tasks>(id).unwrap().queue.front(),
        Some(&first)
    );
    g.hold_position(vec![id]);
    {
        let t = g.entities.get::<&Tasks>(id).unwrap();
        assert!(!t.patrol && t.queue.is_empty());
        assert_eq!(t.hold, Some(origin));
    }
    g.order([id], goal, false);
    assert!(g.entities.get::<&Tasks>(id).unwrap().hold.is_none());
}

#[test]
fn team_research_and_cancellation_release_reservations() {
    let mut g = Game::new(SimVec2::from_ints(320, 320));
    let team = g.spawn_team();
    let other = g.spawn_team();
    g.set_starting_resources(team, 3000);
    g.set_starting_ore(team, 200);
    for x in [64, 128] {
        assert!(g.place_building(
            team,
            SimVec2::from_ints(x, 64),
            BuildingType::Producer.kind(20)
        ));
    }
    let ids: Vec<_> = g.buildings().map(|b| b.id).collect();
    let [a, b] = [ids[0], ids[1]];
    assert!(g.queue_building_task(team, a, BuildingTask::UpgradeSpeed));
    assert!(!g.queue_building_task(team, b, BuildingTask::UpgradeSpeed));
    assert!(g.queue_building_task(team, b, BuildingTask::MakeScout));
    assert!(g.queue_building_task(team, b, BuildingTask::MakeHeavy));
    assert_eq!(g.resources(team), 1375);
    assert_eq!(g.ore(team), 100);
    g.cancel_building_tasks(other, &[b], 10);
    assert_eq!(g.building(b).unwrap().tasks.len(), 2);
    g.cancel_building_tasks(team, &[b, b], 1);
    assert_eq!(g.resources(team), 1475);
    assert_eq!(g.ore(team), 200);
    assert_eq!(
        g.building(b).unwrap().tasks.front(),
        Some(&BuildingTask::MakeScout)
    );
    g.cancel_building_tasks(team, &[b], 1);
    assert_eq!(g.building(b).unwrap().timer, 0);
    assert_eq!(g.resources(team), 1500);
    for _ in 0..300 {
        g.update_buildings();
    }
    assert!(g.building(a).unwrap().speed_upgrade && g.building(b).unwrap().speed_upgrade);
    assert!(!g.can_queue_task(team, b, BuildingTask::UpgradeSpeed));
    assert!(g.queue_building_task(team, b, BuildingTask::MakeRanged));
    for _ in 0..90 {
        g.update_buildings();
    }
    let units = g.team_units(team);
    assert_eq!(units.len(), 1);
    assert_eq!(g.unit_kind(units[0]), UnitKind::Ranged);
    assert!((g.unit_speed(units[0]).unwrap() - s!(27)).abs() < s!(0.01));
}

#[test]
fn completed_tower_only_attacks_visible_hostile_units() {
    let mut g = Game::new(SimVec2::from_ints(320, 320));
    let a = g.spawn_team();
    let b = g.spawn_team();
    assert!(g.place_building(a, SimVec2::from_ints(64, 64), BuildingKind::Tower));
    let tower = g.buildings().next().unwrap().id;
    let friendly = g.spawn_worker(SimVec2::from_ints(94, 64), TeamMember(a));
    let enemy = g.spawn_worker(SimVec2::from_ints(120, 64), TeamMember(b));
    g.entities.get::<&mut Construction>(tower).unwrap().0 = 1;
    g.combat();
    assert_eq!(g.entities.get::<&Health>(enemy).unwrap().current, s!(100));
    g.entities.get::<&mut Construction>(tower).unwrap().0 = 0;
    g.combat();
    assert_eq!(
        g.entities.get::<&Health>(friendly).unwrap().current,
        s!(100)
    );
    assert_eq!(g.entities.get::<&Health>(enemy).unwrap().current, s!(82));
    g.combat();
    assert_eq!(g.entities.get::<&Health>(enemy).unwrap().current, s!(82));
}

#[test]
fn gameplay5_replay_matches_across_worker_counts() {
    fn run() -> Vec<u64> {
        let mut g = Game::new(SimVec2::from_ints(320, 320));
        let team = TeamMember(g.spawn_team());
        let units: Vec<_> = UnitKind::ALL
            .into_iter()
            .enumerate()
            .map(|(i, k)| g.spawn_typed_unit(SimVec2::from_ints(40, 40 + 12 * i as i32), team, k))
            .collect();
        g.queue_command(
            1,
            Command::Patrol {
                units: units.clone(),
                destination: SimVec2::from_ints(240, 240),
                append: false,
            },
        )
        .unwrap();
        g.queue_command(
            20,
            Command::HoldPosition {
                units: units.clone(),
            },
        )
        .unwrap();
        g.queue_command(
            30,
            Command::Order {
                units,
                destination: SimVec2::from_ints(200, 80),
                append: false,
            },
        )
        .unwrap();
        (0..70)
            .map(|_| {
                g.update();
                g.state_hash()
            })
            .collect()
    }
    let run_on = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
            .install(run)
    };
    assert_eq!(run_on(1), run_on(4));
}

#[test]
fn gameplay6_armor_is_flat_per_hit() {
    let mut health = Health::armored(s!(100), s!(3));
    health.apply_damage(s!(10));
    assert_eq!(health.current, s!(93));
    health.apply_damage(s!(2));
    assert_eq!(health.current, s!(93));
    assert_eq!(UnitKind::Heavy.stats().armor, s!(2));
    assert_eq!(BuildingType::Headquarters.stats().armor, s!(3));
    assert_eq!(BuildingType::Warehouse.stats().armor, s!(1));
}

#[test]
fn gameplay6_ore_research_reserves_and_refunds_both_balances() {
    let mut g = Game::new(SimVec2::from_ints(320, 320));
    let team = g.spawn_team();
    g.set_starting_resources(team, 1000);
    g.set_starting_ore(team, 500);
    g.economy_state.initial_ore = 10000;
    assert!(g.place_building(
        team,
        SimVec2::from_ints(64, 64),
        BuildingType::Producer.kind(20)
    ));
    let id = g.buildings().next().unwrap().id;
    assert_eq!(g.task_ore_cost(BuildingTask::UnlockCannon), 500);
    assert!(g.queue_building_task(team, id, BuildingTask::UnlockCannon));
    assert_eq!(g.ore(team), 0);
    assert!(!g.can_queue_task(team, id, BuildingTask::MakeHeavy));
    g.cancel_building_tasks(team, &[id], 1);
    assert_eq!(g.ore(team), 500);
    assert_eq!(g.resources(team), 1000);
    assert!(g.queue_building_task(team, id, BuildingTask::MakeHeavy));
    assert_eq!(g.ore(team), 400);
    assert_eq!(g.resources(team), 900);
}

#[test]
fn queued_patrol_executes_prefix_once() {
    let mut game = Game::new(SimVec2::from_ints(320, 320));
    let team = TeamMember(game.spawn_team());
    let origin = SimVec2::from_ints(40, 40);
    let waypoint = SimVec2::from_ints(100, 100);
    let goal = SimVec2::from_ints(200, 200);
    let id = game.spawn_typed_unit(origin, team, UnitKind::Scout);
    game.order([id], waypoint, false);
    game.patrol_with_append(vec![id], goal, true);
    let orders = game.entities.get::<&Tasks>(id).unwrap().queue.clone();
    assert_eq!(orders.len(), 3);
    for (&order, destination) in orders.iter().zip([waypoint, goal, waypoint]) {
        game.navigation.flows.insert(
            order,
            FlowField::new(
                &game.map,
                destination,
                &vec![0; game.map.tiles.get_tile_count()],
            ),
        );
    }
    game.entities.get::<&mut Position>(id).unwrap().0 = waypoint;
    game.advance_tasks();
    assert_eq!(
        game.entities
            .get::<&Tasks>(id)
            .unwrap()
            .queue
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        vec![orders[1], orders[2]]
    );
    game.entities.get::<&mut Position>(id).unwrap().0 = goal;
    game.advance_tasks();
    assert_eq!(
        game.entities
            .get::<&Tasks>(id)
            .unwrap()
            .queue
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        vec![orders[2], orders[1]]
    );
}

#[test]
fn ranged_unit_shoots_across_water_but_not_rock() {
    for (tile, should_shoot) in [
        (crate::map::Tile::Water, true),
        (crate::map::Tile::Rocky, false),
    ] {
        let mut game = Game::new(SimVec2::from_ints(128, 128));
        let a = TeamMember(game.spawn_team());
        let b = TeamMember(game.spawn_team());
        game.spawn_typed_unit(SimVec2::from_ints(24, 40), a, UnitKind::Ranged);
        game.spawn_worker(SimVec2::from_ints(64, 40), b);
        game.map
            .fill_rect(SimVec2::from_ints(40, 32), SimVec2::from_ints(48, 48), tile);
        game.combat();
        assert_eq!(!game.projectiles().is_empty(), should_shoot);
    }
}
