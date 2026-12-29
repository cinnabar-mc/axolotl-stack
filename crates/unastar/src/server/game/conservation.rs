//! Items are never doubled or lost: what players, blocks, mobs and the ground
//! hold together changes only by what the rules of the game say.
//!
//! - [`census`] counts every item there is, in units that crafting and smelting
//!   keep ([`census::worth`]).
//! - [`steps`] makes up random actions of several players, honest and hostile
//!   ones, as a list that can be a file and be played on BDS too.
//! - [`driver`] plays such a list through the server's packets and counts after
//!   every tick; [`requests`] writes its item stack requests as a client does.
//! - [`cases`] has a test for each way items were doubled or lost, by the
//!   driver's find or by reading.
//!
//! The list of cases with their results is
//! `docs/research/item-conservation-audit.md`.

mod cases;
mod census;
mod driver;
mod requests;
mod steps;

use bevy_ecs::prelude::*;
use bytes::BytesMut;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    BlockPos, InventoryTransactionPacketTransaction, ItemUseInventoryTransaction,
    ItemUseOnActorInventoryTransaction,
};
use jolyne::valentine::{
    BorrowedMcpePacket, ContainerClosePacket, FullContainerName, InventoryTransactionPacket,
    ItemStackRequestCerealSlotInfoData, ItemStackRequestCerealTakeActionData,
    ItemStackRequestPacket, ItemStackRequestPacketDataRequestData,
    ItemStackRequestPacketDataRequestDataActionsItem as Action, McpePacket, McpePacketArgs,
    McpePacketData, TypedClientNetIdstructItemStackRequestIdTagint32T0,
};
use rand::SeedableRng;
use rand::rngs::StdRng;
use requests::Offer;
use tokio::sync::mpsc::Receiver;

use super::blocks::set_block;
use super::chunk_work::ChunkOrder;
use super::explosion::ExplosionRandom;
use super::fire::FireRandom;
use super::inventory::containers::Store;
use super::random_ticks::RandomTickRandom;
use super::{GameServer, PlayerSpawnData, ServerConfig};
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::entity::components::{
    ArmourInventory, ContainerWindows, DroppedItem, FallingBlock, GameMode, HeldSlot, Inventory,
    MainInventory, OffhandSlot, PlayerUi, RuntimeId, ScreenKind,
};
use crate::entity::mob::interaction::naming::CustomName;
use crate::entity::mob::leash::Leashed;
use crate::entity::mob::persistence::{encode_for_tests, restore_mob, unload_mob};
use crate::entity::player_life::Dead;
use crate::entity::player_life::respawn::{PlayerSpawnPoint, WorldSpawn, standing_in};
use crate::entity::riding::{Riders, Riding};
use crate::entity::systems::BlockSource;
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::item::ItemStack;
use crate::registry::BlockRegistry;
use crate::storage::PlayerData;
use crate::world::chunk::Chunk;
use crate::world::ecs::{ChunkData, ChunkManager, ChunkPosition, ChunkStateFlags, ChunkViewers};
use crate::world::rules::GameRules;
use crate::world::weather::cycle::WeatherRandom;
use jolyne::valentine::EnumsContainerEnumName as Name;
use steps::{GROUND, INSIDE, WALL};

/// Where players start and come back to life.
const START: IVec3 = IVec3::new(7, GROUND, 7);

/// One player's place: its entity while it is online, its record while not.
struct Seat {
    session: u64,
    player: Option<Entity>,
    record: Option<PlayerData>,
    outbound: Option<Receiver<McpePacket>>,
    next_request: i32,
    /// What the trader whose screen opened last sells.
    offers: Vec<Offer>,
}

impl Seat {
    fn name(&self) -> String {
        format!("Player{}", self.session)
    }

    fn xuid(&self) -> String {
        xuid(self.session)
    }

    fn uuid(&self) -> uuid::Uuid {
        uuid::Uuid::from_u128(u128::from(self.session))
    }
}

/// Every random source the room can reach starts from `seed`, so that a failure
/// comes back. (The unique ids of saved mobs are random on purpose; nothing
/// depends on them.)
fn seed_everything(world: &mut World, seed: u64) {
    let random = || StdRng::seed_from_u64(seed);
    world.insert_resource(EntityRandom::seeded(seed));
    world.insert_resource(ExplosionRandom::seeded(seed));
    world.insert_resource(RandomTickRandom(random()));
    world.insert_resource(FireRandom(random()));
    world.insert_resource(ChunkOrder::seeded(seed));
    world.insert_resource(WeatherRandom(random()));
}

/// The account a session proves, by which it is an operator.
fn xuid(session: u64) -> String {
    format!("253540000000000{session}")
}

/// A walled room in one chunk with some survival players in it.
struct Room {
    server: GameServer,
    seats: Vec<Seat>,
    chunk: Entity,
}

/// Run `test` with a [`Room`] for `players` on a thread with a large stack (the
/// server's join packets need it in debug builds).
fn in_room(players: u64, seed: u64, test: impl FnOnce(&mut Room) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let _guard = runtime.enter();
            test(&mut Room::new(players, seed));
        })
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

fn state(name: &str) -> u32 {
    BlockRegistry::vanilla()
        .default_state_id_by_name(name)
        .expect(name)
}

impl Room {
    fn new(players: u64, seed: u64) -> Self {
        let mut config = crate::world::WorldConfig::void_spawn_platform(1);
        config.generation_threads = 1;
        let mut server = GameServer::with_config(ServerConfig {
            default_gamemode: GameMode::Survival,
            world: config,
            // Their steps have commands among them.
            operators: (1..=players).map(xuid).collect(),
            ..ServerConfig::default()
        });
        let world = server.ecs.world_mut();
        let bedrock = state("minecraft:bedrock");
        let mut column = Chunk::new(0, 0);
        for x in 0..16 {
            for z in 0..16 {
                column.set_block(x, (GROUND - 1) as i16, z, bedrock);
                if INSIDE.contains(&i32::from(x)) && INSIDE.contains(&i32::from(z)) {
                    continue;
                }
                for y in WALL {
                    column.set_block(x, y as i16, z, bedrock);
                }
            }
        }
        // Nothing decides this for a chunk without a position of its own.
        let mut ticking = ChunkStateFlags::default();
        ticking.set_ticking(true);
        let chunk = world
            .spawn((ChunkData::new(column), ticking, ChunkViewers::default()))
            .id();
        world
            .resource_mut::<ChunkManager>()
            .insert(ChunkPosition::new(0, 0), chunk);
        seed_everything(world, seed);
        world.insert_resource(WorldSpawn(standing_in(START)));
        world.resource_mut::<GameRules>().do_mob_spawning = false;
        let seats = (1..=players)
            .map(|session| Seat {
                session,
                player: None,
                record: None,
                outbound: None,
                next_request: -1,
                offers: Vec::new(),
            })
            .collect();
        let mut room = Self {
            server,
            seats,
            chunk,
        };
        for seat in 0..room.seats.len() {
            room.join(seat);
        }
        for _ in 0..3 {
            room.tick();
        }
        room
    }

    fn world(&mut self) -> &mut World {
        self.server.ecs.world_mut()
    }

    /// The player of `seat`, who is online.
    fn player(&self, seat: usize) -> Entity {
        self.seats[seat].player.expect("online")
    }

    /// The player of `seat` joins with the record its last leave wrote.
    fn join(&mut self, seat: usize) {
        let (tx, rx) = tokio::sync::mpsc::channel(1 << 14);
        let seat = &mut self.seats[seat];
        let first = seat.record.is_none();
        let player = self
            .server
            .spawn_player(PlayerSpawnData {
                session_id: seat.session,
                display_name: seat.name(),
                xuid: Some(seat.xuid()),
                uuid: Some(seat.uuid().to_string()),
                runtime_id: seat.session as i64,
                position: standing_in(START),
                saved_data: seat.record.take(),
                outbound_tx: tx,
                chunk_radius: 0,
            })
            .expect("a record the server wrote can be read");
        if first {
            // The offers of the enchanting table; later its record has them.
            self.server.set_enchanting_seed(player, seat.session as u32);
        }
        seat.player = Some(player);
        seat.outbound = Some(rx);
        self.server
            .ecs
            .world_mut()
            .entity_mut(player)
            .insert(PlayerSpawnPoint::at(standing_in(START)));
    }

    /// The player of `seat` leaves the way the tick loop lets it: saved, then
    /// despawned.
    fn leave(&mut self, seat: usize) {
        let player = self.player(seat);
        let (_, record) = super::player_record(self.server.ecs.world(), player).expect("a player");
        let seat = &mut self.seats[seat];
        seat.record = Some(record);
        seat.player = None;
        seat.outbound = None;
        self.server.despawn_player(seat.session);
    }

    /// One server tick, then what the plugin manager does with its events when
    /// no plugin objects: blocks break and are placed.
    fn tick(&mut self) {
        crate::server::game::test_support::end_turns(&mut self.server);
        self.server.tick();
        let world = self.server.ecs.world_mut();
        let events = world.resource_mut::<EventBuffer>().drain();
        for event in events {
            if matches!(
                event,
                ServerEvent::BlockBreak { .. } | ServerEvent::BlockPlace { .. }
            ) {
                super::commit_block_event(world, &event);
            }
        }
        for seat in &mut self.seats {
            if let Some(outbound) = &mut seat.outbound {
                while let Ok(packet) = outbound.try_recv() {
                    if let McpePacketData::UpdateTradePacket(trade) = &packet.data {
                        seat.offers = requests::offers(&trade.data.0);
                    }
                }
            }
        }
    }

    /// Hand the server a packet of the client in `seat`, encoded and decoded as
    /// the network task does.
    fn send(&mut self, seat: usize, packet: impl Into<McpePacket>) {
        let packet: McpePacket = packet.into();
        let mut buf = BytesMut::new();
        packet.data.encode_inner(&mut buf, 0, 0).unwrap();
        let borrowed = BorrowedMcpePacket::decode_inner(&mut buf.freeze()).unwrap();
        let session = self.seats[seat].session;
        self.server.route_packet(session, McpePacketArgs, borrowed);
    }

    /// Put `state` at `pos` and give it its container, as a placement does.
    fn build(&mut self, pos: IVec3, state: u32) {
        let world = self.world();
        set_block(world, pos, state, false);
        super::containers::placed(world, pos, None);
    }

    fn block(&mut self, pos: IVec3) -> u32 {
        self.world().block_at(pos).expect("inside the room")
    }

    /// What was saved of the room loads into a server that knows nothing of it:
    /// the blocks with what they hold, the mobs, and what lies on the ground or
    /// falls. (Mobs that somebody rides or leads stay as they are: those would
    /// have to be loaded with them.)
    fn reload(&mut self) {
        self.reload_actors();
        let chunk = self.chunk;
        let world = self.world();
        let data = world
            .entity_mut(chunk)
            .take::<ChunkData>()
            .expect("the room");
        world.insert_resource(super::containers::BlockContainers::default());
        world.insert_resource(super::jukebox::Jukeboxes::default());
        world.entity_mut(chunk).insert(data);
    }

    fn reload_actors(&mut self) {
        type Alone = (
            Or<(With<CustomName>, With<DroppedItem>, With<FallingBlock>)>,
            Without<Dead>,
            Without<Riders>,
            Without<Riding>,
            Without<Leashed>,
        );
        let world = self.world();
        let mut actors = world.query_filtered::<Entity, Alone>();
        let actors: Vec<Entity> = actors.iter(world).collect();
        for actor in actors {
            let record = encode_for_tests(world, actor);
            unload_mob(world, actor);
            restore_mob(world, &record).expect("an actor the server wrote can be read");
        }
    }

    fn stack(&mut self, item: &str, count: u8) -> ItemStack {
        super::world_stack(self.world(), item, count).expect(item)
    }

    /// Put `stack` into main-inventory `slot`.
    fn give(&mut self, seat: usize, slot: usize, stack: ItemStack) {
        let player = self.player(seat);
        let mut main = self.world().get_mut::<MainInventory>(player).unwrap();
        main.0.set_item(slot, stack).unwrap();
    }

    fn hold(&mut self, seat: usize, slot: u8) {
        let player = self.player(seat);
        self.world().get_mut::<HeldSlot>(player).unwrap().0 = slot;
    }

    /// Stand the player of `seat` on the floor at `cell`.
    fn stand(&mut self, seat: usize, cell: IVec3) {
        let player = self.player(seat);
        let feet = standing_in(cell) - DVec3::Y * PLAYER_EYE_HEIGHT;
        let cause = super::item_use::TeleportCause::Dismount;
        super::item_use::teleport(self.world(), player, feet, cause);
    }

    fn held(&mut self, seat: usize) -> (u8, ItemStack) {
        let player = self.player(seat);
        let world = self.world();
        let slot = world.get::<HeldSlot>(player).unwrap().0;
        let main = &world.get::<MainInventory>(player).unwrap().0;
        (slot, main.item(usize::from(slot)).unwrap().clone())
    }

    /// Click `face` of the block at `pos` with what the player holds.
    fn click(&mut self, seat: usize, pos: IVec3, face: u8) {
        let (slot, held) = self.held(seat);
        let ids = super::types::block_network_ids(self.world());
        let click = ItemUseInventoryTransaction {
            position: BlockPos {
                x: pos.x,
                y: pos.y,
                z: pos.z,
            },
            face,
            slot: i32::from(slot),
            item: super::inventory::wire_item(&held, ids).unwrap_or_default(),
            // The middle of a side: where a shelf's front is clicked matters.
            click_position: if face < 2 {
                Default::default()
            } else {
                jolyne::valentine::Vec3 {
                    x: 0.5,
                    y: 0.5,
                    z: 0.5,
                }
            },
            ..Default::default()
        };
        self.transact(
            seat,
            InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(Box::new(click)),
        );
    }

    fn transact(&mut self, seat: usize, transaction: InventoryTransactionPacketTransaction) {
        let packet = InventoryTransactionPacket {
            transaction,
            ..Default::default()
        };
        self.send(seat, packet);
    }

    /// Use (or hit) `mob` with what the player holds.
    fn touch(
        &mut self,
        seat: usize,
        mob: Entity,
        action_type: jolyne::valentine::types::EnumsItemUseOnActorInventoryTransactionActionType,
    ) {
        let (slot, stack) = self.held(seat);
        let Some(id) = self.world().get::<RuntimeId>(mob).map(|id| id.0) else {
            return;
        };
        let mut use_on = ItemUseOnActorInventoryTransaction {
            runtime_id: jolyne::valentine::ActorRuntimeId {
                actor_runtime_id: id as u64,
            },
            action_type,
            slot: i32::from(slot),
            ..Default::default()
        };
        // A hit that names another item than the held one does nothing.
        use_on.item.id = stack.item().map_or(0, |item| item.network_id() as i16);
        self.transact(
            seat,
            InventoryTransactionPacketTransaction::ItemUseOnActorInventoryTransaction(use_on),
        );
    }

    fn close(&mut self, seat: usize) {
        self.send(seat, ContainerClosePacket::default());
    }

    fn screen(&mut self, seat: usize) -> ScreenKind {
        let player = self.player(seat);
        let windows = self.world().get::<ContainerWindows>(player).unwrap();
        windows.screen()
    }

    /// Send `actions` as one request each builds from the request's ID.
    fn request(&mut self, seat: usize, strings: &[&str], actions: impl FnOnce(i32) -> Vec<Action>) {
        let id = self.seats[seat].next_request;
        self.seats[seat].next_request -= 2;
        let request = ItemStackRequestPacketDataRequestData {
            client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id },
            actions: actions(id),
            strings_to_filter: strings.iter().map(|text| (*text).into()).collect(),
            ..Default::default()
        };
        let packet = ItemStackRequestPacket {
            requests: vec![request],
        };
        self.send(seat, packet);
    }

    /// Every slot the open screen of `seat` lets a request name, with what the
    /// server has in it.
    fn slots(&mut self, seat: usize) -> Vec<Slot> {
        let screen = self.screen(seat);
        let player = self.player(seat);
        let world = self.world();
        let block: Option<Inventory> = match screen {
            ScreenKind::Block(block) => super::containers::window_slots(world, player, block),
            _ => None,
        };
        let main = &world.get::<MainInventory>(player).unwrap().0;
        let armour = world.get::<ArmourInventory>(player).unwrap();
        let offhand = &world.get::<OffhandSlot>(player).unwrap().0;
        let ui = &world.get::<PlayerUi>(player).unwrap().0;
        let mut slots = Vec::new();
        for (_, name) in CONTAINERS {
            let Some(rule) = screen.rule(name) else {
                continue;
            };
            for slot in rule.first..rule.first + rule.len {
                let Some(Some(index)) = rule.index(slot) else {
                    continue;
                };
                let stack = match rule.store {
                    Store::Main => main.item(index),
                    Store::Armor => armour.slot(index),
                    Store::Offhand => Some(offhand),
                    Store::Ui => ui.item(index),
                    Store::Block => block.as_ref().and_then(|block| block.item(index)),
                    Store::Left | Store::Bundle(_) => None,
                };
                slots.push(Slot {
                    name,
                    bundle: None,
                    slot,
                    stack: stack.cloned().unwrap_or_default(),
                });
            }
        }
        let ids = world.get::<super::RequestIdAssignments>(player).unwrap();
        let mut inside = Vec::new();
        let names = [Name::HotbarContainer, Name::InventoryContainer];
        // The main slots have a name for all of them too.
        for slot in slots.iter().filter(|slot| !names.contains(&slot.name)) {
            let bundled = ids.bundles.inside(&slot.stack).unwrap_or_default();
            inside.extend(bundled.iter().zip(0..).map(|(stack, number)| Slot {
                name: Name::DynamicContainer,
                bundle: Some(slot.stack.net_id),
                slot: number,
                stack: stack.clone(),
            }));
        }
        slots.extend(inside);
        slots
    }
}

/// The containers the room's screens have, by their names in a list of steps.
const CONTAINERS: [(&str, Name); 21] = [
    ("inv", MAIN),
    ("hotbar", Name::HotbarContainer),
    ("inventory", Name::InventoryContainer),
    ("cursor", Name::CursorContainer),
    ("armor", Name::ArmorContainer),
    ("offhand", Name::OffhandContainer),
    ("grid", Name::CraftingInputContainer),
    ("chest", Name::LevelEntityContainer),
    ("barrel", Name::BarrelContainer),
    ("shulker", Name::ShulkerBoxContainer),
    ("furnace-input", Name::FurnaceIngredientContainer),
    ("furnace-fuel", Name::FurnaceFuelContainer),
    ("furnace-output", Name::FurnaceResultContainer),
    ("anvil", Name::AnvilInputContainer),
    ("anvil-more", Name::AnvilMaterialContainer),
    ("grindstone", Name::GrindstoneInputContainer),
    ("grindstone-more", Name::GrindstoneAdditionalContainer),
    ("enchanting", Name::EnchantingInputContainer),
    ("lapis", Name::EnchantingMaterialContainer),
    ("beacon", Name::BeaconPaymentContainer),
    // The first bundle the screen shows; `bundle2` is the second, and so on.
    ("bundle", Name::DynamicContainer),
];
/// The player's hotbar and inventory in one.
const MAIN: Name = Name::CombinedHotbarAndInventoryContainer;

/// A slot as a request names it.
#[derive(Clone)]
struct Slot {
    name: Name,
    /// The bundle it is in.
    bundle: Option<i32>,
    slot: u8,
    stack: ItemStack,
}

impl Slot {
    /// The slot under the stack ID the server gave what is in it.
    fn info(&self) -> ItemStackRequestCerealSlotInfoData {
        bundled(self.bundle, slot(self.name, self.slot, self.stack.net_id))
    }
}

/// `info` as a slot in the bundle with the stack ID `bundle`.
fn bundled(
    bundle: Option<i32>,
    mut info: ItemStackRequestCerealSlotInfoData,
) -> ItemStackRequestCerealSlotInfoData {
    info.fullcontainername.dynamic_id = bundle.map(|id| id as u32);
    info
}

fn slot(container_name: Name, slot: u8, net_id_variant: i32) -> ItemStackRequestCerealSlotInfoData {
    ItemStackRequestCerealSlotInfoData {
        fullcontainername: FullContainerName {
            container_name,
            dynamic_id: None,
        },
        slot,
        net_id_variant,
    }
}

fn take(
    amount: u8,
    source: ItemStackRequestCerealSlotInfoData,
    destination: ItemStackRequestCerealSlotInfoData,
) -> Action {
    Action::TakeActionData(ItemStackRequestCerealTakeActionData {
        amount,
        source,
        destination,
        ..Default::default()
    })
}
