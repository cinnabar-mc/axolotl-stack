//! The panda's goals: `minecraft:behavior.random_sitting`, `lay_down`,
//! `snacking`, `scared`, `sneeze` and `roll`.
//!
//! - A panda sits down or lies on its back with its goal's chance a tick, and
//!   gets up again with another one. Sitting takes it seven ticks down
//!   (`TRANSITION_SITTING`, then `SITTING`) and six up; it lies at once
//!   (`LAYING_DOWN`). [`PandaPose`] keeps how far it is, which clients are told.
//! - It snacks on what it holds, or walks to an item it likes within
//!   [`SNACK_SEARCH`] blocks and, with mobGriefing on, takes one. It sits, after
//!   a while begins to eat (`EATING`, [`EATS_ONE_IN`]), chews every
//!   [`CHEW_SOUND_TICKS`] ticks and is done some ticks after
//!   [`EATS_AT_LEAST`] ([`DONE_ONE_IN`]). Then it gets up, and takes the next
//!   one at once if one is near. The wait between two snacks does not hold back
//!   food a player gave it (`mob::interaction::give`).
//! - `scared`: while a thunderstorm is over it, it sits and trembles
//!   (`SCARED`).
//! - A sneeze is `prepare_time` of `SNEEZING`, then its sound: the mobs its
//!   entries match jump, and with `drop_item_chance` its loot drops.
//! - A roll (`ROLLING`) is [`ROLL_TICKS`] long, as the client's animation is,
//!   and carries the panda forward and up in four hops.
//!
//! The client plays each pose from the flags and amounts. The poses, the snack
//! and how long each lasts are those of BDS 1.26.71
//! (`docs/research/animals-bds-1.26.71.md`), the hops Java Edition's.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use rand::Rng;

use super::carry::griefing;
use super::control::forward;
use super::goals::{Goal, GoalContext};
use super::land::LandWork;
use super::set_flag;
use super::turns::next_turn;
use crate::entity::components::{ItemEntityStack, OnGround, PickupDelay, Position, Velocity};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::panda::{
    LayDownGoal, RandomSittingGoal, RollGoal, ScaredGoal, SnackingGoal, SneezeGoal,
};
use crate::entity::mob::constants::{
    CHEW_SOUND_TICKS, DONE_ONE_IN, EATS_AT_LEAST, EATS_ONE_IN, PICKUP_HEAD_TURN, ROLL_HOP,
    ROLL_HOP_TICKS, ROLL_SPEED, ROLL_TICKS, SITS_LATER, SNACK_REACH, SNACK_SEARCH,
    SNACK_SEARCH_TICKS, SNACK_TAKE_TICKS, SNEEZE_MOST_STARTLED,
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
    /// Sitting with it in the hand.
    Holding,
    /// Eating it since the tick.
    Eating(u64),
}

/// How far a panda sits and lies, 0 to 1 and a little over: the actor data
/// `SITTING_AMOUNT` and `LAYING_AMOUNT`, each with the one of the tick before.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq)]
#[component(storage = "SparseSet")]
pub struct PandaPose {
    sits: bool,
    lies: bool,
    sitting: [f32; 2],
    lying: [f32; 2],
}

/// How much further down or up a posing panda is each tick.
const POSE_DOWN: f32 = 0.15;
const POSE_UP: f32 = 0.19;

impl PandaPose {
    /// The next tick of it.
    fn step(&mut self) {
        let step = |amount: &mut [f32; 2], down: bool| {
            amount[1] = amount[0];
            if down && amount[0] < 1.0 {
                amount[0] += POSE_DOWN;
            } else if !down && amount[0] > 0.0 {
                amount[0] -= POSE_UP;
            }
        };
        step(&mut self.sitting, self.sits);
        step(&mut self.lying, self.lies);
        // Only the sitting one runs over at its ends.
        self.lying[0] = self.lying[0].clamp(0.0, 1.0);
    }

    /// It is on its way down or up.
    fn moves(&self) -> bool {
        if self.sits {
            self.sitting[0] < 1.0
        } else {
            self.sitting[0] > 0.0
        }
    }

    /// The flags it shows. One that gets up sits until it stands.
    fn flags(&self) -> [(u32, bool); 3] {
        let moves = self.moves();
        [
            (actor_flags::SITTING, self.sits != moves),
            (actor_flags::TRANSITION_SITTING, moves),
            (actor_flags::LAYING_DOWN, self.lies),
        ]
    }

    /// It neither sits nor lies nor is on its way.
    fn stands(&self) -> bool {
        !self.sits
            && !self.lies
            && self.sitting.iter().chain(&self.lying).all(|at| *at <= 0.0)
            && self.sitting[0] == self.sitting[1]
    }
}

/// System (exclusive, before the mobs think): the pandas sit, lie and get up a
/// tick further.
pub fn pose_pandas(
    world: &mut World,
    pandas: &mut QueryState<(Entity, &mut PandaPose)>,
    mut posed: Local<Vec<(Entity, PandaPose)>>,
) {
    posed.extend(pandas.iter_mut(world).filter_map(|(panda, mut pose)| {
        if pose.stands() {
            return None;
        }
        pose.step();
        Some((panda, *pose))
    }));
    for (panda, pose) in posed.drain(..) {
        let mut entity = world.entity_mut(panda);
        for (flag, on) in pose.flags() {
            set_flag(&mut entity, flag, on);
        }
        if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
            for (key, amount) in [
                (ids::SITTING_AMOUNT, pose.sitting[0]),
                (ids::SITTING_AMOUNT_PREVIOUS, pose.sitting[1]),
                (ids::LAYING_AMOUNT, pose.lying[0]),
                (ids::LAYING_AMOUNT_PREVIOUS, pose.lying[1]),
            ] {
                metadata.set_float(key, amount);
            }
        }
    }
}

/// `mob` begins to sit, to lie, or to get up.
pub(super) fn pose(world: &mut World, mob: Entity, sits: bool, lies: bool) {
    let mut entity = world.entity_mut(mob);
    let mut pose = entity.get::<PandaPose>().copied().unwrap_or_default();
    (pose.sits, pose.lies) = (sits, lies);
    for (flag, on) in pose.flags() {
        set_flag(&mut entity, flag, on);
    }
    entity.insert(pose);
}

/// How many bites into its snack `mob` is: a chew every so many ticks.
pub(super) fn count_bites(world: &mut World, mob: Entity, ticks: i32) {
    if let Some(mut metadata) = world.get_mut::<EntityMetadata>(mob) {
        metadata.set_int(ids::EATING_COUNTER, ticks);
    }
}

/// Runtime state of the panda's goals.
#[derive(Debug, Default)]
pub struct PandaState {
    /// The next tick it may sit down; drawn when first asked.
    sit_ready: Option<u64>,
    /// When it sat or lay down.
    down_since: u64,
    /// The next tick it looks for a snack; drawn when first asked.
    snack_ready: Option<u64>,
    snack: Snack,
    /// It has just eaten and looks for the next one.
    another: bool,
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

    /// Sit down, or lie down.
    fn get_down(&mut self, lies: bool) {
        self.nav.stop(self.movement);
        self.states.panda.down_since = self.tick;
        self.effects.land.push(LandWork::Pose { sits: !lies, lies });
    }

    fn get_up(&mut self) {
        self.effects.land.push(LandWork::Pose {
            sits: false,
            lies: false,
        });
    }

    /// It sits, all the way down.
    fn sits_down(&self) -> bool {
        self.config::<PandaPose>()
            .is_some_and(|pose| pose.sits && pose.sitting[0] >= 1.0)
    }

    /// It is on its feet again.
    fn is_up(&self) -> bool {
        self.config::<PandaPose>()
            .is_none_or(|pose| !pose.sits && pose.sitting[0] <= 0.0)
    }

    // ----- behavior.random_sitting -----

    /// The tick a panda may sit down again.
    fn next_sit(&mut self, goal: &RandomSittingGoal) -> u64 {
        let longer = (goal.cooldown_ticks as f64 * SITS_LATER) as u64;
        self.tick + goal.cooldown_ticks + self.rng.gen_range(0..=longer)
    }

    fn sitting_can_start(&mut self) -> bool {
        let Some(goal) = self.config::<RandomSittingGoal>() else {
            return false;
        };
        let Some(ready) = self.states.panda.sit_ready else {
            self.states.panda.sit_ready = Some(self.next_sit(goal));
            return false;
        };
        self.tick >= ready && self.at_ease() && self.rng.r#gen::<f32>() < goal.start_chance
    }

    fn sitting_can_continue(&mut self) -> bool {
        self.config::<RandomSittingGoal>().is_some_and(|goal| {
            self.stays_down()
                && (self.tick < self.states.panda.down_since + goal.min_sit_ticks
                    || self.rng.r#gen::<f32>() >= goal.stop_chance)
        })
    }

    fn sitting_stop(&mut self) {
        self.get_up();
        self.states.panda.sit_ready = self
            .config::<RandomSittingGoal>()
            .map(|goal| self.next_sit(goal));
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
            self.states.panda.snack = Snack::Holding;
            return true;
        }
        let Some(ready) = self.states.panda.snack_ready else {
            self.states.panda.snack_ready = Some(self.tick + goal.cooldown.draw(self.rng));
            return false;
        };
        if self.states.panda.another && !self.is_up() {
            return false;
        }
        let another = std::mem::take(&mut self.states.panda.another);
        let turn = next_turn(self.world, self.entity, self.tick, SNACK_SEARCH_TICKS);
        // An occupied hand has no room for a snack.
        if !another && (self.tick < ready || turn != self.tick)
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
        self.states.panda.snack = Snack::Holding;
        self.get_down(false);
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
                Snack::Holding | Snack::Eating(_) => self.holds_snack(goal),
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
            Snack::Holding => {
                if self.sits_down() && self.rng.gen_range(0..EATS_ONE_IN) == 0 {
                    self.effects.flags.push((actor_flags::EATING, true));
                    self.states.panda.snack = Snack::Eating(self.tick);
                }
            }
            Snack::Eating(since) => {
                let ticks = self.tick - since;
                self.effects.land.push(LandWork::Bites(ticks as i32));
                if ticks > EATS_AT_LEAST && self.rng.gen_range(0..DONE_ONE_IN) == 0 {
                    self.effects.land.push(LandWork::EatHeld);
                    self.states.panda.snack = Snack::Done;
                    // One near is next, without a wait.
                    self.states.panda.another = true;
                } else if ticks % CHEW_SOUND_TICKS == 1 {
                    self.effects.land.push(LandWork::Bite);
                }
            }
        }
    }

    fn snacking_stop(&mut self) {
        self.nav.stop(self.movement);
        self.states.panda.snack = Snack::Done;
        self.effects.flags.push((actor_flags::EATING, false));
        self.effects.land.push(LandWork::Bites(0));
        self.get_up();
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
        let first = self.states.panda.roll == ROLL_HOP_TICKS[0];
        self.effects.leap = Some(if first {
            motion.with_y(ROLL_HOP)
        } else if ROLL_HOP_TICKS.contains(&self.states.panda.roll) {
            // It stands still for the tick, also where it is in the air.
            DVec3::Y * if self.body.on_ground { ROLL_HOP } else { 0.0 }
        } else {
            let up = self
                .config::<Velocity>()
                .map_or(0.0, |velocity| velocity.0.y);
            motion.with_y(up)
        });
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
            Goal::RandomSitting => self.get_down(false),
            Goal::LayDown => self.get_down(true),
            Goal::Snacking => self.snacking_start(),
            Goal::Scared => {
                self.get_down(false);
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
            Goal::LayDown => self.get_up(),
            Goal::Snacking => self.snacking_stop(),
            Goal::Scared => {
                self.effects.flags.push((actor_flags::SCARED, false));
                self.get_up();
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
