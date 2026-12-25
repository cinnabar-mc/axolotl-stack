//! The allay: its native `AddActor`, the item a player gives it, what it
//! collects and brings, note blocks, dancing and duplication. No capture shows
//! one do any of it; these tests hold it to the rules in `mob::ai::deliver`,
//! `mob::life::{hearing, dancing, allay}` and `mob::interaction::handover`,
//! and to never losing or doubling an item.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{DataItemEntryPayload, EnumsActorEvent};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_rules::ids::Enchantment;

use super::drowned::pool;
use super::facets::{Arena, SURFACE, floor};
use super::hostile::{assert_add_actor_matches, native};
use super::pets::{GROUND, flag, held_count, wait, yard};
use super::raiders;
use crate::entity::components::{
    DroppedItem, GameMode, Health, ItemEntityStack, MainInventory, Position,
};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::{PickupItemsGoal, RandomHoverGoal};
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::life::allay::Allay;
use crate::entity::mob::life::hearing::HeardNoteBlock;
use crate::entity::mob::life::pets;
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::*;
use crate::entity::spawn_item_drop;
use crate::item::ItemStack;
use crate::item::enchant::with_enchantments;
use crate::server::game::{jukebox, utility, world_stack};
use crate::world::rules::{Difficulty, GameRules};

const ALLAY: &str = "minecraft:allay";
const COBBLE: &str = "minecraft:cobblestone";
const SHARD: &str = "minecraft:amethyst_shard";
const ABOVE: DVec3 = DVec3::new(0.5, SURFACE + 1.0, 0.5);

/// An allay beside the player that only moves when it has a reason to.
fn calm_allay(a: &mut Arena, feet: DVec3) -> Entity {
    let allay = a.adult(ALLAY, feet);
    a.world().entity_mut(allay).remove::<RandomHoverGoal>();
    allay
}

fn stack(a: &mut Arena, item: &str, count: u8) -> ItemStack {
    world_stack(a.world(), item, count).expect(item)
}

fn drop_at(a: &mut Arena, feet: DVec3, item: &str, count: u8) -> Entity {
    let stack = stack(a, item, count);
    spawn_item_drop(a.world(), feet, stack, None).unwrap()
}

/// The item in the allay's hand and how many it carries besides.
fn load(a: &mut Arena, allay: Entity) -> (String, u32) {
    let world = a.world();
    let hand = gear::mainhand(world, allay).map_or(String::new(), |item| item.item_id().to_owned());
    let carried = world
        .get::<MobInventory>(allay)
        .unwrap()
        .items()
        .map(|item| u32::from(item.count))
        .sum();
    (hand, carried)
}

/// Put `item` into the allay's hand as if a player had given it.
fn arm(a: &mut Arena, allay: Entity, item: ItemStack) {
    let mut equipment = MobEquipment::default();
    equipment.set(GearSlot::Mainhand, item, true);
    a.world().entity_mut(allay).insert(equipment);
}

fn player_count(a: &mut Arena, item: &str) -> u32 {
    let player = a.player;
    let inventory = a.world().get::<MainInventory>(player).unwrap();
    inventory
        .0
        .slots()
        .iter()
        .filter(|stack| stack.item_id() == item)
        .map(|stack| u32::from(stack.count))
        .sum()
}

/// Every `item` on the ground: where, and how many.
fn ground(a: &mut Arena, item: &str) -> Vec<(DVec3, u32)> {
    let world = a.world();
    world
        .query_filtered::<(&Position, &ItemEntityStack), With<DroppedItem>>()
        .iter(world)
        .filter(|(_, stack)| stack.0.item_id() == item)
        .map(|(position, stack)| (position.0, u32::from(stack.0.count)))
        .collect()
}

fn allays(a: &mut Arena) -> Vec<Entity> {
    let world = a.world();
    world
        .query_filtered::<Entity, With<Allay>>()
        .iter(world)
        .collect()
}

/// Every `item` there is: the player's, on the ground, in the allays' hands
/// and inventories.
fn everywhere(a: &mut Arena, item: &str) -> u32 {
    let mut count = player_count(a, item);
    count += ground(a, item).iter().map(|(_, n)| n).sum::<u32>();
    for allay in allays(a) {
        let (hand, carried) = load(a, allay);
        count += u32::from(hand == item) + carried;
    }
    count
}

fn ambient(a: &mut Arena, mob: Entity) -> String {
    let metadata = a.world().get::<EntityMetadata>(mob).unwrap();
    match metadata.get(ids::AMBIENT_SOUND_EVENT_NAME) {
        Some(DataItemEntryPayload::DataItemStringPayload(name)) => name.value.to_string(),
        other => panic!("ambient sound {other:?}"),
    }
}

/// Play a note in the tick after the last one a listener was known, and wait
/// until it has reached whoever hears it.
fn play_note(a: &mut Arena, block: IVec3) {
    a.ticks(1);
    play_note_now(a, block);
}

fn play_note_now(a: &mut Arena, block: IVec3) {
    utility::play_note_block(a.world(), block);
    a.ticks(18);
}

/// Every flag, attribute and actor data entry of the summon is BDS's: it does
/// not fall, carries a one-slot inventory and is marked as a flyer.
#[test]
fn an_allays_add_actor_matches_the_native_summon() {
    let native = native(
        &include_bytes!("../../../../../bds-extractor/captures/1.26.51/operator/summons/allay.bin")
            [..],
    );
    let mut a = floor(601, Difficulty::Easy, GameMode::Creative);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    let allay = a.adult(ALLAY, feet);
    assert_add_actor_matches(a.world(), ALLAY, allay, &native);
}

/// `interact` (`give_item`, `take_item`), `behavior.follow_owner`,
/// `ambient_sound_interval`: an allay takes one item, sounds like one that has
/// it, and flies after the player who gave it; an empty hand takes the item
/// back and it follows nobody.
#[test]
fn an_allay_keeps_to_the_player_who_gave_it_an_item() {
    let mut a = yard(602, GameMode::Survival);
    let player = a.player;
    let allay = calm_allay(&mut a, ABOVE);
    a.move_player(ABOVE + DVec3::X * 24.0);
    a.ticks(60);
    assert!(a.feet(allay).distance(ABOVE) < 1.0, "it follows a stranger");
    assert_eq!(ambient(&mut a, allay), "ambient");

    a.move_player(GROUND + DVec3::X * 2.0);
    a.hold(COBBLE, 3);
    a.interact(allay);
    assert_eq!(held_count(&mut a), 2, "one item is given");
    assert_eq!(load(&mut a, allay), (COBBLE.to_owned(), 0));
    assert!(pets::owns(a.world(), player, allay));
    a.interact(allay);
    assert_eq!(held_count(&mut a), 2, "its hand is full");
    a.ticks(2);
    assert!(flag(&mut a, allay, actor_flags::USINGITEM));
    a.ticks(constants::AMBIENT_NAME_TICKS);
    assert_eq!(ambient(&mut a, allay), "ambient.tame");

    let far = GROUND + DVec3::X * 24.0;
    a.move_player(far);
    wait(&mut a, 200, "it follows", |a| {
        a.feet(allay).distance(far) < 5.0
    });

    let feet = a.feet(allay);
    a.move_player(feet + DVec3::X * 2.0);
    let slot = a.world().get_mut::<MainInventory>(player).unwrap();
    slot.into_inner().0.set_item(0, ItemStack::empty()).unwrap();
    a.interact(allay);
    assert_eq!(held_count(&mut a), 1, "it gives the item back");
    assert_eq!(load(&mut a, allay), (String::new(), 0));
    assert!(!pets::owns(a.world(), player, allay));
    a.ticks(2);
    assert!(!flag(&mut a, allay, actor_flags::USINGITEM));
}

/// The row's filter: a player who sneaks, or whose hands are both empty while
/// the allay's are, gives and takes nothing; a name tag is given like any item
/// (it names the allay of a player who sneaks).
#[test]
fn a_sneaking_player_uses_the_item_instead() {
    let mut a = yard(603, GameMode::Survival);
    let player = a.player;
    let allay = calm_allay(&mut a, ABOVE);
    a.interact(allay);
    assert_eq!(load(&mut a, allay), (String::new(), 0));
    a.hold(COBBLE, 1);
    let sneak = |a: &mut Arena, sneaking| {
        a.world()
            .entity_mut(player)
            .entry::<crate::entity::components::PlayerState>()
            .or_default()
            .get_mut()
            .sneaking = sneaking;
    };
    sneak(&mut a, true);
    a.interact(allay);
    assert_eq!(held_count(&mut a), 1);
    assert_eq!(load(&mut a, allay), (String::new(), 0));
    sneak(&mut a, false);
    a.hold("minecraft:name_tag", 1);
    a.interact(allay);
    assert_eq!(load(&mut a, allay), ("minecraft:name_tag".to_owned(), 0));
}

/// `behavior.pickup_items`, `behavior.go_and_give_items_to_owner`, `inventory`,
/// `timer`: the allay fetches the kind it holds, nothing else, and throws it to
/// its owner; it picks nothing up for three seconds after a throw.
#[test]
fn an_allay_brings_what_it_collects() {
    let mut a = yard(604, GameMode::Survival);
    let allay = calm_allay(&mut a, ABOVE);
    a.hold(COBBLE, 3);
    a.interact(allay);
    let far = GROUND - DVec3::X * 10.0;
    drop_at(&mut a, far, COBBLE, 5);
    drop_at(&mut a, far, "minecraft:dirt", 3);
    let mut paused = false;
    wait(&mut a, 600, "all five are brought", |a| {
        assert_eq!(everywhere(a, COBBLE), 8, "none is lost or doubled");
        paused |= a.world().get::<PickupItemsGoal>(allay).is_none();
        player_count(a, COBBLE) == 7
    });
    assert!(paused, "a throw stops it from collecting");
    assert_eq!(load(&mut a, allay), (COBBLE.to_owned(), 0));
    assert_eq!(ground(&mut a, "minecraft:dirt")[0].1, 3);
    wait(&mut a, 80, "it collects again", |a| {
        a.world().get::<PickupItemsGoal>(allay).is_some()
    });

    // `mobgriefing` keeps it from the ground, not from what it is given.
    a.world().resource_mut::<GameRules>().mob_griefing = false;
    drop_at(&mut a, far, COBBLE, 1);
    a.ticks(200);
    assert_eq!(ground(&mut a, COBBLE).len(), 1);
}

/// Two allays and a player's reach for one stack in the same ticks, with room
/// for less than all of it: the counts always add up, and what fits nowhere
/// stays on the ground.
#[test]
fn allays_share_a_stack_without_losing_or_doubling_it() {
    let mut a = yard(605, GameMode::Survival);
    a.move_player(GROUND + DVec3::X * 12.0);
    let pair = [ABOVE, ABOVE + DVec3::Z].map(|feet| calm_allay(&mut a, feet));
    for allay in pair {
        let hand = stack(&mut a, COBBLE, 1);
        arm(&mut a, allay, hand);
        let nearly_full = stack(&mut a, COBBLE, 50);
        let mut inventory = a.world().get_mut::<MobInventory>(allay).unwrap();
        assert!(inventory.add(nearly_full).is_empty());
    }
    drop_at(&mut a, GROUND + DVec3::new(-3.0, 0.0, 0.5), COBBLE, 64);
    let all = everywhere(&mut a, COBBLE);
    assert_eq!(all, 2 + 100 + 64);
    wait(&mut a, 200, "both fill up", |a| {
        assert_eq!(everywhere(a, COBBLE), all);
        pair.iter().all(|allay| load(a, *allay).1 == 64)
    });
    a.ticks(40);
    assert_eq!(everywhere(&mut a, COBBLE), all);
    let left: u32 = ground(&mut a, COBBLE).iter().map(|(_, n)| n).sum();
    assert_eq!(left, 64 - 28, "the rest stays on the ground");
}

/// A dying allay drops what it holds and what it carries, once; a dead one
/// takes nothing more.
#[test]
fn a_dying_allay_drops_everything_it_has() {
    let mut a = yard(606, GameMode::Survival);
    a.move_player(GROUND + DVec3::X * 12.0);
    let allay = calm_allay(&mut a, ABOVE);
    let hand = stack(&mut a, COBBLE, 1);
    arm(&mut a, allay, hand);
    let carried = stack(&mut a, COBBLE, 10);
    let mut inventory = a.world().get_mut::<MobInventory>(allay).unwrap();
    assert!(inventory.add(carried).is_empty());
    combat::hurt_mob(
        a.world(),
        allay,
        raiders::hit(100.0, ActorDamageCause::EntityAttack, None),
    );
    assert_eq!(
        ground(&mut a, COBBLE).iter().map(|(_, n)| n).sum::<u32>(),
        11
    );
    a.ticks(40);
    assert!(a.world().get_entity(allay).is_err());
    assert_eq!(everywhere(&mut a, COBBLE), 11);
}

/// `vibration_listener`, `behavior.stay_near_noteblock`,
/// `behavior.go_and_give_items_to_noteblock`: an allay that hears a note block
/// brings it the items, not its owner, and ignores every other one; after 30
/// seconds without a note it goes back to its owner.
#[test]
fn an_allay_serves_the_note_block_it_heard() {
    let mut a = yard(607, GameMode::Survival);
    let near = IVec3::new(-10, 64, 0);
    let other = IVec3::new(0, 64, 8);
    a.set_block(near, "minecraft:noteblock");
    a.set_block(other, "minecraft:noteblock");
    let allay = calm_allay(&mut a, ABOVE);
    a.hold(COBBLE, 1);
    a.interact(allay);
    // It hears the note before it has anything to bring its owner.
    play_note(&mut a, near);
    let carried = stack(&mut a, COBBLE, 4);
    let mut inventory = a.world().get_mut::<MobInventory>(allay).unwrap();
    assert!(inventory.add(carried).is_empty());
    play_note(&mut a, other);
    wait(&mut a, 200, "it throws everything", |a| {
        load(a, allay).1 == 0
    });
    let heard = *a.world().get::<HeardNoteBlock>(allay).unwrap();
    assert_eq!(heard.block, near, "it keeps to the first");
    a.ticks(20);
    let place = near.as_dvec3() + DVec3::splat(0.5);
    let brought = ground(&mut a, COBBLE);
    assert_eq!(brought.iter().map(|(_, n)| n).sum::<u32>(), 4);
    assert!(
        brought.iter().all(|(at, _)| at.distance(place) < 5.0),
        "{brought:?}"
    );

    // Its owner is far: it stays by the block until it forgets it.
    let far = GROUND + DVec3::X * 20.0;
    a.move_player(far);
    let hears = a.world().get::<HeardNoteBlock>(allay).unwrap().tick;
    let now = |a: &mut Arena| a.world().resource::<crate::ecs::TickCounter>().current;
    while now(&mut a) < hears + 590 {
        a.ticks(1);
        assert!(a.feet(allay).distance(place) < 12.0, "it left too early");
    }
    wait(&mut a, 300, "it goes back to its owner", |a| {
        a.feet(allay).distance(far) < 6.0
    });
}

/// A note is heard within 16 blocks, unless wool is on the way.
#[test]
fn wool_and_distance_hide_a_note() {
    let mut a = yard(608, GameMode::Survival);
    let allay = calm_allay(&mut a, ABOVE);
    let [walled, far, open] = [
        IVec3::new(-6, 65, 0),
        IVec3::new(-16, 64, -16),
        IVec3::new(0, 64, 9),
    ];
    for block in [walled, far, open] {
        a.set_block(block, "minecraft:noteblock");
    }
    a.set_block(IVec3::new(-3, 65, 0), "minecraft:white_wool");
    for silent in [walled, far] {
        play_note(&mut a, silent);
        assert!(a.world().get::<HeardNoteBlock>(allay).is_none(), "{silent}");
    }
    // Both in one tick: the nearer one is muffled, the other is heard.
    utility::play_note_block(a.world(), walled);
    play_note_now(&mut a, open);
    let heard = a.world().get::<HeardNoteBlock>(allay).unwrap();
    assert_eq!(heard.block, open);
}

/// An allay dances while a jukebox near it plays. With an amethyst shard a
/// dancing one becomes two, and neither does so again for five minutes: the
/// next shard is an item like any other.
#[test]
fn a_dancing_allay_is_duplicated_with_an_amethyst_shard() {
    let mut a = yard(609, GameMode::Survival);
    let player = a.player;
    let allay = calm_allay(&mut a, ABOVE);
    let block = IVec3::new(4, 64, 0);
    a.set_block(block, "minecraft:jukebox");
    a.hold("minecraft:music_disc_11", 1);
    assert!(jukebox::use_jukebox(a.world(), player, block, 1));
    a.ticks(2);
    assert!(flag(&mut a, allay, actor_flags::DANCING));

    a.hold(SHARD, 2);
    a.packets();
    a.interact(allay);
    assert_eq!(held_count(&mut a), 1);
    let both = allays(&mut a);
    assert_eq!(both.len(), 2);
    let hearts = a
        .packets()
        .iter()
        .filter(|packet| {
            matches!(packet, McpePacketData::ActorEventPacket(event)
                if event.event_id == EnumsActorEvent::LoveHearts)
        })
        .count();
    assert_eq!(hearts, 1);
    a.ticks(2);
    for one in both {
        a.interact(one);
        assert_eq!(allays(&mut a).len(), 2, "too soon");
    }
    assert_eq!(held_count(&mut a), 0, "one of them took it");

    let ready = a.world().get::<Allay>(allay).unwrap().duplicates_at;
    let now = a.world().resource::<crate::ecs::TickCounter>().current;
    assert!((5990..=6000).contains(&(ready - now)), "{}", ready - now);

    // An empty hand takes the disc out, and the dance ends.
    assert!(jukebox::use_jukebox(a.world(), player, block, 1));
    a.ticks(2);
    assert!(!flag(&mut a, allay, actor_flags::DANCING));
}

/// A dance ends with the disc, although BDS sends nothing then.
#[test]
fn a_dance_ends_with_the_disc() {
    let mut a = yard(610, GameMode::Survival);
    let player = a.player;
    let allay = calm_allay(&mut a, ABOVE);
    let block = IVec3::new(4, 64, 0);
    a.set_block(block, "minecraft:jukebox");
    a.hold("minecraft:music_disc_11", 1);
    assert!(jukebox::use_jukebox(a.world(), player, block, 1));
    let mut danced = 0;
    for _ in 0..71 * 20 + 40 {
        a.ticks(1);
        danced += u32::from(flag(&mut a, allay, actor_flags::DANCING));
    }
    assert!((72 * 20 - 2..=72 * 20 + 2).contains(&danced), "{danced}");
}

/// A saved allay comes back with its item, what it carries, its player and its
/// cooldown.
#[test]
fn a_saved_allay_keeps_what_it_has() {
    let mut a = yard(611, GameMode::Survival);
    let player = a.player;
    let allay = calm_allay(&mut a, ABOVE);
    a.hold(COBBLE, 1);
    a.interact(allay);
    let carried = stack(&mut a, COBBLE, 9);
    let mut inventory = a.world().get_mut::<MobInventory>(allay).unwrap();
    assert!(inventory.add(carried).is_empty());
    let now = a.world().resource::<crate::ecs::TickCounter>().current;
    a.world().get_mut::<Allay>(allay).unwrap().duplicates_at = now + 1234;
    let nbt = encode_for_tests(a.world(), allay);
    a.world().despawn(allay);

    let restored = restore_mob(a.world(), &nbt).unwrap();
    assert_eq!(load(&mut a, restored), (COBBLE.to_owned(), 9));
    assert!(pets::owns(a.world(), player, restored));
    let ready = a.world().get::<Allay>(restored).unwrap().duplicates_at;
    assert_eq!(ready, now + 1234);
}

/// `behavior.float`: an allay sunk in water comes up again.
#[test]
fn an_allay_comes_up_from_under_water() {
    let mut a = pool(614, GameMode::Creative, false);
    let allay = calm_allay(&mut a, DVec3::new(11.5, 65.0, 0.5));
    wait(&mut a, 200, "it comes up", |a| a.feet(allay).y > 70.0);
}

/// `behavior.panic`, `damage_sensor`: the player an allay keeps to cannot hurt
/// it; it flees from one who can.
#[test]
fn an_allay_is_hurt_by_strangers_only() {
    let mut a = yard(615, GameMode::Survival);
    let player = a.player;
    let allay = calm_allay(&mut a, ABOVE);
    a.hold(COBBLE, 2);
    a.interact(allay);
    let punch =
        |a: &mut Arena| combat::player_attack(a.world(), player, allay, &Default::default());
    let health = |a: &mut Arena| a.world().get::<Health>(allay).unwrap().current;
    punch(&mut a);
    assert_eq!(health(&mut a), 20.0, "its owner's hits do nothing");
    pets::set_keeper(a.world(), allay, None);
    punch(&mut a);
    assert!(health(&mut a) < 20.0);
    wait(&mut a, 20, "it panics", |a| {
        let brain = a.world().get::<MobBrain>(allay);
        brain.is_some_and(MobBrain::is_panicking)
    });
}

/// A hurt allay heals 2 health a second.
#[test]
fn a_hurt_allay_heals() {
    let mut a = yard(612, GameMode::Survival);
    let allay = calm_allay(&mut a, ABOVE);
    a.world().get_mut::<Health>(allay).unwrap().current = 5.0;
    a.ticks(40);
    let health = a.world().get::<Health>(allay).unwrap().current;
    assert_eq!(health, 9.0);
}

/// The same item with other enchantments is the same kind, but only one that
/// does not stack fits: the second waits on the ground.
#[test]
fn an_allay_carries_one_sword_at_a_time() {
    let mut a = yard(613, GameMode::Survival);
    a.move_player(GROUND + DVec3::X * 12.0);
    let allay = calm_allay(&mut a, ABOVE);
    let sword = "minecraft:iron_sword";
    let plain = stack(&mut a, sword, 1);
    arm(&mut a, allay, plain.clone());
    let sharp = with_enchantments(&plain, [(Enchantment::Sharpness, 2)]);
    for item in [sharp, plain] {
        spawn_item_drop(a.world(), GROUND - DVec3::X * 3.0, item, None).unwrap();
    }
    drop_at(&mut a, GROUND - DVec3::X * 3.0, "minecraft:stone_sword", 1);
    wait(&mut a, 200, "it takes one", |a| load(a, allay).1 == 1);
    a.ticks(60);
    assert_eq!(load(&mut a, allay), (sword.to_owned(), 1));
    assert_eq!(ground(&mut a, sword).len(), 1);
    assert_eq!(ground(&mut a, "minecraft:stone_sword").len(), 1);
}
