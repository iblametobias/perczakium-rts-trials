//! Team entities own resources and match participation.
use super::{Building, BuildingKind, Construction, Game, Worker};
use hecs::Entity;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy)]
pub struct TeamMember(pub hecs::Entity);

#[derive(Debug, Clone, Copy)]
pub struct Team;

#[derive(Debug, Clone, Copy, Default)]
pub struct Resources(pub u32, pub u32);
#[derive(Debug, Clone, Copy)]
pub struct Participant;
#[derive(Debug, Clone, Copy)]
pub struct Eliminated;

impl Game {
    pub fn is_active(&self, team: hecs::Entity) -> bool {
        self.entities.satisfies::<(&Team, &Participant)>(team) && !self.is_eliminated(team)
    }

    pub(super) fn is_eliminated(&self, team: hecs::Entity) -> bool {
        self.entities.satisfies::<&Eliminated>(team)
    }

    pub(super) fn eliminate_team(&mut self, team: Entity) {
        self.entities.insert_one(team, Eliminated).unwrap();
        for (member, tasks, rotation) in
            self.entities
                .query_mut::<(&TeamMember, &mut super::Tasks, &mut super::Rotation)>()
        {
            if member.0 == team {
                *tasks = Default::default();
                rotation.aim = None;
            }
        }
    }

    /// Before constructing an HQ, a player depends on the starting worker.
    /// A completed HQ can train replacements; an unfinished one cannot.
    pub(super) fn eliminate_stranded_teams(&mut self) {
        let mut active: Vec<_> = self
            .entities
            .query::<(Entity, &Participant, Option<&Eliminated>)>()
            .iter()
            .filter_map(|(id, _, eliminated)| eliminated.is_none().then_some(id))
            .collect();
        if active.is_empty() {
            return;
        }
        active.sort_unstable();
        let mut supported: BTreeSet<_> = self
            .entities
            .query::<(&TeamMember, &Worker)>()
            .iter()
            .map(|(t, _)| t.0)
            .collect();
        supported.extend(
            self.entities
                .query::<(&TeamMember, &Building, &Construction)>()
                .iter()
                .filter_map(|(t, b, c)| {
                    (matches!(b.kind, BuildingKind::Headquarters) && c.0 == 0).then_some(t.0)
                }),
        );
        for team in active {
            if !supported.contains(&team) {
                self.eliminate_team(team);
            }
        }
    }

    fn match_status(&self) -> (bool, Option<hecs::Entity>) {
        let (mut total, mut active, mut winner) = (0, 0, None);
        for (id, _, eliminated) in self
            .entities
            .query::<(hecs::Entity, &Participant, Option<&Eliminated>)>()
            .iter()
        {
            total += 1;
            if eliminated.is_none() {
                active += 1;
                winner = Some(id);
            }
        }
        let finished = total > 1 && active <= 1;
        (finished, if finished { winner } else { None })
    }

    pub fn match_finished(&self) -> bool {
        self.match_status().0
    }
    pub fn winner(&self) -> Option<hecs::Entity> {
        self.match_status().1
    }

    pub fn spawn_team(&mut self) -> hecs::Entity {
        self.entities
            .spawn((Team, Resources(0, 0), super::Upgrades::default()))
    }

    /// Scenario initialization only.
    pub fn set_starting_resources(&mut self, team: Entity, amount: u32) {
        assert_eq!(self.current_tick(), 0);
        self.entities
            .get::<&mut Resources>(team)
            .expect("team resources")
            .0 = amount;
    }

    pub fn ore(&self, team: Entity) -> u32 {
        self.entities.get::<&Resources>(team).map_or(0, |r| r.1)
    }

    pub fn set_starting_ore(&mut self, team: Entity, amount: u32) {
        assert_eq!(self.current_tick(), 0);
        self.entities.get::<&mut Resources>(team).unwrap().1 = amount;
    }

    pub fn resources(&self, team: Entity) -> u32 {
        self.entities.get::<&Resources>(team).map_or(0, |r| r.0)
    }
}
