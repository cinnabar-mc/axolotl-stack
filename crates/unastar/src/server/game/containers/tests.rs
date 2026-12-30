//! Container block behaviour against a real `GameServer` world: windows,
//! moves through the I4 engine, pairing, breaking, persistence in the chunk
//! actor, furnace ticks and hoppers.

use super::*;
use crate::entity::components::{GameMode, MainInventory, PlayerUi};
use crate::item::test_support::stack;
use crate::network::outbound::Receiver;
use crate::registry::BlockRegistry;
use crate::server::game::packet_queues::{InventoryAction, InventoryPacketQueue};
use crate::world::chunk::Chunk;
use crate::world::ecs::ChunkPosition;
use bevy_ecs::schedule::Schedule;
use jolyne::valentine::{
    EnumsContainerEnumName as Name, EnumsItemStackNetResult as Status, FullContainerName,
    ItemStackRequestCerealSlotInfoData, ItemStackRequestCerealTakeActionData,
    ItemStackRequestPacket, ItemStackRequestPacketDataRequestData,
    ItemStackRequestPacketDataRequestDataActionsItem as Action, McpePacketData,
    TypedClientNetIdstructItemStackRequestIdTagint32T0,
};

mod actors;
mod brewing;
mod bundles;
mod copper;
mod crafter;
mod dispenser;
mod fuel;
mod shulker;

struct Harness {
    server: crate::GameServer,
    player: Entity,
    rx: Receiver,
    chunk: Entity,
    next_request: i32,
}

/// Run `test` on a server thread with one survival player at (0.5, 66, 0.5)
/// viewing a test chunk at (0, 0).
fn with_world(mode: GameMode, test: impl FnOnce(&mut Harness) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let _guard = runtime.enter();
            let mut config = crate::world::WorldConfig::void_spawn_platform(1);
            config.generation_threads = 1;
            let mut server = crate::GameServer::with_config(crate::ServerConfig {
                default_gamemode: mode,
                world: config,
                ..Default::default()
            });
            let (tx, mut rx) = crate::network::outbound::channel(8192);
            let player = server
                .spawn_player(crate::PlayerSpawnData {
                    session_id: 7,
                    display_name: "containers".into(),
                    xuid: None,
                    uuid: Some(uuid::Uuid::from_u128(7).to_string()),
                    runtime_id: 77,
                    position: glam::DVec3::new(0.5, 66.62, 0.5),
                    saved_data: None,
                    outbound_tx: tx,
                    chunk_radius: 0,
                })
                .unwrap();
            let world = server.ecs.world_mut();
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
            while rx.try_recv().is_ok() {}
            test(&mut Harness {
                server,
                player,
                rx,
                chunk,
                next_request: -1,
            });
        })
        .unwrap()
        .join()
        .unwrap();
}

impl Harness {
    fn world(&mut self) -> &mut World {
        self.server.ecs.world_mut()
    }

    fn state(&self, name: &str, props: &[(&str, StateValue)]) -> u32 {
        let blocks = BlockRegistry::vanilla();
        let entry = blocks.get_by_name(name).unwrap();
        props
            .iter()
            .fold(entry.default_state_id, |state, (prop, value)| {
                entry.with_state_value(state, prop, *value).unwrap()
            })
    }

    /// Place a block the way a committed placement does.
    fn place(&mut self, pos: IVec3, name: &str, props: &[(&str, StateValue)]) {
        let state = self.state(name, props);
        let world = self.world();
        super::super::blocks::set_block(world, pos, state, false);
        placed(world, pos, None);
    }

    fn packets(&mut self) -> Vec<McpePacketData> {
        let mut out = Vec::new();
        while let Ok(packet) = self.rx.try_recv() {
            out.push(packet.data);
        }
        out
    }

    fn give(&mut self, slot: usize, name: &str, count: u8) -> i32 {
        let player = self.player;
        let mut main = self.world().get_mut::<MainInventory>(player).unwrap();
        main.0
            .set_item(slot, stack(name, count).into_slot())
            .unwrap();
        main.0.item(slot).unwrap().net_id
    }

    fn main_slot(&mut self, slot: usize) -> ItemStack {
        let player = self.player;
        self.world()
            .get::<MainInventory>(player)
            .unwrap()
            .0
            .item(slot)
            .unwrap()
            .clone()
    }

    fn open(&mut self, pos: IVec3) -> u8 {
        let player = self.player;
        assert!(open(self.world(), player, pos));
        self.world()
            .get::<ContainerWindows>(player)
            .unwrap()
            .open_id()
            .expect("window opened")
    }

    fn run_inventory(&mut self, action: InventoryAction) {
        let player = self.player;
        let world = self.world();
        world
            .resource_mut::<InventoryPacketQueue>()
            .0
            .push((player, action));
        let mut schedule = Schedule::default();
        schedule.add_systems(super::super::inventory::apply_inventory);
        schedule.run(world);
    }

    fn close(&mut self) {
        self.run_inventory(InventoryAction::ContainerClose(
            jolyne::valentine::ContainerClosePacket {
                container_id: 0,
                container_type: 0,
                server_initiated_close: false,
            },
        ));
    }

    /// Take `amount` from `from` to `to`; returns the response status.
    fn take(&mut self, amount: u8, from: (Name, u8, i32), to: (Name, u8, i32)) -> Status {
        let id = self.next_request;
        self.next_request -= 2;
        let request = take_request(id, amount, from, to);
        self.run_inventory(InventoryAction::ItemStackRequest(request));
        self.packets()
            .into_iter()
            .find_map(|packet| match packet {
                McpePacketData::ItemStackResponsePacket(response) => {
                    Some(response.responses[0].result)
                }
                _ => None,
            })
            .expect("one response")
    }

    /// The container decoded from the chunk's saved actor (not the cache).
    fn saved(&mut self, pos: IVec3) -> BlockContainer {
        let chunk = self.chunk;
        let world = self.world();
        let actor = world
            .get::<ChunkData>(chunk)
            .unwrap()
            .inner
            .block_entities()
            .iter()
            .find(|actor| actor.position() == pos.to_array())
            .expect("saved actor")
            .clone();
        let kind = kind_at(world, pos).unwrap().0;
        BlockContainer::decode(
            kind,
            pos,
            actor.bedrock_compound().unwrap().unwrap(),
            &world.resource::<ItemRegistryResource>().0,
            &world.resource::<BlockRegistryResource>().0,
        )
    }

    fn tick(&mut self, ticks: usize) {
        for _ in 0..ticks {
            tick_block_containers(self.world());
        }
    }

    fn block_name(&mut self, pos: IVec3) -> String {
        let runtime_id =
            super::super::blocks::block_at(self.world(), (pos.x, pos.y, pos.z)).unwrap();
        BlockRegistry::vanilla()
            .get_by_runtime_id(runtime_id)
            .unwrap()
            .string_id
            .clone()
    }
}

/// The request `id` to take `amount` from `from` to `to`, each a container,
/// its slot and the net id of the stack there.
fn take_request(
    id: i32,
    amount: u8,
    from: (Name, u8, i32),
    to: (Name, u8, i32),
) -> ItemStackRequestPacket {
    let slot = |(name, slot, net): (Name, u8, i32)| ItemStackRequestCerealSlotInfoData {
        fullcontainername: FullContainerName {
            container_name: name,
            dynamic_id: None,
        },
        slot,
        net_id_variant: net,
    };
    ItemStackRequestPacket {
        requests: vec![ItemStackRequestPacketDataRequestData {
            client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id },
            actions: vec![Action::TakeActionData(
                ItemStackRequestCerealTakeActionData {
                    amount,
                    source: slot(from),
                    destination: slot(to),
                    ..Default::default()
                },
            )],
            ..Default::default()
        }],
    }
}

fn north() -> (&'static str, StateValue) {
    ("minecraft:cardinal_direction", StateValue::Str("north"))
}

#[test]
fn chest_window_opens_moves_through_the_engine_saves_and_animates_the_lid() {
    with_world(GameMode::Survival, |h| {
        let chest = IVec3::new(2, 64, 2);
        h.place(chest, "minecraft:chest", &[north()]);
        assert_eq!(h.saved(chest).items.size(), 27, "placing creates the actor");
        let net = h.give(0, "minecraft:cobblestone", 20);
        h.packets();

        let window = h.open(chest);
        let packets = h.packets();
        let McpePacketData::ContainerOpenPacket(open) = &packets[0] else {
            panic!("ContainerOpen first, got {:?}", packets[0]);
        };
        assert_eq!(
            (
                open.container_id,
                open.container_type,
                open.target_actor_id.actor_unique_id
            ),
            (window, 0, -1)
        );
        assert_eq!(
            (open.position.x, open.position.y, open.position.z),
            (2, 64, 2)
        );
        let McpePacketData::InventoryContentPacket(content) = &packets[1] else {
            panic!("InventoryContent second");
        };
        assert_eq!(
            (content.container_id, content.slots.len()),
            (u32::from(window), 27)
        );
        assert!(
            packets.iter().any(|packet| matches!(packet,
            McpePacketData::BlockEventPacket(event)
                if event.event_type == 1 && event.event_value == 1 && event.block_position.x == 2))
        );
        assert!(packets.iter().any(|packet| matches!(packet,
            McpePacketData::LevelSoundEventPacket(sound) if &*sound.sound_event == "chest.open")));
        // The open sound names the chest by its wire id, as BDS 1.26.51 does.
        assert!(
            crate::server::wire_audit::assert_block_ids_on_wire(
                crate::registry::block::BlockNetworkIds::Hashed,
                &packets
            ) > 0
        );

        // Chest screens reject player containers outside BDS's allow-list.
        assert_eq!(
            h.take(
                1,
                (Name::HotbarContainer, 0, net),
                (Name::ArmorContainer, 0, 0)
            ),
            Status::FailedToValidateDstSlot
        );
        assert_eq!(
            h.take(
                12,
                (Name::HotbarContainer, 0, net),
                (Name::LevelEntityContainer, 3, 0)
            ),
            Status::Success
        );
        let saved = h.saved(chest);
        assert_eq!(
            (
                saved.items.item(3).unwrap().item_id(),
                saved.items.item(3).unwrap().count
            ),
            ("minecraft:cobblestone", 12)
        );
        assert_eq!(h.main_slot(0).count, 8);

        h.close();
        let packets = h.packets();
        assert!(packets.iter().any(|packet| matches!(packet,
            McpePacketData::BlockEventPacket(event) if event.event_value == 0)));
        assert!(
            packets.iter().any(|packet| matches!(packet,
            McpePacketData::LevelSoundEventPacket(sound) if &*sound.sound_event == "chest.closed"))
        );
        let player = h.player;
        assert_eq!(
            h.world().get::<ContainerWindows>(player).unwrap().screen(),
            ScreenKind::None
        );
    });
}

#[test]
fn double_chest_pairs_with_the_existing_chest_as_lead_and_unpairs_on_break() {
    with_world(GameMode::Creative, |h| {
        let lead = IVec3::new(2, 64, 2);
        let newer = IVec3::new(3, 64, 2);
        h.place(lead, "minecraft:chest", &[north()]);
        // Different chest type and different facing never pair.
        h.place(IVec3::new(1, 64, 2), "minecraft:trapped_chest", &[north()]);
        h.place(
            IVec3::new(2, 64, 3),
            "minecraft:chest",
            &[("minecraft:cardinal_direction", StateValue::Str("north"))],
        );
        assert!(h.saved(lead).pair.is_none());
        h.place(newer, "minecraft:chest", &[north()]);
        assert_eq!(
            h.saved(lead).pair,
            Some(Pair {
                x: 3,
                z: 2,
                lead: true
            })
        );
        assert_eq!(
            h.saved(newer).pair,
            Some(Pair {
                x: 2,
                z: 2,
                lead: false
            })
        );
        assert!(h.packets().iter().any(|packet| matches!(packet,
            McpePacketData::BlockActorDataPacket(data) if data.block_position.x == 2)));

        let net = h.give(0, "minecraft:stone", 5);
        // Opening the non-lead half still shows 54 slots, lead first.
        let window = h.open(newer);
        let content = h.packets().into_iter().find_map(|packet| match packet {
            McpePacketData::InventoryContentPacket(content) => Some(content),
            _ => None,
        });
        assert_eq!(content.unwrap().slots.len(), 54);
        assert_eq!(
            h.take(
                5,
                (Name::HotbarContainer, 0, net),
                (Name::LevelEntityContainer, 30, 0)
            ),
            Status::Success
        );
        assert_eq!(h.saved(newer).items.item(3).unwrap().count, 5);
        assert!(h.saved(lead).items.item(3).unwrap().is_empty());
        let _ = window;

        // Breaking the half with the items: viewers close, partner unpairs,
        // contents drop.
        let player = h.player;
        let world = h.world();
        let broken = breaking(world, newer).unwrap();
        assert_eq!(broken.drops.len(), 1);
        assert!(broken.randomize);
        assert_eq!(
            world.get::<ContainerWindows>(player).unwrap().screen(),
            ScreenKind::None
        );
        let packets = h.packets();
        assert!(packets.iter().any(|packet| matches!(packet,
            McpePacketData::ContainerClosePacket(close) if close.server_initiated_close && close.container_type == 0)));
        assert!(h.saved(lead).pair.is_none());
        let world = h.world();
        drop_contents(world, newer, broken);
        let dropped: u32 = world
            .query::<&ItemEntityStack>()
            .iter(world)
            .map(|stack| u32::from(stack.0.count))
            .sum();
        assert_eq!(dropped, 5);
    });
}

#[test]
fn barrel_flips_open_bit_and_uses_its_own_container_name() {
    with_world(GameMode::Survival, |h| {
        let barrel = IVec3::new(4, 64, 4);
        h.place(barrel, "minecraft:barrel", &[]);
        let net = h.give(0, "minecraft:dirt", 3);
        h.open(barrel);
        let open_bit = state_value(h.world(), barrel, "open_bit");
        assert_eq!(open_bit, Some(StateValue::Byte(1)));
        assert_eq!(
            h.take(
                3,
                (Name::HotbarContainer, 0, net),
                (Name::LevelEntityContainer, 0, 0)
            ),
            Status::FailedToValidateDstSlot,
            "a barrel window has no level-entity container"
        );
        assert_eq!(
            h.take(
                3,
                (Name::HotbarContainer, 0, net),
                (Name::BarrelContainer, 26, 0)
            ),
            Status::Success
        );
        h.close();
        assert_eq!(
            state_value(h.world(), barrel, "open_bit"),
            Some(StateValue::Byte(0))
        );
        assert_eq!(
            h.saved(barrel).items.item(26).unwrap().count,
            3,
            "actor survives the state flip"
        );
    });
}

#[test]
fn ender_chest_shows_and_keeps_the_players_own_inventory() {
    with_world(GameMode::Survival, |h| {
        let ender = IVec3::new(5, 64, 5);
        h.place(ender, "minecraft:ender_chest", &[]);
        let net = h.give(0, "minecraft:diamond", 2);
        h.open(ender);
        assert_eq!(
            h.take(
                2,
                (Name::HotbarContainer, 0, net),
                (Name::LevelEntityContainer, 26, 0)
            ),
            Status::Success
        );
        h.close();
        let player = h.player;
        let world = h.world();
        let ender_items = &world.get::<EnderChestInventory>(player).unwrap().0;
        assert_eq!(ender_items.item(26).unwrap().count, 2);
        assert!(
            !h.saved(ender).encode().0.contains_key("Items"),
            "the block keeps no items"
        );
        let player = h.player;
        let record = super::super::player_record(h.world(), player).unwrap().1;
        assert_eq!(record.ender_chest[26].item_id, "minecraft:diamond");
    });
}

#[test]
fn furnace_smelts_with_bds_timing_swaps_lit_state_and_pays_xp_on_take() {
    with_world(GameMode::Survival, |h| {
        let furnace = IVec3::new(6, 64, 6);
        h.place(furnace, "minecraft:furnace", &[north()]);
        let ore = h.give(0, "minecraft:raw_iron", 2);
        let coal = h.give(1, "minecraft:coal", 1);
        let window = h.open(furnace);
        h.packets();
        assert_eq!(
            h.take(
                1,
                (Name::HotbarContainer, 1, coal),
                (Name::FurnaceIngredientContainer, 1, 0)
            ),
            Status::FailedToValidateDstSlot,
            "slot 0 is the ingredient container's only slot"
        );
        assert_eq!(
            h.take(
                2,
                (Name::HotbarContainer, 0, ore),
                (Name::FurnaceFuelContainer, 1, 0)
            ),
            Status::CannotPlaceItem,
            "raw iron is not fuel"
        );
        assert_eq!(
            h.take(
                2,
                (Name::HotbarContainer, 0, ore),
                (Name::FurnaceIngredientContainer, 0, 0)
            ),
            Status::Success
        );
        assert_eq!(
            h.take(
                1,
                (Name::HotbarContainer, 1, coal),
                (Name::FurnaceFuelContainer, 1, 0)
            ),
            Status::Success
        );

        h.tick(1);
        assert_eq!(
            h.block_name(furnace),
            "minecraft:lit_furnace",
            "lit the tick fuel is used"
        );
        let saved = h.saved(furnace);
        assert_eq!(
            (
                saved.furnace.lit_time,
                saved.furnace.lit_duration,
                saved.furnace.cook_time
            ),
            (1600, 1600, 1)
        );
        assert!(
            saved.items.item(1).unwrap().is_empty(),
            "the coal was consumed"
        );
        let data: Vec<(i32, i32)> = h
            .packets()
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::ContainerSetDataPacket(data) if data.container_id == window => {
                    Some((data.id, data.value))
                }
                _ => None,
            })
            .collect();
        assert_eq!(data, [(0, 1), (1, 1600), (2, 1600)]);

        h.tick(199);
        let saved = h.saved(furnace);
        let output = saved.items.item(2).unwrap();
        assert_eq!(
            (output.item_id(), output.count),
            ("minecraft:iron_ingot", 1)
        );
        assert_eq!(saved.items.item(0).unwrap().count, 1);
        assert_eq!(saved.furnace.cook_time, 0);

        // Stack ids are runtime state: the window shows the live actor's ids.
        let net = container(h.world(), furnace)
            .unwrap()
            .items
            .item(2)
            .unwrap()
            .net_id;
        assert_eq!(
            h.take(
                1,
                (Name::FurnaceResultContainer, 2, net),
                (Name::HotbarContainer, 5, 0)
            ),
            Status::Success
        );
        assert_eq!(h.main_slot(5).item_id(), "minecraft:iron_ingot");
        assert!(h.saved(furnace).items.item(2).unwrap().is_empty());
    });
}

#[test]
fn taking_furnace_output_pays_count_times_multiplier_plus_stored_xp() {
    with_world(GameMode::Survival, |h| {
        let furnace = IVec3::new(6, 64, 6);
        h.place(furnace, "minecraft:furnace", &[north()]);
        let player = h.player;
        let world = h.world();
        container_mut(world, furnace).unwrap().furnace.stored_xp = 200;
        // Ten glass at 0.1 is one point; the stored 200 is two more.
        pay_smelting_xp(world, player, furnace, &stack("minecraft:glass", 10));
        let experience = world.get::<Experience>(player).unwrap().clone();
        assert_eq!(experience.level, 0);
        assert!(
            (experience.progress - 3.0 / 7.0).abs() < 1e-6,
            "{experience:?}"
        );
        assert_eq!(container(world, furnace).unwrap().furnace.stored_xp, 0);
        assert!(h.packets().iter().any(|packet| matches!(packet,
            McpePacketData::UpdateAttributesPacket(update)
                if update.attribute_list.iter().any(|a| &*a.name == "minecraft:player.experience"))));
        let world = h.world();
        grant_experience(world, player, 4);
        let experience = world.get::<Experience>(player).unwrap().clone();
        assert_eq!((experience.level, experience.progress), (1, 0.0));
    });
}

/// A furnace that breaks gives the experience nobody came for: what hoppers left
/// in it and what its output is worth; a chest none.
#[test]
fn a_broken_furnace_gives_the_experience_it_owes() {
    use crate::entity::xp_orb::XpOrb;
    with_world(GameMode::Survival, |h| {
        let furnace = IVec3::new(6, 64, 6);
        h.place(furnace, "minecraft:furnace", &[north()]);
        let world = h.world();
        let mut live = container_mut(world, furnace).unwrap();
        live.furnace.stored_xp = 200;
        live.items
            .set_item(2, stack("minecraft:glass", 10).into_slot())
            .unwrap();
        crate::server::game::blocks::destroy_block(world, furnace);
        let mut orbs = world.query::<&XpOrb>();
        assert_eq!(orbs.iter(world).map(|orb| orb.value).sum::<u32>(), 3);
        // Once: nothing is left to break.
        crate::server::game::blocks::destroy_block(world, furnace);
        assert_eq!(orbs.iter(world).map(|orb| orb.value).sum::<u32>(), 3);
    });
}

#[test]
fn furnace_burns_out_unlit_and_cook_progress_decays_by_two() {
    with_world(GameMode::Survival, |h| {
        let furnace = IVec3::new(6, 64, 6);
        h.place(furnace, "minecraft:furnace", &[north()]);
        let world = h.world();
        load(world, furnace);
        {
            let mut live = container_mut(world, furnace).unwrap();
            live.items
                .set_item(0, stack("minecraft:raw_iron", 1).into_slot())
                .unwrap();
            live.furnace.lit_time = 3;
            live.furnace.lit_duration = 1600;
            live.furnace.cook_time = 50;
        }
        let progress =
            |h: &mut Harness| container(h.world(), furnace).map(|live| live.furnace.cook_time);
        h.tick(2);
        assert_eq!(progress(h), Some(52));
        h.tick(1);
        assert_eq!(h.block_name(furnace), "minecraft:furnace");
        // The tick that burns out does not cook; then progress decays by 2.
        let saved = h.saved(furnace);
        assert_eq!((saved.furnace.lit_time, saved.furnace.cook_time), (0, 50));
        h.tick(1);
        assert_eq!(progress(h), Some(48));
        h.tick(24);
        assert_eq!(
            h.saved(furnace).furnace.cook_time,
            0,
            "saved once it is gone"
        );
    });
}

/// A burning furnace marks its chunk for saving a few times, not every tick,
/// and what is saved is never far behind.
#[test]
fn a_smelt_is_saved_a_few_times_and_not_every_tick() {
    with_world(GameMode::Survival, |h| {
        let furnace = IVec3::new(6, 64, 6);
        h.place(furnace, "minecraft:furnace", &[north()]);
        for (slot, name, count) in [(0, "minecraft:raw_iron", 3), (1, "minecraft:coal", 1)] {
            let mut live = container_mut(h.world(), furnace).unwrap();
            let _ = live.items.set_item(slot, stack(name, count).into_slot());
        }
        let chunk = h.chunk;
        let mut saves = 0;
        for _ in 0..400 {
            let mut flags = h.world().get_mut::<ChunkStateFlags>(chunk).unwrap();
            flags.clear_dirty();
            h.tick(1);
            let flags = h.world().get::<ChunkStateFlags>(chunk).unwrap();
            saves += u32::from(flags.is_dirty());
            let live = container(h.world(), furnace).unwrap().clone();
            let saved = h.saved(furnace);
            let counts = |of: &BlockContainer| [0, 1, 2].map(|i| of.items.item(i).unwrap().count);
            assert_eq!(counts(&saved), counts(&live));
            let behind = saved.furnace.lit_time - live.furnace.lit_time;
            assert!((0..80).contains(&behind), "{behind} ticks behind");
            assert_eq!(live.furnace.cook_time - saved.furnace.cook_time, behind);
        }
        // Lit, two ingots, and every 80 ticks of burn time.
        assert_eq!(saves, 7);
        assert_eq!(h.saved(furnace).items.item(2).unwrap().count, 2);
    });
}

#[test]
fn blast_furnace_cooks_in_100_ticks_and_only_its_own_recipes() {
    with_world(GameMode::Survival, |h| {
        let blast = IVec3::new(7, 64, 7);
        h.place(blast, "minecraft:blast_furnace", &[north()]);
        let world = h.world();
        load(world, blast);
        {
            let mut live = container_mut(world, blast).unwrap();
            live.items
                .set_item(0, stack("minecraft:beef", 1).into_slot())
                .unwrap();
            live.items
                .set_item(1, stack("minecraft:coal", 1).into_slot())
                .unwrap();
        }
        h.tick(5);
        assert_eq!(
            h.saved(blast).furnace.lit_time,
            0,
            "beef is not a blast furnace recipe"
        );
        let world = h.world();
        container_mut(world, blast)
            .unwrap()
            .items
            .set_item(0, stack("minecraft:raw_iron", 1).into_slot())
            .unwrap();
        h.tick(100);
        let saved = h.saved(blast);
        assert_eq!(
            saved.items.item(2).unwrap().item_id(),
            "minecraft:iron_ingot"
        );
        assert_eq!(saved.furnace.lit_duration, 800, "coal burns half as long");
    });
}

#[test]
fn hoppers_pull_from_above_push_below_and_respect_furnace_faces() {
    with_world(GameMode::Survival, |h| {
        let chest = IVec3::new(8, 66, 8);
        let hopper = IVec3::new(8, 65, 8);
        let furnace = IVec3::new(8, 64, 8);
        h.place(chest, "minecraft:chest", &[north()]);
        h.place(
            hopper,
            "minecraft:hopper",
            &[("facing_direction", StateValue::Int(0))],
        );
        h.place(furnace, "minecraft:furnace", &[north()]);
        let world = h.world();
        container_mut(world, chest)
            .unwrap()
            .items
            .set_item(4, stack("minecraft:raw_iron", 3).into_slot())
            .unwrap();
        save(world, chest);

        h.tick(1);
        assert_eq!(
            h.saved(chest).items.item(4).unwrap().count,
            2,
            "one item per transfer"
        );
        assert_eq!(h.saved(hopper).items.item(0).unwrap().count, 1);
        assert_eq!(h.saved(hopper).transfer_cooldown, 8);
        h.tick(7);
        assert_eq!(
            h.saved(chest).items.item(4).unwrap().count,
            2,
            "eight-tick cooldown"
        );
        h.tick(1);
        // The pushed item entered the furnace from above: its input slot.
        let saved = h.saved(furnace);
        assert_eq!(saved.items.item(0).unwrap().item_id(), "minecraft:raw_iron");
        assert!(saved.items.item(1).unwrap().is_empty());
    });
}

#[test]
fn side_hopper_feeds_only_fuel_into_a_furnace() {
    with_world(GameMode::Survival, |h| {
        let hopper = IVec3::new(9, 64, 9);
        let furnace = IVec3::new(10, 64, 9);
        h.place(
            hopper,
            "minecraft:hopper",
            &[("facing_direction", StateValue::Int(5))],
        );
        h.place(furnace, "minecraft:furnace", &[north()]);
        let world = h.world();
        {
            let mut live = container_mut(world, hopper).unwrap();
            live.items
                .set_item(0, stack("minecraft:raw_iron", 1).into_slot())
                .unwrap();
            live.items
                .set_item(1, stack("minecraft:coal", 1).into_slot())
                .unwrap();
        }
        h.tick(1);
        let saved = h.saved(furnace);
        assert!(saved.items.item(0).unwrap().is_empty());
        assert_eq!(saved.items.item(1).unwrap().item_id(), "minecraft:coal");
        assert_eq!(
            h.saved(hopper).items.item(0).unwrap().item_id(),
            "minecraft:raw_iron"
        );
    });
}

#[test]
fn hopper_collects_dropped_items_resting_on_it() {
    with_world(GameMode::Survival, |h| {
        let hopper = IVec3::new(11, 64, 11);
        h.place(
            hopper,
            "minecraft:hopper",
            &[("facing_direction", StateValue::Int(0))],
        );
        let world = h.world();
        crate::entity::item_drop::spawn_item_drop(
            world,
            DVec3::new(11.5, 65.0, 11.5),
            stack("minecraft:stick", 7).into_slot(),
            None,
        )
        .unwrap();
        h.tick(1);
        assert_eq!(h.saved(hopper).items.item(0).unwrap().count, 7);
        let world = h.world();
        assert_eq!(world.query::<&ItemEntityStack>().iter(world).count(), 0);
    });
}

#[test]
fn breaking_a_furnace_drops_whole_stacks() {
    with_world(GameMode::Survival, |h| {
        let furnace = IVec3::new(6, 64, 6);
        h.place(furnace, "minecraft:furnace", &[north()]);
        let world = h.world();
        container_mut(world, furnace)
            .unwrap()
            .items
            .set_item(2, stack("minecraft:iron_ingot", 40).into_slot())
            .unwrap();
        let broken = breaking(world, furnace).unwrap();
        assert!(!broken.randomize);
        drop_contents(world, furnace, broken);
        let counts: Vec<u8> = world
            .query::<&ItemEntityStack>()
            .iter(world)
            .map(|stack| stack.0.count)
            .collect();
        assert_eq!(counts, [40]);
    });
}

/// An explosion of `power` in the middle of the block at `pos`.
fn explode_at(world: &mut World, pos: IVec3, power: f32) {
    use crate::server::game::explosion::{Blast, explode};
    let blast = Blast {
        power,
        ..crate::server::game::respawn_anchor::anchor_blast(pos)
    };
    explode(world, &blast);
}

/// How many of `item` lie around.
fn lying(world: &mut World, item: &str) -> u32 {
    world
        .query::<&ItemEntityStack>()
        .iter(world)
        .filter(|stack| stack.0.item_id() == item)
        .map(|stack| u32::from(stack.0.count))
        .sum()
}

#[test]
fn an_explosion_closes_containers_and_drops_all_they_hold() {
    with_world(GameMode::Creative, |h| {
        let chest = IVec3::new(3, 64, 5);
        let holders = [
            (chest, "minecraft:chest", "minecraft:diamond"),
            (
                IVec3::new(7, 64, 5),
                "minecraft:furnace",
                "minecraft:iron_ingot",
            ),
            (
                IVec3::new(5, 64, 3),
                "minecraft:barrel",
                "minecraft:emerald",
            ),
        ];
        for (pos, name, item) in holders {
            if name == "minecraft:barrel" {
                h.place(pos, name, &[]);
            } else {
                h.place(pos, name, &[north()]);
            }
            container_mut(h.world(), pos)
                .unwrap()
                .items
                .set_item(1, stack(item, 40).into_slot())
                .unwrap();
        }
        h.open(chest);
        explode_at(h.world(), IVec3::new(5, 64, 5), 5.0);
        let player = h.player;
        assert_eq!(
            h.world().get::<ContainerWindows>(player).unwrap().screen(),
            ScreenKind::None
        );
        for (pos, name, item) in holders {
            assert_ne!(h.block_name(pos), name, "broken");
            assert_eq!(lying(h.world(), item), 40, "{name}");
        }
    });
}

/// With `doTileDrops` off an explosion's blocks drop nothing, but what a
/// container holds still falls (both unmeasured on BDS, `provisional` in the
/// `world.game_rules` parity row).
#[test]
fn an_explosion_drops_only_what_containers_hold_without_tile_drops() {
    use crate::server::game::explosion::{Blast, explode};
    use crate::world::rules::{GameRule, GameRules};
    with_world(GameMode::Creative, |h| {
        for (tile_drops, expected) in [
            (true, vec!["minecraft:chest", "minecraft:diamond"]),
            (false, vec!["minecraft:diamond"]),
        ] {
            let chest = IVec3::new(3, 80, 5);
            h.place(chest, "minecraft:chest", &[north()]);
            let world = h.world();
            container_mut(world, chest)
                .unwrap()
                .items
                .set_item(1, stack("minecraft:diamond", 40).into_slot())
                .unwrap();
            world
                .resource_mut::<GameRules>()
                .set(GameRule::DoTileDrops, tile_drops);
            // In the air: only the chest is in reach. Every block drops.
            let blast = Blast {
                power: 3.0,
                causes_fire: false,
                drop_chance: 1.0,
                ..crate::server::game::respawn_anchor::anchor_blast(chest + IVec3::X)
            };
            explode(world, &blast);
            assert_ne!(h.block_name(chest), "minecraft:chest", "broken");
            let world = h.world();
            let mut fallen: Vec<(Entity, String)> = world
                .query::<(Entity, &ItemEntityStack)>()
                .iter(world)
                .map(|(entity, stack)| (entity, stack.0.item_id().to_owned()))
                .collect();
            for (entity, _) in &fallen {
                world.despawn(*entity);
            }
            fallen.sort_by(|a, b| a.1.cmp(&b.1));
            fallen.dedup_by(|a, b| a.1 == b.1);
            let fallen: Vec<String> = fallen.into_iter().map(|(_, item)| item).collect();
            assert_eq!(fallen, expected, "doTileDrops {tile_drops}");
        }
    });
}

/// Between two chests that both face its way a chest joins the one clockwise of
/// where it faces: to the east when it faces north, as in BDS's
/// `block_surroundings.json`; the other three are Java Edition's.
#[test]
fn a_chest_between_two_chooses_the_one_clockwise() {
    with_world(GameMode::Creative, |h| {
        let sides = [
            ("north", IVec3::X),
            ("east", IVec3::Z),
            ("south", IVec3::NEG_X),
            ("west", IVec3::NEG_Z),
        ];
        for (row, (facing, chosen)) in (2..).step_by(4).zip(sides) {
            let middle = IVec3::new(5, 64 + row, 5);
            let states = [("minecraft:cardinal_direction", StateValue::Str(facing))];
            h.place(middle - chosen, "minecraft:chest", &states);
            h.place(middle + chosen, "minecraft:chest", &states);
            h.place(middle, "minecraft:chest", &states);
            let pair = h.saved(middle).pair.expect("it joins one");
            let other = middle + chosen;
            assert_eq!((pair.x, pair.z), (other.x, other.z), "{facing}");
            assert!(h.saved(middle - chosen).pair.is_none(), "{facing}");
        }
    });
}

#[test]
fn an_explosion_breaking_half_a_double_chest_unpairs_the_other() {
    with_world(GameMode::Creative, |h| {
        let far = IVec3::new(2, 64, 2);
        let near = IVec3::new(3, 64, 2);
        for pos in [far, near] {
            h.place(pos, "minecraft:chest", &[north()]);
        }
        assert!(h.saved(far).pair.is_some());
        for (pos, item) in [(far, "minecraft:diamond"), (near, "minecraft:emerald")] {
            container_mut(h.world(), pos)
                .unwrap()
                .items
                .set_item(3, stack(item, 5).into_slot())
                .unwrap();
        }
        h.open(far);
        // Strong enough for the near half, too weak to reach through it.
        explode_at(h.world(), IVec3::new(4, 64, 2), 2.0);
        assert_ne!(h.block_name(near), "minecraft:chest");
        assert_eq!(h.block_name(far), "minecraft:chest");
        let player = h.player;
        assert_eq!(
            h.world().get::<ContainerWindows>(player).unwrap().screen(),
            ScreenKind::None
        );
        assert!(h.saved(far).pair.is_none());
        assert_eq!(lying(h.world(), "minecraft:emerald"), 5);
        assert_eq!(lying(h.world(), "minecraft:diamond"), 0);
        let kept = h.saved(far);
        assert_eq!(kept.items.item(3).unwrap().count, 5);
    });
}

#[test]
fn closing_the_window_leaves_the_cursor_alone() {
    with_world(GameMode::Survival, |h| {
        let chest = IVec3::new(2, 64, 2);
        h.place(chest, "minecraft:chest", &[north()]);
        h.open(chest);
        let player = h.player;
        h.world()
            .get_mut::<PlayerUi>(player)
            .unwrap()
            .0
            .set_item(0, stack("minecraft:stick", 2).into_slot())
            .unwrap();
        h.close();
        assert!(h.main_slot(0).is_empty());
        let ui = &h.world().get::<PlayerUi>(player).unwrap().0;
        assert_eq!(ui.item(0).unwrap().count, 2);
    });
}

#[test]
fn furnaces_in_a_chunk_that_loads_later_keep_smelting() {
    with_world(GameMode::Survival, |h| {
        let world = h.world();
        let blocks = BlockRegistry::vanilla();
        let lit = blocks
            .default_state_id_by_name("minecraft:lit_furnace")
            .unwrap();
        let pos = IVec3::new(20, 64, 3);
        let mut furnace = BlockContainer::new(ContainerKind::Furnace, pos);
        furnace
            .items
            .set_item(0, stack("minecraft:raw_gold", 1).into_slot())
            .unwrap();
        furnace.furnace.lit_time = 50;
        furnace.furnace.lit_duration = 1600;
        furnace.furnace.cook_time = 5;
        let mut chunk = Chunk::new(1, 0);
        chunk.set_block(4, 64, 3, lit);
        assert!(
            chunk.set_block_entity(BlockEntity::from_bedrock_compound(furnace.encode()).unwrap())
        );
        let entity = world
            .spawn((ChunkData::new(chunk), ChunkStateFlags::default()))
            .id();
        world
            .resource_mut::<ChunkManager>()
            .insert(ChunkPosition::new(1, 0), entity);
        h.tick(1);
        let world = h.world();
        let live = container(world, pos).expect("registered when the chunk loaded");
        assert_eq!((live.furnace.lit_time, live.furnace.cook_time), (49, 6));
    });
}

/// A hopper of a chunk that was loaded and never ticked waits for no turn once the
/// chunk is gone; the others do.
#[test]
fn hoppers_of_an_unloaded_chunk_wait_for_no_turn() {
    with_world(GameMode::Survival, |h| {
        let here = IVec3::new(3, 64, 3);
        h.place(here, "minecraft:hopper", &[]);
        let there = IVec3::new(20, 64, 3);
        let hopper = BlockContainer::new(ContainerKind::Hopper, there);
        let mut chunk = Chunk::new(1, 0);
        chunk.set_block(4, 64, 3, h.state("minecraft:hopper", &[]));
        let hopper = BlockEntity::from_bedrock_compound(hopper.encode()).unwrap();
        assert!(chunk.set_block_entity(hopper));
        let world = h.world();
        let entity = world
            .spawn((ChunkData::new(chunk), ChunkStateFlags::default()))
            .id();
        world
            .resource_mut::<ChunkManager>()
            .insert(ChunkPosition::new(1, 0), entity);
        let waiting = |world: &World| {
            let ticking = &world.resource::<BlockContainers>().ticking;
            [here, there].map(|pos| ticking.contains(&pos.to_array()))
        };
        evict_unloaded(world);
        assert_eq!(waiting(world), [true, true], "both chunks are loaded");
        world
            .resource_mut::<ChunkManager>()
            .remove(&ChunkPosition::new(1, 0));
        world.despawn(entity);
        evict_unloaded(world);
        assert_eq!(waiting(world), [true, false]);
    });
}

#[test]
fn generated_loot_unpacks_once_on_first_open() {
    use crate::world::block_entity::LootTable;
    with_world(GameMode::Survival, |h| {
        let pos = IVec3::new(12, 64, 12);
        let state = h.state("minecraft:chest", &[north()]);
        let chunk = h.chunk;
        let world = h.world();
        super::super::blocks::set_block(world, pos, state, false);
        world
            .get_mut::<ChunkData>(chunk)
            .unwrap()
            .inner
            .set_block_entity(BlockEntity::generated(
                pos.to_array(),
                "Chest",
                &[],
                Some(LootTable::Bedrock(
                    "loot_tables/chests/simple_dungeon.json",
                    4242,
                )),
                None,
            ));
        h.open(pos);
        let first: Vec<String> = h
            .saved(pos)
            .items
            .items()
            .filter(|(_, stack)| !stack.is_empty())
            .map(|(slot, stack)| format!("{slot}:{}x{}", stack.item_id(), stack.count))
            .collect();
        assert!(!first.is_empty(), "the dungeon table rolled items");
        let encoded = h.saved(pos).encode();
        assert!(!encoded.0.contains_key("LootTable") && !encoded.0.contains_key("LootTableSeed"));
        h.close();
        h.open(pos);
        let second: Vec<String> = h
            .saved(pos)
            .items
            .items()
            .filter(|(_, stack)| !stack.is_empty())
            .map(|(slot, stack)| format!("{slot}:{}x{}", stack.item_id(), stack.count))
            .collect();
        assert_eq!(first, second, "reopening does not roll again");
    });
}

/// A generated chest whose roll holds an enchanted book is filled: enchanting
/// needs the item facts a container gives its table.
#[test]
fn generated_loot_enchants_its_books() {
    use crate::item::test_support::VANILLA;
    use crate::world::block_entity::LootTable;
    use rand::SeedableRng;
    const TABLE: &str = "chests/stronghold_library";
    const BOOK: &str = "minecraft:enchanted_book";
    with_world(GameMode::Survival, |h| {
        let context = crate::server::game::loot::LootContext {
            items: Some(&VANILLA),
            ..Default::default()
        };
        let table = unastar_data::loot::get(TABLE).unwrap();
        // The first seed that rolls an enchanted book; 0 stands for none, and one is
        // drawn for the chest.
        let seed = (1..200i64)
            .find(|seed| {
                let mut rng = rand::rngs::StdRng::seed_from_u64(*seed as u64);
                unastar_rules::loot::roll(unastar_data::loot::vanilla(), table, &context, &mut rng)
                    .unwrap()
                    .iter()
                    .any(|drop| !drop.enchantments.is_empty())
            })
            .unwrap();
        let pos = IVec3::new(12, 64, 12);
        let state = h.state("minecraft:chest", &[north()]);
        let chunk = h.chunk;
        let world = h.world();
        super::super::blocks::set_block(world, pos, state, false);
        world
            .get_mut::<ChunkData>(chunk)
            .unwrap()
            .inner
            .set_block_entity(BlockEntity::generated(
                pos.to_array(),
                "Chest",
                &[],
                Some(LootTable::Bedrock(
                    "loot_tables/chests/stronghold_library.json",
                    seed,
                )),
                None,
            ));
        h.open(pos);
        let saved = h.saved(pos);
        let book = saved
            .items
            .items()
            .map(|(_, stack)| stack)
            .find(|stack| stack.item_id() == BOOK)
            .expect("the rolled book is in the chest");
        assert!(!crate::item::enchant::enchantment_list(book).is_empty());
    });
}

/// `testdata/bds-container-placements.json`: BDS 1.26.51 announces a chest,
/// trapped chest, ender chest or barrel a survival player placed with
/// `BlockActorData` (its id), and a furnace, blast furnace, smoker or hopper
/// with nothing (`tools/bds-sweep/scripts/containers-flint.txt`).
#[test]
fn placed_containers_are_announced_like_bds() {
    #[derive(serde::Deserialize)]
    struct Table {
        announced: std::collections::BTreeMap<String, Option<String>>,
    }
    let table: Table =
        serde_json::from_str(include_str!("testdata/bds-container-placements.json")).unwrap();
    assert_eq!(table.announced.len(), 8);
    with_world(GameMode::Survival, move |h| {
        let mut wrong = Vec::new();
        for (index, (block, bds)) in table.announced.iter().enumerate() {
            let pos = IVec3::new(2 * index as i32, 64, 4);
            h.packets();
            h.place(pos, block, &[]);
            let ours = h.packets().into_iter().find_map(|packet| match packet {
                McpePacketData::BlockActorDataPacket(data)
                    if data.block_position.x == pos.x && data.block_position.z == pos.z =>
                {
                    let compound = BlockEntity::from_network_nbt(data.actor_data_tags)
                        .ok()?
                        .bedrock_compound()?
                        .ok()?;
                    match compound.0.get("id") {
                        Some(zuri_nbt::NBTTag::String(id)) => Some(id.0.clone()),
                        _ => Some(String::new()),
                    }
                }
                _ => None,
            });
            if ours != *bds {
                wrong.push(format!("{block}: BDS {bds:?}, ours {ours:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    });
}

/// BDS 1.26.51 announces a chest set with `/setblock ~2 ~ ~ chest` with a
/// `BlockActorData` of its client-side state (client-diff `containers-dry`
/// capture, seq 281; the bot stood at feet block (0, -60, 0)).
#[test]
fn placing_a_container_announces_the_same_client_state_as_bds() {
    const BDS: &str = include_str!("testdata/bds-setblock-chest-actor.jsonl");
    let row: serde_json::Value = serde_json::from_str(BDS.trim()).unwrap();
    let McpePacketData::BlockActorDataPacket(bds) =
        super::super::inventory::capture::decode(row["hex"].as_str().unwrap())
    else {
        panic!("BlockActorData fixture");
    };
    let compound = |nbt| {
        BlockEntity::from_network_nbt(nbt)
            .unwrap()
            .bedrock_compound()
            .unwrap()
            .unwrap()
    };
    with_world(GameMode::Survival, move |h| {
        let pos = IVec3::new(
            bds.block_position.x,
            bds.block_position.y,
            bds.block_position.z,
        );
        h.place(pos, "minecraft:chest", &[]);
        let ours = h
            .packets()
            .into_iter()
            .find_map(|packet| match packet {
                McpePacketData::BlockActorDataPacket(data) => Some(data),
                _ => None,
            })
            .expect("BlockActorData");
        assert_eq!(ours.block_position, bds.block_position);
        assert_eq!(
            compound(ours.actor_data_tags),
            compound(bds.actor_data_tags)
        );
    });
}

/// What a full queue kept from a player of a container and a crafter reaches it later as
/// their own senders tell it, without what they hold.
#[test]
fn a_full_queue_tells_nobody_what_a_container_holds() {
    use bevy_ecs::system::RunSystemOnce;
    use zuri_nbt::NBTTag;
    with_world(GameMode::Survival, |h| {
        let (chest, crafter) = (IVec3::new(3, 64, 3), IVec3::new(5, 64, 5));
        h.place(chest, "minecraft:chest", &[]);
        h.place(crafter, "minecraft:crafter", &[]);
        for pos in [chest, crafter] {
            let mut live = container_mut(h.world(), pos).unwrap();
            let diamonds = stack("minecraft:diamond", 3).into_slot();
            live.items.set_item(0, diamonds).unwrap();
            if pos == crafter {
                live.disabled_slots = 0b1_0010;
            }
            save(h.world(), pos);
        }
        let actors = |h: &mut Harness| -> Vec<(i32, NBTTag)> {
            let packets = h.packets().into_iter();
            packets
                .filter_map(|packet| match packet {
                    McpePacketData::BlockActorDataPacket(data) => Some(data),
                    _ => None,
                })
                .map(|data| {
                    let reader = crate::world::block_entity::NetworkReader;
                    let tag = NBTTag::read(&mut data.actor_data_tags.0.as_ref(), reader);
                    (data.block_position.x, tag.unwrap())
                })
                .collect()
        };
        let tell = |world: &World| {
            send_client_state(world, chest);
            super::crafter::show(world, crafter);
        };
        h.packets();
        tell(h.world());
        let live = actors(h);
        assert_eq!(live.len(), 2);

        // Their blocks are owed too: then their actors follow, asked for or not.
        for block_too in [false, true] {
            let player = h.player;
            let world = h.world();
            let session = world.get::<PlayerSession>(player).unwrap();
            let filler = || McpePacket::from(jolyne::valentine::TextPacket::default());
            while session.send(filler()) {}
            if block_too {
                for pos in [chest, crafter] {
                    let update = jolyne::valentine::UpdateBlockPacket {
                        block_position: block_pos(pos),
                        ..Default::default()
                    };
                    assert!(!session.send(update.into()));
                }
            } else {
                tell(world);
            }
            assert_eq!(actors(h), []);
            h.world()
                .run_system_once(crate::server::broadcast::send_owed_blocks)
                .unwrap();
            assert_eq!(actors(h), live, "{block_too}");
        }
    });
}

/// What a stack is, to compare slots by.
fn what(stack: &ItemStack) -> (String, u8, i32) {
    (stack.item_id().to_owned(), stack.count, stack.net_id)
}

/// A hopper that is passed over is one that would have moved nothing, whatever stands
/// above it and below or beside it.
#[test]
fn hoppers_that_are_passed_over_would_have_moved_nothing() {
    with_world(GameMode::Creative, |h| {
        use rand::SeedableRng;

        let mut rng = rand::rngs::StdRng::seed_from_u64(5);
        let kinds = [
            "minecraft:chest",
            "minecraft:hopper",
            "minecraft:furnace",
            "minecraft:brewing_stand",
            "minecraft:undyed_shulker_box",
            "minecraft:ender_chest",
            "minecraft:crafter",
            "minecraft:barrel",
            "minecraft:composter",
            "minecraft:air",
            "minecraft:stone",
        ];
        let items = [
            "minecraft:stone",
            "minecraft:coal",
            "minecraft:bucket",
            "minecraft:diamond_sword",
            "minecraft:undyed_shulker_box",
            "minecraft:potion",
            "minecraft:blaze_powder",
        ];
        let hopper = IVec3::new(4, 70, 4);
        let above = hopper + IVec3::Y;
        // By way: pushed down, pushed aside, pulled.
        let (mut passed, mut moved) = ([0; 3], [0; 3]);
        for scene in 0..1200 {
            let from_above = scene % 2 == 0;
            let sides = [IVec3::NEG_Y, IVec3::X].map(|side| hopper + side);
            for pos in sides {
                h.place(pos, "minecraft:air", &[]);
            }
            let target = sides[usize::from(!from_above)];
            let spots = [above, hopper, target];
            for pos in spots {
                let name = match pos == hopper {
                    true => "minecraft:hopper",
                    false => kinds[rng.gen_range(0..kinds.len())],
                };
                h.place(pos, "minecraft:air", &[]);
                h.place(pos, name, &[]);
                let world = h.world();
                let fill = [0.0, 0.3, 1.0][rng.gen_range(0..3)];
                let slots = command_container_slots(world, pos).map_or(0, |slots| slots.len());
                for slot in 0..slots {
                    if rng.gen_bool(fill) {
                        let one = stack(items[rng.gen_range(0..items.len())], 1);
                        let count = [1, one.max_stack_size()][rng.gen_range(0..2)];
                        command_set_container_slot(world, pos, slot, one.with_count(count));
                    }
                }
            }
            let world = h.world();
            let slots = |world: &World| {
                spots.map(|pos| {
                    let items = container(world, pos).map(|c| c.items.slots());
                    items.map(|items| items.iter().map(what).collect::<Vec<_>>())
                })
            };
            let items = container(world, hopper).unwrap().items.clone();
            let nothing = [
                pushes_nothing(world, &items, target, from_above),
                pulls_nothing(world, &items, above),
            ];
            let before = slots(world);
            let pushed = push_into(world, hopper, target, from_above);
            // Once it pushed, what it can take in is another question.
            let pulled = !pushed && pull_from(world, hopper, above, above_hopper(hopper));
            let push = usize::from(!from_above);
            for (way, did, nothing) in [(push, pushed, nothing[0]), (2, pulled, nothing[1])] {
                assert!(!(did && nothing), "{scene}: {before:?}");
                moved[way] += usize::from(did);
                passed[way] += usize::from(nothing);
            }
            if !pushed && !pulled {
                assert_eq!(slots(world), before, "{scene}");
            }
        }
        assert!(passed.iter().all(|n| *n > 100), "passed over: {passed:?}");
        assert!(moved.iter().all(|n| *n > 40), "moved: {moved:?}");
    });
}

/// A hopper beside a furnace or a brewing stand is judged by what goes in from the side:
/// fuel, and nothing that only the top takes.
#[test]
fn a_hopper_at_a_side_is_passed_over_by_what_the_side_takes() {
    with_world(GameMode::Creative, |h| {
        let hopper = IVec3::new(4, 70, 4);
        let beside = hopper + IVec3::X;
        for (block, item, slot) in [
            ("minecraft:furnace", "minecraft:coal", Some(1)),
            ("minecraft:furnace", "minecraft:cobblestone", None),
            ("minecraft:brewing_stand", "minecraft:blaze_powder", Some(4)),
            ("minecraft:brewing_stand", "minecraft:nether_wart", None),
        ] {
            for pos in [hopper, beside] {
                h.place(pos, "minecraft:air", &[]);
            }
            let east = ("facing_direction", StateValue::Int(5));
            h.place(hopper, "minecraft:hopper", &[east]);
            h.place(beside, block, &[]);
            let world = h.world();
            assert!(command_set_container_slot(world, hopper, 0, stack(item, 2)));
            assert!(load(world, beside).is_some());
            let nothing = |world: &World, from_above| {
                let items = &container(world, hopper).unwrap().items;
                pushes_nothing(world, items, beside, from_above)
            };
            let takes = slot.is_some();
            assert_eq!(nothing(world, false), !takes, "{item} into {block}");
            assert_eq!(hopper_push(world, hopper), takes, "{item} into {block}");
            let slots = |world: &World| container(world, beside).unwrap().items.clone();
            let Some(slot) = slot else {
                assert!(slots(world).slots().iter().all(ItemStack::is_empty));
                assert!(!nothing(world, true), "{block} takes {item} from above");
                continue;
            };
            assert_eq!(slots(world).item(slot).unwrap().item_id(), item);
            assert!(!nothing(world, false), "there is room for more");
            let full = stack(item, 64);
            assert!(command_set_container_slot(world, beside, slot, full));
            assert!(nothing(world, false), "{block} is full of {item}");
            assert!(!hopper_push(world, hopper));
        }
    });
}

/// A chest that is loaded but has its loot yet to roll is not passed over: a hopper that
/// reaches it rolls the loot, also one with nothing to give.
#[test]
fn a_hopper_rolls_the_loot_of_a_chest_that_is_loaded() {
    use crate::world::block_entity::LootTable;
    with_world(GameMode::Creative, |h| {
        let hopper = IVec3::new(4, 70, 4);
        let sides = [hopper - IVec3::Y, hopper + IVec3::Y];
        for chest in sides {
            for pos in sides {
                h.place(pos, "minecraft:air", &[]);
            }
            h.place(hopper, "minecraft:hopper", &[]);
            let state = h.state("minecraft:chest", &[north()]);
            let chunk = h.chunk;
            let world = h.world();
            super::super::blocks::set_block(world, chest, state, false);
            let table = LootTable::Bedrock("loot_tables/chests/simple_dungeon.json", 4242);
            let actor = BlockEntity::generated(chest.to_array(), "Chest", &[], Some(table), None);
            let mut data = world.get_mut::<ChunkData>(chunk).unwrap();
            data.inner.set_block_entity(actor);
            for pos in [hopper, chest] {
                assert!(load(world, pos).is_some());
            }
            let waits = |world: &World| container(world, chest).unwrap().has_loot_table();
            assert!(waits(world));
            assert!(settled_view(world, chest).is_none());
            let items = container(world, hopper).unwrap().items.clone();
            assert!(!pushes_nothing(world, &items, chest, true));
            assert!(!pulls_nothing(world, &items, chest));
            let under = chest.y < hopper.y;
            let moved = match under {
                true => hopper_push(world, hopper),
                false => hopper_pull(world, hopper),
            };
            assert_eq!(moved, !under, "it is empty, and takes what was rolled");
            assert!(!waits(world));
            let rolled = &container(world, chest).unwrap().items;
            assert!(rolled.slots().iter().any(|stack| !stack.is_empty()));
        }
    });
}

/// The slots seen where they lie are those of a view, of both halves of a double chest too.
/// What a view would have to make ready first is not seen.
#[test]
fn slots_are_seen_where_they_lie_as_a_view_shows_them() {
    with_world(GameMode::Creative, |h| {
        let halves = [IVec3::new(4, 70, 4), IVec3::new(5, 70, 4)];
        for (count, pos) in (1..).zip(halves) {
            h.place(pos, "minecraft:chest", &[north()]);
            let one = stack("minecraft:stone", count);
            assert!(command_set_container_slot(h.world(), pos, 3, one));
        }
        for pos in halves {
            let world = h.world();
            let (kind, copied) = view(world, pos).unwrap();
            assert_eq!(copied.size(), 54);
            let (lies, slots) = settled_view(world, pos).unwrap();
            assert_eq!(lies, kind);
            let lying: Vec<_> = slots.into_iter().flatten().map(what).collect();
            assert_eq!(lying, copied.slots().iter().map(what).collect::<Vec<_>>());
        }
        let world = h.world();
        world.resource_mut::<BlockContainers>().live.clear();
        assert!(
            settled_view(world, halves[0]).is_none(),
            "nobody read it yet"
        );
    });
}
