//! Block domain system (exclusive).
//!
//! Processes block actions from PlayerAuthInput (break/place/crack) and
//! block clicks from InventoryTransaction. Runs as an exclusive system
//! because it needs `world.trigger()` and `world.write_message()`.

use bevy_ecs::prelude::*;
use glam::IVec3;
use tracing::{debug, trace};

use super::client_packets::permissions::{Ability, may};
use super::nature::zones;
use super::packet_apply::{NamedSlot, with_slot};
use super::packet_queues::{BlockAction, BlockPacketQueue};
use super::vibration::{GameEvent, caused_by, to_block};
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::entity::components::{BreakingState, PlayerSession, PlayerUuid};
use crate::entity::mob::state::Dead;
use crate::item::ItemStack;
use crate::protection::{Exploit, Protection, report};
use crate::registry::block::BlockId;
use crate::world::chunk::blocks;
use crate::world::ecs::{BlockBroadcastEvent, BlockChanged, ChunkManager, ChunkViewers};
use crate::world::ecs::{world_to_chunk_coords, world_to_local_coords};
use jolyne::valentine::types::{BlockPos, EnumsPlayerActionType, Vec3};
use jolyne::valentine::{LevelEventPacket, McpePacket};
use unastar_rules::ids::Enchantment;

// LevelEvent ids, carried as canonical i32 values (the names gophertunnel and
// Dragonfly use).
const LEVEL_EVENT_BLOCK_START_BREAK: i32 = 3600;
const LEVEL_EVENT_BLOCK_STOP_BREAK: i32 = 3601;
const LEVEL_EVENT_BLOCK_BREAK_SPEED: i32 = 3602;
/// Crack particles on one side of a block: this plus the face (down, up,
/// north, south, west, east).
const LEVEL_EVENT_PARTICLES_CRACK_BLOCK: i32 = 3603;
const LEVEL_EVENT_PARTICLES_DESTROY_BLOCK: i32 = 2001;
const BLOCK_UPDATE_NEIGHBOURS: u32 = 1;
const BLOCK_UPDATE_NETWORK: u32 = 1 << 1;

/// Maximum block actions per PlayerAuthInput packet.
const MAX_BLOCK_ACTIONS: usize = 64;
/// Block actions one player may have waiting for the commit of a break or a placement
/// (see [`apply_block_actions`]); the inbound cap per session and tick.
const MAX_WAITING_BLOCK_ACTIONS: usize = 64;

/// The players that broke or placed a block in this tick, and what they did since: it
/// waits for the next tick (see [`apply_block_actions`]).
#[derive(Resource, Default)]
pub struct WaitingBlockActions {
    committing: Vec<Entity>,
    actions: Vec<Waiting>,
}

struct Waiting {
    player: Entity,
    /// The slot that was selected when its turn came: the tool of a break.
    slot: Option<u8>,
    action: BlockAction,
}

/// The slots this tick's placements were clicked with. A placement is carried out once
/// the plugins have seen it, when its player may have another slot selected.
#[derive(Resource, Default)]
pub struct PlacementSlots(Vec<(Entity, (i32, i32, i32), u8)>);

/// A new tick: what waited in the last one is due before anything else.
pub fn resume_block_actions(world: &mut World) {
    world.get_resource_or_init::<PlacementSlots>().0.clear();
    let waited = std::mem::take(&mut *world.get_resource_or_init::<WaitingBlockActions>());
    let there = |waiting: &Waiting| {
        world
            .get::<crate::command::exec::Kicked>(waiting.player)
            .is_none()
            && world.get_entity(waiting.player).is_ok()
    };
    let due: Vec<Waiting> = waited.actions.into_iter().filter(there).collect();
    carry_out_actions(world, due);
}

/// Drain the block packet queue and apply block changes.
///
/// `packet_apply` calls it after the inputs whose turn it is (the movement system
/// forwards every accepted PlayerAuthInput, with or without block actions) and for each
/// click. Exclusive because it fires observers (`BlockChanged`) and writes messages
/// (`BlockBroadcastEvent`).
///
/// Inputs that arrive together are applied together, as BDS does, except
/// that a player's actions after an input that completed a survival break, or after a
/// click that placed a block, wait for the next tick: plugin dispatch commits both after
/// this tick, and BDS does them at once, so what follows must see it done. In a burst of
/// 16 inputs the 15th broke dirt and the 16th found air; who bridges after a hitch
/// clicks on the block of the click before, with one item less.
pub fn apply_block_actions(world: &mut World) {
    let Some(mut queue) = world.get_resource_mut::<BlockPacketQueue>() else {
        return;
    };
    if queue.0.is_empty() {
        return;
    }
    let due = std::mem::take(&mut queue.0).into_iter();
    let due = due.map(|(player, action)| Waiting {
        player,
        slot: None,
        action,
    });
    let due = due.collect();
    carry_out_actions(world, due);
}

fn carry_out_actions(world: &mut World, due: Vec<Waiting>) {
    if due.is_empty() {
        return;
    }
    let _span = tracing::info_span!("apply_block_actions", count = due.len()).entered();
    let WaitingBlockActions {
        mut committing,
        actions: mut waiting,
    } = std::mem::take(&mut *world.get_resource_or_init::<WaitingBlockActions>());
    for mut next in due {
        let player = next.player;
        if committing.contains(&player) {
            let held = world.get::<crate::entity::components::HeldSlot>(player);
            next.slot = next.slot.or(held.map(|held| held.0));
            let so_far = waiting.iter().filter(|waiter| waiter.player == player);
            if so_far.count() < MAX_WAITING_BLOCK_ACTIONS {
                waiting.push(next);
            } else {
                debug!(?player, "Dropped a block action over the waiting limit");
                drop_action(world, player, &next.action);
            }
            continue;
        }
        let mut commits = false;
        with_slot(world, player, next.slot, |world| {
            commits = carry_out_action(world, player, &next.action);
        });
        if commits {
            committing.push(player);
        }
    }
    *world.resource_mut::<WaitingBlockActions>() = WaitingBlockActions {
        committing,
        actions: waiting,
    };
}

/// One of `player`'s actions. Whether it is done only once the plugins have seen it.
fn carry_out_action(world: &mut World, player: Entity, action: &BlockAction) -> bool {
    match action {
        BlockAction::AuthInputActions(actions) => {
            process_auth_input_block_actions(world, player, actions)
        }
        BlockAction::HeldInputActions(actions) => {
            apply_input_block_actions(world, player, actions, false);
            false
        }
        BlockAction::BlockClick(click) => {
            if world.get::<Dead>(player).is_some() {
                refuse_click(world, player, click);
                return false;
            }
            // Its own slot, and whether the item it names is there, as it is now.
            let slot = NamedSlot::of_click(click).and_then(|slot| slot.held_by(world, player));
            let mut placed = false;
            with_slot(world, player, slot, |world| {
                placed = handle_block_click(world, player, click);
            });
            placed
        }
    }
}

/// The action never happens: its client, which may show otherwise, is told what is there.
fn drop_action(world: &World, player: Entity, action: &BlockAction) {
    match action {
        BlockAction::BlockClick(click) => refuse_click(world, player, click),
        BlockAction::AuthInputActions(actions) | BlockAction::HeldInputActions(actions) => {
            for action in actions.iter().take(MAX_BLOCK_ACTIONS) {
                if action.player_action_type == EnumsPlayerActionType::PredictDestroyBlock {
                    let at = &action.position;
                    correct_block(world, player, (at.x, at.y, at.z));
                }
            }
        }
    }
}

/// The click does nothing: its client, which may show otherwise, is told what is there and
/// what it has.
fn refuse_click(
    world: &World,
    player: Entity,
    click: &jolyne::valentine::types::ItemUseInventoryTransaction,
) {
    let at = IVec3::new(click.position.x, click.position.y, click.position.z);
    click_corrections(world, player, at, click.face);
    super::inventory::resync_inventory(world, player);
}

/// One PlayerAuthInput's block actions, then one input of progress for the
/// player's break (survival breaking as BDS 1.26.51 does it; see
/// [`advance_breaking`]). Whether that input completed the break.
fn process_auth_input_block_actions(
    world: &mut World,
    player_entity: Entity,
    block_actions: &[jolyne::valentine::PlayerBlockActionData],
) -> bool {
    apply_input_block_actions(world, player_entity, block_actions, true)
}

/// [`process_auth_input_block_actions`] of an input that may not be `played`
/// (`movement::InputPace`): that one adds no progress, so what it predicts is refused.
fn apply_input_block_actions(
    world: &mut World,
    player_entity: Entity,
    block_actions: &[jolyne::valentine::PlayerBlockActionData],
    played: bool,
) -> bool {
    if played {
        breaking_hit_sound(world, player_entity);
    }
    let mut predicted = None;
    // A creative start breaks at once; a prediction in the same input is
    // the client's own prediction of that break.
    let mut creative_broken = None;
    let mut creative_predicted = false;
    for action_item in block_actions.iter().take(MAX_BLOCK_ACTIONS) {
        let position = (
            action_item.position.x,
            action_item.position.y,
            action_item.position.z,
        );
        let face = action_item.facing;

        trace!(action = ?action_item.player_action_type, pos = ?position, "Block action received");
        // The face picks the crack particle event (3603 + face) and the
        // blocks a refused prediction resends; abort data is not a face.
        if matches!(
            action_item.player_action_type,
            EnumsPlayerActionType::StartDestroyBlock
                | EnumsPlayerActionType::ContinueDestroyBlock
                | EnumsPlayerActionType::CrackBlock
                | EnumsPlayerActionType::PredictDestroyBlock
        ) && !(0..=5).contains(&face)
        {
            debug!(pos = ?position, face, action = ?action_item.player_action_type, "Ignored a block action with no valid face");
            continue;
        }
        if !can_mine(world, player_entity, position)
            && !matches!(
                action_item.player_action_type,
                EnumsPlayerActionType::AbortDestroyBlock | EnumsPlayerActionType::StopDestroyBlock
            )
        {
            report_reach(world, player_entity, position);
            correct_block(world, player_entity, position);
            continue;
        }

        let creative = world
            .get::<crate::entity::components::GameMode>(player_entity)
            .is_some_and(|mode| mode.instant_break());
        match action_item.player_action_type {
            // No client gets here with it: BDS reads an input carrying one
            // as malformed, and `packets.rs` refuses the whole input so.
            EnumsPlayerActionType::CreativeDestroyBlock => {
                break_block(world, player_entity, position, true);
            }
            EnumsPlayerActionType::PredictDestroyBlock if creative => {
                if creative_broken == Some(position) {
                    creative_predicted = true;
                } else {
                    refuse_prediction(world, player_entity, position, face);
                }
            }
            // Judged with this input's progress, after the actions.
            EnumsPlayerActionType::PredictDestroyBlock => predicted = Some((position, face)),
            EnumsPlayerActionType::StartDestroyBlock => {
                if let Some(mut event_buffer) = world.get_resource_mut::<EventBuffer>() {
                    event_buffer.push(ServerEvent::PlayerStartBreak {
                        entity: player_entity,
                        position,
                        // Checked to be 0..=5 above.
                        face: face as u8,
                    });
                }
                let hit = IVec3::new(position.0, position.1, position.2);
                if super::utility::punched(world, player_entity, hit)
                    || super::dragon_egg::punched(world, player_entity, hit)
                {
                    trace!(pos = ?position, "The hit took what the block held, or an egg away");
                } else if !creative {
                    super::block_update::stepped::touched(world, hit);
                    start_breaking(world, player_entity, position, face);
                } else if breaks_in_creative(world, player_entity)
                    && break_block(world, player_entity, position, true)
                {
                    creative_broken = Some(position);
                }
            }
            EnumsPlayerActionType::CrackBlock | EnumsPlayerActionType::ContinueDestroyBlock
                if !creative =>
            {
                // A break that goes on to an egg begins there.
                let begins = world
                    .get::<BreakingState>(player_entity)
                    .is_none_or(|breaking| breaking.position != Some(position));
                let hit = IVec3::new(position.0, position.1, position.2);
                if begins && super::dragon_egg::punched(world, player_entity, hit) {
                    trace!(pos = ?position, "The break that went on took an egg away");
                } else {
                    continue_breaking(world, player_entity, position, face);
                }
            }
            EnumsPlayerActionType::AbortDestroyBlock => {
                debug!(pos = ?position, "Break aborted");
                broadcast_level_event(
                    world,
                    position,
                    block_corner(position),
                    LEVEL_EVENT_BLOCK_STOP_BREAK,
                    0,
                );
                if let Some(mut breaking) = world.get_mut::<BreakingState>(player_entity) {
                    breaking.stop();
                }
            }
            // BDS stops the crack at the position the action carries (the
            // default, the origin, from a client) and the break goes on.
            EnumsPlayerActionType::StopDestroyBlock => broadcast_level_event(
                world,
                position,
                block_corner(position),
                LEVEL_EVENT_BLOCK_STOP_BREAK,
                0,
            ),
            _ => {}
        }
    }
    // An unpredicted creative break is the server's own, as in survival.
    if let (Some(position), false) = (creative_broken, creative_predicted)
        && let Some(mut state) = world.get_mut::<BreakingState>(player_entity)
    {
        state.completing = Some(position);
    }
    if played {
        return advance_breaking(world, player_entity, predicted);
    }
    // It would have been progress: as fast breaking is counted where it is refused.
    let breaks = world
        .get::<BreakingState>(player_entity)
        .is_some_and(BreakingState::is_breaking);
    if breaks && !Protection::of(world).allows(Exploit::FastBreaking) {
        crate::protection::violations::report_fast_breaking(world, player_entity);
    }
    if let Some((position, face)) = predicted {
        refuse_prediction(world, player_entity, position, face);
    }
    false
}

/// Items with which a creative player breaks nothing: the start breaks
/// nothing and a prediction is refused (BDS; spears and every other item
/// tried break, `blocks/testdata/bds-creative-break-items.json`).
const NO_CREATIVE_BREAK: &[&str] = &[
    "minecraft:wooden_sword",
    "minecraft:stone_sword",
    "minecraft:copper_sword",
    "minecraft:iron_sword",
    "minecraft:golden_sword",
    "minecraft:diamond_sword",
    "minecraft:netherite_sword",
    "minecraft:trident",
    "minecraft:mace",
];

/// Whether a creative player holding `item` breaks blocks.
pub(crate) fn item_breaks_in_creative(item: &str) -> bool {
    !NO_CREATIVE_BREAK.contains(&item)
}

fn breaks_in_creative(world: &World, player: Entity) -> bool {
    held_item(world, player).is_none_or(|held| item_breaks_in_creative(held.item_id()))
}

/// Before an input's block actions: on the first input after a break
/// started and every fifth after it, the other players near the block hear
/// the break's hit sound, named for the block the break started on, until
/// an input finds no block there that can break (BDS; the breaking client
/// plays its own).
fn breaking_hit_sound(world: &mut World, player: Entity) {
    let Some(mut state) = world
        .get_mut::<BreakingState>(player)
        .filter(|state| state.is_breaking())
    else {
        return;
    };
    state.ticks += 1;
    if state.ticks % 5 != 1 || !state.sounding {
        return;
    }
    let (position, block) = (state.position.expect("breaking"), state.block);
    let (cx, cz) = world_to_chunk_coords(position.0, position.2);
    let Some(viewers) = world
        .get_resource::<ChunkManager>()
        .and_then(|chunks| chunks.get_by_coords(cx, cz))
        .and_then(|chunk| world.get::<ChunkViewers>(chunk))
    else {
        return;
    };
    let packet = jolyne::valentine::LevelSoundEventPacket {
        sound_event: "hit".into(),
        position: block_centre(position),
        data: super::types::block_network_ids(world).to_wire(block) as i32,
        actor_identifier: "".into(),
        is_baby: false,
        is_global: false,
        actor_unique_id: -1,
        fire_at_position: None,
    };
    for viewer in viewers.iter().filter(|viewer| *viewer != player) {
        if let Some(session) = world.get::<PlayerSession>(viewer) {
            let _ = session.send(McpePacket::from(packet.clone()));
        }
    }
}

/// Fraction of the block at `position` one input of `player`'s breaking
/// destroys with the held item; 0 for air and unbreakable blocks.
fn break_speed(world: &World, player: Entity, position: (i32, i32, i32)) -> f64 {
    let Some(block) = block_at(world, position)
        .filter(|id| *id != *blocks::AIR)
        .and_then(|id| {
            world
                .get_resource::<super::types::BlockRegistryResource>()?
                .0
                .get_by_runtime_id(id)
        })
    else {
        return 0.0;
    };
    let tool = held_item(world, player);
    super::mining::destroy_progress(block, tool.as_ref(), mining_conditions(world, player))
}

/// The crack speed the client animates with: 65535 times the fraction one
/// input destroys, whole (BDS: dirt by hand 4369, Haste II 8807).
fn crack_data(speed: f64) -> i32 {
    (65535.0 * speed).floor().clamp(0.0, 65535.0) as i32
}

/// `StartDestroyBlock`: the crack starts at the held item's speed (0 on air);
/// the progress begins again unless the same block is being broken there
/// (BDS; see [`BreakingState::start`]).
fn start_breaking(world: &mut World, player: Entity, position: (i32, i32, i32), face: i32) {
    let speed = break_speed(world, player, position);
    let block = block_at(world, position).unwrap_or(*blocks::AIR);
    broadcast_level_event(
        world,
        position,
        block_corner(position),
        LEVEL_EVENT_BLOCK_START_BREAK,
        crack_data(speed),
    );
    if let Some(mut breaking) = world.get_mut::<BreakingState>(player) {
        breaking.start(position, block, face, speed);
    }
    super::fire::punch(world, IVec3::from(position), face);
}

/// `ContinueDestroyBlock` (or `CrackBlock`): the crack restarts (stop, then
/// start) at the current speed, 0 on air; another position starts from no
/// progress (BDS).
fn continue_breaking(world: &mut World, player: Entity, position: (i32, i32, i32), face: i32) {
    let speed = break_speed(world, player, position);
    let block = block_at(world, position).unwrap_or(*blocks::AIR);
    let corner = block_corner(position);
    broadcast_level_event(
        world,
        position,
        corner.clone(),
        LEVEL_EVENT_BLOCK_STOP_BREAK,
        0,
    );
    broadcast_level_event(
        world,
        position,
        corner,
        LEVEL_EVENT_BLOCK_START_BREAK,
        crack_data(speed),
    );
    if let Some(mut breaking) = world.get_mut::<BreakingState>(player) {
        breaking.continue_at(position, block, face, speed);
    }
}

/// One input of progress, after the input's block actions. A break that
/// completes is the server's own (BDS breaks the block itself) unless the
/// client predicted it with this input; a prediction before the progress
/// completes is refused and the break goes on. An unfinished break shows its
/// crack particles on the worked face and its crack speed. A completed break
/// goes on at that position from zero, and while no block that can break is
/// there the progress keeps adding up silently, so a block put back breaks
/// when it completes, at once if it already has (BDS). Whether a break was
/// queued.
fn advance_breaking(
    world: &mut World,
    player: Entity,
    predicted: Option<((i32, i32, i32), i32)>,
) -> bool {
    let Some(mut state) = world
        .get::<BreakingState>(player)
        .filter(|state| state.is_breaking())
        .cloned()
    else {
        if let Some((position, face)) = predicted {
            refuse_prediction(world, player, position, face);
        }
        return false;
    };
    // A survival break does not go on in creative (BDS: a block put back
    // after the switch is not broken).
    if world
        .get::<crate::entity::components::GameMode>(player)
        .is_some_and(|mode| mode.instant_break())
    {
        if let Some(mut live) = world.get_mut::<BreakingState>(player) {
            live.stop();
        }
        return false;
    }
    let position = state.position.expect("breaking");
    if let Some((other, face)) = predicted.filter(|(at, _)| *at != position) {
        refuse_prediction(world, player, other, face);
    }
    let predicted_here = predicted.is_some_and(|(at, _)| at == position);
    // The speed of the block there now with the held item (BDS: obsidian
    // put where dirt was broken cracks at its own speed with no
    // ContinueDestroyBlock), none where no block can break.
    let live = Some(break_speed(world, player, position)).filter(|speed| *speed > 0.0);
    if guard_input(world, player, position, &mut state) {
        state.advance(live);
    } else {
        crate::protection::violations::report_fast_breaking(world, player);
    }
    let block = block_at(world, position).filter(|_| live.is_some());
    state.sounding &= block.is_some();
    let mut queued = false;
    match block {
        None => {}
        Some(_) if state.is_complete() => {
            state.restart();
            queued = break_block(world, player, position, false);
            if queued && !predicted_here {
                state.completing = Some(position);
            }
        }
        Some(block_id) => {
            let wire = super::types::block_network_ids(world).to_wire(block_id) as i32;
            broadcast_level_event(
                world,
                position,
                block_centre(position),
                LEVEL_EVENT_PARTICLES_CRACK_BLOCK + state.face,
                wire,
            );
            broadcast_level_event(
                world,
                position,
                block_corner(position),
                LEVEL_EVENT_BLOCK_BREAK_SPEED,
                crack_data(state.speed),
            );
            if predicted_here {
                refuse_prediction(world, player, position, state.face);
            }
        }
    }
    if let Some(mut live) = world.get_mut::<BreakingState>(player) {
        *live = state;
    }
    queued
}

/// Guarded breaking (decision 0056) before an input's progress; whether the
/// input counts. Unless [`Exploit::AirBreaking`] is open, the progress begins
/// again where the block at the position is no longer the one being broken
/// (another block, or one placed after the progress began over the air). Unless
/// [`Exploit::FastBreaking`] is open, the input counts only within the budget
/// of one input per server tick. BDS does neither.
fn guard_input(
    world: &World,
    player: Entity,
    position: (i32, i32, i32),
    state: &mut BreakingState,
) -> bool {
    let protection = Protection::of(world);
    if !protection.allows(Exploit::AirBreaking) {
        let block = block_at(world, position).unwrap_or(*blocks::AIR);
        if super::block_update::stepped::same_ore(world, block, state.block) {
            state.block = block;
        } else if block != state.block {
            state.retarget(block);
        }
    }
    if protection.allows(Exploit::FastBreaking) {
        return true;
    }
    // The app always has the tick counter; a guard without it would count
    // every input in tick 0, so its absence is a bug, not a default.
    let tick = world.resource::<crate::ecs::resources::TickCounter>().get();
    let counts = state.budget.take(tick);
    if !counts {
        trace!(player = ?player, tick, "Break progress over the per-tick budget");
    }
    counts
}

/// A `PredictDestroyBlock` before the break completed: the client gets back
/// the block, the block above it and the two on the worked face's side (BDS).
fn refuse_prediction(world: &World, player: Entity, position: (i32, i32, i32), face: i32) {
    let (x, y, z) = position;
    let side = match face {
        0 => (x, y - 1, z),
        1 => (x, y + 1, z),
        2 => (x, y, z - 1),
        3 => (x, y, z + 1),
        4 => (x - 1, y, z),
        5 => (x + 1, y, z),
        _ => position,
    };
    debug!(pos = ?position, "Refused an early break prediction");
    for at in [position, (x, y + 1, z), side, (side.0, side.1 + 1, side.2)] {
        correct_block(world, player, at);
    }
}

fn block_corner((x, y, z): (i32, i32, i32)) -> Vec3 {
    Vec3 {
        x: x as f32,
        y: y as f32,
        z: z as f32,
    }
}

fn block_centre((x, y, z): (i32, i32, i32)) -> Vec3 {
    Vec3 {
        x: x as f32 + 0.5,
        y: y as f32 + 0.5,
        z: z as f32 + 0.5,
    }
}

/// A `LevelEvent` to the viewers of the chunk holding `block`.
fn broadcast_level_event(
    world: &World,
    block: (i32, i32, i32),
    position: Vec3,
    event_id: i32,
    data: i32,
) {
    let (cx, cz) = world_to_chunk_coords(block.0, block.2);
    let Some(chunk_entity) = world
        .get_resource::<ChunkManager>()
        .and_then(|chunks| chunks.get_by_coords(cx, cz))
    else {
        return;
    };
    let packet = LevelEventPacket {
        event_id,
        position,
        data,
    };
    if let Some(chunk_viewers) = world.get::<ChunkViewers>(chunk_entity) {
        for viewer_entity in chunk_viewers.iter() {
            if let Some(session) = world.get::<PlayerSession>(viewer_entity) {
                let _ = session.send(McpePacket::from(packet.clone()));
            }
        }
    }
}

/// Whether the chunk of `block` is loaded.
pub(crate) fn chunk_loaded(world: &World, block: IVec3) -> bool {
    let (cx, cz) = world_to_chunk_coords(block.x, block.z);
    world
        .get_resource::<ChunkManager>()
        .is_some_and(|chunks| chunks.contains_coords(cx, cz))
}

/// Runtime id of the block at `position`; `None` outside the world or an unloaded chunk.
pub(crate) fn block_at(world: &World, position: (i32, i32, i32)) -> Option<u32> {
    let (x, y, z) = position;
    let chunks = world.get_resource::<ChunkManager>()?;
    if !chunks.build_range().contains(&y) {
        return None;
    }
    let (cx, cz) = world_to_chunk_coords(x, z);
    let chunk = chunks.get_by_coords(cx, cz)?;
    let (x, y, z) = world_to_local_coords(x, y, z);
    Some(
        world
            .get::<crate::world::ecs::ChunkData>(chunk)?
            .inner
            .get_block(x, y, z),
    )
}

/// Whether a player may act on the block at `position`. Missing or non-finite
/// player state, the dead and spectators fail closed; so does a block out of reach,
/// unless [`Exploit::DistantBlocks`] is open.
pub(super) fn can_interact(world: &World, entity: Entity, position: (i32, i32, i32)) -> bool {
    use crate::entity::components::{GameMode, Position};
    let Some(mode) = world.get::<GameMode>(entity) else {
        return false;
    };
    let Some(origin) = world.get::<Position>(entity).map(|position| position.0) else {
        return false;
    };
    if world.get::<Dead>(entity).is_some()
        || !mode.uses_blocks()
        || !origin.is_finite()
        || block_at(world, position).is_none()
    {
        return false;
    }
    in_reach(*mode, origin, position) || Protection::of(world).allows(Exploit::DistantBlocks)
}

/// How far a player's eyes may be from the nearest point of a block it acts on,
/// and in creative. Ours: BDS's limits were not measured.
const BLOCK_REACH: f64 = 5.0;
const CREATIVE_BLOCK_REACH: f64 = 6.0;

/// Whether the block at `position` is in reach of a player at `origin`: from
/// there to the nearest point of the block.
fn in_reach(
    mode: crate::entity::components::GameMode,
    origin: glam::DVec3,
    position: (i32, i32, i32),
) -> bool {
    let min = glam::DVec3::new(
        f64::from(position.0),
        f64::from(position.1),
        f64::from(position.2),
    );
    let nearest = origin.clamp(min, min + glam::DVec3::ONE);
    let reach = if mode == crate::entity::components::GameMode::Creative {
        CREATIVE_BLOCK_REACH
    } else {
        BLOCK_REACH
    };
    origin.distance_squared(nearest) <= reach * reach
}

/// Reports a block action that was refused, if the block is out of reach. One
/// in a chunk that is not loaded says nothing about the client.
fn report_reach(world: &mut World, player: Entity, position: (i32, i32, i32)) {
    use crate::entity::components::{GameMode, Position};
    if let (Some(mode), Some(origin)) =
        (world.get::<GameMode>(player), world.get::<Position>(player))
        && !in_reach(*mode, origin.0, position)
        && block_at(world, position).is_some()
    {
        report(world, player, Exploit::DistantBlocks);
    }
}

/// [`can_interact`] for breaking, which the player's permissions and an
/// adventure player's tool must allow.
fn can_mine(world: &World, player: Entity, position: (i32, i32, i32)) -> bool {
    can_interact(world, player, position)
        && may(world, player, Ability::Mine)
        && adventure::may_break(world, player, position)
        && super::operator_blocks::may_break(world, player, position.into())
        && zones::may_change(world, player, position.into())
}

/// Ends the break a player is at, for it and everyone who sees the crack.
pub(crate) fn abandon_break(world: &mut World, player: Entity) {
    let Some(mut breaking) = world.get_mut::<BreakingState>(player) else {
        return;
    };
    let position = breaking.position;
    breaking.stop();
    if let Some(position) = position {
        broadcast_level_event(
            world,
            position,
            block_corner(position),
            LEVEL_EVENT_BLOCK_STOP_BREAK,
            0,
        );
    }
}

/// What `use` does on an interactive block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockUse {
    Workbench,
    Container,
    Station(crate::entity::components::StationKind),
}

/// An interactive block's `use` (crafting table, container, station) runs
/// before item placement unless the player is sneaking with an item in hand.
fn block_use(world: &World, entity: Entity, clicked: (i32, i32, i32)) -> Option<BlockUse> {
    let block_use = block_at(world, clicked).and_then(|runtime_id| {
        let entry = world
            .get_resource::<super::types::BlockRegistryResource>()?
            .0
            .get_by_runtime_id(runtime_id)?;
        if entry.block_id() == BlockId::CRAFTING_TABLE {
            Some(BlockUse::Workbench)
        } else if let Some(kind) = unastar_data::stations::of_block(&entry.string_id) {
            Some(BlockUse::Station(kind))
        } else {
            crate::block_entity::ContainerKind::from_block(&entry.string_id)
                .map(|_| BlockUse::Container)
        }
    })?;
    (!sneaking_with_item(world, entity)).then_some(block_use)
}

/// A player sneaking with an item in hand places it (or uses it) instead of
/// using the clicked block.
fn sneaking_with_item(world: &World, entity: Entity) -> bool {
    use crate::entity::components::{HeldSlot, MainInventory, PlayerState};
    let sneaking = world
        .get::<PlayerState>(entity)
        .is_some_and(|state| state.sneaking);
    sneaking
        && world
            .get::<HeldSlot>(entity)
            .zip(world.get::<MainInventory>(entity))
            .and_then(|(slot, main)| main.0.item(usize::from(slot.0)))
            .is_some_and(|stack| !stack.is_empty())
}

/// Resolve placeable content exclusively from the server's selected stack.
fn held_block(world: &World, entity: Entity) -> Option<(u32, &crate::item::ItemStack, i32)> {
    use crate::entity::components::{HeldSlot, MainInventory};
    let slot = world.get::<HeldSlot>(entity)?.0;
    if slot > 8 {
        return None;
    }
    let stack = world
        .get::<MainInventory>(entity)?
        .0
        .item(usize::from(slot))?;
    if stack.is_empty() {
        return None;
    }
    let item = stack.item()?;
    if stack.count > item.max_stack_size() {
        return None;
    }
    let registry = &world
        .get_resource::<super::types::BlockRegistryResource>()?
        .0;
    if super::placement::places_nothing(stack.item_id()) {
        return None;
    }
    let block = super::placement::placed_by_pack_item(registry, item)
        .or_else(|| {
            let name = super::placement::item_block_override(stack.item_id())?;
            registry.get_by_name(name)
        })
        .or_else(|| registry.get_by_name(stack.item_id()))
        .or_else(|| super::placement::item_placed_block(registry, stack.item_id()))?;
    Some((block.default_state_id, stack, item.network_id()))
}

pub(crate) fn correct_block(world: &World, entity: Entity, position: (i32, i32, i32)) {
    let Some(block_runtime_id) = block_at(world, position) else {
        return;
    };
    if let Some(session) = world.get::<PlayerSession>(entity) {
        let _ = session.send(McpePacket::from(jolyne::valentine::UpdateBlockPacket {
            block_position: BlockPos {
                x: position.0,
                y: position.1,
                z: position.2,
            },
            block_runtime_id: super::types::block_network_ids(world).to_wire(block_runtime_id),
            flags: BLOCK_UPDATE_NEIGHBOURS | BLOCK_UPDATE_NETWORK,
            layer: 0,
        }));
    }
}

/// Called only after the plugin manager has accepted this queued intent.
/// Revalidation closes races between packet processing and plugin dispatch.
pub(crate) fn commit_block_event(world: &mut World, event: &ServerEvent) {
    let slot = take_placement_slot(world, event);
    match slot {
        Some((player, slot)) => {
            with_slot(world, player, Some(slot), |world| {
                carry_out(world, event);
            });
        }
        None => carry_out(world, event),
    }
}

/// The player of a placement and the slot it was clicked with, once.
fn take_placement_slot(world: &mut World, event: &ServerEvent) -> Option<(Entity, u8)> {
    let ServerEvent::BlockPlace {
        entity, position, ..
    } = event
    else {
        return None;
    };
    let slots = &mut world.get_resource_or_init::<PlacementSlots>().0;
    let clicked = slots
        .iter()
        .position(|(player, at, _)| (player, at) == (entity, position))?;
    Some((*entity, slots.remove(clicked).2))
}

/// [`commit_block_event`], with the slot selected that a placement was clicked with.
fn carry_out(world: &mut World, event: &ServerEvent) {
    match event {
        ServerEvent::BlockBreak {
            entity,
            position,
            block_id,
            ..
        } => {
            if can_mine(world, *entity, *position) && block_at(world, *position) == Some(*block_id)
            {
                // Told in this tick: BDS does so before it reads the next inputs.
                together::together(world, |world| {
                    apply_break_block(world, *entity, position.0, position.1, position.2);
                });
            } else {
                reject_block_event(world, event);
            }
        }
        ServerEvent::BlockPlace {
            entity,
            position,
            block_id,
            clicked,
            face,
            ..
        } => {
            let upper = if (can_interact(world, *entity, *position)
                || extends_scaffold(world, *entity, *clicked, *face, *position))
                && may(world, *entity, Ability::Build)
                && adventure::may_use_item_on(world, *entity, *clicked)
            {
                placement_upper(world, *entity, *position, *block_id)
            } else {
                None
            };
            let Some(upper) = upper else {
                reject_block_event(world, event);
                return;
            };
            let pos = IVec3::new(position.0, position.1, position.2);
            let held_block = held_block(world, *entity).map(|(_, stack, _)| stack.runtime_id);
            let merged_slab = block_at(world, *position)
                .is_some_and(|current| current != *blocks::AIR)
                && upper.is_none()
                && world
                    .get_resource::<super::types::BlockRegistryResource>()
                    .and_then(|r| r.0.get_by_runtime_id(*block_id))
                    .is_some_and(|placed| {
                        placed.string_id.ends_with("double_slab")
                            || placed.string_id.contains("double_cut_copper_slab")
                    });
            let onto = block_at(world, *position)
                .filter(|current| *current != *blocks::AIR)
                .and_then(|current| {
                    let registry = &world
                        .get_resource::<super::types::BlockRegistryResource>()?
                        .0;
                    Some(registry.get_by_runtime_id(current)?.string_id.clone())
                });
            let held_item = held_item(world, *entity).map(|stack| stack.item_id().to_owned());
            let held = self::held_item(world, *entity);
            // BDS 1.26.51 answers a placement with the inventory, the click
            // corrections, the placed blocks, their actors' data and then the
            // sound (`testdata/bds-placements*.json`). Told now: this runs after
            // the tick's batch.
            together::together(world, |world| {
                set_block(world, pos, *block_id, false);
                super::redstone::door_placed(world, pos, *block_id);
                to_block(world, pos, *block_id, GameEvent::BlockPlace, Some(*entity));
                if let Some((above, upper_state)) = upper {
                    set_block(world, above, upper_state, false);
                }
                use_up_placed(world, *entity);
                super::inventory::resync_inventory(world, *entity);
                let clicked = IVec3::new(clicked.0, clicked.1, clicked.2);
                click_corrections(world, *entity, clicked, *face);
            });
            let item = held.as_ref().map(|item| (item, *face));
            super::containers::placed(world, pos, item);
            super::block_actors::placed(world, *entity, pos, held.as_ref());
            super::eggs::placed(world, pos);
            if let Some((other, _)) = upper {
                super::block_actors::placed(world, *entity, other, held.as_ref());
            }
            // BDS plays a bed's place sound at its head (a straw bed's at its
            // foot).
            let sound_at = match upper {
                Some((head, head_state))
                    if is_bed(world, head_state) && named(world, head_state, "minecraft:bed") =>
                {
                    head
                }
                _ => pos,
            };
            let clicked_pos = IVec3::new(clicked.0, clicked.1, clicked.2);
            let measured = held_item.as_deref().is_some_and(|item| {
                super::place_sounds::play(
                    world,
                    item,
                    *block_id,
                    pos,
                    onto.as_deref(),
                    clicked_pos,
                    *face,
                )
            });
            if !measured {
                place_sound(world, sound_at, *block_id, held_block, merged_slab);
            }
            super::signs::edit_placed(world, *entity, pos);
            super::golems::block_placed(world, pos);
            super::growth::moss_placed(world, pos);
            super::wither::block_placed(world, pos);
        }
        _ => {}
    }
}

/// A player outside creative has one less of the block it placed.
fn use_up_placed(world: &mut World, player: Entity) {
    use crate::entity::components::{GameMode, HeldSlot, MainInventory};
    if world
        .get::<GameMode>(player)
        .is_none_or(|mode| mode.instant_break())
    {
        return;
    }
    let slot = usize::from(world.get::<HeldSlot>(player).unwrap().0);
    let mut inventory = world.get_mut::<MainInventory>(player).unwrap();
    let item = inventory.0.item_mut(slot).unwrap();
    *item = item.grow(-1);
}

/// The block corrections BDS sends the clicking player after every block
/// click, placed or refused: the clicked block and the block on the clicked
/// face, each followed by the blocks above and below it
/// (`testdata/bds-placements.json`).
pub(crate) fn click_corrections(world: &World, entity: Entity, clicked: IVec3, face: u8) {
    let target = clicked + super::placement::face_offset(face).unwrap_or(IVec3::ZERO);
    for pos in [
        clicked,
        clicked + IVec3::Y,
        clicked - IVec3::Y,
        target,
        target + IVec3::Y,
        target - IVec3::Y,
    ] {
        correct_block(world, entity, (pos.x, pos.y, pos.z));
    }
}

/// The sound of a player placement, as BDS plays it: `place` at the block's
/// centre with the held item's block (its default state, whatever state was
/// placed); for an item that is not a block item the placed state (a bed or
/// straw bed: its first state, whichever way it faces), at the block's corner
/// for doors, beds, signs and redstone wire and at its centre for the others;
/// `item.use.on` with the double slab when two slabs merge
/// (`testdata/bds-placements.json`).
fn place_sound(world: &World, pos: IVec3, placed: u32, held_block: Option<i32>, merged_slab: bool) {
    let centre = pos.as_vec3() + glam::Vec3::splat(0.5);
    let (name, data, at) = match held_block
        .and_then(|id| u32::try_from(id).ok())
        .filter(|id| *id != 0)
    {
        _ if merged_slab => ("item.use.on", placed, centre),
        Some(item_block) => ("place", item_block, centre),
        None if is_bed(world, placed) => {
            let first = world
                .get_resource::<super::types::BlockRegistryResource>()
                .and_then(|registry| registry.0.get_by_runtime_id(placed))
                .map_or(placed, |bed| bed.default_state_id);
            ("place", first, pos.as_vec3())
        }
        None if sound_at_corner(world, placed) => ("place", placed, pos.as_vec3()),
        None => ("place", placed, centre),
    };
    level_sound(world, pos, name, data, at);
}

/// Whether BDS plays the place sound of `placed` at the block's corner:
/// doors, beds, signs of every kind and redstone wire (the other items that
/// are not block items, such as hoppers, cakes and frames, play it at the
/// centre).
fn sound_at_corner(world: &World, placed: u32) -> bool {
    world
        .get_resource::<super::types::BlockRegistryResource>()
        .and_then(|registry| registry.0.get_by_runtime_id(placed))
        .is_some_and(|block| {
            block.state_value(placed, "door_hinge_bit").is_some()
                || block.state_value(placed, "head_piece_bit").is_some()
                || block.string_id.ends_with("_sign")
                || block.block_id() == BlockId::REDSTONE_WIRE
        })
}

fn named(world: &World, state: u32, name: &str) -> bool {
    world
        .get_resource::<super::types::BlockRegistryResource>()
        .and_then(|registry| registry.0.get_by_runtime_id(state))
        .is_some_and(|block| block.string_id == name)
}

fn is_bed(world: &World, state: u32) -> bool {
    world
        .get_resource::<super::types::BlockRegistryResource>()
        .and_then(|registry| registry.0.get_by_runtime_id(state))
        .is_some_and(|block| block.state_value(state, "head_piece_bit").is_some())
}

/// Send `LevelSoundEvent` `name` with `block` (a canonical state) at `at` to
/// the viewers of the chunk holding `pos`.
fn level_sound(world: &World, pos: IVec3, name: &str, block: u32, at: glam::Vec3) {
    use jolyne::valentine::LevelSoundEventPacket;
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    let Some(chunk) = world
        .get_resource::<ChunkManager>()
        .and_then(|chunks| chunks.get_by_coords(cx, cz))
    else {
        return;
    };
    let Some(viewers) = world.get::<ChunkViewers>(chunk) else {
        return;
    };
    let packet = LevelSoundEventPacket {
        sound_event: name.into(),
        position: Vec3 {
            x: at.x,
            y: at.y,
            z: at.z,
        },
        data: super::types::block_network_ids(world).to_wire(block) as i32,
        actor_identifier: "".into(),
        is_baby: false,
        is_global: false,
        actor_unique_id: -1,
        fire_at_position: None,
    };
    for viewer in viewers.iter() {
        if let Some(session) = world.get::<PlayerSession>(viewer) {
            let _ = session.send(McpePacket::from(packet.clone()));
        }
    }
}

pub(crate) fn reject_block_event(world: &mut World, event: &ServerEvent) {
    take_placement_slot(world, event);
    match event {
        ServerEvent::BlockBreak {
            entity, position, ..
        } => {
            if let Some(mut breaking) = world.get_mut::<BreakingState>(*entity)
                && breaking.completing == Some(*position)
            {
                breaking.completing = None;
            }
            correct_block(world, *entity, *position);
            super::inventory::resync_inventory(world, *entity);
        }
        ServerEvent::BlockPlace {
            entity,
            clicked,
            face,
            ..
        } => {
            click_corrections(
                world,
                *entity,
                IVec3::new(clicked.0, clicked.1, clicked.2),
                *face,
            );
            super::inventory::resync_inventory(world, *entity);
        }
        _ => {}
    }
}

/// Validate and queue a break intent; plugin dispatch commits it. `creative`
/// is a creative player's instant break; otherwise a survival break whose
/// progress completed (see [`advance_breaking`]). Whether it was queued.
fn break_block(
    world: &mut World,
    player: Entity,
    position: (i32, i32, i32),
    creative: bool,
) -> bool {
    let instant = world
        .get::<crate::entity::components::GameMode>(player)
        .is_some_and(|mode| mode.instant_break());
    if !can_mine(world, player, position) || creative != instant {
        correct_block(world, player, position);
        return false;
    }
    let Some(block_id) = block_at(world, position) else {
        return false;
    };
    if block_id == *blocks::AIR
        || (!creative && player_break_ticks(world, player, position) == u32::MAX)
    {
        correct_block(world, player, position);
        return false;
    }
    let player_id = world
        .get::<PlayerUuid>(player)
        .map(|id| id.0.to_string())
        .unwrap_or_default();
    let Some(mut events) = world.get_resource_mut::<EventBuffer>() else {
        return false;
    };
    events.push(ServerEvent::BlockBreak {
        entity: player,
        player_id,
        position,
        block_id,
    });
    true
}

/// Apply an already approved break; never called before cancellable dispatch.
fn apply_break_block(world: &mut World, breaking_player: Entity, x: i32, y: i32, z: i32) {
    debug!(pos = ?(x, y, z), "Committing block break");

    let (cx, cz) = world_to_chunk_coords(x, z);
    let (local_x, local_y, local_z) = world_to_local_coords(x, y, z);

    let chunk_entity = {
        let Some(chunk_manager) = world.get_resource::<ChunkManager>() else {
            return;
        };
        chunk_manager.get_by_coords(cx, cz)
    };

    let Some(chunk_entity) = chunk_entity else {
        debug!(chunk = ?(cx, cz), "break_block: chunk not found");
        return;
    };

    let original_block_id = world
        .get::<crate::world::ecs::ChunkData>(chunk_entity)
        .map(|cd| cd.inner.get_block(local_x, local_y, local_z))
        .unwrap_or(0);

    // A container hands its contents over before its actor goes with the block.
    let broken = super::containers::breaking(world, IVec3::new(x, y, z));
    let mut held = super::utility::breaking(world, IVec3::new(x, y, z));

    // Air takes its place, or the water it stood in.
    let layer = layer_at(world, IVec3::new(x, y, z)).unwrap_or(*blocks::AIR);
    let left = world
        .get_resource::<super::types::BlockRegistryResource>()
        .map_or(*blocks::AIR, |registry| {
            super::liquids::stored(&registry.0, original_block_id, layer, *blocks::AIR).0
        });
    if let Some(mut chunk_data) = world.get_mut::<crate::world::ecs::ChunkData>(chunk_entity) {
        chunk_data.inner.set_block(local_x, local_y, local_z, left);
    } else {
        return;
    }

    if let Some(mut state_flags) = world.get_mut::<crate::world::ecs::ChunkStateFlags>(chunk_entity)
    {
        state_flags.mark_needs_rebroadcast();
    }

    // Trigger observer and write message
    world.trigger(BlockChanged {
        chunk_entity,
        block_pos: IVec3::new(x, y, z),
        old_block: original_block_id,
        new_block: left,
    });

    let pos = IVec3::new(x, y, z);
    together::note(world, chunk_entity, pos, 0, BlockBroadcastEvent::FLAGS);
    // The water is the block now: without this viewers keep it in the liquid
    // layer too, and see it there once the block's water is gone.
    if layer != *blocks::AIR {
        let emptied = Stored {
            chunk: chunk_entity,
            block: left,
            layer: Some(*blocks::AIR),
        };
        super::liquids::send_layer(world, &emptied, IVec3::new(x, y, z));
    }

    super::falling::schedule_gravity_checks(world, IVec3::new(x, y, z));
    to_block(
        world,
        IVec3::new(x, y, z),
        original_block_id,
        GameEvent::BlockDestroy,
        Some(breaking_player),
    );
    crate::entity::mob::life::block_sensor::broken_by_player(
        world,
        breaking_player,
        IVec3::new(x, y, z),
        original_block_id,
    );

    // The break's particles and block updates, then the tool's wear (BDS's
    // order).
    broadcast_block_break(
        world,
        breaking_player,
        chunk_entity,
        x,
        y,
        z,
        original_block_id,
    );

    // Survival breaks drop the block's items as real item entities and wear
    // the tool.
    let mut primes = false;
    if original_block_id != *blocks::AIR
        && !world
            .get::<crate::entity::components::GameMode>(breaking_player)
            .is_some_and(|mode| mode.instant_break())
    {
        let tool = held_item(world, breaking_player);
        held.broken_with(world, tool.as_ref());
        primes = super::explosion::goes_off_broken(world, original_block_id);
        if !primes && !super::containers::BrokenContainer::is_whole(broken.as_ref()) {
            super::block_drops::drop_block_items_as(
                world,
                IVec3::new(x, y, z),
                original_block_id,
                tool.as_ref(),
                held.own.as_ref(),
            );
        }
        super::block_drops::drop_block_experience(
            world,
            IVec3::new(x, y, z),
            original_block_id,
            tool.as_ref(),
        );
        crate::entity::mob::life::infested::broken(
            world,
            IVec3::new(x, y, z),
            original_block_id,
            tool.as_ref(),
        );
        wear_held_tool(world, breaking_player, original_block_id);
        let silk = |tool: &ItemStack| tool.enchantment_level(Enchantment::SilkTouch) > 0;
        if !tool.as_ref().is_some_and(silk) {
            super::liquids::evaporate::ice_broke(world, IVec3::new(x, y, z), original_block_id);
        }
        super::hunger::exhaust_player(world, breaking_player, |values| values.mine);
    }
    if let Some(broken) = broken {
        super::containers::drop_contents(world, IVec3::new(x, y, z), broken);
    }
    held.spill(world, IVec3::new(x, y, z));
    break_other_half(world, IVec3::new(x, y, z), original_block_id);
    let sheared = held_item(world, breaking_player)
        .is_some_and(|stack| stack.item_id() == "minecraft:shears");
    super::redstone::string_cut(world, IVec3::new(x, y, z), original_block_id, sheared);
    if primes {
        super::explosion::prime_broken(world, IVec3::new(x, y, z), breaking_player);
    }
    // Neighbours react after the break itself (the other half of a door, a
    // torch that stood on the block).
    super::block_update::world_changed(world, IVec3::new(x, y, z), false);
}

/// What a break shows its viewers right away: the destroy particles (whose
/// sound the client plays itself; BDS sends no sound for a player's break).
/// The new block reaches every viewer with the chunk's block updates; a
/// break the server completed itself also sends the breaking client the
/// block and the block above it at once, since it never predicted the break
/// (BDS).
fn broadcast_block_break(
    world: &mut World,
    breaking_player: Entity,
    chunk_entity: Entity,
    x: i32,
    y: i32,
    z: i32,
    original_block_id: u32,
) {
    let ids = super::types::block_network_ids(world);
    let particle_packet = LevelEventPacket {
        event_id: LEVEL_EVENT_PARTICLES_DESTROY_BLOCK,
        position: block_centre((x, y, z)),
        data: ids.to_wire(original_block_id) as i32,
    };
    let mut sent_to_breaker = false;
    if let Some(chunk_viewers) = world.get::<ChunkViewers>(chunk_entity) {
        for viewer_entity in chunk_viewers.iter() {
            if let Some(session) = world.get::<PlayerSession>(viewer_entity) {
                let _ = session.send(McpePacket::from(particle_packet.clone()));
                sent_to_breaker |= viewer_entity == breaking_player;
            }
        }
    }
    if !sent_to_breaker && let Some(session) = world.get::<PlayerSession>(breaking_player) {
        let _ = session.send(McpePacket::from(particle_packet));
    }
    let completed = world
        .get_mut::<BreakingState>(breaking_player)
        .and_then(|mut state| state.completing.take_if(|at| *at == (x, y, z)));
    if completed.is_some() {
        correct_block(world, breaking_player, (x, y, z));
        correct_block(world, breaking_player, (x, y + 1, z));
    }
}

/// The stack in the player's selected hotbar slot, if any.
fn held_item(world: &World, player: Entity) -> Option<crate::item::ItemStack> {
    let slot = world.get::<crate::entity::components::HeldSlot>(player)?.0;
    world
        .get::<crate::entity::components::MainInventory>(player)?
        .hotbar(slot)
        .filter(|stack| !stack.is_empty())
        .cloned()
}

/// Player state that affects break time, measured server-side: on ground
/// is a collision probe 1/16 block under the feet against block shapes
/// (not the client's flag), under water is the eye block being water.
fn mining_conditions(world: &World, player: Entity) -> super::mining::MiningConditions {
    use crate::entity::components::{Effects, PlayerState, Position};
    use crate::entity::systems::{BlockSource, collides_with_blocks};
    use crate::registry::collision::Aabb;
    let Some(eye) = world.get::<Position>(player).map(|p| p.0) else {
        return super::mining::MiningConditions::default();
    };
    let feet = eye - glam::DVec3::new(0.0, crate::entity::PLAYER_EYE_HEIGHT, 0.0);
    let probe = Aabb::new(
        feet + glam::DVec3::new(-0.3, -0.0625, -0.3),
        feet + glam::DVec3::new(0.3, 0.0, 0.3),
    );
    let underwater = world
        .block_at(eye.floor().as_ivec3())
        .zip(world.get_resource::<super::types::BlockRegistryResource>())
        .and_then(|(id, registry)| registry.0.get_by_runtime_id(id).map(|b| b.data))
        .is_some_and(|data| data.liquid && data.material == 5);
    super::mining::MiningConditions {
        on_ground: collides_with_blocks(world, probe),
        flying: world.get::<PlayerState>(player).is_some_and(|s| s.flying),
        riding: false,
        underwater,
        ..Default::default()
    }
    .with_effects(world.get::<Effects>(player))
}

/// Ticks `player` needs to break the block at `position` with the held item.
/// `u32::MAX` for unbreakable or unknown blocks.
fn player_break_ticks(world: &World, player: Entity, position: (i32, i32, i32)) -> u32 {
    let Some(block) = block_at(world, position).and_then(|id| {
        world
            .get_resource::<super::types::BlockRegistryResource>()?
            .0
            .get_by_runtime_id(id)
    }) else {
        return u32::MAX;
    };
    let tool = held_item(world, player);
    super::mining::break_ticks(block, tool.as_ref(), mining_conditions(world, player))
}

/// Apply mining wear to the held tool after breaking `block_runtime_id`
/// (shared durability rules; see `durability`).
fn wear_held_tool(world: &mut World, player: Entity, block_runtime_id: u32) {
    let Some(tool) = held_item(world, player) else {
        return;
    };
    let Some(block) = world
        .get_resource::<super::types::BlockRegistryResource>()
        .and_then(|r| r.0.get_by_runtime_id(block_runtime_id).cloned())
    else {
        return;
    };
    let wear = super::mining::mining_wear(&block, &tool);
    super::durability::wear_held(world, player, wear);
}

/// Handle block click from InventoryTransaction ItemUse::ClickBlock.
fn handle_block_click(
    world: &mut World,
    entity: Entity,
    data: &jolyne::valentine::types::ItemUseInventoryTransaction,
) -> bool {
    let clicked = (data.position.x, data.position.y, data.position.z);
    let offset = match data.face {
        0 => (0, -1, 0),
        1 => (0, 1, 0),
        2 => (0, 0, -1),
        3 => (0, 0, 1),
        4 => (-1, 0, 0),
        5 => (1, 0, 0),
        _ => {
            correct_block(world, entity, clicked);
            return false;
        }
    };
    let Some(position) = clicked
        .0
        .checked_add(offset.0)
        .zip(clicked.1.checked_add(offset.1))
        .zip(clicked.2.checked_add(offset.2))
        .map(|((x, y), z)| (x, y, z))
    else {
        return false;
    };
    let clicked_pos = IVec3::new(clicked.0, clicked.1, clicked.2);
    if !can_interact(world, entity, clicked) {
        // BDS answers a click out of reach with the corrections and the
        // player's inventory; a refused placement in reach gets only the
        // corrections.
        report_reach(world, entity, clicked);
        click_corrections(world, entity, clicked_pos, data.face);
        super::inventory::resync_inventory(world, entity);
        return false;
    }
    // A valid placement follows this interaction immediately in EventBuffer.
    // PluginManager carries interaction cancellation to the paired placement.
    if let Some(mut events) = world.get_resource_mut::<EventBuffer>() {
        events.push(ServerEvent::PlayerInteractBlock {
            entity,
            position: clicked,
            face: data.face,
        });
    }
    // What the player's permissions do not allow is answered like a click
    // out of reach.
    let refuse = |world: &World| {
        click_corrections(world, entity, clicked_pos, data.face);
        super::inventory::resync_inventory(world, entity);
    };
    let used = block_use(world, entity, clicked);
    if used.is_some() && !may(world, entity, Ability::OpenContainers) {
        refuse(world);
        return false;
    }
    match used {
        Some(BlockUse::Workbench) => {
            super::inventory::open_workbench(world, entity, clicked);
            return false;
        }
        Some(BlockUse::Container) => {
            super::containers::open(world, entity, IVec3::new(clicked.0, clicked.1, clicked.2));
            return false;
        }
        Some(BlockUse::Station(kind)) => {
            super::inventory::stations::open(world, entity, clicked_pos, kind);
            return false;
        }
        None => {}
    }
    let click_point = glam::Vec3::new(
        data.click_position.x,
        data.click_position.y,
        data.click_position.z,
    );
    // Signs (and the other blocks a click acts on) answer before placement.
    if may(world, entity, Ability::DoorsAndSwitches)
        && let Some(changed) =
            interact_with_block(world, entity, clicked_pos, (data.face, click_point))
    {
        // BDS answers a use with the player's inventory, and a use that
        // changed something also with the click corrections.
        super::inventory::resync_inventory(world, entity);
        if changed {
            click_corrections(world, entity, clicked_pos, data.face);
        }
        return false;
    }
    let in_zone = |pos: (i32, i32, i32)| zones::may_change(world, entity, pos.into());
    if !may(world, entity, Ability::Build) || !in_zone(clicked) || !in_zone(position) {
        refuse(world);
        return false;
    }
    if !adventure::may_use_item_on(world, entity, clicked) {
        // A jukebox takes its disc and gives it back in adventure too.
        if !super::jukebox::use_jukebox(world, entity, clicked_pos, data.face) {
            refuse(world);
        }
        return false;
    }
    // Spawn eggs spawn their mob on the clicked face instead of placing.
    let main_hand_selected = data.hand == jolyne::valentine::EnumsHandSlot::Mainhand
        && world
            .get::<crate::entity::components::HeldSlot>(entity)
            .is_some_and(|slot| data.slot == i32::from(slot.0));
    // Tools, bone meal, buckets and fire starters act on the clicked block
    // instead of placing anything.
    if main_hand_selected
        && super::item_use::on_block::use_on_block(
            world,
            entity,
            IVec3::new(clicked.0, clicked.1, clicked.2),
            data.face,
        )
    {
        return false;
    }
    if main_hand_selected
        && crate::entity::mob::interaction::interact::use_spawn_egg_on_spawner(
            world,
            entity,
            clicked_pos,
        )
    {
        return false;
    }
    if main_hand_selected
        && block_at(world, clicked).is_some_and(|block| block != *blocks::AIR)
        && crate::entity::mob::interaction::interact::use_spawn_egg_on_block(
            world,
            entity,
            IVec3::new(position.0, position.1, position.2),
        )
    {
        return false;
    }
    let held = held_block(world, entity);
    let names_held_stack = click_names_held_stack(world, entity, data);
    // BDS refuses a placement that names another block than the one that is there: the
    // client has not heard of a change (a sheep ate the grass it clicked).
    let matches_held =
        held.is_some() && names_held_stack && names_clicked_block(world, clicked, data);
    let placement = held
        .as_ref()
        .filter(|_| matches_held)
        .and_then(|(held_state, stack, _)| {
            let registry = &world
                .get_resource::<super::types::BlockRegistryResource>()?
                .0;
            let against = block_at(world, clicked)
                .and_then(|state| registry.get_by_runtime_id(state))
                .map(|block| block.string_id.as_str());
            if !super::placement::may_be_used_on(stack.item()?, against) {
                return None;
            }
            let held_entry = registry.get_by_runtime_id(*held_state)?;
            let rotation = world
                .get::<crate::entity::components::Rotation>(entity)
                .copied()
                .unwrap_or_default();
            let input = super::placement::PlacementInput {
                clicked: IVec3::new(clicked.0, clicked.1, clicked.2),
                face: data.face,
                click: glam::DVec3::new(
                    f64::from(data.click_position.x),
                    f64::from(data.click_position.y),
                    f64::from(data.click_position.z),
                ),
                yaw: rotation.yaw,
                pitch: rotation.pitch,
                eye: world
                    .get::<crate::entity::components::Position>(entity)
                    .map_or(glam::DVec3::ZERO, |position| position.0),
                sneaking: world
                    .get::<crate::entity::components::PlayerState>(entity)
                    .is_some_and(|state| state.sneaking),
            };
            super::placement::resolve_placement(world, held_entry, &input)
        });
    let Some(placement) = placement.filter(|placement| {
        let target = (
            placement.position.x,
            placement.position.y,
            placement.position.z,
        );
        // BDS places into a clicked air position too.
        can_interact(world, entity, clicked)
            && (can_interact(world, entity, target)
                || extends_scaffold(world, entity, clicked, data.face, target))
    }) else {
        click_corrections(world, entity, clicked_pos, data.face);
        // BDS answers a refused placement with the corrections alone; a click
        // claiming a stack the player does not hold also gets the inventory
        // back.
        if !names_held_stack {
            super::inventory::resync_inventory(world, entity);
        }
        return false;
    };
    let placement = super::placement::with_random_state(world, placement);
    let target = (
        placement.position.x,
        placement.position.y,
        placement.position.z,
    );
    if placement_upper(world, entity, target, placement.state).is_none() {
        super::operator_blocks::tell_refused(world, entity, placement.state);
        click_corrections(world, entity, clicked_pos, data.face);
        return false;
    }
    let player_id = world
        .get::<PlayerUuid>(entity)
        .map(|id| id.0.to_string())
        .unwrap_or_default();
    if let Some(slot) = world.get::<crate::entity::components::HeldSlot>(entity) {
        let slot = slot.0;
        let mut slots = world.get_resource_or_init::<PlacementSlots>();
        slots.0.push((entity, target, slot));
    }
    if let Some(mut events) = world.get_resource_mut::<EventBuffer>() {
        events.push(ServerEvent::BlockPlace {
            entity,
            player_id,
            position: target,
            block_id: placement.state,
            clicked,
            face: data.face,
        });
    }
    true
}

/// A click acting on the clicked block itself (round 2 of the blocks lane:
/// `testdata/bds-placements-*.json`): `None` when the block does not react
/// to this click, else whether the click changed something (BDS then sends
/// the click corrections).
fn interact_with_block(
    world: &mut World,
    entity: Entity,
    clicked: IVec3,
    (face, point): (u8, glam::Vec3),
) -> Option<bool> {
    if sneaking_with_item(world, entity) {
        return None;
    }
    super::block_update::stepped::touched(world, clicked);
    let held = held_item(world, entity).filter(|stack| !stack.is_empty());
    let held_id = held.as_ref().map(|stack| stack.item_id().to_owned());
    // What a click changes in a column where the player may not build is refused
    // like a placement there. Doors, containers, bells, vaults and the like stay
    // open: which BDS leaves so is not measured.
    if changes_a_block(world, clicked) && !zones::may_change(world, entity, clicked) {
        return None;
    }
    super::signs::used(world, entity, clicked, held_id.as_deref())
        .or_else(|| super::flower_pots::used(world, entity, clicked, face))
        .or_else(|| super::operator_blocks::used(world, entity, clicked))
        .or_else(|| {
            caused_by(world, entity, |world| {
                super::block_use::used(world, entity, clicked)
                    .or_else(|| super::dragon_egg::used(world, entity, clicked))
                    .or_else(|| super::utility::used(world, entity, clicked, (face, point)))
            })
        })
        .or_else(|| crate::entity::mob::interaction::leash::use_fence(world, entity, clicked))
        .or_else(|| crate::entity::player_life::sleep::used(world, entity, clicked))
        .or_else(|| takes_no_block(world, entity, clicked))
}

/// Whether the block at `pos` is one that a click fills, turns or sends away: a flower
/// pot, the dragon egg and those of [`super::utility::changed_by_click`].
fn changes_a_block(world: &World, pos: IVec3) -> bool {
    super::flower_pots::is_pot(world, pos)
        || super::dragon_egg::is_egg(world, pos)
        || super::utility::changed_by_click(world, pos)
}

/// Blocks whose click is used up though nothing happens: no block is placed
/// against them unless the player sneaks (BDS 1.26.51,
/// `measured/block_surroundings.json`).
fn takes_no_block(world: &mut World, entity: Entity, clicked: IVec3) -> Option<bool> {
    held_block(world, entity)?;
    let block = world
        .get_resource::<super::types::BlockRegistryResource>()?
        .0
        .block_id(block_at(world, (clicked.x, clicked.y, clicked.z))?)?;
    let answers = matches!(
        block,
        BlockId::CAULDRON
            | BlockId::COMPOSTER
            | BlockId::LECTERN
            | BlockId::JUKEBOX
            | BlockId::VAULT
    );
    // A jukebox gives its disc back first, whatever the hand holds.
    (answers && !super::jukebox::holds_disc(world, clicked)).then_some(false)
}

/// Whether the click names the kind of block that is at `clicked`, by either of the
/// numbers a client may know it by. One that names none we know does, and so does one
/// that names another state of it: what BDS makes of that is not measured.
fn names_clicked_block(
    world: &World,
    clicked: (i32, i32, i32),
    data: &jolyne::valentine::types::ItemUseInventoryTransaction,
) -> bool {
    use crate::registry::block::{BlockNetworkIds, BlockRegistry};
    let kind = |state| {
        let block = BlockRegistry::vanilla().get_by_runtime_id(state)?;
        Some(block.string_id.as_str())
    };
    let there = block_at(world, clicked).and_then(kind);
    let mut named = [BlockNetworkIds::Hashed, BlockNetworkIds::Sequential]
        .into_iter()
        .filter(|_| data.target_block_id != 0)
        .filter_map(|ids| ids.from_wire(data.target_block_id))
        .filter_map(kind)
        .peekable();
    there.is_none() || named.peek().is_none() || named.any(|named| Some(named) == there)
}

/// Whether the click's item is the stack in the player's selected hotbar
/// slot as the server described it (item, count, data, user data and block),
/// or an empty hand for an empty slot.
fn click_names_held_stack(
    world: &World,
    entity: Entity,
    data: &jolyne::valentine::types::ItemUseInventoryTransaction,
) -> bool {
    use crate::entity::components::{HeldSlot, MainInventory};
    let Some(slot) = world.get::<HeldSlot>(entity).map(|slot| slot.0) else {
        return false;
    };
    if data.hand != jolyne::valentine::EnumsHandSlot::Mainhand || data.slot != i32::from(slot) {
        return false;
    }
    let stack = world
        .get::<MainInventory>(entity)
        .and_then(|inventory| inventory.0.item(usize::from(slot)))
        .filter(|stack| !stack.is_empty());
    let Some(stack) = stack else {
        return data.item.id == 0;
    };
    let block_ids = super::types::block_network_ids(world);
    stack
        .item()
        .is_some_and(|item| i32::from(data.item.id) == item.network_id())
        && data.item.stacksize == u16::from(stack.count)
        && u32::try_from(stack.damage).ok() == Some(data.item.auxvalue)
        && (crate::item::user_data::is_stored(
            stack.item_id(),
            stack.nbt(),
            &data.item.user_data_buffer,
        ) || stack.user_data() == data.item.user_data_buffer)
        && u32::try_from(stack.runtime_id)
            .ok()
            .map(|id| block_ids.item_block_to_wire(i32::from(data.item.id), id))
            == Some(data.item.block_runtime_id)
}

/// Validate placing `state` at `position` with the player's held block and
/// return the extra upper-half block (doors), `Some(None)` when there is
/// none, or `None` when the placement is not allowed (wrong item, occupied
/// target, entity in the way).
///
/// Runs both when the click is received and again at commit, after plugin
/// dispatch, so the world may have changed in between.
#[allow(clippy::option_option)]
fn placement_upper(
    world: &mut World,
    entity: Entity,
    position: (i32, i32, i32),
    state: u32,
) -> Option<Option<(IVec3, u32)>> {
    use super::placement::{double_slab, obstructed, placed_boxes};
    let registry = world
        .get_resource::<super::types::BlockRegistryResource>()?
        .0
        .clone();
    let (held_state, _, _) = held_block(world, entity)?;
    let held = registry.get_by_runtime_id(held_state)?;
    let placed = registry.get_by_runtime_id(state)?;
    if !super::operator_blocks::may_place(world, entity, placed) {
        return None;
    }
    let pos = IVec3::new(position.0, position.1, position.2);
    let current_state = block_at(world, position)?;
    let current = registry.get_by_runtime_id(current_state)?;
    let merging_slab = double_slab(&registry, held).is_some_and(|double| {
        double.string_id == placed.string_id && current.string_id == held.string_id
    });
    // Stacking blocks and candle cakes go into the block that is there.
    let grows = (super::placement::stacks(placed)
        && current.string_id == placed.string_id
        && current_state != state)
        || (current.block_id() == BlockId::CAKE && placed.string_id.ends_with("candle_cake"));
    let fills_free_space = super::placement::places_as(held, placed)
        && (super::placement::builds_over(placed, current, current_state) || grows);
    if !(merging_slab || fills_free_space) {
        return None;
    }
    let upper = if merging_slab {
        None
    } else {
        super::placement::second_block(&*world, placed, pos, state)?
    };
    let mut boxes = placed_boxes(&registry, pos, state);
    if let Some((above, upper_state)) = upper {
        boxes.extend(placed_boxes(&registry, above, upper_state));
    }
    if obstructed(world, &boxes) {
        return None;
    }
    // Both blocks of a bed or door go where the player may build.
    let second = upper.map(|(at, _)| at);
    [Some(pos), second]
        .into_iter()
        .flatten()
        .all(|at| zones::may_change(world, entity, at))
        .then_some(upper)
}

/// Whether `player` extends the scaffolding it clicked at `clicked` as far as
/// `position`, which may be out of its reach: only the click has to be in it, as
/// in Java Edition (BDS is not measured).
fn extends_scaffold(
    world: &World,
    player: Entity,
    clicked: (i32, i32, i32),
    face: u8,
    position: (i32, i32, i32),
) -> bool {
    let holds_scaffolding = held_block(world, player).is_some_and(|(state, ..)| {
        let registry = world.get_resource::<super::types::BlockRegistryResource>();
        registry.is_some_and(|registry| registry.0.is(state, BlockId::SCAFFOLDING))
    });
    let yaw = world
        .get::<crate::entity::components::Rotation>(player)
        .map_or(0.0, |rotation| rotation.yaw);
    holds_scaffolding
        && can_interact(world, player, clicked)
        && named(
            world,
            block_at(world, clicked).unwrap_or(*blocks::AIR),
            "minecraft:scaffolding",
        )
        && block_at(world, position).is_some()
        && super::block_update::scaffold::extended(world, clicked.into(), face, yaw)
            == Some(position.into())
}

/// Set a block at world coordinates, broadcast the change to the chunk's
/// viewers (with the place sound when `place_sound`), schedule gravity
/// checks for the block and the one above it, and run the block updates the
/// change causes (neighbour-dependent states, unsupported neighbours; see
/// [`super::block_update`]).
///
/// The viewers are told of all of it when this returns, so what the caller sends
/// next (a sound, an event) follows the block, as on BDS. Inside
/// [`together::together`] they are not: there the caller asks for it
/// ([`together::tell`]).
pub(crate) fn set_block(world: &mut World, pos: IVec3, block_runtime_id: u32, place_sound: bool) {
    let block_runtime_id = super::liquids::soaked_state(world, pos, block_runtime_id);
    together::together(world, |world| {
        write_block(world, pos, block_runtime_id, place_sound);
        super::block_update::world_changed(world, pos, true);
    });
}

/// The block at `pos` goes to another of its states: its neighbours look at it,
/// but it does not look for its own hold again as a block set there does. BDS
/// 1.26.51 switches a lever that hangs on nothing, and it stays.
pub(crate) fn switch_block(world: &mut World, pos: IVec3, state: u32) {
    together::together(world, |world| {
        write_block(world, pos, state, false);
        super::block_update::world_changed(world, pos, false);
    });
}

/// [`set_block`] over whatever is there: what a block gone this way held (a
/// chest, a furnace, a lectern) falls as items, the block itself drops nothing.
pub(crate) fn replace_block(world: &mut World, pos: IVec3, block_runtime_id: u32) {
    let broken = super::containers::breaking(world, pos);
    let held = super::utility::breaking(world, pos);
    set_block(world, pos, block_runtime_id, false);
    if let Some(broken) = broken {
        super::containers::drop_contents(world, pos, broken);
    }
    held.spill(world, pos);
}

/// [`set_block`] as a command writes a block (`/setblock`): only the block
/// layer is sent, even when the liquid layer changed. BDS 1.26.51 sends no
/// liquid-layer update when a command sets a block that keeps water into
/// water, or air over a waterlogged block (the client keeps or drops the
/// water itself; `tools/bds-sweep/scripts/liquid-layer-writes.txt`). Water a
/// block brings into a dry place is sent: the client cannot know of it.
pub(crate) fn set_block_by_command(world: &mut World, pos: IVec3, block_runtime_id: u32) {
    let block_runtime_id = super::liquids::soaked_state(world, pos, block_runtime_id);
    let block_runtime_id = super::liquids::evaporate::dried(world, pos, block_runtime_id);
    let was_dry = is_dry(world, pos);
    let Some(stored) = store_untold(world, pos, block_runtime_id, true) else {
        return;
    };
    let block_layer = Stored {
        layer: stored.layer.filter(|_| was_dry),
        ..stored
    };
    // Told when this returns, as [`set_block`]'s are.
    together::together(world, |world| {
        show(world, &block_layer, pos, false);
        super::block_update::world_set_by_command(world, pos);
    });
}

/// Whether neither the block nor the liquid layer at `pos` holds a liquid.
fn is_dry(world: &World, pos: IVec3) -> bool {
    world
        .get_resource::<super::types::BlockRegistryResource>()
        .is_some_and(|registry| {
            [block_at(world, (pos.x, pos.y, pos.z)), layer_at(world, pos)]
                .into_iter()
                .flatten()
                .all(|state| registry.0.liquid_state(state).is_none())
        })
}

/// Write one of the many blocks a command changes (`/fill`, `/clone`,
/// `/structure load`), without block updates: the viewers are told once, with
/// the tick's batched block updates and the `flags` BDS 1.26.51 sends there
/// (the command capture's `UpdateSubChunkBlocks`). The liquid layer is sent
/// only where the block brought water into a dry place, as
/// [`set_block_by_command`] does.
pub(crate) fn write_block_by_command(
    world: &mut World,
    pos: IVec3,
    block_runtime_id: u32,
    flags: u32,
) {
    let block_runtime_id = super::liquids::evaporate::dried(world, pos, block_runtime_id);
    let was_dry = is_dry(world, pos);
    let stored = store_block_flagged(world, pos, block_runtime_id, true, flags);
    if stored.is_some_and(|stored| stored.layer.is_some()) && was_dry {
        queue_update(world, pos, 1, flags);
    }
}

/// Send what `layer` (0: the block, 1: the liquid) at `pos` holds with the
/// tick's batched block updates, without writing it.
pub(crate) fn queue_update(world: &mut World, pos: IVec3, layer: u8, flags: u32) {
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    let Some(chunk_entity) = world
        .get_resource::<ChunkManager>()
        .and_then(|chunks| chunks.get_by_coords(cx, cz))
    else {
        return;
    };
    together::note(world, chunk_entity, pos, layer, flags);
}

/// [`set_block`] without block updates: store the block, broadcast it and
/// schedule gravity checks.
pub(crate) fn write_block(world: &mut World, pos: IVec3, block_runtime_id: u32, place_sound: bool) {
    let block_runtime_id = super::liquids::evaporate::dried(world, pos, block_runtime_id);
    let Some(stored) = store_untold(world, pos, block_runtime_id, true) else {
        return;
    };
    show(world, &stored, pos, place_sound);
}

/// Tells the viewers of what was stored at `pos`, once: with the tick's batch or
/// that of [`together`], after the click corrections and ahead of new actors, as
/// BDS does. A block that has an actor is sent now, for the actor's data follows
/// it, and so is one with a place sound.
fn show(world: &mut World, stored: &Stored, pos: IVec3, place_sound: bool) {
    let held = together::holds_back(world);
    if !held && (place_sound || super::block_actors::may_have_one(world, stored.block)) {
        send_block(world, stored, pos);
    } else {
        let flags = BlockBroadcastEvent::FLAGS;
        together::note(world, stored.chunk, pos, 0, flags);
        if stored.layer.is_some() {
            together::note(world, stored.chunk, pos, 1, flags);
        }
    }
    if place_sound {
        together::tell(world);
        sound_placed(world, stored, pos);
    }
}

/// [`write_block`] for the redstone circuit's own changes: not noted as an
/// outside change, so the circuit does not see its own writes as a player's
/// edit (which would recover burnt-out torches and delay what it sees).
pub(crate) fn write_circuit_block(world: &mut World, pos: IVec3, block_runtime_id: u32) {
    let Some(stored) = store_untold(world, pos, block_runtime_id, false) else {
        return;
    };
    show(world, &stored, pos, false);
}

/// [`write_circuit_block`] for a block a piston brought to `pos`: BDS 1.26.51
/// tells it, and the liquid layer whatever it holds, with the flags of a copied
/// block (`testdata/bds-placements-pistons.json`).
pub(crate) fn land_circuit_block(world: &mut World, pos: IVec3, block_runtime_id: u32) {
    let flags = BlockBroadcastEvent::COPIED;
    if let Some(stored) = store_untold(world, pos, block_runtime_id, false) {
        together::note(world, stored.chunk, pos, 0, flags);
        together::note(world, stored.chunk, pos, 1, flags);
    }
}

/// Put out a fire or soul fire block at `pos` (it becomes air).
pub(crate) fn extinguish_fire(world: &mut World, pos: IVec3) {
    let Some(registry) = world
        .get_resource::<crate::server::game::types::BlockRegistryResource>()
        .map(|r| r.0.clone())
    else {
        return;
    };
    let burning = block_at(world, (pos.x, pos.y, pos.z))
        .and_then(|id| registry.get_by_runtime_id(id))
        .is_some_and(|b| {
            matches!(
                b.string_id.as_str(),
                "minecraft:fire" | "minecraft:soul_fire"
            )
        });
    if burning && let Some(air) = registry.default_state_id_by_name("minecraft:air") {
        set_block(world, pos, air, false);
    }
}

/// [`set_block`] whose update reaches the viewers only with the tick's
/// batched block updates, after what the server sends meanwhile (BDS answers
/// a flint and steel click with its corrections first).
pub(crate) fn set_block_batched(world: &mut World, pos: IVec3, block_runtime_id: u32) {
    store_block(world, pos, block_runtime_id, true);
    super::block_update::world_changed(world, pos, true);
}

/// What [`store_block`] stored at a position.
pub(crate) struct Stored {
    pub chunk: Entity,
    /// The block stored (air set over a waterlogged block leaves its water).
    pub block: u32,
    /// The new liquid layer, when it changed.
    pub layer: Option<u32>,
}

/// [`store_untold`], queued on the tick's batched block updates
/// ([`BlockBroadcastEvent`]).
pub(crate) fn store_block(
    world: &mut World,
    pos: IVec3,
    block_runtime_id: u32,
    outside: bool,
) -> Option<Stored> {
    let flags = BlockBroadcastEvent::FLAGS;
    store_block_flagged(world, pos, block_runtime_id, outside, flags)
}

/// [`store_block`] that is sent with the `UpdateBlock` `flags`.
fn store_block_flagged(
    world: &mut World,
    pos: IVec3,
    block_runtime_id: u32,
    outside: bool,
    flags: u32,
) -> Option<Stored> {
    let stored = store_untold(world, pos, block_runtime_id, outside)?;
    together::note(world, stored.chunk, pos, 0, flags);
    Some(stored)
}

/// Store `block_runtime_id` at `pos`; the caller tells the viewers: water in the liquid layer stays when the new block holds water
/// ([`super::liquids::stored`]); block observers and gravity checks hear of
/// the change, and the redstone circuit does when `outside` (anything but the
/// circuit's own writes).
pub(crate) fn store_untold(
    world: &mut World,
    pos: IVec3,
    block_runtime_id: u32,
    outside: bool,
) -> Option<Stored> {
    let (x, y, z) = (pos.x, pos.y, pos.z);
    let (cx, cz) = world_to_chunk_coords(x, z);
    let (local_x, local_y, local_z) = world_to_local_coords(x, y, z);

    let chunk_entity = {
        let chunk_manager = world.get_resource::<ChunkManager>()?;
        // Nothing is stored or shown above or below the dimension's blocks.
        if !chunk_manager.build_range().contains(&y) {
            return None;
        }
        chunk_manager.get_by_coords(cx, cz)
    };

    let Some(chunk_entity) = chunk_entity else {
        debug!(chunk = ?(cx, cz), "place_block: chunk not found");
        return None;
    };

    let (old_block_id, old_layer) = world
        .get::<crate::world::ecs::ChunkData>(chunk_entity)
        .map(|cd| {
            (
                cd.inner.get_block(local_x, local_y, local_z),
                cd.inner.get_block_layer(local_x, local_y, local_z, 1),
            )
        })
        .unwrap_or((0, *blocks::AIR));
    let (block, layer) = match world.get_resource::<super::types::BlockRegistryResource>() {
        Some(registry) => {
            super::liquids::stored(&registry.0, old_block_id, old_layer, block_runtime_id)
        }
        None => (block_runtime_id, *blocks::AIR),
    };

    // A copper chest that ages is still the same chest, a statue the same
    // statue.
    let kept = super::containers::actor_kept(world, chunk_entity, pos, old_block_id, block)
        .or_else(|| super::golem_statue::actor_kept(world, chunk_entity, pos, old_block_id, block));

    // Update chunk data
    let mut chunk_data = world.get_mut::<crate::world::ecs::ChunkData>(chunk_entity)?;
    if layer == *blocks::AIR && old_layer == *blocks::AIR {
        chunk_data.inner.set_block(local_x, local_y, local_z, block);
    } else {
        chunk_data
            .inner
            .set_block_layers(local_x, local_y, local_z, block, Some(layer));
    }
    if let Some(actor) = kept {
        chunk_data.inner.set_block_entity(actor);
    }

    if let Some(mut state_flags) = world.get_mut::<crate::world::ecs::ChunkStateFlags>(chunk_entity)
    {
        state_flags.mark_needs_rebroadcast();
    }

    world.trigger(BlockChanged {
        chunk_entity,
        block_pos: IVec3::new(x, y, z),
        old_block: old_block_id,
        new_block: block,
    });
    if outside {
        super::redstone::note_change(world, pos, old_block_id, block);
    }

    super::falling::schedule_gravity_checks(world, pos);
    Some(Stored {
        chunk: chunk_entity,
        block,
        layer: (layer != old_layer).then_some(layer),
    })
}

/// Send what was stored at `pos` to the chunk's viewers: the block, then the
/// liquid layer when it changed.
fn send_block(world: &World, stored: &Stored, pos: IVec3) {
    let network = super::types::block_network_ids(world);
    let layers = [(0, Some(stored.block)), (1, stored.layer)];
    for (layer, state) in layers {
        let Some(state) = state else {
            continue;
        };
        let packet = McpePacket::from(jolyne::valentine::UpdateBlockPacket {
            block_position: super::block_actors::block_pos(pos),
            block_runtime_id: network.to_wire(state),
            flags: BLOCK_UPDATE_NEIGHBOURS | BLOCK_UPDATE_NETWORK,
            layer,
        });
        super::block_actors::broadcast(world, pos, &packet, None);
    }
}

/// The place sound of the block that was stored at `pos`.
fn sound_placed(world: &World, stored: &Stored, pos: IVec3) {
    let block = super::types::block_network_ids(world).to_wire(stored.block);
    let at = pos.as_dvec3() + glam::DVec3::splat(0.5);
    crate::entity::mob::net::sound::play_level_sound(world, None, at, "place", block as i32);
}

/// Store `state` in the liquid layer at `pos` without sending it (the
/// liquid engine batches what it sends). `None` when the chunk is not loaded.
pub(crate) fn store_layer(world: &mut World, pos: IVec3, state: u32) -> Option<Entity> {
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
    let chunk = world
        .get_resource::<ChunkManager>()?
        .get_by_coords(cx, cz)?;
    let mut data = world.get_mut::<crate::world::ecs::ChunkData>(chunk)?;
    let block = data.inner.get_block(x, y, z);
    data.inner.set_block_layers(x, y, z, block, Some(state));
    let by_itself = world.contains_resource::<crate::world::ecs::ByItself>();
    if let Some(mut flags) = world.get_mut::<crate::world::ecs::ChunkStateFlags>(chunk) {
        // No `BlockChanged` marks the chunk for saving: the block is the same.
        if by_itself {
            flags.mark_changed_by_itself();
        } else {
            flags.mark_dirty();
        }
        flags.mark_needs_rebroadcast();
    }
    Some(chunk)
}

/// Tells the viewers of what [`store_layer`] left at `pos` in `chunk`, with the
/// other changes ([`together`]).
pub(crate) fn show_layer(world: &mut World, chunk: Entity, pos: IVec3) {
    together::note(world, chunk, pos, 1, BlockBroadcastEvent::FLAGS);
}

/// The liquid-layer block at `pos` (air when empty); `None` outside the
/// world or in an unloaded chunk.
pub(crate) fn layer_at(world: &World, pos: IVec3) -> Option<u32> {
    let chunks = world.get_resource::<ChunkManager>()?;
    if !chunks.build_range().contains(&pos.y) {
        return None;
    }
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    let chunk = chunks.get_by_coords(cx, cz)?;
    let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
    Some(
        world
            .get::<crate::world::ecs::ChunkData>(chunk)?
            .inner
            .get_block_layer(x, y, z, 1),
    )
}

/// Break the block `state` at `pos`, which can no longer stay where it is
/// (its support or soil is gone): viewers see the break particles, the block
/// becomes air without block updates of its own (the update pass that found
/// it runs them) and it drops what it drops by hand, without the correct-tool
/// requirement (a popped grindstone drops itself), plus any container
/// contents.
pub(crate) fn pop_block(world: &mut World, pos: IVec3, state: u32) {
    break_loose(world, pos, state, super::block_drops::popped_drops);
}

/// [`pop_block`] for a block that water breaks
/// ([`super::block_drops::washed_drops`]).
pub(crate) fn wash_block(world: &mut World, pos: IVec3, state: u32) {
    break_loose(world, pos, state, super::block_drops::washed_drops);
}

/// [`pop_block`] for a block that lost its hold
/// ([`super::block_drops::unheld_drops`]).
pub(crate) fn pop_unheld_block(world: &mut World, pos: IVec3, state: u32) {
    break_loose(world, pos, state, super::block_drops::unheld_drops);
}

fn break_loose(
    world: &mut World,
    pos: IVec3,
    state: u32,
    drops: fn(&mut World, u32) -> Vec<crate::item::ItemStack>,
) {
    break_particles(world, pos, state);
    to_block(world, pos, state, GameEvent::BlockDestroy, None);
    let broken = super::containers::breaking(world, pos);
    let held = super::utility::breaking(world, pos);
    write_block(world, pos, *blocks::AIR, false);
    if !super::containers::BrokenContainer::is_whole(broken.as_ref()) {
        for stack in drops(world, state) {
            let stack = super::block_drops::as_own(stack, held.own.as_ref());
            super::block_drops::pop_resource(world, pos, stack);
        }
    }
    if let Some(broken) = broken {
        super::containers::drop_contents(world, pos, broken);
    }
    held.spill(world, pos);
    break_other_half(world, pos, state);
}

/// Break the half that goes with the half `state` of a small dripleaf just
/// broken at `pos`, whatever broke it. It pops: by hand it drops nothing.
pub(crate) fn break_other_half(world: &mut World, pos: IVec3, state: u32) {
    if !world.contains_resource::<super::types::BlockRegistryResource>() {
        return;
    }
    super::redstone::hook_gone(world, pos, state);
    if let Some((at, other)) = super::block_update::support::broken_with(world, pos, state) {
        pop_block(world, at, other);
        super::block_update::world_changed(world, at, false);
    }
}

/// Send the destroy particles of `state` at `pos` to the chunk's viewers.
pub(super) fn break_particles(world: &World, pos: IVec3, state: u32) {
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    let chunk = world
        .get_resource::<ChunkManager>()
        .and_then(|chunks| chunks.get_by_coords(cx, cz));
    if let Some(viewers) = chunk.and_then(|chunk| world.get::<ChunkViewers>(chunk)) {
        let particles = LevelEventPacket {
            event_id: LEVEL_EVENT_PARTICLES_DESTROY_BLOCK,
            position: Vec3 {
                x: pos.x as f32 + 0.5,
                y: pos.y as f32 + 0.5,
                z: pos.z as f32 + 0.5,
            },
            data: super::types::block_network_ids(world).to_wire(state) as i32,
        };
        for viewer in viewers.iter() {
            if let Some(session) = world.get::<PlayerSession>(viewer) {
                let _ = session.send(McpePacket::from(particles.clone()));
            }
        }
    }
}

/// What the block `state` leaves beside its drops where a command's `destroy`
/// or an explosion took it from `pos`: its experience and its silverfish.
pub(crate) fn destroyed(world: &mut World, pos: IVec3, state: u32) {
    super::block_drops::drop_destroyed_experience(world, pos, state);
    crate::entity::mob::life::infested::broken(world, pos, state, None);
}

/// Break the block at `pos` without a breaker, as `/setblock … destroy` and
/// `/fill … destroy` do: viewers see the break particles, the block becomes
/// air, and its tool-less drops and any container contents fall as items
/// (BDS's order: `LevelEvent` 2001, `UpdateBlock`, `AddItemActor`). Ore gives
/// its experience and an infested block its silverfish. The viewers are told when
/// this returns, as by [`set_block`].
pub(crate) fn destroy_block(world: &mut World, pos: IVec3) {
    destroy_block_by(world, pos, None);
}

/// [`destroy_block`] for a caller that sends the cleared block itself, or leaves
/// it to the tick's batch (`/fill`): `clear` writes the air.
pub(crate) fn destroy_block_with(world: &mut World, pos: IVec3, clear: impl FnOnce(&mut World)) {
    destroy(world, pos, None, clear);
}

/// [`destroy_block`], its drops those of a break with `tool`.
pub(crate) fn destroy_block_by(
    world: &mut World,
    pos: IVec3,
    tool: Option<&crate::item::ItemStack>,
) {
    together::together(world, |world| {
        destroy(world, pos, tool, |world| {
            write_block(world, pos, *blocks::AIR, false);
        });
    });
}

fn destroy(
    world: &mut World,
    pos: IVec3,
    tool: Option<&crate::item::ItemStack>,
    clear: impl FnOnce(&mut World),
) {
    let Some(original) = block_at(world, (pos.x, pos.y, pos.z)) else {
        return;
    };
    if original == *blocks::AIR {
        return;
    }
    break_particles(world, pos, original);
    to_block(world, pos, original, GameEvent::BlockDestroy, None);
    let broken = super::containers::breaking(world, pos);
    let held = super::utility::breaking(world, pos);
    clear(world);
    if !super::containers::BrokenContainer::is_whole(broken.as_ref()) {
        super::block_drops::drop_block_items_as(world, pos, original, tool, held.own.as_ref());
    }
    destroyed(world, pos, original);
    if let Some(broken) = broken {
        super::containers::drop_contents(world, pos, broken);
    }
    held.spill(world, pos);
    break_other_half(world, pos, original);
    super::block_update::world_changed(world, pos, false);
}

/// Take away the block at `pos` as the ender dragon does: without its drops, but
/// with what a container held.
pub(crate) fn crush_block(world: &mut World, pos: IVec3) {
    let Some(original) = block_at(world, (pos.x, pos.y, pos.z)) else {
        return;
    };
    let broken = super::containers::breaking(world, pos);
    let held = super::utility::breaking(world, pos);
    write_block(world, pos, *blocks::AIR, false);
    if let Some(broken) = broken {
        super::containers::drop_contents(world, pos, broken);
    }
    held.spill(world, pos);
    break_other_half(world, pos, original);
    super::block_update::world_changed(world, pos, false);
}

mod adventure;
pub(crate) mod together;

#[cfg(test)]
mod breaking_tests;
#[cfg(test)]
mod destroyed_tests;
#[cfg(test)]
mod ice_tests;
#[cfg(test)]
mod infested_tests;
#[cfg(test)]
mod tile_drops_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::components::{GameMode, HeldSlot, MainInventory, Position};
    use crate::protection::Tier;
    use crate::world::ecs::{ChunkData, ChunkPosition};
    use glam::DVec3;

    fn block_world(mode: GameMode, position: DVec3) -> (World, Entity, Entity) {
        let mut world = World::new();
        world.insert_resource(ChunkManager::new(
            crate::world::WorldConfig::void_spawn_platform(1),
        ));
        world.insert_resource(EventBuffer::default());
        world.insert_resource(super::super::types::ServerConfigResource(Default::default()));
        world.insert_resource(crate::ecs::resources::TickCounter::default());
        world.insert_resource(super::super::types::BlockRegistryResource(
            std::sync::Arc::new(crate::registry::BlockRegistry::vanilla().clone()),
        ));
        world.insert_resource(Messages::<BlockBroadcastEvent>::default());
        let mut chunk = crate::world::chunk::Chunk::new(0, 0);
        chunk.set_block(1, 64, 1, *blocks::STONE);
        let chunk = world.spawn(ChunkData::new(chunk)).id();
        world
            .resource_mut::<ChunkManager>()
            .insert(ChunkPosition::new(0, 0), chunk);
        let player = world
            .spawn((
                mode,
                Position(position),
                MainInventory::default(),
                HeldSlot::default(),
            ))
            .id();
        (world, player, chunk)
    }

    #[test]
    fn stations_open_when_used_unless_sneaking_with_an_item() {
        use crate::entity::components::{PlayerState, StationKind};
        let (mut world, player, chunk) =
            block_world(GameMode::Survival, DVec3::new(1.5, 65.62, 1.5));
        world.entity_mut(player).insert(PlayerState::default());
        for (block, kind) in [
            ("minecraft:damaged_anvil", StationKind::Anvil),
            ("minecraft:grindstone", StationKind::Grindstone),
            ("minecraft:enchanting_table", StationKind::EnchantingTable),
        ] {
            let state = crate::registry::BlockRegistry::vanilla()
                .default_state_id_by_name(block)
                .unwrap();
            world
                .get_mut::<ChunkData>(chunk)
                .unwrap()
                .inner
                .set_block(1, 64, 1, state);
            assert_eq!(
                block_use(&world, player, (1, 64, 1)),
                Some(BlockUse::Station(kind)),
                "{block}"
            );
        }
        world.get_mut::<PlayerState>(player).unwrap().sneaking = true;
        world
            .get_mut::<MainInventory>(player)
            .unwrap()
            .0
            .set_item(0, crate::item::test_support::stack("minecraft:stone", 1))
            .unwrap();
        assert_eq!(block_use(&world, player, (1, 64, 1)), None);
    }

    #[test]
    fn crafting_table_use_wins_unless_sneaking_with_an_item() {
        use crate::entity::components::PlayerState;
        let (mut world, player, chunk) =
            block_world(GameMode::Survival, DVec3::new(1.5, 65.62, 1.5));
        let table = crate::registry::BlockRegistry::vanilla()
            .default_state_id_by_name("minecraft:crafting_table")
            .unwrap();
        world
            .get_mut::<ChunkData>(chunk)
            .unwrap()
            .inner
            .set_block(1, 64, 1, table);
        world.entity_mut(player).insert(PlayerState::default());
        assert_eq!(
            block_use(&world, player, (1, 64, 1)),
            Some(BlockUse::Workbench)
        );
        world.get_mut::<PlayerState>(player).unwrap().sneaking = true;
        assert!(
            block_use(&world, player, (1, 64, 1)).is_some(),
            "sneaking, empty hand"
        );
        world
            .get_mut::<MainInventory>(player)
            .unwrap()
            .0
            .set_item(0, crate::item::test_support::stack("minecraft:stone", 1))
            .unwrap();
        assert!(
            block_use(&world, player, (1, 64, 1)).is_none(),
            "sneaking with an item places"
        );
        world.get_mut::<PlayerState>(player).unwrap().sneaking = false;
        assert_eq!(
            block_use(&world, player, (1, 64, 1)),
            Some(BlockUse::Workbench)
        );
        assert!(
            block_use(&world, player, (1, 65, 1)).is_none(),
            "air is not a table"
        );
    }

    #[test]
    fn distant_break_leaves_block_unchanged() {
        let (mut world, player, chunk) =
            block_world(GameMode::Creative, DVec3::new(100.0, 64.0, 100.0));
        break_block(&mut world, player, (1, 64, 1), true);
        assert_eq!(
            world
                .get::<ChunkData>(chunk)
                .unwrap()
                .inner
                .get_block(1, 64, 1),
            *blocks::STONE
        );
    }

    /// Reach holds in every tier. The exception opens the distance and nothing
    /// else: whoever may not break blocks still breaks none.
    #[test]
    fn a_distant_block_breaks_only_by_exception() {
        let breaks = |mode: GameMode, protection: Protection| {
            let (mut world, player, _) = block_world(mode, DVec3::new(100.0, 64.0, 100.0));
            protect(&mut world, protection);
            break_block(&mut world, player, (1, 64, 1), mode.instant_break())
        };
        for tier in Tier::ALL {
            assert!(!breaks(GameMode::Creative, Protection::of_tier(tier)));
        }
        assert!(breaks(GameMode::Creative, Protection::loosest()));
        assert!(!breaks(GameMode::Adventure, Protection::loosest()));
    }

    #[test]
    fn adventure_break_leaves_block_unchanged() {
        let (mut world, player, chunk) =
            block_world(GameMode::Adventure, DVec3::new(1.0, 64.0, 1.0));
        break_block(&mut world, player, (1, 64, 1), false);
        assert_eq!(
            world
                .get::<ChunkData>(chunk)
                .unwrap()
                .inner
                .get_block(1, 64, 1),
            *blocks::STONE
        );
    }

    /// Only the first `MAX_BLOCK_ACTIONS` actions of one `PlayerAuthInput` are processed.
    #[test]
    fn block_actions_past_the_per_input_limit_are_ignored() {
        let (mut world, player, _) = block_world(GameMode::Creative, DVec3::new(1.0, 64.0, 1.0));
        world.init_resource::<crate::ecs::resources::TickCounter>();
        let action = jolyne::valentine::PlayerBlockActionData {
            player_action_type: EnumsPlayerActionType::CreativeDestroyBlock,
            position: BlockPos { x: 1, y: 64, z: 1 },
            facing: 1,
        };
        process_auth_input_block_actions(&mut world, player, &vec![action; MAX_BLOCK_ACTIONS + 6]);
        let breaks = world
            .resource_mut::<EventBuffer>()
            .drain()
            .iter()
            .filter(|event| matches!(event, ServerEvent::BlockBreak { .. }))
            .count();
        assert_eq!(breaks, MAX_BLOCK_ACTIONS);
    }

    #[test]
    fn creative_break_is_only_an_intent_until_plugins_allow_it() {
        let (mut world, player, chunk) =
            block_world(GameMode::Creative, DVec3::new(1.0, 64.0, 1.0));
        break_block(&mut world, player, (1, 64, 1), true);
        assert_eq!(
            world
                .get::<ChunkData>(chunk)
                .unwrap()
                .inner
                .get_block(1, 64, 1),
            *blocks::STONE
        );
        assert!(matches!(
            world.resource_mut::<EventBuffer>().drain().as_slice(),
            [ServerEvent::BlockBreak { .. }]
        ));
    }

    fn placement(world: &mut World) -> jolyne::valentine::ItemUseInventoryTransaction {
        use crate::registry::{BlockRegistry, ItemRegistry};
        use std::sync::Arc;
        let mut items = ItemRegistry::new();
        items.load_vanilla();
        let id = items.get_by_name("minecraft:stone").unwrap().network_id();
        world.insert_resource(super::super::types::ItemRegistryResource(Arc::new(items)));
        world.insert_resource(super::super::types::BlockRegistryResource(Arc::new(
            BlockRegistry::vanilla().clone(),
        )));
        jolyne::valentine::ItemUseInventoryTransaction {
            position: BlockPos { x: 1, y: 64, z: 1 },
            face: 1,
            slot: 0,
            item: jolyne::valentine::CerealizerNetworkItemStackDescriptorSerializedData {
                id: i16::try_from(id).unwrap(),
                stacksize: 2,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// A small dripleaf goes with either of its halves, whatever broke that,
    /// and shears give one item. Block updates do not see to it: a lone half
    /// stays (BDS 1.26.51, `support.json`).
    #[test]
    fn breaking_half_a_small_dripleaf_breaks_all_of_it() {
        use super::super::types::ItemRegistryResource;
        use crate::entity::components::{DroppedItem, ItemEntityStack};
        use crate::registry::block::StateValue;
        type Break = fn(&mut World, Entity, IVec3, u32);
        let by_player: Break = |world, entity, pos, block_id| {
            let broken = ServerEvent::BlockBreak {
                entity,
                player_id: String::new(),
                position: (pos.x, pos.y, pos.z),
                block_id,
            };
            commit_block_event(world, &broken);
        };
        let by_command: Break = |world, _, pos, _| destroy_block(world, pos);
        let by_water: Break = |world, _, pos, state| pop_block(world, pos, state);
        let items = super::super::test_support::drops_world(1)
            .resource::<ItemRegistryResource>()
            .0
            .clone();
        let dripleaf = crate::registry::BlockRegistry::vanilla()
            .get_by_name("minecraft:small_dripleaf_block")
            .unwrap();
        let halves = [0, 1].map(|upper| {
            let bit = StateValue::Byte(upper);
            let state =
                dripleaf.with_state_value(dripleaf.default_state_id, "upper_block_bit", bit);
            (IVec3::new(1, 65 + i32::from(upper), 1), state.unwrap())
        });
        for (how, tool, break_half, dropped) in [
            ("by hand", None, by_player, 0),
            ("with shears", Some("minecraft:shears"), by_player, 1),
            ("by a command", None, by_command, 0),
            ("by water", None, by_water, 0),
        ] {
            for (pos, state) in halves {
                let (mut world, player, _) =
                    block_world(GameMode::Survival, DVec3::new(1.5, 65.62, 1.5));
                world.insert_resource(ItemRegistryResource(items.clone()));
                if let Some(tool) = tool {
                    let tool = crate::item::test_support::stack(tool, 1);
                    let mut inventory = world.get_mut::<MainInventory>(player).unwrap();
                    inventory.0.set_item(0, tool).unwrap();
                }
                for (pos, state) in halves {
                    set_block(&mut world, pos, state, false);
                }
                break_half(&mut world, player, pos, state);
                for (pos, _) in halves {
                    let left = block_at(&world, (pos.x, pos.y, pos.z));
                    assert_eq!(left, Some(*blocks::AIR), "{pos} after {state} {how}");
                }
                let stacks: Vec<(String, u8)> = world
                    .query_filtered::<&ItemEntityStack, With<DroppedItem>>()
                    .iter(&world)
                    .map(|stack| (stack.0.item_id().to_owned(), stack.0.count))
                    .collect();
                let one = ("minecraft:small_dripleaf_block".to_owned(), 1);
                assert_eq!(stacks, vec![one; dropped], "{state} {how}");
            }
        }
    }

    #[test]
    fn placement_without_owned_item_is_rejected() {
        let (mut world, player, chunk) =
            block_world(GameMode::Survival, DVec3::new(1.0, 64.0, 1.0));
        let data = placement(&mut world);
        handle_block_click(&mut world, player, &data);
        assert_eq!(
            world
                .get::<ChunkData>(chunk)
                .unwrap()
                .inner
                .get_block(1, 65, 1),
            *blocks::AIR
        );
        assert!(
            !world
                .resource_mut::<EventBuffer>()
                .drain()
                .iter()
                .any(|event| matches!(event, ServerEvent::BlockPlace { .. }))
        );
    }

    #[test]
    fn placement_waits_for_plugins_before_world_or_inventory_changes() {
        let (mut world, player, chunk) =
            block_world(GameMode::Survival, DVec3::new(1.0, 64.0, 1.0));
        let data = placement(&mut world);
        world
            .get_mut::<MainInventory>(player)
            .unwrap()
            .0
            .set_item(0, crate::item::test_support::stack("minecraft:stone", 2))
            .unwrap();
        handle_block_click(&mut world, player, &data);
        assert_eq!(
            world
                .get::<ChunkData>(chunk)
                .unwrap()
                .inner
                .get_block(1, 65, 1),
            *blocks::AIR
        );
        assert_eq!(
            world
                .get::<MainInventory>(player)
                .unwrap()
                .0
                .item(0)
                .unwrap()
                .count,
            2
        );
        assert!(
            world
                .resource_mut::<EventBuffer>()
                .drain()
                .iter()
                .any(|event| matches!(event, ServerEvent::BlockPlace { .. }))
        );
    }

    #[test]
    fn placing_inside_the_player_is_rejected() {
        let (mut world, player, chunk) = block_world(
            GameMode::Survival,
            DVec3::new(1.5, 65.0 + crate::entity::PLAYER_EYE_HEIGHT, 1.5),
        );
        world
            .entity_mut(player)
            .insert(crate::entity::components::Player);
        let data = placement(&mut world);
        world
            .get_mut::<MainInventory>(player)
            .unwrap()
            .0
            .set_item(0, crate::item::test_support::stack("minecraft:stone", 2))
            .unwrap();
        handle_block_click(&mut world, player, &data);
        assert!(
            !world
                .resource_mut::<EventBuffer>()
                .drain()
                .iter()
                .any(|event| matches!(event, ServerEvent::BlockPlace { .. }))
        );
        assert_eq!(
            world
                .get::<ChunkData>(chunk)
                .unwrap()
                .inner
                .get_block(1, 65, 1),
            *blocks::AIR
        );
    }

    #[test]
    fn doors_place_both_halves_facing_the_look_direction() {
        use crate::registry::block::StateValue;
        let (mut world, player, chunk) =
            block_world(GameMode::Survival, DVec3::new(3.5, 64.0, 1.5));
        let mut data = placement(&mut world);
        let door = crate::registry::BlockRegistry::vanilla()
            .get_by_name("minecraft:wooden_door")
            .unwrap();
        let items = world
            .resource::<super::super::types::ItemRegistryResource>()
            .0
            .clone();
        let door_item = items.get_by_name("minecraft:wooden_door").unwrap();
        // A door is not a block item: its stack describes no block.
        let stack = crate::item::test_support::stack("minecraft:wooden_door", 1);
        data.item.id = door_item.network_id() as i16;
        data.item.stacksize = 1;
        data.item.block_runtime_id = 0;
        world
            .get_mut::<MainInventory>(player)
            .unwrap()
            .0
            .set_item(0, stack)
            .unwrap();
        world
            .entity_mut(player)
            .insert(crate::entity::components::Rotation::new(270.0, 0.0));
        handle_block_click(&mut world, player, &data);
        let event = world.resource_mut::<EventBuffer>().drain().pop().unwrap();
        commit_block_event(&mut world, &event);
        let chunk = &world.get::<ChunkData>(chunk).unwrap().inner;
        let lower = chunk.get_block(1, 65, 1);
        let upper = chunk.get_block(1, 66, 1);
        assert_eq!(
            door.state_value(lower, "upper_block_bit"),
            Some(StateValue::Byte(0))
        );
        assert_eq!(
            door.state_value(upper, "upper_block_bit"),
            Some(StateValue::Byte(1))
        );
        // Looking east (yaw 270) gives a door facing south, as on BDS.
        assert_eq!(
            door.state_value(lower, "minecraft:cardinal_direction"),
            Some(StateValue::Str("south"))
        );
    }

    #[test]
    fn allowed_survival_place_consumes_exactly_one_and_cannot_replay_over_block() {
        let (mut world, player, chunk) =
            block_world(GameMode::Survival, DVec3::new(1.0, 64.0, 1.0));
        let data = placement(&mut world);
        world
            .get_mut::<MainInventory>(player)
            .unwrap()
            .0
            .set_item(0, crate::item::test_support::stack("minecraft:stone", 2))
            .unwrap();
        handle_block_click(&mut world, player, &data);
        let event = world.resource_mut::<EventBuffer>().drain().pop().unwrap();
        commit_block_event(&mut world, &event);
        assert_eq!(
            world
                .get::<ChunkData>(chunk)
                .unwrap()
                .inner
                .get_block(1, 65, 1),
            *blocks::STONE
        );
        assert_eq!(
            world
                .get::<MainInventory>(player)
                .unwrap()
                .0
                .item(0)
                .unwrap()
                .count,
            1
        );
        commit_block_event(&mut world, &event);
        assert_eq!(
            world
                .get::<MainInventory>(player)
                .unwrap()
                .0
                .item(0)
                .unwrap()
                .count,
            1
        );
    }

    #[test]
    fn deferred_place_revalidates_inventory_and_mode_before_commit() {
        for remove_item in [false, true] {
            let (mut world, player, chunk) =
                block_world(GameMode::Survival, DVec3::new(1.0, 64.0, 1.0));
            let data = placement(&mut world);
            world
                .get_mut::<MainInventory>(player)
                .unwrap()
                .0
                .set_item(0, crate::item::test_support::stack("minecraft:stone", 2))
                .unwrap();
            handle_block_click(&mut world, player, &data);
            let event = world.resource_mut::<EventBuffer>().drain().pop().unwrap();
            if remove_item {
                world
                    .get_mut::<MainInventory>(player)
                    .unwrap()
                    .0
                    .set_item(0, crate::item::ItemStack::empty())
                    .unwrap();
            } else {
                *world.get_mut::<GameMode>(player).unwrap() = GameMode::Spectator;
            }
            commit_block_event(&mut world, &event);
            assert_eq!(
                world
                    .get::<ChunkData>(chunk)
                    .unwrap()
                    .inner
                    .get_block(1, 65, 1),
                *blocks::AIR
            );
        }
    }

    fn give(world: &mut World, player: Entity, stack: crate::item::ItemStack) {
        world
            .get_mut::<MainInventory>(player)
            .unwrap()
            .0
            .set_item(0, stack)
            .unwrap();
    }

    fn floor_under(world: &mut World, chunk: Entity) {
        let mut data = world.get_mut::<ChunkData>(chunk).unwrap();
        for x in 0..16 {
            for z in 0..16 {
                data.inner.set_block(x, 62, z, *blocks::STONE);
            }
        }
    }

    /// StartBreak timing comes from the vanilla formula with the held tool
    /// and the server-measured ground state, not a flat `hardness * 100`.
    #[test]
    fn break_time_uses_tool_and_ground_state() {
        let eye = DVec3::new(1.5, 63.0 + crate::entity::PLAYER_EYE_HEIGHT, 1.5);
        let (mut world, player, chunk) = block_world(GameMode::Survival, eye);
        floor_under(&mut world, chunk);
        assert_eq!(player_break_ticks(&world, player, (1, 64, 1)), 150);
        give(
            &mut world,
            player,
            crate::item::test_support::stack("minecraft:iron_pickaxe", 1),
        );
        assert_eq!(player_break_ticks(&world, player, (1, 64, 1)), 8);
        world
            .get_mut::<crate::entity::components::Position>(player)
            .unwrap()
            .0
            .y += 1.0;
        assert_eq!(
            player_break_ticks(&world, player, (1, 64, 1)),
            38,
            "airborne mining is five times slower"
        );
    }

    #[test]
    fn breaking_wears_the_tool_and_a_spent_tool_breaks() {
        use crate::item::enchant::{durability_damage, with_durability_damage};
        let eye = DVec3::new(1.5, 63.0 + crate::entity::PLAYER_EYE_HEIGHT, 1.5);
        let (mut world, player, chunk) = block_world(GameMode::Survival, eye);
        floor_under(&mut world, chunk);
        let mut items = crate::registry::ItemRegistry::new();
        items.load_vanilla();
        world.insert_resource(super::super::types::ItemRegistryResource(
            std::sync::Arc::new(items),
        ));
        give(
            &mut world,
            player,
            crate::item::test_support::stack("minecraft:iron_pickaxe", 1),
        );
        wear_held_tool(&mut world, player, *blocks::STONE);
        let held = held_item(&world, player).unwrap();
        assert_eq!(durability_damage(&held), 1);

        // Damage 250 of 250 still works; the next block breaks it (BDS).
        give(&mut world, player, with_durability_damage(&held, 249));
        wear_held_tool(&mut world, player, *blocks::STONE);
        let held = held_item(&world, player).unwrap();
        assert_eq!(durability_damage(&held), 250);
        wear_held_tool(&mut world, player, *blocks::STONE);
        assert!(
            held_item(&world, player).is_none(),
            "iron pickaxe has 251 uses"
        );
    }

    /// A survival break advances once per input, idle inputs included
    /// (BDS): a prediction before the progress completes is refused and the
    /// block stays, and the server completes the break itself on the input
    /// that finishes it (dirt by hand: the 15th).
    #[test]
    fn survival_breaks_advance_per_input_and_refuse_early_predictions() {
        let eye = DVec3::new(1.5, 63.0 + crate::entity::PLAYER_EYE_HEIGHT, 1.5);
        let (mut world, player, chunk) = block_world(GameMode::Survival, eye);
        floor_under(&mut world, chunk);
        world
            .get_mut::<ChunkData>(chunk)
            .unwrap()
            .inner
            .set_block(1, 64, 1, *blocks::DIRT);
        world.entity_mut(player).insert(BreakingState::default());
        protect(&mut world, Protection::of_tier(Tier::Vanilla));
        let action = |kind| jolyne::valentine::PlayerBlockActionData {
            player_action_type: kind,
            position: BlockPos { x: 1, y: 64, z: 1 },
            facing: 1,
        };
        let breaks = |world: &mut World| {
            world
                .resource_mut::<EventBuffer>()
                .drain()
                .into_iter()
                .filter(|event| matches!(event, ServerEvent::BlockBreak { .. }))
                .collect::<Vec<_>>()
        };
        process_auth_input_block_actions(
            &mut world,
            player,
            &[action(EnumsPlayerActionType::StartDestroyBlock)],
        );
        for _ in 0..6 {
            process_auth_input_block_actions(
                &mut world,
                player,
                &[action(EnumsPlayerActionType::ContinueDestroyBlock)],
            );
        }
        process_auth_input_block_actions(
            &mut world,
            player,
            &[action(EnumsPlayerActionType::PredictDestroyBlock)],
        );
        assert!(breaks(&mut world).is_empty(), "the 8th input is early");
        let state = world.get::<BreakingState>(player).unwrap().clone();
        assert_eq!(state.position, Some((1, 64, 1)), "the break goes on");
        assert!((state.progress - 8.0 / 15.0).abs() < 1e-9);
        for _ in 0..6 {
            process_auth_input_block_actions(&mut world, player, &[]);
        }
        assert!(breaks(&mut world).is_empty(), "14 inputs are not enough");
        process_auth_input_block_actions(&mut world, player, &[]);
        let event = breaks(&mut world)
            .pop()
            .expect("the server completes the break");
        let state = world.get::<BreakingState>(player).unwrap();
        assert_eq!(
            (state.position, state.progress),
            (Some((1, 64, 1)), 0.0),
            "BDS goes on breaking that position from zero"
        );
        commit_block_event(&mut world, &event);
        assert_eq!(
            world
                .get::<ChunkData>(chunk)
                .unwrap()
                .inner
                .get_block(1, 64, 1),
            *blocks::AIR
        );
    }

    fn protect(world: &mut World, protection: Protection) {
        world
            .resource_mut::<super::super::types::ServerConfigResource>()
            .0
            .protection = protection;
    }

    fn obsidian() -> u32 {
        blocks::get_block_id("minecraft:obsidian")
    }

    /// A survival player at (1.5, 64, 1.5) over a floor with `block` at
    /// (1, 64, 1), protected as `tier`; the world, the player and the chunk.
    fn breaking_world(tier: Tier, block: u32) -> (World, Entity, Entity) {
        let eye = DVec3::new(1.5, 63.0 + crate::entity::PLAYER_EYE_HEIGHT, 1.5);
        let (mut world, player, chunk) = block_world(GameMode::Survival, eye);
        floor_under(&mut world, chunk);
        set_mined_block(&mut world, chunk, block);
        world.entity_mut(player).insert(BreakingState::default());
        protect(&mut world, Protection::of_tier(tier));
        (world, player, chunk)
    }

    fn set_mined_block(world: &mut World, chunk: Entity, block: u32) {
        world
            .get_mut::<ChunkData>(chunk)
            .unwrap()
            .inner
            .set_block(1, 64, 1, block);
    }

    /// `StartDestroyBlock` on the top of (1, 64, 1).
    fn start_mining(world: &mut World, player: Entity) {
        process_auth_input_block_actions(
            world,
            player,
            &[jolyne::valentine::PlayerBlockActionData {
                player_action_type: EnumsPlayerActionType::StartDestroyBlock,
                position: BlockPos { x: 1, y: 64, z: 1 },
                facing: 1,
            }],
        );
    }

    /// An input without block actions.
    fn idle_input(world: &mut World, player: Entity) {
        process_auth_input_block_actions(world, player, &[]);
    }

    /// The break events the inputs so far queued.
    fn queued_breaks(world: &mut World) -> Vec<ServerEvent> {
        world
            .resource_mut::<EventBuffer>()
            .drain()
            .into_iter()
            .filter(|event| matches!(event, ServerEvent::BlockBreak { .. }))
            .collect()
    }

    fn next_tick(world: &mut World) {
        world
            .resource_mut::<crate::ecs::resources::TickCounter>()
            .increment();
    }

    /// A client flooding inputs: BDS answers each (dirt by hand breaks on the
    /// 15th input of one tick); the guard counts one input per server tick,
    /// so the dirt breaks on the 15th tick however many inputs arrive.
    #[test]
    fn guarded_breaking_counts_one_input_per_tick() {
        for (tier, flood_breaks) in [(Tier::Vanilla, true), (Tier::Standard, false)] {
            let (mut world, player, _) = breaking_world(tier, *blocks::DIRT);
            start_mining(&mut world, player);
            for _ in 0..20 {
                idle_input(&mut world, player);
            }
            assert_eq!(
                !queued_breaks(&mut world).is_empty(),
                flood_breaks,
                "{tier}: 21 inputs in one tick"
            );
            if flood_breaks {
                continue;
            }
            let progress = world.get::<BreakingState>(player).unwrap().progress;
            assert!((progress - 1.0 / 15.0).abs() < 1e-9, "one input counted");
            for tick in 1..15 {
                next_tick(&mut world);
                for _ in 0..3 {
                    idle_input(&mut world, player);
                }
                assert_eq!(
                    queued_breaks(&mut world).len(),
                    usize::from(tick == 14),
                    "tick {tick}"
                );
            }
        }
    }

    /// A client that skipped ticks may catch up, never get ahead: inputs
    /// held back for 10 ticks count when they arrive together.
    #[test]
    fn guarded_breaking_lets_a_lagging_client_catch_up() {
        let (mut world, player, _) = breaking_world(Tier::Standard, *blocks::DIRT);
        start_mining(&mut world, player);
        for _ in 0..10 {
            next_tick(&mut world);
        }
        for _ in 0..15 {
            idle_input(&mut world, player);
        }
        let progress = world.get::<BreakingState>(player).unwrap().progress;
        assert!((progress - 11.0 / 15.0).abs() < 1e-9, "{progress}");
        assert!(queued_breaks(&mut world).is_empty());
    }

    /// Progress built over the air: BDS counts the inputs over the air at
    /// the speed of the block put there next, so dirt put where dirt was
    /// broken by hand 30 inputs before breaks on the next input while
    /// obsidian does not (measured, `docs/quirks/bds.md`). The guard begins
    /// again on any block put there.
    #[test]
    fn guarded_breaking_begins_again_on_a_block_placed_over_air() {
        let cases = [
            (Tier::Vanilla, *blocks::DIRT, true),
            (Tier::Vanilla, obsidian(), false),
            (Tier::Standard, *blocks::DIRT, false),
        ];
        for (tier, put_back, breaks_at_once) in cases {
            let (mut world, player, chunk) = breaking_world(tier, *blocks::DIRT);
            start_mining(&mut world, player);
            let mut broken = None;
            for _ in 0..14 {
                next_tick(&mut world);
                idle_input(&mut world, player);
                broken = broken.or_else(|| queued_breaks(&mut world).pop());
            }
            let broken = broken.expect("dirt breaks on the 15th input");
            commit_block_event(&mut world, &broken);
            for _ in 0..30 {
                next_tick(&mut world);
                idle_input(&mut world, player);
            }
            set_mined_block(&mut world, chunk, put_back);
            next_tick(&mut world);
            idle_input(&mut world, player);
            assert_eq!(
                !queued_breaks(&mut world).is_empty(),
                breaks_at_once,
                "{tier}: {put_back} put on the air"
            );
            if tier == Tier::Standard {
                let state = world.get::<BreakingState>(player).unwrap();
                assert_eq!(state.block, put_back);
                assert!(
                    (state.progress - 1.0 / 15.0).abs() < 1e-9,
                    "{}",
                    state.progress
                );
            }
        }
    }

    /// A block swapped under a break: the guard begins again on the new one.
    #[test]
    fn guarded_breaking_begins_again_on_another_block() {
        let (mut world, player, chunk) = breaking_world(Tier::Standard, *blocks::DIRT);
        start_mining(&mut world, player);
        for _ in 0..10 {
            next_tick(&mut world);
            idle_input(&mut world, player);
        }
        set_mined_block(&mut world, chunk, obsidian());
        for _ in 0..10 {
            next_tick(&mut world);
            idle_input(&mut world, player);
        }
        assert!(queued_breaks(&mut world).is_empty());
        let state = world.get::<BreakingState>(player).unwrap();
        assert_eq!(state.block, obsidian());
        assert!(state.progress < 0.01, "{}", state.progress);
    }

    /// The two halves of the guard are two entries: opening one leaves the
    /// other closed.
    #[test]
    fn each_half_of_guarded_breaking_has_its_own_exception() {
        for (open, flood_breaks, keeps_progress) in [
            (Exploit::FastBreaking, true, false),
            (Exploit::AirBreaking, false, true),
        ] {
            let protection = Protection::default().with([crate::protection::Exception {
                exploit: open,
                allowed: true,
            }]);
            let (mut world, player, _) = breaking_world(Tier::Standard, *blocks::DIRT);
            protect(&mut world, protection);
            start_mining(&mut world, player);
            for _ in 0..20 {
                idle_input(&mut world, player);
            }
            assert_eq!(
                !queued_breaks(&mut world).is_empty(),
                flood_breaks,
                "{open:?}: 21 inputs in one tick"
            );

            let (mut world, player, chunk) = breaking_world(Tier::Standard, *blocks::DIRT);
            protect(&mut world, protection);
            start_mining(&mut world, player);
            for _ in 0..10 {
                next_tick(&mut world);
                idle_input(&mut world, player);
            }
            set_mined_block(&mut world, chunk, obsidian());
            next_tick(&mut world);
            idle_input(&mut world, player);
            let progress = world.get::<BreakingState>(player).unwrap().progress;
            assert_eq!(progress > 0.5, keeps_progress, "{open:?}: {progress}");
        }
    }

    /// The face picks a LevelEvent (3603 + face), so a breaking action with
    /// a face outside 0..=5 is ignored rather than turned into another event
    /// (or an overflow).
    #[test]
    fn breaking_actions_without_a_valid_face_are_ignored() {
        let eye = DVec3::new(1.5, 63.0 + crate::entity::PLAYER_EYE_HEIGHT, 1.5);
        let (mut world, player, chunk) = block_world(GameMode::Survival, eye);
        floor_under(&mut world, chunk);
        world
            .get_mut::<ChunkData>(chunk)
            .unwrap()
            .inner
            .set_block(1, 64, 1, *blocks::DIRT);
        world.entity_mut(player).insert(BreakingState::default());
        for (kind, facing) in [
            (EnumsPlayerActionType::StartDestroyBlock, -602),
            (EnumsPlayerActionType::ContinueDestroyBlock, 6),
            (EnumsPlayerActionType::PredictDestroyBlock, i32::MAX),
        ] {
            process_auth_input_block_actions(
                &mut world,
                player,
                &[jolyne::valentine::PlayerBlockActionData {
                    player_action_type: kind,
                    position: BlockPos { x: 1, y: 64, z: 1 },
                    facing,
                }],
            );
        }
        assert!(!world.get::<BreakingState>(player).unwrap().is_breaking());
        assert!(
            world
                .resource_mut::<EventBuffer>()
                .drain()
                .iter()
                .all(|event| !matches!(event, ServerEvent::BlockBreak { .. }))
        );
    }

    /// A survival client cannot skip its break with a creative destroy.
    #[test]
    fn survival_creative_destroy_is_refused() {
        let eye = DVec3::new(1.5, 63.0 + crate::entity::PLAYER_EYE_HEIGHT, 1.5);
        let (mut world, player, chunk) = block_world(GameMode::Survival, eye);
        floor_under(&mut world, chunk);
        world
            .get_mut::<ChunkData>(chunk)
            .unwrap()
            .inner
            .set_block(1, 64, 1, *blocks::DIRT);
        world.entity_mut(player).insert(BreakingState::default());
        process_auth_input_block_actions(
            &mut world,
            player,
            &[jolyne::valentine::PlayerBlockActionData {
                player_action_type: EnumsPlayerActionType::CreativeDestroyBlock,
                position: BlockPos { x: 1, y: 64, z: 1 },
                facing: 1,
            }],
        );
        assert!(
            world
                .resource_mut::<EventBuffer>()
                .drain()
                .iter()
                .all(|event| !matches!(event, ServerEvent::BlockBreak { .. }))
        );
        assert_eq!(
            world
                .get::<ChunkData>(chunk)
                .unwrap()
                .inner
                .get_block(1, 64, 1),
            *blocks::DIRT
        );
    }

    #[test]
    fn forged_placement_sends_authoritative_block_and_inventory_corrections() {
        use jolyne::valentine::McpePacketData;
        let (mut world, player, _) = block_world(GameMode::Survival, DVec3::new(1.0, 64.0, 1.0));
        let data = placement(&mut world);
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        world
            .entity_mut(player)
            .insert(PlayerSession::new(1, "test".into(), None, None, tx));
        handle_block_click(&mut world, player, &data);
        // The clicked block and the target, each with the blocks above and
        // below it, as BDS corrects every click.
        let ids = crate::registry::block::BlockNetworkIds::Hashed;
        let mut corrections = Vec::new();
        for _ in 0..6 {
            let McpePacketData::UpdateBlockPacket(update) = rx.try_recv().unwrap().data else {
                panic!("block correction")
            };
            let at = update.block_position;
            corrections.push(((at.x, at.y, at.z), update.block_runtime_id));
        }
        let (stone, air) = (ids.to_wire(*blocks::STONE), ids.to_wire(*blocks::AIR));
        assert_eq!(corrections[0], ((1, 64, 1), stone));
        assert_eq!(corrections[3], ((1, 65, 1), air));
        // The click claimed a stack the player does not hold: the inventory
        // is sent back too.
        let McpePacketData::InventoryContentPacket(inventory) = rx.try_recv().unwrap().data else {
            panic!("inventory correction")
        };
        assert!(
            inventory
                .slots
                .iter()
                .all(|slot| slot.id == 0 && slot.stacksize == 0)
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn plugin_given_block_echo_can_be_placed_and_consumed() {
        use crate::ecs::events::{ActionQueue, PluginAction};
        use crate::entity::components::{Rotation, RuntimeEntityId};
        let (mut world, player, chunk) =
            block_world(GameMode::Survival, DVec3::new(1.0, 64.0, 1.0));
        let mut data = placement(&mut world);
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        world.entity_mut(player).insert((
            Rotation::default(),
            RuntimeEntityId(1),
            PlayerSession::new(1, "test".into(), None, None, tx),
        ));
        let mut actions = ActionQueue::default();
        actions.push(PluginAction::GiveItem {
            entity: player,
            item_id: "minecraft:stone".into(),
            count: 2,
        });
        world.insert_resource(actions);
        let mut schedule = Schedule::default();
        schedule.add_systems(super::super::plugins::process_plugin_actions);
        schedule.run(&mut world);
        let jolyne::valentine::McpePacketData::InventorySlotPacket(slot) =
            rx.try_recv().unwrap().data
        else {
            panic!("given slot")
        };
        data.item = slot.item;
        handle_block_click(&mut world, player, &data);
        let event = world.resource_mut::<EventBuffer>().drain().pop().unwrap();
        commit_block_event(&mut world, &event);
        assert_eq!(
            world
                .get::<ChunkData>(chunk)
                .unwrap()
                .inner
                .get_block(1, 65, 1),
            *blocks::STONE
        );
        assert_eq!(
            world
                .get::<MainInventory>(player)
                .unwrap()
                .0
                .item(0)
                .unwrap()
                .count,
            1
        );
    }

    /// A cow spawn egg used on the top face of grass spawns a cow standing on
    /// that block, and uses one egg in survival but none in creative.
    #[test]
    fn cow_spawn_egg_on_grass_spawns_a_cow_on_top() {
        use crate::entity::mob::MobKind;
        for (mode, eggs_left) in [(GameMode::Survival, 1), (GameMode::Creative, 2)] {
            let mut server = super::super::GameServer::with_config(super::super::ServerConfig {
                world: crate::world::WorldConfig::void_spawn_platform(1),
                ..Default::default()
            });
            let world = server.ecs.world_mut();
            world.insert_resource(crate::entity::EntityRandom::seeded(3));
            let mut column = crate::world::chunk::Chunk::new(0, 0);
            for x in 0..16 {
                for z in 0..16 {
                    column.set_block(x, 63, z, *blocks::GRASS_BLOCK);
                }
            }
            let chunk = world.spawn(ChunkData::new(column)).id();
            world
                .resource_mut::<ChunkManager>()
                .insert(ChunkPosition::new(0, 0), chunk);
            let egg = super::super::world_stack(world, "minecraft:cow_spawn_egg", 2).unwrap();
            let egg_id = world
                .resource::<super::super::types::ItemRegistryResource>()
                .0
                .get_by_name("minecraft:cow_spawn_egg")
                .unwrap()
                .network_id();
            let mut inventory = MainInventory::default();
            inventory.0.set_item(0, egg).unwrap();
            let player = world
                .spawn((
                    Position(DVec3::new(
                        5.5,
                        64.0 + crate::entity::PLAYER_EYE_HEIGHT,
                        5.5,
                    )),
                    mode,
                    inventory,
                    HeldSlot(0),
                ))
                .id();
            let click = jolyne::valentine::ItemUseInventoryTransaction {
                position: BlockPos { x: 7, y: 63, z: 8 },
                face: 1,
                slot: 0,
                item: jolyne::valentine::CerealizerNetworkItemStackDescriptorSerializedData {
                    id: i16::try_from(egg_id).unwrap(),
                    stacksize: 2,
                    ..Default::default()
                },
                ..Default::default()
            };
            world
                .resource_mut::<BlockPacketQueue>()
                .0
                .push((player, BlockAction::BlockClick(click)));
            server.tick();

            let world = server.ecs.world_mut();
            let cows: Vec<DVec3> = world
                .query_filtered::<&Position, With<MobKind>>()
                .iter(world)
                .map(|position| position.0)
                .collect();
            assert_eq!(cows.len(), 1, "{mode:?}: one cow spawned");
            assert_eq!(cows[0].x, 7.5);
            assert_eq!(cows[0].z, 8.5);
            assert!(
                (64.0..64.01).contains(&cows[0].y),
                "{mode:?}: standing on the grass, at {}",
                cows[0].y
            );
            assert_eq!(
                world
                    .get::<MainInventory>(player)
                    .unwrap()
                    .0
                    .item(0)
                    .unwrap()
                    .count,
                eggs_left,
                "{mode:?}"
            );
            assert_eq!(
                world
                    .get::<ChunkData>(chunk)
                    .unwrap()
                    .inner
                    .get_block(7, 64, 8),
                *blocks::AIR,
                "nothing placed"
            );
        }
    }
}
