//! Utility blocks used through the server's own packets.
//!
//! [`utility_blocks_answer_like_bds`] replays
//! `testdata/bds-1.26.51-utility.json`, a capture of a survival player clicking
//! each block on plain BDS 1.26.51 (its `source` and `conventions` say how it
//! was made). The other tests cover what no capture shows.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    BlockPos, EnumsPlayerActionType, InventoryTransactionPacketTransaction,
    ItemUseInventoryTransaction, PlayerBlockActionData, Vec3,
};
use jolyne::valentine::{
    BlockActorDataPacket, InventoryTransactionPacket, LecternUpdatePacket, McpePacket,
    McpePacketData,
};
use rand::Rng;
use serde_json::Value;
use zuri_nbt::{NBTTag, tag};

use super::*;
use crate::entity::components::{ItemEntityStack, Rotation};
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::item::enchant::{item_tag, with_item_tag};
use crate::registry::BlockRegistry;
use crate::registry::block::LiquidKind;
use crate::server::game::blocks::{commit_block_event, destroy_block, set_block};
use crate::server::game::capture_replay::Replay;
use crate::server::game::liquids::place_source;
use crate::server::game::packet_queues::{BlockAction, BlockPacketQueue};
use crate::world::ecs::ChunkData;

mod cauldrons;
mod hives;
mod keepers;
mod shelves;
mod vaults;

const CAPTURE: &str = include_str!("testdata/bds-1.26.51-utility.json");
/// Where the tests put their block: the player reaches it, but not what drops
/// there.
const AT: IVec3 = IVec3::new(4, -60, 0);
const TOP: u8 = 1;
const CRACKLE: &str = "block.campfire.crackle";
const EAST: u8 = 5;

struct Arena(Replay);

impl Arena {
    /// A survival player on a stone floor with `block` at [`AT`].
    fn with(block: &str) -> Self {
        let mut arena = Self(Replay::new());
        arena.0.set(AT, block);
        arena.settle();
        arena
    }

    fn world(&mut self) -> &mut World {
        self.0.world()
    }

    fn settle(&mut self) {
        self.0.tick();
        self.0.drain();
    }

    fn ticks(&mut self, count: usize) {
        for _ in 0..count {
            self.0.tick();
        }
    }

    fn hold(&mut self, item: &str, count: u8) {
        let stack = crate::server::game::world_stack(self.world(), item, count).unwrap();
        self.hold_stack(stack);
    }

    fn hold_stack(&mut self, stack: ItemStack) {
        self.0.put(0, stack.into_slot());
        self.0.select(0);
    }

    fn held(&mut self) -> Option<ItemStack> {
        let player = self.0.player;
        crate::server::game::item_use::held(self.world(), player).map(|(_, stack)| stack)
    }

    /// Click `face` of the block at `pos` with the held stack; applied on the
    /// next tick.
    fn send_click(&mut self, pos: IVec3, face: u8) {
        self.send_click_at(pos, face, [0.5; 3]);
    }

    /// [`Self::send_click`] at the point `at` of the block.
    fn send_click_at(&mut self, pos: IVec3, face: u8, [x, y, z]: [f32; 3]) {
        let player = self.0.player;
        let held = self.held().unwrap_or_else(ItemStack::empty);
        let world = self.world();
        let eyes = world.get::<Position>(player).unwrap().0;
        let ids = crate::server::game::types::block_network_ids(world);
        let item = crate::server::game::inventory::wire_item(&held, ids).unwrap_or_default();
        let click = ItemUseInventoryTransaction {
            position: BlockPos {
                x: pos.x,
                y: pos.y,
                z: pos.z,
            },
            face,
            slot: 0,
            item,
            from_position: Vec3 {
                x: eyes.x as f32,
                y: eyes.y as f32,
                z: eyes.z as f32,
            },
            click_position: Vec3 { x, y, z },
            ..Default::default()
        };
        self.0.route(McpePacket::from(InventoryTransactionPacket {
            transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(
                Box::new(click),
            ),
            ..Default::default()
        }));
    }

    fn click(&mut self, pos: IVec3, face: u8) {
        self.send_click(pos, face);
        self.0.tick();
    }

    /// Start to break the block at `pos`.
    fn hit(&mut self, pos: IVec3) {
        self.send_hit(pos);
        self.0.tick();
    }

    fn send_hit(&mut self, pos: IVec3) {
        let player = self.0.player;
        let start = PlayerBlockActionData {
            player_action_type: EnumsPlayerActionType::StartDestroyBlock,
            position: BlockPos {
                x: pos.x,
                y: pos.y,
                z: pos.z,
            },
            facing: 1,
        };
        self.world()
            .resource_mut::<BlockPacketQueue>()
            .0
            .push((player, BlockAction::AuthInputActions(vec![start])));
    }

    /// [`Self::send_hit`] by an input, which has its turn after the clicks before it.
    fn route_hit(&mut self, pos: IVec3) {
        let player = self.0.player;
        let eyes = self.world().get::<Position>(player).unwrap().0;
        let mut input = jolyne::valentine::PlayerAuthInputPacket::default();
        (input.position.x, input.position.y, input.position.z) =
            (eyes.x as f32, eyes.y as f32, eyes.z as f32);
        input.player_block_actions = Some(vec![PlayerBlockActionData {
            player_action_type: EnumsPlayerActionType::StartDestroyBlock,
            position: BlockPos {
                x: pos.x,
                y: pos.y,
                z: pos.z,
            },
            facing: 1,
        }]);
        self.0.route(input.into());
    }

    /// Break the block at `pos` as an approved break does.
    fn break_block(&mut self, pos: IVec3) {
        let entity = self.0.player;
        let world = self.world();
        let event = crate::ecs::events::ServerEvent::BlockBreak {
            entity,
            player_id: String::new(),
            position: (pos.x, pos.y, pos.z),
            block_id: world.block_at(pos).unwrap(),
        };
        commit_block_event(world, &event);
    }

    fn state(&mut self, pos: IVec3, property: &str) -> StateValue {
        let (block, state) = at(self.world(), pos).unwrap();
        block.state_value(state, property).unwrap()
    }

    fn put(&mut self, pos: IVec3, block: &str, property: &str, value: StateValue) {
        let entry = BlockRegistry::vanilla().get_by_name(block).unwrap();
        let state = entry
            .with_state_value(entry.default_state_id, property, value)
            .unwrap();
        set_block(self.world(), pos, state, false);
        self.settle();
    }

    fn signal(&mut self, pos: IVec3) -> Option<u8> {
        comparator_signal(self.world(), pos)
    }

    /// Items on the ground, name and count, with where they lie.
    fn dropped(&mut self) -> Vec<(ItemStack, DVec3)> {
        let world = self.world();
        world
            .query::<(&ItemEntityStack, &Position)>()
            .iter(world)
            .map(|(stack, position)| (stack.0.clone(), position.0))
            .collect()
    }

    fn dropped_names(&mut self) -> Vec<(String, u8)> {
        let mut names: Vec<_> = self
            .dropped()
            .into_iter()
            .map(|(stack, _)| (stack.item_id().to_owned(), stack.count))
            .collect();
        names.sort();
        names
    }

    /// The chunk around [`AT`] unloads and loads again as it was saved.
    fn reload_chunk(&mut self) {
        let world = self.world();
        let chunk = block_actors::chunk_entity(world, AT).unwrap();
        let data = world.entity_mut(chunk).take::<ChunkData>().unwrap();
        world.entity_mut(chunk).insert(data);
    }

    fn turn_page(&mut self, page: u8) {
        self.send_page(page);
        self.0.tick();
    }

    fn send_page(&mut self, page: u8) {
        self.0.route(McpePacket::from(LecternUpdatePacket {
            newpagetoshow: page,
            total_pages: u8::MAX,
            positionof_lecterntoupdate: BlockPos {
                x: AT.x,
                y: AT.y,
                z: AT.z,
            },
        }));
    }
}

fn level_events(packets: &[McpePacketData]) -> Vec<i32> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelEventPacket(event) => Some(event.event_id),
            _ => None,
        })
        .collect()
}

fn sounds(packets: &[McpePacketData], name: &str) -> Vec<i32> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) if &*sound.sound_event == name => {
                Some(sound.data)
            }
            _ => None,
        })
        .collect()
}

/// The sizes of the block actors sent, in order.
fn actor_sizes(packets: &[McpePacketData]) -> Vec<usize> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::BlockActorDataPacket(data) => Some(data.actor_data_tags.0.len()),
            _ => None,
        })
        .collect()
}

fn compound(entries: Vec<(&str, NBTTag)>) -> tag::Compound {
    tag::Compound(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

// ── The capture ─────────────────────────────────────────────────────────────

/// The tick of a step the player's click lands on in the capture.
const LANDS: i64 = 2;

fn vector(value: &Value) -> DVec3 {
    let at = |axis: usize| value[axis].as_f64().unwrap();
    DVec3::new(at(0), at(1), at(2))
}

/// `name[k=v,...]` as the capture writes block states.
fn notation(state: u32) -> String {
    let block = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
    let mut states: Vec<String> = block
        .data
        .properties
        .iter()
        .map(|property| {
            let value = match block.state_value(state, property.name).unwrap() {
                StateValue::Byte(value) => (value != 0).to_string(),
                StateValue::Int(value) => value.to_string(),
                StateValue::Str(value) => format!("\"{value}\""),
            };
            format!("{}={value}", property.name)
        })
        .collect();
    states.sort();
    if states.is_empty() {
        block.string_id.clone()
    } else {
        format!("{}[{}]", block.string_id, states.join(","))
    }
}

fn state_of(text: &str) -> u32 {
    let name = text.split('[').next().unwrap();
    let block = BlockRegistry::vanilla().get_by_name(name).unwrap();
    (block.min_state_id..=block.max_state_id)
        .find(|state| notation(*state) == text)
        .unwrap_or_else(|| panic!("no block state {text}"))
}

/// What the player holds before a step; `None` keeps the last step's stack.
fn before_step(group: &str, step: &str) -> Option<(&'static str, u8)> {
    Some(match (group, step) {
        ("composter", "seeds_1") => ("minecraft:wheat_seeds", 64),
        ("composter", "use_at_8") => ("minecraft:air", 0),
        ("composter", _) => return None,
        ("cauldron", "water_bucket") => ("minecraft:water_bucket", 1),
        ("cauldron", "glass_bottle_1") => ("minecraft:glass_bottle", 3),
        ("cauldron", "glass_bottle_2") => ("minecraft:glass_bottle", 2),
        ("cauldron", "glass_bottle_3") => ("minecraft:glass_bottle", 1),
        ("cauldron", "lava_bucket") => ("minecraft:lava_bucket", 1),
        ("cauldron", "empty_bucket") => ("minecraft:bucket", 1),
        ("campfire", "raw_beef") => ("minecraft:beef", 4),
        ("campfire", "wooden_shovel") => ("minecraft:wooden_shovel", 1),
        ("beehive", "shears") => ("minecraft:shears", 1),
        ("beehive", "glass_bottle") => ("minecraft:glass_bottle", 1),
        _ => ("minecraft:air", 0),
    })
}

/// Whether `ours` holds everything of the captured `theirs`.
fn holds(ours: &NBTTag, theirs: &Value) -> bool {
    let number = |value: i64| theirs.as_i64() == Some(value);
    match ours {
        NBTTag::Byte(value) => number(i64::from(value.0)),
        NBTTag::Short(value) => number(i64::from(value.0)),
        NBTTag::Int(value) => number(i64::from(value.0)),
        NBTTag::String(value) => theirs.as_str() == Some(&value.0),
        NBTTag::List(values) => theirs.as_array().is_some_and(|theirs| {
            theirs.len() == values.0.len() && values.0.iter().zip(theirs).all(|(a, b)| holds(a, b))
        }),
        NBTTag::Compound(fields) => theirs.as_object().is_some_and(|theirs| {
            theirs.len() == fields.0.len()
                && theirs
                    .iter()
                    .all(|(key, value)| fields.0.get(key).is_some_and(|ours| holds(ours, value)))
        }),
        _ => false,
    }
}

fn actor_tag(packet: &BlockActorDataPacket) -> NBTTag {
    let actor = BlockEntity::from_network_nbt(packet.actor_data_tags.clone()).unwrap();
    NBTTag::Compound(actor.bedrock_compound().unwrap().unwrap())
}

/// What one step showed the player, as the capture lists it.
#[derive(Default)]
struct Seen {
    /// Sounds with a plain number as data: name, position, data.
    sounds: Vec<String>,
    level_events: Vec<String>,
    block_events: Vec<String>,
    actors: Vec<NBTTag>,
    block_updates: usize,
}

impl Seen {
    fn collect(&mut self, packets: Vec<McpePacketData>) {
        for packet in packets {
            match packet {
                McpePacketData::LevelSoundEventPacket(sound) => {
                    let name = sound.sound_event.to_string();
                    if name.starts_with("button.") || name == CRACKLE {
                        continue;
                    }
                    let at = &sound.position;
                    self.sounds
                        .push(line(&name, at.x, at.y, at.z, i64::from(sound.data)));
                }
                McpePacketData::LevelEventPacket(event) => {
                    let at = &event.position;
                    let id = event.event_id.to_string();
                    self.level_events
                        .push(line(&id, at.x, at.y, at.z, i64::from(event.data)));
                }
                McpePacketData::BlockEventPacket(event) => self
                    .block_events
                    .push(format!("{} {}", event.event_type, event.event_value)),
                McpePacketData::BlockActorDataPacket(data) => {
                    let actor = actor_tag(&data);
                    if self.actors.last() != Some(&actor) {
                        self.actors.push(actor);
                    }
                }
                McpePacketData::UpdateBlockPacket(_) => self.block_updates += 1,
                _ => {}
            }
        }
    }
}

fn line(name: &str, x: f32, y: f32, z: f32, data: i64) -> String {
    format!("{name} ({x:.3}, {y:.3}, {z:.3}) {data}")
}

/// The capture's `list` of a step, by `name`, in the form of [`line`].
fn lines(step: &Value, list: &str, name: &str) -> Vec<String> {
    let mut lines: Vec<String> = step[list]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            // Block sounds of the lever. The campfire crackles at random.
            let data = row["data"].as_i64()?;
            let name = row[name]
                .as_str()
                .map_or_else(|| row[name].to_string(), str::to_owned);
            let at = vector(&row["position"]).as_vec3();
            (name != CRACKLE).then(|| line(&name, at.x, at.y, at.z, data))
        })
        .collect();
    lines.sort();
    lines
}

fn replay_step(arena: &mut Arena, group: &str, step: &Value) {
    let name = step["step"].as_str().unwrap();
    let what = format!("{group}/{name}");
    let cells: Vec<(&String, IVec3)> = step["positions"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(label, pos)| (label, vector(pos).as_ivec3()))
        .collect();
    let mut last = Vec::new();
    for (label, pos) in &cells {
        let before = state_of(step["before"][label.as_str()].as_str().unwrap());
        if arena.world().block_at(*pos) != Some(before) {
            set_block(arena.world(), *pos, before, false);
        }
        last.push(before);
    }
    let player = arena.0.player;
    if let Some((item, count)) = before_step(group, name) {
        if count == 0 {
            arena.hold_stack(ItemStack::empty());
        } else {
            arena.hold(item, count);
        }
    }
    let stand = &step["use"]["player"];
    let eyes = vector(&stand["feet"]) + DVec3::Y * PLAYER_EYE_HEIGHT;
    let angle = |key: &str| stand[key].as_f64().unwrap() as f32;
    let rotation = Rotation::new(angle("yaw"), angle("pitch"));
    let world = arena.world();
    *world.get_mut::<Position>(player).unwrap() = Position(eyes);
    *world.get_mut::<Rotation>(player).unwrap() = rotation;
    arena.settle();

    let changes = step["changes"].as_array().unwrap();
    if group == "composter" {
        // The roll comes out as it did for BDS.
        let rises = !changes.is_empty();
        let seed = (0..)
            .find(|seed| (EntityRandom::seeded(*seed).0.gen_range(0..100u32) < 30) == rises)
            .unwrap();
        arena.world().insert_resource(EntityRandom::seeded(seed));
    }
    let face = ["down", "up", "north", "south", "west", "east"]
        .iter()
        .position(|face| step["use"]["face"] == *face)
        .unwrap();
    arena.send_click(vector(&step["use"]["clicked"]).as_ivec3(), face as u8);

    let mut seen = Seen::default();
    let mut changed: Vec<(i64, String)> = Vec::new();
    let mut drops: Vec<(i64, ItemStack)> = Vec::new();
    for tick in 1..=step["watched_ticks"].as_i64().unwrap() {
        arena.0.tick();
        seen.collect(arena.0.drain());
        for ((label, pos), last) in cells.iter().zip(&mut last) {
            let state = arena.world().block_at(*pos).unwrap();
            if state != *last {
                *last = state;
                changed.push((tick, format!("{label} {}", notation(state))));
            }
        }
        // Gone before the player can pick them up.
        for (drop, stack) in items(arena.world()) {
            arena.world().despawn(drop);
            drops.push((tick, stack));
        }
    }

    let captured: Vec<(i64, String)> = changes
        .iter()
        .flat_map(|change| {
            let tick = change["tick"].as_i64().unwrap();
            let cells = change["cells"].as_object().unwrap();
            cells
                .iter()
                .map(move |(label, state)| (tick, format!("{label} {}", state.as_str().unwrap())))
        })
        .collect();
    let states = |list: &[(i64, String)]| list.iter().map(|c| c.1.clone()).collect::<Vec<_>>();
    assert_eq!(states(&changed), states(&captured), "{what}: changes");
    // BDS was read after a tick's packets and before the tick, this server is
    // read after the tick: what a tick changed shows here one read earlier.
    for (ours, theirs) in changed.iter().zip(&captured).skip(1) {
        let ours = ours.0 - changed[0].0;
        let theirs = theirs.0 - captured[0].0 - 1;
        // The circuit runs every other tick, so a ring is a tick off or not.
        let slack = i64::from(group == "bell");
        assert!(
            (ours - theirs).abs() <= slack,
            "{what}: {ours} for {theirs}"
        );
    }
    seen.sounds.sort();
    assert_eq!(seen.sounds, lines(step, "sounds", "sound"), "{what}");
    seen.level_events.sort();
    let events = lines(step, "level_events", "event");
    assert_eq!(seen.level_events, events, "{what}");
    let notes: Vec<String> = step["block_events"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|event| format!("{} {}", event["event_type"], event["event_value"]))
        .collect();
    assert_eq!(seen.block_events, notes, "{what}");
    let actors = step["block_actor_data"].as_array();
    let actors: Vec<&Value> = actors.into_iter().flatten().map(|a| &a["nbt"]).collect();
    assert_eq!(seen.actors.len(), actors.len(), "{what}: {:?}", seen.actors);
    for (ours, theirs) in seen.actors.iter().zip(actors) {
        assert!(holds(ours, theirs), "{what}: {ours:?} for {theirs}");
    }
    // The six click corrections follow a use that worked, or a refused one.
    let corrected = step["block_update_packets"].as_u64().unwrap_or(0) >= 6;
    assert_eq!(seen.block_updates >= 6, corrected, "{what}: corrections");

    let theirs: Vec<&Value> = step["actors"].as_array().into_iter().flatten().collect();
    let count: usize = drops
        .iter()
        .map(|(_, stack)| usize::from(stack.count))
        .sum();
    assert_eq!(count, theirs.len(), "{what}: drops");
    for (tick, stack) in &drops {
        assert_eq!(theirs[0]["item"], stack.item_id(), "{what}");
        // Ours lands on the first tick, BDS's on its second.
        let captured = theirs[0]["tick"].as_i64().unwrap() - LANDS;
        assert!(
            (tick - 1 - captured).abs() <= 1,
            "{what}: {tick} for {captured}"
        );
    }
    let held = arena
        .held()
        .map(|stack| serde_json::json!([stack.item_id(), stack.count, stack.damage]));
    assert_eq!(held.unwrap_or(Value::Null), step["held_after"], "{what}");
}

/// The item actors in the world.
fn items(world: &mut World) -> Vec<(Entity, ItemStack)> {
    world
        .query::<(Entity, &ItemEntityStack)>()
        .iter(world)
        .map(|(entity, stack)| (entity, stack.0.clone()))
        .collect()
}

#[test]
fn utility_blocks_answer_like_bds() {
    let capture: Value = serde_json::from_str(CAPTURE).unwrap();
    for group in [
        "note_block_use",
        "composter",
        "cauldron",
        "campfire",
        "beehive",
        "bell",
    ] {
        let mut arena = Arena(Replay::new());
        // What the lever is attached to.
        match group {
            "bell" => arena.0.set(IVec3::new(-1, -60, 0), "minecraft:stone"),
            "note_block_use" => arena.0.set(IVec3::new(1, -60, 0), "minecraft:stone"),
            _ => {}
        }
        for step in capture[group].as_array().unwrap() {
            // Placing is compared in `placement_capture_tests.rs`; the steps
            // after it set up what it placed.
            if !matches!(step["step"].as_str(), Some("place" | "lever_place")) {
                replay_step(&mut arena, group, step);
            }
        }
    }
}

// ── Campfires ───────────────────────────────────────────────────────────────

#[test]
fn a_campfire_cooks_four_items_only_while_it_burns() {
    let mut arena = Arena::with("minecraft:soul_campfire");
    arena.hold("minecraft:chicken", 6);
    for _ in 0..5 {
        arena.click(AT, TOP);
    }
    assert_eq!(arena.held().unwrap().count, 2, "four places");
    arena.hold("minecraft:stick", 1);
    arena.click(AT, TOP);
    assert_eq!(arena.held().unwrap().count, 1, "sticks do not cook");

    arena.put(
        AT,
        "minecraft:soul_campfire",
        "extinguished",
        StateValue::Byte(1),
    );
    arena.ticks(700);
    assert!(arena.dropped().is_empty(), "nothing cooks over a dead fire");
    arena.put(
        AT,
        "minecraft:soul_campfire",
        "extinguished",
        StateValue::Byte(0),
    );
    arena.ticks(600);
    let cooked: u8 = arena.dropped_names().iter().map(|(_, count)| count).sum();
    assert_eq!(cooked, 4);
    assert_eq!(arena.dropped_names()[0].0, "minecraft:cooked_chicken");
}

/// Both halves of a placed bed have the colour of its item, and whichever half
/// is broken, one bed of that colour drops. One without a colour is red.
#[test]
fn a_bed_keeps_its_colour() {
    for (broken, colour) in [(0, 11), (1, 11), (0, 0), (1, 14)] {
        let mut arena = Arena(Replay::new());
        let bed = crate::server::game::world_stack(arena.world(), "minecraft:bed", 1).unwrap();
        arena.hold_stack(bed.with_damage(colour));
        arena.click(AT - IVec3::Y, TOP);
        let world = arena.world();
        let around = (-1..=1).flat_map(|x| (-1..=1).map(move |z| AT + IVec3::new(x, 0, z)));
        let halves: Vec<IVec3> = around
            .filter(|pos| at(world, *pos).is_some_and(|(b, _)| b.block_id() == BlockId::BED))
            .collect();
        assert_eq!(halves.len(), 2);
        for half in &halves {
            let actor = block_actors::read(world, *half).expect("a bed's actor");
            let expected = block_actors::byte(colour as u8);
            assert_eq!(actor.0.get("color"), Some(&expected));
        }
        destroy_block(world, halves[broken]);
        arena.ticks(2);
        let dropped = arena.dropped();
        assert_eq!(dropped.len(), 1, "{dropped:?}");
        let (bed, _) = &dropped[0];
        assert_eq!((bed.item_id(), bed.count), ("minecraft:bed", 1));
        assert_eq!(bed.damage, colour);
    }
    let mut arena = Arena::with("minecraft:bed");
    let bed = breaking(arena.world(), AT).own.expect("its item");
    assert_eq!(bed.damage, 14);
}

/// Water poured into a burning campfire puts it out, what lies on it stays, and
/// flint and steel do not light it in the water.
#[test]
fn water_puts_a_campfire_out() {
    let mut arena = Arena::with("minecraft:campfire");
    arena.hold("minecraft:beef", 1);
    arena.click(AT, TOP);
    arena.ticks(1);
    let burns = |arena: &mut Arena| {
        let state = arena.world().block_at(AT).unwrap();
        let block = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        assert_eq!(block.string_id, "minecraft:campfire");
        block.state_value(state, "extinguished") == Some(StateValue::Byte(0))
    };
    assert!(burns(&mut arena));
    assert!(place_source(arena.world(), AT, LiquidKind::Water).is_some());
    assert!(!burns(&mut arena));
    arena.ticks(700);
    assert!(arena.dropped().is_empty(), "nothing cooks");
    arena.hold("minecraft:flint_and_steel", 1);
    arena.click(AT, TOP);
    assert!(!burns(&mut arena));
    let above = arena.world().block_at(AT + IVec3::Y);
    assert_eq!(above, Some(*crate::world::chunk::blocks::AIR));
    let lying = campfire::take_all(arena.world(), AT);
    assert_eq!(lying.len(), 1);
    assert_eq!(lying[0].item_id(), "minecraft:beef");
}

#[test]
fn a_campfire_keeps_its_food_when_its_chunk_reloads_and_drops_it_when_broken() {
    let mut arena = Arena::with("minecraft:campfire");
    arena.hold("minecraft:potato", 1);
    arena.click(AT, TOP);
    arena.ticks(400);

    // The chunk unloads with its actors and loads again.
    let world = arena.world();
    world.insert_resource(campfire::Campfires::default());
    arena.reload_chunk();
    arena.ticks(150);
    assert!(arena.dropped().is_empty());
    arena.ticks(75);
    let baked = ("minecraft:baked_potato".to_owned(), 1);
    assert_eq!(arena.dropped_names(), [baked]);

    arena.hold("minecraft:beef", 1);
    arena.click(AT, TOP);
    arena.break_block(AT);
    let raw = ("minecraft:beef".to_owned(), 1);
    assert!(arena.dropped_names().contains(&raw));
}

// ── Lecterns ────────────────────────────────────────────────────────────────

fn written_book(world: &World, pages: usize, generation: i32) -> ItemStack {
    book_with(world, pages, generation, "page")
}

/// A written book with `text` on each of its pages.
fn book_with(world: &World, pages: usize, generation: i32, text: &str) -> ItemStack {
    let page = |_| NBTTag::Compound(compound(vec![("text", block_actors::string(text))]));
    let book = crate::server::game::world_stack(world, "minecraft:written_book", 1).unwrap();
    with_item_tag(
        &book,
        compound(vec![
            ("title", block_actors::string("Notes")),
            ("generation", block_actors::int(generation)),
            (
                "pages",
                NBTTag::List(tag::List((0..pages).map(page).collect())),
            ),
        ]),
    )
}

#[test]
fn a_lectern_shows_a_book_turns_its_pages_and_gives_it_back() {
    let mut arena = Arena::with("minecraft:lectern");
    // A comparator that reads the lectern into a dust.
    let (comparator, dust) = (AT - IVec3::X, AT - 2 * IVec3::X);
    arena.0.set(dust, "minecraft:redstone_wire");
    arena.put(
        comparator,
        "minecraft:unpowered_comparator",
        "minecraft:cardinal_direction",
        StateValue::Str("east"),
    );
    assert_eq!(arena.signal(AT), Some(0));
    let book = written_book(arena.world(), 5, 0);
    arena.hold_stack(book.clone());
    arena.click(AT, TOP);
    assert_eq!(arena.held(), None, "the book lies on the lectern");
    assert_eq!(arena.signal(AT), Some(1));

    arena.0.drain();
    arena.turn_page(4);
    assert_eq!(arena.state(AT, "powered_bit"), StateValue::Byte(1));
    assert_eq!(arena.signal(AT), Some(15));
    let shown = arena.0.drain().into_iter().find_map(|packet| match packet {
        McpePacketData::BlockActorDataPacket(data) => Some(actor_tag(&data)),
        _ => None,
    });
    let Some(NBTTag::Compound(shown)) = shown else {
        panic!("the page goes to the viewers");
    };
    assert_eq!(shown.0.get("page"), Some(&block_actors::int(4)));
    assert_eq!(shown.0.get("totalPages"), Some(&block_actors::int(5)));
    arena.ticks(3);
    assert_eq!(arena.state(AT, "powered_bit"), StateValue::Byte(0));
    arena.ticks(10);
    assert_eq!(arena.state(dust, "redstone_signal"), StateValue::Int(15));

    // A second book stays in the hand.
    arena.hold_stack(book.clone());
    arena.click(AT, TOP);
    assert_eq!(arena.held().unwrap().count, 1);

    arena.hit(AT);
    assert_eq!(arena.signal(AT), Some(0));
    let (taken, _) = arena.dropped().remove(0);
    assert_eq!(item_tag(&taken), item_tag(&book));
    let id = at(arena.world(), AT).unwrap().0.block_id();
    assert_eq!(id, BlockId::LECTERN, "the lectern stays");
}

#[test]
fn a_page_the_book_does_not_have_or_out_of_reach_is_not_turned() {
    let mut arena = Arena::with("minecraft:lectern");
    // Without a book.
    arena.turn_page(1);
    assert_eq!(arena.state(AT, "powered_bit"), StateValue::Byte(0));

    let book = written_book(arena.world(), 3, 0);
    arena.hold_stack(book);
    arena.click(AT, TOP);
    arena.0.drain();
    arena.turn_page(3);
    assert_eq!(arena.signal(AT), Some(1));
    let answered = arena
        .0
        .drain()
        .iter()
        .any(|packet| matches!(packet, McpePacketData::BlockActorDataPacket(_)));
    assert!(answered, "the client is shown the real page");

    let player = arena.0.player;
    for (level, signal) in [
        (crate::command::exec::PermissionLevel::Visitor, 1),
        (crate::command::exec::PermissionLevel::Member, 8),
    ] {
        crate::server::game::client_packets::permissions::set_access(
            arena.world(),
            player,
            level.into(),
        );
        arena.turn_page(1);
        assert_eq!(arena.signal(AT), Some(signal), "{level}");
    }
    arena.turn_page(0);
    arena.ticks(10);
    let far = AT.as_dvec3() + DVec3::new(READING_REACH + 2.0, 0.0, 0.0);
    *arena.world().get_mut::<Position>(player).unwrap() = Position(far);
    arena.turn_page(2);
    assert_eq!(arena.signal(AT), Some(1));
}

/// The circuit runs every other tick: a turn on either one powers what is
/// beside the lectern.
#[test]
fn every_page_turn_powers_dust_whichever_tick_it_falls_on() {
    let mut arena = Arena::with("minecraft:lectern");
    let dust = AT - IVec3::X;
    arena.0.set(dust, "minecraft:redstone_wire");
    let book = written_book(arena.world(), 9, 0);
    arena.hold_stack(book);
    arena.click(AT, TOP);
    arena.ticks(6);
    // Thirteen ticks a turn, so they alternate.
    for page in 1..=6 {
        arena.turn_page(page);
        let mut signals = Vec::new();
        for _ in 0..12 {
            arena.0.tick();
            signals.push(arena.state(dust, "redstone_signal"));
        }
        assert!(signals.contains(&StateValue::Int(15)), "page {page}");
        assert_eq!(signals.last(), Some(&StateValue::Int(0)), "page {page}");
    }
}

#[test]
fn a_pulse_cut_off_by_an_unload_or_a_stop_ends_later() {
    let mut arena = Arena::with("minecraft:lectern");
    let book = written_book(arena.world(), 5, 0);
    arena.hold_stack(book);
    arena.click(AT, TOP);
    let powered = StateValue::Byte(1);
    // Saved while powered, and loaded again.
    arena.put(AT, "minecraft:lectern", "powered_bit", powered);
    assert_eq!(arena.signal(AT), Some(1), "the book is still there");
    arena.reload_chunk();
    arena.ticks(1);
    assert_eq!(arena.state(AT, "powered_bit"), StateValue::Byte(0));
    // Still powered when a page is turned.
    arena.put(AT, "minecraft:lectern", "powered_bit", powered);
    arena.turn_page(2);
    arena.ticks(3);
    assert_eq!(arena.state(AT, "powered_bit"), StateValue::Byte(0));
}

/// A client may ask for as many pages as it likes: the last one of a tick
/// counts, and viewers get the book once.
#[test]
fn a_flood_of_page_turns_is_one_turn_and_one_update() {
    let mut arena = Arena::with("minecraft:lectern");
    let book = written_book(arena.world(), 5, 0);
    arena.hold_stack(book);
    arena.click(AT, TOP);
    arena.0.drain();
    for turn in 0..1600 {
        arena.send_page((turn % 5) as u8);
    }
    arena.0.tick();
    assert_eq!(arena.signal(AT), Some(15), "the last page asked for");
    assert_eq!(actor_sizes(&arena.0.drain()).len(), 1);
}

/// A full book turned every tick goes out no faster than its chunk may send,
/// and the last page gets there.
#[test]
fn a_full_book_is_sent_within_the_chunks_budget() {
    let mut arena = Arena::with("minecraft:lectern");
    let book = book_with(arena.world(), 50, 0, &"x".repeat(768));
    arena.hold_stack(book);
    arena.click(AT, TOP);
    arena.ticks(20);
    let size = actor_sizes(&arena.0.drain())[0];
    assert!((38_000..MAX_SHOWN_BYTES).contains(&size), "{size}");

    let ticks = 60;
    for turn in 0..ticks {
        arena.turn_page((turn % 50) as u8);
    }
    let mut packets = arena.0.drain();
    let sent: usize = actor_sizes(&packets).iter().sum();
    assert!(sent >= size);
    assert!(sent <= ticks * CHUNK_BYTES_PER_TICK + size, "{sent}");
    arena.ticks(20);
    packets.extend(arena.0.drain());
    let last = packets.iter().rev().find_map(|packet| match packet {
        McpePacketData::BlockActorDataPacket(data) => Some(actor_tag(data)),
        _ => None,
    });
    let Some(NBTTag::Compound(last)) = last else {
        panic!("the last page is still to come");
    };
    let page = block_actors::int((ticks as i32 - 1) % 50);
    assert_eq!(last.0.get("page"), Some(&page));
}

/// Items a modified client or an old world made: too large, or nested too deep.
fn hostile_items(world: &World, item: &str) -> [ItemStack; 2] {
    let photo = block_actors::string(&"x".repeat(30_000));
    let page = NBTTag::Compound(compound(vec![("photoname", photo)]));
    let large = NBTTag::List(tag::List(vec![page; 50]));
    let mut deep = block_actors::int(0);
    for _ in 0..=crate::item::user_data::MAX_DEPTH {
        deep = NBTTag::Compound(compound(vec![("in", deep)]));
    }
    let stack = crate::server::game::world_stack(world, item, 1).unwrap();
    [large, deep].map(|pages| with_item_tag(&stack, compound(vec![("pages", pages)])))
}

#[test]
fn huge_and_deep_items_are_not_laid_framed_or_cooked() {
    for (block, item) in [
        ("minecraft:lectern", "minecraft:written_book"),
        ("minecraft:frame", "minecraft:written_book"),
        ("minecraft:campfire", "minecraft:beef"),
    ] {
        let mut arena = Arena(Replay::new());
        arena.0.set(AT + IVec3::X, "minecraft:stone");
        match block {
            "minecraft:frame" => arena.put(AT, block, "facing_direction", StateValue::Int(4)),
            _ => arena.0.set(AT, block),
        }
        for hostile in hostile_items(arena.world(), item) {
            arena.hold_stack(hostile);
            arena.0.drain();
            arena.click(AT, 4);
            assert!(arena.held().is_some(), "{block}");
            assert!(actor_sizes(&arena.0.drain()).is_empty(), "{block}");
            assert!(breaking(arena.world(), AT).contents.is_empty(), "{block}");
        }
    }
}

#[test]
fn breaking_a_lectern_drops_its_book() {
    let mut arena = Arena::with("minecraft:lectern");
    arena.hold("minecraft:writable_book", 1);
    arena.click(AT, TOP);
    arena.break_block(AT);
    let names: Vec<String> = arena.dropped_names().into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["minecraft:lectern", "minecraft:writable_book"]);
}

// ── Item frames ─────────────────────────────────────────────────────────────

#[test]
fn a_frame_shows_turns_and_gives_back_one_item() {
    for frame in ["minecraft:frame", "minecraft:glow_frame"] {
        let mut arena = Arena(Replay::new());
        arena.0.set(AT + IVec3::X, "minecraft:stone");
        arena.put(AT, frame, "facing_direction", StateValue::Int(4));
        arena.click(AT, 4);
        assert_eq!(arena.signal(AT), Some(0), "{frame}: an empty hand");

        arena.hold("minecraft:diamond", 3);
        arena.0.drain();
        arena.click(AT, 4);
        assert_eq!(arena.held().unwrap().count, 2, "{frame}");
        assert_eq!(level_events(&arena.0.drain()), [LEVEL_EVENT_ADD_ITEM]);
        for signal in [2, 3, 4, 5, 6, 7, 8, 1] {
            arena.click(AT, 4);
            assert_eq!(arena.signal(AT), Some(signal), "{frame}");
        }
        assert_eq!(arena.held().unwrap().count, 2, "turning takes none");

        arena.hit(AT);
        assert_eq!(arena.signal(AT), Some(0), "{frame}");
        let diamond = ("minecraft:diamond".to_owned(), 1);
        assert_eq!(arena.dropped_names(), [diamond], "{frame}");
    }
}

/// The columns of pixels of map `id` that `ticks` ticks send.
fn columns_sent(arena: &mut Arena, id: i64, ticks: usize) -> i32 {
    arena.0.drain();
    arena.ticks(ticks);
    let sent = arena.0.drain();
    sent.iter()
        .map(|packet| match packet {
            McpePacketData::ClientboundMapItemDataPacket(map)
                if map.map_id.actor_unique_id == id =>
            {
                map.width.unwrap_or(0)
            }
            _ => 0,
        })
        .sum()
}

/// Whether the player has the chunk around [`AT`] in view.
fn view_chunk(arena: &mut Arena, viewed: bool) {
    let player = arena.0.player;
    let world = arena.world();
    let chunk = block_actors::chunk_entity(world, AT).unwrap();
    let mut viewers = world
        .get_mut::<crate::world::ecs::ChunkViewers>(chunk)
        .unwrap();
    if viewed {
        viewers.insert(player);
    } else {
        viewers.remove(player);
    }
}

#[test]
fn a_framed_map_is_drawn_whole_and_kept_up_to_date_for_those_around() {
    use crate::server::game::maps::data::{MapData, SIDE};
    use crate::server::game::maps::items::with_map;
    use crate::server::game::maps::{Maps, forget_frames};
    // Longer than between two looks at what a player sees.
    const LOOK: usize = 45;
    let mut arena = Arena(Replay::new());
    let map = MapData::around(0, 0, 0, 0);
    arena.world().resource_mut::<Maps>().insert(5, map, 0);
    arena.0.set(AT + IVec3::X, "minecraft:stone");
    arena.put(
        AT,
        "minecraft:frame",
        "facing_direction",
        StateValue::Int(4),
    );
    arena.hold("minecraft:filled_map", 1);
    let item = with_map(&arena.held().unwrap(), 5);
    arena.hold_stack(item);
    arena.click(AT, 4);
    assert_eq!(
        arena.state(AT, "item_frame_map_bit"),
        StateValue::Byte(1),
        "drawn as a map"
    );
    assert!(arena.held().is_none());
    assert_eq!(columns_sent(&mut arena, 5, LOOK), SIDE as i32);
    assert_eq!(columns_sent(&mut arena, 5, LOOK), 0);

    // Drawn on while the player is away: it is sent what it missed.
    view_chunk(&mut arena, false);
    assert_eq!(columns_sent(&mut arena, 5, LOOK), 0);
    let mut maps = arena.world().resource_mut::<Maps>();
    maps.get_mut(5).unwrap().draw(9, &[Some(1); SIDE]);
    view_chunk(&mut arena, true);
    assert_eq!(columns_sent(&mut arena, 5, LOOK), 1);

    // A server that just started finds the frame with its chunk.
    forget_frames(arena.world());
    assert_eq!(columns_sent(&mut arena, 5, LOOK), 0);
    arena.reload_chunk();
    let mut maps = arena.world().resource_mut::<Maps>();
    maps.get_mut(5).unwrap().draw(10, &[Some(1); SIDE]);
    assert_eq!(columns_sent(&mut arena, 5, LOOK), 1);

    arena.hit(AT);
    assert_eq!(arena.state(AT, "item_frame_map_bit"), StateValue::Byte(0));
    assert_eq!(
        arena.dropped_names(),
        [("minecraft:filled_map".to_owned(), 1)]
    );
    arena.ticks(LOOK);
    let mut maps = arena.world().resource_mut::<Maps>();
    maps.get_mut(5).unwrap().draw(11, &[Some(1); SIDE]);
    assert_eq!(columns_sent(&mut arena, 5, LOOK), 0, "nobody sees it");
}

#[test]
fn a_flood_of_clicks_on_a_frame_is_one_update_and_few_items() {
    let mut arena = Arena(Replay::new());
    arena.0.set(AT + IVec3::X, "minecraft:stone");
    arena.put(
        AT,
        "minecraft:frame",
        "facing_direction",
        StateValue::Int(4),
    );
    arena.hold("minecraft:diamond", 64);
    arena.click(AT, 4);
    arena.0.drain();
    for _ in 0..9 {
        arena.send_click(AT, 4);
    }
    arena.0.tick();
    assert_eq!(arena.signal(AT), Some(2), "nine eighths");
    assert_eq!(actor_sizes(&arena.0.drain()).len(), 1);

    // In and out again: each way moves an item, and few move in a tick.
    let diamonds = |arena: &mut Arena| -> u8 {
        let names = arena.dropped_names().into_iter();
        names
            .filter(|(name, _)| name == "minecraft:diamond")
            .map(|(_, count)| count)
            .sum()
    };
    arena.hit(AT);
    assert_eq!(diamonds(&mut arena), 1);
    for _ in 0..20 {
        arena.send_click(AT, 4);
        arena.route_hit(AT);
    }
    arena.0.tick();
    assert_eq!(diamonds(&mut arena), 1 + MOVES_PER_TICK / 2);
}

#[test]
fn a_frame_that_loses_its_wall_drops_what_it_shows() {
    let mut arena = Arena(Replay::new());
    let wall = AT + IVec3::X;
    arena.0.set(wall, "minecraft:stone");
    arena.put(
        AT,
        "minecraft:frame",
        "facing_direction",
        StateValue::Int(4),
    );
    arena.hold("minecraft:clock", 1);
    arena.click(AT, 4);
    arena.0.set(wall, "minecraft:air");
    arena.ticks(5);
    let names: Vec<String> = arena.dropped_names().into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["minecraft:clock", "minecraft:frame"]);
}

// ── Banners ─────────────────────────────────────────────────────────────────

fn banner(world: &World, colour: i16, patterns: usize) -> ItemStack {
    let pattern = |index: usize| {
        NBTTag::Compound(compound(vec![
            ("Color", block_actors::int(index as i32)),
            ("Pattern", block_actors::string("bo")),
        ]))
    };
    let banner = crate::server::game::world_stack(world, "minecraft:banner", 1).unwrap();
    with_item_tag(
        &banner.with_damage(colour),
        compound(vec![
            ("Type", block_actors::int(0)),
            (
                "Patterns",
                NBTTag::List(tag::List((0..patterns).map(pattern).collect())),
            ),
        ]),
    )
}

#[test]
fn a_banner_keeps_its_colour_and_patterns_through_placing_and_breaking() {
    let mut arena = Arena(Replay::new());
    let woven = banner(arena.world(), 14, 6);
    arena.hold_stack(woven.clone());
    arena.click(AT - IVec3::Y, TOP);
    let actor = block_actors::read(arena.world(), AT).expect("a banner stands there");
    assert_eq!(actor.0.get("Base"), Some(&block_actors::int(14)));
    arena.break_block(AT);
    let (dropped, _) = arena.dropped().remove(0);
    assert_eq!(
        (dropped.item_id(), dropped.damage),
        ("minecraft:banner", 14)
    );
    assert_eq!(item_tag(&dropped), item_tag(&woven));
}

#[test]
fn a_banner_on_a_wall_keeps_its_patterns_and_falls_with_the_wall() {
    let mut arena = Arena(Replay::new());
    arena.0.set(AT, "minecraft:stone");
    let woven = banner(arena.world(), 3, 2);
    arena.hold_stack(woven.clone());
    arena.click(AT, 4);
    let at_wall = AT - IVec3::X;
    let (block, _) = at(arena.world(), at_wall).unwrap();
    assert_eq!(block.block_id(), BlockId::WALL_BANNER);
    assert_eq!(arena.state(at_wall, "facing_direction"), StateValue::Int(4));
    arena.0.set(AT, "minecraft:air");
    let (dropped, _) = arena.dropped().remove(0);
    assert_eq!((dropped.item_id(), dropped.damage), ("minecraft:banner", 3));
    assert_eq!(item_tag(&dropped), item_tag(&woven));
}

#[test]
fn a_banner_is_placed_with_what_a_banner_can_have() {
    let mut arena = Arena(Replay::new());
    let crowded = banner(arena.world(), 0, 500);
    // Before the good patterns, one with a load of its own and one with a name
    // no pattern has.
    let long = block_actors::string(&"x".repeat(30_000));
    let loaded = compound(vec![
        ("Color", block_actors::int(1)),
        ("Pattern", block_actors::string("bs")),
        ("Load", long.clone()),
    ]);
    let named = compound(vec![("Color", block_actors::int(1)), ("Pattern", long)]);
    let mut design = item_tag(&crowded).unwrap();
    let Some(NBTTag::List(patterns)) = design.0.get_mut("Patterns") else {
        panic!("{design:?}");
    };
    patterns.0.insert(0, NBTTag::Compound(named));
    patterns.0.insert(0, NBTTag::Compound(loaded));
    arena.hold_stack(with_item_tag(&crowded, design));
    arena.click(AT - IVec3::Y, TOP);

    let actor = block_actors::read(arena.world(), AT).unwrap();
    let Some(NBTTag::List(patterns)) = actor.0.get("Patterns") else {
        panic!("{actor:?}");
    };
    assert_eq!(patterns.0.len(), 6);
    let first = compound(vec![
        ("Color", block_actors::int(1)),
        ("Pattern", block_actors::string("bs")),
    ]);
    assert_eq!(patterns.0[0], NBTTag::Compound(first));
    assert!(stored(arena.world(), AT).unwrap().network_nbt().0.len() < 1_000);
}

// ── Note blocks and bells ───────────────────────────────────────────────────

#[test]
fn a_note_block_has_25_notes_and_plays_when_powered_but_not_under_a_block() {
    let mut arena = Arena::with("minecraft:noteblock");
    for _ in 0..24 {
        arena.click(AT, EAST);
    }
    // On stone: the bass drum.
    let played = sounds(&arena.0.drain(), "note");
    assert_eq!(played.last(), Some(&((1 << 8) | 24)));
    arena.click(AT, EAST);
    assert_eq!(sounds(&arena.0.drain(), "note"), [1 << 8], "back to 0");

    let power = AT + IVec3::X;
    arena.0.set(power, "minecraft:redstone_block");
    arena.ticks(6);
    assert_eq!(sounds(&arena.0.drain(), "note"), [1 << 8]);
    arena.0.set(power, "minecraft:air");
    arena.ticks(6);
    arena.0.set(AT + IVec3::Y, "minecraft:stone");
    arena.0.set(power, "minecraft:redstone_block");
    arena.ticks(6);
    assert_eq!(sounds(&arena.0.drain(), "note"), [0i32; 0]);
}

/// A mob head on top gives its own sound, the same at every note, whatever is
/// below; a player's head none.
#[test]
fn a_note_block_under_a_mob_head_plays_the_mob() {
    let mut arena = Arena::with("minecraft:noteblock");
    for (head, instrument) in [
        ("zombie_head", 20),
        ("skeleton_skull", 21),
        ("creeper_head", 22),
        ("dragon_head", 23),
        ("wither_skeleton_skull", 24),
        ("piglin_head", 25),
    ] {
        arena.0.set(AT + IVec3::Y, &format!("minecraft:{head}"));
        arena.0.drain();
        arena.click(AT, EAST);
        let played = sounds(&arena.0.drain(), "note");
        assert_eq!(played, [(instrument << 8) | 9], "{head}");
    }
    arena.0.set(AT + IVec3::Y, "minecraft:player_head");
    arena.0.drain();
    arena.click(AT, EAST);
    assert_eq!(sounds(&arena.0.drain(), "note"), [0i32; 0]);
}

#[test]
fn tuning_a_note_block_keeps_what_else_its_actor_holds() {
    let mut arena = Arena::with("minecraft:noteblock");
    let mut actor = block_actors::header("Music", AT);
    actor.insert("note".to_owned(), block_actors::byte(7));
    actor.insert("CustomName".to_owned(), block_actors::string("Kick"));
    block_actors::write(arena.world(), AT, tag::Compound(actor)).unwrap();
    arena.click(AT, EAST);
    let actor = block_actors::read(arena.world(), AT).unwrap();
    assert_eq!(actor.0.get("note"), Some(&block_actors::byte(8)));
    let name = block_actors::string("Kick");
    assert_eq!(actor.0.get("CustomName"), Some(&name));
}

#[test]
fn a_hanging_bell_rings_from_every_side_and_a_wall_bell_from_its_broad_ones() {
    for (attachment, rings) in [("hanging", [1, 1]), ("side", [1, 0]), ("standing", [0, 1])] {
        let mut arena = Arena(Replay::new());
        // Held up, held from both sides and standing: it stays in every case.
        arena.0.set(AT + IVec3::Y, "minecraft:stone");
        arena.0.set(AT - IVec3::Z, "minecraft:stone");
        arena.0.set(AT + IVec3::Z, "minecraft:stone");
        // Its direction is south: north and south are its axis.
        arena.put(
            AT,
            "minecraft:bell",
            "attachment",
            StateValue::Str(attachment),
        );
        for (face, wanted) in [EAST, 3].into_iter().zip(rings) {
            arena.click(AT, face);
            let heard = sounds(&arena.0.drain(), "block.bell.hit").len();
            assert_eq!(heard, wanted, "{attachment}, face {face}");
        }
    }
}

// ── Composters, cauldrons and hives ─────────────────────────────────────────

#[test]
fn compost_that_waits_since_before_a_restart_ripens_after_a_click() {
    let mut arena = Arena(Replay::new());
    let level = "composter_fill_level";
    arena.put(AT, "minecraft:composter", level, StateValue::Int(7));
    arena.ticks(30);
    assert_eq!(arena.state(AT, level), StateValue::Int(7));
    arena.hold("minecraft:apple", 2);
    arena.click(AT, TOP);
    assert_eq!(arena.held().unwrap().count, 2, "a full one takes nothing");
    arena.ticks(21);
    assert_eq!(arena.state(AT, level), StateValue::Int(8));
    arena.hold("minecraft:diamond", 1);
    arena.click(AT, TOP);
    assert_eq!(arena.state(AT, level), StateValue::Int(0));
    arena.click(AT, TOP);
    assert_eq!(arena.held().unwrap().count, 1, "diamonds do not rot");
}

#[test]
fn powder_snow_fills_a_cauldron_and_mixing_empties_it() {
    let mut arena = Arena::with("minecraft:cauldron");
    let level = "fill_level";
    arena.hold("minecraft:powder_snow_bucket", 1);
    arena.click(AT, TOP);
    assert_eq!(arena.state(AT, level), StateValue::Int(6));
    let liquid = arena.state(AT, "cauldron_liquid");
    assert_eq!(liquid, StateValue::Str("powder_snow"));

    arena.0.drain();
    arena.hold("minecraft:lava_bucket", 1);
    arena.click(AT, TOP);
    assert_eq!(arena.state(AT, level), StateValue::Int(0));
    assert!(level_events(&arena.0.drain()).contains(&3501));
    assert_eq!(arena.held().unwrap().item_id(), "minecraft:bucket");

    // A water bottle adds two levels, which no bucket takes.
    arena.hold("minecraft:potion", 1);
    arena.click(AT, TOP);
    assert_eq!(arena.held().unwrap().item_id(), "minecraft:glass_bottle");
    arena.hold("minecraft:bucket", 1);
    arena.click(AT, TOP);
    assert_eq!(arena.state(AT, level), StateValue::Int(2));
    assert_eq!(arena.held().unwrap().item_id(), "minecraft:bucket");
}

/// A click with a block takes the disc out of a jukebox; the empty jukebox then
/// swallows the next one, and no block is placed either time.
#[test]
fn a_jukebox_gives_its_disc_to_a_hand_that_holds_a_block() {
    use crate::entity::components::ItemEntityStack;
    let mut arena = Arena::with("minecraft:jukebox");
    let discs = |arena: &mut Arena| {
        let world = arena.world();
        world
            .query::<&ItemEntityStack>()
            .iter(world)
            .filter(|stack| stack.0.item_id() == "minecraft:music_disc_cat")
            .count()
    };
    arena.hold_stack(crate::item::test_support::stack(
        "minecraft:music_disc_cat",
        1,
    ));
    arena.click(AT, TOP);
    assert!(arena.held().is_none(), "the disc is in");
    let cobblestone = |arena: &mut Arena| {
        crate::server::game::world_stack(arena.world(), "minecraft:cobblestone", 5).unwrap()
    };
    let stones = cobblestone(&mut arena);
    arena.hold_stack(stones);
    for click in ["with the disc in", "empty"] {
        arena.click(AT, TOP);
        assert_eq!(discs(&mut arena), 1, "{click}");
        assert_eq!(arena.held().unwrap().count, 5, "{click}");
        let above = at(arena.world(), AT + IVec3::Y).unwrap().0;
        assert_eq!(above.string_id, "minecraft:air", "{click}");
    }
}

/// A hopper fills an empty jukebox with a disc and nothing else; the one below gets it
/// when it has ended. Comparators read it all the while, and it gives power only while
/// it plays, also when its chunk came back in between.
#[test]
fn a_jukebox_works_with_hoppers_comparators_and_dust() {
    use crate::server::game::jukebox::comparator_signal;
    use crate::server::game::redstone::signal_at;
    use crate::server::game::world_stack;
    let mut arena = Arena::with("minecraft:jukebox");
    let stack = |arena: &mut Arena, item: &str| world_stack(arena.world(), item, 2).unwrap();
    let (disc, stone) = (
        stack(&mut arena, "minecraft:music_disc_11"),
        stack(&mut arena, "minecraft:stone"),
    );
    let power = |arena: &mut Arena| signal_at(arena.world(), AT + IVec3::X).unwrap_or(0);
    assert_eq!(fed(arena.world(), AT, &stone, true), Some(false));
    assert_eq!(comparator_signal(arena.world(), AT), Some(0));
    assert_eq!(power(&mut arena), 0);
    assert_eq!(fed(arena.world(), AT, &disc, false), Some(true));
    assert_eq!(
        fed(arena.world(), AT, &disc, true),
        Some(false),
        "it is full"
    );
    arena.ticks(700);
    assert_eq!(emptied(arena.world(), AT, |_| true), Some(false));
    assert_eq!(comparator_signal(arena.world(), AT), Some(11));
    assert_eq!(power(&mut arena), 15);
    arena.reload_chunk();
    arena.ticks(500);
    assert_eq!(power(&mut arena), 15, "it plays on");
    assert_eq!(emptied(arena.world(), AT, |_| true), Some(false));
    // 71 seconds and one, and what was not saved of it.
    arena.ticks(245 + 100);
    assert_eq!(power(&mut arena), 0);
    assert_eq!(comparator_signal(arena.world(), AT), Some(11));
    assert_eq!(emptied(arena.world(), AT, |_| false), Some(false));
    let one = |disc: &ItemStack| disc.item_id() == "minecraft:music_disc_11" && disc.count == 1;
    assert_eq!(emptied(arena.world(), AT, one), Some(true));
    assert_eq!(emptied(arena.world(), AT, |_| true), Some(false));
    assert_eq!(comparator_signal(arena.world(), AT), Some(0));

    // An empty one that a command puts over one that plays gives no power.
    assert_eq!(fed(arena.world(), AT, &disc, true), Some(true));
    arena.ticks(2);
    assert_eq!(power(&mut arena), 15);
    let empty = crate::server::game::jukebox::new_actor(AT);
    block_actors::write(arena.world(), AT, empty).unwrap();
    crate::server::game::jukebox::forget(arena.world(), AT);
    arena.ticks(2);
    assert_eq!(comparator_signal(arena.world(), AT), Some(0));
    assert_eq!(power(&mut arena), 0);
}

/// Water washes the colour off a shulker box, which keeps what it holds, until
/// none is left; then a click with a box does nothing.
#[test]
fn a_cauldron_washes_a_shulker_box() {
    let mut arena = Arena(Replay::new());
    let level = "fill_level";
    arena.put(AT, "minecraft:cauldron", level, StateValue::Int(6));
    let dirt = compound(vec![
        ("Name", NBTTag::String("minecraft:dirt".into())),
        ("Count", NBTTag::Byte(tag::Byte(7))),
        ("Slot", NBTTag::Byte(tag::Byte(3))),
    ]);
    let held = compound(vec![(
        "Items",
        NBTTag::List(tag::List(vec![NBTTag::Compound(dirt)])),
    )]);
    let box_of = |arena: &mut Arena, name: &str| {
        let stack = crate::server::game::world_stack(arena.world(), name, 1).unwrap();
        with_item_tag(&stack, held.clone())
    };
    for left in (0..6).rev() {
        let dyed = box_of(&mut arena, "minecraft:red_shulker_box");
        arena.hold_stack(dyed);
        arena.click(AT, TOP);
        let washed = arena.held().unwrap();
        assert_eq!(washed.item_id(), "minecraft:undyed_shulker_box");
        let kept = item_tag(&washed).unwrap();
        assert!(matches!(kept.0.get("Items"), Some(NBTTag::List(items)) if items.0.len() == 1));
        assert_eq!(arena.state(AT, level), StateValue::Int(left));
    }
    let dyed = box_of(&mut arena, "minecraft:red_shulker_box");
    arena.hold_stack(dyed);
    arena.click(AT, TOP);
    let block = at(arena.world(), AT + IVec3::Y).unwrap().0;
    assert_eq!(block.string_id, "minecraft:air");
    assert_eq!(arena.held().unwrap().item_id(), "minecraft:red_shulker_box");
}

#[test]
fn a_hive_that_is_not_full_keeps_its_honey() {
    let mut arena = Arena(Replay::new());
    let four = StateValue::Int(4);
    arena.put(AT, "minecraft:bee_nest", "honey_level", four);
    arena.hold("minecraft:shears", 1);
    arena.click(AT, EAST);
    assert_eq!(arena.state(AT, "honey_level"), four);
    assert!(arena.dropped().is_empty());
}
