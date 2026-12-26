//! A mob's air supply and its `BREATHING` actor flag
//! (`minecraft:breathable`).
//!
//! The rules are the player's, whose definition runs the same component and
//! whose air BDS 1.26.51 captures cover (`player_life::breath`), read with
//! the mob's own settings. Every tick a mob's breathing point
//! (`NativeTraits::breath_height_ratio` of its height up) is in one medium
//! ([`Medium`]). Water that a block keeps counts, as it does for the mob's
//! motion ([`cell_liquid`]), unlike in the filter (each mob on BDS:
//! `unastar-data/data/measured/mobs/breath.json`):
//!
//! - one it breathes in: `BREATHING` is on and the air refills over
//!   `inhale_time`; air below zero is 0 first, without refilling that tick.
//!   Water Breathing and Conduit Power make every medium breathable.
//! - water, lava or air it cannot breathe: `BREATHING` is off and the air
//!   drops by 1. When it would reach `suffocate_time` (0 or below) it is 0
//!   again and the mob takes [`DROWNING_DAMAGE`], as drowning in a liquid and
//!   as suffocation in the air. Vanilla mobs author 0, so out of air they are
//!   hurt as often as the hurt timer lets.
//! - a solid block it cannot breathe in: the air drops to `suffocate_time`
//!   at most, and [`SUFFOCATION_DAMAGE`] lands from the
//!   [`SUFFOCATES_AFTER`]th tick in a row on ([`Buried`]), under the hurt timer,
//!   also on a mob that breathes water, although `/damage`
//!   refuses the cause for those ([`refuses_suffocation`]).
//!
//! A mob's `AddActor` has the flag off, and the first update after it turns
//! the flag on (BDS 1.26.51: the cows of the effects capture, every spider
//! and enderman), so a mob does not breathe in the tick it spawns.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_rules::movement::BlockKind;

use super::environment_hit;
use crate::entity::components::{AirSupply, EffectType, Effects, PhysicsBody, Position};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::combat::hurt_mob;
use crate::entity::mob::components::BreathableConfig;
use crate::entity::mob::constants::{SUFFOCATES_AFTER, SUFFOCATION_DAMAGE};
use crate::entity::mob::events::under_surface;
use crate::entity::mob::net::flair;
use crate::entity::mob::net::network::MobNetState;
use crate::entity::mob::state::Dead;
use crate::entity::player_life::constants::DROWNING_DAMAGE;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::cell_liquid;
use crate::registry::block::LiquidKind;
use crate::registry::collision::{Aabb, block_collision_aabbs, collision_state};

const HONEY: &str = "minecraft:honey_block";

/// What a mob's breathing point is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Medium {
    Air,
    Water,
    Lava,
    /// Inside a block's collision shape whose native `solid` flag is set: not
    /// ice, glass, farmland, a dirt path, honey or a piston, as on BDS.
    Solid,
    /// A bubble column: the air is full at once, as a player's.
    Bubbles,
}

/// The medium at `point` and the block state there. `None` while the
/// block's chunk is not loaded.
fn medium_at(world: &World, point: DVec3) -> Option<(Medium, u32)> {
    let pos = point.floor().as_ivec3();
    let state = world.block_at(pos)?;
    if matches!(
        unastar_data::motion::block(state).kind,
        BlockKind::BubbleColumn { .. }
    ) {
        return Some((Medium::Bubbles, state));
    }
    let liquid = cell_liquid(world, pos).filter(|liquid| under_surface(point, *liquid));
    let medium = match liquid.map(|liquid| liquid.kind) {
        Some(LiquidKind::Water) => Medium::Water,
        Some(LiquidKind::Lava) => Medium::Lava,
        None if in_solid(world, point, state) => Medium::Solid,
        None => Medium::Air,
    };
    Some((medium, state))
}

/// Whether `point` is inside the collision shape of a solid block `state`. Honey
/// is solid by its native flag, and BDS 1.26.51 lets every mob breathe in it.
pub fn in_solid(world: &World, point: DVec3, state: u32) -> bool {
    let registry = world.registry();
    if !registry
        .get_by_runtime_id(state)
        .is_some_and(|entry| entry.data.solid && entry.string_id != HONEY)
    {
        return false;
    }
    let pos = point.floor().as_ivec3();
    let shape = collision_state(registry, pos, state, |p| world.block_at(p));
    let local = point - pos.as_dvec3();
    let point = Aabb::new(local, local);
    block_collision_aabbs(shape).any(|block| block.intersects(&point))
}

/// What a mob does with its breath this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breath {
    Breathe,
    /// The air is full at once.
    Fill,
    /// It cannot breathe here, and is not inside a block.
    Hold,
    /// It needs water and is in the air.
    Gasp,
    /// It cannot breathe inside this block.
    Suffocate,
}

/// What a mob with `config` does in `medium`, a block of state `state`.
fn breath_in(config: &BreathableConfig, medium: Medium, state: u32, any_medium: bool) -> Breath {
    let breathes = match medium {
        Medium::Bubbles => return Breath::Fill,
        _ if any_medium => true,
        _ if config.non_breathe_blocks.contains(state) => false,
        _ if config.breathe_blocks.contains(state) => true,
        Medium::Air => config.breathes_air,
        Medium::Water => config.breathes_water,
        Medium::Lava => config.breathes_lava,
        Medium::Solid => config.breathes_solids,
    };
    match medium {
        _ if breathes => Breath::Breathe,
        Medium::Solid => Breath::Suffocate,
        Medium::Air => Breath::Gasp,
        _ => Breath::Hold,
    }
}

/// The air after a tick of `breath`, and the damage the mob takes.
pub fn next_air(
    air: i32,
    config: &BreathableConfig,
    breath: Breath,
) -> (i32, Option<(f32, ActorDamageCause)>) {
    match breath {
        Breath::Fill => (config.max_air, None),
        Breath::Breathe if air < 0 => (0, None),
        Breath::Breathe => (
            air.saturating_add(config.inhale_per_tick)
                .min(config.max_air),
            None,
        ),
        Breath::Hold | Breath::Gasp if air - 1 <= config.hurt_at => {
            let cause = if breath == Breath::Gasp {
                ActorDamageCause::Suffocation
            } else {
                ActorDamageCause::Drowning
            };
            (0, Some((DROWNING_DAMAGE, cause)))
        }
        Breath::Hold | Breath::Gasp => (air - 1, None),
        Breath::Suffocate => (
            (air - 1).max(config.hurt_at),
            Some((SUFFOCATION_DAMAGE, ActorDamageCause::Suffocation)),
        ),
    }
}

/// Whether `mob` breathes every medium: Water Breathing and Conduit Power
/// (measured for a player under water; Water Breathing also keeps a player
/// from suffocating, Minecraft Wiki "Damage").
fn breathes_anything(effects: Option<&Effects>) -> bool {
    effects.is_some_and(|effects| {
        effects.has(EffectType::WATER_BREATHING) || effects.has(EffectType::CONDUIT_POWER)
    })
}

/// Whether `/damage … suffocation` fails on `mob`: it breathes water. BDS
/// 1.26.51 refuses it for the zombie, the skeleton, the wither skeleton and
/// the zombie pigman, which all do
/// (`testdata/bds-1.26.51-fire-immune-causes.json`), and hurts the same mobs
/// by a block around their head; no other mob is measured.
pub fn refuses_suffocation(world: &World, mob: Entity) -> bool {
    world
        .get::<BreathableConfig>(mob)
        .is_some_and(|config| config.breathes_water)
        || ignores_suffocation(world, mob)
}

/// Whether suffocation never hurts `mob`: it breathes in blocks, or anywhere.
pub fn ignores_suffocation(world: &World, mob: Entity) -> bool {
    world
        .get::<BreathableConfig>(mob)
        .is_some_and(|config| config.breathes_solids)
        || breathes_anything(world.get::<Effects>(mob))
}

/// How many ticks in a row a mob has been inside a block it cannot breathe in. Neither
/// its age nor the world's clock counts, and out of the block it starts anew (BDS
/// 1.26.51, `unastar-data/data/measured/mobs/smother.json`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Buried(u32);

#[cfg(test)]
impl Buried {
    /// Of a mob the next tick inside a block hurts.
    pub fn for_long() -> Self {
        Self(SUFFOCATES_AFTER)
    }
}

/// A mob whose air, flag or health this tick changes.
pub struct Gasp {
    mob: Entity,
    air: Option<i32>,
    breathing: bool,
    /// It holds its breath under water.
    bubbles: bool,
    hurt: Option<(f32, ActorDamageCause)>,
    /// Ticks inside a block, this one too.
    buried: Option<Buried>,
}

type Breather = (
    Entity,
    (&'static MobKind, &'static BreathableConfig),
    &'static AirSupply,
    &'static Position,
    &'static PhysicsBody,
    Option<&'static Effects>,
    Option<&'static MobNetState>,
    &'static crate::entity::definition::flags::ActorFlags,
    Option<&'static Buried>,
);

/// System (exclusive, with the mobs' other damage): one breath of every
/// living mob with `minecraft:breathable`. A mob whose air and flag do not
/// change is only read.
pub fn breathe(
    world: &mut World,
    mobs: &mut QueryState<Breather, (With<MobKind>, Without<Dead>)>,
    mut due: Local<Vec<Gasp>>,
) {
    due.extend(mobs.iter(world).filter_map(
        |(mob, (kind, config), air, position, body, effects, net, flags, was_buried)| {
            if net.is_some_and(MobNetState::in_spawn_tick) {
                return None;
            }
            let point = position.0 + DVec3::Y * body.height * kind.0.native.breath_height_ratio;
            let (medium, state) = medium_at(world, point)?;
            let breath = breath_in(config, medium, state, breathes_anything(effects));
            let (next, mut hurt) = next_air(air.current_ticks, config, breath);
            let buried = (breath == Breath::Suffocate)
                .then(|| Buried(was_buried.map_or(1, |buried| buried.0.saturating_add(1))));
            if buried.is_some_and(|buried| buried.0 < SUFFOCATES_AFTER) {
                hurt = None;
            }
            let gasp = Gasp {
                mob,
                air: (next != air.current_ticks).then_some(next),
                breathing: matches!(breath, Breath::Breathe | Breath::Fill),
                bubbles: breath == Breath::Hold && matches!(medium, Medium::Water),
                hurt,
                buried,
            };
            let flagged = flags.get(actor_flags::BREATHING) == Ok(gasp.breathing);
            let digs = buried.as_ref() != was_buried;
            (gasp.air.is_some() || !flagged || gasp.hurt.is_some() || digs).then_some(gasp)
        },
    ));
    let bubbling = due.iter().filter(|gasp| gasp.bubbles).count();
    let tick = world
        .get_resource::<crate::ecs::TickCounter>()
        .map_or(0, |counter| counter.current);
    let mut place = 0;
    for gasp in due.drain(..) {
        let mut mob = world.entity_mut(gasp.mob);
        set_flag(&mut mob, actor_flags::BREATHING, gasp.breathing);
        match gasp.buried {
            Some(buried) => mob.insert(buried),
            None => mob.remove::<Buried>(),
        };
        if let Some(air) = gasp.air {
            if let Some(mut supply) = mob.get_mut::<AirSupply>() {
                supply.current_ticks = air;
            }
            // Viewers are told this tick, as a player's are.
            if let Some(mut metadata) = mob.get_mut::<EntityMetadata>() {
                metadata.set_short(ids::AIR_SUPPLY, air as i16);
            }
        }
        if gasp.bubbles {
            if flair::bubbles_now(place, bubbling, tick) {
                flair::bubble(world, gasp.mob);
            }
            place += 1;
        }
        if let Some((damage, cause)) = gasp.hurt {
            hurt_mob(world, gasp.mob, environment_hit(damage, cause));
        }
    }
}
