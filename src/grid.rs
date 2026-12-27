use crate::{s, sim_math::*};
use std::ops::{Index, IndexMut};

/// 2D dense grid stored in a flat vector.
///
/// Layout:
/// ```text
/// [0,0] [1,0] [2,0]
/// [0,1] [1,1] [2,1]
/// ```
///
/// Internal indexing:
/// ```text
/// index = y * width + x
/// ```
#[derive(Default, Clone)]
pub struct Grid<T: Default + Clone> {
    size: TileVec2,
    tile_size: SimScalar,

    tiles: Vec<T>,
}

impl<T: Default + Clone> Grid<T> {
    /// Creates a new grid filled with default values.
    pub fn new(size: TileVec2, tile_size: SimScalar) -> Self {
        assert!(size.x > 0 && size.y > 0 && tile_size > s!(0));
        let count = size.x.checked_mul(size.y).expect("grid size overflow") as usize;
        Self {
            size,
            tile_size: tile_size,

            // Fill every tile with T::default().
            tiles: vec![T::default(); count],
        }
    }

    /// Converts tile coordinates into a flat vector index.
    ///
    /// Returns None if tile is outside the grid.
    pub fn tile_to_index(&self, tile: TileVec2) -> Option<usize> {
        if !self.in_bounds(tile) {
            return None;
        }

        Some((tile.y * self.size.x + tile.x) as usize)
    }

    /// Converts tile coordinates into world-space position.
    ///
    /// Position refers to tile origin, not center.
    pub fn tile_to_position(&self, tile: TileVec2) -> SimVec2 {
        tile.as_vec2() * self.tile_size
    }

    /// Converts flat index into world-space position.
    pub fn index_to_position(&self, index: usize) -> SimVec2 {
        self.tile_to_position(self.index_to_tile(index))
    }

    /// Converts flat index into tile coordinates.
    pub fn index_to_tile(&self, index: usize) -> TileVec2 {
        TileVec2::new(index as i32 % self.size.x, index as i32 / self.size.x)
    }

    /// Converts world-space position into tile coordinates.
    ///
    /// Uses Euclidean division so negative positions work correctly.
    pub fn position_to_tile(&self, position: SimVec2) -> TileVec2 {
        ivec2(
            i32::try_from(if (self.tile_size.to_bits() as u64).is_power_of_two() {
                position.x.to_bits() >> self.tile_size.to_bits().trailing_zeros()
            } else {
                position.x.to_bits().div_euclid(self.tile_size.to_bits())
            })
            .expect("tile x overflow"),
            i32::try_from(if (self.tile_size.to_bits() as u64).is_power_of_two() {
                position.y.to_bits() >> self.tile_size.to_bits().trailing_zeros()
            } else {
                position.y.to_bits().div_euclid(self.tile_size.to_bits())
            })
            .expect("tile y overflow"),
        )
    }

    /// Converts world-space position into flat index.
    ///
    /// Returns None if outside grid.
    pub fn position_to_index(&self, position: SimVec2) -> Option<usize> {
        self.tile_to_index(self.position_to_tile(position))
    }

    /// Returns true if tile coordinates are inside grid bounds.
    pub fn in_bounds(&self, tile: TileVec2) -> bool {
        0 <= tile.x && tile.x < self.size.x && 0 <= tile.y && tile.y < self.size.y
    }

    /// Returns total grid size in world-space units.
    pub fn world_bounds(&self) -> SimVec2 {
        self.size.as_vec2() * self.tile_size
    }

    /// Returns a reference to the value at a tile position.
    ///
    /// Returns None if the tile is outside grid bounds.
    pub fn get(&self, tile: TileVec2) -> Option<&T> {
        self.tile_to_index(tile).map(|i| &self.tiles[i])
    }

    /// Returns a mutable reference to the value at a tile position.
    ///
    /// Returns None if the tile is outside grid bounds.
    pub fn get_mut(&mut self, tile: TileVec2) -> Option<&mut T> {
        self.tile_to_index(tile).map(|i| &mut self.tiles[i])
    }

    /// Returns a reference to the value at a tile position without bounds checks.
    ///
    /// Safety:
    /// - Tile must be inside grid bounds
    /// - Out-of-bounds access causes undefined behavior
    pub unsafe fn get_unchecked(&self, tile: TileVec2) -> &T {
        let i = (tile.y * self.size.x + tile.x) as usize;
        unsafe { self.tiles.get_unchecked(i) }
    }

    /// Returns a mutable reference to the value at a tile position without bounds checks.
    ///
    /// Safety:
    /// - Tile must be inside grid bounds
    /// - Out-of-bounds access causes undefined behavior
    pub unsafe fn get_unchecked_mut(&mut self, tile: TileVec2) -> &mut T {
        let i = (tile.y * self.size.x + tile.x) as usize;
        unsafe { self.tiles.get_unchecked_mut(i) }
    }

    /// Attempts to set tile value.
    ///
    /// Does nothing if index is invalid.
    pub fn try_set_tile(&mut self, index: usize, value: T) {
        if let Some(tile) = self.tiles.get_mut(index) {
            *tile = value;
        }
    }

    /// Returns grid dimensions in tiles.
    pub fn get_size(&self) -> TileVec2 {
        self.size
    }

    /// Returns world-space size of a single tile.
    pub fn get_tile_size(&self) -> SimScalar {
        self.tile_size
    }

    /// Returns total number of tiles in the grid.
    pub fn get_tile_count(&self) -> usize {
        self.tiles.len()
    }

    /// Sets all tiles to default
    pub fn clear(&mut self) {
        for t in self.tiles.iter_mut() {
            *t = T::default();
        }
    }
}

impl<T: Default + Clone> Index<usize> for Grid<T> {
    type Output = T;

    fn index(&self, index: usize) -> &Self::Output {
        &self.tiles[index]
    }
}

impl<T: Default + Clone> IndexMut<usize> for Grid<T> {
    fn index_mut(&mut self, index: usize) -> &mut Self::Output {
        &mut self.tiles[index]
    }
}

impl<'a, T: Default + Clone> IntoIterator for &'a Grid<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.tiles.iter()
    }
}

impl<'a, T: Default + Clone> IntoIterator for &'a mut Grid<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.tiles.iter_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grid_floor_and_boundary() {
        let grid = Grid::<u8>::new(ivec2(4, 3), s!(8));
        assert_eq!(grid.position_to_tile(vec2(s!(-0.1), s!(8))), ivec2(-1, 1));
        assert_eq!(grid.position_to_index(SimVec2::from_ints(31, 23)), Some(11));
        assert_eq!(grid.position_to_index(SimVec2::from_ints(32, 23)), None);
        assert_eq!(grid.index_to_position(11), SimVec2::from_ints(24, 16));
        assert_eq!(
            grid_dimensions(vec2(s!(8) + SimScalar::DELTA, s!(8)), s!(8)),
            ivec2(2, 1)
        );
    }
}
