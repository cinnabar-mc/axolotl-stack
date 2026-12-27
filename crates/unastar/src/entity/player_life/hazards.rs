//! What blocks other than fire and lava do to a player's body: the cold of
//! powder snow, thorns, cacti, magma, wither roses and being inside a wall.
//! Survival and adventure only; the game rules, armour and the hurt timer act
//! in [`super::hurt`].
//!
//! - **Powder snow** freezes the player by [`FREEZE_PER_TICK`] a tick, sent as
//!   `FREEZING_EFFECT_STRENGTH` (BDS 1.26.51, `powder_snow_10` in
//!   `testdata/bds-1.26.51-movement.json`). Frozen through, it is hurt every
//!   [`FREEZE_DAMAGE_INTERVAL`] ticks. It thaws outside, and any leather armour
//!   keeps it warm. The colder it is the slower it walks: its movement attribute
//!   carries the `Freeze effect` modifier a mob's does
//!   (`server::game::attributes`), and the movement simulation the same speed
//!   (provisional: no BDS recording has a player walk while it is frozen).
//! - **A sweet berry bush** with thorns pricks a player that moves in it.
//! - **A cactus** hurts whoever reaches into its block, from above too: its box
//!   is smaller than the block.
//! - **Magma** hurts who stands on it, unless they sneak or wear Frost Walker.
//! - **A wither rose** withers who stands in it, not on peaceful.
//! - **A wall**: with its eyes inside a solid block a player suffocates.
//!
//! The freezing and the wall are measured. The other amounts and the exceptions
//! are public reference (Minecraft Wiki "Damage").

use bevy_ecs::prelude::*;
use glam::DVec3;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_rules::ids::Enchantment;

use super::actor_data::{LOW_EYE_HEIGHT, PlayerActorData};
use super::constants::{
    CACTUS_DAMAGE, MAGMA_DAMAGE, STANDING_DEPTH, WALL_FIRST_HURT, WALL_HURT_INTERVAL,
    WITHER_ROSE_TICKS,
};
use super::environment::{Burning, LivingPlayers, environment_hit, hurtable};
use super::hurt_player;
use super::sleep::Sleeping;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    ActiveEffect, ArmourInventory, EffectType, Effects, GameMode, PlayerState,
};
use crate::entity::effects;
use crate::entity::mob::constants::{
    FREEZE_DAMAGE, FREEZE_DAMAGE_INTERVAL, FREEZE_PER_TICK, FREEZE_PROOF_ARMOUR_TAG,
    SUFFOCATION_DAMAGE, SWEET_BERRY_DAMAGE, THAW_PER_TICK,
};
use crate::entity::mob::environment::breath::in_solid;
use crate::entity::mob::environment::exposure::{Freezing, melt_snow};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::contact::BlockContact;
use crate::registry::block::BlockId;
use crate::registry::collision::Aabb;
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::world::rules::Difficulty;

/// What the last ticks did to a player, for what takes more than one.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub struct Exposure {
    /// Its feet at the last tick: thorns prick a body that moves.
    feet: Option<DVec3>,
    /// Ticks it has been frozen through.
    frozen: u64,
    /// Ticks its eyes have been inside a block.
    walled: u64,
}

/// The blocks around one player that act on it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Touched {
    cactus: bool,
    wither_rose: bool,
    magma: bool,
}

/// System (exclusive, after the damage of fire and lava): every player's tick
/// in the blocks it is in.
pub fn expose_players(
    world: &mut World,
    players: &mut LivingPlayers,
    mut due: Local<Vec<(Entity, DVec3)>>,
) {
    due.extend(
        players
            .iter(world)
            .map(|(player, position)| (player, position.0)),
    );
    if due.is_empty() {
        return;
    }
    super::actor_data::enter_player_tick(world);
    for (player, eyes) in due.drain(..) {
        expose(world, player, eyes - DVec3::Y * PLAYER_EYE_HEIGHT);
    }
    super::actor_data::leave_player_tick(world);
}

fn expose(world: &mut World, player: Entity, feet: DVec3) {
    let mut seen = world.get::<Exposure>(player).copied().unwrap_or_default();
    let moved = seen.feet.map_or(DVec3::ZERO, |before| feet - before);
    seen.feet = Some(feet);
    let (body, eyes) = body(world, player, feet);
    let (contact, touched) = if hurtable(world, player) {
        (
            BlockContact::of(&*world, body),
            touched(world, player, body, feet),
        )
    } else {
        Default::default()
    };

    if contact.powder_snow && world.entity_mut(player).take::<Burning>().is_some() {
        let builds = matches!(
            world.get::<GameMode>(player),
            Some(GameMode::Survival | GameMode::Creative)
        ) && may(world, player, Ability::Build);
        melt_snow(world, feet, |world, pos| {
            builds && crate::server::game::nature::zones::may_change(world, player, pos)
        });
    }
    let frozen = freeze(world, player, contact.powder_snow);
    seen.frozen = if frozen { seen.frozen + 1 } else { 0 };
    let inside = eyes.is_some_and(|eyes| {
        hurtable(world, player)
            && world
                .block_at(eyes.floor().as_ivec3())
                .is_some_and(|state| opaque(world, state) && in_solid(world, eyes, state))
    });
    seen.walled = if inside { seen.walled + 1 } else { 0 };
    world.entity_mut(player).insert(seen);

    use ActorDamageCause as Cause;
    let hits = [
        (
            frozen && seen.frozen.is_multiple_of(FREEZE_DAMAGE_INTERVAL),
            FREEZE_DAMAGE,
            Cause::Freezing,
        ),
        (contact.pricks(moved), SWEET_BERRY_DAMAGE, Cause::Contact),
        (touched.cactus, CACTUS_DAMAGE, Cause::Contact),
        (touched.magma, MAGMA_DAMAGE, Cause::Magma),
        (
            inside
                && seen
                    .walled
                    .checked_sub(WALL_FIRST_HURT)
                    .is_some_and(|since| since.is_multiple_of(WALL_HURT_INTERVAL)),
            SUFFOCATION_DAMAGE,
            Cause::Suffocation,
        ),
    ];
    for (_, damage, cause) in hits.into_iter().filter(|(lands, ..)| *lands) {
        if hurtable(world, player) {
            hurt_player(world, player, &environment_hit(damage, cause));
        }
    }
    if touched.wither_rose && hurtable(world, player) {
        wither(world, player);
    }
}

/// `player`'s box and its eyes; no eyes for a sleeper, whose box says nothing
/// about where it lies.
fn body(world: &World, player: Entity, feet: DVec3) -> (Aabb, Option<DVec3>) {
    let standing = unastar_rules::movement::Pose::Standing.height();
    let (width, height, low) = world
        .get::<PlayerActorData>(player)
        .map_or((unastar_rules::movement::WIDTH, standing, false), |data| {
            (data.sent().width, data.sent().height, data.lies_low())
        });
    let (height, over_the_eyes) = (f64::from(height), f64::from(standing) - PLAYER_EYE_HEIGHT);
    let eye = if low {
        LOW_EYE_HEIGHT
    } else {
        height - over_the_eyes
    };
    let asleep = world.get::<Sleeping>(player).is_some();
    (
        Aabb::from_feet(feet, f64::from(width), height),
        (!asleep).then_some(feet + DVec3::Y * eye),
    )
}

/// Whether the block hides what is in it; nobody suffocates in glass or leaves.
fn opaque(world: &World, state: u32) -> bool {
    world
        .registry()
        .get_by_runtime_id(state)
        .is_some_and(|entry| !entry.is_transparent)
}

fn touched(world: &World, player: Entity, body: Aabb, feet: DVec3) -> Touched {
    let block = |pos| {
        world
            .block_at(pos)
            .and_then(|state| world.registry().block_id(state))
    };
    let mut touched = Touched::default();
    let inset = DVec3::splat(STANDING_DEPTH);
    let (min, max) = (
        (body.min + inset).floor().as_ivec3(),
        (body.max - inset).floor().as_ivec3(),
    );
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                match block(glam::IVec3::new(x, y, z)) {
                    Some(BlockId::CACTUS) => touched.cactus = true,
                    Some(BlockId::WITHER_ROSE) => touched.wither_rose = true,
                    _ => {}
                }
            }
        }
    }
    let below = (feet - DVec3::Y * STANDING_DEPTH).floor().as_ivec3();
    let on_top = (feet.y - f64::from(below.y + 1)).abs() <= STANDING_DEPTH;
    // A cactus is 15/16 high, so who stands on it is in its block.
    touched.magma = on_top
        && block(below) == Some(BlockId::MAGMA)
        && !world
            .get::<PlayerState>(player)
            .is_some_and(|state| state.sneaking)
        && world
            .get::<ArmourInventory>(player)
            .is_none_or(|armour| armour.boots().enchantment_level(Enchantment::FrostWalker) == 0);
    touched
}

/// A tick in powder snow or out of it; whether the player is frozen through.
fn freeze(world: &mut World, player: Entity, in_snow: bool) -> bool {
    let warm = world.get::<ArmourInventory>(player).is_some_and(|armour| {
        armour.slots().iter().any(|piece| {
            piece
                .item()
                .is_some_and(|item| item.has_tag(FREEZE_PROOF_ARMOUR_TAG))
        })
    });
    let cold = world.get::<Freezing>(player).map_or(0.0, |cold| cold.0);
    let freezes = in_snow && !warm;
    let next = if freezes {
        (cold + FREEZE_PER_TICK).min(1.0)
    } else {
        (cold - THAW_PER_TICK).max(0.0)
    };
    if next == 0.0 {
        if cold > 0.0 {
            world.entity_mut(player).remove::<Freezing>();
        }
    } else if next != cold {
        world.entity_mut(player).insert(Freezing(next));
    }
    freezes && next >= 1.0
}

/// Wither I from a wither rose, given again once half of it is over.
pub(crate) fn wither(world: &mut World, actor: Entity) {
    let peaceful = world.get_resource::<Difficulty>() == Some(&Difficulty::Peaceful);
    let lasts = world
        .get::<Effects>(actor)
        .and_then(|effects| effects.get(EffectType::WITHER))
        .is_some_and(|effect| effect.infinite || effect.duration_ticks > WITHER_ROSE_TICKS / 2);
    if !peaceful && !lasts {
        let effect = ActiveEffect::new(0, WITHER_ROSE_TICKS);
        effects::give(world, actor, EffectType::WITHER, effect);
    }
}
