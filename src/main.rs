use std::{
    collections::{BTreeMap, BTreeSet},
    sync::mpsc,
};

use macroquad::{
    color::colors,
    input,
    math::{Rect, Vec2},
    shapes, text,
};
use perczakium_rts_trials::{
    camera::Camera,
    example::{Config, TEAM_COUNT, TestWorld},
    game::{
        Building, BuildingInfo, BuildingTask, BuildingType, Command, Game, Health, Renderer,
        Weapons,
    },
    keybinds::Keybinds,
    map::Tile,
    net::{Client, DEFAULT_PORT, Server},
    presentation::{to_screen, to_sim},
    selection::{SelectMode, Selection, SelectionHit},
    sim_math::TICKS_PER_SECOND,
    update_manager::UpdateManager,
};

mod menu;
use menu::{Launch, MainMenu};

/// The host server lives for the duration of a session, and stops when dropped.
async fn connect(
    launch: &Launch,
    fullscreen: &mut bool,
) -> Result<Option<(Option<Server>, Option<Client>)>, String> {
    match launch {
        Launch::Offline | Launch::Sandbox => Ok(Some((None, None))),
        Launch::Host(players) => {
            let server = Server::spawn(
                ([0, 0, 0, 0], DEFAULT_PORT).into(),
                *players,
                Config::default(),
            )
            .map_err(|e| e.to_string())?;
            let client = Client::connect(([127, 0, 0, 1], DEFAULT_PORT).into())?;
            Ok(Some((Some(server), Some(client))))
        }
        Launch::Join(address) => {
            // DNS may block. Do not freeze the window while resolving a hostname.
            let (sender, receiver) = mpsc::channel();
            let address = address.clone();
            let _ = std::thread::spawn(move || {
                let _ = sender.send(menu::resolve_address(&address));
            });
            loop {
                if input::is_quit_requested()
                    || menu::waiting("Connecting", "Resolving server address...", fullscreen)
                {
                    return Ok(None);
                }
                match receiver.try_recv() {
                    Ok(address) => return Ok(Some((None, Some(Client::connect(address?)?)))),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        return Err("Address lookup failed".into());
                    }
                    Err(mpsc::TryRecvError::Empty) => macroquad::window::next_frame().await,
                }
            }
        }
    }
}

/// Online, a command goes through the server instead of straight into the game
fn issue(net: &mut Option<Client>, game: &mut Game, command: Command) {
    match net {
        Some(client) => client.send_command(&command),
        None => game.queue_next_command(command).expect("queue command"),
    }
}

// Translate device input to logical key names; command bindings live in keybinds.json.
fn key_name(key: input::KeyCode) -> String {
    let name = format!("{key:?}");
    match name.as_str() {
        "LeftControl" | "RightControl" => "CTRL".into(),
        "LeftShift" | "RightShift" => "SHIFT".into(),
        "LeftAlt" | "RightAlt" => "ALT".into(),
        "LeftSuper" | "RightSuper" => "META".into(),
        _ => name
            .strip_prefix("Key")
            .filter(|s| s.len() == 1)
            .unwrap_or(&name)
            .to_ascii_uppercase(),
    }
}

fn modifier(key: &str) -> bool {
    matches!(key, "CTRL" | "SHIFT" | "ALT" | "META")
}

struct InputFrame {
    actions: Vec<String>,
    down: BTreeSet<String>,
    cancelled_prefix: bool,
    select_button: Option<input::MouseButton>,
}
impl InputFrame {
    fn has(&self, action: &str) -> bool {
        self.actions.iter().any(|a| a == action)
    }
    fn select(&self) -> bool {
        [
            "select",
            "select_add",
            "select_remove",
            "select_remove_shift",
        ]
        .iter()
        .any(|a| self.has(a))
    }
}

fn read_input(bindings: &mut Keybinds) -> InputFrame {
    let mut down: BTreeSet<_> = input::get_keys_down().into_iter().map(key_name).collect();
    let mut pressed: Vec<_> = input::get_keys_pressed()
        .into_iter()
        .map(key_name)
        .filter(|k| !modifier(k))
        .collect();
    // Keyboard prefixes precede button presses in a single render frame.
    pressed.sort_unstable();
    for (button, name) in [
        (input::MouseButton::Left, "LMB"),
        (input::MouseButton::Right, "RMB"),
        (input::MouseButton::Middle, "MMB"),
    ] {
        if input::is_mouse_button_down(button) {
            down.insert(name.into());
        }
        if input::is_mouse_button_pressed(button) {
            pressed.push(name.into());
        }
    }
    let mut actions = Vec::new();
    let mut cancelled_prefix = false;
    let mut select_button = None;
    let mut seen = BTreeSet::new();
    for key in pressed {
        let chord = bindings.event_chord(&key, &down);
        if !seen.insert(chord.clone()) {
            continue;
        }
        let waiting = bindings.waiting();
        if let Some(action) = bindings.press(chord) {
            if action == "cancel" && waiting {
                cancelled_prefix = true;
            }
            if action.starts_with("select") {
                select_button = match key.as_str() {
                    "LMB" => Some(input::MouseButton::Left),
                    "RMB" => Some(input::MouseButton::Right),
                    "MMB" => Some(input::MouseButton::Middle),
                    _ => None,
                };
            }
            actions.push(action);
        }
    }
    InputFrame {
        actions,
        down,
        cancelled_prefix,
        select_button,
    }
}

#[macroquad::main("RTS Trials")]
async fn main() {
    input::prevent_quit();

    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let mut direct = match Launch::from_args(&args) {
        Ok(launch) => launch,
        Err(error) => return eprintln!("{error}"),
    };
    let interactive = direct.is_none();
    let mut menu = MainMenu::default();
    let mut fullscreen = false;
    let mut bindings = match Keybinds::load() {
        Ok(bindings) => bindings,
        Err(error) => return eprintln!("keybinds.json: {error}"),
    };
    loop {
        let launch = match direct.take() {
            Some(launch) => launch,
            None => match menu.show(&mut fullscreen).await {
                Some(launch) => launch,
                None => return,
            },
        };
        bindings.reset();
        if let Err(error) = run_session(&launch, &mut bindings, &mut fullscreen).await {
            eprintln!("{error}");
            menu.error = Some(error);
        }
        if !interactive || input::is_quit_requested() {
            return;
        }
        // Discard text typed in game before returning to the address editor.
        while input::get_char_pressed().is_some() {}
        // Do not pass the Escape/cancel click from a session back to the menu.
        macroquad::window::next_frame().await;
    }
}

async fn run_session(
    launch: &Launch,
    bindings: &mut Keybinds,
    fullscreen: &mut bool,
) -> Result<(), String> {
    let Some((_server, mut net)) = connect(launch, fullscreen).await? else {
        return Ok(());
    };
    #[allow(unused_assignments)]
    let mut display_size = Vec2::ZERO;
    let mut config = Config::default();
    let mut player = None;
    let mut players = TEAM_COUNT;
    let mut seed = perczakium_rts_trials::example::fresh_seed();
    if let Some(client) = &mut net {
        let (title, message) = match launch {
            Launch::Host(players) => (
                "Hosting game",
                format!("Waiting for {players} total players on UDP {DEFAULT_PORT}..."),
            ),
            Launch::Join(address) => (
                "Joining game",
                format!("Connecting to {address} / waiting for players..."),
            ),
            _ => unreachable!(),
        };
        loop {
            if input::is_quit_requested()
                || read_input(bindings).has("cancel")
                || menu::waiting(title, &message, fullscreen)
            {
                return Ok(());
            }
            client
                .poll()
                .and_then(|()| client.flush())
                .map_err(|error| format!("Connection failed: {error}"))?;
            if let Some(start) = client.start() {
                config = start.config;
                player = Some(start.player);
                players = start.players;
                seed = start.seed;
                break;
            }
            macroquad::window::next_frame().await;
        }
    }
    bindings.reset();
    let mut net_error = None;
    let sandbox = matches!(launch, Launch::Sandbox);

    let mut scene = TestWorld::with_players(config, players, seed);
    let map_border = to_screen(scene.border);
    let mut renderer = Renderer::default();
    let mut currently_selected = player.or(Some(0));
    let mut camera = Camera::new(map_border / 2.0);
    let initial_view = Vec2::from(macroquad::miniquad::window::screen_size());
    camera.zoom = (initial_view.x / map_border.x)
        .min(initial_view.y / map_border.y)
        .clamp(0.05, 1.0);

    if let Some(center) = currently_selected.and_then(|team| scene.headquarters_center(team)) {
        camera.focus(to_screen(center), map_border, initial_view);
    }

    let team_colors = [colors::RED, colors::BLUE, colors::PURPLE, colors::WHITE];
    for (team, color) in scene.teams.into_iter().zip(team_colors) {
        renderer.set_team_color(team, color);
    }

    let mut update_manager = UpdateManager::new();

    let mut selection = Selection::default();
    let mut placement = None;
    let mut last_click: Option<(f64, SelectionHit, Vec2)> = None;
    let mut pan_last: Option<Vec2> = None;
    let mut groups =
        BTreeMap::<(usize, usize), (BTreeSet<hecs::Entity>, BTreeSet<hecs::Entity>)>::new();
    let mut select_mode = SelectMode::Replace;
    let mut selection_button = None;
    let mut debug = false;

    loop {
        display_size = macroquad::miniquad::window::screen_size().into();

        let frame = read_input(bindings);
        while input::get_char_pressed().is_some() {}
        let cancel = frame.has("cancel") && (placement.is_some() || frame.cancelled_prefix);
        if frame.has("debug") {
            debug = !debug;
        }
        if cancel {
            placement = None;
            bindings.reset();
        }
        if input::is_quit_requested() || (frame.has("cancel") && !cancel) {
            let perf = update_manager.take_profiler().get_stats();
            eprintln!("update\n{}\n", perf);
            eprintln!("Economic flows: {:?}", scene.game.economic_flow_stats());
            for (name, p) in scene.game.take_profilers() {
                eprintln!("{name}\n{}\n", p.get_stats());
            }
            break;
        }

        if frame.has("fullscreen") || frame.has("fullscreen_alt") {
            *fullscreen = !*fullscreen;
            macroquad::miniquad::window::set_fullscreen(*fullscreen);
        }

        for (action, team) in [
            ("team_1", Some(0)),
            ("team_2", Some(1)),
            ("team_3", Some(2)),
            ("team_4", Some(3)),
            ("observe", None),
        ] {
            if player.is_none() && frame.has(action) && currently_selected != team {
                currently_selected = team;
                if let Some(center) = team.and_then(|team| scene.headquarters_center(team)) {
                    camera.focus(to_screen(center), map_border, display_size);
                } else {
                    camera.position = map_border / 2.0;
                    camera.zoom = (display_size.x / map_border.x)
                        .min(display_size.y / map_border.y)
                        .clamp(0.05, 1.0);
                }
                bindings.reset();
                selection.clear();
                placement = None;
                last_click = None;
            }
        }

        if net_error.is_none() {
            net_error = net.as_mut().and_then(|client| client.poll().err());
        }

        if sandbox && frame.has("cycle") {
            scene.cycle_tasks();
        }

        let mouse = Vec2::from(input::mouse_position());
        let buttons = build_buttons(display_size);
        let buildings: Vec<_> = selection
            .buildings
            .iter()
            .filter_map(|&id| scene.game.building(id))
            .collect();
        let task_sources = selected_ability_sources(&scene.game, &selection);
        let actions = selection_actions(&scene.game, &buildings, &task_sources);
        let task_buttons = production_buttons(&buttons, &actions);
        let building_panel = !buildings.is_empty() && placement.is_none();
        let task_panel = !actions.is_empty() && placement.is_none();
        let info_rect = building_info_rect(&buttons, &task_buttons);
        let over_task_ui = task_panel && task_buttons.iter().any(|(r, _)| r.contains(mouse));
        let unit_panel = unit_info_rect(display_size);
        let over_unit_ui =
            placement.is_none() && selection.units.len() == 1 && unit_panel.contains(mouse);
        let over_build_ui = currently_selected.is_some()
            && (over_task_ui
                || (building_panel && info_rect.contains(mouse))
                || over_unit_ui
                || buttons.iter().any(|(rect, _)| rect.contains(mouse)));
        if currently_selected.is_some() && !cancel {
            for (action, kind) in [
                ("build_warehouse", BuildingType::Warehouse),
                ("build_producer", BuildingType::Producer),
                ("build_tower", BuildingType::Tower),
            ] {
                if frame.has(action) {
                    placement = Some(kind);
                    bindings.reset();
                    selection.cancel_drag();
                    last_click = None;
                }
            }
            if frame.select() {
                for &(rect, kind) in &buttons {
                    if rect.contains(mouse) && kind.is_some() {
                        placement = if placement == kind { None } else { kind };
                        bindings.reset();
                        selection.cancel_drag();
                        last_click = None;
                    }
                }
            }
        }

        // A persistent RTS camera, with screen-space pan speed and cursor-anchored zoom.
        let mut direction = Vec2::ZERO;
        if bindings.held("pan_left", &frame.down) {
            direction.x -= 1.0;
        }
        if bindings.held("pan_right", &frame.down) {
            direction.x += 1.0;
        }
        if bindings.held("pan_up", &frame.down) {
            direction.y -= 1.0;
        }
        if bindings.held("pan_down", &frame.down) {
            direction.y += 1.0;
        }
        if frame.has("pan") && !over_build_ui {
            pan_last = Some(mouse);
        }
        if !bindings.held("pan", &frame.down) {
            pan_last = None;
        }
        if let Some(last) = pan_last {
            camera.position -= (mouse - last) / camera.zoom;
            pan_last = Some(mouse);
        } else {
            if !over_build_ui
                && mouse.x >= 0.0
                && mouse.y >= 0.0
                && mouse.x < display_size.x
                && mouse.y < display_size.y
            {
                const EDGE: f32 = 18.0;
                if mouse.x < EDGE {
                    direction.x -= 1.0;
                }
                if mouse.x > display_size.x - EDGE {
                    direction.x += 1.0;
                }
                if mouse.y < EDGE {
                    direction.y -= 1.0;
                }
                if mouse.y > display_size.y - EDGE {
                    direction.y += 1.0;
                }
            }
            camera.position +=
                direction.normalize_or_zero() * 650.0 * macroquad::time::get_frame_time().min(0.05)
                    / camera.zoom;
        }
        if !over_build_ui {
            camera.zoom_at(
                mouse,
                1.2f32.powf(input::mouse_wheel().1),
                map_border,
                display_size,
            );
        }
        camera.constrain(map_border, display_size);

        // hold B to build walls, V to erase them
        for (action, tile) in [("paint", Tile::Wall), ("erase", Tile::Open)] {
            if sandbox
                && placement.is_none()
                && !over_build_ui
                && bindings.held(action, &frame.down)
            {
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

        // left click or drag selects: shift adds, ctrl removes
        // right click orders (shift queues), E clears the queue
        if let Some(selected) = currently_selected
            .filter(|&i| scene.game.is_active(scene.teams[i]) && !scene.game.match_finished())
        {
            let team = scene.teams[selected];
            let mouse = Vec2::from(input::mouse_position());
            let world = camera.to_world_position(mouse);
            let ctrl = frame.has("select_remove") || frame.has("select_remove_shift");
            let order = [
                "attack_move",
                "attack_move_queue",
                "patrol",
                "patrol_queue",
                "order",
                "order_queue",
            ]
            .into_iter()
            .find(|action| frame.has(action));
            let shift = order.is_some_and(|action| action.ends_with("_queue"));
            for action in &frame.actions {
                if let Some(group) = action
                    .strip_prefix("bind_group_")
                    .and_then(|n| n.parse::<usize>().ok())
                {
                    groups.insert(
                        (selected, group),
                        (selection.units.clone(), selection.buildings.clone()),
                    );
                } else if let Some(group) = action
                    .strip_prefix("recall_group_")
                    .and_then(|n| n.parse::<usize>().ok())
                {
                    if let Some((units, buildings)) = groups.get(&(selected, group)) {
                        selection.clear();
                        selection.units = units.clone();
                        selection.buildings = buildings.clone();
                        selection.retain_alive(&scene.game);
                        last_click = None;
                    }
                }
            }

            if frame.has("delete") && !selection.buildings.is_empty() {
                issue(
                    &mut net,
                    &mut scene.game,
                    Command::DeleteBuildings {
                        team,
                        buildings: selection.buildings.iter().copied().collect(),
                    },
                );
            }
            if let Some(kind) = placement {
                if order.is_some() {
                    placement = None;
                } else if !over_build_ui && frame.select() {
                    let center = to_sim(world);
                    if scene.game.building_available(team, kind)
                        && scene.game.can_place_building_kind(center, kind)
                    {
                        issue(
                            &mut net,
                            &mut scene.game,
                            Command::PlaceBuilding { team, center, kind },
                        );
                    }
                }
            } else if over_task_ui && frame.select() {
                let buildings = selected_ability_sources(&scene.game, &selection);
                if let Some((_, Some(action))) =
                    task_buttons.iter().find(|(r, _)| r.contains(mouse))
                {
                    match *action {
                        BuildingAction::Cancel => issue(
                            &mut net,
                            &mut scene.game,
                            Command::CancelBuildingTasks {
                                team,
                                buildings,
                                count: if ctrl { 10 } else { 1 },
                            },
                        ),
                        BuildingAction::Delete => issue(
                            &mut net,
                            &mut scene.game,
                            Command::DeleteBuildings { team, buildings },
                        ),
                        BuildingAction::Queue(task)
                            if buildings
                                .iter()
                                .any(|&id| scene.game.can_queue_task(team, id, task)) =>
                        {
                            issue(
                                &mut net,
                                &mut scene.game,
                                Command::QueueBuildingTasks {
                                    team,
                                    buildings,
                                    task,
                                    count: if ctrl { 10 } else { 1 },
                                },
                            );
                        }
                        _ => {}
                    }
                }
            } else if !over_build_ui && !cancel && pan_last.is_none() {
                if frame.select() {
                    select_mode = if frame.has("select_remove") || frame.has("select_remove_shift")
                    {
                        SelectMode::Remove
                    } else if frame.has("select_add") {
                        SelectMode::Add
                    } else {
                        SelectMode::Replace
                    };
                    selection.press(mouse, world);
                    selection_button = frame.select_button;
                }
                if selection_button.is_some_and(input::is_mouse_button_released)
                    || (frame.select() && selection_button.is_none())
                {
                    selection_button = None;
                    let mode = select_mode;
                    let hit =
                        selection.release(&mut scene.game, team, mouse, world, camera.zoom, mode);
                    let now = macroquad::time::get_time();
                    if let Some(unit) = hit {
                        let double = last_click.is_some_and(|(t, id, p)| {
                            id == unit && now - t <= 0.35 && mouse.distance(p) <= 16.0
                        });
                        if double {
                            selection.select_visible_like(
                                &mut scene.game,
                                team,
                                unit,
                                camera.to_world_position(Vec2::ZERO),
                                camera.to_world_position(display_size),
                                mode,
                            );
                            last_click = None;
                        } else {
                            last_click = Some((now, unit, mouse));
                        }
                    } else {
                        last_click = None;
                    }
                }
                if let Some(order) = order {
                    selection.cancel_drag();
                    let units = selection.recipients(&mut scene.game, team);
                    let destination = to_sim(world);
                    if !units.is_empty() {
                        let command = if order.starts_with("attack_move") {
                            Command::AttackMove {
                                units,
                                destination,
                                append: shift,
                            }
                        } else if order.starts_with("patrol") {
                            Command::Patrol {
                                units,
                                destination,
                                append: shift,
                            }
                        } else if let Some(target) = scene.game.attack_target_at(
                            team,
                            destination,
                            perczakium_rts_trials::presentation::to_sim_scalar(12.0 / camera.zoom),
                        ) {
                            Command::AttackTarget {
                                units,
                                target,
                                append: shift,
                            }
                        } else {
                            Command::Order {
                                units,
                                destination,
                                append: shift,
                            }
                        };
                        issue(&mut net, &mut scene.game, command);
                    } else if !selection.buildings.is_empty() {
                        issue(
                            &mut net,
                            &mut scene.game,
                            Command::Rally {
                                team,
                                buildings: selection.buildings.iter().copied().collect(),
                                destination,
                            },
                        );
                    }
                }
                if frame.has("hold") {
                    let units = selection.recipients(&mut scene.game, team);
                    if !units.is_empty() {
                        issue(&mut net, &mut scene.game, Command::HoldPosition { units });
                    }
                }
                if frame.has("stop") {
                    let units = selection.recipients(&mut scene.game, team);
                    if !units.is_empty() {
                        issue(&mut net, &mut scene.game, Command::ClearOrders { units });
                    }
                }
            } else if selection_button.is_some_and(input::is_mouse_button_released) {
                selection_button = None;
                selection.cancel_drag();
            }
        }

        renderer.render(
            &scene.game,
            update_manager.get_alpha(),
            &camera,
            &selection.units,
        );
        if let Some(selected) = currently_selected {
            let color = team_colors[selected];
            let count = format!(
                "{} units / {} buildings",
                selection.units.len(),
                selection.buildings.len()
            );
            text::draw_text(
                format!(
                    "Selected: {count}   Mold: {}   Ore: {}",
                    scene.game.resources(scene.teams[selected]),
                    scene.game.ore(scene.teams[selected])
                ),
                22.0,
                if debug { 66.0 } else { 28.0 },
                20.0,
                color,
            );
        }

        selection.draw_box(mouse, &camera);
        if currently_selected.is_some() {
            if let Some(kind) = placement {
                if !over_build_ui {
                    let center = to_sim(camera.to_world_position(mouse));
                    renderer.placement_preview(
                        &scene.game,
                        &camera,
                        center,
                        kind,
                        scene
                            .game
                            .building_available(scene.teams[currently_selected.unwrap()], kind),
                    );
                }
            }
            draw_build_buttons(
                &buttons,
                placement,
                team_colors[currently_selected.unwrap()],
            );
            if placement.is_none() {
                let buildings: Vec<_> = selection
                    .buildings
                    .iter()
                    .filter_map(|&id| scene.game.building(id))
                    .collect();
                for b in &buildings {
                    let p = camera.to_screen_position(to_screen(b.min));
                    let size = b.footprint().to_num::<f32>() * camera.zoom;
                    shapes::draw_rectangle_lines(p.x, p.y, size, size, 2.0, colors::GREEN);
                    if let Some(rally) = b.rally {
                        let q = camera.to_screen_position(to_screen(rally));
                        shapes::draw_line(
                            p.x + size / 2.0,
                            p.y + size / 2.0,
                            q.x,
                            q.y,
                            1.5,
                            colors::GREEN,
                        );
                        shapes::draw_circle(q.x, q.y, 4.0, colors::GREEN);
                    }
                }
                let sources = selected_ability_sources(&scene.game, &selection);
                let actions = selection_actions(&scene.game, &buildings, &sources);
                if !actions.is_empty() {
                    let task_buttons = production_buttons(&buttons, &actions);
                    if !buildings.is_empty() {
                        draw_building_info(&buildings, building_info_rect(&buttons, &task_buttons));
                    }
                    for (rect, action) in task_buttons {
                        shapes::draw_rectangle(rect.x, rect.y, rect.w, rect.h, colors::DARKGRAY);
                        shapes::draw_rectangle_lines(
                            rect.x,
                            rect.y,
                            rect.w,
                            rect.h,
                            1.0,
                            colors::GRAY,
                        );
                        let Some(action) = action else { continue };
                        let affordable = match action {
                            BuildingAction::Queue(task) => sources.iter().any(|&id| {
                                scene.game.can_queue_task(
                                    scene.teams[currently_selected.unwrap()],
                                    id,
                                    task,
                                )
                            }),
                            _ => true,
                        };
                        let label = match action {
                            BuildingAction::Queue(task) => {
                                let costs = sources
                                    .iter()
                                    .filter(|&&id| {
                                        scene.game.building_task_available(
                                            scene.teams[currently_selected.unwrap()],
                                            id,
                                            task,
                                        )
                                    })
                                    .map(|&id| {
                                        scene
                                            .game
                                            .building(id)
                                            .map_or(task.stats().cost, |b| b.task_cost(task))
                                    });
                                let min = costs.clone().min().unwrap_or_default();
                                let max = costs.max().unwrap_or_default();
                                let ore = scene.game.task_ore_cost(task);
                                let mold = if min == max {
                                    format!("{min} M")
                                } else {
                                    format!("{min}-{max} M")
                                };
                                if ore > 0 {
                                    format!("{} {mold}+{ore} O", task.name())
                                } else {
                                    format!("{} {mold}", task.name())
                                }
                            }
                            BuildingAction::Cancel => "Cancel queue".to_owned(),
                            BuildingAction::Delete => "Delete".to_owned(),
                        };
                        let color = if !affordable {
                            colors::GRAY
                        } else if action == BuildingAction::Delete {
                            colors::RED
                        } else {
                            colors::WHITE
                        };
                        draw_task_icon(action, rect, color);
                        draw_fit_text(
                            &label,
                            rect.x + 2.0,
                            rect.y + rect.h - 3.0,
                            rect.w - 4.0,
                            (rect.h * 0.32).min(14.0),
                            color,
                        );
                    }
                }
                if selection.units.len() == 1
                    && let Some(&id) = selection.units.first()
                {
                    draw_unit_info(&scene.game, id, unit_panel);
                }
            }
        }

        if debug {
            update_manager.draw_profiler();
        }
        if bindings.waiting() {
            text::draw_text(
                &format!("{} · waiting for next input", bindings.prefix()),
                12.0,
                90.0,
                22.0,
                colors::YELLOW,
            );
        }
        if scene.game.match_finished() {
            let label = scene
                .game
                .winner()
                .and_then(|winner| scene.teams.iter().position(|&t| t == winner))
                .map_or_else(
                    || "Draw".to_owned(),
                    |winner| format!("Team {} wins", winner + 1),
                );
            text::draw_text(
                &label,
                display_size.x / 2.0 - 100.0,
                60.0,
                32.0,
                colors::WHITE,
            );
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
    Ok(())
}

fn build_buttons(display: Vec2) -> [(Rect, Option<BuildingType>); 9] {
    let w = (display.x / 9.0).clamp(32.0, 94.0);
    let h = (display.y / 8.0).clamp(24.0, 52.0);
    std::array::from_fn(|i| {
        let x = display.x - (3 - i % 3) as f32 * w;
        let y = display.y - (3 - i / 3) as f32 * h;
        (
            Rect::new(x, y, w - 2.0, h - 2.0),
            match i {
                0 => Some(BuildingType::Warehouse),
                1 => Some(BuildingType::Producer),
                2 => Some(BuildingType::Tower),
                _ => None,
            },
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BuildingAction {
    Queue(BuildingTask),
    Cancel,
    Delete,
}

fn building_actions(game: &Game, buildings: &[BuildingInfo]) -> Vec<BuildingAction> {
    if buildings.is_empty() {
        return Vec::new();
    }
    let mut tasks: Vec<_> = buildings
        .iter()
        .flat_map(|b| game.available_abilities(b.team, b.id))
        .collect();
    tasks.sort_unstable_by_key(|t| (t.stats().ui_slot, t.0));
    tasks.dedup();
    let mut actions: Vec<_> = tasks.into_iter().map(BuildingAction::Queue).collect();
    if buildings.iter().any(|b| !b.tasks.is_empty()) {
        actions.push(BuildingAction::Cancel);
    }
    actions.push(BuildingAction::Delete);
    actions
}

fn selected_ability_sources(game: &Game, selection: &Selection) -> Vec<hecs::Entity> {
    selection
        .buildings
        .iter()
        .copied()
        .chain(selection.units.iter().copied().filter(|&id| {
            game.entities
                .satisfies::<&perczakium_rts_trials::game::Production>(id)
        }))
        .collect()
}

fn selection_actions(
    game: &Game,
    buildings: &[BuildingInfo],
    sources: &[hecs::Entity],
) -> Vec<BuildingAction> {
    if sources.len() == buildings.len() {
        return building_actions(game, buildings);
    }
    let mut tasks: Vec<_> = sources
        .iter()
        .flat_map(|&id| {
            game.entities
                .get::<&perczakium_rts_trials::game::TeamMember>(id)
                .ok()
                .map_or_else(Vec::new, |team| game.available_abilities(team.0, id))
        })
        .collect();
    tasks.sort_unstable_by_key(|t| (t.stats().ui_slot, t.0));
    tasks.dedup();
    let mut actions: Vec<_> = tasks.into_iter().map(BuildingAction::Queue).collect();
    if sources.iter().any(|&id| {
        game.entities
            .get::<&perczakium_rts_trials::game::Production>(id)
            .is_ok_and(|p| !p.tasks.is_empty())
    }) {
        actions.push(BuildingAction::Cancel);
    }
    if !buildings.is_empty() {
        actions.push(BuildingAction::Delete);
    }
    actions
}

fn production_buttons(
    buttons: &[(Rect, Option<BuildingType>); 9],
    actions: &[BuildingAction],
) -> [(Rect, Option<BuildingAction>); 9] {
    let first = buttons[0].0;
    let (w, h) = (first.w + 2.0, first.h + 2.0);
    let mut slots = [None; 9];
    let mut conflict = false;
    for &action in actions {
        if let BuildingAction::Queue(task) = action {
            let slot = task.stats().ui_slot as usize;
            if slots[slot].replace(action).is_some() {
                conflict = true;
                break;
            }
        }
    }
    if conflict {
        slots = std::array::from_fn(|i| actions.get(i).copied());
    } else {
        for &action in actions
            .iter()
            .filter(|a| !matches!(a, BuildingAction::Queue(_)))
        {
            if let Some(slot) = slots.iter_mut().find(|s| s.is_none()) {
                *slot = Some(action);
            }
        }
    }
    std::array::from_fn(|i| {
        (
            Rect::new(
                first.x - (3 - i % 3) as f32 * w,
                first.y + (i / 3) as f32 * h,
                w - 2.0,
                h - 2.0,
            ),
            slots[i],
        )
    })
}

fn building_info_rect(
    buttons: &[(Rect, Option<BuildingType>); 9],
    tasks: &[(Rect, Option<BuildingAction>)],
) -> Rect {
    let first = buttons[0].0;
    let bottom = tasks.first().map_or(first.y, |(r, _)| r.y);
    Rect::new(
        first.x - 3.0 * (first.w + 2.0),
        (bottom - 106.0).max(0.0),
        3.0 * (first.w + 2.0) - 2.0,
        bottom.min(106.0) - 2.0,
    )
}

fn draw_fit_text(
    label: &str,
    x: f32,
    y: f32,
    width: f32,
    max_size: f32,
    color: macroquad::color::Color,
) {
    let measured = text::measure_text(label, None, 100, 1.0).width;
    let size = max_size.min(width * 100.0 / measured.max(1.0));
    text::draw_text(label, x, y, size, color);
}

fn draw_building_info(buildings: &[BuildingInfo], rect: Rect) {
    let b = &buildings[0];
    let kind = b.building_type();
    let same_kind = buildings.iter().all(|other| other.building_type() == kind);
    let name = if same_kind {
        kind.name()
    } else {
        "Mixed buildings"
    };
    let hp: f32 = buildings
        .iter()
        .map(|b| b.health.current.to_num::<f32>())
        .sum();
    let max: f32 = buildings.iter().map(|b| b.health.max.to_num::<f32>()).sum();
    let work: u32 = buildings.iter().map(|b| b.construction).sum();
    let queue: usize = buildings.iter().map(|b| b.tasks.len()).sum();
    let label = if buildings.len() == 1 {
        name.to_owned()
    } else {
        format!("{} {name}", buildings.len())
    };
    let footprint = if same_kind {
        format!("Size: {0:.0} x {0:.0}", b.footprint().to_num::<f32>())
    } else {
        "Size: mixed".to_owned()
    };
    let role = if same_kind {
        match kind {
            BuildingType::Warehouse => "Resource drop-off".to_owned(),
            BuildingType::Headquarters => "Workers / resource drop-off".to_owned(),
            BuildingType::Producer => format!(
                "Speed: {} | Cannon: {}",
                if b.speed_upgrade { "Yes" } else { "No" },
                if b.cannon_unlocked { "Yes" } else { "No" }
            ),
            BuildingType::Tower => format!(
                "Attack: {} dmg | {} rng | {:.1}s",
                Building::tower_attack().damage.to_num::<f32>(),
                Building::tower_attack().range.to_num::<f32>(),
                Building::tower_attack().reload as f32 / TICKS_PER_SECOND as f32
            ),
        }
    } else {
        String::new()
    };
    let next = buildings
        .iter()
        .filter(|b| !b.tasks.is_empty())
        .map(|b| b.timer)
        .min()
        .unwrap_or_default() as f32
        / TICKS_PER_SECOND as f32;
    let mut status = if queue > 0 {
        format!("Queue: {queue} | Next: {next:.1}s")
    } else if buildings.iter().any(|b| {
        matches!(
            b.building_type(),
            BuildingType::Producer | BuildingType::Headquarters
        )
    }) {
        "Queue: 0".to_owned()
    } else {
        String::new()
    };
    if work > 0 {
        if !status.is_empty() {
            status.push_str(" | ");
        }
        status.push_str(&format!("Build: {work} work left"));
    }
    let names = buildings
        .iter()
        .flat_map(|b| b.tasks.iter())
        .take(5)
        .map(|t| t.name())
        .collect::<Vec<_>>()
        .join(" / ");
    shapes::draw_rectangle(rect.x, rect.y, rect.w, rect.h, colors::DARKGRAY);
    let (x, width) = (rect.x + 5.0, rect.w - 10.0);
    let step = (rect.h / 6.0).min(17.0);
    draw_fit_text(
        &format!("{label} | HP {hp:.0}/{max:.0}"),
        x,
        rect.y + step,
        width,
        step,
        colors::WHITE,
    );
    shapes::draw_rectangle(x, rect.y + step + 3.0, width, 5.0, colors::GRAY);
    shapes::draw_rectangle(
        x,
        rect.y + step + 3.0,
        width * (hp / max).clamp(0.0, 1.0),
        5.0,
        colors::GREEN,
    );
    for (i, line) in [footprint, role, status, names]
        .iter()
        .filter(|s| !s.is_empty())
        .enumerate()
    {
        draw_fit_text(
            line,
            x,
            rect.y + step * (2.5 + i as f32),
            width,
            step * 0.85,
            colors::WHITE,
        );
    }
}

fn draw_task_icon(action: BuildingAction, rect: Rect, color: macroquad::color::Color) {
    let size = (rect.h * 0.45).min(rect.w * 0.5);
    let origin = Vec2::new(rect.x + (rect.w - size) / 2.0, rect.y + 3.0);
    let line = |x1: f32, y1: f32, x2: f32, y2: f32| {
        shapes::draw_line(
            origin.x + x1 * size,
            origin.y + y1 * size,
            origin.x + x2 * size,
            origin.y + y2 * size,
            1.5,
            color,
        )
    };
    let circle = |x: f32, y: f32, r: f32| {
        shapes::draw_circle_lines(
            origin.x + x * size,
            origin.y + y * size,
            r * size,
            1.5,
            color,
        )
    };
    let outline = |x: f32, y: f32, w: f32, h: f32| {
        shapes::draw_rectangle_lines(
            origin.x + x * size,
            origin.y + y * size,
            w * size,
            h * size,
            1.5,
            color,
        )
    };
    match action {
        BuildingAction::Queue(BuildingTask::MakeUnit) => {
            circle(0.5, 0.2, 0.16);
            line(0.5, 0.36, 0.5, 0.72);
            line(0.2, 0.56, 0.8, 0.56);
            line(0.5, 0.72, 0.28, 1.0);
            line(0.5, 0.72, 0.72, 1.0);
        }
        BuildingAction::Queue(BuildingTask::MakeScout) => {
            for x in [0.05, 0.5] {
                line(x, 0.1, x + 0.4, 0.5);
                line(x + 0.4, 0.5, x, 0.9);
            }
        }
        BuildingAction::Queue(BuildingTask::MakeHeavy) => {
            line(0.5, 0.05, 0.1, 0.2);
            line(0.1, 0.2, 0.1, 0.65);
            line(0.1, 0.65, 0.5, 0.95);
            line(0.5, 0.95, 0.9, 0.65);
            line(0.9, 0.65, 0.9, 0.2);
            line(0.9, 0.2, 0.5, 0.05);
            line(0.3, 0.48, 0.7, 0.48);
        }
        BuildingAction::Queue(BuildingTask::MakeRanged) => {
            circle(0.5, 0.5, 0.32);
            line(0.5, 0.0, 0.5, 0.35);
            line(0.5, 0.65, 0.5, 1.0);
            line(0.0, 0.5, 0.35, 0.5);
            line(0.65, 0.5, 1.0, 0.5);
        }
        BuildingAction::Queue(BuildingTask::MakeWorker) => {
            line(0.15, 0.95, 0.8, 0.3);
            line(0.25, 0.15, 0.6, 0.05);
            line(0.6, 0.05, 0.95, 0.4);
            line(0.95, 0.4, 0.76, 0.6);
            line(0.76, 0.6, 0.25, 0.15);
        }
        BuildingAction::Queue(BuildingTask::MakeCannon) => {
            line(0.05, 0.52, 0.9, 0.1);
            line(0.9, 0.1, 0.98, 0.3);
            line(0.98, 0.3, 0.12, 0.72);
            line(0.12, 0.72, 0.05, 0.52);
            circle(0.4, 0.8, 0.18);
        }
        BuildingAction::Queue(BuildingTask::UpgradeSpeed) => {
            line(0.6, 0.02, 0.16, 0.56);
            line(0.16, 0.56, 0.55, 0.56);
            line(0.55, 0.56, 0.4, 0.98);
            line(0.4, 0.98, 0.86, 0.43);
            line(0.86, 0.43, 0.5, 0.43);
            line(0.5, 0.43, 0.6, 0.02);
        }
        BuildingAction::Queue(BuildingTask::UnlockCannon) => {
            outline(0.15, 0.45, 0.7, 0.5);
            line(0.35, 0.45, 0.35, 0.18);
            line(0.35, 0.18, 0.55, 0.04);
            line(0.55, 0.04, 0.75, 0.18);
            line(0.5, 0.6, 0.5, 0.78);
        }
        BuildingAction::Queue(_) => {
            outline(0.1, 0.1, 0.8, 0.8);
            line(0.3, 0.5, 0.7, 0.5);
        }
        BuildingAction::Cancel => {
            circle(0.5, 0.5, 0.4);
            line(0.3, 0.3, 0.7, 0.7);
            line(0.3, 0.7, 0.7, 0.3);
        }
        BuildingAction::Delete => {
            outline(0.25, 0.28, 0.5, 0.68);
            line(0.1, 0.28, 0.9, 0.28);
            outline(0.37, 0.08, 0.26, 0.2);
            line(0.43, 0.42, 0.43, 0.82);
            line(0.57, 0.42, 0.57, 0.82);
        }
    }
}

fn draw_build_buttons(
    buttons: &[(Rect, Option<BuildingType>)],
    placement: Option<BuildingType>,
    team_color: macroquad::color::Color,
) {
    for &(r, kind) in buttons {
        let active = kind.is_some() && placement == kind;
        let fill = if active {
            colors::DARKGREEN
        } else {
            colors::DARKGRAY
        };
        shapes::draw_rectangle(r.x, r.y, r.w, r.h, fill);
        shapes::draw_rectangle_lines(r.x, r.y, r.w, r.h, 1.0, colors::GRAY);
        let Some(kind) = kind else { continue };
        let shortcut = match kind {
            BuildingType::Warehouse => "G",
            BuildingType::Producer => "P",
            BuildingType::Tower => "T",
            BuildingType::Headquarters => "",
        };
        let label = format!("{} {} ({shortcut})", kind.name(), kind.cost());
        let size = (r.h * 0.45).min(r.w * 0.5);
        let p = Vec2::new(r.x + (r.w - size) / 2.0, r.y + 3.0);
        Renderer::draw_building_icon(kind, p, size, team_color);
        draw_fit_text(
            &label,
            r.x + 2.0,
            r.y + r.h - 3.0,
            r.w - 4.0,
            (r.h * 0.32).min(14.0),
            colors::WHITE,
        );
    }
    if let Some(kind) = placement {
        let r = buttons[0].0;
        text::draw_text(
            &format!("Place {}: LMB / RMB cancels", kind.name()),
            r.x,
            r.y - 8.0,
            15.0,
            colors::WHITE,
        );
    }
}

fn unit_info_rect(display: Vec2) -> Rect {
    Rect::new(
        2.0,
        (display.y - 110.0).max(0.0),
        (display.x / 3.0 - 4.0).min(282.0),
        108.0,
    )
}

fn draw_unit_info(game: &Game, unit: hecs::Entity, rect: Rect) {
    let Ok(hp) = game.entities.get::<&Health>(unit) else {
        return;
    };
    let weapons = game.entities.get::<&Weapons>(unit).ok();
    shapes::draw_rectangle(rect.x, rect.y, rect.w, rect.h, colors::DARKGRAY);
    let unit_name = game.unit_kind(unit).name();
    let vision = game
        .entities
        .get::<&perczakium_rts_trials::game::VisionRange>(unit)
        .map_or(0.0, |v| v.0.to_num::<f32>());
    let hp_text = format!(
        "{unit_name} | HP {:.0}/{:.0}",
        hp.current.to_num::<f32>(),
        hp.max.to_num::<f32>()
    );
    let fraction = (hp.current.to_num::<f32>() / hp.max.to_num::<f32>()).clamp(0.0, 1.0);
    let x = rect.x + 8.0;
    text::draw_text(&hp_text, x, rect.y + 20.0, 18.0, colors::WHITE);
    shapes::draw_rectangle(x, rect.y + 26.0, rect.w - 16.0, 5.0, colors::GRAY);
    shapes::draw_rectangle(
        x,
        rect.y + 26.0,
        (rect.w - 16.0) * fraction,
        5.0,
        colors::GREEN,
    );
    text::draw_text(
        &format!(
            "Speed: {:.0}/s | Vision: {:.0}",
            game.unit_speed(unit).unwrap_or_default().to_num::<f32>(),
            vision
        ),
        x,
        rect.y + 47.0,
        16.0,
        colors::WHITE,
    );
    if let Ok(worker) = game
        .entities
        .get::<&perczakium_rts_trials::game::Worker>(unit)
    {
        text::draw_text(
            &format!("Cargo: {}/20 {:?}", worker.cargo, worker.cargo_kind),
            x,
            rect.y + 69.0,
            16.0,
            colors::WHITE,
        );
    }
    if let Some(weapons) = weapons {
        for (row, label, attack) in [
            (0, "Melee", weapons.melee),
            (
                1,
                if weapons.splash {
                    "AoE @1 tile"
                } else {
                    "Ranged"
                },
                weapons.ranged.map(|r| r.attack),
            ),
        ] {
            if let Some(a) = attack {
                text::draw_text(
                    &format!(
                        "{label}: {:.0} dmg | {:.0}-{:.0} rng | {:.1}s",
                        a.damage.to_num::<f32>(),
                        a.min_range.to_num::<f32>(),
                        a.range.to_num::<f32>(),
                        a.reload as f32 / 20.0
                    ),
                    x,
                    rect.y + 69.0 + row as f32 * 19.0,
                    16.0,
                    colors::WHITE,
                );
            }
        }
    }
}

#[cfg(test)]
mod hud_tests {
    use super::*;

    #[test]
    fn contextual_tasks_reuse_the_first_slot() {
        use perczakium_rts_trials::sim_math::SimVec2;
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        for (x, kind) in [
            (64, BuildingType::Headquarters),
            (160, BuildingType::Producer),
            (224, BuildingType::Tower),
        ] {
            assert!(game.place_building(team, SimVec2::from_ints(x, 64), kind.kind(20)));
        }
        let all: Vec<_> = game.buildings().collect();
        let for_kind = |kind| {
            all.iter()
                .filter(|b| b.building_type() == kind)
                .cloned()
                .collect::<Vec<_>>()
        };
        let hq = building_actions(&game, &for_kind(BuildingType::Headquarters));
        let producer = building_actions(&game, &for_kind(BuildingType::Producer));
        let tower = building_actions(&game, &for_kind(BuildingType::Tower));
        assert_eq!(
            hq,
            vec![
                BuildingAction::Queue(BuildingTask::MakeWorker),
                BuildingAction::Delete
            ]
        );
        assert_eq!(producer[0], BuildingAction::Queue(BuildingTask::MakeUnit));
        assert!(!producer.contains(&BuildingAction::Queue(BuildingTask::MakeCannon)));
        assert_eq!(tower, vec![BuildingAction::Delete]);
        let palette = build_buttons(Vec2::new(1280.0, 720.0));
        let hq_slots = production_buttons(&palette, &hq);
        let producer_slots = production_buttons(&palette, &producer);
        let a = hq_slots[0].0;
        let b = producer_slots[0].0;
        assert_eq!((a.x, a.y), (b.x, b.y));
        assert_eq!(hq_slots.len(), 9);
        assert!(hq_slots[2..].iter().all(|(_, action)| action.is_none()));
        assert_eq!(
            producer_slots[5].1,
            Some(BuildingAction::Queue(BuildingTask::UnlockCannon))
        );
        assert_eq!(
            producer_slots[6].1,
            Some(BuildingAction::Queue(BuildingTask::UpgradeSpeed))
        );
        assert_eq!(
            producer_slots
                .iter()
                .filter(|(_, action)| action.is_some())
                .count(),
            producer.len()
        );
        assert_eq!(
            palette
                .iter()
                .filter_map(|(_, kind)| *kind)
                .collect::<Vec<_>>(),
            vec![
                BuildingType::Warehouse,
                BuildingType::Producer,
                BuildingType::Tower
            ]
        );
    }

    #[test]
    fn production_buttons_do_not_cover_building_palette() {
        for (w, h) in [
            (320.0, 240.0),
            (640.0, 360.0),
            (1366.0, 768.0),
            (1920.0, 1080.0),
            (720.0, 1280.0),
        ] {
            let palette = build_buttons(Vec2::new(w, h));
            for (task, _) in production_buttons(&palette, &[BuildingAction::Delete; 9]) {
                for (button, _) in palette {
                    assert!(task.x + task.w <= button.x);
                    assert!(button.x >= 0.0 && button.x + button.w <= w);
                }
            }
        }
    }
}
