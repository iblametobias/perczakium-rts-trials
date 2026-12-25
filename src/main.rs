use macroquad::{color::colors, input, math::{Vec2, ivec2, vec2}, text};
use perczakium_rts_trials::{camera::Camera, map::Tile, game::{Game, TeamColor, TeamMember}, update_manager::UpdateManager};

#[macroquad::main("RTS Trials")]
async fn main() {
    input::prevent_quit();

    #[allow(unused_assignments)]
    let mut display_size = Vec2::ZERO;
    let mut fullscreen = false;

    let map_border = vec2(1920.0, 1080.0);
    let mut game = Game::new(map_border);
    let mut camera = Camera::new(map_border / 2.0);

    for (min, max) in [
        (vec2(944.0, 272.0),  vec2(976.0, 808.0)),
        (vec2(400.0, 528.0),  vec2(760.0, 552.0)),
        (vec2(1160.0, 528.0), vec2(1520.0, 552.0)),
    ] {
        game.map.fill_rect(min, max, Tile::Wall);
    }

    let teams = [
        game.spawn_team(colors::RED),
        game.spawn_team(colors::BLUE),
        game.spawn_team(colors::PURPLE),
        game.spawn_team(colors::WHITE),
    ];

    let mut team_units: [Vec<hecs::Entity>; 4] = Default::default();

    let mut update_manager = UpdateManager::new(20.0);

    let mut currently_selected = None;

    let team_unit_count = 50i32.pow(2);
    let team_unit_spacing = 4.0;

    let mut spawn_block = |team: usize, center: Vec2| {
        let width = team_unit_count.isqrt();
        let height = team_unit_count / width;

        let block_center = ivec2(width-1, height-1).as_vec2() * team_unit_spacing / 2.0;

        for i in 0..team_unit_count {
            let i_pos = ivec2(i % width, i / width);

            let position = (i_pos.as_vec2() * team_unit_spacing) - block_center + center;

            let u = game.spawn_unit(position, TeamMember(teams[team]));

            team_units[team].push(u);
        }
    };

    let pos = Vec2::splat(240.0);

    let positions = [
        pos,
        map_border - pos,
        vec2(pos.x, map_border.y - pos.y),
        vec2(map_border.x - pos.x, pos.y)
    ];

    for i in 0..4 {
        spawn_block(i, positions[i])
    }

    let tasks: [[usize; 4]; 4] = [
        [0, 1, 2, 3],
        [1, 0, 3, 2],
        [2, 3, 0, 1],
        [3, 2, 1, 0],
    ];
    let mut current_task = 0;

    let mut change_task = |game: &mut Game| {
        current_task = (current_task + 1) % tasks.len();

        for team in 0..4 {
            game.set_task(positions[tasks[current_task][team]], teams[team]);
        }
    };

    change_task(&mut game);

    let unit_count = game.entities.query_mut::<&perczakium_rts_trials::game::Unit>().into_iter().len();
    eprintln!("Unit count: {}", unit_count);


    loop {
        display_size = macroquad::miniquad::window::screen_size().into();

        if input::is_quit_requested() | input::is_key_pressed(input::KeyCode::Escape) {
            let perf = update_manager.take_profiler().get_stats();

            eprintln!("|Benchmark|{unit_count}|{:.2?}|{:.2?}|{:.2?}|", perf.avg, perf.med, perf.p99);
            eprintln!("update\n{}\n", perf);

            for (name, p) in game.take_profilers().into_iter() {
                eprintln!("{name}\n{}\n", p.get_stats());
            }

            break;
        }

        if input::is_key_pressed(input::KeyCode::F11) | input::is_key_pressed(input::KeyCode::F) {
            fullscreen.toggle();
            macroquad::miniquad::window::set_fullscreen(fullscreen);
        }

        if input::is_key_pressed(input::KeyCode::Key1) {
            currently_selected = Some(0);
        }
        if input::is_key_pressed(input::KeyCode::Key2) {
            currently_selected = Some(1);
        }
        if input::is_key_pressed(input::KeyCode::Key3) {
            currently_selected = Some(2);
        }
        if input::is_key_pressed(input::KeyCode::Key4) {
            currently_selected = Some(3);
        }

        if input::is_key_pressed(input::KeyCode::F1) {
            change_task(&mut game);
        }

        // hold B to build walls, V to erase them
        for (key, tile) in [(input::KeyCode::B, Tile::Wall), (input::KeyCode::V, Tile::Open)] {
            if input::is_key_down(key) {
                game.set_tile(camera.to_world_position(input::mouse_position().into()), tile);
            }
        }

        update_manager.update(|dt| {
            game.update(dt);
        });
        update_manager.draw_profiler();

        if let Some(selected) = currently_selected {
            if input::is_mouse_button_pressed(input::MouseButton::Right) {
                game.set_task(
                    camera.to_world_position(input::mouse_position().into()),
                    teams[selected]
                );
            }
            if input::is_key_pressed(input::KeyCode::E) {
                game.unset_task(
                    teams[selected]
                );
            }
        }
        if input::is_mouse_button_pressed(input::MouseButton::Left) {
            currently_selected = None;
        }

        camera.position = map_border / display_size * Vec2::from(input::mouse_position());
        camera.zoom *= 1.2f32.powf(input::mouse_wheel().1);

        if let Some(selected) = currently_selected {
            let &TeamColor(color) = game.entities.query_one_mut::<&TeamColor>(teams[selected]).unwrap();
            text::draw_text(
                "Selected",
                22.0, display_size.y - 22.0,
                20.0,
                color
            );
        }

        game.render(update_manager.get_alpha(), &camera);

        macroquad::window::next_frame().await
    }
}
