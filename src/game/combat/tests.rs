use super::*;

const GUN: Ranged = Ranged {
    attack: Attack {
        damage: s!(10),
        reload: 5,
        min_range: s!(4),
        range: s!(40),
    },
    speed: s!(80),
    radius: s!(0.4),
    ttl: 12,
};
const BLADE: Attack = Attack {
    damage: s!(10),
    reload: 5,
    min_range: s!(0),
    range: s!(1),
};

fn game() -> (Game, hecs::Entity, hecs::Entity) {
    let mut game = Game::new(SimVec2::from_ints(320, 320));
    let a = game.spawn_team();
    let b = game.spawn_team();
    (game, a, b)
}

fn unit(game: &mut Game, team: hecs::Entity, x: i32, weapons: Weapons) -> hecs::Entity {
    let unit = game.spawn_unit(SimVec2::from_ints(x, 100), TeamMember(team));
    game.entities.insert_one(unit, weapons).unwrap();
    unit
}

fn health(game: &Game, unit: hecs::Entity) -> SimScalar {
    game.entities.get::<&Health>(unit).unwrap().current
}

fn run(game: &mut Game, ticks: usize) {
    for _ in 0..ticks {
        game.update();
    }
}

const NONE: Weapons = Weapons::new(None, None);
const MELEE: Weapons = Weapons::new(Some(BLADE), None);
const SHOOTER: Weapons = Weapons::new(None, Some(GUN));

#[test]
fn melee_range_is_edge_to_edge_and_reloads() {
    // radius 1.6: centres 4 apart leave a gap of 0.8, 5 apart a gap of 1.8
    for (distance, expected) in [(4, 80), (5, 100)] {
        let (mut game, a, b) = game();
        unit(&mut game, a, 100, MELEE);
        let victim = unit(&mut game, b, 100 + distance, NONE);
        run(&mut game, 6); // attacks on ticks 1 and 6
        assert_eq!(health(&game, victim), SimScalar::from_num(expected));
    }
}

#[test]
fn ranged_respects_min_range_and_friends() {
    let (mut game, a, b) = game();
    unit(&mut game, a, 100, SHOOTER);
    let close = unit(&mut game, b, 105, NONE);
    let friend = unit(&mut game, a, 115, NONE);
    let far = unit(&mut game, b, 130, NONE);
    run(&mut game, 5);
    // aimed past the near enemy's min range, but that enemy is in the way
    assert_eq!(health(&game, close), s!(90));
    assert_eq!(health(&game, friend), s!(100));
    assert_eq!(health(&game, far), s!(100));

    game.entities.despawn(close).unwrap();
    game.combat_state.projectiles.clear();
    run(&mut game, 20);
    assert_eq!(health(&game, friend), s!(100));
    assert!(health(&game, far) < s!(100));
}

#[test]
fn walls_block_targeting_and_shots() {
    let (mut game, a, b) = game();
    unit(&mut game, a, 100, SHOOTER);
    let victim = unit(&mut game, b, 130, NONE);
    game.update();
    assert_eq!(game.projectiles().len(), 1);

    game.set_tile(SimVec2::from_ints(116, 100), crate::map::Tile::Wall);
    run(&mut game, 20);
    assert!(game.projectiles().is_empty());
    assert_eq!(health(&game, victim), s!(100));
}

#[test]
fn a_fast_shot_cannot_tunnel() {
    let (mut game, a, b) = game();
    let mut gun = GUN;
    gun.speed = s!(1600); // 80 per tick
    unit(&mut game, a, 100, Weapons::new(None, Some(gun)));
    let victim = unit(&mut game, b, 120, NONE);
    game.update();
    assert_eq!(health(&game, victim), s!(90));
}

#[test]
fn equal_distances_go_to_the_lower_id() {
    let (mut game, a, b) = game();
    let mut spear = BLADE;
    spear.range = s!(4);
    unit(&mut game, a, 100, Weapons::new(Some(spear), None));
    // far enough apart that avoidance moves nobody
    let first = unit(&mut game, b, 94, NONE);
    let second = unit(&mut game, b, 106, NONE);
    game.update();
    assert_eq!(health(&game, first), s!(90));
    assert_eq!(health(&game, second), s!(100));
}

#[test]
fn moving_units_hold_fire() {
    let (mut game, a, b) = game();
    let attacker = unit(&mut game, a, 100, SHOOTER);
    unit(&mut game, b, 130, NONE);
    game.order([attacker], SimVec2::from_ints(100, 300), false);
    run(&mut game, 5);
    assert!(game.projectiles().is_empty());

    // and shoot again once holding the post
    run(&mut game, 400);
    let target = unit(&mut game, b, 100, NONE);
    let post = game.entities.get::<&Position>(attacker).unwrap().0;
    game.entities.get::<&mut Position>(target).unwrap().0 = post + vec2(s!(20), s!(0));
    run(&mut game, 10);
    assert!(health(&game, target) < s!(100));
}

#[test]
fn the_dead_are_safe_to_order_and_select() {
    let (mut game, a, b) = game();
    let doomed = unit(&mut game, a, 100, NONE);
    let mate = unit(&mut game, a, 60, NONE);
    game.order([doomed, mate], SimVec2::from_ints(200, 200), false);
    game.entities.get::<&mut Health>(doomed).unwrap().current = s!(1);
    let killer = unit(&mut game, b, 104, MELEE);
    let mut selection = crate::selection::Selection::default();
    selection.units.extend([doomed, mate]);

    game.update();
    assert!(!game.entities.contains(doomed));
    assert_eq!(selection.recipients(&mut game, a), vec![mate]);
    game.order([doomed, mate, killer], SimVec2::from_ints(60, 60), false);
    game.order([doomed], SimVec2::from_ints(60, 60), true);
    game.clear_orders([doomed]);
    run(&mut game, 50);
}

#[test]
fn hash_covers_combat_state() {
    let (mut game, a, _) = game();
    let u = unit(&mut game, a, 100, SHOOTER);
    let mut last = game.state_hash();
    let mut changed = |game: &Game| {
        let now = game.state_hash();
        assert_ne!(now, last);
        last = now;
    };
    game.entities.get::<&mut Health>(u).unwrap().current -= s!(1);
    changed(&game);
    game.entities
        .get::<&mut Weapons>(u)
        .unwrap()
        .ranged_cooldown = 3;
    changed(&game);
    game.combat_state.projectiles.push(Projectile {
        splash: false,
        position: SimVec2::ZERO,
        previous: SimVec2::ZERO,
        velocity: SimVec2::X,
        radius: s!(1),
        damage: s!(1),
        ttl: 1,
        team: a,
    });
    changed(&game);
}

/// Two idle blocks within range of each other, as hashes per tick
fn battle() -> (Vec<u64>, usize) {
    let (mut game, a, b) = game();
    for (team, left) in [(a, 100), (b, 130)] {
        for i in 0..100 {
            let at = SimVec2::from_ints(left + i % 10 * 4, 100 + i / 10 * 4);
            game.spawn_unit(at, TeamMember(team));
        }
    }
    let hashes = (0..300)
        .map(|_| {
            game.update();
            game.state_hash()
        })
        .collect();
    let alive = game.entities.query::<&Health>().iter().count();
    (hashes, alive)
}

#[test]
fn battles_are_deterministic_across_thread_counts() {
    let on = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(battle)
    };
    let one = on(1);
    assert!(one.1 < 200, "nobody died");
    assert_eq!(one, on(4));
    assert_eq!(one, on(7));
}

#[test]
fn melee_and_ranged_damage_buildings_and_release_their_tiles() {
    use crate::game::BuildingType;
    for (x, weapons) in [(94, MELEE), (75, SHOOTER)] {
        let (mut game, a, b) = game();
        // min x=96, min y=88; the attacker is outside the footprint.
        let center = SimVec2::from_ints(112, 104);
        assert!(game.place_building(b, center, BuildingType::Warehouse.kind(20)));
        let id = game.buildings().next().unwrap().id;
        unit(&mut game, a, x, weapons);
        run(&mut game, 12);
        assert!(game.building(id).unwrap().health.current < s!(300));
        run(&mut game, 200);
        assert!(game.building(id).is_none());
        assert!(game.map.is_open(game.map.tiles.position_to_tile(center)));
    }
}

#[test]
fn wall_shields_buildings_and_friendly_buildings_are_not_targeted() {
    use crate::game::BuildingType;
    let (mut game, a, b) = game();
    let center = SimVec2::from_ints(136, 104);
    assert!(game.place_building(b, center, BuildingType::Warehouse.kind(20)));
    let id = game.buildings().next().unwrap().id;
    let friendly_center = SimVec2::from_ints(64, 104);
    assert!(game.place_building(a, friendly_center, BuildingType::Warehouse.kind(20)));
    let friendly = game.buildings().nth(1).unwrap().id;
    unit(&mut game, a, 88, SHOOTER);
    game.set_tile(SimVec2::from_ints(104, 100), crate::map::Tile::Wall);
    run(&mut game, 20);
    assert_eq!(game.building(id).unwrap().health.current, s!(300));
    assert_eq!(game.building(friendly).unwrap().health.current, s!(300));
}

#[test]
fn attack_move_engages_and_resumes_after_target_dies() {
    let (mut game, a, b) = game();
    let attacker = unit(&mut game, a, 60, SHOOTER);
    let enemy = unit(&mut game, b, 90, NONE);
    game.entities.get::<&mut Health>(enemy).unwrap().current = s!(10);
    game.attack_move(vec![attacker], SimVec2::from_ints(230, 100), false);
    run(&mut game, 15);
    assert!(!game.entities.contains(enemy));
    run(&mut game, 200);
    assert!(game.entities.get::<&Position>(attacker).unwrap().0.x > s!(160));
}

#[test]
fn explicit_target_ignores_closer_enemy_and_finishes_on_death() {
    let (mut game, a, b) = game();
    let attacker = unit(&mut game, a, 60, SHOOTER);
    let closer = game.spawn_unit(SimVec2::from_ints(60, 80), TeamMember(b));
    game.entities.insert_one(closer, NONE).unwrap();
    let enemy = unit(&mut game, b, 90, NONE);
    game.entities.get::<&mut Health>(enemy).unwrap().current = s!(10);
    game.attack_target(vec![attacker], enemy, false);
    run(&mut game, 9);
    assert!(!game.entities.contains(enemy));
    assert_eq!(health(&game, closer), s!(100));
    assert!(
        game.entities
            .get::<&Tasks>(attacker)
            .unwrap()
            .queue
            .is_empty()
    );
}

#[test]
fn cannon_minimum_range_forward_and_inverse_square_damage() {
    assert_eq!(splash_damage(s!(35), s!(0)), s!(35));
    assert_eq!(splash_damage(s!(35), s!(256)), s!(8.75));
    let (mut game, a, b) = game();
    let cannon = game.spawn_cannon(SimVec2::from_ints(280, 100), TeamMember(a));
    let close = unit(&mut game, b, 160, NONE);
    run(&mut game, 5);
    assert!(game.projectiles().is_empty());
    assert_eq!(health(&game, close), s!(100));
    game.entities.despawn(close).unwrap();
    let far = unit(&mut game, b, 40, NONE);
    run(&mut game, 1);
    assert!(game.projectiles().is_empty()); // facing +X, target behind
    run(&mut game, 30);
    assert_eq!(health(&game, far), s!(65));
    assert_eq!(
        game.entities
            .get::<&super::super::Collider>(cannon)
            .unwrap()
            .radius,
        s!(1.6) * s!(2)
    );
    assert_eq!(
        game.entities.get::<&super::super::Mass>(cannon).unwrap().0,
        s!(4)
    );
    assert!((game.unit_speed(cannon).unwrap() - s!(10)).abs() < s!(0.01));
}

#[test]
fn attack_move_pursues_visible_enemy_outside_weapon_range_and_resumes() {
    let (mut game, a, b) = game();
    let attacker = unit(&mut game, a, 60, MELEE);
    let enemy = game.spawn_unit(SimVec2::from_ints(60, 145), TeamMember(b));
    game.entities.insert_one(enemy, NONE).unwrap();
    game.entities.get::<&mut Health>(enemy).unwrap().current = s!(10);
    game.attack_move(vec![attacker], SimVec2::from_ints(230, 100), false);
    game.update();
    assert_eq!(
        game.entities.get::<&Tasks>(attacker).unwrap().combat_target,
        Some(enemy)
    );
    run(&mut game, 100);
    assert!(
        !game.entities.contains(enemy),
        "melee unit must chase off its original route"
    );
    run(&mut game, 200);
    assert!(game.entities.get::<&Position>(attacker).unwrap().0.x > s!(160));
}

#[test]
fn attack_move_keeps_target_and_respects_vision() {
    let (mut game, a, b) = game();
    let attacker = unit(&mut game, a, 60, MELEE);
    let first = unit(&mut game, b, 90, NONE);
    let second = unit(&mut game, b, 160, NONE);
    game.entities
        .get::<&mut super::super::VisionRange>(attacker)
        .unwrap()
        .0 = s!(35);
    game.attack_move(vec![attacker], SimVec2::from_ints(230, 100), false);
    game.update();
    assert_eq!(
        game.entities.get::<&Tasks>(attacker).unwrap().combat_target,
        Some(first)
    );
    game.entities.get::<&mut Position>(second).unwrap().0 = SimVec2::from_ints(60, 110);
    game.update();
    assert_eq!(
        game.entities.get::<&Tasks>(attacker).unwrap().combat_target,
        Some(first)
    );
    game.entities.despawn(first).unwrap();
    game.update();
    assert_eq!(
        game.entities.get::<&Tasks>(attacker).unwrap().combat_target,
        Some(second)
    );
    game.entities.get::<&mut Position>(second).unwrap().0 = SimVec2::from_ints(280, 280);
    game.update();
    assert!(
        game.entities
            .get::<&Tasks>(attacker)
            .unwrap()
            .combat_target
            .is_none()
    );
}

#[test]
fn explicit_melee_target_pursues_even_outside_vision() {
    let (mut game, a, b) = game();
    let attacker = unit(&mut game, a, 60, MELEE);
    let target = unit(&mut game, b, 180, NONE);
    game.entities.get::<&mut Health>(target).unwrap().current = s!(10);
    game.attack_target(vec![attacker], target, false);
    game.update();
    assert_eq!(
        game.entities.get::<&Tasks>(attacker).unwrap().combat_target,
        Some(target)
    );
    run(&mut game, 170);
    assert!(!game.entities.contains(target));
    assert!(
        game.entities
            .get::<&Tasks>(attacker)
            .unwrap()
            .queue
            .is_empty()
    );
}

#[test]
fn enemy_click_has_minimum_hitbox_and_ignores_allies() {
    let (mut game, a, b) = game();
    let scout = game.spawn_typed_unit(
        SimVec2::from_ints(100, 100),
        TeamMember(b),
        super::super::UnitKind::Scout,
    );
    unit(&mut game, a, 103, NONE);
    assert_eq!(
        game.attack_target_at(a, SimVec2::from_ints(103, 100), s!(0)),
        Some(scout)
    );
    assert_eq!(
        game.attack_target_at(a, SimVec2::from_ints(109, 100), s!(0)),
        None
    );
    assert_eq!(
        game.attack_target_at(a, SimVec2::from_ints(109, 100), s!(12)),
        Some(scout)
    );
}

#[test]
fn every_unit_kind_has_vision_and_hashes_it() {
    use super::super::{UnitKind, VisionRange};
    let (mut game, a, _) = game();
    for kind in UnitKind::ALL {
        let id = game.spawn_typed_unit(SimVec2::from_ints(100, 100), TeamMember(a), kind);
        assert_eq!(
            game.entities.get::<&VisionRange>(id).unwrap().0,
            kind.vision_range()
        );
        let hash = game.state_hash();
        game.entities.get::<&mut VisionRange>(id).unwrap().0 += s!(1);
        assert_ne!(hash, game.state_hash());
    }
}

#[test]
fn attack_move_does_not_acquire_through_walls_or_interrupt_move_orders() {
    let (mut game, a, b) = game();
    let attacker = unit(&mut game, a, 60, MELEE);
    let enemy = unit(&mut game, b, 90, NONE);
    let destination = SimVec2::from_ints(60, 200);
    game.set_tile(SimVec2::from_ints(76, 100), crate::map::Tile::Wall);
    game.attack_move(vec![attacker], destination, false);
    game.update();
    assert!(
        game.entities
            .get::<&Tasks>(attacker)
            .unwrap()
            .combat_target
            .is_none()
    );
    game.set_tile(SimVec2::from_ints(76, 100), crate::map::Tile::Open);
    game.update();
    assert_eq!(
        game.entities.get::<&Tasks>(attacker).unwrap().combat_target,
        Some(enemy)
    );
    game.order(vec![attacker], destination, false);
    game.update();
    let tasks = game.entities.get::<&Tasks>(attacker).unwrap();
    assert!(tasks.combat_target.is_none() && tasks.pursuit.is_none() && !tasks.engaged);
}
