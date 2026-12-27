//! Deterministic Q48.16 math. No presentation or floating-point dependencies.
use core::{
    fmt,
    ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign},
};
use fixed::types::I48F16;

pub type SimScalar = I48F16;

/// Decimal constants are parsed by fixed at compile time, never through a float.
#[macro_export]
macro_rules! s {
    ($value:literal) => {
        const { $crate::sim_math::SimScalar::lit(stringify!($value)) }
    };
}

pub const TICKS_PER_SECOND: u32 = 20;
pub const TICK_DT: SimScalar =
    SimScalar::from_bits(((1i64 << 16) + TICKS_PER_SECOND as i64 / 2) / TICKS_PER_SECOND as i64);
/// Bound on world dimensions and external world coordinates. Two opposite
/// corners of [-16000,16000]^2 still have representable squared distance.
pub const WORLD_LIMIT: SimScalar = s!(16000);

/// Native 64-bit division, truncating towards zero.
#[inline]
pub fn div(a: SimScalar, b: SimScalar) -> SimScalar {
    let n = a.to_bits().checked_mul(1 << 16).expect("division overflow");
    SimScalar::from_bits(n / b.to_bits())
}

pub fn sqrt(value: SimScalar) -> SimScalar {
    assert!(value >= SimScalar::ZERO, "negative square root");
    SimScalar::from_bits(
        (value.to_bits() as u64)
            .checked_mul(1 << 16)
            .expect("sqrt overflow")
            .isqrt() as i64,
    )
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SimVec2 {
    pub x: SimScalar,
    pub y: SimScalar,
}

pub const fn vec2(x: SimScalar, y: SimScalar) -> SimVec2 {
    SimVec2 { x, y }
}

impl SimVec2 {
    pub const ZERO: Self = Self::splat(SimScalar::ZERO);
    pub const X: Self = vec2(SimScalar::ONE, SimScalar::ZERO);
    pub const fn new(x: SimScalar, y: SimScalar) -> Self {
        vec2(x, y)
    }
    pub const fn splat(v: SimScalar) -> Self {
        vec2(v, v)
    }
    pub fn from_ints(x: i32, y: i32) -> Self {
        vec2(SimScalar::strict_from_num(x), SimScalar::strict_from_num(y))
    }
    pub fn in_world_range(self) -> bool {
        self.x >= -WORLD_LIMIT
            && self.x <= WORLD_LIMIT
            && self.y >= -WORLD_LIMIT
            && self.y <= WORLD_LIMIT
    }
    fn raw_dot(self, b: Self) -> i64 {
        let x = self.x.to_bits().checked_mul(b.x.to_bits());
        let y = self.y.to_bits().checked_mul(b.y.to_bits());
        x.zip(y)
            .and_then(|(x, y)| x.checked_add(y))
            .expect("vector dot overflow")
    }
    pub fn dot(self, b: Self) -> SimScalar {
        SimScalar::from_bits(self.raw_dot(b) >> 16)
    }
    pub fn length_squared(self) -> SimScalar {
        self.dot(self)
    }
    pub fn length(self) -> SimScalar {
        SimScalar::from_bits((self.raw_dot(self) as u64).isqrt() as i64)
    }
    pub fn distance_squared(self, b: Self) -> SimScalar {
        (self - b).length_squared()
    }
    pub fn distance(self, b: Self) -> SimScalar {
        (self - b).length()
    }
    pub fn normalize(self) -> Self {
        self / self.length()
    }
    pub fn normalize_or_zero(self) -> Self {
        if self == Self::ZERO {
            self
        } else {
            self.normalize()
        }
    }
    pub fn clamp_length_max(self, max: SimScalar) -> Self {
        assert!(max >= SimScalar::ZERO);
        // no square root when the vector is clearly short enough
        if self.length_squared() < max.strict_mul(max) {
            return self;
        }
        let l = self.length();
        if l > max { (self / l) * max } else { self }
    }
    pub fn perp(self) -> Self {
        vec2(
            self.y.checked_neg().expect("vector negation overflow"),
            self.x,
        )
    }
    pub fn min(self, b: Self) -> Self {
        vec2(self.x.min(b.x), self.y.min(b.y))
    }
    pub fn max(self, b: Self) -> Self {
        vec2(self.x.max(b.x), self.y.max(b.y))
    }
    pub fn clamp(self, lo: Self, hi: Self) -> Self {
        vec2(self.x.clamp(lo.x, hi.x), self.y.clamp(lo.y, hi.y))
    }
    pub fn abs(self) -> Self {
        vec2(
            self.x.checked_abs().expect("abs overflow"),
            self.y.checked_abs().expect("abs overflow"),
        )
    }
    pub fn signum(self) -> Self {
        fn sign(x: SimScalar) -> SimScalar {
            SimScalar::strict_from_num(x.to_bits().signum())
        }
        vec2(sign(self.x), sign(self.y))
    }
    pub fn floor(self) -> Self {
        vec2(self.x.floor(), self.y.floor())
    }
    pub fn ceil(self) -> Self {
        vec2(
            self.x.checked_ceil().expect("ceil overflow"),
            self.y.checked_ceil().expect("ceil overflow"),
        )
    }
    pub fn as_ivec2(self) -> TileVec2 {
        ivec2(
            self.x.round_to_zero().to_num(),
            self.y.round_to_zero().to_num(),
        )
    }
    pub fn div_euclid(self, b: Self) -> Self {
        vec2(self.x.div_euclid(b.x), self.y.div_euclid(b.y))
    }
    pub fn component_mul(self, b: Self) -> Self {
        vec2(self.x.strict_mul(b.x), self.y.strict_mul(b.y))
    }
}
impl Add for SimVec2 {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        vec2(self.x.strict_add(b.x), self.y.strict_add(b.y))
    }
}
impl Sub for SimVec2 {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        vec2(self.x.strict_sub(b.x), self.y.strict_sub(b.y))
    }
}
impl Neg for SimVec2 {
    type Output = Self;
    fn neg(self) -> Self {
        vec2(
            self.x.checked_neg().expect("negation overflow"),
            self.y.checked_neg().expect("negation overflow"),
        )
    }
}
impl AddAssign for SimVec2 {
    fn add_assign(&mut self, b: Self) {
        *self = *self + b;
    }
}
impl SubAssign for SimVec2 {
    fn sub_assign(&mut self, b: Self) {
        *self = *self - b;
    }
}
impl Mul<SimScalar> for SimVec2 {
    type Output = Self;
    fn mul(self, b: SimScalar) -> Self {
        vec2(self.x.strict_mul(b), self.y.strict_mul(b))
    }
}
impl Div<SimScalar> for SimVec2 {
    type Output = Self;
    fn div(self, b: SimScalar) -> Self {
        vec2(div(self.x, b), div(self.y, b))
    }
}
impl fmt::Display for SimVec2 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({}, {})", self.x, self.y)
    }
}

/// Exact dimension ceil; dividing in Q48.16 first can discard a sub-tile bit.
pub fn grid_dimensions(size: SimVec2, tile_size: SimScalar) -> TileVec2 {
    assert!(tile_size > s!(0) && size.x > s!(0) && size.y > s!(0));
    let tiles = |v: SimScalar| {
        let n = v.to_bits();
        let d = tile_size.to_bits();
        i32::try_from(n / d + i64::from(n % d != 0)).expect("grid dimension overflow")
    };
    ivec2(tiles(size.x), tiles(size.y))
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileVec2 {
    pub x: i32,
    pub y: i32,
}
pub const fn ivec2(x: i32, y: i32) -> TileVec2 {
    TileVec2 { x, y }
}
impl TileVec2 {
    pub const ZERO: Self = ivec2(0, 0);
    pub const ONE: Self = ivec2(1, 1);
    pub const fn new(x: i32, y: i32) -> Self {
        ivec2(x, y)
    }
    pub fn as_vec2(self) -> SimVec2 {
        SimVec2::from_ints(self.x, self.y)
    }
    pub fn clamp(self, lo: Self, hi: Self) -> Self {
        ivec2(self.x.clamp(lo.x, hi.x), self.y.clamp(lo.y, hi.y))
    }
    pub fn abs(self) -> Self {
        ivec2(self.x.abs(), self.y.abs())
    }
    pub fn element_sum(self) -> i32 {
        self.x + self.y
    }
}
impl Add for TileVec2 {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        ivec2(self.x + b.x, self.y + b.y)
    }
}
impl Sub for TileVec2 {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        ivec2(self.x - b.x, self.y - b.y)
    }
}
impl From<TileVec2> for (i32, i32) {
    fn from(v: TileVec2) -> Self {
        (v.x, v.y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_vector_math() {
        let a = SimVec2::from_ints(3, 4);
        assert_eq!(a.length(), s!(5));
        assert_eq!(a.length_squared(), s!(25));
        assert_eq!(a.dot(a.perp()), s!(0));
        assert_eq!(a + a - a, a);
        assert_eq!(sqrt(s!(25)), s!(5));
        assert!((a.normalize().length() - s!(1)).abs() <= SimScalar::from_bits(2));
        assert_eq!(SimVec2::ZERO.normalize_or_zero(), SimVec2::ZERO);
        assert_eq!(
            vec2(SimScalar::from_bits(1), s!(0)).normalize_or_zero(),
            SimVec2::X
        );
        assert_eq!(vec2(s!(-0.1), s!(1.9)).floor().as_ivec2(), ivec2(-1, 1));
    }
    #[test]
    fn documented_range() {
        let p = SimVec2::splat(WORLD_LIMIT);
        assert_eq!(p.distance_squared(-p), s!(2048000000));
    }
    #[test]
    #[should_panic(expected = "vector dot overflow")]
    fn overflow_panics() {
        let _ = SimVec2::splat(s!(100000)).length_squared();
    }
}
