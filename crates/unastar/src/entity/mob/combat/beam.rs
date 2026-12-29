//! What the guardians do to others (`mob::ai::guardian` decides when): the
//! beam's sound and damage, the spikes, and the elder's curse.
//!
//! Provisional, none of it is captured:
//!
//! - The beam hurts twice at once, as Java Edition's does: with its magic
//!   damage, which armour does not stop, and with the mob's attack damage plus
//!   that magic, as the published description of `magic_damage` has it. The
//!   second falls into the hurt window of the first, so only what it exceeds
//!   it by counts. With the attack damage of 1.26.51 that made the Minecraft Wiki's
//!   4, 6 and 9 health for a guardian and 5, 8 and 12 for an elder. The
//!   definitions of 1.26.70 have 6 and 8 for it, no longer 5: 4.5, 7 and 10.5, and
//!   6.5, 11 and 16.5. Whether 1.26.71 still adds the magic is to be measured:
//!   without it the wiki's numbers would stand.
//! - A guardian that is not swimming has its spikes out: whoever hits it by
//!   hand is hurt by [`SPIKES_DAMAGE`]. It shows `MOVING` while they lie flat.
//! - The curse is Mining Fatigue III for five minutes. The player's client is
//!   told with `ActorEvent` guardian mining fatigue about the player itself,
//!   from which it is to draw the ghost and play the sound.

use bevy_ecs::prelude::*;
use jolyne::valentine::types::{ActorRuntimeId, EnumsActorEvent};
use jolyne::valentine::{ActorEventPacket, McpePacket, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::enchant::{WeaponHit, deal};
use super::{Hit, melee, send_actor_event};
use crate::entity::components::{ActiveEffect, EffectType, PlayerSession, Position};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::effects::{Given, give};
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::wire_actor_id;
use crate::entity::mob::components::{AttackConfig, GuardianAttackGoal, KnockbackPower};
use crate::entity::mob::constants::{CURSE_LEVEL, CURSE_TICKS, SPIKES_DAMAGE};
use crate::entity::mob::native::GuardianClass;
use crate::entity::mob::state::Dead;
use crate::world::rules::Difficulty;

/// What a guardian does to the world after its tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeamWork {
    /// Its beam is heard.
    Sound,
    /// Its beam hurts this actor.
    Hurt(Entity),
    /// It curses this player.
    Curse(Entity),
}

/// Carry out what `guardian` decided.
pub fn finish(world: &mut World, guardian: Entity, work: BeamWork) {
    if world.get::<Dead>(guardian).is_some() {
        return;
    }
    match work {
        BeamWork::Sound => {
            send_actor_event(world, guardian, EnumsActorEvent::GuardianAttackSound, 0);
        }
        BeamWork::Hurt(target) => hurt(world, guardian, target),
        BeamWork::Curse(player) => curse(world, player),
    }
}

fn class_of(world: &World, mob: Entity) -> Option<GuardianClass> {
    world.get::<MobKind>(mob)?.0.native.guardian
}

fn hurt(world: &mut World, guardian: Entity, target: Entity) {
    let (Some(class), Some(goal), Some(attack), Some(feet)) = (
        class_of(world, guardian),
        world.get::<GuardianAttackGoal>(guardian).copied(),
        world.get::<AttackConfig>(guardian).cloned(),
        world.get::<Position>(guardian).map(|position| position.0),
    ) else {
        return;
    };
    let hard = world.get_resource::<Difficulty>() == Some(&Difficulty::Hard);
    let elder = if class.elder {
        goal.elder_extra_damage
    } else {
        0.0
    };
    let magic = goal.magic_damage + elder;
    let blow = melee::attack_damage(world, guardian, &attack, target) + magic;
    let hit = |damage, cause, knockback_from| Hit {
        damage,
        cause,
        attacker: Some(guardian),
        by_player: false,
        knockback_from,
        knockback_power: KnockbackPower::DEFAULT,
    };
    let piercing = magic + if hard { goal.hard_extra_damage } else { 0.0 };
    for hit in [
        hit(piercing, ActorDamageCause::Magic, None),
        hit(blow, ActorDamageCause::EntityAttack, Some(feet)),
    ] {
        // The first may have killed it, and with it despawned a mob.
        if world.get_entity(target).is_ok() {
            deal(world, target, hit, WeaponHit::default());
        }
    }
}

/// `hit` landed on `mob`: a guardian that is not swimming hurts the hand that
/// hit it. Its own damage is of the cause thorns, which nothing answers.
pub fn spikes(world: &mut World, mob: Entity, hit: &Hit) {
    if class_of(world, mob).is_none()
        || world
            .get::<ActorFlags>(mob)
            .is_some_and(|flags| flags.get(actor_flags::MOVING).unwrap_or(false))
    {
        return;
    }
    let by_hand = matches!(
        hit.cause,
        ActorDamageCause::EntityAttack | ActorDamageCause::MaceSmash | ActorDamageCause::RamAttack
    );
    let Some(attacker) = hit
        .attacker
        .filter(|&attacker| by_hand && attacker != mob && world.get_entity(attacker).is_ok())
    else {
        return;
    };
    let from = world.get::<Position>(mob).map(|position| position.0);
    deal(
        world,
        attacker,
        Hit {
            damage: SPIKES_DAMAGE,
            cause: ActorDamageCause::Thorns,
            attacker: Some(mob),
            by_player: false,
            knockback_from: from,
            knockback_power: KnockbackPower::DEFAULT,
        },
        WeaponHit::default(),
    );
}

fn curse(world: &mut World, player: Entity) {
    let fatigue = ActiveEffect::new(CURSE_LEVEL, CURSE_TICKS);
    let given = give(world, player, EffectType::MINING_FATIGUE, fatigue);
    if !matches!(given, Some(Given::Added | Given::Replaced)) {
        return;
    }
    let packet = McpePacket::from(ActorEventPacket {
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: wire_actor_id(world, player) as u64,
        },
        event_id: EnumsActorEvent::GuardianMiningFatigue,
        data: 0,
        fire_at_position: None,
    });
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(packet);
    }
}
