use macroquad::{color::colors, input, math::{Vec2, ivec2, vec2}, text};
use perczakium_rts_trials::{camera::Camera, game::{Game, TeamColor, TeamMember}, update_manager::UpdateManager};

#[macroquad::main("RTS Trials")]
async fn main() {
    input::prevent_quit();

    let map_border = vec2(1920.0, 1080.0);
    let mut game = Game::new(map_border);
    let mut camera = Camera::new(map_border / 2.0);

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
        if input::is_quit_requested() {
            let perf = update_manager.take_profiler().get_stats();
            eprintln!("{}", perf);
            break;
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

        camera.position = input::mouse_position().into();
        camera.zoom *= 1.2f32.powf(input::mouse_wheel().1);

        if let Some(selected) = currently_selected {
            let &TeamColor(color) = game.entities.query_one_mut::<&TeamColor>(teams[selected]).unwrap();
            text::draw_text(
                "Selected",
                22.0, map_border.y - 22.0,
                20.0,
                color
            );
        }

        game.render(update_manager.get_alpha(), &camera);

        macroquad::window::next_frame().await
    }
}
