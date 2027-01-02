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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionHit {
    Unit(hecs::Entity),
    Building(hecs::Entity),
}

struct Drag {
    screen: Vec2,
    world: Vec2,
}

/// Units picked by the player. Not part of the simulation
#[derive(Default)]
pub struct Selection {
    pub units: BTreeSet<hecs::Entity>,
    pub buildings: BTreeSet<hecs::Entity>,
    drag: Option<Drag>,
}

impl Selection {
    pub fn press(&mut self, screen: Vec2, world: Vec2) {
        self.drag = Some(Drag { screen, world });
    }

    /// Selects friendly units or buildings by click. Area selection targets units only.
    pub fn release(
        &mut self,
        game: &mut Game,
        team: hecs::Entity,
        screen: Vec2,
        world: Vec2,
        zoom: f32,
        mode: SelectMode,
    ) -> Option<SelectionHit> {
        let drag = self.drag.take()?;
        if drag.screen.distance(screen) >= DRAG_THRESHOLD {
            let picked = game.units_in(team, to_sim(drag.world), to_sim(world));
            self.apply_units(picked, mode);
            return None;
        }
        let world = to_sim(world);
        let hit = game
            .building_at(team, world)
            .map(SelectionHit::Building)
            .or_else(|| {
                game.unit_at(team, world, to_sim_scalar(PICK_PIXELS / zoom))
                    .map(SelectionHit::Unit)
            });
        match hit {
            Some(SelectionHit::Building(id)) => self.apply_buildings([id], mode),
            Some(SelectionHit::Unit(id)) => self.apply_units([id], mode),
            None if mode == SelectMode::Replace => self.clear(),
            _ => {}
        }
        hit
    }

    fn apply_units(&mut self, picked: impl IntoIterator<Item = hecs::Entity>, mode: SelectMode) {
        match mode {
            SelectMode::Replace => {
                self.units = picked.into_iter().collect();
                self.buildings.clear();
            }
            SelectMode::Add => self.units.extend(picked),
            SelectMode::Remove => {
                for id in picked {
                    self.units.remove(&id);
                }
            }
        }
    }

    fn apply_buildings(
        &mut self,
        picked: impl IntoIterator<Item = hecs::Entity>,
        mode: SelectMode,
    ) {
        match mode {
            SelectMode::Replace => {
                self.buildings = picked.into_iter().collect();
                self.units.clear();
            }
            SelectMode::Add => self.buildings.extend(picked),
            SelectMode::Remove => {
                for id in picked {
                    self.buildings.remove(&id);
                }
            }
        }
    }

    pub fn select_visible(
        &mut self,
        game: &mut Game,
        team: hecs::Entity,
        a: Vec2,
        b: Vec2,
        mode: SelectMode,
    ) {
        self.apply_units(game.units_in(team, to_sim(a), to_sim(b)), mode);
    }

    /// Select only the same unit or building type.
    pub fn select_visible_like(
        &mut self,
        game: &mut Game,
        team: hecs::Entity,
        hit: SelectionHit,
        a: Vec2,
        b: Vec2,
        mode: SelectMode,
    ) {
        match hit {
            SelectionHit::Unit(id) => {
                let kind = game.unit_kind(id);
                let units = game.units_in(team, to_sim(a), to_sim(b));
                self.apply_units(
                    units.into_iter().filter(|&id| game.unit_kind(id) == kind),
                    mode,
                );
            }
            SelectionHit::Building(id) => {
                let Some(building) = game.building(id) else {
                    return;
                };
                let kind = building.building_type();
                let (min, max) = (to_sim(a.min(b)), to_sim(a.max(b)));
                let picked = game
                    .buildings()
                    .filter(|b| {
                        let hi = b.max();
                        b.team == team
                            && b.building_type() == kind
                            && b.min.x <= max.x
                            && hi.x >= min.x
                            && b.min.y <= max.y
                            && hi.y >= min.y
                    })
                    .map(|b| b.id);
                self.apply_buildings(picked, mode);
            }
        }
    }

    pub fn cancel_drag(&mut self) {
        self.drag = None;
    }

    pub fn clear(&mut self) {
        self.units.clear();
        self.buildings.clear();
        self.drag = None;
    }

    /// Forgets units that have died
    pub fn retain_alive(&mut self, game: &Game) {
        self.units
            .retain(|&unit| game.entities.satisfies::<&crate::game::Unit>(unit));
        self.buildings
            .retain(|&id| game.entities.satisfies::<&crate::game::Building>(id));
    }

    /// Only explicitly selected units receive orders.
    pub fn recipients(&mut self, game: &mut Game, team: hecs::Entity) -> Vec<hecs::Entity> {
        self.retain_alive(game);
        self.units
            .iter()
            .copied()
            .filter(|&id| {
                game.entities
                    .get::<&crate::game::TeamMember>(id)
                    .is_ok_and(|member| member.0 == team)
            })
            .collect()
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
    fn building_selection_and_visible_units_are_exclusive() {
        use crate::game::BuildingType;
        let mut game = Game::new(to_sim(vec2(320.0, 320.0)));
        let team = game.spawn_team();
        let other = game.spawn_team();
        let near = game.spawn_unit(to_sim(vec2(20.0, 20.0)), TeamMember(team));
        game.spawn_unit(to_sim(vec2(200.0, 200.0)), TeamMember(team));
        game.spawn_unit(to_sim(vec2(30.0, 30.0)), TeamMember(other));
        assert!(game.place_building(
            team,
            to_sim(vec2(64.0, 64.0)),
            BuildingType::Producer.kind(20)
        ));
        let mut selection = Selection::default();
        drag(
            &mut selection,
            &mut game,
            team,
            vec2(64.0, 64.0),
            vec2(64.0, 64.0),
            SelectMode::Replace,
        );
        assert_eq!(
            selection.buildings,
            [game.buildings().next().unwrap().id].into_iter().collect()
        );
        assert!(selection.recipients(&mut game, team).is_empty());
        selection.select_visible(
            &mut game,
            team,
            Vec2::ZERO,
            vec2(100.0, 100.0),
            SelectMode::Replace,
        );
        assert!(selection.buildings.is_empty());
        assert_eq!(selection.recipients(&mut game, team), vec![near]);
    }

    #[test]
    fn visible_buildings_match_type_and_area_only_selects_units() {
        use crate::game::BuildingType;
        let mut game = Game::new(to_sim(vec2(320.0, 320.0)));
        let team = game.spawn_team();
        let other = game.spawn_team();
        for (owner, x, kind) in [
            (team, 64.0, BuildingType::Producer),
            (team, 128.0, BuildingType::Producer),
            (team, 192.0, BuildingType::Warehouse),
            (team, 256.0, BuildingType::Producer),
            (other, 304.0, BuildingType::Producer),
        ] {
            assert!(game.place_building(owner, to_sim(vec2(x, 64.0)), kind.kind(20)));
        }
        let a = game.buildings().next().unwrap().id;
        let b = game.buildings().nth(1).unwrap().id;
        let unit = game.spawn_unit(to_sim(vec2(40.0, 120.0)), TeamMember(team));
        let mut selection = Selection::default();
        selection.select_visible_like(
            &mut game,
            team,
            SelectionHit::Building(a),
            Vec2::ZERO,
            vec2(220.0, 180.0),
            SelectMode::Replace,
        );
        assert_eq!(selection.buildings, [a, b].into_iter().collect());
        drag(
            &mut selection,
            &mut game,
            team,
            vec2(64.0, 64.0),
            vec2(64.0, 64.0),
            SelectMode::Remove,
        );
        assert_eq!(selection.buildings, [b].into_iter().collect());
        drag(
            &mut selection,
            &mut game,
            team,
            Vec2::ZERO,
            vec2(220.0, 180.0),
            SelectMode::Replace,
        );
        assert!(selection.buildings.is_empty());
        assert_eq!(selection.units, [unit].into_iter().collect());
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

        assert!(selection.recipients(&mut game, team).is_empty());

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
