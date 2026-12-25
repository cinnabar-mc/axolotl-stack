//! The window a player sees an actor's slots in: a mount's, or those of a
//! minecart or boat with a chest.
//!
//! The player that rides a tame mount opens it with the inventory key
//! (`Interact` open-inventory), one standing next to the mount by using it
//! while sneaking. `UpdateEquip` opens the screen, without a `ContainerOpen`,
//! and names what each equipment slot takes; `InventoryContent` follows with
//! every slot of the mount, of a llama only those its strength gives it
//! ([`shown_slots`]). That, the slot numbers below and the answer to a
//! misplaced item are those of a public capture of BDS 1.26.51
//! (JSPrismarine's `ride-horse` and `chest-donkey` exchanges).
//!
//! A plain container ([`InventoryScreen::is_plain`]) opens in the same ways
//! and by any use that does not get the player on, with a `ContainerOpen`
//! that names the actor. Provisional: BDS's packets for these are not
//! captured.
//!
//! Item stack requests work on a copy of the slots that is written back at
//! once ([`commit`]), one request after the other, so two players with the
//! same mount open cannot both take an item. The client names the slots
//! `HorseEquipContainer` or `LevelEntityContainer` and numbers them as the
//! mount does. Who may touch them is checked on every request ([`may_use`]),
//! and a player that lost the mount loses the window ([`close_lost`]).

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::actor_flags;
use jolyne::valentine::bedrock::codec::Nbt;
use jolyne::valentine::types::{ActorUniqueId, BlockPos};
use jolyne::valentine::{ContainerOpenPacket, McpePacket, UpdateEquipPacket};
use unastar_packs::nbt::{Tag, encode_network_fields};

use super::storage;
use crate::entity::components::{
    ContainerWindows, GameMode, Inventory, MountScreen, PlayerSession, PlayerState, Position,
    ScreenKind,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::ai::wire_actor_id;
use crate::entity::mob::components::caravan::strength_of;
use crate::entity::mob::components::storage::InventoryScreen;
use crate::entity::mob::components::{EquippableConfig, InventoryConfig};
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::interaction::interact::within_reach;
use crate::entity::mob::life::pets;
use crate::entity::mob::state::Dead;
use crate::entity::riding::mount_of;
use crate::item::ItemStack;
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::server::game::types::block_network_ids;
use crate::server::game::{close_block_window, send_window};

/// The `Aux` the equipment slots' items are named with: any data value.
const ANY_AUX: i16 = i16::MAX;

/// The screen `mount` opens as, if it has one.
fn screen_of(world: &World, mount: Entity) -> Option<InventoryScreen> {
    world
        .get::<InventoryConfig>(mount)
        .map(|config| config.screen)
        .filter(|screen| *screen != InventoryScreen::None)
}

/// Whether `player` may look into `mount` now: the mount has a screen, and
/// the player rides it or reaches it.
pub fn may_use(world: &World, player: Entity, mount: Entity) -> bool {
    let Some(config) = world
        .get::<InventoryConfig>(mount)
        .filter(|config| config.screen != InventoryScreen::None)
    else {
        return false;
    };
    world.get::<Dead>(mount).is_none()
        && world.get::<GameMode>(player) != Some(&GameMode::Spectator)
        && (!config.restrict_to_owner || pets::owns(world, player, mount))
        && may(world, player, Ability::OpenContainers)
        && (mount_of(world, player) == Some(mount) || within_reach(world, player, mount))
}

/// Open the screen of the mount `player` rides, if it has one.
pub fn open_ridden(world: &mut World, player: Entity) -> bool {
    mount_of(world, player).is_some_and(|mount| open(world, player, mount))
}

/// `player` uses `mount` while sneaking: its screen opens.
pub fn open_sneaking(world: &mut World, player: Entity, mount: Entity) -> bool {
    world
        .get::<PlayerState>(player)
        .is_some_and(|state| state.sneaking)
        && open(world, player, mount)
}

/// Whether a use of `mount` by `player` that does not get it on, because
/// there are no seats or no free one, opens a container: a plain one, not a
/// mount's screen.
pub fn opens_unridden(world: &World, player: Entity, mount: Entity) -> bool {
    screen_of(world, mount).is_some_and(InventoryScreen::is_plain) && may_use(world, player, mount)
}

/// `player` used `mount` and did not get on it: see [`opens_unridden`].
pub fn open_unridden(world: &mut World, player: Entity, mount: Entity) -> bool {
    opens_unridden(world, player, mount) && open(world, player, mount)
}

/// Open `mount`'s screen for `player`. A second window over an open one
/// crashes the client, so nothing happens then; the request still counts as
/// answered.
fn open(world: &mut World, player: Entity, mount: Entity) -> bool {
    if !may_use(world, player, mount) {
        return false;
    }
    let (Some(kind), Some(slots)) = (screen_of(world, mount), contents(world, mount)) else {
        return false;
    };
    let screen = MountScreen {
        mount,
        screen: kind,
        slots: slots.size() as u8,
    };
    let opening = opening(world, mount, kind);
    let Some(mut windows) = world.get_mut::<ContainerWindows>(player) else {
        return false;
    };
    if windows.open_id().is_some() {
        return true;
    }
    let window = windows.open(ScreenKind::Mount(screen));
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(opening(window));
        send_window(window, &slots, session, block_network_ids(world));
    }
    true
}

/// The packet that opens `mount`'s screen, by the window it opens as.
fn opening(
    world: &World,
    mount: Entity,
    screen: InventoryScreen,
) -> impl FnOnce(u8) -> McpePacket + use<> {
    let container_type = screen.wire_type() as u8;
    let mount_id = ActorUniqueId {
        actor_unique_id: wire_actor_id(world, mount),
    };
    let data = equip_data(world.get::<EquippableConfig>(mount));
    // Provisional: the block the actor is in.
    let at = world
        .get::<Position>(mount)
        .map_or(IVec3::ZERO, |position| position.0.floor().as_ivec3());
    move |container_id| {
        if screen.is_plain() {
            McpePacket::from(ContainerOpenPacket {
                container_id,
                container_type,
                position: BlockPos {
                    x: at.x,
                    y: at.y,
                    z: at.z,
                },
                target_actor_id: mount_id,
            })
        } else {
            McpePacket::from(UpdateEquipPacket {
                container_id,
                type_: container_type,
                size: 0,
                entity_unique_id: mount_id,
                data: Nbt(data),
            })
        }
    }
}

/// What the client is told about the equipment slots, as one network NBT
/// compound: a `slots` list with, for each, the items it takes, the one its
/// empty slot shows and its number.
fn equip_data(config: Option<&EquippableConfig>) -> bytes::Bytes {
    let item = |name: &str| {
        Tag::Compound(BTreeMap::from([
            ("Aux".to_owned(), Tag::Short(ANY_AUX)),
            ("Name".to_owned(), Tag::String(name.to_owned())),
        ]))
    };
    let slots = config
        .iter()
        .flat_map(|config| config.0.iter())
        .map(|equip| {
            let accepted = equip
                .accepted_names
                .iter()
                .map(|name| Tag::Compound(BTreeMap::from([("slotItem".to_owned(), item(name))])))
                .collect();
            let mut slot = BTreeMap::from([
                ("acceptedItems".to_owned(), Tag::List(accepted)),
                ("slotNumber".to_owned(), Tag::Int(equip.number)),
            ]);
            if let Some(shown) = &equip.shown_name {
                slot.insert("item".to_owned(), item(shown));
            }
            Tag::Compound(slot)
        })
        .collect();
    let mut data = vec![10, 0];
    data.extend(
        encode_network_fields(&BTreeMap::from([("slots".to_owned(), Tag::List(slots))]))
            .expect("item names and slot numbers encode"),
    );
    data.push(0);
    data.into()
}

/// The slots `mount`'s screen shows.
pub(crate) fn contents(world: &World, mount: Entity) -> Option<Inventory> {
    let mut slots = world.get::<MobInventory>(mount)?.slots().to_vec();
    if let Some(shown) = shown_slots(world, mount) {
        // The strongest llama's screen has a slot more than the llama itself.
        slots.resize(shown, ItemStack::empty());
    }
    Some(Inventory::from_slots(slots))
}

/// How many slots BDS 1.26.51 sends of `mount`: of a llama 2 without a chest
/// and 2 + 3 x strength with one, the last of which takes nothing
/// (`technical/llama_chest.json`). `None` for any other's: all.
fn shown_slots(world: &World, mount: Entity) -> Option<usize> {
    let config = world.get::<InventoryConfig>(mount)?;
    (config.per_strength > 0).then(|| 2 + chest_slots(world, mount, config))
}

/// The slots a chest gives `mount` by its strength, 0 without one.
fn chest_slots(world: &World, mount: Entity, config: &InventoryConfig) -> usize {
    let strength = usize::try_from(strength_of(world, mount)).unwrap_or(0);
    if is_chested(world, mount) {
        config.per_strength * strength
    } else {
        0
    }
}

fn is_chested(world: &World, mount: Entity) -> bool {
    world
        .get::<ActorFlags>(mount)
        .is_some_and(|flags| flags.get(actor_flags::CHESTED).unwrap_or(false))
}

/// The slots an open screen works on; `None` when the player may not use the
/// mount any more, or the mount's slots changed in number.
pub fn window_slots(world: &World, player: Entity, screen: MountScreen) -> Option<Inventory> {
    may_use(world, player, screen.mount)
        .then(|| contents(world, screen.mount))
        .flatten()
        .filter(|slots| slots.size() == usize::from(screen.slots))
}

/// What each slot of an open mount takes.
#[derive(Debug, Clone)]
pub struct MountSlots {
    equipment: Option<EquippableConfig>,
    /// The slots before this one that are no equipment are the mount's chest
    /// and take anything; 0 when it carries none, and no end for a plain
    /// container.
    chest_end: usize,
}

/// No mount is open.
pub static NO_MOUNT: MountSlots = MountSlots {
    equipment: None,
    chest_end: 0,
};

impl MountSlots {
    pub fn of(world: &World, mount: Entity) -> Self {
        let equipment = world.get::<EquippableConfig>(mount).cloned();
        let by_strength = world
            .get::<InventoryConfig>(mount)
            .filter(|config| config.per_strength > 0);
        let plain = screen_of(world, mount).is_some_and(InventoryScreen::is_plain);
        let chest_end = match by_strength {
            _ if plain => usize::MAX,
            _ if !is_chested(world, mount) => 0,
            None => usize::MAX,
            Some(config) => {
                equipment.as_ref().map_or(0, |config| config.0.len())
                    + chest_slots(world, mount, config)
            }
        };
        Self {
            equipment,
            chest_end,
        }
    }

    pub fn accepts(&self, slot: usize, stack: &ItemStack) -> bool {
        match self.equipment.as_ref().and_then(|config| config.slot(slot)) {
            Some(equip) => equip.takes(stack),
            None => slot < self.chest_end,
        }
    }

    /// The most of `stack` that fit in `slot`.
    pub fn set_count(&self, slot: usize, stack: &ItemStack) -> u8 {
        match self.equipment.as_ref().and_then(|config| config.slot(slot)) {
            Some(_) => 1,
            None => stack.max_stack_size(),
        }
    }
}

/// Write what a request of `player` did back into the mount.
pub fn commit(world: &mut World, player: Entity, screen: MountScreen, after: &Inventory) {
    store(world, screen.mount, Some(player), after);
}

/// The slots of `actor`, if it is a plain container.
pub fn container_slots(world: &World, actor: Entity) -> Option<Inventory> {
    let open = world.get::<Dead>(actor).is_none()
        && screen_of(world, actor).is_some_and(InventoryScreen::is_plain);
    open.then(|| contents(world, actor)).flatten()
}

/// Make `slots` what `actor` carries. `by` is a player whose own client
/// already shows it.
pub fn store(world: &mut World, actor: Entity, by: Option<Entity>, slots: &Inventory) {
    storage::change(world, actor, by, |inventory| {
        for (slot, stack) in slots.slots().iter().enumerate() {
            inventory.set(slot, stack.clone());
        }
    });
}

/// Send `mount`'s slots to every player that has them open, but `by`.
pub fn refresh(world: &mut World, mount: Entity, by: Option<Entity>) {
    let viewers: Vec<(Entity, u8)> = world
        .query::<(Entity, &ContainerWindows)>()
        .iter(world)
        .filter(|(player, _)| Some(*player) != by)
        .filter_map(|(player, windows)| match windows.screen() {
            ScreenKind::Mount(screen) if screen.mount == mount => {
                Some((player, windows.open_id()?))
            }
            _ => None,
        })
        .collect();
    if viewers.is_empty() {
        return;
    }
    let Some(slots) = contents(world, mount) else {
        return;
    };
    let block_ids = block_network_ids(world);
    for (player, window) in viewers {
        if let Some(session) = world.get::<PlayerSession>(player) {
            send_window(window, &slots, session, block_ids);
        }
    }
}

/// System (exclusive): close the screens of players whose mount died, is gone
/// or out of reach.
pub fn close_lost(
    world: &mut World,
    players: &mut QueryState<(Entity, &ContainerWindows)>,
    mut lost: Local<Vec<Entity>>,
) {
    lost.extend(
        players
            .iter(world)
            .filter(|(player, windows)| match windows.screen() {
                ScreenKind::Mount(screen) => window_slots(world, *player, screen).is_none(),
                _ => false,
            })
            .map(|(player, _)| player),
    );
    for player in lost.drain(..) {
        close_block_window(world, player);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unastar_data::actor_definitions;

    /// The `UpdateEquip` data BDS 1.26.51.1 sent for a tame horse, as
    /// JSPrismarine's `mountEquip` test publishes it.
    const BDS_HORSE: &str = "0a000905736c6f74730a04090d61636365707465644974656d730a020a08736c6f744974656d0203417578ff7f08044e616d65106d696e6563726166743a736164646c6500000a046974656d0203417578ff7f08044e616d65106d696e6563726166743a736164646c6500030a736c6f744e756d6265720000090d61636365707465644974656d730a0c0a08736c6f744974656d0203417578ff7f08044e616d651b6d696e6563726166743a686f72736561726d6f726c65617468657200000a08736c6f744974656d0203417578ff7f08044e616d65186d696e6563726166743a686f72736561726d6f7269726f6e00000a08736c6f744974656d0203417578ff7f08044e616d65186d696e6563726166743a686f72736561726d6f72676f6c6400000a08736c6f744974656d0203417578ff7f08044e616d651b6d696e6563726166743a686f72736561726d6f726469616d6f6e6400000a08736c6f744974656d0203417578ff7f08044e616d651c6d696e6563726166743a636f707065725f686f7273655f61726d6f7200000a08736c6f744974656d0203417578ff7f08044e616d651f6d696e6563726166743a6e65746865726974655f686f7273655f61726d6f7200000a046974656d0203417578ff7f08044e616d65186d696e6563726166743a686f72736561726d6f7269726f6e00030a736c6f744e756d626572020000";

    #[test]
    fn a_horses_slots_are_described_as_bds_does() {
        let horse = actor_definitions::get("minecraft:horse").unwrap();
        let body = horse.components["minecraft:equippable"].clone();
        let config = crate::entity::mob::components::storage::compile_equippable(
            serde_json::from_value(body).unwrap(),
        )
        .unwrap();
        let data = equip_data(Some(&config));
        let hex: String = data.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, BDS_HORSE);
    }
}
