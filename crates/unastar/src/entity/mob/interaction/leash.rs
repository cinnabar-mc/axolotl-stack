//! What players do with leads (the leads themselves are `mob::leash`).
//!
//! On a mob, the first that applies:
//!
//! 1. sneaking while leading other mobs: they are tied to this one, when it
//!    has `minecraft:leashable_to`;
//! 2. shears: every lead to and from the mob that can be cut comes off, and
//!    the shears wear by one;
//! 3. any interaction with a mob the player leads takes its lead off;
//! 4. a lead: the mob is led by the player and the lead is used up. A mob
//!    another holder has is only taken over when it `can_be_stolen`.
//!
//! A click on a fence ties every mob the player leads to the fence's leash
//! knot; without one led the click goes on. Using a knot does the same;
//! without a mob led, or hit, the knot breaks.
//!
//! Measured on BDS 1.26.51 (`mob/testdata/bds-1.26.51-lead-name-tag.jsonl`):
//! the lead on a mob (4) with its interaction event, arm swing and sound, and
//! the lead on a fence with and without a mob led. The rest follows the
//! published component documentation and, for the order and the sneaking,
//! Java Edition 1.21, which gained the same leads.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use jolyne::valentine::types::{
    EnumsLegacyTelemetryEventPacketPayloadType, EnumsMinecraftEventingInteractionType,
    LegacyTelemetryEventPacketEventData, LegacyTelemetryEventPacketPayloadInteraction,
};

use super::interact::{swing_arm, use_held_item, within_reach};
use crate::entity::components::{GameMode, PlayerState, RuntimeId};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{LeashableConfig, LeashableToConfig};
use crate::entity::mob::leash::{self, LEAD, Leashed, attach, hand_over, held_by, knot, release};
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::systems::BlockSource;
use crate::item::ItemStack;
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::server::game::telemetry;

/// The item that cuts leads.
const SHEARS: &str = "minecraft:shears";

/// Wear of the shears that cut leads.
const CUT_WEAR: i32 = 1;

/// Run a player's interaction with `target` against its leads. Whether that
/// is all the interaction does.
pub(super) fn interact(
    world: &mut World,
    player: Entity,
    target: Entity,
    held: Option<&ItemStack>,
) -> bool {
    let sneaking = world
        .get::<PlayerState>(player)
        .is_some_and(|state| state.sneaking);
    if sneaking
        && world.get::<LeashableToConfig>(target).is_some()
        && hand_over(world, player, target)
    {
        return true;
    }
    if held.is_some_and(|held| held.item_id() == SHEARS) && cut(world, target) {
        crate::server::game::durability::wear_held(world, player, CUT_WEAR);
        return true;
    }
    let lead = world.get::<Leashed>(target).copied();
    if lead.is_some_and(|lead| lead.holder == Some(player)) {
        unleash_sound(world, target);
        release(world, target, Some(player));
        return true;
    }
    held.is_some_and(|held| held.item_id() == LEAD)
        && use_lead(world, player, target, lead.is_some())
}

/// A lead used on `target`: whether the player leads it now.
fn use_lead(world: &mut World, player: Entity, target: Entity, taken: bool) -> bool {
    if leash::lead_rules(world, target, player).is_none() {
        return false;
    }
    if taken {
        if !world
            .get::<LeashableConfig>(target)
            .is_some_and(|config| config.can_be_stolen)
        {
            return false;
        }
        // The lead it was on drops.
        release(world, target, None);
    }
    if !attach(world, target, player) {
        return false;
    }
    interaction_event(
        world,
        player,
        target,
        EnumsMinecraftEventingInteractionType::Leashing,
    );
    swing_arm(world, player, "interact");
    if let Some(centre) = body_centre(world, target) {
        play_level_sound(world, None, centre, "lead.leash", -1);
    }
    use_held_item(world, player, None);
    true
}

/// A player takes `mob` off its lead or cuts it. Provisional: the pack has the
/// sound; that BDS plays it for both, from the middle of the mob as when a lead is
/// put on, is not measured.
fn unleash_sound(world: &World, mob: Entity) {
    if let Some(centre) = body_centre(world, mob) {
        play_level_sound(world, None, centre, "lead.unleash", -1);
    }
}

/// Cut the leads to and from `target`. Whether there was one to cut.
fn cut(world: &mut World, target: Entity) -> bool {
    let mut leashed = held_by(world, target);
    if world.get::<Leashed>(target).is_some() {
        leashed.push(target);
    }
    leashed.retain(|&mob| {
        world
            .get::<LeashableConfig>(mob)
            .is_some_and(|config| config.can_be_cut)
    });
    for &mob in &leashed {
        unleash_sound(world, mob);
        release(world, mob, None);
    }
    !leashed.is_empty()
}

/// A click on the block at `block`, which the player can reach: when it is a
/// fence, tie the mobs the player leads to it. `Some(false)`, "the click did
/// something and needs no block correction", when it did.
pub(crate) fn use_fence(world: &mut World, player: Entity, block: IVec3) -> Option<bool> {
    let state = world.block_at(block)?;
    if !knot::is_fence(world.registry(), state) || held_by(world, player).is_empty() {
        return None;
    }
    let (knot, fresh) = match knot::at(world, block) {
        Some(knot) => (knot, false),
        None => (knot::tie(world, block), true),
    };
    if !hand_over(world, player, knot) {
        // Every mob it leads is out of a lead's reach of the fence.
        if fresh {
            world.despawn(knot);
        }
        return None;
    }
    let centre = block.as_dvec3() + DVec3::splat(0.5);
    play_level_sound(world, None, centre, "leashknot.place", -1);
    Some(false)
}

/// A player uses (`hit`: attacks) a leash knot.
pub(super) fn use_knot(world: &mut World, player: Entity, knot: Entity, hit: bool) {
    let ability = if hit {
        Ability::AttackMobs
    } else {
        Ability::DoorsAndSwitches
    };
    if world
        .get::<GameMode>(player)
        .is_none_or(|mode| *mode == GameMode::Spectator)
        || !may(world, player, ability)
        || !within_reach(world, player, knot)
    {
        return;
    }
    if hit || !hand_over(world, player, knot) {
        leash::knot::break_knot(world, knot);
    }
}

/// Tell `player` that it interacted with `target` in the way of `kind`: the
/// actor's id and type, its variant and its colour (BDS 1.26.51 sent 0 for
/// both with a cow).
pub(super) fn interaction_event(
    world: &World,
    player: Entity,
    target: Entity,
    kind: EnumsMinecraftEventingInteractionType,
) {
    let (Some(target_id), Some(mob)) =
        (world.get::<RuntimeId>(target), world.get::<MobKind>(target))
    else {
        return;
    };
    let actor_type = unastar_data::actor_identifiers::vanilla()
        .iter()
        .find(|row| row.id == *mob.0.identifier)
        .map_or(0, |row| row.rid as i32);
    let variant = world
        .get::<EntityMetadata>(target)
        .and_then(|metadata| appearance_id(metadata, ids::VARIANT))
        .unwrap_or(0);
    telemetry::send(
        world,
        player,
        EnumsLegacyTelemetryEventPacketPayloadType::Interaction,
        LegacyTelemetryEventPacketEventData::Interaction(
            LegacyTelemetryEventPacketPayloadInteraction {
                interacted_entity_id: target_id.0,
                interaction_type: kind,
                interaction_actor_type: actor_type,
                interaction_actor_variant: variant,
                interaction_actor_color: crate::entity::mob::components::color::color_of(
                    world, target,
                )
                .unwrap_or(0),
            },
        ),
    );
}
