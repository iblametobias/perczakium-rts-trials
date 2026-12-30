use macroquad::{math::Vec2, miniquad::window};

pub struct Camera {
    pub position: Vec2,
    pub zoom: f32,
}

impl Camera {
    pub fn new(position: Vec2) -> Self {
        Self {
            position,
            zoom: 1.0,
        }
    }

    /// Camera remains inside the map; center axes smaller than the viewport.
    pub fn constrain(&mut self, map: Vec2, viewport: Vec2) {
        let half = viewport / (2.0 * self.zoom);
        let lo = half.min(map * 0.5);
        let hi = (map - half).max(map * 0.5);
        self.position = self.position.clamp(lo, hi);
    }

    pub fn zoom_at(&mut self, mouse: Vec2, factor: f32, map: Vec2, viewport: Vec2) {
        let before = self.to_world_position(mouse);
        let fit = (viewport.x / map.x).min(viewport.y / map.y).clamp(0.05, 1.0);
        self.zoom = (self.zoom * factor).clamp(fit, 8.0);
        self.position += before - self.to_world_position(mouse);
        self.constrain(map, viewport);
    }

    pub fn to_screen_position(&self, position: Vec2) -> Vec2 {
        (position - self.position) * self.zoom + Vec2::from(window::screen_size()) * 0.5
    }

    pub fn to_world_position(&self, position: Vec2) -> Vec2 {
        (position - Vec2::from(window::screen_size()) * 0.5) / self.zoom + self.position
    }
}
