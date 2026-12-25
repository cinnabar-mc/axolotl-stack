//! The parrot imitates mobs around it.
//!
//! Now and then a parrot picks one of the mobs within [`HEARING`] blocks that
//! it can imitate, and makes the sound: the game's level sounds name one,
//! `imitate.<actor>`, for every actor a parrot imitates (also the neutral
//! enderman, polar bear, wolf and zombified piglin), so the list is theirs.
//!
//! Provisional: how often is Java Edition's, how far is the Minecraft Wiki's
//! for both editions; no capture has a parrot making a sound. The client plays
//! the parrot's own sounds.

use bevy_ecs::prelude::*;
use rand::Rng;
use rand::seq::SliceRandom;
use unastar_data::actor_components::body::LevelSoundEvent;
use unastar_data::actor_identifiers::ActorType;

use crate::entity::EntityRandom;
use crate::entity::components::Position;
use crate::entity::mob::MobKind;
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::mob::state::Dead;

/// How far a parrot hears what it imitates, on each axis.
const HEARING: f64 = 20.0;
/// The chance a tick that a parrot listens.
const LISTENS: f64 = 1.0 / 800.0;

/// The mob's class imitates others; it has it from its spawn on.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Imitates;

/// The sound of a parrot that imitates `actor`, if there is one.
fn imitated(actor: ActorType) -> Option<&'static str> {
    let name = match actor {
        // The sounds use their older names.
        ActorType::Vindicator => "vindication_illager",
        ActorType::ZombieVillagerV2 => "zombie_villager",
        _ => actor.name().strip_prefix("minecraft:")?,
    };
    LevelSoundEvent::known_name(&format!("imitate.{name}"))
}

type LivingParrots = QueryState<(Entity, &'static Position), (With<Imitates>, Without<Dead>)>;

/// System (exclusive, `EntityLogicSet`): the parrots that listen this tick
/// imitate what they hear. Looks at the other mobs only for those.
pub fn imitate(
    world: &mut World,
    parrots: &mut LivingParrots,
    mobs: &mut QueryState<(&MobKind, &Position), Without<Dead>>,
    mut listening: Local<Vec<(Entity, Position)>>,
) {
    let count = parrots.iter(world).count();
    if count == 0 {
        return;
    }
    let hears: Vec<bool> = {
        let random = &mut world.resource_mut::<EntityRandom>().0;
        (0..count).map(|_| random.gen_bool(LISTENS)).collect()
    };
    listening.extend(
        parrots
            .iter(world)
            .zip(hears)
            .filter(|(_, hears)| *hears)
            .map(|((parrot, position), _)| (parrot, *position)),
    );
    for (parrot, ear) in listening.drain(..) {
        let sounds: Vec<&'static str> = mobs
            .iter(world)
            .filter(|(_, position)| (position.0 - ear.0).abs().max_element() <= HEARING)
            .filter_map(|(kind, _)| imitated(kind.0.actor_type?))
            .collect();
        let random = &mut world.resource_mut::<EntityRandom>().0;
        let Some(sound) = sounds.choose(random).copied() else {
            continue;
        };
        if let Some(centre) = body_centre(world, parrot) {
            play_level_sound(world, Some(parrot), centre, sound, -1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hostile and neutral mobs have a sound, also under their newer names;
    /// animals and the parrot itself have none.
    #[test]
    fn the_games_sounds_say_whom_a_parrot_imitates() {
        assert_eq!(imitated(ActorType::Creeper), Some("imitate.creeper"));
        assert_eq!(imitated(ActorType::Wolf), Some("imitate.wolf"));
        assert_eq!(
            imitated(ActorType::Vindicator),
            Some("imitate.vindication_illager")
        );
        assert_eq!(
            imitated(ActorType::ZombieVillagerV2),
            Some("imitate.zombie_villager")
        );
        for silent in [ActorType::Cow, ActorType::Parrot, ActorType::Player] {
            assert_eq!(imitated(silent), None);
        }
    }
}
