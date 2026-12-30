use std::net::{SocketAddr, ToSocketAddrs};

use macroquad::{color::colors, input, math::{Rect, Vec2}, shapes, text};
use perczakium_rts_trials::{
    camera::Camera,
    example::{Config, TEAM_COUNT, TestWorld},
    game::{BuildingType, Command, Game, Renderer},
    map::Tile,
    net::{Client, DEFAULT_PORT, Server},
    presentation::{to_screen, to_sim},
    selection::{SelectMode, Selection},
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
                break;
            }
            text::draw_text("Waiting for players...", 22.0, 40.0, 30.0, colors::WHITE);
            macroquad::window::next_frame().await
        }
    }
    let mut net_error = None;

    let mut scene = TestWorld::new(config);
    let map_border = to_screen(scene.border);
    let mut renderer = Renderer::default();
    let mut camera = Camera::new(map_border / 2.0);

    let team_colors = [colors::RED, colors::BLUE, colors::PURPLE, colors::WHITE];
    for (team, color) in scene.teams.into_iter().zip(team_colors) {
        renderer.set_team_color(team, color);
    }

    let mut update_manager = UpdateManager::new();

    let mut currently_selected = player;
    let mut selection = Selection::default();
    let mut placement = None;

    let unit_count = scene
        .game
        .entities
        .query_mut::<&perczakium_rts_trials::game::Unit>()
        .into_iter()
        .len();
    eprintln!("Unit count: {}", unit_count);

    loop {
        display_size = macroquad::miniquad::window::screen_size().into();

        let cancel = input::is_key_pressed(input::KeyCode::Escape) && placement.is_some();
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
        let over_build_ui = currently_selected.is_some() && buttons.iter().any(|(rect, _)| rect.contains(mouse));
        if currently_selected.is_some() && !cancel {
            for (key, kind) in [(input::KeyCode::G, BuildingType::Gatherer), (input::KeyCode::P, BuildingType::Producer)] {
                if input::is_key_pressed(key) {
                    placement = Some(kind);
                    selection.cancel_drag();
                }
            }
            if input::is_mouse_button_pressed(input::MouseButton::Left) {
                for &(rect, kind) in &buttons {
                    if rect.contains(mouse) {
                        placement = if placement == kind { None } else { kind };
                        selection.cancel_drag();
                    }
                }
            }
        }

        // Use the same camera for input and the preview.
        if !over_build_ui {
            camera.position = map_border / display_size * mouse;
            camera.zoom *= 1.2f32.powf(input::mouse_wheel().1);
        }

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
        if let Some(selected) = currently_selected {
            let team = scene.teams[selected];
            let mouse = Vec2::from(input::mouse_position());
            let world = camera.to_world_position(mouse);
            let shift = input::is_key_down(input::KeyCode::LeftShift)
                || input::is_key_down(input::KeyCode::RightShift);
            let ctrl = input::is_key_down(input::KeyCode::LeftControl)
                || input::is_key_down(input::KeyCode::RightControl);

            if let Some(kind) = placement {
                if input::is_mouse_button_pressed(input::MouseButton::Right) {
                    placement = None;
                } else if !over_build_ui && input::is_mouse_button_pressed(input::MouseButton::Left) {
                    let center = to_sim(world);
                    if scene.game.can_place_building(center) {
                        issue(&mut net, &mut scene.game, Command::PlaceBuilding { team, center, kind });
                    }
                }
            } else if !over_build_ui && !cancel {
                if input::is_mouse_button_pressed(input::MouseButton::Left) {
                    selection.press(mouse, world);
                }
                if input::is_mouse_button_released(input::MouseButton::Left) {
                    let mode = if shift {
                        SelectMode::Add
                    } else if ctrl {
                        SelectMode::Remove
                    } else {
                        SelectMode::Replace
                    };

                    selection.release(&mut scene.game, team, mouse, world, camera.zoom, mode);
                }
                if input::is_mouse_button_pressed(input::MouseButton::Right) {
                    let units = selection.recipients(&mut scene.game, team);
                    issue(
                        &mut net,
                        &mut scene.game,
                        Command::Order {
                            units,
                            destination: to_sim(world),
                            append: shift,
                        },
                    );
                }
                if input::is_key_pressed(input::KeyCode::E) {
                    let units = selection.recipients(&mut scene.game, team);
                    issue(&mut net, &mut scene.game, Command::ClearOrders { units });
                }
            } else if input::is_mouse_button_released(input::MouseButton::Left) {
                selection.cancel_drag();
            }
        }

        if let Some(selected) = currently_selected {
            let color = team_colors[selected];
            let count = match selection.units.len() {
                0 => "whole team".to_string(),
                n => format!("{n} units"),
            };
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
                    renderer.placement_preview(&scene.game, &camera, center, kind);
                }
            }
            draw_build_buttons(&buttons, placement);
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

fn draw_build_buttons(buttons: &[(Rect, Option<BuildingType>)], placement: Option<BuildingType>) {
    for &(r, kind) in buttons {
        let active = kind.is_some() && placement == kind;
        let fill = if active { colors::DARKGREEN } else { colors::DARKGRAY };
        shapes::draw_rectangle(r.x, r.y, r.w, r.h, fill);
        shapes::draw_rectangle_lines(r.x, r.y, r.w, r.h, 1.0, colors::GRAY);
        let label = match kind {
            Some(BuildingType::Gatherer) => "Gatherer (G)",
            Some(BuildingType::Producer) => "Producer (P)",
            None => "Esc",
        };
        text::draw_text(label, r.x + 7.0, r.y + 25.0, 18.0, colors::WHITE);
    }
    if let Some(kind) = placement {
        let r = buttons[0].0;
        text::draw_text(&format!("Place {}: LMB / RMB cancels", kind.name()), r.x, r.y - 8.0, 15.0, colors::WHITE);
    }
}
