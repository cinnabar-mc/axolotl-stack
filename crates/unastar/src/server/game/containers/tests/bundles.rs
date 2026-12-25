//! Bundles through the server's packets: what a player is shown of them, items
//! in and out by `ItemStackRequest`, and what a client must not get away with.
//! No capture shows BDS with a filled bundle; the rules are the packs'.

use super::*;
use crate::entity::components::{HeldSlot, Position};
use crate::item::bundle::{contents, with_contents};
use crate::server::game::RequestIdAssignments;
use crate::server::game::inventory::bundles::show_bundles;
use crate::server::game::item_use::{ItemUseQueue, UseRequest, apply_item_use};
use crate::server::game::maps::items::{shown as shown_map, with_map};
use jolyne::valentine::{
    ItemStackRequestCerealDropActionData, ItemStackRequestCerealSwapActionData,
    ItemStackResponseInfo,
};
use rand::SeedableRng;
use rand::rngs::StdRng;

const MAIN: Name = Name::Combinedhotbarandinventorycontainer;
const CHEST: IVec3 = IVec3::new(2, 64, 2);

/// A slot as a client names it: its container, the bundle it is in, its number
/// and the stack ID there.
#[derive(Debug, Clone, Copy)]
struct At(Name, Option<i32>, u8, i32);

const fn main(slot: u8, id: i32) -> At {
    At(MAIN, None, slot, id)
}

const fn inside(bundle: i32, slot: u8, id: i32) -> At {
    At(Name::Dynamiccontainer, Some(bundle), slot, id)
}

fn info(At(container_name, bundle, slot, id): At) -> ItemStackRequestCerealSlotInfoData {
    ItemStackRequestCerealSlotInfoData {
        fullcontainername: FullContainerName {
            container_name,
            dynamic_id: bundle.map(|id| id as u32),
        },
        slot,
        net_id_variant: id,
    }
}

fn take(amount: u8, from: At, to: At) -> Action {
    Action::TakeActionData(ItemStackRequestCerealTakeActionData {
        amount,
        source: info(from),
        destination: info(to),
        ..Default::default()
    })
}

fn swap(from: At, to: At) -> Action {
    Action::SwapActionData(ItemStackRequestCerealSwapActionData {
        source: info(from),
        destination: info(to),
        ..Default::default()
    })
}

fn throw(amount: u8, from: At) -> Action {
    Action::DropActionData(ItemStackRequestCerealDropActionData {
        amount,
        source: info(from),
        ..Default::default()
    })
}

impl Harness {
    fn open_inventory(&mut self) {
        let player = self.player;
        let mut windows = self.world().get_mut::<ContainerWindows>(player).unwrap();
        windows.open(ScreenKind::Inventory);
    }

    fn show(&mut self) -> Vec<McpePacketData> {
        let mut schedule = Schedule::default();
        schedule.add_systems(show_bundles);
        schedule.run(self.world());
        self.packets()
    }

    fn request(&mut self, actions: Vec<Action>) -> ItemStackResponseInfo {
        let id = self.next_request;
        self.next_request -= 2;
        self.packets();
        self.run_inventory(InventoryAction::ItemStackRequest(ItemStackRequestPacket {
            requests: vec![ItemStackRequestPacketDataRequestData {
                client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id },
                actions,
                ..Default::default()
            }],
        }));
        self.packets()
            .into_iter()
            .find_map(|packet| match packet {
                McpePacketData::ItemStackResponsePacket(answer) => {
                    answer.responses.into_iter().next()
                }
                _ => None,
            })
            .expect("one response")
    }

    fn does(&mut self, actions: Vec<Action>) -> ItemStackResponseInfo {
        let answer = self.request(actions);
        assert_eq!(answer.result, Status::Success);
        answer
    }

    fn put(&mut self, slot: usize, stack: ItemStack) -> i32 {
        let player = self.player;
        let mut main = self.world().get_mut::<MainInventory>(player).unwrap();
        main.0.set_item(slot, stack.with_net_id(0)).unwrap();
        main.0.item(slot).unwrap().net_id
    }
}

/// The filled slots of a bundle: slot, item, count.
fn held(bundle: &ItemStack) -> Vec<(usize, String, u8)> {
    contents(
        bundle,
        &crate::item::test_support::VANILLA,
        BlockRegistry::vanilla(),
    )
    .expect("readable")
    .iter()
    .enumerate()
    .filter(|(_, stack)| !stack.is_empty())
    .map(|(slot, stack)| (slot, stack.item_id().to_owned(), stack.count))
    .collect()
}

fn stone(slot: usize, count: u8) -> (usize, String, u8) {
    (slot, "minecraft:stone".to_owned(), count)
}

/// The insides `packets` show: the bundle, and the filled slots with their IDs.
fn shown(packets: &[McpePacketData]) -> Vec<(u32, Vec<(usize, i32)>)> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::InventoryContentPacket(content) if content.container_id == 125 => {
                let name = &content.full_container_name;
                assert_eq!(name.container_name, Name::Dynamiccontainer);
                assert_eq!(content.slots.len(), 64);
                assert_eq!(
                    content.storage_item.net_id_variant.map(|id| id as u32),
                    name.dynamic_id
                );
                let filled = content.slots.iter().enumerate();
                let filled = filled.filter(|(_, item)| item.id != 0);
                let filled = filled.map(|(slot, item)| (slot, item.net_id_variant.unwrap()));
                Some((name.dynamic_id.unwrap(), filled.collect()))
            }
            _ => None,
        })
        .collect()
}

fn cleaned_up(packets: &[McpePacketData]) -> Vec<u32> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::ContainerRegistryCleanupPacket(cleanup) => Some(cleanup),
            _ => None,
        })
        .flat_map(|cleanup| &cleanup.removed_containers)
        .map(|name| name.dynamic_id.unwrap())
        .collect()
}

#[test]
fn a_stack_goes_into_a_bundle_and_comes_out_again() {
    with_world(GameMode::Survival, |h| {
        let bundle = h.give(0, "minecraft:bundle", 1);
        let stones = h.give(1, "minecraft:stone", 20);
        h.open_inventory();
        assert_eq!(shown(&h.show()), [(bundle as u32, vec![])]);

        let answer = h.does(vec![take(20, main(1, stones), inside(bundle, 0, 0))]);
        let containers = answer.containers.unwrap();
        let name = &containers[1].full_container_name;
        assert_eq!(name.dynamic_id, Some(bundle as u32));
        assert_eq!(containers[1].slots[0].amount, 20);
        assert!(h.main_slot(1).is_empty());
        assert_eq!(h.main_slot(0).net_id, bundle);
        assert_eq!(held(&h.main_slot(0)), [stone(0, 20)]);
        assert!(shown(&h.show()).is_empty(), "the client knows what it did");

        h.does(vec![take(5, inside(bundle, 0, stones), main(2, 0))]);
        assert_eq!(held(&h.main_slot(0)), [stone(0, 15)]);
        assert_eq!(h.main_slot(2).count, 5);

        // Out of the hand and gone: the client may forget it, and what is in it
        // lies on the ground with it.
        h.does(vec![throw(1, main(0, bundle))]);
        assert_eq!(cleaned_up(&h.show()), [bundle as u32]);
        let mut lying = h.world().query::<&ItemEntityStack>();
        let lying: Vec<ItemStack> = lying.iter(h.world()).map(|item| item.0.clone()).collect();
        assert_eq!(lying.len(), 1);
        assert_eq!(held(&lying[0]), [stone(0, 15)]);
    });
}

/// A map in a bundle is the same map when it comes out, however far its holder
/// went meanwhile.
#[test]
fn a_map_comes_out_of_a_bundle_far_away_as_it_went_in() {
    with_world(GameMode::Survival, |h| {
        let bundle = h.give(0, "minecraft:bundle", 1);
        let map = with_map(&stack("minecraft:filled_map", 1), 77);
        let map = h.put(1, map);
        h.open_inventory();
        h.show();
        h.does(vec![take(1, main(1, map), inside(bundle, 0, 0))]);
        assert!(h.main_slot(1).is_empty());

        let player = h.player;
        *h.world().get_mut::<Position>(player).unwrap() = Position::new(-3000.5, 64.0, -3000.5);
        h.show();
        h.does(vec![take(1, inside(bundle, 0, map), main(2, 0))]);
        assert_eq!(held(&h.main_slot(0)), []);
        let out = h.main_slot(2);
        assert_eq!((out.item_id(), out.count), ("minecraft:filled_map", 1));
        assert_eq!(shown_map(&out).map(|map| map.id), Some(77));
    });
}

#[test]
fn a_bundle_takes_what_it_can_carry_and_nothing_banned() {
    with_world(GameMode::Survival, |h| {
        let bundle = h.give(0, "minecraft:bundle", 1);
        let one = h.give(1, "minecraft:stone", 1);
        let pearls = h.give(2, "minecraft:ender_pearl", 16);
        let sword = h.give(3, "minecraft:diamond_sword", 1);
        let dyed = h.give(4, "minecraft:red_shulker_box", 1);
        h.open_inventory();
        h.show();
        h.does(vec![take(1, main(1, one), inside(bundle, 0, 0))]);
        // 63 are left, and a pearl weighs 4.
        h.does(vec![take(16, main(2, pearls), inside(bundle, 1, 0))]);
        assert_eq!(h.main_slot(2).count, 1);
        for (slot, id) in [(2, pearls), (3, sword), (4, dyed)] {
            let refused = h.request(vec![take(1, main(slot, id), inside(bundle, 2, 0))]);
            assert_eq!(refused.result, Status::Cannotplaceitem, "slot {slot}");
        }
        // Not by a swap either.
        let refused = h.request(vec![swap(main(3, sword), inside(bundle, 0, one))]);
        assert_eq!(refused.result, Status::Cannotswapitem);
        assert_eq!(held(&h.main_slot(0)).len(), 2);
    });
}

/// A bundle in a bundle is full of what it holds; one can never be in itself,
/// and nobody works in one that lies in another.
#[test]
fn bundles_nest_with_what_they_hold_but_never_in_themselves() {
    with_world(GameMode::Survival, |h| {
        let outer = h.give(0, "minecraft:bundle", 1);
        let inner = h.give(1, "minecraft:red_bundle", 1);
        let stones = h.give(2, "minecraft:stone", 40);
        h.open_inventory();
        h.show();
        let own = h.request(vec![take(1, main(0, outer), inside(outer, 0, 0))]);
        assert_eq!(own.result, Status::Cannotplaceitem);
        // Filled and put away in one request.
        h.does(vec![
            take(40, main(2, stones), inside(inner, 0, 0)),
            take(1, main(1, inner), inside(outer, 0, 0)),
        ]);
        assert!(h.main_slot(1).is_empty() && h.main_slot(2).is_empty());
        let full = h.main_slot(0);
        assert_eq!(held(&full), [(0, "minecraft:red_bundle".to_owned(), 1)]);
        // 4 for the red one and its 40 leave 20.
        let more = h.give(3, "minecraft:stone", 64);
        h.does(vec![take(64, main(3, more), inside(outer, 1, 0))]);
        assert_eq!(h.main_slot(3).count, 44);
        let nested = h.request(vec![take(1, inside(inner, 0, stones), main(4, 0))]);
        assert_eq!(nested.result, Status::Failedtovalidatesrcslot);

        h.does(vec![take(1, inside(outer, 0, inner), main(1, 0))]);
        assert_eq!(held(&h.main_slot(1)), [stone(0, 40)]);
        assert_eq!(held(&h.main_slot(0)), [stone(1, 20)]);
    });
}

#[test]
fn a_bundle_in_a_chest_is_worked_in_there_and_others_see_it() {
    with_world(GameMode::Survival, |h| {
        h.place(CHEST, "minecraft:chest", &[north()]);
        let bundle = h.give(0, "minecraft:bundle", 1);
        let stones = h.give(1, "minecraft:stone", 9);
        h.open(CHEST);
        h.show();
        let chest = At(Name::Levelentitycontainer, None, 5, 0);
        h.does(vec![take(1, main(0, bundle), chest)]);
        h.show();
        h.does(vec![take(9, main(1, stones), inside(bundle, 0, 0))]);
        let saved = h.saved(CHEST);
        assert_eq!(held(saved.items.item(5).unwrap()), [stone(0, 9)]);

        // Somebody else takes some of it out: the inside is sent again.
        let live = container(h.world(), CHEST)
            .unwrap()
            .items
            .item(5)
            .unwrap()
            .clone();
        let left = with_contents(&live, &[stack("minecraft:stone", 2)]).unwrap();
        container_mut(h.world(), CHEST)
            .unwrap()
            .items
            .set_item(5, left)
            .unwrap();
        // What the client believes is in it no longer counts.
        let stale = h.request(vec![take(9, inside(bundle, 0, stones), main(2, 0))]);
        assert_eq!(stale.result, Status::Failedtovalidatesrcslot);
        let again = shown(&h.show());
        assert_eq!(again.len(), 1);
        let (id, slots) = &again[0];
        assert_eq!((*id, slots.len()), (bundle as u32, 1));
        h.does(vec![take(2, inside(bundle, 0, slots[0].1), main(2, 0))]);
        assert_eq!(h.main_slot(2).count, 2);
        h.close();
        assert_eq!(cleaned_up(&h.show()), [bundle as u32]);
    });
}

#[test]
fn only_a_bundle_the_player_was_shown_and_can_reach_has_slots() {
    with_world(GameMode::Survival, |h| {
        let bundle = h.give(0, "minecraft:bundle", 1);
        let stones = h.give(1, "minecraft:stone", 9);
        let into = |bundle, slot| vec![take(9, main(1, stones), inside(bundle, slot, 0))];
        h.open_inventory();
        // Not shown yet.
        assert_eq!(
            h.request(into(bundle, 0)).result,
            Status::Failedtovalidatedstslot
        );
        h.show();
        for (id, slot) in [
            (bundle + 1_000_000, 0),
            (-1, 0),
            (0, 0),
            (stones, 0),
            (bundle, 64),
        ] {
            let answer = h.request(into(id, slot));
            assert_eq!(
                answer.result,
                Status::Failedtovalidatedstslot,
                "{id} {slot}"
            );
        }
        // An ID on a container that is no bundle's.
        let forged = At(MAIN, Some(bundle), 5, 0);
        let answer = h.request(vec![take(9, main(1, stones), forged)]);
        assert_eq!(answer.result, Status::Failedtovalidatedstslot);
        h.close();
        assert_eq!(
            h.request(into(bundle, 0)).result,
            Status::Failedtovalidatesrcslot
        );
        assert_eq!(h.main_slot(1).count, 9);
        assert!(held(&h.main_slot(0)).is_empty());
    });
}

/// More data than an item may have does not go in, and everything stays.
#[test]
fn a_bundle_is_bounded_in_data() {
    use crate::item::enchant::with_item_tag;
    use zuri_nbt::{NBTTag, tag};
    with_world(GameMode::Survival, |h| {
        let bundle = h.give(0, "minecraft:bundle", 1);
        let text = NBTTag::String(tag::String("x".repeat(40_000)));
        let tag = tag::Compound([("t".to_owned(), text)].into_iter().collect());
        let long = with_item_tag(&stack("minecraft:stone", 1), tag);
        let first = h.put(1, long.clone());
        let second = h.put(2, long);
        h.open_inventory();
        h.show();
        h.does(vec![take(1, main(1, first), inside(bundle, 0, 0))]);
        let refused = h.request(vec![take(1, main(2, second), inside(bundle, 1, 0))]);
        assert_eq!(refused.result, Status::Cannotplaceitem);
        assert_eq!(held(&h.main_slot(0)).len(), 1);
        assert_eq!(h.main_slot(2).net_id, second);
    });
}

#[test]
fn using_a_bundle_throws_what_went_in_last() {
    with_world(GameMode::Survival, |h| {
        let filled = with_contents(
            &stack("minecraft:bundle", 1),
            &[
                stack("minecraft:stone", 3),
                stack("minecraft:ender_pearl", 2),
            ],
        );
        h.put(0, filled.unwrap());
        let player = h.player;
        for (left, thrown) in [(1, 1), (0, 2), (0, 2)] {
            let world = h.world();
            *world.get_mut::<HeldSlot>(player).unwrap() = HeldSlot(0);
            let mut queue = world.get_resource_or_init::<ItemUseQueue>();
            queue.0.push((player, UseRequest::UseAir));
            apply_item_use(world);
            let mut lying = world.query::<&ItemEntityStack>();
            assert_eq!(lying.iter(world).count(), thrown);
            assert_eq!(held(&h.main_slot(0)).len(), left);
        }
        assert_eq!(h.main_slot(0), stack("minecraft:bundle", 1));
    });
}

/// No two stacks the player can name have one stack ID: not those in its slots,
/// nor those it was shown in its bundles.
fn assert_ids_are_distinct(h: &mut Harness, when: &str) {
    let player = h.player;
    let world = h.world();
    let main = world.get::<MainInventory>(player).unwrap();
    let ui = world.get::<PlayerUi>(player).unwrap();
    let views = &world.get::<RequestIdAssignments>(player).unwrap().bundles;
    let mut open: Vec<&ItemStack> = main.0.slots().iter().chain(ui.0.slots()).collect();
    let mut seen = std::collections::HashSet::new();
    while let Some(stack) = open.pop() {
        if !stack.is_empty() {
            assert!(
                seen.insert(stack.net_id),
                "{when}: two stacks {}",
                stack.net_id
            );
            open.extend(views.inside(stack).unwrap_or_default());
        }
    }
}

fn count(h: &mut Harness, item: &str) -> u32 {
    let player = h.player;
    let world = h.world();
    let mut open = world
        .get::<MainInventory>(player)
        .unwrap()
        .0
        .slots()
        .to_vec();
    let mut lying = world.query::<&ItemEntityStack>();
    open.extend(lying.iter(world).map(|item| item.0.clone()));
    let mut count = 0;
    while let Some(stack) = open.pop() {
        if stack.item_id() == item {
            count += u32::from(stack.count);
        }
        if crate::item::bundle::is_bundle(&stack) {
            let items = &crate::item::test_support::VANILLA;
            open.extend(contents(&stack, items, BlockRegistry::vanilla()).unwrap());
        }
    }
    count
}

/// Swapping a bundle in a bundle for its like leaves the outer one's data as it
/// was. What the client was shown of it names a stack that is outside now: it must
/// not be believed, or two bundles go by one ID and one's items end up in both.
#[test]
fn an_old_view_of_a_bundle_gives_no_second_stack_with_its_id() {
    with_world(GameMode::Survival, |h| {
        let empty = stack("minecraft:bundle", 1);
        let outer = h.put(
            0,
            with_contents(&empty, std::slice::from_ref(&empty)).unwrap(),
        );
        let other = h.give(1, "minecraft:red_bundle", 1);
        let twin = h.give(2, "minecraft:bundle", 1);
        let gems = h.give(3, "minecraft:diamond", 64);
        h.open_inventory();
        let views = shown(&h.show());
        let view = views.iter().find(|(id, _)| *id == outer as u32).unwrap();
        let inner = view.1[0].1;
        h.does(vec![
            swap(inside(outer, 0, inner), main(2, twin)),
            take(1, main(0, outer), inside(other, 0, 0)),
        ]);
        assert_eq!(h.main_slot(2).net_id, inner);
        h.does(vec![take(1, inside(other, 0, outer), main(0, 0))]);
        assert_ids_are_distinct(h, "taken out again");
        // The old view is gone, in this tick and after it was shown anew.
        let stale = vec![take(1, inside(outer, 0, inner), main(4, 0))];
        assert_eq!(
            h.request(stale.clone()).result,
            Status::Failedtovalidatesrcslot
        );
        h.show();
        assert_eq!(h.request(stale).result, Status::Failedtovalidatesrcslot);
        assert_ids_are_distinct(h, "shown anew");

        h.does(vec![take(64, main(3, gems), inside(inner, 0, 0))]);
        let split = h.request(vec![
            take(1, inside(inner, 0, gems), main(5, 0)),
            throw(1, main(2, inner)),
            take(1, inside(inner, 0, -1), main(6, 0)),
        ]);
        assert_ne!(split.result, Status::Success, "it was thrown before");
        assert_eq!(count(h, "minecraft:diamond"), 64);
    });
}

/// Should two stacks ever have one ID, neither is worked in.
#[test]
fn an_id_that_two_stacks_have_opens_neither() {
    with_world(GameMode::Survival, |h| {
        let bundle = h.give(0, "minecraft:bundle", 1);
        let stones = h.give(1, "minecraft:stone", 9);
        h.open_inventory();
        h.show();
        let player = h.player;
        let twin = h.main_slot(0);
        let mut main_slots = h.world().get_mut::<MainInventory>(player).unwrap();
        main_slots.0.set_item(2, twin).unwrap();
        let answer = h.request(vec![take(9, main(1, stones), inside(bundle, 0, 0))]);
        assert_eq!(answer.result, Status::Failedtovalidatedstslot);
        assert_eq!(h.main_slot(1).count, 9);
    });
}

/// Every stone there is: loose, in bundles however deep, and on the ground.
fn stones(h: &mut Harness) -> u32 {
    let player = h.player;
    let world = h.world();
    let mut open: Vec<ItemStack> = world
        .get::<MainInventory>(player)
        .unwrap()
        .0
        .slots()
        .to_vec();
    open.extend_from_slice(world.get::<PlayerUi>(player).unwrap().0.slots());
    let mut lying = world.query::<&ItemEntityStack>();
    open.extend(lying.iter(world).map(|item| item.0.clone()));
    let mut count = 0;
    while let Some(stack) = open.pop() {
        if stack.item_id() == "minecraft:stone" {
            count += u32::from(stack.count);
        } else if crate::item::bundle::is_bundle(&stack) {
            let items = &crate::item::test_support::VANILLA;
            open.extend(contents(&stack, items, BlockRegistry::vanilla()).unwrap());
        }
    }
    count
}

/// Whatever a client asks for, in whatever order, no item is made or lost.
#[test]
fn random_requests_keep_every_item() {
    with_world(GameMode::Survival, |h| {
        let mut rng = StdRng::seed_from_u64(143);
        // Alike, one of them with another one in it.
        let empty = stack("minecraft:bundle", 1);
        h.put(
            0,
            with_contents(&empty, std::slice::from_ref(&empty)).unwrap(),
        );
        for slot in 1..3 {
            h.give(slot, "minecraft:bundle", 1);
        }
        for slot in 3..6 {
            h.give(slot, "minecraft:stone", 40);
        }
        h.open_inventory();
        let mut done = 0;
        for round in 0..1500 {
            let mut known = vec![At(Name::Cursorcontainer, None, 0, 0)];
            let slots: Vec<ItemStack> = (0..8).map(|slot| h.main_slot(slot)).collect();
            // Several requests come in one tick.
            if rng.gen_bool(0.4) {
                h.show();
            }
            let player = h.player;
            let ids = h.world().get::<RequestIdAssignments>(player).unwrap();
            for (slot, stack) in slots.iter().enumerate() {
                known.push(main(slot as u8, stack.net_id));
                let slots = ids.bundles.inside(stack).unwrap_or_default().iter();
                for (index, held) in slots.take(4).enumerate() {
                    known.push(inside(stack.net_id, index as u8, held.net_id));
                }
            }
            let cursor = h
                .world()
                .get::<PlayerUi>(player)
                .unwrap()
                .0
                .item(0)
                .unwrap()
                .net_id;
            known[0].3 = cursor;
            let request = h.next_request;
            let actions = (0..rng.gen_range(1..5))
                .map(|_| {
                    let mut pick = || {
                        let mut at = known[rng.gen_range(0..known.len())];
                        if rng.gen_bool(0.2) {
                            at.3 = request;
                        }
                        at
                    };
                    let (from, to) = (pick(), pick());
                    match rng.gen_range(0..10) {
                        0 if round % 50 == 0 => throw(1, from),
                        0..3 => swap(from, to),
                        _ => take(rng.gen_range(1..50), from, to),
                    }
                })
                .collect();
            if h.request(actions).result == Status::Success {
                done += 1;
            }
            assert_eq!(stones(h), 120, "round {round}");
            assert_ids_are_distinct(h, &format!("round {round}"));
        }
        assert!(done > 15, "only {done} requests did something");
    });
}
