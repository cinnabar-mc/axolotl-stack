//! `/replaceitem entity <target> <slotType> <slotId> [destroy|keep] <item>
//! [amount] [data] [components]` and `/replaceitem block <position>
//! slot.container <slotId> [destroy|keep] <item> …`.
//!
//! Measured on BDS 1.26.51:
//! - an entity answers `commands.replaceitem.success.entity [slot, id, name,
//!   amount, item]` and a container `commands.replaceitem.success [slot.container,
//!   id, amount, item]`; `keep` over an occupied slot answers
//!   `commands.replaceitem.failed [slot, id, amount, item]` (`none` as the
//!   slot of a container);
//! - slot ids are bounded for the hotbar (0-8), the inventory (0-26) and a
//!   container (its size), else `commands.replaceitem.badSlotNumber [id, 0,
//!   max]`; armour and hand slots take any id; the amount is 1 to the item's
//!   stack size (`commands.generic.num.tooSmall|tooBig`);
//! - a player's head and offhand take any item, chest, legs and feet only
//!   matching armour, yet a refused item still answers success (logged in
//!   `docs/quirks/bds.md`); `slot.armor.body` and the ender chest answer
//!   success too;
//! - a block that holds no container answers
//!   `commands.replaceitem.noContainer ["Pos(x,y,z)"]`;
//! - a player gets its whole inventory after a hotbar, inventory or main hand
//!   slot, only the slot after an armour piece, only the offhand window after
//!   the offhand, and nothing after a refused item, the ender chest or
//!   `slot.armor.body`;
//! - an item put on makes its equip sound one tick later
//!   ([`play_equip_sound`]), but not when the slot held the same stack.
//!
//! [INFERENCE] Mobs take any item in their armour and hand slots and refuse
//! the player-only slots; the other player-only slots (`slot.saddle`,
//! `slot.armor`, `slot.chest`, `slot.equippable`) answer like `slot.armor.body`.

use super::give::{given_stack, start_map, with_components};
use crate::command::names;
use crate::command::prelude::*;
use crate::entity::components::{
    ArmourInventory, EnderChestInventory, HeldSlot, MainInventory, OffhandSlot, PhysicsBody,
    Player, Rotation,
};
use crate::entity::geometry::{eye_position, feet_position};
use crate::entity::mob::MobKind;
use crate::entity::mob::constants::MOB_EYE_HEIGHT_RATIO;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::life::anger::head;
use crate::entity::mob::native::SpawnClass;
use crate::entity::mob::net::sound::{body_centre, queue_synced_sound};
use crate::item::ItemStack;
use glam::DVec3;

arg_enum! {
    /// Captured `EntityEquipmentSlot`.
    pub enum EntitySlot in "EntityEquipmentSlot" {
        Mainhand = "slot.weapon.mainhand",
        Offhand = "slot.weapon.offhand",
        Head = "slot.armor.head",
        Chest = "slot.armor.chest",
        Legs = "slot.armor.legs",
        Feet = "slot.armor.feet",
        Body = "slot.armor.body",
        Hotbar = "slot.hotbar",
        Inventory = "slot.inventory",
        EnderChest = "slot.enderchest",
        Saddle = "slot.saddle",
        Armor = "slot.armor",
        Chest2 = "slot.chest",
        Equippable = "slot.equippable",
    }
}

arg_enum! {
    /// Captured `ReplaceMode`.
    pub enum ReplaceMode in "ReplaceMode" {
        Destroy = "destroy",
        Keep = "keep",
    }
}

overloads! {
    pub enum ReplaceItemArgs for "replaceitem" {
        0 => Block {
            block: EnumValue,
            position: BlockPosition,
            slot_type: EnumValue = "slotType",
            slot_id: i32 = "slotId",
            item: EnumValue = "itemName",
            amount: Option<i32>,
            data: Option<i32>,
            components: Option<serde_json::Value>,
        },
        1 => Entity {
            entity: EnumValue,
            target: Target,
            slot_type: EntitySlot = "slotType",
            slot_id: i32 = "slotId",
            item: EnumValue = "itemName",
            amount: Option<i32>,
            data: Option<i32>,
            components: Option<serde_json::Value>,
        },
        2 => BlockMode {
            block: EnumValue,
            position: BlockPosition,
            slot_type: EnumValue = "slotType",
            slot_id: i32 = "slotId",
            mode: ReplaceMode = "oldItemHandling",
            item: EnumValue = "itemName",
            amount: Option<i32>,
            data: Option<i32>,
            components: Option<serde_json::Value>,
        },
        3 => EntityMode {
            entity: EnumValue,
            target: Target,
            slot_type: EntitySlot = "slotType",
            slot_id: i32 = "slotId",
            mode: ReplaceMode = "oldItemHandling",
            item: EnumValue = "itemName",
            amount: Option<i32>,
            data: Option<i32>,
            components: Option<serde_json::Value>,
        },
    }
}

/// The item a command names, with its amount checked.
struct Item {
    stack: ItemStack,
    amount: i32,
    name: String,
}

fn item(
    ctx: &mut CommandContext<'_>,
    name: &str,
    amount: Option<i32>,
    data: Option<i32>,
    components: Option<&serde_json::Value>,
) -> Result<Item, CommandOutput> {
    let stack = given_stack(ctx.world, name, data.unwrap_or(0))?;
    let stack = match components {
        Some(components) => with_components(ctx.world, stack, components)?,
        None => stack,
    };
    let amount = amount.unwrap_or(1);
    let max = stack.max_stack_size() as i32;
    if amount < 1 {
        return failure!("commands.generic.num.tooSmall", amount, 1);
    }
    if amount > max {
        return failure!("commands.generic.num.tooBig", amount, max);
    }
    start_map(ctx, &stack)?;
    Ok(Item {
        name: names::item_name(&stack),
        stack: stack.with_count(amount as u8),
        amount,
    })
}

pub fn run(ctx: &mut CommandContext<'_>, args: ReplaceItemArgs) -> CommandResult {
    use ReplaceItemArgs as R;
    match args {
        R::Block {
            position,
            slot_id,
            item: name,
            amount,
            data,
            components,
            ..
        } => {
            let item = item(ctx, &name, amount, data, components.as_ref())?;
            replace_block(ctx, position, slot_id, ReplaceMode::Destroy, item)
        }
        R::BlockMode {
            position,
            slot_id,
            mode,
            item: name,
            amount,
            data,
            components,
            ..
        } => {
            let item = item(ctx, &name, amount, data, components.as_ref())?;
            replace_block(ctx, position, slot_id, mode, item)
        }
        R::Entity {
            target,
            slot_type,
            slot_id,
            item: name,
            amount,
            data,
            components,
            ..
        } => {
            let item = item(ctx, &name, amount, data, components.as_ref())?;
            replace_entity(ctx, &target, slot_type, slot_id, ReplaceMode::Destroy, item)
        }
        R::EntityMode {
            target,
            slot_type,
            slot_id,
            mode,
            item: name,
            amount,
            data,
            components,
            ..
        } => {
            let item = item(ctx, &name, amount, data, components.as_ref())?;
            replace_entity(ctx, &target, slot_type, slot_id, mode, item)
        }
    }
}

fn replace_block(
    ctx: &mut CommandContext<'_>,
    position: BlockPosition,
    slot: i32,
    mode: ReplaceMode,
    item: Item,
) -> CommandResult {
    let pos = ctx.block_position(Some(position));
    let Some(slots) = crate::server::game::command_container_slots(ctx.world, pos) else {
        return failure!(
            "commands.replaceitem.noContainer",
            format!("Pos({},{},{})", pos.x, pos.y, pos.z)
        );
    };
    let max = slots.len() as i32 - 1;
    let Some(index) = usize::try_from(slot).ok().filter(|&i| i < slots.len()) else {
        return failure!("commands.replaceitem.badSlotNumber", slot, 0, max);
    };
    if mode == ReplaceMode::Keep && !slots[index].is_empty() {
        return failure!(
            "commands.replaceitem.failed",
            "none",
            slot,
            item.amount,
            item.name
        );
    }
    crate::server::game::command_set_container_slot(ctx.world, pos, index, item.stack);
    success!(
        "commands.replaceitem.success",
        "slot.container",
        slot,
        item.amount,
        item.name
    )
}

/// Where a slot lives on a player.
pub(super) enum PlayerSlot {
    Main(usize),
    Armour(usize),
    Offhand,
    EnderChest(usize),
    /// A slot players do not have: nothing changes.
    None,
}

pub(super) fn player_slot(
    world: &World,
    player: Entity,
    slot: EntitySlot,
    id: i32,
) -> Result<PlayerSlot, CommandOutput> {
    let bounded = |max: i32| {
        if (0..=max).contains(&id) {
            Ok(id as usize)
        } else {
            failure!("commands.replaceitem.badSlotNumber", id, 0, max)
        }
    };
    Ok(match slot {
        EntitySlot::Hotbar => PlayerSlot::Main(bounded(8)?),
        EntitySlot::Inventory => PlayerSlot::Main(9 + bounded(26)?),
        EntitySlot::EnderChest => PlayerSlot::EnderChest(bounded(26)?),
        EntitySlot::Mainhand => {
            PlayerSlot::Main(world.get::<HeldSlot>(player).map_or(0, |h| h.0 as usize))
        }
        EntitySlot::Offhand => PlayerSlot::Offhand,
        EntitySlot::Head => PlayerSlot::Armour(0),
        EntitySlot::Chest => PlayerSlot::Armour(1),
        EntitySlot::Legs => PlayerSlot::Armour(2),
        EntitySlot::Feet => PlayerSlot::Armour(3),
        EntitySlot::Body
        | EntitySlot::Saddle
        | EntitySlot::Armor
        | EntitySlot::Chest2
        | EntitySlot::Equippable => PlayerSlot::None,
    })
}

pub(super) fn slot_name(slot: EntitySlot) -> &'static str {
    <EntitySlot as crate::command::ArgEnum>::SPELLINGS[slot as usize]
}

fn replace_entity(
    ctx: &mut CommandContext<'_>,
    target: &Target,
    slot: EntitySlot,
    id: i32,
    mode: ReplaceMode,
    item: Item,
) -> CommandResult {
    let targets = ctx.entities(Some(target))?;
    let slot_name = slot_name(slot);
    let mut output = CommandOutput::default();
    for target in targets {
        let name = ctx.name(target);
        let placed = ctx.at(target, |world, target| {
            if world.get::<Player>(target).is_some() {
                replace_player(world, target, slot, id, mode, &item).map(Some)
            } else if world.get::<MobKind>(target).is_some() {
                Ok(replace_mob(world, target, slot, id, mode, &item))
            } else {
                Ok(Some(false))
            }
        });
        let Some(placed) = placed.transpose()?.unwrap_or(Some(false)) else {
            output.add_failure("commands.generic.exception", vec![]);
            continue;
        };
        let params = vec![slot_name.to_owned(), id.to_string()];
        if placed {
            let mut params = params;
            params.extend([name, item.amount.to_string(), item.name.clone()]);
            output.add_success("commands.replaceitem.success.entity", params);
        } else {
            let mut params = params;
            params.extend([item.amount.to_string(), item.name.clone()]);
            output.add_failure("commands.replaceitem.failed", params);
        }
    }
    if output.success_count == 0 {
        return Err(output);
    }
    Ok(output)
}

/// Returns `false` when `keep` finds the slot occupied.
fn replace_player(
    world: &mut World,
    player: Entity,
    slot: EntitySlot,
    id: i32,
    mode: ReplaceMode,
    item: &Item,
) -> Result<bool, CommandOutput> {
    let slot = player_slot(world, player, slot, id)?;
    let current = match &slot {
        PlayerSlot::Main(i) => world
            .get::<MainInventory>(player)
            .and_then(|m| m.0.item(*i).cloned()),
        PlayerSlot::Armour(i) => world
            .get::<ArmourInventory>(player)
            .and_then(|a| a.slot(*i).cloned()),
        PlayerSlot::Offhand => world.get::<OffhandSlot>(player).map(|o| o.0.clone()),
        PlayerSlot::EnderChest(i) => world
            .get::<EnderChestInventory>(player)
            .and_then(|e| e.0.item(*i).cloned()),
        PlayerSlot::None => None,
    };
    if mode == ReplaceMode::Keep && current.as_ref().is_some_and(|c| !c.is_empty()) {
        return Ok(false);
    }
    let stack = item.stack.clone();
    // BDS keeps a stack that is replaced by its equal (its network ID stays).
    let changed = current.as_ref() != Some(&stack);
    match slot {
        PlayerSlot::Main(i) => {
            if let Some(mut main) = world.get_mut::<MainInventory>(player) {
                let _ = main.0.set_item(i, stack);
            }
            crate::server::game::resend_inventory_contents(world, player);
        }
        PlayerSlot::Armour(i) => {
            // Measured: head takes any item; chest, legs and feet refuse
            // anything but matching armour and still answer success.
            if i != 0 && !crate::item::equipment::accepts_armour(&stack, i) {
                return Ok(true);
            }
            if changed && let Some(mut armour) = world.get_mut::<ArmourInventory>(player) {
                let _ = armour.inventory_mut().set_item(i, stack);
            }
            crate::server::game::send_armour_slot(world, player, i);
            if changed {
                play_equip_sound(world, player, GearSlot::ARMOUR[i], &item.stack);
            }
        }
        PlayerSlot::Offhand => {
            if changed && let Some(mut offhand) = world.get_mut::<OffhandSlot>(player) {
                offhand.0 = stack;
            }
            crate::server::game::send_offhand(world, player);
            if changed {
                play_equip_sound(world, player, GearSlot::Offhand, &item.stack);
            }
        }
        PlayerSlot::EnderChest(i) => {
            if let Some(mut chest) = world.get_mut::<EnderChestInventory>(player) {
                let _ = chest.0.set_item(i, stack);
            }
        }
        PlayerSlot::None => {}
    }
    Ok(true)
}

/// Where BDS plays the sound of an item put on in `slot`
/// (`testdata/bds-equip-sounds.json`): for a player 0.1 below the eyes for the
/// head, the feet for the feet and 0.9 above the feet for the others; for a mob
/// its head ([`mob_head`]), its feet and the middle of its body.
fn equip_sound_at(world: &World, actor: Entity, slot: GearSlot) -> Option<DVec3> {
    let player = world.get::<Player>(actor).is_some();
    match slot {
        GearSlot::Head if player => eye_position(world, actor).map(|eye| eye - DVec3::Y * 0.1),
        GearSlot::Head => mob_head(world, actor),
        GearSlot::Feet => feet_position(world, actor),
        _ if player => feet_position(world, actor).map(|feet| feet + DVec3::Y * 0.9),
        _ => body_centre(world, actor),
    }
}

/// Where a mob's helmet sounds: at its eye height, a zombie's above its feet, a
/// cow's as far ahead of them as 0.85 of its width (BDS 1.26.51: 0.765). That
/// the other animals' heads are ahead as the cow's is ours.
fn mob_head(world: &World, mob: Entity) -> Option<DVec3> {
    let above = head(world, mob)?;
    let animal = world.get::<MobKind>(mob)?.0.native.spawn_class == Some(SpawnClass::Animal);
    let (Some(body), Some(rotation), true) = (
        world.get::<PhysicsBody>(mob),
        world.get::<Rotation>(mob),
        animal,
    ) else {
        return Some(above);
    };
    let yaw = f64::from(rotation.yaw).to_radians();
    let ahead = DVec3::new(-yaw.sin(), 0.0, yaw.cos());
    Some(above + ahead * body.width * MOB_EYE_HEIGHT_RATIO)
}

/// The equip sound of `stack` put on in `slot` of `actor`, on the next tick
/// as BDS sends it; an item without one is silent.
pub(crate) fn play_equip_sound(
    world: &mut World,
    actor: Entity,
    slot: GearSlot,
    stack: &ItemStack,
) {
    let Some(sound) = stack.item().and_then(|item| item.equipment.equip_sound) else {
        return;
    };
    if let Some(at) = equip_sound_at(world, actor, slot) {
        queue_synced_sound(world, Some(actor), at, sound, -1);
    }
}

/// Returns `false` for a slot mobs do not have or `keep` over an item.
fn replace_mob(
    world: &mut World,
    mob: Entity,
    slot: EntitySlot,
    id: i32,
    mode: ReplaceMode,
    item: &Item,
) -> Option<bool> {
    let gear = match slot {
        EntitySlot::Mainhand => GearSlot::Mainhand,
        EntitySlot::Offhand => GearSlot::Offhand,
        EntitySlot::Head => GearSlot::Head,
        EntitySlot::Chest => GearSlot::Chest,
        EntitySlot::Legs => GearSlot::Legs,
        EntitySlot::Feet => GearSlot::Feet,
        _ => return replace_carried(world, mob, slot, id, mode, item),
    };
    if world.get::<MobEquipment>(mob).is_none() {
        world.entity_mut(mob).insert(MobEquipment::default());
    }
    let mut equipment = world.get_mut::<MobEquipment>(mob).expect("inserted above");
    if mode == ReplaceMode::Keep && !equipment.get(gear).is_empty() {
        return Some(false);
    }
    let changed = equipment.get(gear) != &item.stack;
    equipment.set(gear, item.stack.clone(), false);
    if changed && gear != GearSlot::Mainhand {
        play_equip_sound(world, mob, gear, &item.stack);
    }
    Some(true)
}

/// Put a chest on `mob`, as a player does by hand: what its definition can take one on
/// has the event for it. The chest it has stays, with what is in it. A wild one takes none
/// (BDS 1.26.51, `open-rows`, `open-rows-last`); the rest is provisional.
fn put_chest_on(world: &mut World, mob: Entity, id: i32, item: &Item) -> Option<bool> {
    use crate::entity::definition::flags::ActorFlags;
    use crate::entity::mob::components::SelfEvent;
    const TAKES_CHEST: &str = "minecraft:on_chest";
    let takes = world
        .get::<MobKind>(mob)
        .is_some_and(|kind| kind.0.events.event(TAKES_CHEST).is_some());
    let chested = world.get::<ActorFlags>(mob).is_some_and(|flags| {
        flags
            .get(jolyne::valentine::actor_flags::CHESTED)
            .unwrap_or(false)
    });
    let chest = item.stack.item_id() == "minecraft:chest";
    let tamed = crate::entity::mob::life::pets::is_tamed(world, mob);
    if id != 0 || !takes || !tamed || chested || !chest {
        return None;
    }
    let event = SelfEvent(TAKES_CHEST.into());
    crate::entity::mob::interaction::fire_self_event(world, mob, &event, None);
    // Now, not at the end of the tick: the next command of this tick finds the chest.
    crate::entity::definition::apply_pending_definitions(world);
    Some(true)
}

/// A slot of what `mob` carries (`minecraft:inventory`): its saddle, its armour,
/// one of its equipment slots by number, or a slot of its chest. Provisional, by
/// the slots' published names: an equipment slot takes one of what it accepts,
/// a chest slot anything. `None` for the rest and for a slot `mob` has not, which BDS
/// 1.26.51 answers with an exception: a wild horse or donkey has none (`open-rows-last`).
fn replace_carried(
    world: &mut World,
    mob: Entity,
    slot: EntitySlot,
    id: i32,
    mode: ReplaceMode,
    item: &Item,
) -> Option<bool> {
    use crate::entity::mob::components::EquippableConfig;
    use crate::entity::mob::gear::inventory::MobInventory;
    use crate::entity::mob::mounts::{screen::MountSlots, storage};
    if slot == EntitySlot::Chest2 {
        return put_chest_on(world, mob, id, item);
    }
    let equipment = world.get::<EquippableConfig>(mob);
    let numbered = |number: i32| Some(equipment?.numbered(number)?.slot);
    let place = match slot {
        EntitySlot::Saddle => numbered(0),
        EntitySlot::Armor | EntitySlot::Body => numbered(storage::BODY_SLOT as i32),
        EntitySlot::Equippable => numbered(id),
        // The chest comes after the equipment.
        EntitySlot::Inventory => usize::try_from(id)
            .ok()
            .and_then(|id| id.checked_add(equipment.map_or(0, |config| config.0.len()))),
        _ => None,
    };
    let place = place?;
    let current = world.get::<MobInventory>(mob)?.slots().get(place)?;
    if mode == ReplaceMode::Keep && !current.is_empty() {
        return Some(false);
    }
    let slots = MountSlots::of(world, mob);
    let mut stack = item.stack.clone();
    if !stack.is_empty() {
        if !slots.accepts(place, &stack) {
            return None;
        }
        stack.count = stack.count.min(slots.set_count(place, &stack));
    }
    storage::change(world, mob, None, |inventory| {
        inventory.set(place, stack);
    });
    Some(true)
}

#[cfg(test)]
mod carried_tests;
#[cfg(test)]
mod equip_tests;

/// Replays of the committed BDS 1.26.51 command capture
/// (`crates/bds-extractor/captures/1.26.51/operator-commands`).
#[cfg(test)]
mod bds_capture {
    use crate::command::exec::evidence::{Replay, segment};
    use crate::entity::mob::net::sound::flush_synced_sounds;
    use jolyne::valentine::{
        CerealizerNetworkItemStackDescriptorSerializedData as WireItem, McpePacketData,
    };

    #[test]
    fn replaceitem_matches_the_bds_capture() {
        Replay::new().assert_segment("replaceitem", &[]);
    }

    /// The inventory and sound packets among `packets`, in order, without
    /// what each server numbers itself: stack network IDs and actor IDs.
    fn comparable(packets: &[McpePacketData]) -> Vec<McpePacketData> {
        let unnumbered = |item: &mut WireItem| {
            item.net_id_variant = item.net_id_variant.map(|_| 0);
        };
        packets
            .iter()
            .cloned()
            .filter_map(|mut packet| {
                match &mut packet {
                    McpePacketData::InventoryContentPacket(content) => {
                        content.slots.iter_mut().for_each(unnumbered);
                    }
                    McpePacketData::InventorySlotPacket(slot) => unnumbered(&mut slot.item),
                    McpePacketData::LevelSoundEventPacket(sound) => sound.actor_unique_id = 0,
                    McpePacketData::PlayerHotbarPacket(_) => {}
                    _ => return None,
                }
                Some(packet)
            })
            .collect()
    }

    /// Every `/replaceitem` line sends the player BDS's inventory packets and
    /// equip sounds, and nothing where BDS sent nothing.
    #[test]
    fn replaceitem_sends_the_slots_and_sounds_bds_sends() {
        let mut replay = Replay::new();
        let player = replay.player;
        replay.h.view_chunk(player);
        let (mut inventories, mut sounds) = (0, 0);
        for captured in segment("replaceitem") {
            let line = match captured.command.as_str() {
                // BDS's cow was an adult; one in twenty of ours is a calf.
                "/summon cow 4 200 4" => "/summon cow 4 200 4 0 0 minecraft:spawn_adult",
                line => line,
            };
            let (output, _) = replay.step(line);
            assert_eq!(
                output.is_success(),
                captured.output().is_some_and(|output| output.is_success()),
                "{line}"
            );
            // The step moved the clock on: a sound due next tick is sent.
            flush_synced_sounds(replay.h.world());
            let ours = comparable(&replay.h.sent(player));
            if !captured.command.starts_with("/replaceitem") {
                continue;
            }
            let theirs = comparable(&captured.packets);
            for packet in &theirs {
                match packet {
                    McpePacketData::LevelSoundEventPacket(_) => sounds += 1,
                    _ => inventories += 1,
                }
            }
            assert_eq!(ours, theirs, "{}", captured.command);
        }
        // Five whole inventories of five packets, five armour slots and the
        // offhand; four pieces of armour, the shield and the cow's helmet.
        assert_eq!((inventories, sounds), (31, 6));
    }
}
