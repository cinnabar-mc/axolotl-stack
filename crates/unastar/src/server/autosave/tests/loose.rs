//! Loose actors and the save passes: whatever is thrown, picked up, shot or
//! merged while a pass runs, a chunk unloads or the server stops, storage has
//! every item once.

use super::*;
use crate::entity::components::{DroppedItem, ItemEntityStack, MainInventory, Velocity};
use crate::entity::spawn_item_drop;
use crate::item::ItemStack;
use crate::server::game::world_stack;

const DIAMOND: &str = "minecraft:diamond";

fn field<'a>(record: &'a NBTTag, name: &str) -> Option<&'a NBTTag> {
    match record {
        NBTTag::Compound(fields) => fields.0.get(name),
        _ => None,
    }
}

/// The diamonds a stored actor's record holds as an item: their count and
/// damage.
fn diamonds_in(actor: &StoredActor) -> Option<(u8, i16)> {
    let mut nbt = actor.nbt.as_slice();
    let record = NBTTag::read(&mut nbt, zuri_nbt::encoding::LittleEndian).unwrap();
    let item = field(&record, "Item")?;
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

/// The diamonds stored on the ground of `chunks` and with the player, each
/// actor once however many chunks list it: count and damage of each stack.
fn stored_diamonds(
    store: &TestWorld,
    players: &TestPlayers,
    chunks: &[(i32, i32)],
) -> Vec<(u8, i16)> {
    let on_ground: HashMap<i64, StoredActor> = chunks
        .iter()
        .flat_map(|&chunk| store.actors(chunk))
        .map(|actor| (actor.unique_id, actor))
        .collect();
    let mut found: Vec<(u8, i16)> = on_ground.values().filter_map(diamonds_in).collect();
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

/// Without a pass to come a chunk does not wait for one.
#[test]
fn a_chunk_that_no_pass_will_save_unloads_at_once() {
    on_big_stack(|| async {
        let store = Arc::new(TestWorld::default());
        let mut live = Live::new(store.clone());
        live.autosave().interval = None;
        let chunk = live.load_chunk(0, 0);
        let stack = diamonds(live.world(), 1, 0);
        drop_at(live.world(), middle((0, 0)), stack);
        live.unload(chunk);
        live.world().resource_mut::<ColumnLoads>().wait_for_saves();
        assert_eq!(store.actors((0, 0)).len(), 1);
    });
}

/// Diamonds told apart by their damage, held by a player or lying about on a few
/// chunks, and when each last moved.
struct Hoard {
    live: Live,
    store: Arc<TestWorld>,
    players: Arc<TestPlayers>,
    player: Entity,
    random: StdRng,
    /// Steps so far.
    now: u64,
    /// When each diamond last went from the player to the ground or back.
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
        let (mut live, store, players, player) = with_player().await;
        for damage in 0..Self::DIAMONDS {
            let stack = diamonds(live.world(), 1, damage);
            hold(live.world(), player, damage as usize, stack);
        }
        let all = || (0..Self::DIAMONDS).map(|damage| (damage, 0)).collect();
        Self {
            live,
            store,
            players,
            player,
            random: StdRng::seed_from_u64(seed),
            now: 0,
            exchanged: all(),
            drifted: all(),
            pass: None,
            saved: None,
        }
    }

    fn loaded(&mut self, loaded: bool) -> Vec<(i32, i32)> {
        let manager = self.live.world().resource::<ChunkManager>();
        let mut chunks = Self::CHUNKS.to_vec();
        chunks.retain(|&(x, z)| manager.contains_coords(x, z) == loaded);
        chunks
    }

    fn held(&mut self) -> Vec<i16> {
        let player = self.player;
        let inventory = self.live.world().get::<MainInventory>(player).unwrap();
        let stacks = inventory.0.slots().iter();
        let stacks = stacks.filter(|stack| stack.item_id() == DIAMOND);
        stacks.map(|stack| stack.damage).collect()
    }

    /// One thing happens, then the server's own work of a tick, without the
    /// game: it would pick up and merge by itself.
    async fn step(&mut self) {
        self.now += 1;
        let (loaded, unloaded) = (self.loaded(true), self.loaded(false));
        let lying = on_ground(self.live.world());
        let to = loaded.choose(&mut self.random).copied();
        let any = lying.choose(&mut self.random).cloned();
        match self.random.gen_range(0..100) {
            0..25 => {
                let held = self.held();
                if let (Some(&damage), Some(to)) = (held.choose(&mut self.random), to) {
                    hold(
                        self.live.world(),
                        self.player,
                        damage as usize,
                        ItemStack::empty(),
                    );
                    let stack = diamonds(self.live.world(), 1, damage);
                    drop_at(self.live.world(), middle(to), stack);
                    self.exchanged.insert(damage, self.now);
                }
            }
            25..45 => {
                if let Some((item, stack)) = any {
                    self.live.world().despawn(item);
                    let damage = stack.damage;
                    hold(self.live.world(), self.player, damage as usize, stack);
                    self.exchanged.insert(damage, self.now);
                }
            }
            45..55 => {
                if let (Some((item, stack)), Some(to)) = (any, to) {
                    self.live.walk(item, to);
                    self.drifted.insert(stack.damage, self.now);
                }
            }
            55..70 => {
                if let Some(&(x, z)) = unloaded.choose(&mut self.random) {
                    self.live.load_chunk(x, z);
                }
            }
            70..80 => {
                if let Some((x, z)) = to {
                    let chunk = self.live.load_chunk(x, z);
                    self.live.expire(chunk);
                }
            }
            80..90 => {
                if self.live.autosave().pass.is_none() {
                    self.live.autosave().wait = Some(0);
                }
            }
            _ => {}
        }
        let refuse = self.random.gen_bool(0.04);
        self.tick(refuse).await;
    }

    /// A tick whose writes all end within it, or all fail with `refuse`.
    async fn tick(&mut self, refuse: bool) {
        self.store.refuse(refuse);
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

    /// Every diamond is in one place: with the player, in the world or in a
    /// chunk that is not loaded.
    fn check(&mut self) {
        let mut found = self.held();
        let lying = on_ground(self.live.world());
        found.extend(lying.iter().map(|(_, stack)| stack.damage));
        for chunk in self.loaded(false) {
            let stored = self.store.actors(chunk);
            found.extend(stored.iter().filter_map(diamonds_in).map(|(_, d)| d));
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
    /// passes storage has every diamond once, whoever had it then, but for
    /// what went into another chunk since: decision 0073. During a pass, some
    /// chunks are newer than the player.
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
        for (damage, times) in times {
            let lying = on_ground(self.live.world()).into_iter();
            let mut lying: Vec<Entity> = lying
                .filter(|(_, stack)| stack.damage == damage)
                .map(|(item, _)| item)
                .collect();
            let held = self.held().contains(&damage);
            assert_eq!(lying.len() + usize::from(held), times, "diamond {damage}");
            if held || lying.len() > 1 {
                let kept = usize::from(!held);
                for item in lying.drain(kept..) {
                    self.live.world().despawn(item);
                }
            } else if lying.is_empty() {
                let stack = diamonds(self.live.world(), 1, damage);
                hold(self.live.world(), self.player, damage as usize, stack);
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

    /// Another server on what the last one left in storage, everything loaded.
    async fn start(&mut self) {
        let mut live = Live::new(self.store.clone());
        live.world()
            .insert_resource(PlayerProviderResource(self.players.clone()));
        live.load_chunk(0, 0);
        self.player = live.join().await;
        live.autosave().saves_per_tick = 1;
        let record = self.players.records.lock().get(&player_uuid()).cloned();
        for stack in record.into_iter().flat_map(|record| record.inventory) {
            if stack.item_id == DIAMOND {
                let diamond = diamonds(live.world(), stack.count, stack.damage);
                hold(live.world(), self.player, stack.damage as usize, diamond);
            }
        }
        for (x, z) in Self::CHUNKS {
            live.load_chunk(x, z);
        }
        self.live = live;
        self.pass = None;
    }
}

/// Diamonds are thrown, picked up and carried off while chunks unload and load,
/// passes run and fail, and the server stops or crashes. After every step each
/// is in one place, and a crash loses or doubles only what decision 0073 says.
/// The same seed replays a failure.
#[test]
fn items_survive_every_order_of_throws_pickups_saves_and_unloads() {
    const STEPS: usize = 300;
    const STOP_EVERY: usize = 25;
    let hoard = |seed: u64| {
        move || {
            on_big_stack(move || async move {
                let mut hoard = Hoard::new(seed).await;
                for step in 1..=STEPS {
                    println!("seed {seed}, step {step}");
                    hoard.step().await;
                    hoard.check();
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
                        hoard.check();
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
