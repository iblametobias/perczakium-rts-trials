use std::net::{SocketAddr, ToSocketAddrs};

use macroquad::{color::colors, input, math::{Rect, Vec2}, shapes, text};
use perczakium_rts_trials::{
    camera::Camera,
    example::{Config, TEAM_COUNT, TEST_UNIT_SPEED, TestWorld},
    game::{BuildingKind, BuildingTask, BuildingType, Command, Game, Health, Renderer, Weapons},
    map::Tile,
    net::{Client, DEFAULT_PORT, Server},
    presentation::{to_screen, to_sim},
    selection::{SelectMode, Selection, SelectionHit},
    update_manager::UpdateManager,
};

const USAGE: &str = "usage: [--host [players] | --join address[:port]]";

/// `--host` also returns the server, which stops when dropped
fn connect() -> Result<(Option<Server>, Option<Client>), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] => Ok((None, None)),
        ["--host", rest @ ..] if rest.len() <= 1 => {
            let players = rest.first().map_or(Ok(2), |n| n.parse()).ok();
            let players = players
                .filter(|n| (1..=TEAM_COUNT).contains(n))
                .ok_or(USAGE)?;
            let server = Server::spawn(
                ([0, 0, 0, 0], DEFAULT_PORT).into(),
                players,
                Config::default(),
            )
            .map_err(|e| e.to_string())?;
            let client = Client::connect(([127, 0, 0, 1], DEFAULT_PORT).into())?;
            Ok((Some(server), Some(client)))
        }
        ["--join", address] => {
            let address = address
                .to_socket_addrs()
                .or_else(|_| (*address, DEFAULT_PORT).to_socket_addrs())
                .map_err(|e| e.to_string())?
                .find(SocketAddr::is_ipv4)
                .ok_or("no IPv4 address")?;
            Ok((None, Some(Client::connect(address)?)))
        }
        _ => Err(USAGE.into()),
    }
}

/// Online, a command goes through the server instead of straight into the game
fn issue(net: &mut Option<Client>, game: &mut Game, command: Command) {
    match net {
        Some(client) => client.send_command(&command),
        None => game.queue_next_command(command).expect("queue command"),
    }
}

#[macroquad::main("RTS Trials")]
async fn main() {
    input::prevent_quit();

    #[allow(unused_assignments)]
    let mut display_size = Vec2::ZERO;
    let mut fullscreen = false;

    let (_server, mut net) = match connect() {
        Ok(session) => session,
        Err(error) => return eprintln!("{error}"),
    };

    let mut config = Config::default();
    let mut player = None;
    let mut players = 4;
    let mut seed = perczakium_rts_trials::example::fresh_seed();
    if let Some(client) = &mut net {
        loop {
            if input::is_quit_requested() | input::is_key_pressed(input::KeyCode::Escape) {
                return;
            }
            if let Err(error) = client.poll().and_then(|()| client.flush()) {
                return eprintln!("connection failed: {error}");
            }
            if let Some(start) = client.start() {
                config = start.config;
                player = Some(start.player);
                players = start.players;
                seed = start.seed;
                break;
            }
            text::draw_text("Waiting for players...", 22.0, 40.0, 30.0, colors::WHITE);
            macroquad::window::next_frame().await
        }
    }
    let mut net_error = None;

    let mut scene = TestWorld::with_players(config, players, seed);
    let map_border = to_screen(scene.border);
    let mut renderer = Renderer::default();
    let mut camera = Camera::new(map_border / 2.0);
    let initial_view = Vec2::from(macroquad::miniquad::window::screen_size());
    camera.zoom = (initial_view.x / map_border.x).min(initial_view.y / map_border.y).clamp(0.05, 1.0);

    let team_colors = [colors::RED, colors::BLUE, colors::PURPLE, colors::WHITE];
    for (team, color) in scene.teams.into_iter().zip(team_colors) {
        renderer.set_team_color(team, color);
    }

    let mut update_manager = UpdateManager::new();

    let mut currently_selected = player;
    let mut selection = Selection::default();
    let mut placement = None;
    let mut last_click: Option<(f64, SelectionHit, Vec2)> = None;
    let mut pan_last: Option<Vec2> = None;
    let mut attack_mode = false;

    let unit_count = scene
        .game
        .entities
        .query_mut::<&perczakium_rts_trials::game::Unit>()
        .into_iter()
        .len();
    eprintln!("Unit count: {}", unit_count);

    loop {
        display_size = macroquad::miniquad::window::screen_size().into();

        let cancel = input::is_key_pressed(input::KeyCode::Escape) && (placement.is_some() || attack_mode);
        if cancel { attack_mode = false; }
        if input::is_key_pressed(input::KeyCode::A) && placement.is_none() { attack_mode = !attack_mode; }
        if cancel { placement = None; }
        if input::is_quit_requested() || (input::is_key_pressed(input::KeyCode::Escape) && !cancel) {
            let perf = update_manager.take_profiler().get_stats();

            eprintln!(
                "|Benchmark|{unit_count}|{:.2?}|{:.2?}|{:.2?}|",
                perf.avg, perf.med, perf.p99
            );
            eprintln!("update\n{}\n", perf);

            for (name, p) in scene.game.take_profilers().into_iter() {
                eprintln!("{name}\n{}\n", p.get_stats());
            }

            break;
        }

        if input::is_key_pressed(input::KeyCode::F11) | input::is_key_pressed(input::KeyCode::F) {
            fullscreen = !fullscreen; // `fullscreen.toggle()`
            macroquad::miniquad::window::set_fullscreen(fullscreen);
        }

        // 1-4 take control of a team, 0 lets go
        for (key, team) in [
            (input::KeyCode::Key1, Some(0)),
            (input::KeyCode::Key2, Some(1)),
            (input::KeyCode::Key3, Some(2)),
            (input::KeyCode::Key4, Some(3)),
            (input::KeyCode::Key0, None),
        ] {
            if player.is_none() && input::is_key_pressed(key) && currently_selected != team {
                currently_selected = team;
                selection.clear();
                placement = None;
                last_click = None;
            }
        }

        if net_error.is_none() {
            net_error = net.as_mut().and_then(|client| client.poll().err());
        }

        if player.is_none() && input::is_key_pressed(input::KeyCode::F1) {
            scene.cycle_tasks();
        }

        let mouse = Vec2::from(input::mouse_position());
        let buttons = build_buttons(display_size);
        let (task_button, cannon_button) = production_buttons(&buttons);
        let producer_selected = !selection.buildings.is_empty() && selection.buildings.iter().all(|&id|
            scene.game.building(id).is_some_and(|b| matches!(b.kind, BuildingKind::Producer { .. })));
        let building_panel = !selection.buildings.is_empty() && placement.is_none();
        let over_task_ui = building_panel && (task_button.contains(mouse) || (producer_selected && cannon_button.contains(mouse)));
        let unit_panel = unit_info_rect(display_size);
        let over_unit_ui = placement.is_none() && selection.units.len() == 1 && unit_panel.contains(mouse);
        let over_build_ui = currently_selected.is_some() && (over_task_ui || over_unit_ui || buttons.iter().any(|(rect, _)| rect.contains(mouse)));
        if currently_selected.is_some() && !cancel {
            for (key, kind) in [(input::KeyCode::G, BuildingType::Gatherer), (input::KeyCode::P, BuildingType::Producer)] {
                if input::is_key_pressed(key) {
                    placement = Some(kind);
                    selection.cancel_drag();
                    last_click = None;
                }
            }
            if input::is_mouse_button_pressed(input::MouseButton::Left) {
                for &(rect, kind) in &buttons {
                    if rect.contains(mouse) {
                        placement = if placement == kind { None } else { kind };
                        selection.cancel_drag();
                        last_click = None;
                    }
                }
            }
        }

        // A persistent RTS camera, with screen-space pan speed and cursor-anchored zoom.
        let mut direction = Vec2::ZERO;
        if input::is_key_down(input::KeyCode::Left) { direction.x -= 1.0; }
        if input::is_key_down(input::KeyCode::Right) { direction.x += 1.0; }
        if input::is_key_down(input::KeyCode::Up) { direction.y -= 1.0; }
        if input::is_key_down(input::KeyCode::Down) { direction.y += 1.0; }
        if input::is_mouse_button_pressed(input::MouseButton::Middle) && !over_build_ui {
            pan_last = Some(mouse);
        }
        if !input::is_mouse_button_down(input::MouseButton::Middle) { pan_last = None; }
        if let Some(last) = pan_last {
            camera.position -= (mouse - last) / camera.zoom;
            pan_last = Some(mouse);
        } else {
            if !over_build_ui && mouse.x >= 0.0 && mouse.y >= 0.0
                && mouse.x < display_size.x && mouse.y < display_size.y
            {
                const EDGE: f32 = 18.0;
                if mouse.x < EDGE { direction.x -= 1.0; }
                if mouse.x > display_size.x - EDGE { direction.x += 1.0; }
                if mouse.y < EDGE { direction.y -= 1.0; }
                if mouse.y > display_size.y - EDGE { direction.y += 1.0; }
            }
            camera.position += direction.normalize_or_zero() * 650.0
                * macroquad::time::get_frame_time().min(0.05) / camera.zoom;
        }
        if !over_build_ui {
            camera.zoom_at(mouse, 1.2f32.powf(input::mouse_wheel().1), map_border, display_size);
        }
        camera.constrain(map_border, display_size);

        // hold B to build walls, V to erase them
        for (key, tile) in [
            (input::KeyCode::B, Tile::Wall),
            (input::KeyCode::V, Tile::Open),
        ] {
            if placement.is_none() && !over_build_ui && input::is_key_down(key) {
                let position = to_sim(camera.to_world_position(input::mouse_position().into()));
                issue(
                    &mut net,
                    &mut scene.game,
                    Command::SetTile { position, tile },
                );
            }
        }

        match &mut net {
            Some(client) => {
                update_manager.update_buffered(client.ready(), || client.step(&mut scene))
            }
            None => update_manager.update(|| scene.game.update()),
        }
        selection.retain_alive(&scene.game);
        update_manager.draw_profiler();

        // left click or drag selects: shift adds, ctrl removes
        // right click orders (shift queues), E clears the queue
        if let Some(selected) = currently_selected.filter(|&i| scene.game.is_active(scene.teams[i]) && !scene.game.match_finished()) {
            let team = scene.teams[selected];
            let mouse = Vec2::from(input::mouse_position());
            let world = camera.to_world_position(mouse);
            let shift = input::is_key_down(input::KeyCode::LeftShift)
                || input::is_key_down(input::KeyCode::RightShift);
            let ctrl = input::is_key_down(input::KeyCode::LeftControl)
                || input::is_key_down(input::KeyCode::RightControl);

            if input::is_key_pressed(input::KeyCode::Delete) && !selection.buildings.is_empty() {
                issue(&mut net, &mut scene.game, Command::DeleteBuildings { team, buildings: selection.buildings.iter().copied().collect() });
            }
            if let Some(kind) = placement {
                if input::is_mouse_button_pressed(input::MouseButton::Right) {
                    placement = None;
                } else if !over_build_ui && input::is_mouse_button_pressed(input::MouseButton::Left) {
                    let center = to_sim(world);
                    if scene.game.resources(team) >= kind.cost() && scene.game.can_place_building(center) {
                        issue(&mut net, &mut scene.game, Command::PlaceBuilding { team, center, kind });
                    }
                }
            } else if over_task_ui && producer_selected && input::is_mouse_button_pressed(input::MouseButton::Left) {
                let buildings: Vec<_> = selection.buildings.iter().copied().collect();
                let task = if cannon_button.contains(mouse) { BuildingTask::MakeCannon } else { BuildingTask::MakeUnit };
                if buildings.iter().any(|&id| scene.game.can_queue_task(team, id, task)) {
                    issue(&mut net, &mut scene.game, Command::QueueBuildingTasks {
                        team, buildings, task, count: if ctrl { 10 } else { 1 },
                    });
                }
            } else if !over_build_ui && !cancel && pan_last.is_none() {
                if input::is_mouse_button_pressed(input::MouseButton::Left) {
                    selection.press(mouse, world);
                }
                if input::is_mouse_button_released(input::MouseButton::Left) {
                    let mode = if ctrl {
                        SelectMode::Remove
                    } else if shift {
                        SelectMode::Add
                    } else {
                        SelectMode::Replace
                    };

                    let hit = selection.release(&mut scene.game, team, mouse, world, camera.zoom, mode);
                    let now = macroquad::time::get_time();
                    if let Some(unit) = hit {
                        let double = last_click.is_some_and(|(t, id, p)| id == unit && now - t <= 0.35 && mouse.distance(p) <= 16.0);
                        if double {
                            selection.select_visible_like(&mut scene.game, team, unit,
                                camera.to_world_position(Vec2::ZERO), camera.to_world_position(display_size), mode);
                            last_click = None;
                        } else {
                            last_click = Some((now, unit, mouse));
                        }
                    } else { last_click = None; }
                }
                if input::is_mouse_button_pressed(input::MouseButton::Right) {
                    let units = selection.recipients(&mut scene.game, team);
                    let destination = to_sim(world);
                    if !units.is_empty() {
                        let command = if attack_mode {
                            Command::AttackMove { units, destination, append: shift }
                        } else if let Some(target) = scene.game.attack_target_at(team, destination, perczakium_rts_trials::presentation::to_sim_scalar(6.0 / camera.zoom)) {
                            Command::AttackTarget { units, target, append: shift }
                        } else { Command::Order { units, destination, append: shift } };
                        issue(&mut net, &mut scene.game, command);
                    } else if !selection.buildings.is_empty() {
                        issue(&mut net, &mut scene.game, Command::Rally { team, buildings: selection.buildings.iter().copied().collect(), destination });
                    }
                    attack_mode = false;
                }
                if input::is_key_pressed(input::KeyCode::E) {
                    let units = selection.recipients(&mut scene.game, team);
                    if !units.is_empty() { issue(&mut net, &mut scene.game, Command::ClearOrders { units }); }
                }
            } else if input::is_mouse_button_released(input::MouseButton::Left) {
                selection.cancel_drag();
            }
        }

        if let Some(selected) = currently_selected {
            let color = team_colors[selected];
            let count = format!("{} units / {} buildings", selection.units.len(), selection.buildings.len());
            text::draw_text(
                format!(
                    "Selected: {count}   Resources: {}",
                    scene.game.resources(scene.teams[selected])
                ),
                22.0,
                display_size.y - 22.0,
                20.0,
                color,
            );
        }

        renderer.render(
            &scene.game,
            update_manager.get_alpha(),
            &camera,
            &selection.units,
        );
        selection.draw_box(mouse, &camera);
        if currently_selected.is_some() {
            if let Some(kind) = placement {
                if !over_build_ui {
                    let center = to_sim(camera.to_world_position(mouse));
                    renderer.placement_preview(&scene.game, &camera, center, kind, scene.game.resources(scene.teams[currently_selected.unwrap()]) >= kind.cost());
                }
            }
            draw_build_buttons(&buttons, placement);
            if placement.is_none() {
                let buildings: Vec<_> = selection.buildings.iter().filter_map(|&id| scene.game.building(id)).collect();
                for b in &buildings {
                    let p = camera.to_screen_position(to_screen(b.min));
                    let size = b.footprint().to_num::<f32>() * camera.zoom;
                    shapes::draw_rectangle_lines(p.x, p.y, size, size, 2.0, colors::GREEN);
                    if let Some(rally) = b.rally {
                        let q = camera.to_screen_position(to_screen(rally));
                        shapes::draw_line(p.x + size/2.0, p.y + size/2.0, q.x, q.y, 1.5, colors::GREEN);
                        shapes::draw_circle(q.x, q.y, 4.0, colors::GREEN);
                    }
                }
                if !buildings.is_empty() {
                    let r = task_button;
                    shapes::draw_rectangle(r.x, r.y, r.w, r.h, colors::DARKGRAY);
                    let hp: f32 = buildings.iter().map(|b| b.health.current.to_num::<f32>()).sum();
                    let max_hp: f32 = buildings.iter().map(|b| b.health.max.to_num::<f32>()).sum();
                    let queued: usize = buildings.iter().map(|b| b.tasks.len()).sum();
                    let all_producers = buildings.iter().all(|b| matches!(b.kind, BuildingKind::Producer { .. }));
                    let label = if all_producers {
                        let affordable = buildings.iter().any(|b| scene.game.can_queue_building_task(b.team, b.id));
                        let label = if affordable { "Make unit 10" } else { "Unavailable" };
                        format!("{label} | Queue: {queued} | Ctrl x10")
                    } else if buildings.iter().all(|b| matches!(b.kind, BuildingKind::Gatherer { .. })) {
                        format!("{} Gatherers | +{} / 10s", buildings.len(), buildings.len() * 25)
                    } else {
                        if buildings.iter().all(|b| matches!(b.kind, BuildingKind::Headquarters)) { "Headquarters | Defend it".to_owned() } else { format!("{} buildings | Mixed selection", buildings.len()) }
                    };
                    text::draw_text(&label, r.x + 7.0, r.y + 25.0, 15.0, colors::WHITE);
                    if all_producers {
                        let r = cannon_button;
                        shapes::draw_rectangle(r.x, r.y, r.w, r.h, colors::DARKGRAY);
                        let c = if buildings.iter().any(|b| scene.game.can_queue_task(b.team, b.id, BuildingTask::MakeCannon)) { colors::WHITE } else { colors::GRAY };
                        text::draw_text("Make cannon 1000 | RMB rally", r.x + 7.0, r.y + 23.0, 15.0, c);
                    }
                    text::draw_text(&format!("HP: {hp:.0}/{max_hp:.0}"), r.x, r.y - 5.0, 16.0, colors::WHITE);
                }
                if selection.units.len() == 1 && let Some(&id) = selection.units.first() {
                    draw_unit_info(&scene.game, id, unit_panel);
                }
            }
        }

        if attack_mode { text::draw_text("Attack move: right-click destination", 12.0, 90.0, 22.0, colors::YELLOW); }
        if scene.game.match_finished() {
            let label = scene.game.winner().and_then(|winner| scene.teams.iter().position(|&t| t == winner))
                .map_or_else(|| "Draw".to_owned(), |winner| format!("Team {} wins", winner + 1));
            text::draw_text(&label, display_size.x / 2.0 - 100.0, 60.0, 32.0, colors::WHITE);
        }
        if net_error.is_none() {
            net_error = net.as_mut().and_then(|client| client.flush().err());
        }
        let warning = net_error.clone().or_else(|| {
            let tick = net.as_ref()?.desync?;
            Some(format!("DESYNC at tick {tick}"))
        });
        if let Some(warning) = warning {
            text::draw_text(&warning, 12.0, 66.0, 24.0, colors::RED);
        }

        macroquad::window::next_frame().await
    }
}

fn build_buttons(display: Vec2) -> [(Rect, Option<BuildingType>); 3] {
    let x = (display.x - 300.0).max(0.0);
    let y = (display.y - 48.0).max(0.0);
    [
        (Rect::new(x, y, 120.0, 40.0), Some(BuildingType::Gatherer)),
        (Rect::new(x + 124.0, y, 120.0, 40.0), Some(BuildingType::Producer)),
        (Rect::new(x + 248.0, y, 44.0, 40.0), None),
    ]
}

/// Stack production above the building palette. Rendering and hit-testing use
/// these same rectangles, so adding a production row cannot cover the palette.
fn production_buttons(buttons: &[(Rect, Option<BuildingType>); 3]) -> (Rect, Rect) {
    let first = buttons[0].0;
    let last = buttons[2].0;
    let width = last.x + last.w - first.x;
    let cannon = Rect::new(first.x, first.y - 44.0, width, 36.0);
    let unit = Rect::new(first.x, cannon.y - 48.0, width, 40.0);
    (unit, cannon)
}

fn draw_build_buttons(buttons: &[(Rect, Option<BuildingType>)], placement: Option<BuildingType>) {
    for &(r, kind) in buttons {
        let active = kind.is_some() && placement == kind;
        let fill = if active { colors::DARKGREEN } else { colors::DARKGRAY };
        shapes::draw_rectangle(r.x, r.y, r.w, r.h, fill);
        shapes::draw_rectangle_lines(r.x, r.y, r.w, r.h, 1.0, colors::GRAY);
        let label = match kind {
            Some(BuildingType::Gatherer) => "Gatherer 50 (G)",
            Some(BuildingType::Producer) => "Producer 100 (P)",
            Some(BuildingType::Headquarters) => "Headquarters",
            None => "Esc",
        };
        text::draw_text(label, r.x + 5.0, r.y + 25.0, 15.0, colors::WHITE);
    }
    if let Some(kind) = placement {
        let r = buttons[0].0;
        text::draw_text(&format!("Place {}: LMB / RMB cancels", kind.name()), r.x, r.y - 8.0, 15.0, colors::WHITE);
    }
}

fn unit_info_rect(display: Vec2) -> Rect {
    Rect::new(12.0, (display.y - 144.0).max(0.0), 282.0, 108.0)
}

fn draw_unit_info(game: &Game, unit: hecs::Entity, rect: Rect) {
    let Ok(hp) = game.entities.get::<&Health>(unit) else { return };
    let weapons = game.entities.get::<&Weapons>(unit).ok();
    shapes::draw_rectangle(rect.x, rect.y, rect.w, rect.h, colors::DARKGRAY);
    let unit_name = if weapons.as_ref().is_some_and(|w| w.splash) { "Cannon" } else { "Unit" };
    let hp_text = format!("{unit_name} | HP {:.0}/{:.0}", hp.current.to_num::<f32>(), hp.max.to_num::<f32>());
    let fraction = (hp.current.to_num::<f32>() / hp.max.to_num::<f32>()).clamp(0.0, 1.0);
    let x = rect.x + 8.0;
    text::draw_text(&hp_text, x, rect.y + 20.0, 18.0, colors::WHITE);
    shapes::draw_rectangle(x, rect.y + 26.0, rect.w - 16.0, 5.0, colors::GRAY);
    shapes::draw_rectangle(x, rect.y + 26.0, (rect.w - 16.0) * fraction, 5.0, colors::GREEN);
    text::draw_text(&format!("Max speed: {:.0} / s", TEST_UNIT_SPEED.to_num::<f32>()), x, rect.y + 47.0, 16.0, colors::WHITE);
    if let Some(weapons) = weapons {
        for (row, label, attack) in [(0, "Melee", weapons.melee), (1, if weapons.splash { "AoE @1 tile" } else { "Ranged" }, weapons.ranged.map(|r| r.attack))] {
            if let Some(a) = attack {
                text::draw_text(&format!("{label}: {:.0} dmg | {:.0} rng | {:.1}s", a.damage.to_num::<f32>(), a.range.to_num::<f32>(), a.reload as f32 / 20.0), x, rect.y + 69.0 + row as f32 * 19.0, 16.0, colors::WHITE);
            }
        }
    }
}

#[cfg(test)]
mod hud_tests {
    use super::*;

    #[test]
    fn production_buttons_do_not_cover_building_palette() {
        for (w, h) in [(320.0, 240.0), (640.0, 360.0), (1366.0, 768.0), (1920.0, 1080.0), (720.0, 1280.0)] {
            let palette = build_buttons(Vec2::new(w, h));
            let (unit, cannon) = production_buttons(&palette);
            assert!(unit.y >= 0.0);
            assert_eq!(unit.y + unit.h + 8.0, cannon.y);
            for (button, _) in palette {
                assert_eq!(cannon.y + cannon.h + 8.0, button.y);
                assert!(button.x >= 0.0 && button.x + button.w <= w);
            }
        }
    }
}
