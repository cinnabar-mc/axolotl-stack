//! Loose actors and the save passes: whatever is thrown, picked up, shot or
//! merged while a pass runs, a chunk unloads or the server stops, storage has
//! every item once.

use zuri_nbt::encoding::LittleEndian;
use zuri_nbt::tag;

use super::*;
use crate::block_entity::item_to_nbt;
use crate::entity::components::{
    DespawnTimer, DroppedItem, ItemEntityStack, MainInventory, Velocity,
};
use crate::entity::mob::persistence::loose::kept::KeptRecord;
use crate::entity::spawn_item_drop;
use crate::item::ItemStack;
use crate::server::connect::player_data;
use crate::server::game::roster::AccountLease;
use crate::server::game::{PlayerSpawnData, block_actors, world_stack};
use crate::world::ecs::ChunkData;

const DIAMOND: &str = "minecraft:diamond";

fn field<'a>(record: &'a NBTTag, name: &str) -> Option<&'a NBTTag> {
    match record {
        NBTTag::Compound(fields) => fields.0.get(name),
        _ => None,
    }
}

/// The diamonds in an item compound: their count and damage.
fn diamonds_of(item: &NBTTag) -> Option<(u8, i16)> {
    match (
        field(item, "Name"),
        field(item, "Count"),
        field(item, "Damage"),
    ) {
        (Some(NBTTag::String(name)), Some(NBTTag::Byte(count)), Some(NBTTag::Short(damage)))
            if name.0 == DIAMOND =>
        {
            Some((count.0, damage.0))
        }
        _ => None,
    }
}

/// The diamonds a stored actor's record holds as an item.
fn diamonds_in(actor: &StoredActor) -> Option<(u8, i16)> {
    let mut nbt = actor.nbt.as_slice();
    let record = NBTTag::read(&mut nbt, LittleEndian).unwrap();
    diamonds_of(field(&record, "Item")?)
}

/// The diamonds in the block actors of a chunk.
fn diamonds_in_blocks(chunk: &Chunk) -> Vec<(u8, i16)> {
    let mut found = Vec::new();
    for actor in chunk.block_entities() {
        let Some(Ok(compound)) = actor.bedrock_compound() else {
            continue;
        };
        if let Some(NBTTag::List(items)) = compound.0.get("Items") {
            found.extend(items.0.iter().filter_map(diamonds_of));
        }
    }
    found
}

/// Fills or empties the block actor at `at`, as a container is saved.
fn put_into_block(world: &mut World, at: IVec3, stack: Option<&ItemStack>) {
    let items = stack.map(|stack| NBTTag::Compound(item_to_nbt(stack)));
    let chest = tag::Compound::builder()
        .with_string("id", "Chest")
        .with_int("x", at.x)
        .with_int("y", at.y)
        .with_int("z", at.z)
        .with_list("Items", tag::List(items.into_iter().collect()))
        .build();
    block_actors::write(world, at, chest).expect("a loaded chunk");
}

/// The diamonds stored on the ground and in the blocks of `chunks`, each actor
/// once however many chunks list it: count and damage of each stack.
fn stored_in_chunks(store: &TestWorld, chunks: &[(i32, i32)]) -> Vec<(u8, i16)> {
    let on_ground: HashMap<i64, StoredActor> = chunks
        .iter()
        .flat_map(|&chunk| store.actors(chunk))
        .map(|actor| (actor.unique_id, actor))
        .collect();
    let mut found: Vec<(u8, i16)> = on_ground.values().filter_map(diamonds_in).collect();
    let stored = store.stored.lock();
    for chunk in chunks {
        if let Some((chunk, _)) = stored.chunks.get(chunk) {
            found.extend(diamonds_in_blocks(chunk));
        }
    }
    found
}

/// The diamonds stored in `chunks` ([`stored_in_chunks`]) and with the player.
fn stored_diamonds(
    store: &TestWorld,
    players: &TestPlayers,
    chunks: &[(i32, i32)],
) -> Vec<(u8, i16)> {
    let mut found = stored_in_chunks(store, chunks);
    if let Some(record) = players.records.lock().get(&player_uuid()) {
        let held = record.inventory.iter();
        let held = held.filter(|stack| stack.item_id == DIAMOND && stack.count > 0);
        found.extend(held.map(|stack| (stack.count, stack.damage)));
    }
    found
}

fn diamonds(world: &World, count: u8, damage: i16) -> ItemStack {
    world_stack(world, DIAMOND, count)
        .unwrap()
        .with_damage(damage)
}

/// Puts `stack` into the world at rest, as something dropped it there.
fn drop_at(world: &mut World, at: DVec3, stack: ItemStack) -> Entity {
    let item = spawn_item_drop(world, at, stack, None).unwrap();
    world.get_mut::<Velocity>(item).unwrap().0 = DVec3::ZERO;
    item
}

/// The dropped items in the world.
fn on_ground(world: &mut World) -> Vec<(Entity, ItemStack)> {
    let mut items = world.query_filtered::<(Entity, &ItemEntityStack), With<DroppedItem>>();
    items
        .iter(world)
        .map(|(item, stack)| (item, stack.0.clone()))
        .collect()
}

fn hold(world: &mut World, player: Entity, slot: usize, stack: ItemStack) {
    let mut inventory = world.get_mut::<MainInventory>(player).unwrap();
    inventory.0.set_item(slot, stack).unwrap();
}

/// A server with a player and its stores.
async fn with_player() -> (Live, Arc<TestWorld>, Arc<TestPlayers>, Entity) {
    let store = Arc::new(TestWorld::default());
    let players = Arc::new(TestPlayers::default());
    let mut live = Live::new(store.clone());
    live.world()
        .insert_resource(PlayerProviderResource(players.clone()));
    live.load_chunk(0, 0);
    let player = live.join().await;
    live.autosave().saves_per_tick = 1;
    (live, store, players, player)
}

/// Where the diamonds are before and after a change in the middle of a pass.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Diamonds {
    /// All five with the player.
    Held,
    /// All five in one stack on the ground.
    Dropped,
    /// Two with the player, three on the ground: one took some of a stack.
    Shared,
    /// Two stacks on the ground, which merge into one.
    Apart,
}

impl Diamonds {
    fn arrange(self, live: &mut Live, player: Entity) {
        let world = live.world();
        let (held, stacks): (u8, &[u8]) = match self {
            Self::Held => (5, &[]),
            Self::Dropped => (0, &[5]),
            Self::Shared => (2, &[3]),
            Self::Apart => (0, &[2, 3]),
        };
        let held = match held {
            0 => ItemStack::empty(),
            count => diamonds(world, count, 0),
        };
        hold(world, player, 0, held);
        // As pickup and merging do it: a stack that stays is the same actor,
        // the others leave the world.
        let mut lying = on_ground(world).into_iter();
        for &count in stacks {
            match lying.next() {
                Some((item, stack)) if stack.count != count => {
                    world.get_mut::<ItemEntityStack>(item).unwrap().0.count = count;
                }
                Some(_) => {}
                None => {
                    // Too far apart to merge by themselves, away from the player.
                    let at = middle((0, 0)) + DVec3::X * f64::from(count);
                    let stack = diamonds(world, count, 0);
                    drop_at(world, at, stack);
                }
            }
        }
        for (item, _) in lying {
            world.despawn(item);
        }
    }
}

/// Players are copied some ticks after the chunks. Whatever is thrown, picked up
/// in part or as a whole, or merged at any tick of a pass, also the one that
/// copies the players, is stored once.
#[test]
fn an_item_thrown_or_picked_up_during_a_pass_is_stored_once() {
    use Diamonds::{Apart, Dropped, Held, Shared};
    on_big_stack(|| async {
        let (mut live, store, players, player) = with_player().await;
        for (before, after) in [
            (Held, Dropped),
            (Dropped, Held),
            (Dropped, Shared),
            (Shared, Dropped),
            (Apart, Dropped),
            (Apart, Held),
        ] {
            at_every_tick_of_a_pass(
                &mut live,
                |live| before.arrange(live, player),
                |live| after.arrange(live, player),
                |_, ticks| {
                    let stored = stored_diamonds(&store, &players, &[(0, 0)]);
                    let count: u8 = stored.iter().map(|(count, _)| count).sum();
                    assert_eq!(
                        count, 5,
                        "{before:?} to {after:?} after {ticks}: {stored:?}"
                    );
                },
            )
            .await;
        }
    });
}

/// The write of an unloading chunk has no players in it. A chunk with something
/// the player just threw or took waits for the pass that has both.
#[test]
fn a_chunk_with_a_thrown_item_unloads_after_the_next_pass() {
    use Diamonds::{Dropped, Held};
    on_big_stack(|| async {
        let (mut live, store, players, player) = with_player().await;
        let chunk = live.load_chunk(0, 0);
        for (before, after) in [(Held, Dropped), (Dropped, Held)] {
            before.arrange(&mut live, player);
            only_autosave(live.world());
            after.arrange(&mut live, player);
            live.expire(chunk);
            for _ in 0..20 {
                process_chunk_unloads(live.world());
            }
            live.world().resource_mut::<ColumnLoads>().wait_for_saves();
            assert!(live.world().get_entity(chunk).is_ok(), "it waits");
            // What a crash now would leave.
            let stored = stored_diamonds(&store, &players, &[(0, 0)]);
            assert_eq!(stored, [(5, 0)], "{before:?} to {after:?}");
            live.world()
                .entity_mut(chunk)
                .remove::<ChunkPendingUnload>();
        }
        only_autosave(live.world());
        live.unload(chunk);
        live.world().resource_mut::<ColumnLoads>().wait_for_saves();
        assert_eq!(stored_diamonds(&store, &players, &[(0, 0)]), [(5, 0)]);
    });
}

/// A farm leaves a pile of items. They are encoded over several ticks before
/// their chunk is copied, and lying there is no reason to write it again: only
/// now and then for their age.
#[test]
fn a_pile_of_items_is_saved_bit_by_bit_and_then_left_alone() {
    on_big_stack(|| async {
        const ITEMS: i16 = 1000;
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        live.load_chunk(0, 0);
        for damage in 0..ITEMS {
            let stack = diamonds(live.world(), 1, damage);
            drop_at(live.world(), middle((0, 0)), stack);
        }
        let encoded = |live: &mut Live| {
            let mut kept = live.world().query::<&KeptRecord>();
            kept.iter(live.world()).count()
        };
        let mut before = 0;
        live.autosave().wait = Some(0);
        let started = Instant::now();
        while before < ITEMS as usize {
            tick(live.world());
            let now = encoded(&mut live);
            assert!(now - before <= MAX_ENCODED, "{before} to {now}");
            before = now;
            assert!(started.elapsed() < DEADLINE, "they are never encoded");
        }
        finish_only_autosave(&mut live);
        assert_eq!(store.actors((0, 0)).len(), ITEMS as usize);

        let age = |store: &TestWorld| {
            let actor = store.actors((0, 0)).remove(0);
            let record = NBTTag::read(&mut actor.nbt.as_slice(), LittleEndian).unwrap();
            field(&record, "Age").cloned()
        };
        let writes = store.started();
        let first = age(&store);
        while live.autosave().passes < PASSES_PER_AGE {
            assert_eq!(store.started(), writes, "pass {}", live.autosave().passes);
            assert_eq!(age(&store), first);
            let mut timers = live.world().query::<&mut DespawnTimer>();
            for mut timer in timers.iter_mut(live.world()) {
                timer.ticks_remaining -= 100;
            }
            only_autosave(live.world());
        }
        assert_eq!(store.started(), writes + 1);
        assert_ne!(age(&store), first);
    });
}

/// Without an interval no pass would come, so the chunk asks for one.
#[test]
fn without_an_interval_a_chunk_that_waits_asks_for_a_pass() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        live.autosave().interval = None;
        live.autosave().wait = None;
        let chunk = live.load_chunk(0, 0);
        let stack = diamonds(live.world(), 1, 0);
        drop_at(live.world(), middle((0, 0)), stack);
        live.expire(chunk);
        live.tick_until("the chunk unloads", |live| {
            live.world().get_entity(chunk).is_err()
        })
        .await;
        assert_eq!(store.actors((0, 0)).len(), 1);
        live.finish_pass().await;
        assert_eq!(live.autosave().wait, None);
    });
}

/// What dropped because something burned or grew may be gone again before a save
/// copied it, with the player who took it. Its chunk still tells.
#[test]
fn a_chunk_something_dropped_in_waits_for_the_pass_without_it() {
    on_big_stack(|| async {
        let mut live = Live::new(Arc::new(TestWorld::default()));
        let chunk = live.load_chunk(0, 0);
        only_autosave(live.world());
        live.grow(1, "minecraft:diamond_block");
        let waits = |live: &mut Live| !wait_for_pass(live.world(), &[chunk]).is_empty();
        assert!(!waits(&mut live), "nobody has anything to do with that");
        let stack = diamonds(live.world(), 1, 0);
        let item = by_itself_drop(live.world(), stack);
        live.world().despawn(item);
        assert!(waits(&mut live));
        only_autosave(live.world());
        assert!(!waits(&mut live));
    });
}

fn by_itself_drop(world: &mut World, stack: ItemStack) -> Entity {
    let mut item = None;
    by_itself(world, |world| {
        item = Some(drop_at(world, middle((0, 0)), stack));
    });
    item.unwrap()
}

/// Where the player with the diamonds is.
enum Seat {
    Playing(Entity),
    /// Its connection has the account and read its record. The game does not
    /// know of it yet.
    Joining(AccountLease, Box<Option<PlayerData>>),
    Gone,
}

/// Where a diamond is in the world.
#[derive(Debug, Clone, Copy)]
enum Place {
    Held,
    Ground(Entity),
    Block(IVec3),
}

/// Diamonds told apart by their damage, held by a player, lying about or in
/// blocks on a few chunks, and when each last moved.
struct Hoard {
    live: Live,
    store: Arc<TestWorld>,
    players: Arc<TestPlayers>,
    seat: Seat,
    session: SessionId,
    random: StdRng,
    /// Steps so far.
    now: u64,
    /// When each diamond last went from the player into the world or back.
    exchanged: BTreeMap<i16, u64>,
    /// When each last went into another chunk on the ground.
    drifted: BTreeMap<i16, u64>,
    /// When the pass under way began, unless a write of it failed.
    pass: Option<u64>,
    /// When the last pass that saved everything began.
    saved: Option<u64>,
}

impl Hoard {
    /// Far from the player, whose view loads chunks by itself.
    const CHUNKS: [(i32, i32); 3] = [(40, 0), (41, 0), (40, 1)];
    const DIAMONDS: i16 = 8;

    async fn new(seed: u64) -> Self {
        let store = Arc::new(TestWorld::default());
        let all = || (0..Self::DIAMONDS).map(|damage| (damage, 0)).collect();
        let mut hoard = Self {
            live: Live::new(store.clone()),
            store,
            players: Arc::new(TestPlayers::default()),
            seat: Seat::Gone,
            session: 0,
            random: StdRng::seed_from_u64(seed),
            now: 0,
            exchanged: all(),
            drifted: all(),
            pass: None,
            saved: None,
        };
        hoard.start().await;
        for damage in 0..Self::DIAMONDS {
            hoard.put(damage, Place::Held);
        }
        hoard
    }

    /// Another server on what the last one left in storage, with the player and
    /// every chunk in it.
    async fn start(&mut self) {
        self.seat = Seat::Gone;
        self.live = Live::new(self.store.clone());
        self.live
            .world()
            .insert_resource(PlayerProviderResource(self.players.clone()));
        self.live.autosave().saves_per_tick = 1;
        self.live.load_chunk(0, 0);
        self.connect().await;
        self.enter();
        for (x, z) in Self::CHUNKS {
            self.live.load_chunk(x, z);
        }
        self.pass = None;
    }

    /// The account logs in, as `accept_join_sequence` lets it.
    async fn connect(&mut self) {
        self.session += 1;
        let roster = self.live.world().resource::<OnlineRoster>().clone();
        let lease = roster.lease(self.session, player_uuid());
        let lease = lease.expect("no other session has the account");
        let record = self.record(&lease).await;
        self.seat = Seat::Joining(lease, Box::new(record));
    }

    async fn record(&self, lease: &AccountLease) -> Option<PlayerData> {
        let left = lease.left_behind();
        player_data(left.as_deref(), Some(&*self.players), player_uuid())
            .await
            .expect("a whole record")
    }

    /// The game loop spawns the player that logged in.
    fn enter(&mut self) {
        let Seat::Joining(lease, saved_data) = std::mem::replace(&mut self.seat, Seat::Gone) else {
            panic!("nobody logged in");
        };
        let (outbound_tx, outbound) = crate::network::outbound::channel(4096);
        self.live.outbound.push(outbound);
        let player = self.live.server.spawn_player(PlayerSpawnData {
            session_id: self.session,
            display_name: "hoarder".into(),
            xuid: None,
            uuid: Some(player_uuid().to_string()),
            runtime_id: self.session as i64,
            position: DVec3::new(0.5, 17.7, 0.5),
            outbound_tx,
            saved_data: *saved_data,
            chunk_radius: 0,
        });
        lease.keep();
        self.seat = Seat::Playing(player.expect("the player joins"));
    }

    fn loaded(&mut self, loaded: bool) -> Vec<(i32, i32)> {
        let manager = self.live.world().resource::<ChunkManager>();
        let mut chunks = Self::CHUNKS.to_vec();
        chunks.retain(|&(x, z)| manager.contains_coords(x, z) == loaded);
        chunks
    }

    /// Each diamond has a block of its own in every chunk.
    fn block_of((x, z): (i32, i32), damage: i16) -> IVec3 {
        IVec3::new(x * 16 + i32::from(damage), 30, z * 16)
    }

    /// The diamonds in the world and what the player has in it.
    fn places(&mut self) -> Vec<(i16, Place)> {
        let mut places = Vec::new();
        if let Seat::Playing(player) = self.seat {
            let inventory = self.live.world().get::<MainInventory>(player).unwrap();
            let stacks = inventory.0.slots().iter();
            let diamonds = stacks.filter(|stack| stack.item_id() == DIAMOND);
            places.extend(diamonds.map(|stack| (stack.damage, Place::Held)));
        }
        let lying = on_ground(self.live.world()).into_iter();
        places.extend(lying.map(|(item, stack)| (stack.damage, Place::Ground(item))));
        for chunk in self.loaded(true) {
            let entity = self.live.load_chunk(chunk.0, chunk.1);
            let data = self.live.world().get::<ChunkData>(entity).unwrap();
            let inside = diamonds_in_blocks(&data.inner).into_iter();
            places.extend(inside.map(|(_, damage)| {
                let block = Self::block_of(chunk, damage);
                (damage, Place::Block(block))
            }));
        }
        places
    }

    /// Puts diamond `damage` there, or on the ground where that item lies.
    fn put(&mut self, damage: i16, to: Place) {
        let stack = diamonds(self.live.world(), 1, damage);
        match (to, &self.seat) {
            (Place::Held, Seat::Playing(player)) => {
                let player = *player;
                hold(self.live.world(), player, damage as usize, stack);
            }
            (Place::Held, _) => panic!("nobody is there to hold it"),
            (Place::Ground(item), _) => {
                self.live
                    .world()
                    .entity_mut(item)
                    .insert(ItemEntityStack(stack));
            }
            (Place::Block(at), _) => put_into_block(self.live.world(), at, Some(&stack)),
        }
    }

    fn take(&mut self, damage: i16, from: Place) {
        match (from, &self.seat) {
            (Place::Held, Seat::Playing(player)) => {
                let player = *player;
                let nothing = ItemStack::empty();
                hold(self.live.world(), player, damage as usize, nothing);
            }
            (Place::Held, _) => {}
            (Place::Ground(item), _) => {
                self.live.world().despawn(item);
            }
            (Place::Block(at), _) => put_into_block(self.live.world(), at, None),
        }
    }

    /// One thing happens, then the server's own work of a tick, without the
    /// game: it would pick up and merge by itself.
    async fn step(&mut self) {
        self.now += 1;
        let (loaded, unloaded) = (self.loaded(true), self.loaded(false));
        let to = loaded.choose(&mut self.random).copied();
        let plays = matches!(self.seat, Seat::Playing(_));
        let (held, elsewhere): (Vec<_>, Vec<_>) = self
            .places()
            .into_iter()
            .partition(|(_, place)| matches!(place, Place::Held));
        let held = held.choose(&mut self.random).map(|(damage, _)| *damage);
        let elsewhere = elsewhere.choose(&mut self.random).copied();
        match self.random.gen_range(0..100) {
            roll @ 0..24 => {
                if let (Some(damage), Some(to)) = (held, to) {
                    self.take(damage, Place::Held);
                    if roll < 12 {
                        let stack = diamonds(self.live.world(), 1, damage);
                        drop_at(self.live.world(), middle(to), stack);
                    } else {
                        self.put(damage, Place::Block(Self::block_of(to, damage)));
                    }
                    self.exchanged.insert(damage, self.now);
                }
            }
            24..44 if plays => {
                if let Some((damage, place)) = elsewhere {
                    self.take(damage, place);
                    self.put(damage, Place::Held);
                    self.exchanged.insert(damage, self.now);
                }
            }
            44..50 => {
                if let (Some((damage, Place::Ground(item))), Some(to)) = (elsewhere, to) {
                    self.live.walk(item, to);
                    self.drifted.insert(damage, self.now);
                }
            }
            50..64 => {
                if let Some(&(x, z)) = unloaded.choose(&mut self.random) {
                    self.live.load_chunk(x, z);
                }
            }
            64..74 => {
                if let Some((x, z)) = to {
                    let chunk = self.live.load_chunk(x, z);
                    self.live.expire(chunk);
                }
            }
            74..79 => {
                // Something grows. The chunk may be written on its own.
                if let Some((x, z)) = to {
                    let chunk = self.live.load_chunk(x, z);
                    let mut flags = self.live.world().get_mut::<ChunkStateFlags>(chunk);
                    flags.as_mut().unwrap().mark_changed_by_itself();
                }
            }
            79..87 if self.live.autosave().pass.is_none() => {
                self.live.autosave().wait = Some(0);
            }
            roll @ 87..100 => match self.seat {
                Seat::Playing(_) if roll < 93 => {
                    self.live.server.player_leaves(self.session).await;
                    self.seat = Seat::Gone;
                }
                Seat::Playing(_) => {}
                Seat::Gone => self.connect().await,
                // The connection breaks before the game knows of it.
                Seat::Joining(..) if roll < 90 => self.seat = Seat::Gone,
                Seat::Joining(..) => self.enter(),
            },
            _ => {}
        }
        let refuse = self.random.gen_bool(0.04);
        self.tick(refuse).await;
    }

    /// A tick whose writes all end within it, or all fail with `refuse`.
    async fn tick(&mut self, refuse: bool) {
        self.store.refuse(refuse);
        self.players.refusing.store(refuse, Ordering::SeqCst);
        let world = self.live.world();
        // Passes only when the steps ask for one.
        if world.resource::<Autosave>().wait != Some(0) {
            world.resource_mut::<Autosave>().wait = Some(1000);
        }
        process_chunk_unloads(world);
        world.resource_mut::<ColumnLoads>().wait_for_saves();
        let held = world.resource_mut::<ColumnLoads>().drain(0).held;
        restore_held_columns(world, held);

        let ran = world.resource::<Autosave>().pass.is_some();
        tick(world);
        settle(world, |autosave| autosave.writes > 0).await;
        let pass = world.resource::<Autosave>().pass.as_ref();
        let (runs, failed) = (pass.is_some(), pass.is_some_and(|pass| pass.failed > 0));
        if runs && !ran {
            self.pass = Some(self.now);
        }
        if failed {
            // Storage has some of what the pass copied, until one has all.
            (self.pass, self.saved) = (None, None);
        } else if ran && !runs {
            self.saved = self.pass.take().or(self.saved);
        }
        self.store.refuse(false);
        self.players.refusing.store(false, Ordering::SeqCst);
    }

    /// Ends the pass under way and runs another one in which nothing fails.
    async fn whole_pass(&mut self) {
        while self.live.autosave().pass.is_some() {
            self.tick(false).await;
        }
        self.now += 1;
        self.live.autosave().wait = Some(0);
        self.tick(false).await;
        while self.live.autosave().pass.is_some() {
            self.tick(false).await;
        }
        assert_eq!(self.saved, Some(self.now));
    }

    /// Every diamond is in one place: in the world, in a chunk that is not
    /// loaded, or with the player, who may have left with it.
    async fn check(&mut self) {
        let mut found: Vec<i16> = self
            .places()
            .into_iter()
            .map(|(damage, _)| damage)
            .collect();
        let away = match &self.seat {
            Seat::Playing(_) => None,
            Seat::Joining(_, record) => (**record).clone(),
            Seat::Gone => {
                // What the next login would find.
                let roster = self.live.world().resource::<OnlineRoster>().clone();
                let lease = roster.lease(SessionId::MAX, player_uuid());
                self.record(&lease.expect("it left")).await
            }
        };
        let carried = away.into_iter().flat_map(|record| record.inventory);
        let carried = carried.filter(|stack| stack.item_id == DIAMOND);
        found.extend(carried.map(|stack| stack.damage));
        for chunk in self.loaded(false) {
            let stored = stored_in_chunks(&self.store, &[chunk]).into_iter();
            found.extend(stored.map(|(_, damage)| damage));
        }
        found.sort_unstable();
        assert!(found.into_iter().eq(0..Self::DIAMONDS), "in the server");
    }

    /// How often storage has each diamond.
    fn stored(&self) -> BTreeMap<i16, usize> {
        let mut times: BTreeMap<i16, usize> =
            (0..Self::DIAMONDS).map(|damage| (damage, 0)).collect();
        for (_, damage) in stored_diamonds(&self.store, &self.players, &Self::CHUNKS) {
            *times.get_mut(&damage).unwrap() += 1;
        }
        times
    }

    /// Kills the server and starts another one on its storage. Between two
    /// passes storage has every diamond once, whoever had it then and wherever
    /// that one went, but for what went into another chunk since: decision 0073.
    /// During a pass, some chunks are newer than the player.
    async fn crash(&mut self) {
        let between = self.live.autosave().pass.is_none();
        let times = self.stored();
        if let Some(saved) = self.saved {
            for (damage, times) in &times {
                let since = |moved: &BTreeMap<i16, u64>| moved[damage] > saved;
                let sure = !since(&self.drifted) && (between || !since(&self.exchanged));
                assert!(
                    !sure || *times == 1,
                    "diamond {damage} is stored {times} times"
                );
            }
        }
        self.start().await;
        // What was lost or doubled is put right, so that the next crash is
        // checked too.
        let found = self.places();
        for (damage, times) in times {
            let mut places = found.iter().filter(|(found, _)| *found == damage);
            let first = places.next().copied();
            let others: Vec<Place> = places.map(|(_, place)| *place).collect();
            assert_eq!(usize::from(first.is_some()) + others.len(), times);
            for place in others {
                self.take(damage, place);
            }
            if first.is_none() {
                self.put(damage, Place::Held);
            }
        }
        self.saved = None;
    }

    /// Stops the server as its shutdown does and starts another one.
    async fn restart(&mut self) {
        before_final_save(self.live.world()).await;
        assert!(self.live.server.save_and_close_storage().await.is_clean());
        let times = self.stored();
        assert!(times.values().all(|times| *times == 1), "{times:?}");
        self.start().await;
        self.saved = Some(self.now);
    }
}

/// Diamonds are thrown, picked up, put into blocks and carried off while their
/// player leaves and joins again, chunks unload and load, passes run and fail,
/// and the server stops or crashes. After every step each is in one place, and a
/// crash loses or doubles only what decision 0073 says.
/// The same seed replays a failure.
#[test]
fn items_survive_every_order_of_throws_pickups_saves_and_unloads() {
    const STEPS: usize = 400;
    const STOP_EVERY: usize = 25;
    let hoard = |seed: u64| {
        move || {
            on_big_stack(move || async move {
                let mut hoard = Hoard::new(seed).await;
                for step in 1..=STEPS {
                    println!("seed {seed}, step {step}");
                    hoard.step().await;
                    hoard.check().await;
                    if step % (4 * STOP_EVERY) == 0 {
                        hoard.restart().await;
                    } else if step % STOP_EVERY == 0 {
                        // Every other crash comes soon after a whole pass.
                        if step % (2 * STOP_EVERY) == 0 {
                            hoard.whole_pass().await;
                            for _ in 0..4 {
                                hoard.step().await;
                            }
                        }
                        hoard.crash().await;
                    }
                    if step % STOP_EVERY == 0 {
                        hoard.check().await;
                    }
                }
                assert!(!hoard.store.overlapped.load(Ordering::SeqCst));
            });
        }
    };
    let hoards: Vec<_> = (0..3).map(|seed| std::thread::spawn(hoard(seed))).collect();
    for hoard in hoards {
        hoard
            .join()
            .expect("diamonds were lost or doubled; its output has the seed");
    }
}
