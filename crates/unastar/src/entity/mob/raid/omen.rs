//! Bad Omen and Raid Omen, as the player's definition of this version has them.
//!
//! Its environment sensor gives a player with Bad Omen in a village the event
//! `minecraft:gain_raid_omen`: Raid Omen for 30 seconds in Bad Omen's place. When
//! that has run out the raid begins where the player is
//! (`minecraft:trigger_raid`); milk, death or `/effect clear` before that ends it.
//! Bad Omen itself comes from the ominous bottle a captain drops
//! (`server::game::item_use::food`); its level counts for nothing here, as the
//! definition gives Raid Omen none.
//!
//! The server does not run the player's definition, so the rule stands here; a
//! test compares it with the definition.

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::begin;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{ActiveEffect, EffectType, Effects, Player, Position, Rotation};
use crate::entity::mob::village::settlement::Villages;
use crate::server::game::telemetry::definition_event;

/// How long Raid Omen lasts.
pub const RAID_OMEN_TICKS: u32 = 600;

/// The ticks of Raid Omen a player had left a tick ago.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Looming(u32);

type Omens = (
    Entity,
    &'static Position,
    &'static Effects,
    Option<&'static Looming>,
);

/// What a player's omens do this tick.
#[derive(Debug, Clone, Copy)]
pub enum Turn {
    /// Bad Omen turns into Raid Omen.
    Looms,
    Left(u32),
    /// Raid Omen is gone; whether it ran out.
    Gone(bool),
}

/// System (exclusive, `EntityLogicSet`): omens turn, and raids begin.
pub fn tick_omens(
    world: &mut World,
    players: &mut QueryState<Omens, With<Player>>,
    mut due: Local<Vec<(Entity, DVec3, Turn)>>,
) {
    let (Some(bad), Some(raid)) = (
        EffectType::from_name("bad_omen"),
        EffectType::from_name("raid_omen"),
    ) else {
        return;
    };
    let villages = world.get_resource::<Villages>();
    due.extend(
        players
            .iter(world)
            .filter_map(|(player, eyes, effects, before)| {
                let feet = eyes.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
                let turn = match (effects.get(raid), before) {
                    (Some(omen), _) => Turn::Left(omen.duration_ticks),
                    (None, Some(before)) => Turn::Gone(before.0 <= 1),
                    (None, None) => {
                        let block = feet.floor().as_ivec3();
                        let there = effects.has(bad)
                            && villages.is_some_and(|villages| villages.at(block).is_some());
                        there.then_some(Turn::Looms)?
                    }
                };
                Some((player, feet, turn))
            }),
    );
    for (player, feet, turn) in due.drain(..) {
        match turn {
            Turn::Looms => {
                hear_omen(world, player, "apply_effect.bad_omen");
                definition_event(world, player, "minecraft:gain_raid_omen");
                crate::entity::effects::take(world, player, bad);
                let omen = ActiveEffect::new(0, RAID_OMEN_TICKS);
                if crate::entity::effects::give(world, player, raid, omen).is_some() {
                    crate::entity::effects::show_on_screen(world, player, raid);
                }
            }
            Turn::Left(ticks) => {
                if world.get::<Looming>(player).is_none() {
                    hear_omen(world, player, "apply_effect.raid_omen");
                    definition_event(world, player, "minecraft:clear_add_raid_omen");
                }
                world.entity_mut(player).insert(Looming(ticks));
            }
            Turn::Gone(ran_out) => {
                world.entity_mut(player).remove::<Looming>();
                if ran_out {
                    // BDS sends the second two ticks after the first.
                    definition_event(world, player, "minecraft:trigger_raid");
                    definition_event(world, player, "minecraft:remove_raid_trigger");
                    begin(world, feet.floor().as_ivec3());
                }
            }
        }
    }
}

/// The sound of an omen that comes over `player`: Bad Omen's when it turns, Raid
/// Omen's a tick later (Trial Omen's: `block_update::trial_spawner`). BDS 1.26.51 was recorded once: a fifth of a block below
/// the eyes and as far ahead of them.
pub(crate) fn hear_omen(world: &World, player: Entity, sound: &str) {
    let Some((eyes, rotation)) = world
        .get::<Position>(player)
        .zip(world.get::<Rotation>(player))
    else {
        return;
    };
    let yaw = f64::from(rotation.yaw).to_radians();
    let at = eyes.0 + DVec3::new(-yaw.sin(), -1.0, yaw.cos()) * 0.2;
    crate::entity::mob::net::sound::play_level_sound(world, Some(player), at, sound, -1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_players_definition_has_the_same_rule() {
        let player = unastar_data::actor_definitions::get("minecraft:player").unwrap();
        let sensor = &player.components["minecraft:environment_sensor"]["triggers"];
        assert_eq!(sensor["event"], "minecraft:gain_raid_omen");
        let tests = sensor["filters"]["all_of"].as_array().unwrap();
        let named = |index: usize| tests[index]["test"].as_str().unwrap();
        assert_eq!([named(0), named(1)], ["has_mob_effect", "is_in_village"]);
        assert_eq!(tests[0]["value"], "bad_omen");
        let effects =
            &player.component_groups["minecraft:add_raid_omen"]["minecraft:spell_effects"];
        assert_eq!(effects["remove_effects"], serde_json::json!(["bad_omen"]));
        let given = &effects["add_effects"][0];
        assert_eq!(given["effect"], "raid_omen");
        assert_eq!(
            given["duration"].as_u64(),
            Some(u64::from(RAID_OMEN_TICKS / 20))
        );
        assert!(given.get("amplifier").is_none());
    }
}
