//! Brushing suspicious sand and gravel.
//!
//! The first stroke rolls the block's loot table and shows the item; with the
//! tenth the item falls out of the brushed side, the block is plain sand or gravel
//! and the brush wears by 1. `brushed_progress` shows how far it is. Left alone the
//! block covers the item again. Broken any other way, or fallen, it gives nothing
//! (`block_drops/suspicious_sand.json`; `server::game::falling`).
//!
//! What a table gives is the packs' data. The number of strokes, their pace
//! ([`STROKE_TICKS`]), the way back and the wear follow public reference
//! (minecraft.wiki "Suspicious Block"), the actor's keys public implementations.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use zuri_nbt::{NBTTag, tag};

use super::{Scheduled, at, centre, set_state, sound, stack_in, store_actor};
use crate::block_entity::item_to_nbt;
use crate::entity::components::Inventory;
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::blocks::{set_block, together};
use crate::server::game::placement::face_offset;
use crate::server::game::{block_actors, block_drops, containers, durability};

const PROGRESS: &str = "brushed_progress";
const COUNT: &str = "brush_count";
const SIDE: &str = "brush_direction";
const ITEM: &str = "item";
/// The strokes that free the item.
const STROKES: i32 = 10;
/// Ticks from one stroke to the next, however often a client clicks.
const STROKE_TICKS: u64 = 10;
/// Ticks after the last stroke before the sand begins to run back, and from one
/// step of that to the next.
const REST_TICKS: u64 = 40;
const BACK_TICKS: u64 = 4;
/// Strokes lost in a step.
const BACK: i32 = 2;
/// No side is brushed.
const NO_SIDE: u8 = 6;

/// A block being brushed.
#[derive(Debug)]
struct Brushed {
    count: i32,
    next_stroke: u64,
    runs_back: u64,
}

/// The blocks being brushed. Few: a stroke needs a player in reach, and whoever
/// stops loses the block within seconds.
#[derive(Resource, Debug, Default)]
pub(super) struct Brushing(HashMap<IVec3, Brushed>);

/// What `block` is once it is brushed.
fn brushed(block: &BlockEntry) -> Option<&'static str> {
    match block.block_id() {
        BlockId::SUSPICIOUS_SAND => Some("minecraft:sand"),
        BlockId::SUSPICIOUS_GRAVEL => Some("minecraft:gravel"),
        _ => None,
    }
}

/// Whether `block` hides something for a brush, and breaks where it falls.
pub(crate) fn is_suspicious(block: &BlockEntry) -> bool {
    brushed(block).is_some()
}

/// The stage of `brushed_progress` after `count` strokes.
const fn stage(count: i32) -> i32 {
    match count {
        ..=0 => 0,
        1 | 2 => 1,
        3..=5 => 2,
        _ => 3,
    }
}

/// The table a saved `path` names: Java Edition's for digging sites have other
/// names in the packs.
fn table(path: &str) -> &str {
    let name = path.strip_prefix("loot_tables/").unwrap_or(path);
    match name.strip_suffix(".json").unwrap_or(name) {
        "archaeology/desert_pyramid" => "entities/desert_pyramid_brushable_block",
        "archaeology/desert_well" => "entities/desert_well_brushable_block",
        "archaeology/ocean_ruin_cold" => "entities/cold_ocean_ruins_brushable_block",
        "archaeology/ocean_ruin_warm" => "entities/warm_ocean_ruins_brushable_block",
        "archaeology/trail_ruins_common" => "entities/trail_ruins_brushable_block_common",
        "archaeology/trail_ruins_rare" => "entities/trail_ruins_brushable_block_rare",
        name => name,
    }
}

/// Turn the loot table of `actor` into the item it gives, once.
fn unearth(world: &mut World, pos: IVec3, actor: &mut tag::Compound) {
    let Some(NBTTag::String(path)) = actor.0.remove("LootTable") else {
        return;
    };
    let seed = match actor.0.remove("LootTableSeed") {
        Some(NBTTag::Long(seed)) => seed.0,
        Some(NBTTag::Int(seed)) => i64::from(seed.0),
        _ => 0,
    };
    let seed = containers::loot_seed(world, seed);
    let mut hidden = Inventory::new(1);
    containers::roll_loot(world, table(&path.0), seed, pos, &mut hidden);
    if let Some(item) = hidden.item(0).filter(|item| !item.is_empty()) {
        actor
            .0
            .insert(ITEM.to_owned(), NBTTag::Compound(item_to_nbt(item)));
    }
}

fn actor_of(world: &World, pos: IVec3, block: &BlockEntry) -> tag::Compound {
    let mut actor = block_actors::read(world, pos)
        .unwrap_or_else(|| tag::Compound(block_actors::header("BrushableBlock", pos)));
    let kind = block_actors::string(&block.string_id);
    actor.0.insert("type".to_owned(), kind);
    actor
}

/// `player` brushes `face` of the block at `pos`; `false` when that is nothing to
/// brush.
pub(crate) fn brush(world: &mut World, player: Entity, pos: IVec3, face: u8) -> bool {
    let Some((block, _)) = at(world, pos) else {
        return false;
    };
    let (Some(plain), Some(side)) = (brushed(&block), face_offset(face)) else {
        return false;
    };
    let now = world.get_resource_or_init::<Scheduled>().now;
    let mut actor = actor_of(world, pos, &block);
    let saved = saved_count(&actor);
    // What is known of another block that stood here does not count.
    let brushing = world.get_resource_or_init::<Brushing>();
    let live = brushing.0.get(&pos).filter(|live| live.count == saved);
    if live.is_some_and(|live| now < live.next_stroke) {
        return true;
    }
    let count = saved + 1;
    unearth(world, pos, &mut actor);
    let noise = block.string_id.trim_start_matches("minecraft:");
    if count >= STROKES {
        let item = stack_in(world, &actor, ITEM);
        world.resource_mut::<Brushing>().0.remove(&pos);
        let registry = crate::entity::systems::BlockSource::registry(&*world);
        let Some(plain) = registry.default_state_id_by_name(plain) else {
            return true;
        };
        // The use of the brush tells its blocks at the end.
        together::tell(world);
        sound(world, centre(pos), &format!("brush_completed.{noise}"), -1);
        // The actor goes with its block.
        set_block(world, pos, plain, true);
        if let Some(item) = item {
            block_drops::pop_resource(world, pos + side, item);
        }
        durability::wear_held(world, player, 1);
        return true;
    }
    let live = Brushed {
        count,
        next_stroke: now + STROKE_TICKS,
        runs_back: now + REST_TICKS,
    };
    world.resource_mut::<Brushing>().0.insert(pos, live);
    show(world, pos, actor, count, face);
    together::tell(world);
    sound(world, centre(pos), &format!("brush.{noise}"), -1);
    true
}

/// Store `count` strokes on `face` in the block at `pos` and its actor.
fn show(world: &mut World, pos: IVec3, mut actor: tag::Compound, count: i32, face: u8) {
    set_state(world, pos, PROGRESS, StateValue::Int(stage(count)));
    actor.0.insert(COUNT.to_owned(), block_actors::int(count));
    actor.0.insert(SIDE.to_owned(), block_actors::byte(face));
    store_actor(world, pos, actor);
}

/// The block at `pos` came with its chunk: one that was being brushed when the
/// chunk or the server went goes on from there, and the sand runs back.
pub(super) fn loaded(world: &mut World, pos: IVec3) {
    let brushed = at(world, pos).is_some_and(|(block, _)| is_suspicious(&block));
    let actor = block_actors::read(world, pos).filter(|_| brushed);
    let count = actor.as_ref().map_or(0, saved_count);
    if count == 0 {
        return;
    }
    let now = world.get_resource_or_init::<Scheduled>().now;
    let live = Brushed {
        count,
        next_stroke: now,
        runs_back: now + REST_TICKS,
    };
    world
        .get_resource_or_init::<Brushing>()
        .0
        .entry(pos)
        .or_insert(live);
}

/// The strokes an actor was saved with.
fn saved_count(actor: &tag::Compound) -> i32 {
    match actor.0.get(COUNT) {
        Some(NBTTag::Int(count)) => count.0.clamp(0, STROKES - 1),
        _ => 0,
    }
}

/// Sand runs back over what nobody brushed for a while.
pub(super) fn tick(world: &mut World) {
    let now = world.get_resource_or_init::<Scheduled>().now;
    let brushing = world.get_resource_or_init::<Brushing>();
    let due: Vec<(IVec3, i32)> = brushing
        .0
        .iter()
        .filter(|(_, live)| live.runs_back <= now)
        .map(|(pos, live)| (*pos, live.count))
        .collect();
    for (pos, count) in due {
        let count = (count - BACK).max(0);
        let block = at(world, pos).map(|(block, _)| block);
        let block = block.filter(is_suspicious);
        let brushing = &mut world.resource_mut::<Brushing>().0;
        if count == 0 || block.is_none() {
            brushing.remove(&pos);
        } else if let Some(live) = brushing.get_mut(&pos) {
            live.count = count;
            live.runs_back = now + BACK_TICKS;
        }
        let Some(block) = block else {
            continue;
        };
        let actor = actor_of(world, pos, &block);
        let side = match actor.0.get(SIDE) {
            Some(NBTTag::Byte(side)) if count > 0 => side.0,
            _ => NO_SIDE,
        };
        show(world, pos, actor, count, side);
    }
}
