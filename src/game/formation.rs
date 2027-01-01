//! Static formations: slots around a destination, and which unit takes which

use std::cmp::Reverse;

use crate::{map::Map, s, sim_math::*};

use super::physics::AVOID_MARGIN;

/// Room between neighbouring slots on top of the distance avoidance reacts to
const SLOT_GAP: SimScalar = s!(0.5);

/// Distance between neighbouring slots of units of `radius`
pub(super) fn spacing(radius: SimScalar) -> SimScalar {
    radius
        .strict_add(radius)
        .strict_add(AVOID_MARGIN)
        .strict_add(SLOT_GAP)
}

/// The open point a formation around `destination` is built on. Posts have to be
/// in plain view of it, since that is where the flow field takes a unit
pub(super) fn anchor(
    map: &Map,
    border: SimVec2,
    destination: SimVec2,
    radius: SimScalar,
) -> SimVec2 {
    let r = SimVec2::splat(radius);
    map.collide(map.nearest_open(destination), radius)
        .clamp(r, border - r)
}

/// Whether a unit of `radius` can stand on `slot` and walk there from `anchor`
pub(super) fn is_valid_slot(
    map: &Map,
    border: SimVec2,
    anchor: SimVec2,
    slot: SimVec2,
    radius: SimScalar,
) -> bool {
    slot.x >= radius
        && slot.y >= radius
        && slot.x <= border.x - radius
        && slot.y <= border.y - radius
        && map.collide(slot, radius) == slot
        && map.can_pass(anchor, slot, radius)
}

/// Up to `count` slots about `sqrt(count)` wide, centred on `anchor` and facing
/// `forward`. Returns the ranks front to back, each ordered left to right.
/// Slots lost to walls are made up for around the block, and fewer than `count`
/// are returned only if there is no room for the rest
pub(super) fn ranks(
    map: &Map,
    border: SimVec2,
    anchor: SimVec2,
    forward: SimVec2,
    radius: SimScalar,
    count: usize,
) -> Vec<Vec<SimVec2>> {
    let reachable = map.reachable(map.tiles.position_to_tile(anchor));

    // no slot can be further from the anchor than the reachable tiles go
    let extent = reachable
        .iter()
        .enumerate()
        .filter(|&(_, &open)| open)
        .fold(SimVec2::ZERO, |extent, (i, _)| {
            let min = map.tiles.index_to_position(i);
            let max = min + SimVec2::splat(map.tiles.get_tile_size());
            extent.max((min - anchor).abs()).max((max - anchor).abs())
        })
        .length();

    let columns = count.isqrt() + usize::from(count.isqrt() * count.isqrt() < count);
    let (columns, rows) = (columns as i64, count.div_ceil(columns) as i64);
    let spacing = spacing(radius);
    let half = spacing / s!(2);
    let side = forward.perp();

    // cells are offset from the centre in half steps, so both parities fit
    let offset = |row: i64, column: i64| (2 * row - (rows - 1), 2 * column - (columns - 1));
    let slot = |row: i64, column: i64| {
        let (back, right) = offset(row, column);
        anchor - forward * (half * SimScalar::strict_from_num(back))
            + side * (half * SimScalar::strict_from_num(right))
    };

    let mut taken: Vec<(i64, i64, SimVec2)> = Vec::with_capacity(count);
    let mut take = |cells: &[(i64, i64)]| {
        for &(row, column) in cells {
            if taken.len() == count {
                break;
            }

            let p = slot(row, column);
            if map.tiles.position_to_index(p).is_some_and(|i| reachable[i])
                && is_valid_slot(map, border, anchor, p, radius)
            {
                taken.push((row, column, p));
            }
        }
        taken.len() == count
    };

    // the block itself, front rank first, a partial last rank in the middle
    let mut cells: Vec<_> = (0..rows)
        .flat_map(|row| (0..columns).map(move |column| (row, column)))
        .collect();
    cells.sort_unstable_by_key(|&(row, column)| (row, offset(row, column).1.abs(), column));

    let mut ring = 0;
    while !take(&cells) {
        ring += 1;
        if spacing.strict_mul(SimScalar::strict_from_num(ring)) > extent {
            break;
        }

        // the next ring around the block, closest first and behind before ahead
        let (top, bottom) = (-ring, rows - 1 + ring);
        let (left, right) = (-ring, columns - 1 + ring);
        cells = (left..=right)
            .flat_map(|column| [(top, column), (bottom, column)])
            .chain((top + 1..bottom).flat_map(|row| [(row, left), (row, right)]))
            .collect();
        cells.sort_unstable_by_key(|&(row, column)| {
            let (back, side) = offset(row, column);
            (back * back + side * side, Reverse(row), column)
        });
    }

    taken.sort_unstable_by_key(|&(row, column, _)| (row, column));
    taken
        .chunk_by(|a, b| a.0 == b.0)
        .map(|rank| rank.iter().map(|&(.., p)| p).collect())
        .collect()
}

/// Front units take the front rank, and keep their left to right order within
/// it. Ties go by entity. Units left without a slot are the rearmost ones
pub(super) fn assign(
    ranks: &[Vec<SimVec2>],
    mut units: Vec<(hecs::Entity, SimVec2, u8)>,
    forward: SimVec2,
) -> Vec<(hecs::Entity, SimVec2)> {
    let side = forward.perp();
    units.sort_unstable_by_key(|&(unit, p, role)| (role, Reverse(p.dot(forward)), unit));

    let mut posts = Vec::with_capacity(units.len());
    let mut rest = units.as_mut_slice();
    for rank in ranks {
        let (row, behind) = rest.split_at_mut(rank.len().min(rest.len()));
        row.sort_unstable_by_key(|&(unit, p, _)| (p.dot(side), unit));
        posts.extend(
            row.iter()
                .zip(rank)
                .map(|(&(unit, _, _), &slot)| (unit, slot)),
        );
        rest = behind;
    }

    posts
}
