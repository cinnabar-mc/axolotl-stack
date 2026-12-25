//! The panda's goals: `minecraft:behavior.random_sitting`, `lay_down`,
//! `snacking`, `scared`, `sneeze` and `roll`.
//!
//! - A panda sits down (`SITTING`) or lies on its back (`LAYING_DOWN`) with
//!   its goal's chance a tick, and gets up again with another one. Water, a
//!   target or a hurt gets it up at once.
//! - It snacks on what it holds, or walks to an item it likes within
//!   [`SNACK_SEARCH`] blocks and, with mobGriefing on, takes one. It sits and eats (`EATING`, the
//!   `eat` sound) until `snacking_stop_chance` ends the snack, which uses the
//!   item up. The wait between two snacks does not hold back food a player
//!   gave it (`mob::interaction::give`).
//! - `scared`: while a thunderstorm is over it, it sits and trembles
//!   (`SCARED`).
//! - A sneeze is `prepare_time` of `SNEEZING`, then its sound: the mobs its
//!   entries match jump, and with `drop_item_chance` its loot drops.
//! - A roll (`ROLLING`) is [`ROLL_TICKS`] long, as the client's animation is,
//!   and carries the panda forward and up in four hops.
//!
//! The client plays each pose from the flag. No BDS capture has a panda beyond
//! its summon: the chances are the definition's, the hops Java Edition's.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use rand::Rng;

use super::carry::griefing;
use super::control::forward;
use super::goals::{Goal, GoalContext};
use super::land::LandWork;
use super::turns::next_turn;
use crate::entity::components::{ItemEntityStack, OnGround, PickupDelay, Position, Velocity};
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::panda::{
    LayDownGoal, RandomSittingGoal, RollGoal, ScaredGoal, SnackingGoal, SneezeGoal,
};
use crate::entity::mob::constants::{
    CHEW_SOUND_TICKS, PICKUP_HEAD_TURN, ROLL_HOP, ROLL_HOP_TICKS, ROLL_SPEED, ROLL_TICKS,
    SNACK_REACH, SNACK_SEARCH, SNACK_SEARCH_TICKS, SNACK_TAKE_TICKS, SNEEZE_MOST_STARTLED,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::gear::mainhand;
use crate::world::weather::sky::storm_over;

/// What a snacking panda is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Snack {
    #[default]
    Done,
    /// Walking to an item.
    Fetching(Entity),
    /// Taking it, until the tick.
    Taking(u64),
    Eating,
}

/// Runtime state of the panda's goals.
#[derive(Debug, Default)]
pub struct PandaState {
    sit_ready: u64,
    /// When it sat or lay down.
    down_since: u64,
    /// The next tick it looks for a snack; drawn when first asked.
    snack_ready: Option<u64>,
    snack: Snack,
    sneeze_ready: u64,
    sneeze_at: u64,
    /// Ticks into a roll, and the motion along the ground it keeps.
    roll: u32,
    roll_motion: DVec3,
}

/// The panda goals of `entity`'s composition.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let goals = [
        entity
            .get::<LayDownGoal>()
            .map(|g| (Goal::LayDown, g.priority, g.controls)),
        entity
            .get::<RandomSittingGoal>()
            .map(|g| (Goal::RandomSitting, g.priority, g.controls)),
        entity
            .get::<SnackingGoal>()
            .map(|g| (Goal::Snacking, g.priority, g.controls)),
        entity
            .get::<ScaredGoal>()
            .map(|g| (Goal::Scared, g.priority, g.controls)),
        entity
            .get::<SneezeGoal>()
            .map(|g| (Goal::Sneeze, g.priority, g.controls)),
        entity
            .get::<RollGoal>()
            .map(|g| (Goal::Roll, g.priority, g.controls)),
    ];
    out.extend(
        goals
            .into_iter()
            .flatten()
            .map(|(goal, priority, controls)| GoalSpec {
                id: goal.id(),
                kind: GoalKind::Normal,
                priority,
                controls,
            }),
    );
}

impl GoalContext<'_> {
    /// The mob stands on dry ground and is after nobody.
    fn at_ease(&self) -> bool {
        self.body.on_ground && self.body.liquid.is_none() && self.states.targets.target.is_none()
    }

    /// Nothing gets the mob up again.
    fn stays_down(&self) -> bool {
        self.body.liquid.is_none()
            && self.states.targets.target.is_none()
            && !self.hurt_since(self.states.panda.down_since)
    }

    fn get_down(&mut self, flag: u32) {
        self.nav.stop(self.movement);
        self.states.panda.down_since = self.tick;
        self.effects.flags.push((flag, true));
    }

    // ----- behavior.random_sitting -----

    fn sitting_can_start(&mut self) -> bool {
        self.config::<RandomSittingGoal>().is_some_and(|goal| {
            self.tick >= self.states.panda.sit_ready
                && self.at_ease()
                && self.rng.r#gen::<f32>() < goal.start_chance
        })
    }

    fn sitting_can_continue(&mut self) -> bool {
        self.config::<RandomSittingGoal>().is_some_and(|goal| {
            self.stays_down()
                && (self.tick < self.states.panda.down_since + goal.min_sit_ticks
                    || self.rng.r#gen::<f32>() >= goal.stop_chance)
        })
    }

    fn sitting_stop(&mut self) {
        self.effects.flags.push((actor_flags::SITTING, false));
        let cooldown = self
            .config::<RandomSittingGoal>()
            .map_or(0, |goal| goal.cooldown_ticks);
        self.states.panda.sit_ready = self.tick + cooldown;
    }

    // ----- behavior.lay_down -----

    fn lying_can_start(&mut self) -> bool {
        self.config::<LayDownGoal>()
            .is_some_and(|goal| self.at_ease() && self.rng.gen_range(0..goal.interval) == 0)
    }

    fn lying_can_continue(&mut self) -> bool {
        self.config::<LayDownGoal>()
            .is_some_and(|goal| self.stays_down() && self.rng.gen_range(0..goal.stop_interval) != 0)
    }

    // ----- behavior.snacking -----

    /// Whether the mob holds something it snacks on.
    fn holds_snack(&self, goal: &SnackingGoal) -> bool {
        mainhand(self.world, self.entity)
            .is_some_and(|stack| goal.eats(stack.item_id(), stack.damage))
    }

    /// Where the item is, if it is a snack anyone may pick up.
    fn snack_at(&self, goal: &SnackingGoal, item: Entity) -> Option<DVec3> {
        let item = self.world.get_entity(item).ok()?;
        let stack = &item.get::<ItemEntityStack>()?.0;
        let ready = item.get::<PickupDelay>().is_some_and(|delay| delay.0 == 0);
        (ready && !stack.is_empty() && goal.eats(stack.item_id(), stack.damage))
            .then(|| item.get::<Position>().map(|position| position.0))
            .flatten()
    }

    fn snacking_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<SnackingGoal>() else {
            return false;
        };
        if !self.at_ease() {
            return false;
        }
        if self.holds_snack(goal) {
            self.states.panda.snack = Snack::Eating;
            return true;
        }
        let Some(ready) = self.states.panda.snack_ready else {
            self.states.panda.snack_ready = Some(self.tick + goal.cooldown.draw(self.rng));
            return false;
        };
        // An occupied hand has no room for a snack.
        if self.tick < ready
            || next_turn(self.world, self.entity, self.tick, SNACK_SEARCH_TICKS) != self.tick
            || mainhand(self.world, self.entity).is_some()
            || !griefing(self.world)
        {
            return false;
        }
        let feet = self.body.feet;
        let nearest = self
            .nearby
            .items_in(
                feet - DVec3::splat(SNACK_SEARCH),
                feet + DVec3::splat(SNACK_SEARCH),
            )
            .filter_map(|item| Some((self.snack_at(goal, item.entity)?, item.entity)))
            .min_by(|(a, _), (b, _)| {
                a.distance_squared(feet)
                    .total_cmp(&b.distance_squared(feet))
            });
        let Some((place, item)) = nearest else {
            return false;
        };
        if place.distance(feet) > SNACK_REACH && !self.path_toward(place) {
            // One it cannot get to is forgotten for as long as one it ate.
            self.states.panda.snack_ready = Some(self.tick + goal.cooldown.draw(self.rng));
            return false;
        }
        self.states.panda.snack = Snack::Fetching(item);
        true
    }

    fn snacking_start(&mut self) {
        let near = match self.states.panda.snack {
            Snack::Fetching(item) => self
                .config::<SnackingGoal>()
                .and_then(|goal| self.snack_at(goal, item))
                .is_none_or(|place| place.distance(self.body.feet) <= SNACK_REACH),
            _ => {
                self.sit_and_eat();
                return;
            }
        };
        self.states.panda.down_since = self.tick;
        if near {
            self.nav.stop(self.movement);
        } else {
            self.follow_staged(1.0);
        }
    }

    fn sit_and_eat(&mut self) {
        self.states.panda.snack = Snack::Eating;
        self.get_down(actor_flags::SITTING);
        self.effects.flags.push((actor_flags::EATING, true));
    }

    fn snacking_can_continue(&mut self) -> bool {
        let Some(goal) = self.config::<SnackingGoal>() else {
            return false;
        };
        self.stays_down()
            && match self.states.panda.snack {
                Snack::Done => false,
                Snack::Fetching(item) => self.snack_at(goal, item).is_some(),
                Snack::Taking(until) => self.tick <= until,
                Snack::Eating => self.holds_snack(goal),
            }
    }

    fn snacking_tick(&mut self) {
        let Some(goal) = self.config::<SnackingGoal>() else {
            return;
        };
        match self.states.panda.snack {
            Snack::Done => {}
            Snack::Fetching(item) => {
                let Some(place) = self.snack_at(goal, item) else {
                    return;
                };
                self.look.look_at(place, PICKUP_HEAD_TURN);
                if place.distance(self.body.feet) <= SNACK_REACH {
                    self.nav.stop(self.movement);
                    self.effects.land.push(LandWork::TakeSnack(item));
                    self.states.panda.snack = Snack::Taking(self.tick + SNACK_TAKE_TICKS);
                } else if self.nav.is_done() {
                    self.states.panda.snack = Snack::Done;
                }
            }
            Snack::Taking(_) => {
                if self.holds_snack(goal) {
                    self.sit_and_eat();
                }
            }
            Snack::Eating => {
                if self.rng.r#gen::<f32>() < goal.stop_chance {
                    self.effects.land.push(LandWork::EatHeld);
                    self.states.panda.snack = Snack::Done;
                } else if (self.tick - self.states.panda.down_since)
                    .is_multiple_of(CHEW_SOUND_TICKS)
                {
                    self.effects.land.push(LandWork::Chew);
                }
            }
        }
    }

    fn snacking_stop(&mut self) {
        self.nav.stop(self.movement);
        self.states.panda.snack = Snack::Done;
        self.effects.flags.push((actor_flags::EATING, false));
        self.effects.flags.push((actor_flags::SITTING, false));
        if let Some(goal) = self.config::<SnackingGoal>() {
            self.states.panda.snack_ready = Some(self.tick + goal.cooldown.draw(self.rng));
        }
    }

    // ----- behavior.scared -----

    fn scared_can_start(&self) -> bool {
        self.config::<ScaredGoal>().is_some()
            && self.body.liquid.is_none()
            && storm_over(self.world, self.body.feet.floor().as_ivec3())
    }

    // ----- behavior.sneeze -----

    fn sneeze_can_start(&mut self) -> bool {
        self.config::<SneezeGoal>().is_some_and(|goal| {
            self.tick >= self.states.panda.sneeze_ready
                && self.at_ease()
                && self.rng.r#gen::<f32>() < goal.probability
        })
    }

    fn sneeze_start(&mut self) {
        let Some(goal) = self.config::<SneezeGoal>() else {
            return;
        };
        self.nav.stop(self.movement);
        self.states.panda.sneeze_at = self.tick + goal.prepare_ticks;
        self.effects.flags.push((actor_flags::SNEEZING, true));
        self.effects.sounds.extend(goal.prepare_sound.clone());
    }

    fn sneeze_tick(&mut self) {
        let Some(goal) = self.config::<SneezeGoal>() else {
            return;
        };
        if self.tick != self.states.panda.sneeze_at {
            return;
        }
        self.effects.sounds.extend(goal.sound.clone());
        let startled = self.startled(goal);
        self.effects.land.push(LandWork::Startle(startled));
        if let Some(table) = &goal.loot
            && self.rng.r#gen::<f32>() < goal.drop_chance
        {
            self.effects.land.push(LandWork::Drop {
                table: table.clone(),
                at: self.body.feet,
            });
        }
    }

    /// The mobs the sneeze makes jump: at most [`SNEEZE_MOST_STARTLED`].
    fn startled(&self, goal: &SneezeGoal) -> Vec<Entity> {
        let area = self.aabb().inflate(DVec3::splat(goal.within_radius));
        self.nearby
            .mobs_in(area)
            .filter(|mob| mob.entity != self.entity && !mob.dead)
            .filter(|mob| {
                let distance = mob.feet.distance(self.body.feet);
                let on_ground = self
                    .world
                    .get::<OnGround>(mob.entity)
                    .is_some_and(|ground| ground.0);
                on_ground
                    && distance <= goal.within_radius
                    && goal.startles.iter().any(|entry| {
                        distance <= f64::from(entry.max_dist)
                            && entry.filter.evaluate(&MobFacts {
                                world: self.world,
                                entity: self.entity,
                                other: Some(mob.entity),
                            })
                    })
            })
            .map(|mob| mob.entity)
            .take(SNEEZE_MOST_STARTLED)
            .collect()
    }

    fn sneeze_stop(&mut self) {
        self.effects.flags.push((actor_flags::SNEEZING, false));
        let cooldown = self
            .config::<SneezeGoal>()
            .map_or(0, |goal| goal.cooldown_ticks);
        self.states.panda.sneeze_ready = self.tick + cooldown;
    }

    // ----- behavior.roll -----

    fn roll_can_start(&mut self) -> bool {
        self.config::<RollGoal>()
            .is_some_and(|goal| self.at_ease() && self.rng.r#gen::<f32>() < goal.probability)
    }

    fn roll_start(&mut self) {
        self.nav.stop(self.movement);
        let speed = if self.baby {
            ROLL_SPEED / 2.0
        } else {
            ROLL_SPEED
        };
        self.states.panda.roll = 0;
        self.states.panda.roll_motion = forward(self.yaw) * speed;
        self.effects.flags.push((actor_flags::ROLLING, true));
    }

    fn roll_tick(&mut self) {
        self.states.panda.roll += 1;
        let motion = self.states.panda.roll_motion;
        let up = self
            .config::<Velocity>()
            .map_or(0.0, |velocity| velocity.0.y);
        let hops = ROLL_HOP_TICKS.contains(&self.states.panda.roll) && self.body.on_ground;
        self.effects.leap = Some(motion.with_y(if hops { ROLL_HOP } else { up }));
    }

    // ----- what the selector calls (`super::land`) -----

    pub(super) fn panda_can_start(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::RandomSitting => self.sitting_can_start(),
            Goal::LayDown => self.lying_can_start(),
            Goal::Snacking => self.snacking_can_start(),
            Goal::Scared => self.scared_can_start(),
            Goal::Sneeze => self.sneeze_can_start(),
            Goal::Roll => self.roll_can_start(),
            _ => false,
        }
    }

    pub(super) fn panda_can_continue(&mut self, goal: Goal) -> bool {
        match goal {
            Goal::RandomSitting => self.sitting_can_continue(),
            Goal::LayDown => self.lying_can_continue(),
            Goal::Snacking => self.snacking_can_continue(),
            Goal::Scared => self.scared_can_start(),
            Goal::Sneeze => self.tick <= self.states.panda.sneeze_at,
            Goal::Roll => self.states.panda.roll < ROLL_TICKS && self.body.liquid.is_none(),
            _ => false,
        }
    }

    pub(super) fn panda_start(&mut self, goal: Goal) {
        match goal {
            Goal::RandomSitting => self.get_down(actor_flags::SITTING),
            Goal::LayDown => self.get_down(actor_flags::LAYING_DOWN),
            Goal::Snacking => self.snacking_start(),
            Goal::Scared => {
                self.get_down(actor_flags::SITTING);
                self.effects.flags.push((actor_flags::SCARED, true));
            }
            Goal::Sneeze => self.sneeze_start(),
            Goal::Roll => self.roll_start(),
            _ => {}
        }
    }

    pub(super) fn panda_stop(&mut self, goal: Goal) {
        match goal {
            Goal::RandomSitting => self.sitting_stop(),
            Goal::LayDown => self.effects.flags.push((actor_flags::LAYING_DOWN, false)),
            Goal::Snacking => self.snacking_stop(),
            Goal::Scared => {
                self.effects.flags.push((actor_flags::SCARED, false));
                self.effects.flags.push((actor_flags::SITTING, false));
            }
            Goal::Sneeze => self.sneeze_stop(),
            Goal::Roll => self.effects.flags.push((actor_flags::ROLLING, false)),
            _ => {}
        }
    }

    pub(super) fn panda_tick(&mut self, goal: Goal) {
        match goal {
            Goal::Snacking => self.snacking_tick(),
            Goal::Sneeze => self.sneeze_tick(),
            Goal::Roll => self.roll_tick(),
            _ => {}
        }
    }
}
