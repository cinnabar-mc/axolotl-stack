//! Fuses (`minecraft:explode`, compiled in `mob::components::explode`).
//!
//! While a fuse burns the actor's `IGNITED` flag is set and its `FUSE_TIME`
//! counts down to 0, one burn in each of the actor's ticks (none in the tick
//! it spawned); on the next burn the actor explodes (a sixteenth of its
//! height above its feet, `server::game::explosion`; a creeper at its feet)
//! and is removed without dying. A creeper lit at tick t explodes at t + 30,
//! a TNT primed at tick t at t + 81 ([`Fuse`]).

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_data_i_ds as ids;
use jolyne::valentine::actor_flags;
use unastar_data::actor_identifiers::ActorType;

use crate::entity::components::{PhysicsBody, Player, Position};
use crate::entity::definition::components::RawCollisionBox;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::components::explode::{Explode, Fuse};
use crate::entity::mob::net::network::MobNetState;
use crate::entity::mob::state::Dead;
use crate::entity::projectile::{ProjectileFlight, doer};
use crate::server::game::explosion::{
    Blast, BlastSource, CREEPER_DAMAGE_HEIGHT, Igniter, PRIMED_TNT, blast_centre, damage_centre,
    explode, in_water,
};
use crate::server::game::nature::zones::Doer;

/// A creeper is in water while this height over its feet is in a water block: one that
/// bobs hurts and breaks nothing until its feet are 0.65 up the top block of the water
/// (BDS 1.26.71, `monster_creepers`: harmless in 91 of 96 explosions with the feet at
/// most 0.64 up it, and it hurt in the 5 from 0.67 on).
pub(crate) const CREEPER_WET_HEIGHT: DVec3 = DVec3::new(0.0, 0.35, 0.0);

/// A lit fuse's actor, whether it is dead, and its spawn-tick state.
type FuseQuery = (
    Entity,
    &'static Fuse,
    Has<Dead>,
    Option<&'static MobNetState>,
);

/// System (exclusive, `EntityLogicSet`): burn the lit fuses down and
/// explode the actors whose fuse ran out.
pub fn tick_fuses(
    world: &mut World,
    fuses: &mut QueryState<FuseQuery, With<MobKind>>,
    mut burning: Local<Vec<(Entity, Fuse, bool)>>,
) {
    burning.extend(
        fuses
            .iter(world)
            // An actor spawned this tick (its spawn sync not sent yet) has
            // no tick of its own until the next.
            .filter(|(_, _, _, net)| !net.is_some_and(MobNetState::in_spawn_tick))
            .map(|(entity, fuse, dead, _)| (entity, *fuse, dead)),
    );
    for (entity, fuse, dead) in burning.drain(..) {
        let Ok(mut actor) = world.get_entity_mut(entity) else {
            continue;
        };
        set_flag(&mut actor, actor_flags::IGNITED, true);
        let Some(remaining) = fuse.remaining.checked_sub(1) else {
            if !dead {
                explode_actor(world, entity);
            }
            continue;
        };
        actor.insert(Fuse { remaining });
        if let Some(mut metadata) = actor.get_mut::<EntityMetadata>() {
            metadata.set_int(ids::FUSE_TIME, i32::try_from(remaining).unwrap_or(i32::MAX));
        }
    }
}

/// Explode `actor` with its `minecraft:explode` and remove it.
pub(crate) fn explode_actor(world: &mut World, actor: Entity) {
    let at_feet = world
        .get::<MobKind>(actor)
        .is_some_and(|kind| kind.0.native.explodes_at_feet);
    // So does a crystal, whose distances are measured from its middle all the same
    // (BDS 1.26.51: the place its explosion is sent with, and what dragons lost to
    // it, `entity/dragon/testdata/bds-1.26.51-crystal-loss.json`).
    let crystal = world
        .get::<MobKind>(actor)
        .is_some_and(|kind| kind.0.actor_type == Some(ActorType::EnderCrystal));
    // A projectile has no physics body, only its collision box.
    let height = world
        .get::<PhysicsBody>(actor)
        .map(|body| body.height)
        .or_else(|| {
            Some(f64::from(
                world.get::<RawCollisionBox>(actor)?.height.max(0.0),
            ))
        });
    let (Some(config), Some(feet), Some(height)) = (
        world
            .get::<Explode>(actor)
            .map(|explode| explode.config.clone()),
        world.get::<Position>(actor).map(|position| position.0),
        height,
    ) else {
        return;
    };
    let rules = world
        .get_resource::<crate::world::rules::GameRules>()
        .cloned()
        .unwrap_or_default();
    let tnt = world
        .get::<MobKind>(actor)
        .is_some_and(|kind| matches!(kind.0.actor_type, Some(PRIMED_TNT | ActorType::TntMinecart)));
    // A TNT keeps every drop unless `tntExplosionDropDecay` is on; every
    // other explosion keeps one in its power. A TNT minecart does as TNT
    // (provisional: the rule's published text).
    let drop_chance = if tnt && !rules.tnt_explosion_drop_decay {
        1.0
    } else {
        Blast::decayed_drops(config.power)
    };
    let source = BlastSource {
        entity: actor,
        feet,
        in_water: in_water(
            world,
            if at_feet {
                feet + CREEPER_WET_HEIGHT
            } else {
                feet
            },
        ),
        // The player who hit a fireball back answers for its explosion.
        igniter: world
            .get::<Igniter>(actor)
            .map(|igniter| igniter.0)
            .or_else(|| {
                let owner = world.get::<ProjectileFlight>(actor)?.owner?;
                world.get::<Player>(owner).map(|_| owner)
            }),
    };
    let griefing = rules.mob_griefing;
    // A fireball a player hit back who is gone by now changes no block: nobody can tell
    // what that player might.
    let spares_blocks =
        world.get::<ProjectileFlight>(actor).is_some() && doer(world, actor) == Doer::Player(None);
    let blast = Blast {
        centre: if at_feet || crystal {
            feet
        } else {
            blast_centre(feet, height)
        },
        damage_centre: if at_feet {
            feet + DVec3::Y * CREEPER_DAMAGE_HEIGHT
        } else {
            damage_centre(feet, height)
        },
        power: config.power,
        source: Some(source),
        breaks_blocks: !spares_blocks
            && config.breaks_blocks
            && (!config.destroy_affected_by_griefing || griefing),
        causes_fire: !spares_blocks
            && config.causes_fire
            && (!config.fire_affected_by_griefing || griefing),
        max_resistance: config.max_resistance,
        damage_scaling: config.damage_scaling,
        knockback_scaling: config.knockback_scaling,
        drop_chance,
        sound: config.sound.clone(),
    };
    // It is there while it hurts: a player it kills is told what blew it up.
    explode(world, &blast);
    world.despawn(actor);
}
