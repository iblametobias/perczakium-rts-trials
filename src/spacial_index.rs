use macroquad::math::{IVec2, Vec2};

pub trait SpacialyIndexable: Copy {
    fn position(&self) -> Vec2;
    const DUMMY: Self;
}

pub struct SpacialIndex<T: SpacialyIndexable> {
    dimensions: IVec2,
    cell_size:  f32,

    start:      Vec<usize>,
    cursor:     Vec<usize>,
    cell_of:    Vec<usize>,
    staging:    Vec<T>,

    values:     Vec<T>,
    home:       Vec<Vec2>,
}

impl<T: SpacialyIndexable> SpacialIndex<T> {
    pub fn new(size: Vec2, cell_size: f32) -> Self {
        let dimensions = (size / cell_size).ceil().as_ivec2();
        let cells = (dimensions.x * dimensions.y) as usize;

        Self {
            dimensions,
            cell_size,
            start:   vec![0; cells + 1],
            cursor:  vec![0; cells],
            cell_of: vec![],
            staging: vec![],
            values:  vec![],
            home:    vec![],
        }
    }

    #[inline]
    #[must_use]
    pub fn position_to_cell(&self, position: Vec2) -> IVec2 {
        (position / self.cell_size)
            .as_ivec2()
            .clamp(IVec2::ZERO, self.dimensions - IVec2::ONE)
    }

    pub fn position_to_index(&self, position: Vec2) -> usize {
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
        self.home.resize(self.staging.len(), Vec2::ZERO);

        for (item, &c) in self.staging.iter().zip(&self.cell_of) {
            let slot = &mut self.cursor[c];
            self.values[*slot] = *item;
            self.home[*slot] = item.position();
            *slot += 1;
        }
    }

    #[inline]
    pub fn for_each_near(&self, p: Vec2, r: f32, mut f: impl FnMut(&T)) {
        let (x0, y0) = self.position_to_cell(p - Vec2::splat(r)).into();
        let (x1, y1) = self.position_to_cell(p + Vec2::splat(r)).into();
        let r2 = r * r;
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

    pub fn values_with_home_mut(&mut self) -> impl Iterator<Item = (&mut T, Vec2)> + '_ {
        self.values.iter_mut().zip(self.home.iter().copied())
    }

    pub fn for_each_pair_mut(&mut self, mut f: impl FnMut(&mut T, &mut T)) {
        let cols = self.dimensions.x as usize;
        let rows = self.dimensions.y as usize;

        for cy in 0..rows {
            for cx in 0..cols {
                let a = cy * cols + cx;
                let (a0, a1) = (self.start[a], self.start[a + 1]);
                if a0 == a1 { continue; }


                for i in a0..a1 {
                    let (l, r) = self.values.split_at_mut(i + 1);
                    let x = &mut l[i];
                    for y in &mut r[..a1 - i - 1] {
                        f(x, y);
                    }
                }



                for (dx, dy) in [(1isize, 0isize), (-1, 1), (0, 1), (1, 1)] {
                    let (nx, ny) = (cx as isize + dx, cy as isize + dy);
                    if nx < 0 || nx >= cols as isize || ny >= rows as isize { continue; }

                    let b = ny as usize * cols + nx as usize;
                    let (b0, b1) = (self.start[b], self.start[b + 1]);
                    if b0 == b1 { continue; }

                    let (l, r) = self.values.split_at_mut(b0);
                    for x in &mut l[a0..a1] {
                        for y in &mut r[..b1 - b0] {
                            f(x, y);
                        }
                    }
                }
            }
        }
    }
}
