//! Pets: who owns a tamed mob, whether it sits, and what its babies take
//! from their parents.
//!
//! [`PetOwner`] names the owner by the player's UUID, the one identity of a
//! player that outlives a session (decision 0082). [`refresh_owners`] looks
//! up once a tick which owners are in the world and mirrors the owner's
//! actor id into the `OWNER` actor data, -1 while the owner is away (as the
//! BDS 1.26.51 summons of the wolf and the cat carry it without an owner).
//! What taming changes besides the owner comes from the definition: the
//! `tame_event` swaps the wild component groups for the tamed ones, whose
//! `minecraft:is_tamed` sets the `TAMED` flag.
//!
//! The interactions are in `mob::interaction::pets`, the goals in
//! `mob::ai::{owner, beg}`.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use rand::Rng;
use unastar_data::recipes::{Ingredient, RecipeKind};
use uuid::Uuid;
use zuri_nbt::{NBTTag, tag};

use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{GameMode, Player, PlayerUuid};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai;
use crate::entity::mob::combat::Hit;
use crate::entity::mob::combat::death::Dying;
use crate::entity::mob::components::color::{ActorColor, color_of, set_color};
use crate::entity::mob::components::{
    BreedableConfig, OffspringConfig, PanicGoal, SelfEvent, SittableConfig,
};
use crate::entity::mob::constants::{
    DEATH_TICKS, DYE_ITEMS, LAST_HIT_BY_PLAYER_TICKS, PET_STANDS_WHEN_TAMED,
};
use crate::entity::mob::interaction::fire_self_event;
use crate::entity::mob::state::{Dead, LastAttack, Persistent};
use crate::server::game::types::RecipeRegistryResource;
use crate::world::scoreboard::PlayerUniqueId;

/// `OwnerNew` of an actor nobody owns.
pub(crate) const NOBODY: i64 = -1;

/// The player a tamed mob belongs to.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct PetOwner {
    /// `None` for a pet saved by BDS until the player with its
    /// [`Self::native_id`] is here.
    pub player: Option<Uuid>,
    /// The owner's [`PlayerUniqueId`], by which BDS knows it; kept whoever it is, so
    /// that a save returns it. -1: not known, as in our older worlds until the
    /// owner is here.
    pub native_id: i64,
    /// The owner's entity while the owner is in the world
    /// ([`refresh_owners`]).
    pub online: Option<Entity>,
}

/// The owner told the mob to sit.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Sitting;

/// Whether `mob` is tamed: its composition says so, or it was just born to a
/// pet.
pub fn is_tamed(world: &World, mob: Entity) -> bool {
    world.get::<PetOwner>(mob).is_some()
        || world
            .get::<ActorFlags>(mob)
            .is_some_and(|flags| flags.get(actor_flags::TAMED).unwrap_or(false))
}

/// Whether `player` owns `mob`.
pub fn owns(world: &World, player: Entity, mob: Entity) -> bool {
    world
        .get::<PetOwner>(mob)
        .and_then(|owner| owner.player)
        .is_some_and(|owner| {
            world
                .get::<PlayerUuid>(player)
                .is_some_and(|id| id.0 == owner)
        })
}

/// Whether both mobs belong to the same player.
pub fn same_owner(world: &World, a: Entity, b: Entity) -> bool {
    let owner = |mob| world.get::<PetOwner>(mob).and_then(|owner| owner.player);
    owner(a).is_some_and(|player| owner(b) == Some(player))
}

/// The owner of `mob` while it is in the world and not a spectator. A dead one
/// counts: on BDS 1.26.71 a pet walks and teleports to its owner's body.
pub fn present_owner(world: &World, mob: Entity) -> Option<Entity> {
    let owner = world.get::<PetOwner>(mob)?.online?;
    let player = world.get_entity(owner).ok()?;
    (player.contains::<Player>() && player.get::<GameMode>() != Some(&GameMode::Spectator))
        .then_some(owner)
}

/// The id BDS would know `player` by as the owner of a pet.
fn native_id(world: &World, player: Entity) -> i64 {
    world
        .get::<PlayerUniqueId>(player)
        .map_or(NOBODY, |id| id.0)
}

/// Give `mob` to `player`: it sits down (but [`PET_STANDS_WHEN_TAMED`]), never
/// despawns and fires its `tame_event`. A player without a UUID owns nothing.
pub fn tame(world: &mut World, mob: Entity, player: Entity, event: Option<&SelfEvent>) -> bool {
    let tamed = own(world, mob, player, event);
    let stands = world
        .get::<MobKind>(mob)
        .and_then(|kind| kind.0.actor_type)
        .is_some_and(|kind| PET_STANDS_WHEN_TAMED.contains(&kind));
    if tamed && stands {
        ai::drop_target(world, mob);
    } else if tamed {
        set_sitting(world, mob, true);
    }
    tamed
}

/// [`tame`] for a mob that does not sit down (a mount).
pub fn own(world: &mut World, mob: Entity, player: Entity, event: Option<&SelfEvent>) -> bool {
    let Some(uuid) = world.get::<PlayerUuid>(player).map(|id| id.0) else {
        return false;
    };
    let owner = PetOwner {
        player: Some(uuid),
        native_id: native_id(world, player),
        online: Some(player),
    };
    world.entity_mut(mob).insert((owner, Persistent));
    show_owner(world, mob, Some(player));
    if let Some(event) = event {
        fire_self_event(world, mob, event, Some(player));
    }
    true
}

/// Make `player` the one `mob` keeps to although it is not tamed, or nobody
/// (the allay and who gave it its item). A player without a UUID is nobody.
pub fn set_keeper(world: &mut World, mob: Entity, player: Option<Entity>) {
    let keeper = player.and_then(|player| {
        let uuid = world.get::<PlayerUuid>(player)?.0;
        Some(PetOwner {
            player: Some(uuid),
            native_id: native_id(world, player),
            online: Some(player),
        })
    });
    let mut entity = world.entity_mut(mob);
    match keeper {
        Some(keeper) => entity.insert(keeper),
        None => entity.remove::<PetOwner>(),
    };
    show_owner(world, mob, keeper.and(player));
}

/// Make `mob` sit down or stand up; a change shows in the `SITTING` flag and
/// fires the `minecraft:sittable` event.
pub fn set_sitting(world: &mut World, mob: Entity, sit: bool) {
    if world.get::<Sitting>(mob).is_some() == sit {
        return;
    }
    if sit {
        ai::drop_target(world, mob);
    }
    let mut entity = world.entity_mut(mob);
    if sit {
        entity.insert(Sitting);
    } else {
        entity.remove::<Sitting>();
    }
    ai::set_flag(&mut entity, actor_flags::SITTING, sit);
    let event = world.get::<SittableConfig>(mob).and_then(|config| {
        if sit {
            config.sit_event.clone()
        } else {
            config.stand_event.clone()
        }
    });
    if let Some(event) = event {
        fire_self_event(world, mob, &event, None);
    }
}

/// The `OWNER` actor data viewers receive: the owner's actor id, which the
/// owner's client compares with its own.
fn show_owner(world: &mut World, mob: Entity, owner: Option<Entity>) {
    let id = owner.map_or(NOBODY, |owner| ai::wire_actor_id(world, owner));
    if let Some(mut metadata) = world.get_mut::<EntityMetadata>(mob) {
        metadata.set_long(ids::OWNER, id);
    }
}

/// System (exclusive, `EntityLogicSet`): find the owners that joined or left
/// since the last tick. Visits only the pets, and the players once. A pet BDS saved
/// names its owner by the unique id alone, and one of an older world of ours by the
/// account alone: each gets the other here. The account goes first.
pub fn refresh_owners(
    world: &mut World,
    pets: &mut QueryState<(Entity, &PetOwner)>,
    players: &mut QueryState<(Entity, &PlayerUuid, Option<&PlayerUniqueId>), With<Player>>,
    mut online: Local<HashMap<Uuid, (Entity, i64)>>,
    mut by_id: Local<HashMap<i64, Uuid>>,
    mut changed: Local<Vec<(Entity, PetOwner)>>,
) {
    if pets.iter(world).next().is_none() {
        return;
    }
    online.clear();
    by_id.clear();
    for (player, uuid, id) in players.iter(world) {
        let id = id.map_or(NOBODY, |id| id.0);
        online.insert(uuid.0, (player, id));
        if id != NOBODY {
            by_id.insert(id, uuid.0);
        }
    }
    changed.extend(pets.iter(world).filter_map(|(pet, owner)| {
        let player = owner
            .player
            .or_else(|| by_id.get(&owner.native_id).copied());
        let here = player.and_then(|uuid| online.get(&uuid).copied());
        let now = PetOwner {
            player,
            native_id: here
                .map(|(_, id)| id)
                .filter(|id| *id != NOBODY)
                .unwrap_or(owner.native_id),
            online: here.map(|(player, _)| player),
        };
        (now != *owner).then_some((pet, now))
    }));
    for (pet, owner) in changed.drain(..) {
        if let Some(mut state) = world.get_mut::<PetOwner>(pet) {
            *state = owner;
        }
        show_owner(world, pet, owner.online);
    }
}

// ----- babies -----

/// The owner a baby of `a` and `b` gets (`inherit_tamed`): the first
/// parent's, else the second's.
pub(super) fn owner_for_baby(world: &World, a: Entity, b: Entity) -> Option<PetOwner> {
    world
        .get::<OffspringConfig>(a)
        .is_some_and(|config| config.inherit_tamed)
        .then(|| {
            [a, b]
                .into_iter()
                .find_map(|parent| world.get::<PetOwner>(parent).copied())
        })
        .flatten()
}

/// Give a mob that is being born to a pet the pet's owner.
pub(in crate::entity::mob) fn adopt(world: &mut World, baby: Entity, owner: PetOwner) {
    world.entity_mut(baby).insert((owner, Persistent));
    show_owner(world, baby, owner.online);
}

/// `combine_parent_colors`: a baby's colour is its parents' mixed, or one
/// parent's when no two dyes of theirs mix.
pub(super) fn inherit_colour(world: &mut World, [a, b]: [Entity; 2], baby: Entity) {
    let combine = world
        .get::<OffspringConfig>(a)
        .is_some_and(|config| config.combine_parent_colors);
    if combine && let (Some(first), Some(second)) = (color_of(world, a), color_of(world, b)) {
        let colour = mixed_colour(world, first, second).unwrap_or_else(|| {
            let first_wins = world.resource_mut::<EntityRandom>().0.gen_bool(0.5);
            if first_wins { first } else { second }
        });
        set_color(&mut world.entity_mut(baby), ActorColor(colour));
    }
}

/// The colour two dyes make together, from the vanilla shapeless recipes
/// (red and yellow dye make orange); the colour itself for two of a kind,
/// `None` when no recipe mixes them.
fn mixed_colour(world: &World, a: u8, b: u8) -> Option<u8> {
    if a == b {
        return Some(a);
    }
    let wanted = [
        *DYE_ITEMS.get(usize::from(a))?,
        *DYE_ITEMS.get(usize::from(b))?,
    ];
    let recipes = &world.get_resource::<RecipeRegistryResource>()?.0;
    recipes.recipes().iter().find_map(|recipe| {
        let RecipeKind::Shapeless {
            ingredients,
            results,
        } = &recipe.kind
        else {
            return None;
        };
        let [
            Ingredient::Item { name: x, .. },
            Ingredient::Item { name: y, .. },
        ] = &ingredients[..]
        else {
            return None;
        };
        if ![[x.as_str(), y.as_str()], [y.as_str(), x.as_str()]].contains(&wanted) {
            return None;
        }
        let [result] = &results[..] else { return None };
        DYE_ITEMS
            .iter()
            .position(|dye| *dye == result.name)
            .map(|index| index as u8)
    })
}

/// Whether sitting keeps `mob` from breeding (`allow_sitting` is false).
pub fn sits_out_breeding(world: &World, mob: Entity) -> bool {
    world.get::<Sitting>(mob).is_some()
        && !world
            .get::<BreedableConfig>(mob)
            .is_some_and(|config| config.allow_sitting)
}

// ----- the saved record -----

/// The tags of a pet's saved record. `OwnerNew` and `Sitting` are BDS's: a wolf
/// BDS 1.26.51 saved has the `UniqueID` of its owner's player record in the first.
/// `OwnerUUID` is ours, which BDS drops with its first save
/// (decision 0082).
const OWNER_ID: &str = "OwnerNew";
const OWNER_UUID: &str = "OwnerUUID";
const SITTING: &str = "Sitting";

/// The tags `mob` saves; none for a mob nobody owns.
pub fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let mut out = Vec::new();
    if let Some(owner) = world.get::<PetOwner>(mob) {
        out.push((OWNER_ID, NBTTag::Long(owner.native_id.into())));
        if let Some(uuid) = owner.player {
            out.push((OWNER_UUID, NBTTag::String(tag::String(uuid.to_string()))));
        }
    }
    if world.get::<Sitting>(mob).is_some() || ai::sit::sits_over_reload(world, mob) {
        out.push((SITTING, NBTTag::Byte(1u8.into())));
    }
    out
}

/// Why a pet's saved tags cannot be restored.
#[derive(Debug, thiserror::Error)]
pub enum PetDecodeError {
    #[error("actor {name} is not {kind}")]
    WrongType {
        name: &'static str,
        kind: &'static str,
    },
    #[error("actor OwnerUUID: {0}")]
    Uuid(#[from] uuid::Error),
}

/// Restore the saved owner and pose of `mob` from its actor compound. The
/// composition is already re-applied, so a tamed mob is tamed; the owner is
/// looked up by the next [`refresh_owners`].
pub fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), PetDecodeError> {
    let wrong = |name, kind| PetDecodeError::WrongType { name, kind };
    let native_id = match fields.get(OWNER_ID) {
        None => NOBODY,
        Some(NBTTag::Long(id)) => id.0,
        Some(_) => return Err(wrong(OWNER_ID, "a Long")),
    };
    let player = match fields.get(OWNER_UUID) {
        None => None,
        Some(NBTTag::String(text)) => Some(Uuid::parse_str(&text.0)?),
        Some(_) => return Err(wrong(OWNER_UUID, "a String")),
    };
    let sitting = match fields.get(SITTING) {
        None => false,
        Some(NBTTag::Byte(value)) => value.0 != 0,
        Some(_) => return Err(wrong(SITTING, "a Byte")),
    };
    if player.is_some() || native_id != NOBODY {
        world.entity_mut(mob).insert(PetOwner {
            player,
            native_id,
            online: None,
        });
    }
    if sitting && world.get::<SittableConfig>(mob).is_some() {
        // The pose is restored, not taken up: no `sit_event`.
        let mut entity = world.entity_mut(mob);
        entity.insert(Sitting);
        ai::set_flag(&mut entity, actor_flags::SITTING, true);
    } else if sitting && ai::sit::resumes_sitting(world, mob) {
        ai::set_flag(&mut world.entity_mut(mob), actor_flags::SITTING, true);
    }
    Ok(())
}

/// Whether `hit` sends `mob` into a panic (`behavior.panic`).
fn panics(world: &World, mob: Entity, hit: &Hit) -> bool {
    world.get::<PanicGoal>(mob).is_some_and(|goal| {
        let by_mob = hit.attacker.is_some();
        let listed = goal
            .damage_sources
            .as_ref()
            .is_none_or(|causes| causes.contains(&hit.cause));
        if by_mob {
            !goal.ignore_mob_damage
        } else {
            listed
        }
    })
}

/// The last time a pet hurt the mob, next to
/// [`crate::entity::mob::state::LastPlayerHit`]: the packs tell the two apart
/// (`killed_by_player` and `killed_by_player_or_pets`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct LastPetHit {
    pub tick: u64,
}

/// `hit` hurt `target`: a player's pets may join in, and a pet's hit is
/// remembered on its victim. A pet that sits gets up when the hit makes it
/// panic: on BDS 1.26.71 a cat by any hurt, a wolf by fire and not by magic or
/// a bite.
pub(crate) fn after_hit(world: &mut World, target: Entity, hit: &Hit) {
    if world.get::<Sitting>(target).is_some()
        && world.get::<Dead>(target).is_none()
        && panics(world, target, hit)
    {
        set_sitting(world, target, false);
    }
    let Some(attacker) = hit.attacker.filter(|attacker| *attacker != target) else {
        return;
    };
    let tick = world.resource::<TickCounter>().current;
    if hit.by_player {
        if let Ok(mut player) = world.get_entity_mut(attacker) {
            player.insert(LastAttack { tick, target });
        }
    } else if world.get::<PetOwner>(attacker).is_some() {
        world.entity_mut(target).insert(LastPetHit { tick });
    }
}

/// Whether a player's pet hurt `mob` within the window a player's own hit
/// counts for ([`LAST_HIT_BY_PLAYER_TICKS`]); for a dying mob, before its
/// death began.
pub fn last_hit_by_pet(world: &World, mob: Entity) -> bool {
    let at = world.get::<Dying>(mob).map_or_else(
        || world.resource::<TickCounter>().current,
        |dying| dying.remove_at_tick - u64::from(DEATH_TICKS),
    );
    world
        .get::<LastPetHit>(mob)
        .is_some_and(|hit| at.saturating_sub(hit.tick) < LAST_HIT_BY_PLAYER_TICKS)
}
