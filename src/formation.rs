use crate::{s, sim_math::*};
/// Temporarely useless

impl Formation {
    const fn dimensions_as_uvec2(&self) -> TileVec2 {
        ivec2(self.dimensions.0 as i32, self.dimensions.1 as i32)
    }

    /// Position relative to formation center
    fn get_desired_position(&self, member: usize) -> SimVec2 {
        let pos = {
            let x = member / self.dimensions.1;
            let y = member % self.dimensions.1;
            vec2(SimScalar::strict_from_num(x), SimScalar::strict_from_num(y))
        } * self.desired_spacing
            + SimVec2::splat(self.desired_spacing / s!(2));

        {
            let p = pos - self.dimensions_rwspace() / s!(2);
            self.forward * p.x + self.forward.perp() * p.y
        }
    }

    fn dimensions_rwspace(&self) -> SimVec2 {
        self.dimensions_as_uvec2().as_vec2() * self.desired_spacing
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FormationMember {
    formation: hecs::Entity,
    position: usize,
}

#[derive(Default, Debug, Clone)]
pub struct Formation {
    goal: SimVec2,
    forward: SimVec2,

    desired_velocity: SimScalar,
    desired_acceleration: SimScalar,
    desired_spacing: SimScalar,

    dimensions: (usize, usize),
    members: Vec<hecs::Entity>,

    require_recompute: bool,
}
