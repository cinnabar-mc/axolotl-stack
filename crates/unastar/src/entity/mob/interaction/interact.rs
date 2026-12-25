//! Player interactions with mobs: dyeing, spawn eggs, feeding babies, love
//! mode and authored `minecraft:interact` rows (milking, shearing, saddling,
//! feeding a mooshroom flowers).
//!
//! [`player_interact`] tries, in order: leads ([`super::leash`], also with an
//! empty hand), handing the mob an item to hold or taking it back
//! ([`super::handover`], the same), a name tag ([`super::naming`]), a dye on a `minecraft:is_dyeable`
//! mob of another colour (recolours it), the mob's own spawn egg on a mob
//! with `minecraft:spawn_egg_interaction` (spawns a baby), the
//! `minecraft:interact` rows, `minecraft:ageable` items on a baby (feed, pause,
//! resume), then `minecraft:breedable` items on an adult (love mode). The rows
//! go before the food because of the bee's wither rose, the one item both
//! name: its row would never run otherwise. Provisional: Java Edition poisons
//! the bee, BDS was not asked. The first that
//! applies uses the held item (one is consumed outside creative) and makes
//! the mob [`Persistent`]. None of them works on a mob out of the player's
//! reach ([`within_reach`]). After the name tag and the dye come the items
//! that tame or heal ([`super::pets`]); when nothing applied, with or without
//! an item, the owner's pet sits down or stands up, a sneaking player opens a
//! mount's screen, and any other mob is mounted if the player can
//! (`entity::riding::requests`), else a minecart or boat with a chest opens
//! (`mounts::screen`). A wild mount that takes offence at the held
//! item ends it before all of that (`mounts::temper`), and an armor stand
//! takes and gives its pieces instead of it (`armor_stand::hands`).
//! [`use_spawn_egg_on_block`] is the block-face spawn egg path.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use jolyne::valentine::types::{
    ActorRuntimeId, EnumsActorEvent, EnumsAnimatePacketPayloadAction,
    EnumsMinecraftEventingInteractionType,
};
use jolyne::valentine::{
    ActorEventPacket, AnimatePacket, ItemUseOnActorInventoryTransaction, McpePacket,
};
use rand::Rng;
use tracing::warn;
use unastar_rules::filter::{BuiltinTest, Fact, Filter, FilterContext, FilterTest, Subject};

use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{
    ActorViewers, GameMode, Health, HeldSlot, MainInventory, PhysicsBody, PlayerSession, Position,
    RuntimeEntityId, RuntimeId,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::admire;
use crate::entity::mob::components::{
    AgeableConfig, BreedableConfig, InteractConfig, InteractParticle, Interaction, ItemMatcher,
    RowSlot, SelfEvent, SpawnEggInteraction,
};
use crate::entity::mob::events::{MobFacts, held_item};
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::life::breeding::surroundings_suit;
use crate::entity::mob::life::pets::is_tamed;
use crate::entity::mob::persistence::{Exchanged, mark_exchanged};
use crate::entity::mob::state::{BreedCooldown, Dead, InLove, Persistent};
use crate::entity::mob::{
    Inherited, MobKind, SpawnCause, armor_stand, constants, gear, mounts, spawn_mob,
    spawn_offspring,
};
use crate::entity::player_life::pvp::{CREATIVE_REACH, SURVIVAL_REACH};
use crate::item::ItemStack;
use crate::protection::{Exploit, Protection};
use crate::registry::collision::Aabb;
use crate::registry::tables::Tables;
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::server::game::types::ItemRegistryResource;
use crate::server::game::vibration::{GameEvent, Vibration, by_actor, emit};
use crate::server::game::{send_slot, world_stack};
use crate::world::ecs::{ChunkManager, ChunkStateFlags, world_to_chunk_coords};

/// A player uses their held item on `target`. Spectators and dead players
/// use nothing.
pub fn player_interact(
    world: &mut World,
    player: Entity,
    target: Entity,
    transaction: &ItemUseOnActorInventoryTransaction,
) {
    if world.get::<Dead>(target).is_some() {
        return;
    }
    let (Some(mode), Some(slot)) = (
        world.get::<GameMode>(player).copied(),
        world.get::<HeldSlot>(player).map(|slot| slot.0),
    ) else {
        return;
    };
    if mode == GameMode::Spectator || !may(world, player, Ability::DoorsAndSwitches) {
        return;
    }
    let reached = within_reach(world, player, target);
    if !reached && !world.get::<Health>(player).is_some_and(Health::is_dead) {
        crate::protection::report(world, player, Exploit::DistantUse);
    }
    if transaction.slot != i32::from(slot) || !reached {
        resend_held(world, player);
        return;
    }
    if crate::entity::mob::npc::dialogue::used(world, player, target) {
        return;
    }
    if crate::server::game::operator_blocks::minecart::used(world, player, target) {
        return;
    }
    let held = held_item(world, player).cloned();
    if super::leash::interact(world, player, target, held.as_ref()) {
        return;
    }
    if super::handover::interact(world, player, target, held.as_ref()) {
        world.entity_mut(target).insert((Persistent, Exchanged));
        return;
    }
    // The bucket takes the mob with it.
    if crate::server::game::item_use::fish_bucket::take(world, player, target) {
        return;
    }
    // A wild mount leaves what angers it with the player and lets nobody on.
    if held
        .as_ref()
        .is_some_and(|held| mounts::temper::takes_offence(world, target, held))
    {
        return;
    }
    if armor_stand::hands::interact(world, player, target, held.as_ref()) {
        return;
    }
    // An empty hand still makes a copper golem let go of what it carries.
    let used = match held {
        Some(held) => {
            super::naming::apply_name_tag(world, player, target, &held)
                || apply_dye(world, player, target, &held)
                || super::pets::use_pet_item(world, player, target, &held)
                || spawn_baby_from_egg(world, player, target, &held)
                || authored_interaction(world, player, target)
                || ageable_interaction(world, player, target, &held)
                || super::bribe::bribe(world, player, target, &held)
                || fall_in_love(world, player, target, &held)
                || super::give::give(world, player, target, &held)
        }
        None => authored_interaction(world, player, target),
    };
    if used {
        world.entity_mut(target).insert((Persistent, Exchanged));
    } else if !super::pets::command_pet(world, player, target)
        && !crate::server::game::trading::open(world, player, target)
        && !mounts::screen::open_sneaking(world, player, target)
        && !crate::entity::riding::requests::use_on(world, player, target)
    {
        mounts::screen::open_unridden(world, player, target);
    }
}

/// Whether `player` is alive and `target`'s place within [`reach`] of its eye.
/// The client only says which actor it means.
pub(crate) fn within_reach(world: &World, player: Entity, target: Entity) -> bool {
    let (Some(eye), Some(feet)) = (
        world.get::<Position>(player).map(|position| position.0),
        world.get::<Position>(target).map(|position| position.0),
    ) else {
        return false;
    };
    // A minecart's and a boat's place is above its feet, as viewers are told it.
    let place = feet
        + DVec3::Y
            * world
                .get::<PhysicsBody>(target)
                .map_or(0.0, |body| body.network_y_offset);
    let reach = reach(world, player);
    !world.get::<Health>(player).is_some_and(Health::is_dead)
        && eye.distance_squared(place) <= reach * reach
}

/// How far `player`'s eye may be from the place of what it clicks or hits:
/// BDS 1.26.51 looks at the distance to the actor's feet, not to its box, for
/// name tags, leads, food, buckets, shears, dyes, minecarts and blows alike,
/// through walls too, on mobs from a rabbit to a happy ghast
/// (`measured/mobs/hands.json`, `reach`). The same as between players.
pub(crate) fn reach(world: &World, player: Entity) -> f64 {
    if world.get::<GameMode>(player) == Some(&GameMode::Creative) {
        CREATIVE_REACH
    } else {
        SURVIVAL_REACH
    }
}

/// `minecraft:is_dyeable`: a dye recolours the actor to the dye's colour and
/// one dye is used (kept in creative). A dye of the actor's own colour does
/// nothing.
fn apply_dye(world: &mut World, player: Entity, target: Entity, held: &ItemStack) -> bool {
    if world
        .get::<crate::entity::mob::components::color::DyeableConfig>(target)
        .is_none()
    {
        return false;
    }
    let Some(colour) = constants::DYE_ITEMS
        .iter()
        .position(|dye| *dye == held.item_id())
        .map(|index| index as u8)
    else {
        return false;
    };
    if crate::entity::mob::components::color::color_of(world, target) == Some(colour) {
        return false;
    }
    // A wolf's collar is its owner's to dye, a cat's anybody's (BDS 1.26.51,
    // `measured/mobs/hands.json`, `collars`).
    let wolf = world
        .get::<crate::entity::mob::MobKind>(target)
        .is_some_and(|kind| &*kind.0.identifier == "minecraft:wolf");
    if wolf && !crate::entity::mob::life::pets::owns(world, player, target) {
        return false;
    }
    crate::entity::mob::components::color::set_color(
        &mut world.entity_mut(target),
        crate::entity::mob::components::color::ActorColor(colour),
    );
    use_held_item(world, player, None);
    true
}

/// The actor a spawn egg item creates: `minecraft:cow_spawn_egg` →
/// `minecraft:cow`. An egg not named after its actor (the evoker's) is the
/// one BDS gives for picking that actor.
pub fn spawn_egg_actor(item_id: &str) -> Option<&str> {
    use unastar_data::{actor_identifiers::ActorType, actor_picks};
    let actor = item_id.strip_suffix("_spawn_egg")?;
    let (namespace, name) = actor.split_once(':')?;
    if ActorType::from_name(actor).is_none()
        && let Some((picked, _)) = actor_picks::vanilla()
            .items
            .iter()
            .find(|(_, pick)| pick.item == item_id)
    {
        return Some(picked.name());
    }
    (!namespace.is_empty() && !name.is_empty()).then_some(actor)
}

/// A spawn egg used on a block face: the mob spawns standing at the bottom
/// centre of the block adjacent to the clicked face (on top of the block
/// for the top face), with a random facing, and one egg is used outside
/// creative. Returns whether the held item was a spawn egg (the click is
/// then fully handled, even when the actor cannot be spawned).
pub fn use_spawn_egg_on_block(world: &mut World, player: Entity, adjacent: IVec3) -> bool {
    let Some(actor) = held_item(world, player)
        .and_then(|held| spawn_egg_actor(held.item_id()))
        .map(str::to_owned)
    else {
        return false;
    };
    let feet = DVec3::new(
        f64::from(adjacent.x) + 0.5,
        f64::from(adjacent.y),
        f64::from(adjacent.z) + 0.5,
    );
    // BDS 1.26.51 (capture of tools/bds-sweep/scripts/buckets-eggs.txt): on a
    // peaceful world a monster's egg is used up and nothing spawns.
    if spares_peaceful(world, &actor) {
        use_held_item(world, player, None);
        return true;
    }
    let yaw = world
        .resource_mut::<EntityRandom>()
        .0
        .gen_range(0.0f32..360.0);
    match spawn_mob(world, &actor, feet, yaw, SpawnCause::Spawned) {
        Ok(mob) => {
            mark_exchanged(world, mob);
            spawned_mob_event(world, player, &actor);
            let placed = Vibration {
                event: GameEvent::EntityPlace,
                at: feet,
                source: Some(player),
            };
            emit(world, placed, None);
            use_held_item(world, player, None);
        }
        Err(error) => {
            warn!(%actor, %error, "spawn egg could not spawn its actor");
            resend_held(world, player);
        }
    }
    true
}

/// `player` clicks the block at `clicked` with a spawn egg: a spawner there holds its
/// mob from now on and the egg is used up. Whether it did.
pub fn use_spawn_egg_on_spawner(world: &mut World, player: Entity, clicked: IVec3) -> bool {
    let Some(actor) = held_item(world, player)
        .and_then(|held| spawn_egg_actor(held.item_id()))
        .map(str::to_owned)
    else {
        return false;
    };
    let holds = crate::entity::spawning::spawner::hold(world, clicked, &actor);
    if holds {
        use_held_item(world, player, None);
    }
    holds
}

/// The spawn egg `item` fired by a dispenser into the block at `pos`; whether it
/// is used up, as a player's is on a peaceful world too.
pub(crate) fn hatch_dispensed(world: &mut World, item: &str, pos: IVec3) -> bool {
    let Some(actor) = spawn_egg_actor(item) else {
        return false;
    };
    if spares_peaceful(world, actor) {
        return true;
    }
    let yaw = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_range(0.0f32..360.0);
    let feet = pos.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    match spawn_mob(world, actor, feet, yaw, SpawnCause::Spawned) {
        Ok(mob) => {
            mark_exchanged(world, mob);
            true
        }
        Err(error) => {
            warn!(%actor, %error, "a dispensed spawn egg could not spawn its actor");
            false
        }
    }
}

/// Whether `actor` is a monster in a peaceful world, whose egg spawns nothing.
fn spares_peaceful(world: &World, actor: &str) -> bool {
    let monster = world
        .get_resource::<crate::entity::mob::MobRegistry>()
        .and_then(|registry| registry.get(actor))
        .is_some_and(|archetype| {
            archetype.source.description.spawn_category.as_deref() == Some("monster")
        });
    monster
        && world.get_resource::<crate::world::rules::Difficulty>()
            == Some(&crate::world::rules::Difficulty::Peaceful)
}

/// `ActorEvent` PlayerSpawnedMob to the player who spawned a mob from an
/// egg, its data the actor's numeric id shifted left 16 bits, plus 1 (BDS
/// 1.26.51 sent 720897 for a cow, 786433 for a pig and 655361 for a
/// chicken, in survival and creative).
fn spawned_mob_event(world: &World, player: Entity, actor: &str) {
    let Some(rid) = unastar_data::actor_identifiers::vanilla()
        .iter()
        .find(|row| row.id == actor)
        .map(|row| row.rid)
    else {
        return;
    };
    let (Some(runtime_id), Some(session)) = (
        world.get::<crate::entity::components::RuntimeEntityId>(player),
        world.get::<crate::entity::components::PlayerSession>(player),
    ) else {
        return;
    };
    let _ = session.send(jolyne::valentine::McpePacket::from(
        jolyne::valentine::ActorEventPacket {
            target_runtime_id: jolyne::valentine::types::ActorRuntimeId {
                actor_runtime_id: runtime_id.0 as u64,
            },
            event_id: jolyne::valentine::types::EnumsActorEvent::PlayerSpawnedMob,
            data: ((rid << 16) | 1) as i32,
            fire_at_position: None,
        },
    ));
}

/// `minecraft:spawn_egg_interaction`: the mob's own spawn egg spawns its baby
/// (`life::breeding::egg_baby`) at its position (the `entity_born` path).
fn spawn_baby_from_egg(
    world: &mut World,
    player: Entity,
    target: Entity,
    held: &ItemStack,
) -> bool {
    let Some(actor) = spawn_egg_actor(held.item_id()) else {
        return false;
    };
    if world.get::<SpawnEggInteraction>(target).is_none() {
        return false;
    }
    let Some(kind) = world.get::<MobKind>(target) else {
        return false;
    };
    // The egg's actor as the registry resolves it: the zombie villager egg
    // names `minecraft:zombie_villager`, a summon alias of the
    // `zombie_villager_v2` it is used on.
    let own_egg = world
        .get_resource::<crate::entity::mob::MobRegistry>()
        .and_then(|registry| registry.get(actor))
        .is_some_and(|archetype| std::sync::Arc::ptr_eq(archetype, &kind.0));
    if !own_egg {
        return false;
    }
    let own = std::sync::Arc::clone(&kind.0.identifier);
    let (Some(identifier), Some(position)) = (
        crate::entity::mob::life::breeding::egg_baby(world, target),
        world.get::<Position>(target).map(|p| p.0),
    ) else {
        return false;
    };
    // A baby of another kind has nothing of its parent's.
    let coat = (identifier == own)
        .then(|| crate::entity::mob::life::breeding::egg_coat(world, target))
        .flatten();
    let strength = (identifier == own)
        .then(|| crate::entity::mob::life::breeding::egg_strength(world, target))
        .flatten();
    let inherited = Inherited {
        groups: [coat.as_deref(), None, strength.as_deref()],
        owner: None,
    };
    match spawn_offspring(world, &identifier, position, inherited) {
        Ok(baby) => {
            crate::entity::mob::life::genetics::draw_genes(world, baby);
            mark_exchanged(world, baby);
            use_held_item(world, player, None);
            true
        }
        Err(error) => {
            warn!(actor = %identifier, %error, "spawn egg could not spawn a baby");
            false
        }
    }
}

/// `minecraft:ageable` on a baby: feed items advance growth, pause items
/// stop it and reset items let it grow again. Every use is a feed (viewers
/// get [`feed_event`]); a feed item on a baby that is not paused also sends
/// `ActorEvent` BabyAge, which the client shows as happy-villager sparkles.
fn ageable_interaction(
    world: &mut World,
    player: Entity,
    target: Entity,
    held: &ItemStack,
) -> bool {
    let (Some(config), Some(mut age)) = (
        world.get::<AgeableConfig>(target).cloned(),
        world.get::<BabyAge>(target).copied(),
    ) else {
        return false;
    };
    if !accepts(world, target, player, config.interact_filter.as_ref()) {
        return false;
    }
    let now = world.resource::<TickCounter>().current;
    let matches = |items: &[ItemMatcher]| {
        items
            .iter()
            .any(|item| item.matches(held.item_id(), held.damage))
    };
    let food = config
        .feed_items
        .iter()
        .find(|entry| entry.item.matches(held.item_id(), held.damage));
    let fed = food.is_some_and(|entry| age.feed(&config, entry.growth));
    let used = fed
        || (matches(&config.pause_growth_items) && age.pause(now))
        || (matches(&config.reset_growth_items) && age.resume(now));
    if !used {
        return false;
    }
    world.entity_mut(target).insert(age);
    feed_event(world, target, held);
    if fed && !matches!(age, BabyAge::Paused { .. }) {
        broadcast_actor_event(world, target, EnumsActorEvent::BabyAge, 0);
    }
    let result = food
        .filter(|_| fed)
        .and_then(|entry| left_over(world, entry.result.as_ref()?));
    fed_by(world, target, player);
    use_held_item(world, player, result);
    true
}

/// `player`'s client is told that it fed `mob`.
pub(super) fn fed_by(world: &World, mob: Entity, player: Entity) {
    let feeding = EnumsMinecraftEventingInteractionType::Feeding;
    super::leash::interaction_event(world, player, mob, feeding);
}

/// The item feeding leaves in the player's hand: the water bucket of the
/// tropical fish an axolotl ate.
pub(super) fn left_over(world: &World, item: &ItemMatcher) -> Option<ItemStack> {
    let stack = modern_item(item).and_then(|name| world_stack(world, name, 1));
    if stack.is_none() {
        warn!(item = %item.identifier, "a food's result item is not in the registry");
    }
    stack
}

/// `minecraft:breedable`: a breed item puts an adult that is neither in
/// love nor cooling down, and has the blocks around it that it needs, into
/// love mode for [`constants::LOVE_TICKS`]. The
/// item is fed ([`feed_event`]); the in-love flag makes the client draw
/// hearts.
fn fall_in_love(world: &mut World, player: Entity, target: Entity, held: &ItemStack) -> bool {
    let Some(config) = world.get::<BreedableConfig>(target) else {
        return false;
    };
    let now = world.resource::<TickCounter>().current;
    let at_full_health = world
        .get::<Health>(target)
        .is_none_or(|health| health.current >= health.max);
    if (config.require_tame && !is_tamed(world, target))
        || (config.require_full_health && !at_full_health)
        || !config
            .breed_items
            .iter()
            .any(|item| item.matches(held.item_id(), held.damage))
        || world
            .get::<InLove>(target)
            .is_some_and(|love| now < love.until_tick)
        || world
            .get::<BreedCooldown>(target)
            .is_some_and(|cooldown| now < cooldown.until_tick)
        || is_baby(world, target)
        || !accepts(world, target, player, config.love_filter.as_ref())
        || !surroundings_suit(world, target, config)
    {
        return false;
    }
    let result = config
        .breed_results
        .iter()
        .find(|(food, _)| food.matches(held.item_id(), held.damage))
        .and_then(|(_, result)| left_over(world, result));
    world.entity_mut(target).insert(InLove {
        until_tick: now + u64::from(constants::LOVE_TICKS),
        player: Some(player),
    });
    set_love_flag(world, target, true);
    feed_event(world, target, held);
    fed_by(world, target, player);
    use_held_item(world, player, result);
    true
}

/// Whether `filter`, when there is one, lets `player` feed `mob` (a rolled
/// up armadillo takes nothing).
fn accepts(world: &World, mob: Entity, player: Entity, filter: Option<&Filter>) -> bool {
    filter.is_none_or(|filter| {
        filter.evaluate(&MobFacts {
            world,
            entity: mob,
            other: Some(player),
        })
    })
}

/// Ticks after which `minecraft:interact` rows with a cooldown run again.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct InteractCooldown {
    pub until_tick: u64,
}

/// The tick a `minecraft:interact` row last ran on the mob. What a row takes
/// from it (its saddle, its wool, the mooshroom itself) goes when the event's
/// component groups apply, later in the tick, so a second click of the tick
/// would take it again.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
struct InteractedAt(u64);

/// The first `minecraft:interact` row whose filter passes (other = the
/// player) and whose cooldown is not running: shows its particle, swings the
/// player's arm, uses or wears the held item, heals the mob by
/// `health_amount`, hands out `transform_to_item` and `add_items` loot, drops
/// `spawn_items` loot, plays the row's sounds, hands an admired item to the
/// mob (`mob::ai::admire`), starts the cooldown and fires the row's event on
/// the mob. One row a mob and tick ([`InteractedAt`]), whoever clicks: a later
/// click only gets its slot corrected.
///
/// BDS 1.26.51 sends the particle, the swing and the inventory change while
/// it handles the player's packet and the sounds (at the middle of the mob's
/// box) and the event's actor data with the next tick; unastar handles the
/// packet at the start of a tick, so all of it goes out with that tick
/// (`sweep.py mooshroom`).
fn authored_interaction(world: &mut World, player: Entity, target: Entity) -> bool {
    let Some(config) = world.get::<InteractConfig>(target) else {
        return false;
    };
    let interactions = std::sync::Arc::clone(&config.interactions);
    let now = world.resource::<TickCounter>().current;
    let cooling = world
        .get::<InteractCooldown>(target)
        .is_some_and(|cooldown| now < cooldown.until_tick);
    let facts = MobFacts {
        world,
        entity: target,
        other: Some(player),
    };
    // What an admiring row hands over is one of the item the player really
    // holds, whatever hand its filter looked at: it must be admirable, and
    // currency when the row trades.
    let offered = held_item(world, player).map(|held| {
        let mut one = held.clone();
        one.count = 1;
        one
    });
    let Some(row) = interactions.iter().find(|row| {
        // `super::handover` answered those.
        if row.hands_over() {
            return false;
        }
        if cooling && row.cooldown_ticks > 0 {
            return false;
        }
        if row.hurt_ticks > 0 && admire::recently_hurt(world, target, row.hurt_ticks) {
            return false;
        }
        if row.admire
            && offered
                .as_ref()
                .is_none_or(|item| !admire::accepts(world, target, item, row.barter))
        {
            return false;
        }
        row.filter
            .as_ref()
            .is_none_or(|filter| filter.evaluate(&facts))
    }) else {
        return false;
    };
    if world.get::<InteractedAt>(target) == Some(&InteractedAt(now)) {
        resend_held(world, player);
        return true;
    }
    // One of the held item goes into the mob's inventory slot; nothing happens
    // when the slot does not take it.
    if let Some(slot @ (RowSlot::Inventory(_) | RowSlot::Body)) = row.equip_slot {
        let Some(one) = held_item(world, player).map(|held| held.split(1).0) else {
            return false;
        };
        if !row.equips(&one) || !gear::body::put_on(world, target, slot, one.with_net_id(0)) {
            return false;
        }
        use_held_item(world, player, None);
    }
    world.entity_mut(target).insert(InteractedAt(now));
    let mut results = Vec::new();
    if let Some(matcher) = &row.transform_to_item {
        let Some(stack) = modern_item(matcher).and_then(|id| world_stack(world, id, 1)) else {
            warn!(item = %matcher.identifier, aux = ?matcher.aux,
                "interaction result item is not in the item registry");
            return false;
        };
        results.push(stack);
    }
    if let Some(particle) = row.particle {
        interaction_particle(world, player, target, particle);
    }
    if let Some(event) = row.copper_event
        && let Some(centre) = crate::entity::mob::net::sound::body_centre(world, target)
    {
        crate::entity::mob::net::sound::level_event(world, centre, event, 0);
    }
    if row.swing {
        swing_arm(world, player, "interact");
    }
    if let Some(table) = &row.add_items {
        results.extend(roll_interaction_loot(world, target, table));
    }
    // An item that went into a slot is used already.
    let uses = row.use_item && row.equip_slot.is_none();
    if uses || !results.is_empty() {
        use_held_item_with(world, player, uses, results);
    }
    if let Some((slot, rise)) = row.drop_slot {
        match slot {
            RowSlot::Gear(slot) => gear::drop_slot(world, target, slot, rise),
            slot => {
                if let Some(stack) = gear::body::take_off(world, target, slot)
                    && let Some(feet) = world.get::<Position>(target).map(|p| p.0)
                {
                    let from = feet + DVec3::Y * f64::from(rise);
                    crate::entity::spawn_item_drop(world, from, stack, None);
                }
            }
        }
    }
    if let Some(RowSlot::Gear(slot)) = row.equip_slot
        && let Some(item) = offered.clone()
    {
        gear::put_in_slot(world, target, slot, item);
        use_held_item(world, player, None);
    }
    if row.hurt_item > 0 {
        crate::server::game::durability::wear_held(world, player, row.hurt_item);
    }
    if row.mends > 0 {
        gear::wolf_armour::mend(world, target, row.mends);
    }
    if row.health_amount > 0.0
        && let Some(mut health) = world.get_mut::<Health>(target)
    {
        health.heal(row.health_amount);
    }
    if row.admire
        && let Some(item) = offered
    {
        admire::receive(world, target, item);
    }
    finish_row(world, target, row, Some(player));
    true
}

/// What a row does to the mob itself: its loot falls, its sounds play, its
/// cooldown starts and its event runs.
fn finish_row(world: &mut World, target: Entity, row: &Interaction, player: Option<Entity>) {
    let now = world.resource::<TickCounter>().current;
    if let Some(spawn) = &row.spawn_items {
        spawn_interaction_loot(world, target, spawn);
    }
    if let Some(centre) = crate::entity::mob::net::sound::body_centre(world, target) {
        for sound in row.play_sounds.iter() {
            crate::entity::mob::net::sound::play_level_sound(
                world,
                Some(target),
                centre,
                sound,
                -1,
            );
        }
    }
    if let Some(event) = row.vibration {
        by_actor(world, player.unwrap_or(target), event);
    }
    if row.cooldown_ticks > 0 {
        world.entity_mut(target).insert(InteractCooldown {
            until_tick: now + u64::from(row.cooldown_ticks),
        });
    }
    if let Some(event) = &row.on_interact {
        run_event(world, target, event, player);
    }
}

fn run_event(world: &mut World, target: Entity, event: &SelfEvent, player: Option<Entity>) {
    let handle = world
        .get::<MobKind>(target)
        .and_then(|kind| kind.0.events.event(&event.0));
    let Some(handle) = handle else {
        warn!(event = %event.0, "interaction event is not defined");
        return;
    };
    if let Err(error) = crate::entity::mob::events::fire_event(world, target, &handle, player) {
        warn!(event = %event.0, %error, "interaction event failed");
    }
}

/// What a row's filter sees when a dispenser uses `item` on the mob: a player
/// with the item in its hand, of whom nothing else is known.
struct Dispensed<'a> {
    mob: MobFacts<'a>,
    item: &'a ItemStack,
}

impl FilterContext for Dispensed<'_> {
    fn fact(&self, subject: Subject, test: &FilterTest) -> Option<Fact> {
        if subject != Subject::Other {
            return self.mob.fact(subject, test);
        }
        match test.builtin()? {
            BuiltinTest::IsFamily => Some(Fact::Matches(test.value.as_str()? == "player")),
            BuiltinTest::HasEquipment => {
                let want = ItemMatcher::parse(test.value.as_str()?).ok()?;
                let hand = matches!(test.domain_str(), None | Some("any" | "hand" | "main_hand"));
                let matches = want.matches(self.item.item_id(), self.item.damage);
                Some(Fact::Matches(hand && matches))
            }
            _ => None,
        }
    }
}

/// What a mob that was sheared while its chunk does not tick has yet to become: with
/// `border_shearing` open it gives its loot at once, as often as it is sheared, and its
/// event runs when the chunk ticks again (BDS 1.26.51, `technical/border_shears.json`).
#[derive(Component, Debug, Clone)]
pub struct ShearedAsleep(SelfEvent);

/// Whether the chunk `mob` stands in ticks.
fn is_awake(world: &World, mob: Entity) -> bool {
    let chunk = world.get::<Position>(mob).and_then(|position| {
        let (x, z) =
            world_to_chunk_coords(position.0.x.floor() as i32, position.0.z.floor() as i32);
        world.get_resource::<ChunkManager>()?.get_by_coords(x, z)
    });
    chunk
        .and_then(|chunk| world.get::<ChunkStateFlags>(chunk))
        .is_none_or(ChunkStateFlags::is_ticking)
}

/// System (exclusive): what was sheared in a chunk that did not tick is so once it does.
pub fn wake_sheared(world: &mut World, mut asleep: Local<Vec<Entity>>) {
    asleep.clear();
    let mut query = world.query_filtered::<Entity, With<ShearedAsleep>>();
    asleep.extend(query.iter(world));
    for mob in asleep.drain(..) {
        if !is_awake(world, mob) {
            continue;
        }
        if let Some(ShearedAsleep(event)) = world.entity_mut(mob).take::<ShearedAsleep>() {
            run_event(world, mob, &event, None);
        }
    }
}

/// A dispenser uses `shears` on what stands in `cell`: the first mob with a row that
/// gives loot for them, as a sheep, a mooshroom, a snow golem or a bogged has,
/// is sheared. Whether there was one.
pub(crate) fn shear_dispensed(world: &mut World, cell: Aabb, shears: &ItemStack) -> bool {
    let now = world.resource::<TickCounter>().current;
    let near: Vec<Entity> = world
        .query_filtered::<(Entity, &Position, &PhysicsBody), (With<InteractConfig>, Without<Dead>)>(
        )
        .iter(world)
        .filter(|(_, position, body)| {
            Aabb::from_feet(position.0, body.width, body.height).intersects(&cell)
        })
        .map(|(mob, ..)| mob)
        .collect();
    for mob in near {
        if world.get::<InteractedAt>(mob) == Some(&InteractedAt(now))
            || world
                .get::<InteractCooldown>(mob)
                .is_some_and(|cooldown| now < cooldown.until_tick)
        {
            continue;
        }
        let Some(config) = world.get::<InteractConfig>(mob) else {
            continue;
        };
        let rows = std::sync::Arc::clone(&config.interactions);
        let view: &World = world;
        let facts = || MobFacts {
            world: view,
            entity: mob,
            other: None,
        };
        let by_shears = Dispensed {
            mob: facts(),
            item: shears,
        };
        let row = rows.iter().find(|row| {
            row.spawn_items.is_some()
                && row
                    .filter
                    .as_ref()
                    .is_some_and(|filter| filter.evaluate(&by_shears) && !filter.evaluate(&facts()))
        });
        let Some(row) = row else {
            continue;
        };
        world.entity_mut(mob).insert(InteractedAt(now));
        if let Some(event) = &row.on_interact
            && Protection::of(world).allows(Exploit::BorderShearing)
            && !is_awake(world, mob)
        {
            world.entity_mut(mob).insert(ShearedAsleep(event.clone()));
            let loot_alone = Interaction {
                on_interact: None,
                cooldown_ticks: 0,
                ..row.clone()
            };
            finish_row(world, mob, &loot_alone, None);
        } else {
            finish_row(world, mob, row, None);
        }
        mark_exchanged(world, mob);
        return true;
    }
    false
}

/// `particle_on_start`: one particle level event at the middle of `mob`'s
/// box raised by the row's offset, moved towards the player's eyes when the
/// row asks (see [`constants::INTERACT_PARTICLE_TOWARDS`]).
fn interaction_particle(world: &World, player: Entity, mob: Entity, particle: InteractParticle) {
    let Some(centre) = crate::entity::mob::net::sound::body_centre(world, mob) else {
        return;
    };
    let mut at = centre + DVec3::Y * f64::from(particle.y_offset);
    if particle.towards_interactor
        && let Some(eyes) = world.get::<Position>(player).map(|p| p.0)
    {
        let aim = at + DVec3::Y * constants::INTERACT_PARTICLE_AIM_LIFT;
        at += (eyes - aim).normalize_or_zero() * constants::INTERACT_PARTICLE_TOWARDS;
    }
    crate::entity::mob::net::sound::level_event(
        world,
        at,
        constants::PROJECTILE_PARTICLE_LEVEL_EVENT,
        particle.particle,
    );
}

/// A swing the server gives the player's own arm: `Animate` Swing to that
/// player for itself with its `source`, as BDS 1.26.51 sends it for an
/// interaction row's `swing` (`interact`) and for a hoe tilling or an axe
/// stripping a block (`useitem`). What other players see is not measured.
pub(crate) fn swing_arm(world: &World, player: Entity, source: &str) {
    let (Some(runtime_id), Some(session)) = (
        world.get::<RuntimeEntityId>(player),
        world.get::<PlayerSession>(player),
    ) else {
        return;
    };
    let _ = session.send(McpePacket::from(AnimatePacket {
        action: EnumsAnimatePacketPayloadAction::Swing,
        target_actor_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id.0 as u64,
        },
        data: 0.0,
        swing_source: Some(source.into()),
    }));
}

/// Roll an interaction's `spawn_items` table for `mob` (its colour and fire
/// state are the THIS actor's) and drop the items at its feet raised by the
/// row's offset.
fn spawn_interaction_loot(
    world: &mut World,
    mob: Entity,
    spawn: &crate::entity::mob::components::SpawnItems,
) {
    let Some(feet) = world.get::<Position>(mob).map(|p| p.0) else {
        return;
    };
    let at = feet + DVec3::new(0.0, f64::from(spawn.y_offset), 0.0);
    for stack in roll_interaction_loot(world, mob, &spawn.table) {
        let Some(item) = crate::entity::spawn_item_drop(world, at, stack, None) else {
            continue;
        };
        let jitter = {
            let rng = &mut world.resource_mut::<EntityRandom>().0;
            DVec3::new(
                (rng.r#gen::<f64>() - rng.r#gen::<f64>()) * constants::INTERACT_SPAWN_ITEM_SPREAD,
                rng.r#gen::<f64>() * constants::INTERACT_SPAWN_ITEM_LIFT,
                (rng.r#gen::<f64>() - rng.r#gen::<f64>()) * constants::INTERACT_SPAWN_ITEM_SPREAD,
            )
        };
        if let Some(mut velocity) = world.get_mut::<crate::entity::components::Velocity>(item) {
            velocity.0 += jitter;
        }
    }
}

/// Roll an interaction loot table for `mob` (its colour, mark variant and
/// fire state are the THIS actor's) into item stacks.
pub(crate) fn roll_interaction_loot(
    world: &mut World,
    mob: Entity,
    table_name: &str,
) -> Vec<ItemStack> {
    use rand::SeedableRng;
    let Some(table) = Tables::of(world).loot_table(table_name) else {
        warn!(table = %table_name, "interaction loot table is not in the loot registry");
        return Vec::new();
    };
    let recipes = world
        .get_resource::<crate::server::game::types::RecipeRegistryResource>()
        .map(|r| r.0.clone());
    let items = world
        .get_resource::<ItemRegistryResource>()
        .map(|r| r.0.clone());
    let ctx = crate::server::game::LootContext {
        on_fire: Some(crate::entity::mob::combat::fire::is_burning(world, mob)),
        recipes: recipes.as_deref(),
        color_index: crate::entity::mob::components::color::color_of(world, mob),
        mark_variant: crate::entity::mob::components::variant::mark_variant_of(world, mob),
        items: items.as_deref(),
        ..Default::default()
    };
    let seed = world.resource_mut::<EntityRandom>().0.r#gen::<u64>();
    let drops = match unastar_rules::loot::roll(
        Tables::of(world).loot,
        table,
        &ctx,
        &mut rand::rngs::StdRng::seed_from_u64(seed),
    ) {
        Ok(drops) => drops,
        Err(error) => {
            warn!(table = %table_name, %error, "interaction loot table cannot be evaluated");
            return Vec::new();
        }
    };
    crate::server::game::loot_stacks(world, drops)
}

/// The flattened identifier of an authored item name; legacy `bucket:<aux>`
/// names resolve through [`constants::LEGACY_BUCKET_ITEMS`].
fn modern_item(matcher: &ItemMatcher) -> Option<&str> {
    if matcher.identifier.as_ref() == "minecraft:bucket" {
        let aux = matcher.aux.unwrap_or(0);
        return constants::LEGACY_BUCKET_ITEMS
            .iter()
            .find(|(legacy, _)| *legacy == aux)
            .map(|(_, item)| *item);
    }
    matches!(matcher.aux, None | Some(0)).then_some(&matcher.identifier)
}

fn is_baby(world: &World, entity: Entity) -> bool {
    world
        .get::<ActorFlags>(entity)
        .is_some_and(|flags| flags.get(actor_flags::BABY).unwrap_or(false))
}

/// Use one of the held item (kept in creative).
pub(super) fn use_held_item(world: &mut World, player: Entity, result: Option<ItemStack>) {
    use_held_item_with(world, player, true, result.into_iter().collect());
}

/// Optionally use one of the held item (never in creative) and hand the
/// player `results`: each replaces a used-up held stack, otherwise it goes
/// into the inventory (dropped at the player when full). Creative players
/// only receive a result when they hold none of it yet. Changed slots are
/// resent.
pub(super) fn use_held_item_with(
    world: &mut World,
    player: Entity,
    consume: bool,
    results: Vec<ItemStack>,
) {
    let creative = world.get::<GameMode>(player) == Some(&GameMode::Creative);
    let (Some(slot), Some(mut inventory)) = (
        world
            .get::<HeldSlot>(player)
            .map(|slot| usize::from(slot.0)),
        world.get_mut::<MainInventory>(player),
    ) else {
        return;
    };
    let before = inventory.0.slots().to_vec();
    if consume
        && !creative
        && let Some(held) = inventory.0.item_mut(slot)
    {
        *held = held.grow(-1);
    }
    let mut leftovers = Vec::new();
    for result in results {
        let held_empty = inventory.0.item(slot).is_none_or(ItemStack::is_empty);
        if held_empty {
            let _ = inventory.0.set_item(slot, result);
        } else if !creative
            || inventory
                .0
                .first(|stack| stack.item_id() == result.item_id())
                .is_none()
        {
            let (_, rest) = inventory.0.add_item(result);
            if !rest.is_empty() {
                leftovers.push(rest);
            }
        }
    }
    let changed: Vec<(usize, ItemStack)> = inventory
        .0
        .slots()
        .iter()
        .zip(&before)
        .enumerate()
        .filter(|(_, (now, was))| now != was)
        .map(|(index, (now, _))| (index, now.clone()))
        .collect();
    for (index, stack) in &changed {
        send_slot(world, player, *index, stack);
    }
    if let Some(position) = world.get::<Position>(player).map(|p| p.0) {
        for rest in leftovers {
            crate::entity::spawn_item_drop(world, position, rest, Some(player));
        }
    }
}

/// Correct the client's view of the held slot after a refused interaction.
fn resend_held(world: &World, player: Entity) {
    let Some(slot) = world
        .get::<HeldSlot>(player)
        .map(|slot| usize::from(slot.0))
    else {
        return;
    };
    let Some(stack) = world
        .get::<MainInventory>(player)
        .and_then(|inventory| inventory.0.item(slot))
    else {
        return;
    };
    send_slot(world, player, slot, stack);
}

/// Viewers see `mob` eat `held`: `ActorEvent` Feed whose data is the item's
/// network id above [`constants::FEED_EVENT_ITEM_SHIFT`] and its aux value
/// below. The client spawns the item's crumbs at the mob's mouth and plays
/// its eating sound.
pub(crate) fn feed_event(world: &World, mob: Entity, held: &ItemStack) {
    let Some(network_id) = held.item().map(|item| item.network_id()) else {
        return;
    };
    let data = (network_id << constants::FEED_EVENT_ITEM_SHIFT) | i32::from(held.damage as u16);
    broadcast_actor_event(world, mob, EnumsActorEvent::Feed, data);
}

/// Send an actor event about `mob` to its viewers.
pub(crate) fn broadcast_actor_event(world: &World, mob: Entity, event: EnumsActorEvent, data: i32) {
    let (Some(runtime_id), Some(viewers)) =
        (world.get::<RuntimeId>(mob), world.get::<ActorViewers>(mob))
    else {
        return;
    };
    let packet = ActorEventPacket {
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id.0 as u64,
        },
        event_id: event,
        data,
        fire_at_position: None,
    };
    for viewer in &viewers.viewers {
        if let Some(session) = world.get::<PlayerSession>(*viewer) {
            let _ = session.send(McpePacket::from(packet.clone()));
        }
    }
}

/// Set or clear the in-love actor flag (the client draws hearts while it is
/// set) and refresh the flag words viewers receive.
pub(crate) fn set_love_flag(world: &mut World, mob: Entity, on: bool) {
    use jolyne::valentine::actor_data_i_ds as ids;
    let Some(mut flags) = world.get_mut::<ActorFlags>(mob) else {
        return;
    };
    flags
        .update(actor_flags::INLOVE, on)
        .expect("catalogue flag index");
    let words = flags.snapshot();
    let words = words.words();
    let (low, high) = (words[0] as i64, words[1] as i64);
    if let Some(mut metadata) = world.get_mut::<EntityMetadata>(mob) {
        metadata.set_long(ids::RESERVED_0, low);
        metadata.set_long(ids::RESERVED_092, high);
    }
}
