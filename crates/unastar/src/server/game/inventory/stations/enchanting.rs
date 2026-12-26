//! The enchanting table's side of [`crate::item::enchanting`]: the
//! bookshelves around it, and the offers a player was shown.
//!
//! BDS 1.26.51 (`testdata/bds-enchanting.jsonl`, `bds-enchanting-seed2.jsonl`):
//! an item put into the table is answered with `PlayerEnchantOptions` before
//! the response of the request; taking it out, enchanting it or putting in one
//! the table does not enchant with empty options, and lapis with nothing. An
//! empty one also precedes the window. What was left in the table is offered anew once
//! the window shows it, which is ours: that BDS keeps the item is recorded, what it
//! sends then is not. The first offers of a session are
//! numbered from the network ID after the last recipe, the next ones on from
//! there, also when they are the same offers again.

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::bedrock::codec::BedrockCodec;
use jolyne::valentine::{
    EnchantmentInstance as WireEnchantment, EnumsEnchantmentType, ItemEnchantOption, ItemEnchants,
    McpePacket, PlayerEnchantOptionsPacket, TypedServerNetIdstructRecipeNetIdTag,
};
use unastar_data::stations;

use super::super::containers::ENCHANTING_INPUT_SLOT;
use crate::entity::components::{PlayerSession, PlayerUi, StationKind, StationScreen};
use crate::item::ItemStack;
use crate::item::enchanting::{Offer, offers, table_enchanting};
use crate::server::game::types::{BlockRegistryResource, CraftingExecutorResource};

/// A player's enchanting seed and the offers its client shows.
#[derive(Component, Debug, Clone, Default)]
pub struct PlayerEnchanting {
    /// Decides the offers together with the item and the bookshelves; the
    /// player keeps it until it enchants something.
    pub seed: u32,
    /// Network ID the next offers are numbered from; `None` before the first.
    next_id: Option<u32>,
    offered: Option<Offered>,
}

/// The offers last sent, for one stack in the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offered {
    /// Network ID of the first offer; the others follow it.
    pub first_id: u32,
    /// Stack network ID of the item they are for.
    pub item: i32,
    pub offers: [Offer; 3],
}

impl Offered {
    /// The offer named `net_id` for the stack `item`, and its position.
    pub fn find(&self, net_id: u32, item: i32) -> Option<(u8, &Offer)> {
        if item != self.item {
            return None;
        }
        (0u8..)
            .zip(&self.offers)
            .find(|(position, _)| self.first_id.checked_add(u32::from(*position)) == Some(net_id))
    }

    /// The packet that shows them, with the item's enchantment slots.
    pub fn packet(&self, slots: u32) -> PlayerEnchantOptionsPacket {
        let options = (0u32..)
            .zip(&self.offers)
            .map(|(position, offer)| {
                let mut lists: [Vec<WireEnchantment>; 3] = Default::default();
                for applied in &offer.enchantments {
                    lists[applied.enchantment.list()].push(WireEnchantment {
                        enchant_type: wire_type(applied.enchantment.id()),
                        enchant_level: applied.level,
                    });
                }
                ItemEnchantOption {
                    // At most twice the bookshelves that count.
                    cost: u8::try_from(offer.cost).unwrap_or(u8::MAX),
                    enchants: ItemEnchants {
                        slot: slots as i32,
                        item_enchants: lists,
                    },
                    enchant_name: offer.name.as_str().into(),
                    enchant_net_id: TypedServerNetIdstructRecipeNetIdTag {
                        raw_id: self.first_id.wrapping_add(position),
                    },
                }
            })
            .collect();
        PlayerEnchantOptionsPacket { options }
    }
}

/// The wire's enchantment type has the ids of item NBT.
fn wire_type(id: i16) -> EnumsEnchantmentType {
    let byte = u8::try_from(id).expect("enchantment ids fit a byte");
    EnumsEnchantmentType::decode(&mut &[byte][..], ()).expect("an enchantment type is one byte")
}

impl PlayerEnchanting {
    pub fn with_seed(seed: u32) -> Self {
        Self {
            seed,
            ..Self::default()
        }
    }

    pub fn offered(&self) -> Option<&Offered> {
        self.offered.as_ref()
    }

    /// Forget the offers shown.
    pub(super) fn withdraw(&mut self) {
        self.offered = None;
    }

    /// An enchant used up the seed.
    pub(super) fn reseed(&mut self, seed: u32) {
        self.seed = seed;
        self.withdraw();
    }

    /// Offer enchantments for `stack` with `bookshelves` around the table,
    /// numbered from `first_free` when they are the first.
    pub fn offer(
        &mut self,
        stack: &ItemStack,
        bookshelves: u8,
        first_free: u32,
    ) -> Option<&Offered> {
        self.withdraw();
        let offers = offers(stack, bookshelves, self.seed)?;
        let first_id = self.next_id.unwrap_or(first_free);
        // Past the last ID the numbering starts over.
        self.next_id = first_id.checked_add(3);
        self.offered = Some(Offered {
            first_id,
            item: stack.net_id,
            offers,
        });
        self.offered()
    }
}

/// Whether what a window request found in the table's item slot is still
/// there.
fn same_stack(before: &ItemStack, after: &ItemStack) -> bool {
    before == after && before.net_id == after.net_id
}

/// The table a player works at and the item in it before its request.
pub(in crate::server::game::inventory) struct TableBefore {
    at: IVec3,
    item: ItemStack,
}

fn input(world: &World, player: Entity) -> ItemStack {
    world
        .get::<PlayerUi>(player)
        .and_then(|ui| ui.0.item(usize::from(ENCHANTING_INPUT_SLOT)).cloned())
        .unwrap_or_default()
}

/// Look at the enchanting table `station` before a request of `player`.
pub(in crate::server::game::inventory) fn before_request(
    world: &World,
    player: Entity,
    station: Option<StationScreen>,
) -> Option<TableBefore> {
    let station = station.filter(|station| station.kind == StationKind::EnchantingTable)?;
    Some(TableBefore {
        at: station.at,
        item: input(world, player),
    })
}

/// After a request, show the offers for the item now in the table if it
/// changed: empty ones when there is none the table enchants.
pub(in crate::server::game::inventory) fn after_request(
    world: &mut World,
    player: Entity,
    before: &TableBefore,
) {
    if !same_stack(&before.item, &input(world, player)) {
        show_offers(world, player, before.at);
    }
}

/// The window of the table at `at` was opened and its content sent: what was left in
/// it is offered enchantments anew.
pub(super) fn after_opening(world: &mut World, player: Entity, at: IVec3) {
    if !input(world, player).is_empty() {
        show_offers(world, player, at);
    }
}

/// Send `player` the offers for the item in the table at `at`: empty ones when there is
/// none the table enchants.
fn show_offers(world: &mut World, player: Entity, at: IVec3) {
    let item = input(world, player);
    let shelves = bookshelves(world, at);
    let Some(first_free) = world
        .get_resource::<CraftingExecutorResource>()
        .map(|executor| executor.0.next_free_net_id())
    else {
        return;
    };
    let slots = item
        .item()
        .and_then(table_enchanting)
        .map_or(0, |facts| facts.slots);
    let packet = world
        .get_mut::<PlayerEnchanting>(player)
        .and_then(|mut enchanting| {
            enchanting
                .offer(&item, shelves, first_free)
                .map(|offered| offered.packet(slots))
        })
        .unwrap_or_default();
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(McpePacket::from(packet));
    }
}

/// Bookshelves that count for the table at `at`.
fn bookshelves(world: &World, at: IVec3) -> u8 {
    let Some(registry) = world.get_resource::<BlockRegistryResource>() else {
        return 0;
    };
    let block = |offset: IVec3| {
        let position = at + offset;
        crate::server::game::blocks::block_at(world, (position.x, position.y, position.z))
    };
    count_bookshelves(
        |offset| {
            block(offset)
                .and_then(|state| registry.0.get_by_runtime_id(state))
                .is_some_and(|entry| entry.string_id == stations::enchanting().bookshelf)
        },
        |offset| block(offset) == Some(*crate::world::chunk::blocks::AIR),
    )
}

/// Count the bookshelves around a table, given what is at an offset from it:
/// those two blocks out, on its level and the one above, unless one of the two
/// blocks between their column and the table is not air. The four captured
/// layouts (`testdata/bds-enchanting-bookshelves.json`) count that way; other
/// positions and blockers are not captured.
pub(super) fn count_bookshelves(
    is_bookshelf: impl Fn(IVec3) -> bool,
    is_air: impl Fn(IVec3) -> bool,
) -> u8 {
    let mut count = 0u8;
    for x in -2..=2i32 {
        for z in -2..=2i32 {
            let gap = IVec3::new(x.clamp(-1, 1), 0, z.clamp(-1, 1));
            if x.abs().max(z.abs()) != 2 || !is_air(gap) || !is_air(gap + IVec3::Y) {
                continue;
            }
            for y in 0..=1 {
                count += u8::from(is_bookshelf(IVec3::new(x, y, z)));
            }
        }
    }
    count.min(stations::enchanting().max_bookshelves)
}
