//! Leads and name tags, through the packets a player sends and the server
//! tick.
//!
//! `testdata/bds-1.26.51-lead-name-tag.jsonl` is cut from a client recording
//! of BDS 1.26.51 (behind Endstone 0.11.12, 2026-10-30): a survival player at
//! (0.5, -60, 0.5) puts a cow at (2.5, -60, 2.5) on a lead, ties it to a
//! fence at (-2, -60, 0), clicks the fence again with its second lead, has
//! the fence broken by `/setblock … air destroy`, and then uses first a plain
//! and then a renamed name tag on a cow at (3.5, -60, 0.5). The `bds_` tests
//! send the recorded client packets to our server set up the same way and
//! compare the answers. Not compared: BDS's `MOVING` flag, which no mob of
//! ours has.

use bevy_ecs::prelude::*;
use bevy_ecs::system::RunSystemOnce;
use glam::{DVec3, IVec3};
use jolyne::valentine::bedrock::codec::BedrockCodec;
use jolyne::valentine::types::{
    ActorRuntimeId, DataItemEntryPayload,
    EnumsItemUseOnActorInventoryTransactionActionType as ActionType,
    InventoryTransactionPacketTransaction, ItemUseOnActorInventoryTransaction,
};
use jolyne::valentine::{
    AddActorPacket, LevelSoundEventPacket, McpePacket, McpePacketData, actor_data_i_ds as ids,
    actor_flags,
};
use unastar_data::actor_components::ActorComponent;
use unastar_rules::filter::Filter;

use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    GameMode, HeldSlot, ItemEntityStack, MainInventory, PhysicsBody, PlayerState, Position,
    Rotation, RuntimeId, Velocity,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::{Hit, hurt_mob};
use crate::entity::mob::components::riding::RidersDue;
use crate::entity::mob::components::spawn_entity::{
    SpawnEntityConfig, SpawnEntityTimers, SpawnRule, SpawnTimer, Spawned,
};
use crate::entity::mob::components::{
    InteractConfig, KnockbackPower, LeashRules, LeashableToConfig, NameableConfig,
};
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::gear::{GearSlot, put_in_slot};
use crate::entity::mob::interaction::actions::MobActionQueue;
use crate::entity::mob::interaction::naming::CustomName;
use crate::entity::mob::leash::knot::{self, LeashKnot};
use crate::entity::mob::leash::{self, HOLDER_SEARCH_TICKS, Leashed, tick_leashes};
use crate::entity::mob::persistence::{restore_mob, snapshot_chunks, unload_mob};
use crate::entity::mob::state::Persistent;
use crate::entity::mob::{ActorReference, MobRegistry, SpawnCause, spawn_mob, spawn_mob_as};
use crate::item::ItemStack;
use crate::item::enchant::with_custom_name;
use crate::server::game::capture_replay::{FEET, Replay, SESSION, decode};
use crate::server::game::world_stack;
use crate::storage::StoredActor;
use crate::world::ChunkManager;
use crate::world::ecs::{ChunkPosition, PendingActorRestore};

const BDS: &str = include_str!("../testdata/bds-1.26.51-lead-name-tag.jsonl");
const COW: &str = "minecraft:cow";
const SULFUR_CUBE: &str = "minecraft:sulfur_cube";
const LEAD: &str = "minecraft:lead";
const NAME_TAG: &str = "minecraft:name_tag";
const FENCE: IVec3 = IVec3::new(-2, -60, 0);
const COW_FEET: DVec3 = DVec3::new(2.5, -60.0, 2.5);

/// The recorded packets, by their number in the recording.
fn recorded(seq: u64) -> McpePacketData {
    let row = rows().find(|row| row["seq"] == seq).unwrap();
    decode(row["hex"].as_str().unwrap())
}

fn rows() -> impl Iterator<Item = serde_json::Value> {
    BDS.lines().map(|line| serde_json::from_str(line).unwrap())
}

/// Send the recorded transaction `seq`, aimed at our `target`.
fn send(h: &mut Replay, seq: u64, target: Option<Entity>) {
    let McpePacketData::InventoryTransactionPacket(mut packet) = recorded(seq) else {
        panic!("{seq} is no transaction");
    };
    if let InventoryTransactionPacketTransaction::ItemUseOnActorInventoryTransaction(on_actor) =
        &mut packet.transaction
    {
        on_actor.runtime_id = actor_id(h.world(), target.unwrap());
    }
    h.route(McpePacket::from(packet));
}

fn actor_id(world: &World, actor: Entity) -> ActorRuntimeId {
    ActorRuntimeId {
        actor_runtime_id: unique(world, actor) as u64,
    }
}

/// The id viewers know an actor of ours by, runtime and unique.
fn unique(world: &World, actor: Entity) -> i64 {
    world.get::<RuntimeId>(actor).unwrap().0
}

/// Interact with (or hit) an actor with the selected slot.
fn act(h: &mut Replay, target: Entity, action_type: ActionType) {
    let player = h.player;
    let slot = h.world().get::<HeldSlot>(player).unwrap().0;
    let transaction = ItemUseOnActorInventoryTransaction {
        runtime_id: actor_id(h.world(), target),
        action_type,
        slot: i32::from(slot),
        ..Default::default()
    };
    h.world()
        .resource_mut::<MobActionQueue>()
        .0
        .push((player, transaction));
    h.tick();
}

fn interact(h: &mut Replay, target: Entity) {
    act(h, target, ActionType::Interact);
}

/// An adult of `identifier` that stays where it is put and brings no young
/// (one ocelot in seven has two kittens).
fn adult(h: &mut Replay, identifier: &str, feet: DVec3) -> Entity {
    let mob = thinking_adult(h, identifier, feet);
    h.world()
        .entity_mut(mob)
        .remove::<(MobBrain, SpawnEntityConfig, SpawnEntityTimers)>();
    mob
}

/// The adult groups hold `minecraft:leashable_to`; the spawn event picks the
/// age at random.
fn thinking_adult(h: &mut Replay, identifier: &str, feet: DVec3) -> Entity {
    if identifier == SULFUR_CUBE {
        return cube_with_a_block(h, feet);
    }
    let adults_differ = definitions_with(h, ActorComponent::LeashableTo)
        .iter()
        .any(|id| id == identifier);
    for _ in 0..500 {
        let mob = spawn_mob(h.world(), identifier, feet, 0.0, SpawnCause::Spawned)
            .unwrap_or_else(|error| panic!("{identifier}: {error}"));
        let is_adult = !adults_differ || h.world().get::<LeashableToConfig>(mob).is_some();
        // One spider in a hundred brings a rider.
        if is_adult && h.world().get::<RidersDue>(mob).is_none() {
            return mob;
        }
        h.world().despawn(mob);
    }
    panic!("no adult {identifier} in 500 spawns");
}

/// A grown sulfur cube that has absorbed a block: only such a one can be on a
/// lead or hold one.
fn cube_with_a_block(h: &mut Replay, feet: DVec3) -> Entity {
    let grown: ActorReference = format!("{SULFUR_CUBE}<minecraft:spawn_medium>")
        .parse()
        .unwrap();
    let world = h.world();
    let cube = spawn_mob_as(world, &grown, feet, 0.0, SpawnCause::Spawned).unwrap();
    h.tick();
    let clay = world_stack(h.world(), "minecraft:clay", 1).unwrap();
    put_in_slot(h.world(), cube, GearSlot::Mainhand, clay);
    for _ in 0..5 {
        h.tick();
    }
    let mut cube = h.world().entity_mut(cube);
    assert!(cube.contains::<LeashableToConfig>(), "it took the block");
    cube.insert((Position(feet), Velocity(DVec3::ZERO)));
    cube.id()
}

/// The spawnable mobs whose definition has `component`, in its base or in a
/// group. An alias is listed under the actor it spawns.
fn definitions_with(h: &mut Replay, component: ActorComponent) -> Vec<String> {
    let registry = h.world().resource::<MobRegistry>().clone();
    registry
        .identifiers()
        .filter(|id| {
            let archetype = registry.get(id).unwrap();
            let source = &archetype.source;
            *archetype.identifier == **id
                && (source.components.contains_key(component.name())
                    || source
                        .component_groups
                        .values()
                        .any(|group| group.contains_key(component.name())))
        })
        .map(str::to_owned)
        .collect()
}

fn hold(h: &mut Replay, item: &str, count: u8) {
    let stack = world_stack(h.world(), item, count).unwrap();
    h.put(0, stack);
    h.select(0);
}

/// Run a command as the player, an operator.
fn command(h: &mut Replay, line: &str) {
    let player = h.player;
    let output = crate::command::run_as_player(h.world(), player, line).unwrap();
    assert!(output.is_success(), "{line}: {output:?}");
}

/// Select a slot with nothing in it.
fn empty_hand(h: &mut Replay) {
    h.put(8, ItemStack::empty());
    h.select(8);
}

fn count(h: &mut Replay, slot: usize) -> u8 {
    let player = h.player;
    let inventory = h.world().get::<MainInventory>(player).unwrap();
    inventory
        .0
        .item(slot)
        .filter(|stack| !stack.is_empty())
        .map_or(0, |stack| stack.count)
}

/// Where the leads on the ground are.
fn dropped_leads(h: &mut Replay) -> Vec<DVec3> {
    let world = h.world();
    world
        .query::<(&ItemEntityStack, &Position, &PhysicsBody)>()
        .iter(world)
        .filter(|(stack, ..)| stack.0.item_id() == LEAD)
        .map(|(_, position, body)| position.0 + DVec3::Y * body.network_y_offset)
        .collect()
}

fn long(world: &World, actor: Entity, key: u32) -> i64 {
    match world.get::<EntityMetadata>(actor).unwrap().get(key) {
        Some(DataItemEntryPayload::DataItemInt64Payload(row)) => row.value,
        other => panic!("{key} is {other:?}"),
    }
}

fn flag(world: &World, actor: Entity, flag: u32) -> bool {
    world.get::<ActorFlags>(actor).unwrap().get(flag).unwrap()
}

fn holder(h: &mut Replay, mob: Entity) -> Option<Entity> {
    h.world().get::<Leashed>(mob).and_then(|lead| lead.holder)
}

/// A long row of an actor data packet.
fn data_long(packet: &McpePacketData, key: u32) -> Option<i64> {
    let McpePacketData::SetActorDataPacket(data) = packet else {
        return None;
    };
    data.actor_data
        .data
        .iter()
        .find_map(|entry| match &entry.payload {
            DataItemEntryPayload::DataItemInt64Payload(row) if entry.id == key => Some(row.value),
            _ => None,
        })
}

/// The name row of an actor data packet.
fn shown_name(packet: &McpePacketData) -> Option<DataItemEntryPayload> {
    let McpePacketData::SetActorDataPacket(data) = packet else {
        return None;
    };
    data.actor_data
        .data
        .iter()
        .find(|entry| entry.id == ids::NAME)
        .map(|entry| entry.payload.clone())
}

/// The flags two recorded actor data packets differ in, but `MOVING`.
fn recorded_flag_change(before: u64, after: u64) -> i64 {
    let flags = |seq| data_long(&recorded(seq), ids::RESERVED_0).unwrap();
    (flags(before) ^ flags(after)) & !(1 << actor_flags::MOVING)
}

/// The only packet of ours `pick` picks.
fn only<T>(packets: &[McpePacketData], pick: impl Fn(&McpePacketData) -> Option<T>) -> T {
    let mut picked: Vec<T> = packets.iter().filter_map(pick).collect();
    assert_eq!(picked.len(), 1, "in {packets:#?}");
    picked.remove(0)
}

fn sound_named(packet: &McpePacketData, name: &str) -> Option<LevelSoundEventPacket> {
    match packet {
        McpePacketData::LevelSoundEventPacket(sound) if &*sound.sound_event == name => {
            Some(sound.clone())
        }
        _ => None,
    }
}

/// Our sound of `packets` is the recorded one: the same name, place and
/// (missing) source.
fn assert_sound(packets: &[McpePacketData], seq: u64) {
    let McpePacketData::LevelSoundEventPacket(mut bds) = recorded(seq) else {
        panic!("{seq} is no sound");
    };
    let ours = only(packets, |packet| sound_named(packet, &bds.sound_event));
    for (ours, bds) in [
        (ours.position.x, bds.position.x),
        (ours.position.y, bds.position.y),
        (ours.position.z, bds.position.z),
    ] {
        assert!((ours - bds).abs() < 1.0e-3, "{seq}: {ours} against {bds}");
    }
    bds.position = ours.position.clone();
    assert_eq!(ours, bds, "sound {seq}");
}

/// The interaction event and the arm swing of `packets` are the recorded
/// ones, about our player and `target`.
fn assert_interaction(packets: &[McpePacketData], event: u64, swing: u64, target: i64) {
    use jolyne::valentine::types::LegacyTelemetryEventPacketEventData as EventData;
    let McpePacketData::LegacyTelemetryEventPacket(mut bds) = recorded(event) else {
        panic!("{event} is no event");
    };
    bds.target_actor_id.actor_unique_id = SESSION as i64;
    let EventData::Interaction(interaction) = &mut bds.event_data else {
        panic!("{event} is no interaction");
    };
    interaction.interacted_entity_id = target;
    let ours = only(packets, |packet| match packet {
        McpePacketData::LegacyTelemetryEventPacket(event) => Some(event.clone()),
        _ => None,
    });
    assert_eq!(ours, bds);
    let McpePacketData::AnimatePacket(mut bds) = recorded(swing) else {
        panic!("{swing} is no swing");
    };
    bds.target_actor_runtime_id.actor_runtime_id = SESSION;
    let ours = only(packets, |packet| match packet {
        McpePacketData::AnimatePacket(swing) => Some(swing.clone()),
        _ => None,
    });
    assert_eq!(ours, bds);
}

/// A player with two leads beside a cow and a fence, as in the recording.
fn pasture() -> (Replay, Entity) {
    let mut h = Replay::new();
    h.set(FENCE, "minecraft:oak_fence");
    let cow = adult(&mut h, COW, COW_FEET);
    hold(&mut h, LEAD, 2);
    h.tick();
    h.drain();
    (h, cow)
}

/// Move the player to where nothing dropped in the pasture reaches it.
fn step_away(h: &mut Replay) {
    let player = h.player;
    h.world().get_mut::<Position>(player).unwrap().0.x -= 8.0;
}

/// Tick until `done`, and not a tick longer. The holders of loaded leads are
/// looked for at multiples of [`HOLDER_SEARCH_TICKS`], and which tick a test
/// starts at depends on how long its world took to load.
fn search_until(h: &mut Replay, mut done: impl FnMut(&mut Replay) -> bool) {
    for _ in 0..2 * HOLDER_SEARCH_TICKS {
        if done(h) {
            return;
        }
        h.tick();
    }
    panic!("not within two searches for holders");
}

/// Take the fence away and run what that queued.
fn break_fence(h: &mut Replay) {
    h.set(FENCE, "minecraft:air");
    h.world().flush();
}

#[test]
fn bds_a_lead_leashes_the_cow_and_is_used_up() {
    let (mut h, cow) = pasture();
    // The recorded cow had stood there for a while; a new one starts to
    // breathe, and shows the flag for it, in the tick after its first.
    h.tick();
    h.drain();
    let id = unique(h.world(), cow);
    let before = long(h.world(), cow, ids::RESERVED_0);
    send(&mut h, 376, Some(cow));
    h.tick();
    let packets = h.drain();
    assert_interaction(&packets, 378, 379, id);
    assert_sound(&packets, 386);
    // The holder is the player: BDS sent its unique id.
    let McpePacketData::LegacyTelemetryEventPacket(event) = recorded(378) else {
        panic!("378 is an event");
    };
    assert_eq!(
        data_long(&recorded(387), ids::LEASH_HOLDER),
        Some(event.target_actor_id.actor_unique_id)
    );
    let shown = only(&packets, |packet| data_long(packet, ids::LEASH_HOLDER));
    assert_eq!(shown, SESSION as i64);
    let after = long(h.world(), cow, ids::RESERVED_0);
    assert_eq!(before ^ after, recorded_flag_change(331, 387));
    assert_eq!(before ^ after, 1 << actor_flags::LEASHED);
    assert_eq!(count(&mut h, 0), 1);
    let player = h.player;
    assert_eq!(holder(&mut h, cow), Some(player));
    assert!(h.world().get::<Persistent>(cow).is_some());
}

#[test]
fn bds_a_fence_takes_the_led_cow_and_its_knot_goes_with_it() {
    let (mut h, cow) = pasture();
    send(&mut h, 376, Some(cow));
    h.tick();
    h.drain();

    // The click ties the cow to a new knot. The second lead stays.
    send(&mut h, 410, None);
    h.tick();
    let packets = h.drain();
    let knot = holder(&mut h, cow).unwrap();
    let knot_id = unique(h.world(), knot);
    let McpePacketData::AddActorPacket(mut bds) = recorded(418) else {
        panic!("418 is an AddActor");
    };
    bds.target_actor_id.actor_unique_id = knot_id;
    bds.target_runtime_id.actor_runtime_id = knot_id as u64;
    let ours = only(&packets, |packet| match packet {
        McpePacketData::AddActorPacket(actor) if &*actor.actor_type == knot::IDENTIFIER => {
            Some(actor.clone())
        }
        _ => None,
    });
    assert_eq!(ours, bds);
    assert_sound(&packets, 419);
    let shown = only(&packets, |packet| data_long(packet, ids::LEASH_HOLDER));
    assert_eq!(shown, knot_id);
    assert_eq!(count(&mut h, 0), 1);

    // The next click, with no mob led, changes nothing.
    send(&mut h, 535, None);
    h.tick();
    h.drain();
    assert_eq!(holder(&mut h, cow), Some(knot));
    assert_eq!(count(&mut h, 0), 1);

    // The cow stands where the recorded one stood when the fence broke.
    let McpePacketData::MoveActorDeltaPacket(moved) = recorded(615) else {
        panic!("615 is a move");
    };
    let feet = DVec3::new(
        f64::from(moved.move_data.new_position_x.unwrap()),
        -60.0,
        f64::from(moved.move_data.new_position_z.unwrap()),
    );
    h.world().get_mut::<Position>(cow).unwrap().0 = feet;
    break_fence(&mut h);
    let McpePacketData::AddItemActorPacket(lead) = recorded(624) else {
        panic!("624 is an item");
    };
    let at = DVec3::new(
        f64::from(lead.position.x),
        f64::from(lead.position.y),
        f64::from(lead.position.z),
    );
    let dropped = dropped_leads(&mut h);
    assert_eq!(dropped.len(), 1);
    assert!(dropped[0].distance(at) < 1.0e-3, "{} at {at}", dropped[0]);
    h.tick();
    let packets = h.drain();
    let McpePacketData::ActorEventPacket(mut bds) = recorded(617) else {
        panic!("617 is an event");
    };
    bds.target_runtime_id = actor_id(h.world(), cow);
    let ours = only(&packets, |packet| match packet {
        McpePacketData::ActorEventPacket(event)
            if event.target_runtime_id == bds.target_runtime_id =>
        {
            Some(event.clone())
        }
        _ => None,
    });
    assert_eq!(ours, bds);
    assert_sound(&packets, 625);
    let removed = only(&packets, |packet| match packet {
        McpePacketData::RemoveActorPacket(gone) => Some(gone.target_actor_id.actor_unique_id),
        _ => None,
    });
    assert_eq!(removed, knot_id);
    let shown = only(&packets, |packet| data_long(packet, ids::LEASH_HOLDER));
    assert_eq!(Some(shown), data_long(&recorded(626), ids::LEASH_HOLDER));
    assert!(!flag(h.world(), cow, actor_flags::LEASHED));
    assert!(h.world().get::<Leashed>(cow).is_none());
    assert!(knot::at(h.world(), FENCE).is_none());
}

/// Whatever takes the fence away takes its knots with it: a plugin too, and
/// the knots `/summon` put there beside the first.
#[test]
fn every_knot_goes_with_a_fence_a_plugin_takes_away() {
    let (mut h, cow) = pasture();
    for _ in 0..2 {
        command(&mut h, "/summon minecraft:leash_knot -2 -60 0");
    }
    let world = h.world();
    let knots: Vec<Entity> = world
        .query_filtered::<Entity, With<LeashKnot>>()
        .iter(world)
        .collect();
    assert_eq!(knots.len(), 2);
    for &post in &knots {
        let id = unique(h.world(), post) as u64;
        assert_eq!(knot::by_runtime_id(h.world(), id), Some(post));
        // The cow ends up on the last one.
        assert!(leash::attach(h.world(), cow, post));
    }
    let air = *crate::world::chunk::blocks::AIR;
    h.world()
        .resource_mut::<crate::ecs::events::ActionQueue>()
        .push(crate::ecs::events::PluginAction::SetBlock {
            position: FENCE.into(),
            block_id: air,
        });
    h.tick();
    for post in knots {
        assert!(h.world().get_entity(post).is_err());
    }
    assert!(knot::at(h.world(), FENCE).is_none());
    assert!(h.world().get::<Leashed>(cow).is_none());
    assert_eq!(dropped_leads(&mut h).len(), 1);
}

#[test]
fn bds_a_renamed_name_tag_names_the_cow_and_a_plain_one_does_nothing() {
    let mut h = Replay::new();
    let cow = adult(&mut h, COW, DVec3::new(3.5, -60.0, 0.5));
    let id = unique(h.world(), cow);
    let tag = world_stack(h.world(), NAME_TAG, 1).unwrap();
    h.put(1, tag.clone());
    h.select(1);
    h.tick();
    h.drain();

    send(&mut h, 873, Some(cow));
    h.tick();
    for packet in h.drain() {
        assert!(
            !matches!(
                packet,
                McpePacketData::LegacyTelemetryEventPacket(_) | McpePacketData::AnimatePacket(_)
            ) && shown_name(&packet).is_none(),
            "a plain tag sent {packet:?}"
        );
    }
    assert_eq!(count(&mut h, 1), 1);
    assert!(h.world().get::<CustomName>(cow).is_none());

    let bds_name = shown_name(&recorded(979)).unwrap();
    let DataItemEntryPayload::DataItemStringPayload(name) = &bds_name else {
        panic!("a name is a string");
    };
    h.put(1, with_custom_name(&tag, Some(&*name.value)));
    let before = long(h.world(), cow, ids::RESERVED_0);
    send(&mut h, 967, Some(cow));
    h.tick();
    let packets = h.drain();
    assert_interaction(&packets, 971, 972, id);
    assert_eq!(only(&packets, shown_name), bds_name);
    let after = long(h.world(), cow, ids::RESERVED_0);
    assert_eq!(before ^ after, recorded_flag_change(839, 979));
    assert_eq!(count(&mut h, 1), 0);
    assert!(h.world().get::<Persistent>(cow).is_some());
}

#[test]
fn bds_a_summoned_knot_has_the_captured_actor_data() {
    let bytes = include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/leash_knot.bin"
    );
    let mut input = &bytes[1..];
    let mut native = AddActorPacket::decode(&mut input, ()).unwrap();
    assert!(input.is_empty());
    let mut h = Replay::new();
    let player = h.player;
    let output =
        crate::command::run_as_player(h.world(), player, "/summon minecraft:leash_knot 2 -60 2");
    let world = h.world();
    let mut knots =
        world.query_filtered::<(&Position, &RuntimeId, &EntityMetadata), With<LeashKnot>>();
    let (position, runtime_id, metadata) = knots
        .single(world)
        .unwrap_or_else(|error| panic!("{error}: {output:?}"));
    native.position.x = position.0.x as f32;
    native.position.y = position.0.y as f32;
    native.position.z = position.0.z as f32;
    native.target_actor_id.actor_unique_id = runtime_id.0;
    native.target_runtime_id.actor_runtime_id = runtime_id.0 as u64;
    assert_eq!(
        knot::add_actor_packet(runtime_id.0, position.0, metadata),
        native
    );
}

/// The recorded cow was tied 4.48 blocks from its knot, past the soft
/// distance of 4, and set off at once; the player in its way held it up.
#[test]
fn bds_a_tied_cow_walks_to_its_knot_at_full_speed_past_the_soft_distance() {
    let mut last = (COW_FEET.x, COW_FEET.z);
    let mut top = 0.0f64;
    for row in rows().take_while(|row| row["seq"].as_u64().unwrap() <= 462) {
        let McpePacketData::MoveActorDeltaPacket(packet) = decode(row["hex"].as_str().unwrap())
        else {
            continue;
        };
        let axis = |new: Option<f32>, last: f64| new.map_or(last, f64::from);
        let now = (
            axis(packet.move_data.new_position_x, last.0),
            axis(packet.move_data.new_position_z, last.1),
        );
        top = top.max((now.0 - last.0).hypot(now.1 - last.1));
        last = now;
    }

    let mut h = Replay::new();
    h.set(FENCE, "minecraft:oak_fence");
    let cow = thinking_adult(&mut h, COW, COW_FEET);
    let post = knot::tie(h.world(), FENCE);
    assert!(leash::attach(h.world(), cow, post));
    let at = h.world().get::<Position>(post).unwrap().0;
    let soft = h.world().get::<Leashed>(cow).unwrap().rules.soft_distance;
    let mut feet = COW_FEET;
    let mut ours = 0.0f64;
    for _ in 0..40 {
        h.tick();
        let now = h.world().get::<Position>(cow).unwrap().0;
        ours = ours.max(now.with_y(0.0).distance(feet.with_y(0.0)));
        feet = now;
        if feet.distance(at) < soft - 0.7 {
            break;
        }
    }
    assert!(
        feet.distance(at) < soft - 0.7,
        "stopped {} from the knot",
        feet.distance(at)
    );
    assert!((ours - top).abs() < 0.01, "{ours} per tick, BDS {top}");
}

/// Every pull of `measured/technical/lead_pull.json`: a cow, a wolf and a camel that
/// stand and face +z, their holder so far to -z of them, feet to feet, and so far up.
#[test]
fn bds_a_lead_pulls_from_the_front_of_the_mob_to_its_holders_middle() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/lead_pull.json"
    ))
    .unwrap();
    let table = fixture["speed a tick later"].as_object().unwrap();
    let mut pulls = 0;
    for (scene, told) in table {
        let mut words = scene.split([',', ' ']).filter(|word| !word.is_empty());
        let kind = words.next().unwrap();
        let mut number = || words.find_map(|word| word.parse::<f64>().ok()).unwrap();
        let (far, up) = (number(), number());
        let mut h = Replay::new();
        let grown = match kind {
            "cow" => 0.9,
            "wolf" => 0.6,
            _ => 1.7,
        };
        let mob = (0..100)
            .find_map(|_| {
                let mob = adult(&mut h, &format!("minecraft:{kind}"), COW_FEET);
                h.tick();
                let width = h.world().get::<PhysicsBody>(mob).unwrap().width;
                if (width - grown).abs() < 0.01 {
                    return Some(mob);
                }
                h.world().despawn(mob);
                None
            })
            .expect(kind);
        let player = h.player;
        for _ in 0..3 {
            h.tick();
        }
        let world = h.world();
        world.get_mut::<Rotation>(mob).unwrap().yaw = 0.0;
        let feet = world.get::<Position>(mob).unwrap().0;
        world.get_mut::<Position>(player).unwrap().0 =
            feet + DVec3::new(0.0, up + PLAYER_EYE_HEIGHT, -far);
        // A script put the lead on, a wild wolf too.
        world.entity_mut(mob).insert(Leashed {
            holder: Some(player),
            holder_id: leash::HolderId::Player(1),
            rules: LeashRules::DEFAULT,
            needs_component: false,
        });
        h.tick();
        let ours = h.world().get::<Position>(mob).unwrap().0 - feet;
        for told in told.as_array().unwrap() {
            let told =
                DVec3::from_slice(&serde_json::from_value::<Vec<f64>>(told.clone()).unwrap());
            // The drag takes a part of the mob's fall, unless its holder fell as fast.
            let near = [0.0, 0.0086]
                .iter()
                .any(|drag| (ours - DVec3::Y * drag - told).abs().max_element() < 1.5e-3)
                || (told.y == 0.0 && (ours - told).abs().max_element() < 1.5e-3);
            assert!(near, "{scene}: {ours}, BDS {told}");
            pulls += 1;
        }
    }
    assert_eq!(pulls, 52);
}

#[test]
fn a_stretched_lead_pulls_and_then_breaks() {
    let (mut h, cow) = pasture();
    interact(&mut h, cow);
    let player = h.player;
    let stand = |h: &mut Replay, blocks: f64| {
        let feet = h.world().get::<Position>(cow).unwrap().0;
        h.world().get_mut::<Velocity>(cow).unwrap().0 = DVec3::ZERO;
        h.world().get_mut::<Position>(player).unwrap().0 =
            feet + DVec3::new(blocks, PLAYER_EYE_HEIGHT, 0.0);
        h.tick();
        h.world().get::<Position>(cow).unwrap().0.x - feet.x
    };
    let rules = LeashRules::DEFAULT;
    assert_eq!(h.world().get::<Leashed>(cow).unwrap().rules, rules);
    let slack = stand(&mut h, rules.hard_distance - 0.5);
    assert!(slack.abs() < 1.0e-6, "moved {slack} on a slack lead");
    let pulled = stand(&mut h, rules.hard_distance + 1.0);
    assert!(pulled > 0.05, "pulled {pulled}");
    assert_eq!(holder(&mut h, cow), Some(player));
    h.drain();
    stand(&mut h, rules.max_distance + 0.5);
    assert!(h.world().get::<Leashed>(cow).is_none());
    assert_eq!(dropped_leads(&mut h).len(), 1);
    let packets = h.drain();
    only(&packets, |packet| sound_named(packet, "lead.break"));
}

#[test]
fn a_lead_comes_off_by_hand_by_shears_and_when_an_end_of_it_goes() {
    let (mut h, cow) = pasture();
    let player = h.player;
    // Four blocks from the cow: it reaches the cow, but no lead on the ground.
    h.world().get_mut::<Position>(player).unwrap().0 =
        COW_FEET + DVec3::new(-4.0, PLAYER_EYE_HEIGHT, 0.0);
    let lead_again = |h: &mut Replay, cow| {
        hold(h, LEAD, 2);
        interact(h, cow);
        assert_eq!(holder(h, cow), Some(player));
        assert_eq!(count(h, 0), 1);
    };
    // An empty hand takes it off.
    lead_again(&mut h, cow);
    empty_hand(&mut h);
    interact(&mut h, cow);
    assert!(h.world().get::<Leashed>(cow).is_none());
    assert_eq!(long(h.world(), cow, ids::LEASH_HOLDER), -1);
    let mut leads = 1;
    assert_eq!(dropped_leads(&mut h).len(), leads);
    // Shears cut it and wear.
    lead_again(&mut h, cow);
    hold(&mut h, "minecraft:shears", 1);
    interact(&mut h, cow);
    assert!(h.world().get::<Leashed>(cow).is_none());
    let worn = h
        .world()
        .get::<MainInventory>(player)
        .unwrap()
        .0
        .item(0)
        .map(crate::item::enchant::durability_damage);
    assert_eq!(worn, Some(1));
    leads += 1;
    // A dead cow drops it.
    lead_again(&mut h, cow);
    let blow = Hit {
        damage: 1000.0,
        cause: unastar_data::actor_components::body::ActorDamageCause::Override,
        attacker: None,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    };
    hurt_mob(h.world(), cow, blow);
    h.tick();
    assert!(h.world().get::<Leashed>(cow).is_none());
    leads += 1;
    // So does a spectator, and a player that leaves.
    let cow = adult(&mut h, COW, COW_FEET);
    lead_again(&mut h, cow);
    *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Spectator;
    h.tick();
    assert!(h.world().get::<Leashed>(cow).is_none());
    *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Survival;
    leads += 1;
    lead_again(&mut h, cow);
    h.server.despawn_player(SESSION);
    h.tick();
    h.tick();
    assert!(h.world().get::<Leashed>(cow).is_none());
    leads += 1;
    // Leads on one spot merge into stacks.
    let world = h.world();
    let dropped: usize = world
        .query::<&ItemEntityStack>()
        .iter(world)
        .filter(|stack| stack.0.item_id() == LEAD)
        .map(|stack| usize::from(stack.0.count))
        .sum();
    assert_eq!(dropped, leads);
}

#[test]
fn a_leashed_mooshroom_that_turns_into_a_cow_leaves_its_lead() {
    let (mut h, _) = pasture();
    let mooshroom = adult(&mut h, "minecraft:mooshroom", DVec3::new(2.5, -60.0, -1.5));
    interact(&mut h, mooshroom);
    let player = h.player;
    assert_eq!(holder(&mut h, mooshroom), Some(player));
    let event = crate::entity::mob::components::SelfEvent("become_cow".into());
    crate::entity::mob::interaction::fire_self_event(h.world(), mooshroom, &event, None);
    for _ in 0..5 {
        h.tick();
    }
    assert!(h.world().get_entity(mooshroom).is_err(), "it is a cow now");
    assert_eq!(dropped_leads(&mut h).len(), 1);
}

#[test]
fn creative_players_neither_use_up_nor_get_leads_and_tags() {
    let (mut h, cow) = pasture();
    let player = h.player;
    *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
    interact(&mut h, cow);
    assert_eq!(holder(&mut h, cow), Some(player));
    assert_eq!(count(&mut h, 0), 2);
    interact(&mut h, cow);
    assert!(h.world().get::<Leashed>(cow).is_none());
    assert!(dropped_leads(&mut h).is_empty());
    let tag = world_stack(h.world(), NAME_TAG, 1).unwrap();
    h.put(0, with_custom_name(&tag, Some("Daisy")));
    interact(&mut h, cow);
    assert_eq!(
        h.world().get::<CustomName>(cow),
        Some(&CustomName("Daisy".into()))
    );
    assert_eq!(count(&mut h, 0), 1);
}

#[test]
fn a_lead_is_kept_when_it_cannot_take_the_mob() {
    let (mut h, cow) = pasture();
    // Tied to the fence: `can_be_stolen` is false.
    let post = knot::tie(h.world(), FENCE);
    assert!(leash::attach(h.world(), cow, post));
    interact(&mut h, cow);
    assert_eq!(holder(&mut h, cow), Some(post));
    // Not leashable.
    let zombie = adult(&mut h, "minecraft:zombie", DVec3::new(2.5, -60.0, 0.5));
    interact(&mut h, zombie);
    assert!(h.world().get::<Leashed>(zombie).is_none());
    // Out of reach, whatever the client claims: 6.5 blocks to its box.
    let far = adult(&mut h, COW, FEET + DVec3::new(7.0, 0.0, 0.0));
    interact(&mut h, far);
    assert!(h.world().get::<Leashed>(far).is_none());
    let tag = world_stack(h.world(), NAME_TAG, 1).unwrap();
    h.put(1, with_custom_name(&tag, Some("Far")));
    h.select(1);
    interact(&mut h, far);
    assert!(h.world().get::<CustomName>(far).is_none());
    // A spectator reaches nothing.
    let near = adult(&mut h, COW, COW_FEET);
    let player = h.player;
    *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Spectator;
    h.select(0);
    interact(&mut h, near);
    act(&mut h, post, ActionType::Attack);
    assert!(h.world().get::<Leashed>(near).is_none());
    assert_eq!(holder(&mut h, cow), Some(post));
    assert_eq!(count(&mut h, 0), 2);
}

#[test]
fn a_used_or_hit_knot_breaks_and_one_used_while_leading_takes_the_mob() {
    let (mut h, cow) = pasture();
    let calf = adult(&mut h, COW, DVec3::new(1.5, -60.0, -1.5));
    for (action, held) in [(ActionType::Interact, false), (ActionType::Attack, true)] {
        let post = knot::tie(h.world(), FENCE);
        assert!(leash::attach(h.world(), cow, post));
        if !held {
            hold(&mut h, LEAD, 1);
            interact(&mut h, calf);
            interact(&mut h, post);
            assert_eq!(holder(&mut h, calf), Some(post), "handed over");
            assert_eq!(holder(&mut h, cow), Some(post), "and the cow stays");
        }
        empty_hand(&mut h);
        act(&mut h, post, action);
        assert!(h.world().get_entity(post).is_err(), "{action:?}");
        assert!(h.world().get::<Leashed>(cow).is_none());
        assert!(h.world().get::<Leashed>(calf).is_none());
    }
}

/// A visitor may use and hit nothing: a knot stays, and a player that becomes
/// one lets go of the mobs it leads.
#[test]
fn a_visitor_breaks_no_knot_and_leads_nothing() {
    let (mut h, cow) = pasture();
    interact(&mut h, cow);
    let player = h.player;
    assert_eq!(holder(&mut h, cow), Some(player));
    let visitor = crate::command::exec::PermissionLevel::Visitor;
    crate::server::game::client_packets::permissions::set_access(h.world(), player, visitor.into());
    assert!(h.world().get::<Leashed>(cow).is_none());
    assert_eq!(dropped_leads(&mut h).len(), 1);
    let post = knot::tie(h.world(), FENCE);
    assert!(leash::attach(h.world(), cow, post));
    for action in [ActionType::Interact, ActionType::Attack] {
        act(&mut h, post, action);
        assert_eq!(holder(&mut h, cow), Some(post), "{action:?}");
    }
}

#[test]
fn a_sneaking_player_ties_what_it_leads_to_another_mob() {
    let (mut h, cow) = pasture();
    let player = h.player;
    interact(&mut h, cow);
    let pig = adult(&mut h, "minecraft:pig", DVec3::new(2.5, -60.0, -1.5));
    empty_hand(&mut h);
    h.world().get_mut::<PlayerState>(player).unwrap().sneaking = true;
    interact(&mut h, pig);
    h.world().get_mut::<PlayerState>(player).unwrap().sneaking = false;
    assert_eq!(holder(&mut h, cow), Some(pig));
    assert!(h.world().get::<Leashed>(pig).is_none());
    let shown = long(h.world(), cow, ids::LEASH_HOLDER);
    assert_eq!(shown, unique(h.world(), pig));
    // Shears on the holder cut it too.
    hold(&mut h, "minecraft:shears", 1);
    interact(&mut h, pig);
    assert!(h.world().get::<Leashed>(cow).is_none());
    // A pig that is no longer an adult holds nothing.
    assert!(leash::attach(h.world(), cow, pig));
    let archetype = h
        .world()
        .get::<crate::entity::mob::MobKind>(pig)
        .unwrap()
        .0
        .clone();
    let group = archetype.definition.group("minecraft:pig_adult").unwrap();
    crate::entity::definition::queue_group_change(
        h.world(),
        pig,
        crate::entity::definition::GroupChange::Remove(group),
    )
    .unwrap();
    h.tick();
    assert!(h.world().get::<Leashed>(cow).is_none());
}

#[test]
fn a_mob_leads_what_it_spawns_when_its_rule_says_so() {
    let (mut h, cow) = pasture();
    let rule = SpawnRule {
        min_ticks: 1,
        max_ticks: 1,
        filter: None,
        spawns: Spawned::Actor("minecraft:pig".parse::<ActorReference>().unwrap()),
        sound: "".into(),
        count: 1,
        single_use: true,
        leash: true,
        item_event: None,
    };
    h.world().entity_mut(cow).insert((
        SpawnEntityConfig {
            rules: vec![rule].into(),
        },
        SpawnEntityTimers(vec![SpawnTimer::Idle].into()),
    ));
    for _ in 0..3 {
        h.tick();
    }
    assert_eq!(leash::held_by(h.world(), cow).len(), 1);
}

#[test]
fn filters_see_leads_and_names() {
    let (mut h, cow) = pasture();
    let pig = adult(&mut h, "minecraft:pig", DVec3::new(2.5, -60.0, -1.5));
    let check = |h: &mut Replay, test: &str, subject: &str, entity: Entity, other: Entity| {
        let filter: Filter = crate::entity::mob::components::common::filter(
            &serde_json::json!({ "test": test, "subject": subject, "value": true }),
        )
        .unwrap();
        filter.evaluate(&MobFacts {
            world: h.world(),
            entity,
            other: Some(other),
        })
    };
    assert!(!check(&mut h, "is_leashed", "self", cow, pig));
    assert!(!check(&mut h, "is_leashed_to", "other", pig, cow));
    assert!(!check(&mut h, "has_nametag", "self", cow, pig));
    assert!(leash::attach(h.world(), cow, pig));
    let mut named = h.world().entity_mut(cow);
    crate::entity::mob::interaction::naming::set_custom_name(&mut named, "Daisy");
    assert!(check(&mut h, "is_leashed", "self", cow, pig));
    assert!(check(&mut h, "is_leashed_to", "other", pig, cow));
    assert!(!check(&mut h, "is_leashed_to", "other", cow, pig));
    assert!(check(&mut h, "has_nametag", "self", cow, pig));
}

/// Save the chunks around the player, take their actors out of the world and
/// return the records.
fn save_and_remove(h: &mut Replay) -> Vec<(Entity, Vec<StoredActor>)> {
    let world = h.world();
    let manager = world.resource::<ChunkManager>();
    let chunks: Vec<Entity> = (-1..=1)
        .flat_map(|x| (-1..=1).map(move |z| (x, z)))
        .filter_map(|(x, z)| manager.get_by_coords(x, z))
        .collect();
    let snapshots = snapshot_chunks(world, &chunks, false);
    let mut stored = Vec::new();
    for snapshot in snapshots {
        for actor in snapshot.mobs {
            unload_mob(world, actor);
        }
        let actors = snapshot.column.map(|column| column.actors);
        stored.push((snapshot.chunk, actors.unwrap_or_default()));
    }
    stored
}

/// Restore a saved mob that stays where it is put.
fn restore_still(h: &mut Replay, record: &StoredActor) {
    let mob = restore_mob(h.world(), &record.nbt).unwrap();
    h.world().entity_mut(mob).remove::<MobBrain>();
}

fn tied_cow(h: &mut Replay) -> Option<(Entity, Leashed)> {
    let world = h.world();
    world
        .query::<(Entity, &Leashed)>()
        .iter(world)
        .next()
        .map(|(cow, lead)| (cow, *lead))
}

#[test]
fn a_tied_named_cow_and_its_knot_survive_a_reload() {
    let (mut h, cow) = pasture();
    h.world().get_mut::<Position>(cow).unwrap().0 = DVec3::new(1.5, -60.0, 2.5);
    let tag = world_stack(h.world(), NAME_TAG, 1).unwrap();
    h.put(0, with_custom_name(&tag, Some("Bessie")));
    interact(&mut h, cow);
    let post = knot::tie(h.world(), FENCE);
    assert!(leash::attach(h.world(), cow, post));
    let stored = save_and_remove(&mut h);
    let actors: usize = stored.iter().map(|(_, actors)| actors.len()).sum();
    assert_eq!(actors, 2);
    for (chunk, actors) in stored {
        h.world()
            .entity_mut(chunk)
            .insert(PendingActorRestore(actors));
    }
    assert!(tied_cow(&mut h).is_none());
    search_until(&mut h, |h| {
        tied_cow(h).is_some_and(|(_, lead)| lead.holder.is_some())
    });
    let post = knot::at(h.world(), FENCE).expect("the knot is back");
    let (cow, lead) = tied_cow(&mut h).expect("the cow is still on its lead");
    assert_eq!(lead.holder, Some(post));
    let shown = long(h.world(), cow, ids::LEASH_HOLDER);
    assert_eq!(shown, unique(h.world(), post));
    assert!(flag(h.world(), cow, actor_flags::LEASHED));
    assert!(flag(h.world(), cow, actor_flags::CAN_SHOW_NAME));
    assert_eq!(
        h.world().get::<CustomName>(cow),
        Some(&CustomName("Bessie".into()))
    );
    assert_eq!(
        crate::command::context::name_tag(h.world(), cow).as_deref(),
        Some("Bessie")
    );
    assert!(dropped_leads(&mut h).is_empty());
    break_fence(&mut h);
    assert!(h.world().get::<Leashed>(cow).is_none());
}

#[test]
fn a_lead_waits_for_an_unloaded_knot_and_breaks_when_it_is_gone() {
    let (mut h, cow) = pasture();
    let post = knot::tie(h.world(), FENCE);
    assert!(leash::attach(h.world(), cow, post));
    // The knot's chunk unloads: its actors go and it is no longer listed.
    let chunk = h
        .world()
        .resource_mut::<ChunkManager>()
        .remove_by_coords(-1, 0)
        .unwrap();
    unload_mob(h.world(), post);
    h.world().run_system_once(tick_leashes).unwrap();
    let (_, lead) = tied_cow(&mut h).expect("the lead waits");
    assert_eq!(lead.holder, None);
    assert!(dropped_leads(&mut h).is_empty());
    // The chunk is back without the knot.
    h.world()
        .resource_mut::<ChunkManager>()
        .insert(ChunkPosition::new(-1, 0), chunk);
    step_away(&mut h);
    search_until(&mut h, |h| tied_cow(h).is_none());
    assert_eq!(dropped_leads(&mut h).len(), 1);
}

#[test]
fn a_cow_saved_while_led_by_a_player_loads_with_its_lead_on_the_ground() {
    let (mut h, cow) = pasture();
    interact(&mut h, cow);
    let stored = save_and_remove(&mut h);
    let record = stored.iter().flat_map(|(_, actors)| actors).next().unwrap();
    restore_still(&mut h, record);
    step_away(&mut h);
    assert!(tied_cow(&mut h).is_some());
    search_until(&mut h, |h| tied_cow(h).is_none());
    assert_eq!(dropped_leads(&mut h).len(), 1);
}

/// The last save of a stopping server runs after its players left, with no
/// tick in between.
#[test]
fn a_cow_saved_right_after_its_player_left_loads_with_its_lead_on_the_ground() {
    let (mut h, cow) = pasture();
    interact(&mut h, cow);
    h.server.despawn_player(SESSION);
    let stored = save_and_remove(&mut h);
    let record = stored.iter().flat_map(|(_, actors)| actors).next().unwrap();
    let mut h = Replay::new();
    restore_still(&mut h, record);
    step_away(&mut h);
    assert!(tied_cow(&mut h).is_some(), "the lead was saved");
    search_until(&mut h, |h| tied_cow(h).is_none());
    assert_eq!(dropped_leads(&mut h).len(), 1);
}

#[test]
fn a_named_cow_does_not_despawn_far_from_every_player() {
    let mut h = Replay::new();
    let named = adult(&mut h, COW, COW_FEET);
    let other = adult(&mut h, COW, DVec3::new(2.5, -60.0, -2.5));
    let tag = world_stack(h.world(), NAME_TAG, 1).unwrap();
    h.put(0, with_custom_name(&tag, Some("Daisy")));
    h.select(0);
    interact(&mut h, named);
    let player = h.player;
    h.world().get_mut::<Position>(player).unwrap().0.x += 200.0;
    h.tick();
    assert!(h.world().get_entity(other).is_err(), "despawned at once");
    assert!(h.world().get_entity(named).is_ok());
}

#[test]
fn a_cow_summoned_with_a_name_does_not_despawn_far_from_every_player() {
    let mut h = Replay::new();
    let player = h.player;
    command(&mut h, "/summon minecraft:cow Daisy 2 -60 2");
    command(&mut h, "/summon minecraft:cow 2 -60 -2");
    let cows = |h: &mut Replay| -> Vec<Option<CustomName>> {
        let world = h.world();
        world
            .query::<(&crate::entity::mob::MobKind, Option<&CustomName>)>()
            .iter(world)
            .filter(|(kind, _)| *kind.0.identifier == *COW)
            .map(|(_, name)| name.cloned())
            .collect()
    };
    assert_eq!(cows(&mut h).len(), 2);
    h.world().get_mut::<Position>(player).unwrap().0.x += 200.0;
    h.tick();
    assert_eq!(cows(&mut h), [Some(CustomName("Daisy".into()))]);
}

/// The spawnable mobs with `minecraft:nameable`; each parity row
/// `<mob>/nameable` names this test.
#[test]
fn every_spawnable_nameable_mob_takes_a_name_and_keeps_it_over_a_reload() {
    let mut h = Replay::new();
    let mobs = definitions_with(&mut h, ActorComponent::Nameable);
    assert!(mobs.len() > 20, "{mobs:?}");
    let tag = world_stack(h.world(), NAME_TAG, 1).unwrap();
    let tag = with_custom_name(&tag, Some("Daisy"));
    let named = |h: &mut Replay, mob: Entity, id: &str| {
        assert_eq!(
            h.world().get::<CustomName>(mob),
            Some(&CustomName("Daisy".into())),
            "{id}"
        );
        assert!(flag(h.world(), mob, actor_flags::CAN_SHOW_NAME), "{id}");
        assert!(h.world().get::<Persistent>(mob).is_some(), "{id}");
    };
    for id in &mobs {
        let mob = adult(&mut h, id, DVec3::new(2.5, -60.0, 0.5));
        h.put(0, tag.clone());
        h.select(0);
        // The allay takes what it is offered, a name tag too, unless the
        // player sneaks.
        let takes_items = h.world().get::<InteractConfig>(mob);
        let sneaks =
            takes_items.is_some_and(|rows| rows.interactions.iter().any(|row| row.hands_over()));
        let player = h.player;
        h.world().get_mut::<PlayerState>(player).unwrap().sneaking = sneaks;
        interact(&mut h, mob);
        h.world().get_mut::<PlayerState>(player).unwrap().sneaking = false;
        let config = h.world().get::<NameableConfig>(mob).unwrap();
        if !config.allow_name_tag_renaming {
            assert_eq!(count(&mut h, 0), 1, "{id} takes no name tag");
            assert!(h.world().get::<CustomName>(mob).is_none(), "{id}");
            h.world().despawn(mob);
            continue;
        }
        assert_eq!(count(&mut h, 0), 0, "{id} used the tag");
        named(&mut h, mob, id);
        let stored = save_and_remove(&mut h);
        let records: Vec<_> = stored.iter().flat_map(|(_, actors)| actors).collect();
        assert_eq!(records.len(), 1, "{id} alone is there");
        let mob =
            restore_mob(h.world(), &records[0].nbt).unwrap_or_else(|error| panic!("{id}: {error}"));
        named(&mut h, mob, id);
        h.world().despawn(mob);
    }
}

/// The spawnable mobs with `minecraft:leashable`; each parity row
/// `<mob>/leashable` names this test.
#[test]
fn every_spawnable_leashable_mob_is_led_and_let_go() {
    let mut h = Replay::new();
    let player = h.player;
    let mobs = definitions_with(&mut h, ActorComponent::Leashable);
    assert!(mobs.len() > 5, "{mobs:?}");
    for id in &mobs {
        // Within the player's reach, but not the lead that drops here.
        let mob = adult(&mut h, id, DVec3::new(4.5, -60.0, 0.5));
        hold(&mut h, LEAD, 1);
        interact(&mut h, mob);
        assert_eq!(holder(&mut h, mob), Some(player), "{id}");
        assert_eq!(count(&mut h, 0), 0, "{id} used the lead");
        interact(&mut h, mob);
        assert!(h.world().get::<Leashed>(mob).is_none(), "{id}");
        assert!(!flag(h.world(), mob, actor_flags::LEASHED), "{id}");
        h.world().despawn(mob);
    }
}

/// The spawnable mobs with `minecraft:leashable_to`; each parity row
/// `<mob>/leashable_to` names this test.
#[test]
fn every_spawnable_mob_with_leashable_to_holds_a_cow() {
    let mut h = Replay::new();
    let player = h.player;
    let mobs = definitions_with(&mut h, ActorComponent::LeashableTo);
    assert!(mobs.len() > 5, "{mobs:?}");
    for id in &mobs {
        let cow = adult(&mut h, COW, COW_FEET);
        let mob = adult(&mut h, id, DVec3::new(2.5, -60.0, -1.5));
        hold(&mut h, LEAD, 1);
        interact(&mut h, cow);
        h.world().get_mut::<PlayerState>(player).unwrap().sneaking = true;
        interact(&mut h, mob);
        h.world().get_mut::<PlayerState>(player).unwrap().sneaking = false;
        assert_eq!(holder(&mut h, cow), Some(mob), "{id}");
        h.world().despawn(mob);
        h.world().despawn(cow);
    }
}
