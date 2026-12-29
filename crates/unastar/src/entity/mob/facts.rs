//! Filter tests about an actor's condition: its health, effects, fire,
//! target, name tag, colour, sleep and sneaking, empty hands and armour slots,
//! and the weather over it ([`MobFacts`] answers the rest).
//!
//! `target_distance` runs from the mob's feet to its target's position,
//! which for a player is its eyes, as `max_dist` does
//! (`mob::ai::targeting`). That explains both odd distances of the BDS
//! 1.26.51 witch sweep (`docs/research/witch-bds-1.26.51.md`): 18 throws
//! from 3 blocks held no weakness potion, whose entry wants a target within
//! 3 blocks and lands one time in four, and a player exactly 10 blocks away
//! was never a target within `max_dist` 10.

use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_rules::filter::{BuiltinTest, Fact, FilterTest, Subject};

use bevy_ecs::prelude::*;

use super::ai::Candidate;
use super::components::Home;
use super::components::color::color_of;
use super::constants::{DYE_ITEMS, FIRE_IMMUNE_CAUSES, HURT_TICKS};
use super::raid::Raider;
use super::state::{AttackTarget, LastHurt};
use super::trade::Trades;
use crate::entity::components::{
    EffectType, Effects, Health, Player, PlayerState, Position, Projectile,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::world::ecs::ChunkManager;
use crate::world::rules::WorldTime;
use crate::world::weather::{self, sky};

const OVERWORLD_DIMENSION: i32 = 0;

/// The tests [`fact`] answers.
pub(super) fn supports(test: BuiltinTest, subject: Subject) -> bool {
    match test {
        BuiltinTest::HasNametag
        | BuiltinTest::HasTradeSupply
        | BuiltinTest::InCaravan
        | BuiltinTest::InOverworld
        | BuiltinTest::IsVisible
        | BuiltinTest::TargetDistance
        | BuiltinTest::WeatherAtPosition => subject == Subject::Self_,
        BuiltinTest::ActorHealth => {
            matches!(subject, Subject::Self_ | Subject::Other | Subject::Target)
        }
        BuiltinTest::AllSlotsEmpty
        | BuiltinTest::AnySlotEmpty
        | BuiltinTest::HasMobEffect
        | BuiltinTest::HasTarget
        | BuiltinTest::IsColor
        | BuiltinTest::IsMissingHealth
        | BuiltinTest::IsRaider
        | BuiltinTest::IsSleeping
        | BuiltinTest::IsSneaking
        | BuiltinTest::OnHotBlock
        | BuiltinTest::TakingFireDamage => matches!(subject, Subject::Self_ | Subject::Other),
        BuiltinTest::OnFire => {
            matches!(subject, Subject::Self_ | Subject::Other | Subject::Damager)
        }
        // The sky is the same for every subject.
        BuiltinTest::Weather => true,
        _ => false,
    }
}

/// The answer to `test` about `entity`.
pub(super) fn fact(world: &World, entity: Entity, test: &FilterTest) -> Option<Fact> {
    Some(match test.builtin()? {
        BuiltinTest::ActorHealth => Fact::Number(f64::from(world.get::<Health>(entity)?.current)),
        BuiltinTest::IsMissingHealth => {
            let health = world.get::<Health>(entity)?;
            Fact::Bool(health.current < health.max)
        }
        BuiltinTest::HasMobEffect => {
            let effect = EffectType::from_name(test.value.as_str()?)?;
            Fact::Matches(
                world
                    .get::<Effects>(entity)
                    .is_some_and(|effects| effects.has(effect)),
            )
        }
        BuiltinTest::AllSlotsEmpty => {
            let slots = super::gear::domain_slots(test.value.as_str()?)?;
            Fact::Matches(super::gear::empty_slots(world, entity, slots) == slots.len())
        }
        BuiltinTest::AnySlotEmpty => {
            let slots = super::gear::domain_slots(test.value.as_str()?)?;
            Fact::Matches(super::gear::empty_slots(world, entity, slots) > 0)
        }
        BuiltinTest::OnFire => Fact::Bool(burning(world, entity)),
        BuiltinTest::IsVisible => Fact::Bool(
            !world
                .get::<Effects>(entity)
                .is_some_and(|effects| effects.has(EffectType::INVISIBILITY)),
        ),
        // A trader nobody asked for its offers still has them all.
        BuiltinTest::HasTradeSupply => Fact::Bool(
            world
                .get::<Trades>(entity)
                .is_none_or(|trades| trades.offers.iter().any(|offer| offer.uses_left() > 0)),
        ),
        // A mob sleeps by its flag; a player has its own way to bed.
        BuiltinTest::IsSleeping => Fact::Bool(
            shows(world, entity, actor_flags::SLEEPING)
                || world
                    .get::<crate::entity::player_life::sleep::Sleeping>(entity)
                    .is_some(),
        ),
        // A player sneaks by its input, a mob by its flag (a hunting cat).
        BuiltinTest::IsSneaking => Fact::Bool(
            world
                .get::<PlayerState>(entity)
                .is_some_and(|state| state.sneaking)
                || shows(world, entity, actor_flags::SNEAKING),
        ),
        BuiltinTest::WeatherAtPosition => {
            let feet = world.get::<Position>(entity)?.0.floor().as_ivec3();
            Fact::Matches(weather_at(world, feet) == test.value.as_str()?)
        }
        BuiltinTest::OnHotBlock => Fact::Bool(on_magma(world, entity)?),
        BuiltinTest::TakingFireDamage => Fact::Bool(taking_fire_damage(world, entity)),
        BuiltinTest::InCaravan => {
            Fact::Bool(world.get::<super::ai::caravan::InCaravan>(entity).is_some())
        }
        BuiltinTest::HasTarget => Fact::Bool(world.get::<AttackTarget>(entity).is_some()),
        BuiltinTest::TargetDistance => {
            let target = Candidate::of(world, world.get::<AttackTarget>(entity)?.0)?;
            Fact::Number(world.get::<Position>(entity)?.0.distance(target.pos))
        }
        BuiltinTest::HomeDistance => {
            let home = world.get::<Home>(entity)?.0;
            Fact::Number(world.get::<Position>(entity)?.0.distance(home))
        }
        BuiltinTest::HourlyClockTime => {
            Fact::Number(world.get_resource::<WorldTime>()?.time_of_day() as f64)
        }
        BuiltinTest::IsBoundToCreakingHeart => {
            Fact::Bool(crate::server::game::creaking_heart::is_bound(world, entity))
        }
        BuiltinTest::HasNametag => {
            Fact::Bool(crate::command::context::name_tag(world, entity).is_some())
        }
        BuiltinTest::IsColor => {
            let want = test.value.as_str()?;
            let colour = color_of(world, entity)?;
            let dye = DYE_ITEMS.get(usize::from(colour))?;
            Fact::Matches(
                dye.strip_prefix("minecraft:")
                    .and_then(|dye| dye.strip_suffix("_dye"))
                    == Some(want),
            )
        }
        // A server runs one dimension, the configured one.
        BuiltinTest::InOverworld => Fact::Bool(
            world
                .get_resource::<ChunkManager>()
                .is_none_or(|chunks| chunks.dimension() == OVERWORLD_DIMENSION),
        ),
        BuiltinTest::Weather => Fact::Matches(is_weather(world, test.value.as_str()?)),
        BuiltinTest::IsRaider => Fact::Bool(world.get::<Raider>(entity).is_some()),
        _ => return None,
    })
}

/// `weather`: `clear` until a fifth of the rain has come and once less than that
/// is left (BDS 1.26.71: bees sought shelter 20 ticks after rain began and came
/// out from 82 after it ended), not what `/weather query` reports at once.
fn is_weather(world: &World, wanted: &str) -> bool {
    use crate::world::weather::{WeatherState, levels};
    let (levels, now) = levels(world);
    if !levels.rain_falls(now) {
        return wanted == "clear";
    }
    match levels.reported(now) {
        WeatherState::Thunder => matches!(wanted, "thunderstorm" | "precipitation"),
        WeatherState::Rain | WeatherState::Clear => matches!(wanted, "rain" | "precipitation"),
    }
}

/// Whether viewers see `entity` with the actor flag.
fn shows(world: &World, entity: Entity, flag: u32) -> bool {
    world
        .get::<ActorFlags>(entity)
        .is_some_and(|flags| flags.get(flag).unwrap_or(false))
}

/// The weather over `pos` as filters name it; a biome without rain or snow is
/// always `clear`. What covers `pos` does not count (provisional).
fn weather_at(world: &World, pos: IVec3) -> &'static str {
    let (levels, now) = weather::levels(world);
    if sky::storm_over(world, pos) {
        "thunderstorm"
    } else if levels.rain_falls(now) && sky::climate_at(world, pos).is_some() {
        "rain"
    } else {
        "clear"
    }
}

fn burning(world: &World, entity: Entity) -> bool {
    super::combat::fire::is_burning(world, entity)
        || world
            .get::<crate::entity::player_life::environment::Burning>(entity)
            .is_some()
        // A flaming projectile only shows it.
        || world.get::<Projectile>(entity).is_some()
            && world
                .get::<ActorFlags>(entity)
                .is_some_and(|flags| flags.get(actor_flags::ONFIRE) == Ok(true))
}

/// Whether the block under the actor's feet is magma, the one hot block
/// that hurts what stands on it.
fn on_magma(world: &World, entity: Entity) -> Option<bool> {
    let mut feet = world.get::<Position>(entity)?.0;
    if world.get::<Player>(entity).is_some() {
        feet -= DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
    }
    let below = (feet - DVec3::Y * 0.1).floor().as_ivec3();
    let state = world.block_at(below)?;
    Some(world.registry().is(state, BlockId::MAGMA))
}

/// Whether fire, burning, lava or magma hurt the actor within the last hurt
/// timer.
fn taking_fire_damage(world: &World, entity: Entity) -> bool {
    let Some(now) = world.get_resource::<crate::ecs::TickCounter>() else {
        return false;
    };
    world.get::<LastHurt>(entity).is_some_and(|hurt| {
        let causes: &[ActorDamageCause] = FIRE_IMMUNE_CAUSES;
        causes.contains(&hurt.cause)
            && now.current.saturating_sub(hurt.tick) < u64::from(HURT_TICKS)
    })
}
