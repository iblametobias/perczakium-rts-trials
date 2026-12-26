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

    pub fn to_screen_position(&self, position: Vec2) -> Vec2 {
        (position - self.position) * self.zoom + Vec2::from(window::screen_size()) * 0.5
    }

    pub fn to_world_position(&self, position: Vec2) -> Vec2 {
        (position - Vec2::from(window::screen_size()) * 0.5) / self.zoom + self.position
    }
}
