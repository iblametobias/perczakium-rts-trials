use std::collections::BTreeSet;

use macroquad::{color::Color, math::Vec2, shapes};

use crate::{
    camera::Camera,
    game::Game,
    presentation::{to_sim, to_sim_scalar},
};

/// Mouse travel in pixels before a click turns into a box
const DRAG_THRESHOLD: f32 = 4.0;
/// How close in pixels a click has to be to a unit
const PICK_PIXELS: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectMode {
    Replace,
    Add,
    Remove,
}

struct Drag {
    screen: Vec2,
    world: Vec2,
}

/// Units picked by the player. Not part of the simulation
#[derive(Default)]
pub struct Selection {
    pub units: BTreeSet<hecs::Entity>,
    drag: Option<Drag>,
}

impl Selection {
    pub fn press(&mut self, screen: Vec2, world: Vec2) {
        self.drag = Some(Drag { screen, world });
    }

    /// Selects what was clicked or boxed since `press`
    pub fn release(
        &mut self,
        game: &mut Game,
        team: hecs::Entity,
        screen: Vec2,
        world: Vec2,
        zoom: f32,
        mode: SelectMode,
    ) {
        let Some(drag) = self.drag.take() else { return };

        let picked = if drag.screen.distance(screen) < DRAG_THRESHOLD {
            game.unit_at(team, to_sim(world), to_sim_scalar(PICK_PIXELS / zoom))
                .into_iter()
                .collect()
        } else {
            game.units_in(team, to_sim(drag.world), to_sim(world))
        };

        match mode {
            SelectMode::Replace => self.units = picked.into_iter().collect(),
            SelectMode::Add => self.units.extend(picked),
            SelectMode::Remove => {
                for unit in picked {
                    self.units.remove(&unit);
                }
            }
        }
    }

    pub fn cancel_drag(&mut self) {
        self.drag = None;
    }

    pub fn clear(&mut self) {
        self.units.clear();
        self.drag = None;
    }

    /// Forgets units that have died
    pub fn retain_alive(&mut self, game: &Game) {
        self.units.retain(|&unit| game.entities.contains(unit));
    }

    /// Who an order goes to: the selection, or the whole team if nothing is selected
    pub fn recipients(&mut self, game: &mut Game, team: hecs::Entity) -> Vec<hecs::Entity> {
        self.retain_alive(game);
        if self.units.is_empty() {
            game.team_units(team)
        } else {
            self.units.iter().copied().collect()
        }
    }

    pub fn draw_box(&self, screen: Vec2, camera: &Camera) {
        let Some(drag) = &self.drag else { return };
        if drag.screen.distance(screen) < DRAG_THRESHOLD {
            return;
        }

        // anchored in the world, as the camera moves with the mouse
        let start = camera.to_screen_position(drag.world);
        let min = start.min(screen);
        let size = (start - screen).abs();

        shapes::draw_rectangle(min.x, min.y, size.x, size.y, Color::new(0.0, 1.0, 0.0, 0.1));
        shapes::draw_rectangle_lines(
            min.x,
            min.y,
            size.x,
            size.y,
            2.0,
            Color::new(0.0, 1.0, 0.0, 0.8),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::TeamMember;
    use macroquad::math::vec2;

    fn drag(
        selection: &mut Selection,
        game: &mut Game,
        team: hecs::Entity,
        a: Vec2,
        b: Vec2,
        mode: SelectMode,
    ) {
        // screen and world coincide here
        selection.press(a, a);
        selection.release(game, team, b, b, 1.0, mode);
    }

    #[test]
    fn click_box_add_and_remove() {
        let mut game = Game::new(to_sim(vec2(320.0, 320.0)));
        let team = game.spawn_team();
        let other = game.spawn_team();
        let a = game.spawn_unit(to_sim(vec2(50.0, 50.0)), TeamMember(team));
        let b = game.spawn_unit(to_sim(vec2(60.0, 50.0)), TeamMember(team));
        let far = game.spawn_unit(to_sim(vec2(200.0, 200.0)), TeamMember(team));
        game.spawn_unit(to_sim(vec2(52.0, 50.0)), TeamMember(other));
        let mut selection = Selection::default();
        let set = |units: &[hecs::Entity]| units.iter().copied().collect::<BTreeSet<_>>();

        assert_eq!(selection.recipients(&mut game, team).len(), 3);

        // the closest unit of the controlled team, ignoring the enemy under the cursor
        drag(
            &mut selection,
            &mut game,
            team,
            vec2(53.0, 50.0),
            vec2(53.0, 50.0),
            SelectMode::Replace,
        );
        assert_eq!(selection.units, set(&[a]));
        assert_eq!(selection.recipients(&mut game, team), vec![a]);

        drag(
            &mut selection,
            &mut game,
            team,
            vec2(201.0, 201.0),
            vec2(201.0, 201.0),
            SelectMode::Add,
        );
        assert_eq!(selection.units, set(&[a, far]));

        // dragged from bottom right to top left
        drag(
            &mut selection,
            &mut game,
            team,
            vec2(80.0, 80.0),
            vec2(20.0, 20.0),
            SelectMode::Replace,
        );
        assert_eq!(selection.units, set(&[a, b]));

        drag(
            &mut selection,
            &mut game,
            team,
            vec2(60.0, 50.0),
            vec2(60.0, 50.0),
            SelectMode::Remove,
        );
        assert_eq!(selection.units, set(&[a]));

        drag(
            &mut selection,
            &mut game,
            team,
            vec2(300.0, 20.0),
            vec2(300.0, 20.0),
            SelectMode::Replace,
        );
        assert!(selection.units.is_empty());
    }
}
