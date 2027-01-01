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

    pub fn focus(&mut self, position: Vec2, map: Vec2, viewport: Vec2) {
        let fit = (viewport.x / map.x)
            .min(viewport.y / map.y)
            .clamp(0.05, 1.0);
        let margin = position.min(map - position).max(Vec2::splat(1.0));
        let needed = (viewport.x / (2.0 * margin.x)).max(viewport.y / (2.0 * margin.y));
        self.zoom = needed.max(fit);
        self.position = position;
        self.constrain(map, viewport);
    }

    pub fn zoom_at(&mut self, mouse: Vec2, factor: f32, map: Vec2, viewport: Vec2) {
        let before = self.to_world_position(mouse);
        let fit = (viewport.x / map.x)
            .min(viewport.y / map.y)
            .clamp(0.05, 1.0);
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_centers_base_in_landscape_and_portrait() {
        for map in [Vec2::new(1920.0, 1080.0), Vec2::new(1080.0, 1920.0)] {
            let base = map * Vec2::new(0.125, 0.222);
            for viewport in [Vec2::new(1366.0, 768.0), Vec2::new(400.0, 800.0)] {
                let mut camera = Camera::new(map / 2.0);
                camera.focus(base, map, viewport);
                assert!(camera.position.distance(base) < 0.01);
                let half = viewport / (2.0 * camera.zoom);
                assert!((camera.position - half).min_element() >= -0.01);
                assert!((map - camera.position - half).min_element() >= -0.01);
            }
        }
    }
}
