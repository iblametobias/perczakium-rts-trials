use std::collections::{BTreeMap, BTreeSet};

use macroquad::{
    color,
    math::Vec2,
    shapes,
    texture::{self, DrawTextureParams, Image, Texture2D},
};

use crate::{
    camera::Camera,
    map::{TILE_SIZE, Tile},
    presentation::to_screen,
};

use super::{BuildingKind, BuildingType, Collider, Game, Health, Position, PreviousPosition, TeamMember};

const CIRCLE_TEXTURE_SIZE: u16 = 32;
const SELECTION_COLOR: color::Color = color::GREEN;

#[derive(Default)]
pub struct Renderer {
    circle: Option<Texture2D>,
    colors: BTreeMap<hecs::Entity, color::Color>,
}
impl Renderer {
    pub fn set_team_color(&mut self, team: hecs::Entity, color: color::Color) {
        self.colors.insert(team, color);
    }
    pub fn placement_preview(
        &self,
        game: &Game,
        camera: &Camera,
        center: crate::sim_math::SimVec2,
        kind: BuildingType,
        affordable: bool,
    ) {
        let p = camera.to_screen_position(to_screen(game.building_min_kind(center, kind)));
        let size = kind.footprint().to_num::<f32>() * camera.zoom;
        let c = if affordable && game.can_place_building_kind(center, kind) { color::GREEN } else { color::RED };
        shapes::draw_rectangle(p.x, p.y, size, size, color::Color::new(c.r, c.g, c.b, 0.35));
        shapes::draw_rectangle_lines(p.x, p.y, size, size, 2.0, c);
        let mid = p + Vec2::splat(size / 2.0);
        match kind {
            BuildingType::Headquarters => shapes::draw_rectangle(mid.x-size/3.0, mid.y-size/3.0, size*2.0/3.0, size*2.0/3.0, c),
            BuildingType::Warehouse => shapes::draw_rectangle(mid.x - size / 5.0, mid.y - size / 5.0, size / 2.5, size / 2.5, c),
            BuildingType::Producer => shapes::draw_circle(mid.x, mid.y, size / 4.0, c),
            BuildingType::Tower => shapes::draw_circle_lines(mid.x, mid.y, size / 3.0, 3.0, c),
        }
    }

    pub fn render(
        &mut self,
        game: &Game,
        alpha: f32,
        camera: &Camera,
        selected: &BTreeSet<hecs::Entity>,
    ) {
        for (i, &tile) in (&game.map.tiles).into_iter().enumerate() {
            if tile == Tile::Wall {
                let p = camera.to_screen_position(to_screen(game.map.tiles.index_to_position(i)));
                let s = TILE_SIZE.to_num::<f32>() * camera.zoom;
                shapes::draw_rectangle(p.x, p.y, s, s, color::GRAY);
            }
        }

        for d in game.deposits().iter().filter(|d| d.remaining > 0) {
            let p = camera.to_screen_position(to_screen(d.position));
            shapes::draw_circle(p.x,p.y,(5.0*camera.zoom).max(2.0),color::GOLD);
        }
        for building in game.buildings() {
            let p = camera.to_screen_position(to_screen(building.min));
            let s = building.footprint().to_num::<f32>() * camera.zoom;
            let color = self
                .colors
                .get(&building.team)
                .map_or(color::WHITE, |c| *c);
            if building.construction != 0 {
                shapes::draw_rectangle(p.x,p.y,s,s,color::Color::new(color.r,color.g,color.b,0.22));
                shapes::draw_rectangle_lines(p.x,p.y,s,s,2.0,color);
                continue;
            }
            shapes::draw_rectangle(p.x, p.y, s, s, color);
            if building.health.current < building.health.max {
                let fraction = building.health.current.to_num::<f32>() / building.health.max.to_num::<f32>();
                shapes::draw_rectangle(p.x, p.y - 5.0, s, 3.0, color::DARKGRAY);
                shapes::draw_rectangle(p.x, p.y - 5.0, s * fraction, 3.0, color::GREEN);
            }
            // dark square for a warehouse, dark disc for a producer
            let mid = p + Vec2::splat(s / 2.0);
            match building.kind {
                BuildingKind::Headquarters => shapes::draw_rectangle_lines(mid.x-s/3.0, mid.y-s/3.0, s*2.0/3.0, s*2.0/3.0, 3.0, color::BLACK),
                BuildingKind::Warehouse => shapes::draw_rectangle(
                    mid.x - s / 5.0,
                    mid.y - s / 5.0,
                    s / 2.5,
                    s / 2.5,
                    color::BLACK,
                ),
                BuildingKind::Tower => shapes::draw_circle_lines(mid.x, mid.y, s / 3.0, 3.0, color::BLACK),
                BuildingKind::Producer { .. } => {
                    shapes::draw_circle(mid.x, mid.y, s / 4.0, color::BLACK)
                }
            }
        }

        let circle = self.circle.get_or_insert_with(circle_texture);

        // rings go under all units, so they never cover a neighbour
        for (unit, pos, prev, col) in game
            .entities
            .query::<(hecs::Entity, &Position, &PreviousPosition, &Collider)>()
            .iter()
        {
            if !selected.contains(&unit) {
                continue;
            }

            let r = col.radius.to_num::<f32>() * camera.zoom;
            let p = camera.to_screen_position(to_screen(prev.0).lerp(to_screen(pos.0), alpha));
            draw_disc(circle, p, (r * 1.4).max(r + 1.5), SELECTION_COLOR);
        }

        for (pos, prev, col, team, kind, rotation) in game
            .entities
            .query::<(&Position, &PreviousPosition, &Collider, Option<&TeamMember>, Option<&super::UnitKind>, &super::Rotation)>()
            .iter()
        {
            let color = team
                .and_then(|t| self.colors.get(&t.0))
                .map_or(color::WHITE, |c| *c);

            let p = camera.to_screen_position(to_screen(prev.0).lerp(to_screen(pos.0), alpha));

            let radius = col.radius.to_num::<f32>() * camera.zoom;
            match kind.copied().unwrap_or(super::UnitKind::Infantry) {
                super::UnitKind::Cannon | super::UnitKind::Worker => shapes::draw_rectangle(p.x-radius, p.y-radius, radius*2.0, radius*2.0, color),
                super::UnitKind::Scout => shapes::draw_poly(p.x, p.y, 3, radius, 0.0, color),
                super::UnitKind::Ranged => shapes::draw_poly(p.x, p.y, 4, radius, 0.0, color),
                _ => draw_disc(circle, p, radius, color),
            }
            let heading = to_screen(rotation.forward) * radius;
            shapes::draw_line(p.x,p.y,p.x+heading.x,p.y+heading.y,1.0, color::BLACK);
        }

        for shot in game.projectiles() {
            let p = camera
                .to_screen_position(to_screen(shot.previous).lerp(to_screen(shot.position), alpha));
            let r = (shot.radius.to_num::<f32>() * camera.zoom).max(1.0);
            draw_disc(circle, p, r, color::YELLOW);
        }

        // only the wounded get a bar, over everything else
        for (pos, prev, col, health) in game
            .entities
            .query::<(&Position, &PreviousPosition, &Collider, &Health)>()
            .iter()
        {
            if health.current >= health.max {
                continue;
            }
            let r = col.radius.to_num::<f32>() * camera.zoom;
            let p = camera.to_screen_position(to_screen(prev.0).lerp(to_screen(pos.0), alpha));
            let left = health.current.to_num::<f32>() / health.max.to_num::<f32>();
            let (x, y, w, h) = (p.x - r, p.y - r - 4.0, 2.0 * r, 2.0);
            shapes::draw_rectangle(x, y, w, h, color::DARKGRAY);
            shapes::draw_rectangle(x, y, w * left, h, color::GREEN);
        }
    }
}

fn draw_disc(circle: &Texture2D, center: Vec2, radius: f32, color: color::Color) {
    texture::draw_texture_ex(
        circle,
        center.x - radius,
        center.y - radius,
        color,
        DrawTextureParams {
            dest_size: Some(Vec2::splat(2.0 * radius)),
            ..Default::default()
        },
    );
}

/// White antialiased disc, tinted when drawn
fn circle_texture() -> Texture2D {
    let size = CIRCLE_TEXTURE_SIZE;
    let half = size as f32 / 2.0;
    let mut image = Image::gen_image_color(size, size, color::BLANK);

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - half;
            let dy = y as f32 + 0.5 - half;
            let alpha = (half - dx.hypot(dy)).clamp(0.0, 1.0);

            image.set_pixel(x as u32, y as u32, color::Color::new(1.0, 1.0, 1.0, alpha));
        }
    }

    Texture2D::from_image(&image)
}
