//! The goals of a villager's day: `minecraft:behavior.sleep`, `.work`,
//! `.work_composter`, `.mingle` and `.move_towards_dwelling_restriction`, and
//! those of a trade, `.trade_with_player` and `.look_at_trading_player`.
//!
//! The first three are errands: the villager walks to the bed, job site or
//! bell it claimed (`mob::village`) and does there what the goal says. A path
//! reaches 16 blocks, so a longer way is walked in legs of [`GO_HOME_LEG`]
//! blocks; a leg that finds no path is tried shorter, then the errand is given
//! up for a while.
//!
//! - Asleep, it lies in its bed until it is woken (`village::bed`) or the
//!   schedule takes the goal away.
//! - At work it fires `on_arrival` once, which restocks its trades, and stays
//!   `active_time` ticks. Rain on the site keeps it away. Every
//!   `sound_delay_min` to `sound_delay_max` ticks its job site is heard
//!   ([`WORK_SOUNDS`]).
//! - An alarmed one (`village::alarm`) goes to its bed, or the nearest place of
//!   its village, and stays there (`behavior.hide`).
//! - At the bell it stands with whoever else mingles there and looks at them.
//!   Who is still on the way there is no company yet: going to meet them would
//!   lead it away from the bell.
//!
//! What it does on the way and how close it goes are choices of ours: no
//! villager of BDS is captured. The hours, speeds and durations are the
//! packs'.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;

use super::goals::{Goal, GoalContext};
use super::nearby::PlayerView;
use crate::entity::goal_selector::{GoalKind, GoalSpec};
use crate::entity::mob::components::raider::{CheerSurvivalGoal, HideGoal};
use crate::entity::mob::components::trader::{DrinkMilkGoal, TradeInterestGoal};
use crate::entity::mob::components::village::{
    DwellerConfig, DwellingRestrictionGoal, LookAtTradingPlayerGoal, MingleGoal, SleepGoal,
    TradeWithPlayerGoal, WorkComposterGoal, WorkGoal,
};
use crate::entity::mob::components::village_life::{
    FertilizeFarmGoal, HarvestFarmGoal, MakeLoveGoal, ReceiveLoveGoal, ShareItemsGoal,
};
use crate::entity::mob::constants::{
    GO_HOME_LEG, LOOK_AT_PLAYER_HEAD_TURN, MOB_EYE_HEIGHT_RATIO, RAID_HEAD_TURN, TICKS_PER_SECOND,
};
use crate::entity::mob::trade::Customer;
use crate::entity::mob::village::alarm::Alarmed;
use crate::entity::mob::village::bed::{Asleep, BedWork, is_morning};
use crate::entity::mob::village::poi::Claims;
use crate::entity::mob::village::settlement::{Member, Villages};
use crate::server::game::farming::FarmWork;
use crate::world::weather::sky::rains_on;

/// How close to the middle of its bed and its job site a villager goes.
const BED_RADIUS: f64 = 1.5;
const SITE_RADIUS: f64 = 1.9;
/// How far from the bell villagers gather, and how far they see each other
/// there.
const BELL_RADIUS: f64 = 5.0;
const CHAT_RADIUS: f64 = 6.0;
/// Ticks until an errand without a way is tried again.
const NO_WAY_TICKS: u64 = 200;
/// Ticks a walk to a place may take before it is given up.
const WALK_TICKS: u32 = 1200;
/// What is heard of each trade at work. Provisional: the sounds the job sites
/// make for a player; a leatherworker's cauldron has none.
const WORK_SOUNDS: [(&str, &str); 11] = [
    ("armorer", "block.blastfurnace.fire_crackle"),
    ("butcher", "block.smoker.smoke"),
    ("cartographer", "block.cartography_table.use"),
    ("cleric", "potion.brewed"),
    ("fisherman", "block.barrel.open"),
    ("fletcher", "block.fletching_table.use"),
    ("librarian", "item.book.put"),
    ("mason", "block.stonecutter.use"),
    ("shepherd", "block.loom.use"),
    ("toolsmith", "block.smithing_table.use"),
    ("weaponsmith", "block.grindstone.use"),
];
/// What BDS saves as the sound of the job site of `profession`: what is heard at work,
/// and of a farmer its composter.
pub fn work_sound(profession: &str) -> Option<&'static str> {
    if profession == "farmer" {
        return Some("block.composter.fill");
    }
    let mut sounds = WORK_SOUNDS.iter();
    sounds
        .find(|(name, _)| *name == profession)
        .map(|(_, sound)| *sound)
}

/// Ticks a villager waits for the bed it lay down in to be its own.
const LIE_DOWN_TICKS: u32 = 3;

/// One errand.
#[derive(Debug, Default)]
struct Errand {
    /// It is not started before this tick.
    ready_at: u64,
    place: Option<IVec3>,
    /// Ticks walked so far.
    walked: u32,
    /// Ticks spent at the place, once there.
    stayed: Option<u32>,
}

/// Runtime state of the villager goals.
#[derive(Debug, Default)]
pub struct VillagerState {
    sleep: Errand,
    work: Errand,
    mingle: Errand,
    hide: Errand,
    composter: Composter,
    /// The tick its work is heard next.
    sound_at: Option<u64>,
}

/// A farmer's use of its composter in this stretch of work.
#[derive(Debug, Default)]
struct Composter {
    uses: u32,
    /// The tick of the next one, once drawn.
    next: Option<u64>,
}

impl VillagerState {
    fn errand(&mut self, goal: Goal) -> &mut Errand {
        match goal {
            Goal::Sleep => &mut self.sleep,
            Goal::Mingle => &mut self.mingle,
            Goal::Hide => &mut self.hide,
            _ => &mut self.work,
        }
    }
}

/// The work goal of `mob`: a farmer's is at its composter.
fn work_goal(mob: EntityRef<'_>) -> Option<&WorkGoal> {
    mob.get::<WorkGoal>()
        .or_else(|| mob.get::<WorkComposterGoal>().map(|goal| &goal.work))
}

/// The villager goals of `entity`'s composition.
pub(super) fn goal_specs(entity: EntityRef<'_>, out: &mut Vec<GoalSpec>) {
    let goals = [
        entity
            .get::<TradeWithPlayerGoal>()
            .map(|g| (Goal::TradeWithPlayer, g.priority, g.controls)),
        entity
            .get::<LookAtTradingPlayerGoal>()
            .map(|g| (Goal::LookAtTradingPlayer, g.priority, g.controls)),
        entity
            .get::<SleepGoal>()
            .map(|g| (Goal::Sleep, g.base.priority, g.controls)),
        work_goal(entity).map(|g| (Goal::Work, g.base.priority, g.controls)),
        entity
            .get::<MingleGoal>()
            .map(|g| (Goal::Mingle, g.base.priority, g.controls)),
        entity
            .get::<DwellingRestrictionGoal>()
            .map(|g| (Goal::ReturnToDwelling, g.base.priority, g.controls)),
        entity
            .get::<MakeLoveGoal>()
            .map(|g| (Goal::MakeLove, g.priority, g.controls)),
        entity
            .get::<ReceiveLoveGoal>()
            .map(|g| (Goal::ReceiveLove, g.priority, g.controls)),
        entity
            .get::<ShareItemsGoal>()
            .map(|g| (Goal::ShareItems, g.base.priority, g.controls)),
        entity
            .get::<HarvestFarmGoal>()
            .map(|g| (Goal::HarvestFarm, g.base.priority, g.controls)),
        entity
            .get::<FertilizeFarmGoal>()
            .map(|g| (Goal::FertilizeFarm, g.base.priority, g.controls)),
        entity
            .get::<TradeInterestGoal>()
            .map(|g| (Goal::TradeInterest, g.priority, g.controls)),
        entity
            .get::<DrinkMilkGoal>()
            .map(|g| (Goal::DrinkMilk, g.priority, g.controls)),
        entity
            .get::<HideGoal>()
            .map(|g| (Goal::Hide, g.priority, g.controls)),
        entity
            .get::<CheerSurvivalGoal>()
            .map(|g| (Goal::CheerSurvival, g.priority, g.controls)),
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

fn middle(block: IVec3) -> DVec3 {
    block.as_dvec3() + DVec3::new(0.5, 0.0, 0.5)
}

/// Whether `feet` are within `radius` of the middle of `place`.
fn is_at(feet: DVec3, place: IVec3, radius: f64) -> bool {
    let way = middle(place) - feet;
    way.with_y(0.0).length() <= radius && way.y.abs() <= 1.5
}

impl GoalContext<'_> {
    // ----- errands -----

    /// Where the errand leads, how close it goes and at what speed.
    fn errand_config(&self, goal: Goal) -> Option<(IVec3, f64, f32)> {
        let claims = self.config::<Claims>()?;
        match goal {
            Goal::Sleep => {
                let speed = self.config::<SleepGoal>()?.base.speed_multiplier;
                Some((claims.bed?, BED_RADIUS, speed))
            }
            Goal::Mingle => {
                let speed = self.config::<MingleGoal>()?.base.speed_multiplier;
                Some((claims.bell?, BELL_RADIUS, speed))
            }
            Goal::Hide => {
                let speed = self.config::<HideGoal>()?.speed_multiplier;
                let place = claims.bed.or_else(|| self.nearest_place())?;
                Some((place, BED_RADIUS, speed))
            }
            _ => {
                let goal = work_goal(self.world.entity(self.entity))?;
                Some((claims.job?, SITE_RADIUS, goal.base.speed_multiplier))
            }
        }
    }

    /// The place of its village nearest to a villager without a bed.
    pub(super) fn nearest_place(&self) -> Option<IVec3> {
        let member = self.config::<Member>()?;
        let village = self.world.get_resource::<Villages>()?.get(member.village)?;
        let feet = self.body.feet.floor().as_ivec3();
        let places = village.places().iter().copied();
        places.min_by_key(|place| place.distance_squared(feet))
    }

    fn alarmed(&self) -> bool {
        self.config::<Alarmed>()
            .is_some_and(|alarmed| self.tick < alarmed.until)
    }

    fn at_place(&self, place: IVec3, radius: f64) -> bool {
        is_at(self.body.feet, place, radius)
    }

    /// Stage a path toward `place`: onto it when `onto`, else beside it.
    pub(super) fn stage_errand(&mut self, place: IVec3, onto: bool) -> bool {
        let feet = self.body.feet;
        let way = middle(place) - feet;
        let length = way.length();
        if length > GO_HOME_LEG {
            return [1.0, 0.75, 0.5].into_iter().any(|share| {
                let leg = way * (GO_HOME_LEG * share / length);
                self.path_toward(feet + leg)
            });
        }
        if onto && self.path_toward(middle(place)) {
            return true;
        }
        let mut sides =
            [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z].map(|side| middle(place + side));
        sides.sort_by(|a, b| {
            a.distance_squared(feet)
                .total_cmp(&b.distance_squared(feet))
        });
        sides.into_iter().any(|side| self.path_toward(side))
    }

    /// Rain keeps the villager from the job site at `place`.
    fn rained_off(&self, place: IVec3, ticks_left: u32) -> bool {
        work_goal(self.world.entity(self.entity)).is_some_and(|goal| {
            !goal.in_rain
                && ticks_left > goal.rain_tolerance
                && rains_on(self.world, place + IVec3::Y)
        })
    }

    pub(super) fn errand_can_start(&mut self, goal: Goal) -> bool {
        let tick = self.tick;
        if tick < self.states.villager.errand(goal).ready_at
            || (goal == Goal::Hide && !self.alarmed())
            || (goal == Goal::Sleep && is_morning(self.world, self.entity))
        {
            return false;
        }
        let Some((place, radius, _)) = self.errand_config(goal) else {
            return false;
        };
        // Its place may be in a column that is not loaded.
        let away = goal == Goal::Work && self.rained_off(place, u32::MAX);
        let ready =
            !away && (self.at_place(place, radius) || self.stage_errand(place, goal != Goal::Work));
        let wait = match goal {
            _ if self.search_refused() => 1,
            Goal::Hide => self
                .config::<HideGoal>()
                .map_or(NO_WAY_TICKS, |goal| goal.timeout_ticks),
            _ => NO_WAY_TICKS,
        };
        let errand = self.states.villager.errand(goal);
        *errand = Errand {
            ready_at: if ready { 0 } else { tick + wait },
            place: ready.then_some(place),
            ..Errand::default()
        };
        ready
    }

    pub(super) fn errand_start(&mut self, goal: Goal) {
        if let Some((place, radius, speed)) = self.errand_config(goal)
            && !self.at_place(place, radius)
        {
            self.follow_staged(speed);
        }
    }

    pub(super) fn errand_can_continue(&mut self, goal: Goal) -> bool {
        let Some((place, ..)) = self.errand_config(goal) else {
            return false;
        };
        let asleep = self.config::<Asleep>().is_some();
        // A raid that is won ends it at once; a bell's alarm has it stay its time
        // from when it is home.
        let alarmed = self.config::<Alarmed>().is_some();
        let rung = self.alarmed();
        let hides = self
            .config::<HideGoal>()
            .map_or(0, |goal| goal.duration_ticks);
        let errand = self.states.villager.errand(goal);
        if errand.place != Some(place) {
            return false;
        }
        if goal == Goal::Hide && !alarmed {
            return false;
        }
        let Some(stayed) = errand.stayed else {
            return errand.walked < WALK_TICKS;
        };
        match goal {
            Goal::Sleep => asleep || stayed < LIE_DOWN_TICKS,
            Goal::Hide => rung || u64::from(stayed) < hides,
            Goal::Mingle => self
                .config::<MingleGoal>()
                .is_some_and(|goal| stayed < goal.duration_ticks),
            _ => {
                let active =
                    work_goal(self.world.entity(self.entity)).map_or(0, |goal| goal.active_ticks);
                stayed < active && !self.rained_off(place, active - stayed)
            }
        }
    }

    pub(super) fn errand_tick(&mut self, goal: Goal) {
        let Some((place, radius, speed)) = self.errand_config(goal) else {
            return;
        };
        if self.states.villager.errand(goal).stayed.is_none() {
            if !self.at_place(place, radius) {
                self.states.villager.errand(goal).walked += 1;
                if self.nav.is_done() {
                    if self.stage_errand(place, goal != Goal::Work) {
                        self.follow_staged(speed);
                    } else if !self.search_refused() {
                        self.states.villager.errand(goal).place = None;
                    }
                }
                return;
            }
            self.states.villager.errand(goal).stayed = Some(0);
            self.nav.stop(self.movement);
            match goal {
                Goal::Sleep => self.effects.bed = Some(BedWork::LieDown(place)),
                Goal::Work => {
                    let arrival = work_goal(self.world.entity(self.entity))
                        .and_then(|goal| goal.on_arrival.clone());
                    self.effects.events.extend(arrival);
                    self.effects.worked = true;
                    self.states.villager.composter = Composter::default();
                    self.states.villager.sound_at = None;
                }
                _ => {}
            }
        }
        if let Some(stayed) = &mut self.states.villager.errand(goal).stayed {
            *stayed = stayed.saturating_add(1);
        }
        match goal {
            Goal::Work => {
                self.look
                    .look_at(place.as_dvec3() + DVec3::splat(0.5), RAID_HEAD_TURN);
                self.compost(place);
                self.sound_of_work();
            }
            Goal::Mingle => self.chat(place, speed),
            _ => {}
        }
    }

    /// `behavior.work_composter`: a farmer at work uses its composter now and
    /// then.
    fn compost(&mut self, place: IVec3) {
        let Some(rules) = self.config::<WorkComposterGoal>().map(|goal| goal.compost) else {
            return;
        };
        let state = &mut self.states.villager.composter;
        if state.uses >= rules.uses {
            return;
        }
        let (least, most) = rules.interval;
        let next = *state
            .next
            .get_or_insert_with(|| self.tick + self.rng.gen_range(least..=most));
        if self.tick >= next {
            state.uses += 1;
            state.next = None;
            self.effects.farm = Some(FarmWork::Compost(place));
        }
    }

    /// The job site is heard now and then while it works there.
    fn sound_of_work(&mut self) {
        let Some((least, most)) =
            work_goal(self.world.entity(self.entity)).and_then(|goal| goal.sound_ticks)
        else {
            return;
        };
        let tick = self.tick;
        let due = self.states.villager.sound_at;
        if due.is_none_or(|due| tick >= due) {
            self.states.villager.sound_at = Some(tick + self.rng.gen_range(least..=most));
        }
        if due.is_none_or(|due| tick < due) {
            return;
        }
        let trade = self
            .config::<DwellerConfig>()
            .and_then(|dweller| dweller.profession.as_deref());
        let sound = WORK_SOUNDS.iter().find(|(name, _)| Some(*name) == trade);
        self.effects
            .sounds
            .extend(sound.map(|(_, sound)| Arc::from(*sound)));
    }

    pub(super) fn errand_stop(&mut self, goal: Goal) {
        self.nav.stop(self.movement);
        let rest = match goal {
            Goal::Sleep => {
                self.effects.bed = Some(BedWork::GetUp);
                self.config::<SleepGoal>()
                    .map_or(0, |g| g.cooldown_ticks.max(g.timeout_ticks))
            }
            Goal::Mingle => self
                .config::<MingleGoal>()
                .map_or(0, |goal| goal.cooldown_ticks),
            Goal::Hide => 0,
            _ => work_goal(self.world.entity(self.entity)).map_or(0, |goal| goal.cooldown_ticks),
        };
        let tick = self.tick;
        let errand = self.states.villager.errand(goal);
        *errand = Errand {
            ready_at: tick + rest,
            ..Errand::default()
        };
    }

    /// Turn to the nearest other that mingles at `bell`, and step up to it.
    fn chat(&mut self, bell: IVec3, speed: f32) {
        let distance = self
            .config::<MingleGoal>()
            .map_or(0.0, |goal| goal.distance);
        let feet = self.body.feet;
        let area = self.aabb().inflate(DVec3::splat(CHAT_RADIUS));
        let partner = self
            .nearby
            .mobs_in(area)
            .filter(|mob| {
                mob.entity != self.entity
                    && !mob.dead
                    && is_at(mob.feet, bell, BELL_RADIUS)
                    && self.world.get::<MingleGoal>(mob.entity).is_some()
            })
            .min_by(|a, b| {
                a.feet
                    .distance_squared(feet)
                    .total_cmp(&b.feet.distance_squared(feet))
            })
            .copied();
        let Some(partner) = partner else {
            return;
        };
        self.look.look_at(
            partner.feet + DVec3::Y * partner.height * MOB_EYE_HEIGHT_RATIO,
            LOOK_AT_PLAYER_HEAD_TURN,
        );
        if partner.feet.distance(feet) <= distance {
            self.nav.stop(self.movement);
        } else if self.nav.is_done()
            && self.tick.is_multiple_of(TICKS_PER_SECOND as u64)
            && self.path_toward(partner.feet)
        {
            self.follow_staged(speed);
        }
    }

    // ----- behavior.move_towards_dwelling_restriction -----

    /// The way home of a mob that left its village: a villager's own place
    /// there, or the middle of the village.
    fn way_to_dwelling(&self) -> Option<IVec3> {
        let village = self.config::<Member>()?.village;
        let bounds = self
            .world
            .get_resource::<Villages>()?
            .get(village)?
            .bounds();
        let block = self.body.feet.floor().as_ivec3().with_y(bounds.min.y);
        if bounds.contains(block) {
            return None;
        }
        let place = self.config::<Claims>().and_then(Claims::home);
        Some(place.unwrap_or(bounds.centre()))
    }

    pub(super) fn return_can_start(&mut self) -> bool {
        self.config::<DwellingRestrictionGoal>().is_some()
            && self.tick.is_multiple_of(10)
            && self
                .way_to_dwelling()
                .is_some_and(|home| self.stage_errand(home, true))
    }

    pub(super) fn return_start(&mut self) {
        let speed = self
            .config::<DwellingRestrictionGoal>()
            .map_or(1.0, |goal| goal.base.speed_multiplier);
        self.follow_staged(speed);
    }

    // ----- trading -----

    pub(super) fn trading(&self) -> bool {
        self.config::<Customer>().is_some()
    }

    pub(super) fn look_at_customer(&mut self) {
        let customer = self
            .config::<Customer>()
            .and_then(|customer| PlayerView::of(self.world, customer.player));
        if let Some(customer) = customer {
            self.look.look_at(customer.eye, LOOK_AT_PLAYER_HEAD_TURN);
        }
    }
}
