//! Deterministic cellular terrain. All generation uses integer tile coordinates.
use crate::{
    map::{Map, TILE_SIZE, Tile},
    s,
    sim_math::*,
};

pub(crate) fn noise(seed: u64, x: i32, y: i32) -> u64 {
    let mut h = seed
        ^ (x as u64).wrapping_mul(0x9e3779b97f4a7c15)
        ^ (y as u64).wrapping_mul(0xbf58476d1ce4e5b9);
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d049bb133111eb);
    h ^ (h >> 31)
}
const CARDINAL: [TileVec2; 4] = [ivec2(1, 0), ivec2(-1, 0), ivec2(0, 1), ivec2(0, -1)];
fn d2(a: TileVec2, b: TileVec2) -> i64 {
    let d = a - b;
    i64::from(d.x) * i64::from(d.x) + i64::from(d.y) * i64::from(d.y)
}
pub(crate) struct Cells {
    pub owners: Vec<usize>,
    pub areas: Vec<usize>,
    pub ponds: Vec<TileVec2>,
    pub starts: usize,
}

pub(crate) fn generate(map: &mut Map, seed: u64, spawns: &[SimVec2]) -> Cells {
    let size = map.tiles.get_size();
    let mut centers: Vec<_> = spawns
        .iter()
        .map(|&p| map.tiles.position_to_tile(p))
        .collect();
    let spacing = 32
        .min((size.x.min(size.y) / 3).max(12))
        .max(size.x.max(size.y) / 12);
    for gy in 0..(size.y + spacing - 1) / spacing {
        for gx in 0..(size.x + spacing - 1) / spacing {
            let h = noise(seed, gx, gy);
            let p = ivec2(
                (gx * spacing + spacing / 4 + (h % (spacing / 2) as u64) as i32).min(size.x - 1),
                (gy * spacing + spacing / 4 + ((h >> 16) % (spacing / 2) as u64) as i32)
                    .min(size.y - 1),
            );
            if centers
                .iter()
                .all(|&q| d2(p, q) >= i64::from(spacing * spacing) * 3 / 4)
            {
                centers.push(p);
            }
        }
    }
    let count = map.tiles.get_tile_count();
    let mut owners = vec![0; count];
    let mut areas = vec![0usize; centers.len()];
    for (i, owner) in owners.iter_mut().enumerate() {
        let p = map.tiles.index_to_tile(i);
        // Low frequency coordinate warping erodes straight Voronoi edges.
        let h = noise(seed ^ 23, p.x / 5, p.y / 5);
        let warped = p + ivec2((h % 5) as i32 - 2, ((h >> 8) % 5) as i32 - 2);
        *owner = centers
            .iter()
            .enumerate()
            .min_by_key(|&(j, &q)| (d2(warped, q) * if j < spawns.len() { 1 } else { 2 }, j))
            .unwrap()
            .0;
        areas[*owner] += 1;
    }
    let safe = |p| centers[..spawns.len()].iter().any(|&q| d2(p, q) <= 100);
    // Each coarse boundary segment has a deterministic erosion mask. Remove
    // at least 30% of the candidate ridge tiles, with contiguous gaps.
    let mut ridges = vec![Vec::new(); centers.len()];
    for i in 0..count {
        let p = map.tiles.index_to_tile(i);
        if safe(p) {
            continue;
        }
        if CARDINAL.iter().any(|&d| {
            map.tiles
                .tile_to_index(p + ivec2(d.x * 2, d.y * 2))
                .is_some_and(|j| owners[j] != owners[i])
        }) {
            ridges[owners[i]].push((noise(seed ^ 42, p.x / 7, p.y / 7), i));
        }
    }
    for ridge in &mut ridges {
        ridge.sort_unstable();
        let removed = (ridge.len() * 35).div_ceil(100);
        for &(_, i) in &ridge[removed..] {
            map.tiles[i] = Tile::Mountain;
        }
    }

    let mut ponds = centers.clone();
    for (j, p) in ponds.iter_mut().enumerate() {
        if j < spawns.len() {
            // Reserve the HQ clearing; the home pond is deeper into its cell.
            let toward = ivec2((size.x / 2 - p.x).signum(), (size.y / 2 - p.y).signum());
            *p = *p + ivec2(toward.x * 13, toward.y * 13);
        }
    }
    for i in 0..count {
        let p = map.tiles.index_to_tile(i);
        if safe(p) || map.tiles[i] != Tile::Open {
            continue;
        }
        let j = owners[i];
        let r = (areas[j].isqrt() as i32 / 5).clamp(2, 9);
        let radius = r + (noise(seed ^ 123, p.x / 3, p.y / 3) % 3) as i32 - 1;
        let dist = d2(p, ponds[j]);
        if dist <= i64::from(radius * radius) {
            map.tiles[i] = if dist <= i64::from((r / 3).pow(2)) && r >= 5 {
                Tile::Water
            } else {
                Tile::Pond
            };
        }
    }
    // Connect each cell's entrance to the main component. Three-tile corridors
    // preserve clearance even for the largest mobile unit.
    let root = map.tiles.position_to_tile(spawns[0]);
    let mut reachable = map.reachable(root);
    for &center in &centers {
        let point = map
            .nearest_open(map.tiles.tile_to_position(center) + SimVec2::splat(TILE_SIZE / s!(2)));
        let b = map.tiles.position_to_tile(point);
        if reachable[map.tiles.tile_to_index(b).unwrap()] {
            continue;
        }
        let mut p = b;
        loop {
            let already = reachable[map.tiles.tile_to_index(p).unwrap()];
            for y in -1..=1 {
                for x in -1..=1 {
                    if let Some(t) = map.tiles.get_mut(p + ivec2(x, y)) {
                        *t = Tile::Open;
                    }
                }
            }
            if already || p == root {
                break;
            }
            if (p.x - root.x).abs() > (p.y - root.y).abs() {
                p.x += (root.x - p.x).signum();
            } else {
                p.y += (root.y - p.y).signum();
            }
        }
        reachable = map.reachable(root);
    }
    Cells {
        owners,
        areas,
        ponds,
        starts: spawns.len(),
    }
}
