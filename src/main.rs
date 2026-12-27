use macroquad::{color::colors, input, math::Vec2, text};
use perczakium_rts_trials::{
    camera::Camera,
    game::{Command, Game, Renderer, TeamMember},
    map::Tile,
    presentation::{to_screen, to_sim},
    s,
    selection::{SelectMode, Selection},
    sim_math::SimVec2,
    update_manager::UpdateManager,
};

#[macroquad::main("RTS Trials")]
async fn main() {
    input::prevent_quit();

    #[allow(unused_assignments)]
    let mut display_size = Vec2::ZERO;
    let mut fullscreen = false;

    let border = SimVec2::from_ints(1920, 1080);
    let map_border = to_screen(border);
    let mut game = Game::new(border);
    let mut renderer = Renderer::default();
    let mut camera = Camera::new(map_border / 2.0);

    for (min, max) in [
        (SimVec2::from_ints(944, 272), SimVec2::from_ints(976, 808)),
        (SimVec2::from_ints(400, 528), SimVec2::from_ints(760, 552)),
        (SimVec2::from_ints(1160, 528), SimVec2::from_ints(1520, 552)),
    ] {
        game.map.fill_rect(min, max, Tile::Wall);
    }

    let teams = [
        game.spawn_team(),
        game.spawn_team(),
        game.spawn_team(),
        game.spawn_team(),
    ];

    let team_colors = [colors::RED, colors::BLUE, colors::PURPLE, colors::WHITE];
    for (team, color) in teams.into_iter().zip(team_colors) {
        renderer.set_team_color(team, color);
    }

    let mut team_units: [Vec<hecs::Entity>; 4] = Default::default();

    let mut update_manager = UpdateManager::new();

    let mut currently_selected = None;
    let mut selection = Selection::default();

    let team_unit_count = 50i32.pow(2);
    let team_unit_spacing = s!(4);
    let mut spawn_block = |team: usize, center: SimVec2| {
        let width = team_unit_count.isqrt();
        let height = team_unit_count / width;
        let block_center = SimVec2::from_ints(width - 1, height - 1) * team_unit_spacing / s!(2);
        for i in 0..team_unit_count {
            let position = SimVec2::from_ints(i % width, i / width) * team_unit_spacing
                - block_center
                + center;
            let u = game.spawn_unit(position, TeamMember(teams[team]));
            team_units[team].push(u);
        }
    };
    let pos = SimVec2::splat(s!(240));
    let positions = [
        pos,
        border - pos,
        SimVec2::new(pos.x, border.y - pos.y),
        SimVec2::new(border.x - pos.x, pos.y),
    ];

    for i in 0..4 {
        spawn_block(i, positions[i])
    }

    let tasks: [[usize; 4]; 4] = [[0, 1, 2, 3], [1, 0, 3, 2], [2, 3, 0, 1], [3, 2, 1, 0]];
    let mut current_task = 0;

    let mut change_task = |game: &mut Game| {
        current_task = (current_task + 1) % tasks.len();

        for team in 0..4 {
            game.queue_next_command(Command::SetTeamTask {
                team: teams[team],
                destination: positions[tasks[current_task][team]],
            })
            .expect("queue team task");
        }
    };

    change_task(&mut game);

    let unit_count = game
        .entities
        .query_mut::<&perczakium_rts_trials::game::Unit>()
        .into_iter()
        .len();
    eprintln!("Unit count: {}", unit_count);

    loop {
        display_size = macroquad::miniquad::window::screen_size().into();

        if input::is_quit_requested() | input::is_key_pressed(input::KeyCode::Escape) {
            let perf = update_manager.take_profiler().get_stats();

            eprintln!(
                "|Benchmark|{unit_count}|{:.2?}|{:.2?}|{:.2?}|",
                perf.avg, perf.med, perf.p99
            );
            eprintln!("update\n{}\n", perf);

            for (name, p) in game.take_profilers().into_iter() {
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
            if input::is_key_pressed(key) && currently_selected != team {
                currently_selected = team;
                selection.clear();
            }
        }

        if input::is_key_pressed(input::KeyCode::F1) {
            change_task(&mut game);
        }

        // hold B to build walls, V to erase them
        for (key, tile) in [
            (input::KeyCode::B, Tile::Wall),
            (input::KeyCode::V, Tile::Open),
        ] {
            if input::is_key_down(key) {
                game.queue_next_command(Command::SetTile {
                    position: to_sim(camera.to_world_position(input::mouse_position().into())),
                    tile,
                })
                .expect("queue tile edit");
            }
        }

        update_manager.update(|| {
            game.update();
        });
        update_manager.draw_profiler();

        // left click or drag selects: shift adds, ctrl removes
        // right click orders (shift queues), E clears the queue
        if let Some(selected) = currently_selected {
            let team = teams[selected];
            let mouse = Vec2::from(input::mouse_position());
            let world = camera.to_world_position(mouse);
            let shift = input::is_key_down(input::KeyCode::LeftShift)
                || input::is_key_down(input::KeyCode::RightShift);
            let ctrl = input::is_key_down(input::KeyCode::LeftControl)
                || input::is_key_down(input::KeyCode::RightControl);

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

                selection.release(&mut game, team, mouse, world, camera.zoom, mode);
            }
            if input::is_mouse_button_pressed(input::MouseButton::Right) {
                let units = selection.recipients(&mut game, team);
                game.queue_next_command(Command::Order {
                    units,
                    destination: to_sim(world),
                    append: shift,
                })
                .expect("queue order");
            }
            if input::is_key_pressed(input::KeyCode::E) {
                let units = selection.recipients(&mut game, team);
                game.queue_next_command(Command::ClearOrders { units })
                    .expect("queue clear orders");
            }
        }

        camera.position = map_border / display_size * Vec2::from(input::mouse_position());
        camera.zoom *= 1.2f32.powf(input::mouse_wheel().1);

        if let Some(selected) = currently_selected {
            let color = team_colors[selected];
            let count = match selection.units.len() {
                0 => "whole team".to_string(),
                n => format!("{n} units"),
            };
            text::draw_text(
                format!("Selected: {count}"),
                22.0,
                display_size.y - 22.0,
                20.0,
                color,
            );
        }

        renderer.render(&game, update_manager.get_alpha(), &camera, &selection.units);
        selection.draw_box(Vec2::from(input::mouse_position()), &camera);

        macroquad::window::next_frame().await
    }
}
