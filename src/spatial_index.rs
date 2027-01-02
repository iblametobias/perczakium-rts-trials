use crate::{s, sim_math::*};

pub trait SpatiallyIndexable: Copy {
    fn position(&self) -> SimVec2;
    const DUMMY: Self;
}

pub struct SpatialIndex<T: SpatiallyIndexable> {
    dimensions: TileVec2,
    cell_size: SimScalar,

    start: Vec<usize>,
    cursor: Vec<usize>,
    cell_of: Vec<usize>,
    staging: Vec<T>,

    values: Vec<T>,
    home: Vec<SimVec2>,
}

impl<T: SpatiallyIndexable> SpatialIndex<T> {
    pub fn new(size: SimVec2, cell_size: SimScalar) -> Self {
        let dimensions = grid_dimensions(size, cell_size);
        assert!(dimensions.x > 0 && dimensions.y > 0 && cell_size > s!(0));
        let cells = dimensions
            .x
            .checked_mul(dimensions.y)
            .expect("spatial grid overflow") as usize;

        Self {
            dimensions,
            cell_size,
            start: vec![0; cells + 1],
            cursor: vec![0; cells],
            cell_of: vec![],
            staging: vec![],
            values: vec![],
            home: vec![],
        }
    }

    #[inline]
    #[must_use]
    pub fn position_to_cell(&self, position: SimVec2) -> TileVec2 {
        assert!((self.cell_size.to_bits() as u64).is_power_of_two());
        let shift = self.cell_size.to_bits().trailing_zeros();
        ivec2(
            (position.x.to_bits() >> shift) as i32,
            (position.y.to_bits() >> shift) as i32,
        )
        .clamp(TileVec2::ZERO, self.dimensions - TileVec2::ONE)
    }

    #[inline]
    #[must_use]
    pub fn position_to_index(&self, position: SimVec2) -> usize {
        let cell = self.position_to_cell(position);
        (cell.y * self.dimensions.x + cell.x) as usize
    }

    pub fn rebuild(&mut self, items: impl IntoIterator<Item = T>) {
        self.staging.clear();
        self.cell_of.clear();
        self.start.fill(0);

        for item in items {
            let cell = self.position_to_index(item.position());
            self.cell_of.push(cell);
            self.start[cell + 1] += 1;
            self.staging.push(item);
        }

        if self.staging.is_empty() {
            self.values.clear();
            self.home.clear();
            return;
        }

        let cells = self.cursor.len();
        for i in 0..cells {
            self.start[i + 1] += self.start[i];
        }
        self.cursor.copy_from_slice(&self.start[..cells]);

        debug_assert_eq!(self.start[cells], self.staging.len());

        self.values.clear();
        self.values.resize(self.staging.len(), T::DUMMY);
        self.home.clear();
        self.home.resize(self.staging.len(), SimVec2::ZERO);

        for (item, &c) in self.staging.iter().zip(&self.cell_of) {
            let slot = &mut self.cursor[c];
            self.values[*slot] = *item;
            self.home[*slot] = item.position();
            *slot += 1;
        }
    }

    #[inline]
    pub fn for_each_near(&self, p: SimVec2, r: SimScalar, mut f: impl FnMut(&T)) {
        let (x0, y0) = self.position_to_cell(p - SimVec2::splat(r)).into();
        let (x1, y1) = self.position_to_cell(p + SimVec2::splat(r)).into();
        let r2 = r.strict_mul(r);
        for y in y0..=y1 {
            let a = self.start[(y * self.dimensions.x + x0) as usize];
            let b = self.start[(y * self.dimensions.x + x1 + 1) as usize];
            for o in &self.values[a..b] {
                if o.position().distance_squared(p) <= r2 {
                    f(o);
                }
            }
        }
    }

    pub fn values(&self) -> &[T] {
        &self.values
    }

    pub fn values_mut(&mut self) -> &mut [T] {
        &mut self.values
    }

    pub fn values_with_home_mut(&mut self) -> impl Iterator<Item = (&mut T, SimVec2)> + '_ {
        self.values.iter_mut().zip(self.home.iter().copied())
    }

    pub fn for_each_pair(&self, mut f: impl FnMut(usize, usize)) {
        let cols = self.dimensions.x as usize;
        let rows = self.dimensions.y as usize;

        for cy in 0..rows {
            for cx in 0..cols {
                let a = cy * cols + cx;
                let (a0, a1) = (self.start[a], self.start[a + 1]);
                if a0 == a1 {
                    continue;
                }

                for i in a0..a1 {
                    for j in i + 1..a1 {
                        f(i, j);
                    }
                }

                for (dx, dy) in [(1isize, 0isize), (-1, 1), (0, 1), (1, 1)] {
                    let (nx, ny) = (cx as isize + dx, cy as isize + dy);
                    if nx < 0 || nx >= cols as isize || ny >= rows as isize {
                        continue;
                    }

                    let b = ny as usize * cols + nx as usize;
                    for i in a0..a1 {
                        for j in self.start[b]..self.start[b + 1] {
                            f(i, j);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Copy, Clone)]
    struct Item(SimVec2, u32);
    impl SpatiallyIndexable for Item {
        fn position(&self) -> SimVec2 {
            self.0
        }
        const DUMMY: Self = Self(SimVec2::ZERO, 0);
    }
    #[test]
    fn stable_neighbors_and_pairs() {
        let mut index = SpatialIndex::new(SimVec2::from_ints(32, 32), s!(8));
        index.rebuild([
            Item(SimVec2::from_ints(7, 8), 1),
            Item(SimVec2::from_ints(8, 8), 2),
            Item(SimVec2::from_ints(24, 24), 3),
        ]);
        let mut near = Vec::new();
        index.for_each_near(SimVec2::from_ints(8, 8), s!(2), |item| near.push(item.1));
        assert_eq!(near, vec![1, 2]);
        let mut pairs = Vec::new();
        index.for_each_pair(|a, b| pairs.push((index.values()[a].1, index.values()[b].1)));
        assert_eq!(pairs, vec![(1, 2)]);
        assert_eq!(
            index.position_to_cell(SimVec2::from_ints(-4, -10)),
            TileVec2::ZERO
        );
    }
}

// Compatibility with the original spelling.
pub use SpatialIndex as SpacialIndex;
pub use SpatiallyIndexable as SpacialyIndexable;
