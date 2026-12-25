//! What a mob's charge does to what it hits (`mob::ai::ram`), after the AI
//! tick that decided it.
//!
//! - **A target** takes the mob's `minecraft:attack` damage with cause
//!   `ram_attack` (2 from an adult goat, BDS 1.26.51) and is thrown along
//!   the charge at [`RAM_KNOCKBACK_SPEED`] times the authored
//!   `knockback_force`, less for a baby's ram, and 0.4 up, the lift of any
//!   hit (measured). The authored `knockback_height` is not used: what it
//!   scales is not known.
//! - **A wall** of one of the [`HORN_BREAKING_BLOCKS`], at the mob's feet or
//!   one above, snaps a horn off an adult goat that has one left: the
//!   `GOAT_HORN_COUNT` actor data drops by one and a goat horn falls. The
//!   blocks and the horn's kinds are provisional (Java Edition).

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use rand::Rng;
use unastar_data::actor_components::body::ActorDamageCause;

use super::melee::attack_damage;
use super::{Hit, hurt_mob};
use crate::ecs::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{Player, Position};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{AttackConfig, KnockbackPower, RamAttackGoal};
use crate::entity::mob::constants::{
    GOAT_HORN_DATA, HORN_BREAK_SOUND, HORN_BREAKING_BLOCKS, KNOCKBACK_HORIZONTAL,
    RAM_KNOCKBACK_SPEED, SCREAMING_GOAT_HORN_DATA, SCREAMING_GOAT_VARIANT,
};
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::mob::state::{Dead, LastAttack};
use crate::entity::player_life::hurt_player;
use crate::entity::systems::BlockSource;

/// The item a rammed block snaps off a goat.
const GOAT_HORN: &str = "minecraft:goat_horn";

/// What a charge ran into.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RamWork {
    Hit(Entity),
    /// A wall across this horizontal direction.
    Wall(DVec3),
}

/// Do what `mob`'s charge did.
pub fn finish(world: &mut World, mob: Entity, work: RamWork) {
    if world.get::<Dead>(mob).is_some() {
        return;
    }
    let Some(goal) = world.get::<RamAttackGoal>(mob).cloned() else {
        return;
    };
    match work {
        RamWork::Hit(target) => hit(world, mob, target, &goal),
        RamWork::Wall(direction) => ram_wall(world, mob, direction, &goal),
    }
}

fn hit(world: &mut World, mob: Entity, target: Entity, goal: &RamAttackGoal) {
    let (Some(attack), Some(feet)) = (
        world.get::<AttackConfig>(mob).cloned(),
        world.get::<Position>(mob).map(|position| position.0),
    ) else {
        return;
    };
    play(world, mob, goal.impact_sound.as_deref());
    let force = if is_baby(world, mob) {
        goal.knockback_force * goal.baby_knockback_modifier
    } else {
        goal.knockback_force
    };
    let hit = Hit {
        damage: attack_damage(world, mob, &attack, target),
        cause: ActorDamageCause::RamAttack,
        attacker: Some(mob),
        by_player: false,
        knockback_from: Some(feet),
        knockback_power: KnockbackPower {
            horizontal: force * RAM_KNOCKBACK_SPEED / KNOCKBACK_HORIZONTAL,
            ..KnockbackPower::DEFAULT
        },
    };
    let dealt = if world.get::<Player>(target).is_some() {
        hurt_player(world, target, &hit)
    } else {
        hurt_mob(world, target, hit)
    };
    if dealt > 0.0 {
        let tick = world.resource::<TickCounter>().current;
        world.entity_mut(mob).insert(LastAttack { tick, target });
    }
}

fn ram_wall(world: &mut World, mob: Entity, direction: DVec3, goal: &RamAttackGoal) {
    let Some(feet) = world.get::<Position>(mob).map(|position| position.0) else {
        return;
    };
    let ahead = (feet + direction).floor().as_ivec3();
    let breaks = [ahead, ahead + glam::IVec3::Y].into_iter().any(|pos| {
        world
            .block_at(pos)
            .and_then(|state| world.registry().get_by_runtime_id(state))
            .is_some_and(|block| HORN_BREAKING_BLOCKS.contains(&block.string_id.as_str()))
    });
    if !breaks {
        return;
    }
    play(world, mob, goal.impact_sound.as_deref());
    drop_horn(world, mob, feet);
}

/// Snap a horn off an adult that has one.
fn drop_horn(world: &mut World, mob: Entity, feet: DVec3) {
    if is_baby(world, mob) {
        return;
    }
    let Some(metadata) = world.get::<EntityMetadata>(mob) else {
        return;
    };
    let Some(horns) = appearance_id(metadata, ids::GOAT_HORN_COUNT).filter(|&horns| horns > 0)
    else {
        return;
    };
    let kinds = if appearance_id(metadata, ids::VARIANT) == Some(SCREAMING_GOAT_VARIANT) {
        SCREAMING_GOAT_HORN_DATA
    } else {
        GOAT_HORN_DATA
    };
    let Some(horn) = crate::server::game::world_stack(world, GOAT_HORN, 1) else {
        tracing::warn!("the goat horn is not in the item registry");
        return;
    };
    let data = world.resource_mut::<EntityRandom>().0.gen_range(kinds);
    if let Some(mut metadata) = world.get_mut::<EntityMetadata>(mob) {
        metadata.set_int(ids::GOAT_HORN_COUNT, horns - 1);
    }
    play(world, mob, Some(HORN_BREAK_SOUND));
    crate::entity::mob::persistence::mark_exchanged(world, mob);
    crate::entity::spawn_item_drop(world, feet, horn.with_damage(data), None);
}

fn is_baby(world: &World, mob: Entity) -> bool {
    world
        .get::<ActorFlags>(mob)
        .is_some_and(|flags| flags.get(actor_flags::BABY).unwrap_or(false))
}

fn play(world: &World, mob: Entity, sound: Option<&str>) {
    if let (Some(sound), Some(centre)) = (sound, body_centre(world, mob)) {
        play_level_sound(world, Some(mob), centre, sound, -1);
    }
}
