//! Stations in a real server world: windows, levels, wear, orbs, offers, and
//! where the items go when the window, the block or the player goes.

use bevy_ecs::prelude::*;
use bevy_ecs::schedule::Schedule;
use glam::{DVec3, IVec3};
use jolyne::valentine::{
    ContainerClosePacket, EnumsContainerEnumName as Name, EnumsItemStackNetResult as Status,
    ItemEnchantOption, ItemStackRequestCerealCraftRecipeOptionalActionData, ItemStackRequestPacket,
    McpePacket, McpePacketData, PlayerEnchantOptionsPacket, TypedServerNetIdstructRecipeNetIdTag,
};
use rand::SeedableRng;
use tokio::sync::mpsc::Receiver;
use unastar_rules::ids::Enchantment;

use super::{Action, anvil_work, consume, craft, grind, request, slot, take, take_output};
use crate::entity::EntityRandom;
use crate::entity::components::{
    ContainerWindows, Experience, GameMode, ItemEntityStack, MainInventory, PlayerUi, Position,
    ScreenKind, StationKind,
};
use crate::entity::player_life::Dead;
use crate::entity::xp_orb::XpOrb;
use crate::item::ItemStack;
use crate::item::enchant::{enchantment_list, with_enchantments};
use crate::item::enchanting::offers;
use crate::item::test_support::stack;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::{block_at, set_block};
use crate::server::game::inventory::apply_inventory;
use crate::server::game::inventory::stations::enchanting::PlayerEnchanting;
use crate::server::game::inventory::stations::window::{
    ANVIL_BROKEN, ANVIL_USED, close_lost_stations, open,
};
use crate::server::game::inventory::test_support::CRAFTING;
use crate::server::game::maps::Maps;
use crate::server::game::maps::data::{MAX_SCALE, MapData, SIDE};
use crate::server::game::maps::items::{shown, with_map};
use crate::server::game::packet_queues::{InventoryAction, InventoryPacketQueue};
use crate::server::game::player_record;
use crate::server::game::types::CraftingExecutorResource;
use crate::world::chunk::Chunk;
use crate::world::ecs::{ChunkData, ChunkManager, ChunkPosition, ChunkStateFlags, ChunkViewers};

const FACING: &str = "minecraft:cardinal_direction";
const AT: IVec3 = IVec3::new(5, 64, 5);

struct Harness {
    server: crate::GameServer,
    player: Entity,
    rx: Receiver<McpePacket>,
    next_request: i32,
}

/// Run `test` on a server thread with one player at (0.5, 64, 0.5) with 1000
/// levels, viewing a stone-floored chunk at (0, 0).
fn with_world(mode: GameMode, test: impl FnOnce(&mut Harness) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let _guard = runtime.enter();
            let mut harness = join(mode, None);
            let player = harness.player;
            let world = harness.world();
            let mut viewers = ChunkViewers::default();
            viewers.insert(player);
            let mut chunk = Chunk::new(0, 0);
            for x in 0..16 {
                for z in 0..16 {
                    chunk.set_block(x, 63, z, *crate::world::chunk::blocks::STONE);
                }
            }
            let chunk = world
                .spawn((ChunkData::new(chunk), ChunkStateFlags::default(), viewers))
                .id();
            world
                .resource_mut::<ChunkManager>()
                .insert(ChunkPosition::new(0, 0), chunk);
            world.insert_resource(EntityRandom(rand::rngs::StdRng::seed_from_u64(26)));
            world.get_mut::<Experience>(player).unwrap().level = 1000;
            harness.packets();
            test(&mut harness);
        })
        .unwrap()
        .join()
        .unwrap();
}

/// A new server the player joins, with its `saved` record.
fn join(mode: GameMode, saved: Option<crate::storage::PlayerData>) -> Harness {
    let mut config = crate::world::WorldConfig::void_spawn_platform(1);
    config.generation_threads = 1;
    let mut server = crate::GameServer::with_config(crate::ServerConfig {
        default_gamemode: mode,
        world: config,
        ..Default::default()
    });
    let (tx, rx) = tokio::sync::mpsc::channel(8192);
    let player = server
        .spawn_player(crate::PlayerSpawnData {
            session_id: 9,
            display_name: "stations".into(),
            xuid: None,
            uuid: Some(uuid::Uuid::from_u128(9).to_string()),
            runtime_id: 99,
            position: DVec3::new(0.5, 64.0 + crate::entity::PLAYER_EYE_HEIGHT, 0.5),
            saved_data: saved,
            outbound_tx: tx,
            chunk_radius: 0,
        })
        .unwrap();
    Harness {
        server,
        player,
        rx,
        next_request: -1,
    }
}

impl Harness {
    fn world(&mut self) -> &mut World {
        self.server.ecs.world_mut()
    }

    fn get<T: Component + Clone>(&mut self) -> T {
        let player = self.player;
        self.world().get::<T>(player).unwrap().clone()
    }

    fn packets(&mut self) -> Vec<McpePacketData> {
        let mut out = Vec::new();
        while let Ok(packet) = self.rx.try_recv() {
            out.push(packet.data);
        }
        out
    }

    fn place(&mut self, at: IVec3, name: &str) {
        let entry = BlockRegistry::vanilla().get_by_name(name).unwrap();
        let default = entry.default_state_id;
        let state = entry
            .with_state_value(default, FACING, StateValue::Str("east"))
            .unwrap_or(default);
        set_block(self.world(), at, state, false);
    }

    fn block(&mut self, at: IVec3) -> (String, Option<StateValue>) {
        let state = block_at(self.world(), (at.x, at.y, at.z)).unwrap();
        let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        (entry.string_id.clone(), entry.state_value(state, FACING))
    }

    /// Place the station `block` and open it; the packets that sent.
    fn open(&mut self, block: &str, kind: StationKind) -> Vec<McpePacketData> {
        self.place(AT, block);
        self.packets();
        let player = self.player;
        open(self.world(), player, AT, kind);
        self.packets()
    }

    fn screen(&mut self) -> ScreenKind {
        self.get::<ContainerWindows>().screen()
    }

    fn put(&mut self, slot: u8, item: ItemStack) -> i32 {
        let player = self.player;
        let mut ui = self.world().get_mut::<PlayerUi>(player).unwrap();
        ui.0.set_item(usize::from(slot), item).unwrap();
        ui.0.item(usize::from(slot)).unwrap().net_id
    }

    fn put_main(&mut self, slot: u8, item: ItemStack) -> i32 {
        let player = self.player;
        let mut main = self.world().get_mut::<MainInventory>(player).unwrap();
        main.0.set_item(usize::from(slot), item).unwrap();
        main.0.item(usize::from(slot)).unwrap().net_id
    }

    fn main(&mut self, slot: usize) -> ItemStack {
        self.get::<MainInventory>().0.item(slot).unwrap().clone()
    }

    fn run(&mut self, action: InventoryAction) -> Vec<McpePacketData> {
        let player = self.player;
        let world = self.world();
        world
            .resource_mut::<InventoryPacketQueue>()
            .0
            .push((player, action));
        let mut schedule = Schedule::default();
        schedule.add_systems(apply_inventory);
        schedule.run(world);
        self.packets()
    }

    /// Send one packet of requests, each built from its ID.
    fn request(
        &mut self,
        strings: &[&str],
        requests: Vec<Box<dyn Fn(i32) -> Vec<Action>>>,
    ) -> Vec<McpePacketData> {
        let requests = requests
            .into_iter()
            .map(|actions| {
                let id = self.next_request;
                self.next_request -= 2;
                request(id, actions(id), strings)
            })
            .collect();
        self.run(InventoryAction::ItemStackRequest(ItemStackRequestPacket {
            requests,
        }))
    }

    /// Rename a stick at the open anvil.
    fn rename_stick(&mut self) -> Vec<McpePacketData> {
        self.put_main(0, ItemStack::empty());
        let stick = self.put(1, stack("minecraft:stick", 1));
        self.request(
            &["S"],
            vec![Box::new(move |id| {
                vec![
                    anvil_work(),
                    consume(Name::Anvilinputcontainer, 1, stick, 1),
                    take_output(id, 1, 0),
                ]
            })],
        )
    }

    fn close_lost(&mut self) -> Vec<McpePacketData> {
        let mut schedule = Schedule::default();
        schedule.add_systems(close_lost_stations);
        schedule.run(self.world());
        self.packets()
    }

    /// Names and counts of everything the player holds outside its UI slots.
    fn carried(&mut self) -> Vec<(String, u8)> {
        self.get::<MainInventory>()
            .0
            .slots()
            .iter()
            .filter(|stack| !stack.is_empty())
            .map(|stack| (stack.item_id().to_owned(), stack.count))
            .collect()
    }

    fn ui_is_empty(&mut self) -> bool {
        self.get::<PlayerUi>().0.is_empty()
    }
}

/// The table is opened again with an item left in it: the offers come after the content
/// that shows the item, and one can be bought.
#[test]
fn an_item_left_in_the_enchanting_table_is_offered_enchants_again() {
    with_world(GameMode::Survival, |h| {
        h.open("minecraft:enchanting_table", StationKind::EnchantingTable);
        let sword = stack("minecraft:iron_sword", 1);
        let seed = (0..)
            .find(|seed| !offers(&sword, 0, *seed).unwrap()[0].enchantments.is_empty())
            .unwrap();
        let player = h.player;
        h.world()
            .entity_mut(player)
            .insert(PlayerEnchanting::with_seed(seed));
        let item = h.put_main(0, sword.clone());
        let lapis = h.put(15, stack("minecraft:lapis_lazuli", 3));
        let before = h.request(&[], vec![into_table(0, item)]);
        let before = options(&before).options.clone();
        h.run(close());

        let opened = h.open("minecraft:enchanting_table", StationKind::EnchantingTable);
        let [
            McpePacketData::PlayerEnchantOptionsPacket(none),
            McpePacketData::ContainerOpenPacket(_),
            McpePacketData::InventoryContentPacket(_),
            McpePacketData::PlayerEnchantOptionsPacket(again),
        ] = &opened[..]
        else {
            panic!("{opened:?}");
        };
        assert!(none.options.is_empty());
        let shown = |options: &[ItemEnchantOption]| -> Vec<(u8, String)> {
            let shown = options.iter();
            shown
                .map(|option| (option.cost, option.enchant_name.to_string()))
                .collect()
        };
        assert_eq!(shown(&again.options), shown(&before));

        let item = h.get::<PlayerUi>().0.item(14).unwrap().net_id;
        let offer = again.options[0].enchant_net_id.raw_id;
        h.request(&[], vec![first_offer(offer, item, lapis, 1)]);
        assert!(!enchantment_list(&h.main(1)).is_empty());
    });
}

/// The station packets in order, in words.
fn outline(packets: &[McpePacketData]) -> Vec<String> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelEventPacket(event) => Some(format!("event {}", event.event_id)),
            McpePacketData::ItemStackResponsePacket(response) => {
                let results: Vec<_> = response.responses.iter().map(|r| r.result).collect();
                Some(format!("{results:?}"))
            }
            McpePacketData::UpdateAttributesPacket(update) => Some(
                update
                    .attribute_list
                    .iter()
                    .map(|a| format!("{} {}", &*a.name, a.current_value))
                    .collect(),
            ),
            McpePacketData::PlayerEnchantOptionsPacket(options) => {
                Some(format!("{} offers", options.options.len()))
            }
            _ => None,
        })
        .collect()
}

fn success(count: usize) -> String {
    format!("{:?}", vec![Status::Success; count])
}

/// The advertised multi recipe with a UUID.
fn recipe_named(uuid: &str) -> u32 {
    let recipes = &CRAFTING.0.packet().multi_recipes;
    let recipe = recipes
        .iter()
        .find(|recipe| recipe.multi_recipe_uuid.to_string() == uuid);
    recipe.expect("advertised").net_id.raw_id
}

/// The one that zooms a map out at the cartography table.
fn map_recipe() -> u32 {
    recipe_named("8b36268c-1829-483c-a0f1-993b7156a8f2")
}

/// A craft that may name what it makes the request's first string.
fn optional(recipe: u32) -> Action {
    Action::CraftRecipeOptionalActionData(ItemStackRequestCerealCraftRecipeOptionalActionData {
        recipe_net_id: TypedServerNetIdstructRecipeNetIdTag { raw_id: recipe },
        ..Default::default()
    })
}

/// Work `map` with `material` at the open cartography table, `amount` maps of
/// it going to the hotbar: the statuses, and what lies there after.
fn work_map(
    h: &mut Harness,
    map: &ItemStack,
    (material, count): (&str, u8),
    amount: u8,
) -> (Vec<Status>, ItemStack) {
    h.put_main(0, ItemStack::empty());
    let map = h.put(12, map.clone());
    let material = h.put(13, stack(material, count));
    let recipe = map_recipe();
    let sent = h.request(
        &[],
        vec![Box::new(move |id| {
            vec![
                optional(recipe),
                consume(Name::Cartographyinputcontainer, 12, map, 1),
                consume(Name::Cartographyadditionalcontainer, 13, material, 1),
                take_output(id, amount, 0),
            ]
        })],
    );
    let results = sent
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::ItemStackResponsePacket(response) => Some(&response.responses),
            _ => None,
        })
        .flatten()
        .map(|response| response.result)
        .collect();
    (results, h.main(0))
}

#[test]
fn a_cartography_table_copies_zooms_out_marks_and_locks_a_map() {
    with_world(GameMode::Survival, |h| {
        h.open("minecraft:cartography_table", StationKind::CartographyTable);
        let mut drawn = MapData::around(0, 0, 0, 0);
        drawn.draw(9, &[Some(1); SIDE]);
        h.world().resource_mut::<Maps>().insert(5, drawn.clone(), 0);
        let map = with_map(&stack("minecraft:filled_map", 1), 5);
        let id = |stack: &ItemStack| shown(stack).unwrap().id;
        let ok = [Status::Success];

        // Two copies of one map for the two items the table took.
        let (results, copies) = work_map(h, &map, ("minecraft:empty_map", 1), 2);
        assert_eq!((&results[..], copies.count, id(&copies)), (&ok[..], 2, 5));
        assert!(h.ui_is_empty());
        assert_eq!(h.world().resource::<Maps>().count(), 1);

        let (results, marked) = work_map(h, &map, ("minecraft:compass", 1), 1);
        assert_eq!((&results[..], id(&marked)), (&ok[..], 5));
        assert!(shown(&marked).unwrap().players);

        let (results, out) = work_map(h, &map, ("minecraft:paper", 1), 1);
        assert_eq!(results, ok);
        let (results, locked) = work_map(h, &map, ("minecraft:glass_pane", 1), 1);
        assert_eq!(results, ok);
        let maps = h.world().resource::<Maps>();
        let [out, copy] = [&out, &locked].map(|stack| maps.get(id(stack)).unwrap());
        assert_eq!((out.scale, out.parent, out.locked), (1, Some(5), false));
        assert!(out.pixels().iter().all(|pixel| *pixel == 0), "blank");
        assert_eq!((copy.scale, copy.parent, copy.locked), (0, Some(5), true));
        assert!(copy.pixels() == drawn.pixels());
        assert_eq!(maps.count(), 3);

        // A locked map is only copied; a map that is not there and one that is
        // furthest out make nothing.
        let made = |h: &mut Harness, map: &ItemStack, material| {
            let copies = 1 + u8::from(material == "minecraft:empty_map");
            let (results, taken) = work_map(h, map, (material, 1), copies);
            (results == ok, taken.count)
        };
        assert_eq!(made(h, &locked, "minecraft:empty_map"), (true, 2));
        for material in ["minecraft:paper", "minecraft:glass_pane"] {
            assert_eq!(made(h, &locked, material), (false, 0), "{material}");
        }
        let unknown = with_map(&map, 404);
        assert_eq!(made(h, &unknown, "minecraft:empty_map"), (false, 0));
        let far = MapData::around(0, 0, MAX_SCALE, 0);
        h.world().resource_mut::<Maps>().insert(6, far, 0);
        let far = with_map(&map, 6);
        assert_eq!(made(h, &far, "minecraft:paper"), (false, 0));
        assert_eq!(h.world().resource::<Maps>().count(), 4);
    });
}

/// Each locked map is a record of its own, so one packet cannot lock a stack.
#[test]
fn a_player_locks_few_maps_at_once() {
    const AT_ONCE: usize = 8;
    with_world(GameMode::Survival, |h| {
        h.open("minecraft:cartography_table", StationKind::CartographyTable);
        let blank = MapData::around(0, 0, 0, 0);
        h.world().resource_mut::<Maps>().insert(5, blank, 0);
        let map = with_map(&stack("minecraft:filled_map", 64), 5);
        let (map, pane) = (h.put(12, map), h.put(13, stack("minecraft:glass_pane", 64)));
        let recipe = map_recipe();
        let requests: Vec<Box<dyn Fn(i32) -> Vec<Action>>> = (0..=AT_ONCE as u8)
            .map(|to| -> Box<dyn Fn(i32) -> Vec<Action>> {
                Box::new(move |id| {
                    vec![
                        craft(recipe, 1),
                        consume(Name::Cartographyinputcontainer, 12, map, 1),
                        consume(Name::Cartographyadditionalcontainer, 13, pane, 1),
                        take_output(id, 1, to),
                    ]
                })
            })
            .collect();
        h.request(&[], requests);
        // The ninth took nothing.
        assert_eq!(h.world().resource::<Maps>().count(), 1 + AT_ONCE);
        assert_eq!(h.carried().len(), AT_ONCE);
        let ui = h.get::<PlayerUi>().0;
        let left = [12, 13].map(|slot| usize::from(ui.item(slot).unwrap().count));
        assert_eq!(left, [64 - AT_ONCE; 2]);
    });
}

/// Work the nine `cells` of the open crafting table, row by row, with the
/// recipe, `amount` of what it makes going to the hotbar: what lies there after.
fn work_grid(
    h: &mut Harness,
    recipe: &str,
    cells: [Option<ItemStack>; 9],
    amount: u8,
) -> ItemStack {
    h.put_main(0, ItemStack::empty());
    let mut taken = Vec::new();
    for (cell, stack) in (32..).zip(cells) {
        let stack = stack.unwrap_or_else(ItemStack::empty);
        let filled = !stack.is_empty();
        let id = h.put(cell, stack);
        taken.extend(filled.then_some((cell, id)));
    }
    let recipe = recipe_named(recipe);
    h.request(
        &[],
        vec![Box::new(move |id| {
            let mut actions = vec![craft(recipe, 1)];
            for (cell, stack) in &taken {
                actions.push(consume(Name::Craftinginputcontainer, *cell, *stack, 1));
            }
            actions.push(take_output(id, amount, 0));
            actions
        })],
    );
    h.main(0)
}

/// The crafting grid makes what the table makes, with the items it has always
/// taken.
#[test]
fn maps_are_worked_in_the_crafting_grid() {
    const COPY: &str = "85939755-ba10-4d9d-a4cc-efb7a8e943c4";
    const ZOOM_OUT: &str = "d392b075-4ba1-40ae-8789-af868d56f6ce";
    const MARK: &str = "aecd2294-4b94-434b-8667-4499bb2c9327";
    with_world(GameMode::Survival, |h| {
        let player = h.player;
        let mut windows = h.world().get_mut::<ContainerWindows>(player).unwrap();
        windows.open(ScreenKind::Workbench);
        let blank = MapData::around(0, 0, 0, 0);
        h.world().resource_mut::<Maps>().insert(5, blank, 0);
        let map = with_map(&stack("minecraft:filled_map", 1), 5);
        let with = |others: &[(usize, &str)]| {
            let mut cells: [Option<ItemStack>; 9] = std::array::from_fn(|_| None);
            cells[0] = Some(map.clone());
            for (cell, name) in others {
                cells[*cell] = Some(stack(name, 1));
            }
            cells
        };

        let empty = "minecraft:empty_map";
        let copies = work_grid(h, COPY, with(&[(1, empty), (5, empty)]), 3);
        assert_eq!((copies.count, shown(&copies).unwrap().id), (3, 5));
        assert!(h.ui_is_empty());
        let marked = work_grid(h, MARK, with(&[(8, "minecraft:compass")]), 1);
        assert!(shown(&marked).unwrap().players);

        // Paper has to be all around the map.
        let mut cells = with(&[1, 2, 3, 4, 5, 6, 7, 8].map(|cell| (cell, "minecraft:paper")));
        assert!(work_grid(h, ZOOM_OUT, cells.clone(), 1).is_empty());
        assert_eq!(h.world().resource::<Maps>().count(), 1);
        cells.swap(0, 4);
        let out = work_grid(h, ZOOM_OUT, cells, 1);
        let out = shown(&out).unwrap().id;
        let maps = h.world().resource::<Maps>();
        assert_eq!((maps.count(), maps.get(out).unwrap().scale), (2, 1));
    });
}

/// A name typed at the table is on the map.
#[test]
fn a_cartography_table_names_what_it_makes() {
    with_world(GameMode::Survival, |h| {
        h.open("minecraft:cartography_table", StationKind::CartographyTable);
        let blank = MapData::around(0, 0, 0, 0);
        h.world().resource_mut::<Maps>().insert(5, blank, 0);
        let recipe = map_recipe();
        let mut named = |name: &str| {
            h.put_main(0, ItemStack::empty());
            let map = h.put(12, with_map(&stack("minecraft:filled_map", 1), 5));
            let empty = h.put(13, stack("minecraft:empty_map", 1));
            h.request(
                &[name],
                vec![Box::new(move |id| {
                    vec![
                        optional(recipe),
                        consume(Name::Cartographyinputcontainer, 12, map, 1),
                        consume(Name::Cartographyadditionalcontainer, 13, empty, 1),
                        take_output(id, 2, 0),
                    ]
                })],
            );
            let made = h.main(0);
            (made.count, crate::item::enchant::custom_name(&made))
        };
        assert_eq!(named("Home"), (2, Some("Home".to_owned())));
        assert_eq!(named(""), (2, None));
        assert_eq!(named(&"x".repeat(31)), (0, None), "too long");
    });
}

#[test]
fn a_map_is_not_copied_for_less_than_the_table_needs() {
    with_world(GameMode::Creative, |h| {
        h.open("minecraft:cartography_table", StationKind::CartographyTable);
        let blank = MapData::around(0, 0, 0, 0);
        h.world().resource_mut::<Maps>().insert(5, blank, 0);
        let map = with_map(&stack("minecraft:filled_map", 1), 5);
        let recipe = map_recipe();
        let (map, empty) = (h.put(12, map), h.put(13, stack("minecraft:empty_map", 1)));
        let craft = move |crafts| craft(recipe, crafts);
        let input = move || consume(Name::Cartographyinputcontainer, 12, map, 1);
        let extra = move || consume(Name::Cartographyadditionalcontainer, 13, empty, 1);
        let requests: Vec<Box<dyn Fn(i32) -> Vec<Action>>> = vec![
            Box::new(move |id| vec![craft(1), input(), take_output(id, 2, 0)]),
            Box::new(move |id| vec![craft(1), extra(), take_output(id, 2, 0)]),
            Box::new(move |id| vec![craft(1), take_output(id, 2, 0)]),
            Box::new(move |id| vec![craft(2), input(), extra(), take_output(id, 4, 0)]),
            Box::new(move |id| vec![craft(0), input(), extra(), take_output(id, 2, 0)]),
            Box::new(move |_| vec![craft(1), input(), extra()]),
        ];
        let count = requests.len();
        let sent = h.request(&[], requests);
        let refused = sent
            .iter()
            .filter_map(|packet| match packet {
                McpePacketData::ItemStackResponsePacket(response) => Some(&response.responses),
                _ => None,
            })
            .flatten()
            .filter(|response| response.result != Status::Success)
            .count();
        assert_eq!(refused, count);
        assert!(h.carried().is_empty());
        let ui = h.get::<PlayerUi>().0;
        assert_eq!([12, 13].map(|slot| ui.item(slot).unwrap().count), [1, 1]);
    });
}

/// The anvil of old worlds has the menu too, works, and is gone the first time it wears.
#[test]
fn a_legacy_anvil_works_until_it_wears() {
    with_world(GameMode::Survival, |h| {
        h.open("minecraft:deprecated_anvil", StationKind::Anvil);
        for _ in 0..1000 {
            assert!(outline(&h.rename_stick()).contains(&success(1)));
            let (block, _) = h.block(AT);
            if block == "minecraft:air" {
                return;
            }
            assert_eq!(block, "minecraft:deprecated_anvil");
        }
        panic!("it never wore");
    });
}

#[test]
fn an_anvil_charges_levels_and_wears_out_under_its_window() {
    with_world(GameMode::Survival, |h| {
        let opened = h.open("minecraft:anvil", StationKind::Anvil);
        let [
            McpePacketData::ContainerOpenPacket(window),
            McpePacketData::InventoryContentPacket(content),
        ] = &opened[..]
        else {
            panic!("{opened:?}");
        };
        assert_eq!((window.container_type, window.position.x), (5, AT.x));
        assert_eq!(window.target_actor_id.actor_unique_id, -1);
        assert_eq!(content.container_id, u32::from(window.container_id));
        assert_eq!(content.slots.len(), 3);

        let mut stages = vec![h.block(AT)];
        for level in (0..1000).rev() {
            let sent = outline(&h.rename_stick());
            let charge = format!("minecraft:player.level {level}");
            let block = h.block(AT);
            let broken = block.0 == "minecraft:air";
            let event = if broken { ANVIL_BROKEN } else { ANVIL_USED };
            assert_eq!(sent, [format!("event {event}"), success(1), charge]);
            if block != *stages.last().unwrap() {
                stages.push(block);
            }
            if broken {
                break;
            }
        }
        let east = Some(StateValue::Str("east"));
        assert_eq!(
            stages,
            [
                ("minecraft:anvil".to_owned(), east),
                ("minecraft:chipped_anvil".to_owned(), east),
                ("minecraft:damaged_anvil".to_owned(), east),
                ("minecraft:air".to_owned(), None),
            ]
        );
        // The window outlives the anvil and works on, silently.
        assert!(h.close_lost().is_empty());
        let sent = outline(&h.rename_stick());
        assert_eq!((sent.len(), &sent[0]), (2, &success(1)));
        assert!(matches!(h.screen(), ScreenKind::Station(_)));
    });
}

#[test]
fn creative_anvil_work_is_free() {
    with_world(GameMode::Creative, |h| {
        h.open("minecraft:anvil", StationKind::Anvil);
        for _ in 0..60 {
            let sent = outline(&h.rename_stick());
            assert_eq!(sent, [format!("event {ANVIL_USED}"), success(1)]);
        }
        assert_eq!(h.block(AT).0, "minecraft:anvil");
        assert_eq!(h.get::<Experience>().level, 1000);
    });
}

#[test]
fn a_grindstone_pays_orbs_at_the_player() {
    with_world(GameMode::Survival, |h| {
        h.open("minecraft:grindstone", StationKind::Grindstone);
        let sword = with_enchantments(
            &stack("minecraft:iron_sword", 1),
            [(Enchantment::Sharpness, 5)],
        );
        let sword = h.put(16, sword);
        h.request(
            &[],
            vec![Box::new(move |id| {
                vec![
                    grind(sword),
                    consume(Name::Grindstoneinputcontainer, 16, sword, 1),
                    take_output(id, 1, 0),
                ]
            })],
        );
        assert!(enchantment_list(&h.main(0)).is_empty());
        let eyes = h.get::<Position>().0;
        let world = h.world();
        let mut orbs = world.query::<(&XpOrb, &Position)>();
        let mut paid = 0;
        for (orb, position) in orbs.iter(world) {
            assert_eq!(position.0, eyes);
            paid += orb.value;
        }
        // Sharpness V costs at least 45 to enchant.
        assert!((23..=45).contains(&paid), "{paid}");
    });
}

fn close() -> InventoryAction {
    InventoryAction::ContainerClose(ContainerClosePacket {
        container_id: 2,
        container_type: 33,
        server_initiated_close: false,
    })
}

/// BDS left a sword in the enchanting table's slot for the 54 windows that followed
/// (`closed` in `testdata/bds-enchanting-requests.json`), as it leaves items in every
/// other screen that was measured.
#[test]
fn a_closed_station_keeps_its_items_for_the_next() {
    with_world(GameMode::Survival, |h| {
        let sword = || stack("minecraft:diamond_sword", 1);
        h.open("minecraft:enchanting_table", StationKind::EnchantingTable);
        h.put(14, sword());
        h.put(15, stack("minecraft:lapis_lazuli", 3));
        for _ in 0..2 {
            h.run(close());
            assert_eq!(h.screen(), ScreenKind::None);
            assert!(h.carried().is_empty());
            let ui = h.get::<PlayerUi>().0;
            assert_eq!(ui.item(14).unwrap(), &sword());
            assert_eq!(ui.item(15).unwrap().count, 3);
            h.open("minecraft:enchanting_table", StationKind::EnchantingTable);
        }
        // Another station has slots of its own.
        h.run(close());
        h.open("minecraft:smithing_table", StationKind::SmithingTable);
        h.put(51, stack("minecraft:iron_chestplate", 1));
        h.run(close());
        assert_eq!(h.get::<PlayerUi>().0.items().count(), 3);
        let world = h.world();
        let mut thrown = world.query::<&ItemEntityStack>();
        assert_eq!(thrown.iter(world).count(), 0);
    });
}

#[test]
fn a_station_that_is_gone_closes_and_keeps_its_items() {
    with_world(GameMode::Survival, |h| {
        h.open("minecraft:enchanting_table", StationKind::EnchantingTable);
        h.put(14, stack("minecraft:iron_sword", 1));
        h.put(15, stack("minecraft:lapis_lazuli", 7));
        assert!(h.close_lost().is_empty(), "the table still stands");
        h.place(AT, "minecraft:stone");
        let sent = h.close_lost();
        let closed: Vec<_> = sent
            .iter()
            .filter_map(|packet| match packet {
                McpePacketData::ContainerClosePacket(close) => {
                    Some((close.container_type, close.server_initiated_close))
                }
                _ => None,
            })
            .collect();
        assert_eq!(closed, [(3, true)]);
        assert!(h.carried().is_empty());
        assert_eq!(h.get::<PlayerUi>().0.item(15).unwrap().count, 7);
        assert_eq!(h.screen(), ScreenKind::None);

        // A dead player's window closes with its block still there.
        h.open("minecraft:grindstone", StationKind::Grindstone);
        let player = h.player;
        h.world().entity_mut(player).insert(Dead);
        h.close_lost();
        assert_eq!(h.screen(), ScreenKind::None);
    });
}

#[test]
fn a_leaving_player_gets_its_station_items_and_seed_back() {
    with_world(GameMode::Survival, |h| {
        h.open("minecraft:anvil", StationKind::Anvil);
        h.put_main(3, stack("minecraft:stone", 5));
        h.put(1, stack("minecraft:iron_sword", 1));
        h.put(2, stack("minecraft:iron_ingot", 9));
        let seed = h.get::<PlayerEnchanting>().seed;
        let player = h.player;
        let (_, record) = player_record(h.world(), player).unwrap();
        // Through the stored form, as the player store writes it.
        let record = serde_json::from_slice(&serde_json::to_vec(&record).unwrap()).unwrap();
        let mut rejoined = join(GameMode::Survival, Some(record));
        let mut carried = rejoined.carried();
        carried.sort();
        assert_eq!(
            carried,
            [
                ("minecraft:iron_ingot".to_owned(), 9),
                ("minecraft:iron_sword".to_owned(), 1),
                ("minecraft:stone".to_owned(), 5),
            ]
        );
        assert!(rejoined.ui_is_empty());
        assert_eq!(rejoined.get::<PlayerEnchanting>().seed, seed);

        // With a full inventory they wait in their slots.
        for slot in 0..36 {
            h.put_main(slot, stack("minecraft:stone", 64));
        }
        let (_, record) = player_record(h.world(), player).unwrap();
        let mut rejoined = join(GameMode::Survival, Some(record));
        let ui = rejoined.get::<PlayerUi>().0;
        assert_eq!(ui.item(1).unwrap().item_id(), "minecraft:iron_sword");
        assert_eq!(ui.item(2).unwrap().count, 9);
    });
}

fn options(packets: &[McpePacketData]) -> &PlayerEnchantOptionsPacket {
    let Some(McpePacketData::PlayerEnchantOptionsPacket(options)) = packets.first() else {
        panic!("{packets:?}");
    };
    options
}

/// Put the stack `net_id` of hotbar slot `from` into the table.
fn into_table(from: u8, net_id: i32) -> Box<dyn Fn(i32) -> Vec<Action>> {
    Box::new(move |_| {
        vec![take(
            1,
            slot(Name::Hotbarcontainer, from, net_id),
            slot(Name::Enchantinginputcontainer, 14, 0),
        )]
    })
}

/// Take the offer `offer` for the stack in the table, paying one lapis.
fn first_offer(offer: u32, item: i32, lapis: i32, to: u8) -> Box<dyn Fn(i32) -> Vec<Action>> {
    Box::new(move |id| {
        vec![
            craft(offer, 1),
            consume(Name::Enchantinginputcontainer, 14, item, 1),
            consume(Name::Enchantingmaterialcontainer, 15, lapis, 1),
            take_output(id, 1, to),
        ]
    })
}

#[test]
fn an_enchanting_table_offers_enchants_and_offers_anew() {
    with_world(GameMode::Survival, |h| {
        for z in 3..=7 {
            for y in 64..=65 {
                h.place(IVec3::new(7, y, z), "minecraft:bookshelf");
            }
        }
        // Cuts off the columns at z 3 and 4: ten bookshelves less four.
        h.place(IVec3::new(6, 65, 4), "minecraft:stone");
        let opened = h.open("minecraft:enchanting_table", StationKind::EnchantingTable);
        // Empty offers precede the window.
        assert!(options(&opened).options.is_empty());
        let [_, McpePacketData::ContainerOpenPacket(window), _] = &opened[..] else {
            panic!("{opened:?}");
        };
        assert_eq!(window.container_type, 3);

        let sword = stack("minecraft:iron_sword", 1);
        // A seed whose first offer carries something.
        let seed = (0..)
            .find(|seed| {
                let offers = offers(&sword, 6, *seed).unwrap();
                !offers[0].enchantments.is_empty()
            })
            .unwrap();
        let player = h.player;
        h.world()
            .entity_mut(player)
            .insert(PlayerEnchanting::with_seed(seed));
        let expected = offers(&sword, 6, seed).unwrap();
        let first_id = h
            .world()
            .resource::<CraftingExecutorResource>()
            .0
            .next_free_net_id();
        let lapis = h.put(15, stack("minecraft:lapis_lazuli", 3));
        let item = h.put_main(0, sword.clone());
        let sent = h.request(&[], vec![into_table(0, item)]);
        assert_eq!(outline(&sent), ["3 offers".to_owned(), success(1)]);
        for ((position, option), offer) in (0u32..).zip(&options(&sent).options).zip(&expected) {
            assert_eq!(option.enchant_net_id.raw_id, first_id + position);
            assert_eq!(i32::from(option.cost), offer.cost);
            assert_eq!(&*option.enchant_name, offer.name);
            let listed: usize = option.enchants.item_enchants.iter().map(Vec::len).sum();
            assert_eq!(listed, offer.enchantments.len());
        }

        // The offer works once, also when it is asked for twice in one packet.
        let sent = h.request(
            &[],
            vec![
                first_offer(first_id, item, lapis, 1),
                first_offer(first_id, item, lapis, 2),
            ],
        );
        let results = format!("{:?}", [Status::Success, Status::Failedtofindrecipebynetid]);
        assert_eq!(
            outline(&sent),
            [
                "0 offers".to_owned(),
                results,
                "minecraft:player.level 999".to_owned()
            ]
        );
        assert_eq!(enchantment_list(&h.main(1)), expected[0].enchantments);
        assert!(h.main(2).is_empty());
        let paid = h.get::<PlayerUi>().0.item(15).unwrap().count;
        assert_eq!(paid, 2);
        let next_seed = h.get::<PlayerEnchanting>().seed;
        assert_ne!(next_seed, seed);

        // The next offers come from the new seed and take the next IDs; lapis
        // alone changes nothing, taking the item out withdraws them.
        let item = h.put_main(4, sword.clone());
        let sent = h.request(&[], vec![into_table(4, item)]);
        let anew = &options(&sent).options;
        assert_eq!(anew[0].enchant_net_id.raw_id, first_id + 3);
        let offers = offers(&sword, 6, next_seed).unwrap();
        assert_eq!(&*anew[0].enchant_name, offers[0].name);
        let sent = h.request(
            &[],
            vec![Box::new(move |_| {
                vec![take(
                    1,
                    slot(Name::Enchantingmaterialcontainer, 15, lapis),
                    slot(Name::Hotbarcontainer, 5, 0),
                )]
            })],
        );
        assert_eq!(outline(&sent), [success(1)]);
        let sent = h.request(
            &[],
            vec![Box::new(move |_| {
                vec![take(
                    1,
                    slot(Name::Enchantinginputcontainer, 14, item),
                    slot(Name::Hotbarcontainer, 6, 0),
                )]
            })],
        );
        assert_eq!(outline(&sent), ["0 offers".to_owned(), success(1)]);
    });
}
