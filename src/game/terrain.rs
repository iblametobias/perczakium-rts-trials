//! Seeded two-field Perlin FBM, using the same fixed-point arithmetic on every peer.
use crate::{map::{Map, Tile, TILE_SIZE}, s, sim_math::*};

fn gradient(seed: u64, x: i32, y: i32, dx: SimScalar, dy: SimScalar) -> SimScalar {
    let mut h = seed ^ (x as u64).wrapping_mul(0x9e3779b97f4a7c15) ^ (y as u64).wrapping_mul(0xbf58476d1ce4e5b9);
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d049bb133111eb);
    match (h ^ (h >> 31)) & 7 {
        0 => dx, 1 => -dx, 2 => dy, 3 => -dy,
        4 => (dx + dy) * s!(0.7071), 5 => (dx - dy) * s!(0.7071),
        6 => (-dx + dy) * s!(0.7071), _ => (-dx - dy) * s!(0.7071),
    }
}

fn fade(t: SimScalar) -> SimScalar { t * t * t * (t * (t * s!(6) - s!(15)) + s!(10)) }
fn lerp(a: SimScalar, b: SimScalar, t: SimScalar) -> SimScalar { a + (b - a) * t }

fn perlin(seed: u64, p: SimVec2) -> SimScalar {
    let q = p.floor();
    let x = q.x.to_num::<i32>();
    let y = q.y.to_num::<i32>();
    let d = p - q;
    let u = fade(d.x);
    let v = fade(d.y);
    let a = lerp(gradient(seed, x, y, d.x, d.y), gradient(seed, x + 1, y, d.x - s!(1), d.y), u);
    let b = lerp(gradient(seed, x, y + 1, d.x, d.y - s!(1)), gradient(seed, x + 1, y + 1, d.x - s!(1), d.y - s!(1)), u);
    lerp(a, b, v)
}

fn fbm(seed: u64, mut p: SimVec2) -> SimScalar {
    let (mut value, mut amplitude) = (s!(0), s!(0.5));
    for octave in 0..6 {
        value += perlin(seed.wrapping_add(octave), p) * amplitude;
        p = p * s!(2);
        amplitude = amplitude / s!(2);
    }
    value
}

pub fn generate(map: &mut Map, seed: u64, spawns: &[SimVec2]) {
    let dimensions = map.tiles.get_size();
    for y in 0..dimensions.y {
        for x in 0..dimensions.x {
            let tile = ivec2(x, y);
            let p = map.tiles.tile_to_position(tile) + SimVec2::splat(TILE_SIZE / s!(2));
            if spawns.iter().any(|&spawn| (p - spawn).abs().x <= s!(120) && (p - spawn).abs().y <= s!(120)) { continue; }
            let a = fbm(seed, p / s!(320));
            if a.abs() <= s!(0.048) && fbm(seed ^ 0x7f4a7c159e3779b9, p / s!(208)) >= s!(0.065) {
                *map.tiles.get_mut(tile).unwrap() = Tile::Wall;
            }
        }
    }
    // Ensure every spawn belongs to the same walkable component; only carve if necessary.
    if let Some(&first) = spawns.first() {
        for &spawn in &spawns[1..] {
            let a = map.tiles.position_to_tile(first);
            let b = map.tiles.position_to_tile(spawn);
            let mut seen = vec![false; map.tiles.get_tile_count()];
            let mut queue = std::collections::VecDeque::from([a]);
            seen[map.tiles.tile_to_index(a).unwrap()] = true;
            while let Some(p) = queue.pop_front() {
                if p == b { break; }
                for d in [ivec2(1,0), ivec2(-1,0), ivec2(0,1), ivec2(0,-1)] {
                    let n = p + d;
                    if let Some(i) = map.tiles.tile_to_index(n) && !seen[i] && map.is_open(n) {
                        seen[i] = true; queue.push_back(n);
                    }
                }
            }
            if !seen[map.tiles.tile_to_index(b).unwrap()] {
                // Three tiles wide, so units on opposite routes have room to pass.
                let mut p = a;
                loop {
                    for dy in -1..=1 { for dx in -1..=1 {
                        if let Some(t) = map.tiles.get_mut(p + ivec2(dx,dy)) { *t = Tile::Open; }
                    }}
                    if p == b { break; }
                    if p.x != b.x { p.x += (b.x-p.x).signum(); } else { p.y += (b.y-p.y).signum(); }
                }
            }
        }
    }
}
