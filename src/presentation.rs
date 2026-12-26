//! The only conversion boundary between world coordinates and presentation.
use crate::sim_math::{SimScalar, SimVec2, WORLD_LIMIT, vec2};
use macroquad::math::Vec2;

pub fn to_screen(v: SimVec2) -> Vec2 {
    Vec2::new(v.x.to_num(), v.y.to_num())
}
/// Quantize user input once. Extremely remote mouse positions are bounded to
/// the documented world range; non-finite camera output is rejected.
pub fn to_sim(v: Vec2) -> SimVec2 {
    vec2(to_sim_scalar(v.x), to_sim_scalar(v.y))
}
pub fn to_sim_scalar(v: f32) -> SimScalar {
    assert!(v.is_finite(), "non-finite presentation input");
    let bound: f32 = WORLD_LIMIT.to_num();
    SimScalar::strict_from_num(v.clamp(-bound, bound))
}
