//! The circuit in the live world: block writes note outside changes, and an
//! exclusive system steps the circuit once per game tick.

use std::collections::HashSet;

use bevy_ecs::prelude::*;
use glam::{IVec3, Vec3};
use rustc_hash::FxHashSet;
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::tag;

use super::kinds::{Kind, Table};
use super::parts::{around, readers};
use super::piston_actors::ActorPush;
use super::pistons::Unfinished;
use super::plates::{PlateKind, Plates, Presser};
use super::power::{self, View};
use super::{Circuit, PowerSource, Redstone, tripwire};
use crate::entity::cushion::Cushion;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, BlockId};
use crate::server::game::block_update::support::Face;
use crate::server::game::blocks::together::{apart, in_order, tell};
use crate::server::game::chunk_work::{Column, sides_to_come};
use crate::server::game::types::BlockRegistryResource;
use crate::server::game::waits::{Wait, Waiting};
use crate::world::ecs::{BlockChanged, ChunkData};

/// The live world as a circuit: reads and writes go through the chunk store
/// (writes reach viewers and run no block updates).
struct Live<'w>(&'w mut World);

impl BlockSource for Live<'_> {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        self.0.block_at(pos)
    }

    fn registry(&self) -> &BlockRegistry {
        self.0.registry()
    }
}

/// The circuit between two updates: the blocks as they stand.
struct Settled<'w> {
    world: &'w World,
    redstone: &'w Redstone,
    table: &'w Table,
}

impl View for Settled<'_> {
    fn state(&self, pos: IVec3) -> Option<u32> {
        self.world.block_at(pos)
    }

    fn registry(&self) -> &BlockRegistry {
        self.world.registry()
    }

    fn table(&self) -> &Table {
        self.table
    }

    fn comparator(&self, pos: IVec3) -> u8 {
        self.redstone.comparators.get(&pos).copied().unwrap_or(0)
    }

    fn observer(&self, pos: IVec3) -> bool {
        self.redstone.observers.get(&pos).copied().unwrap_or(false)
    }

    fn sensor(&self, pos: IVec3) -> u8 {
        crate::server::game::sculk::power(self.world, pos)
    }

    fn told(&self, pos: IVec3) -> u8 {
        self.redstone.told.get(&pos).copied().unwrap_or(0)
    }
}

/// The redstone strength at `pos` between two updates (the
/// `redstone_strength_at_position` filter); 0 before the first one.
pub(crate) fn strength_at(world: &World, pos: IVec3) -> u8 {
    let Some((redstone, table)) = world
        .get_resource::<Redstone>()
        .and_then(|redstone| Some((redstone, redstone.table.as_deref()?)))
    else {
        return 0;
    };
    let view = Settled {
        world,
        redstone,
        table,
    };
    power::settled(&view, pos)
}

impl PowerSource for World {
    fn sensor_power(&self, pos: IVec3) -> u8 {
        crate::server::game::sculk::power(self, pos)
    }
}

impl PowerSource for Live<'_> {
    fn sensor_power(&self, pos: IVec3) -> u8 {
        self.0.sensor_power(pos)
    }
}

impl Circuit for Live<'_> {
    fn write(&mut self, pos: IVec3, state: u32) {
        crate::server::game::blocks::write_circuit_block(self.0, pos, state);
    }

    fn land(&mut self, pos: IVec3, state: u32) {
        crate::server::game::blocks::land_circuit_block(self.0, pos, state);
    }

    fn container_signal(&mut self, pos: IVec3) -> Option<u8> {
        crate::server::game::containers::comparator_signal(self.0, pos)
            .or_else(|| crate::server::game::utility::comparator_signal(self.0, pos))
            .or_else(|| crate::server::game::golem_statue::comparator_signal(self.0, pos))
            .or_else(|| crate::server::game::jukebox::comparator_signal(self.0, pos))
            .or_else(|| crate::server::game::creaking_heart::comparator_signal(self.0, pos))
            .or_else(|| crate::server::game::operator_blocks::comparator_signal(self.0, pos))
            .or_else(|| crate::server::game::containers::carried_signal(self.0, pos))
            .or_else(|| crate::server::game::sculk::comparator_signal(self.0, pos))
    }

    fn head(&mut self, pos: IVec3, powered: bool) {
        tell(self.0);
        crate::server::game::block_actors::animate_head(self.0, pos, powered);
    }

    fn note_block(&mut self, pos: IVec3) {
        tell(self.0);
        crate::server::game::utility::play_note_block(self.0, pos);
    }

    fn bell(&mut self, pos: IVec3) {
        tell(self.0);
        crate::server::game::utility::ring_powered_bell(self.0, pos);
    }

    fn shelf(&mut self, pos: IVec3, powered: bool) {
        use crate::server::game::utility::{shelf_powered, shelf_unpowered};
        if powered {
            shelf_powered(self.0, pos);
        } else {
            shelf_unpowered(self.0, pos);
        }
    }

    fn operator_block(&mut self, pos: IVec3, powered: bool) {
        apart(self.0, |world| {
            crate::server::game::operator_blocks::powered(world, pos, powered);
        });
    }

    fn triggered(&mut self, pos: IVec3) {
        apart(self.0, |world| {
            crate::server::game::containers::triggered(world, pos);
        });
    }

    fn break_block(&mut self, pos: IVec3) {
        if let Some(state) = self.0.block_at(pos) {
            crate::server::game::blocks::pop_block(self.0, pos, state);
        }
    }

    fn take_actor(&mut self, pos: IVec3) -> Option<tag::Compound> {
        use crate::server::game::{block_actors, containers};
        containers::moving(self.0, pos);
        let compound = block_actors::read(self.0, pos)?;
        let chunk = block_actors::chunk_entity(self.0, pos)?;
        if let Some(mut data) = self.0.get_mut::<ChunkData>(chunk) {
            data.inner.remove_block_entity(pos.x, pos.y, pos.z);
        }
        Some(compound)
    }

    fn put_actor(&mut self, pos: IVec3, actor: tag::Compound) {
        use crate::server::game::{block_actors, containers};
        let Some(stored) = block_actors::write(self.0, pos, actor) else {
            return;
        };
        // The client needs the block before what it holds.
        tell(self.0);
        if !containers::announce(self.0, pos) {
            block_actors::broadcast(self.0, pos, &block_actors::data_packet(pos, &stored), None);
        }
    }

    #[cfg(test)]
    fn coin(&mut self) -> bool {
        use rand::Rng;
        let random = self
            .0
            .get_resource_or_init::<crate::entity::item_drop::EntityRandom>();
        random.into_inner().0.r#gen()
    }

    fn late_watchers(&self, pos: IVec3) -> u8 {
        late_watchers(self.0, pos)
    }

    fn tnt_explodes(&self) -> bool {
        crate::server::game::explosion::tnt_explodes(self.0)
    }

    /// The fuse is heard before the block goes (BDS 1.26.51,
    /// `testdata/bds-placements-tnt.json`): that is told when the circuit is
    /// done, and the actor comes with the tick's new actors.
    fn prime_tnt(&mut self, pos: IVec3) {
        crate::server::game::explosion::prime_tnt(self.0, pos, None);
    }

    fn sound(&mut self, sound: &str, pos: Vec3) {
        use crate::server::game::vibration::{GameEvent, at_block};
        use jolyne::valentine::{LevelSoundEventPacket, McpePacket};
        tell(self.0);
        // Only pistons sound here.
        let event = if sound == "piston.out" {
            GameEvent::BlockActivate
        } else {
            GameEvent::BlockDeactivate
        };
        at_block(self.0, pos.floor().as_ivec3(), event, None);
        let packet = McpePacket::from(LevelSoundEventPacket {
            sound_event: sound.into(),
            position: jolyne::valentine::Vec3 {
                x: pos.x,
                y: pos.y,
                z: pos.z,
            },
            data: -1,
            actor_identifier: "".into(),
            is_baby: false,
            is_global: false,
            actor_unique_id: -1,
            fire_at_position: None,
        });
        crate::server::game::block_actors::broadcast(self.0, pos.floor().as_ivec3(), &packet, None);
    }
}

/// [`Circuit::late_watchers`] of `pos`, now.
fn late_watchers(world: &World, pos: IVec3) -> u8 {
    sides_to_come(world, pos, super::FACES.map(|face| -face.offset()))
}

/// Chunks whose circuits the next update has to look at: a block near them changed, or a
/// chunk beside them came or went. Not every change is noted by the circuit
/// ([`note_change`]), and it is out of the world while it steps.
#[derive(Resource, Default)]
struct Stirred(FxHashSet<Column>);

/// Observer: the circuits near a block that changed.
fn stir_changed(changed: On<BlockChanged>, mut stirred: ResMut<Stirred>) {
    let event = changed.event();
    if event.old_block != event.new_block {
        stirred.0.extend(readers(event.block_pos));
    }
}

/// What chunks were saved in the middle of, from their loading to the next step.
#[derive(Resource, Default)]
struct UnfinishedMoves {
    moves: Vec<Unfinished>,
    /// The parts of circuits in those chunks.
    parts: Vec<IVec3>,
    /// What their circuits waited for.
    waiting: Vec<Waiting>,
    /// A chunk loaded, be there a circuit in it or a chest that one next door reads.
    loaded: bool,
    /// Chunks that were unloaded.
    gone: HashSet<(i32, i32)>,
}

/// Finish the piston moves of saved chunks when they load.
pub(crate) fn install(world: &mut World) {
    world.init_resource::<UnfinishedMoves>();
    world.init_resource::<Stirred>();
    world.add_observer(stir_changed);
    world.add_observer(find_unfinished);
    world.add_observer(note_unloaded);
}

/// Observer: a chunk that unloads takes its part of the circuits along.
fn note_unloaded(
    removed: On<Remove, ChunkData>,
    chunks: Query<&ChunkData>,
    mut moves: ResMut<UnfinishedMoves>,
    mut stirred: ResMut<Stirred>,
) {
    if let Ok(chunk) = chunks.get(removed.entity) {
        let chunk = (chunk.inner.x, chunk.inner.z);
        moves.gone.insert(chunk);
        stirred.0.extend(around(chunk));
    }
}

/// What of the circuits is saved with their chunks (`crate::server::game::waits`).
pub(crate) fn left(world: &World) -> Vec<Waiting> {
    let mut all = world
        .get_resource::<Redstone>()
        .map_or_else(Vec::new, |redstone| redstone.left(world));
    // Of a chunk that loaded since the last step.
    if let Some(moves) = world.get_resource::<UnfinishedMoves>() {
        all.extend(&moves.waiting);
    }
    all
}

/// Give the next step what was saved of the circuits in a chunk that loaded.
pub(crate) fn resume(world: &mut World, waiting: &[Waiting]) {
    if let Some(mut moves) = world.get_resource_mut::<UnfinishedMoves>() {
        let ours = |wait: Wait| {
            matches!(
                wait,
                Wait::PulseOn | Wait::PulseOff | Wait::Output | Wait::Power
            )
        };
        moves
            .waiting
            .extend(waiting.iter().filter(|(_, wait, _)| ours(*wait)));
    }
}

/// Observer: the piston moves that a loaded chunk was saved in the middle of, and
/// the circuits in it.
fn find_unfinished(
    added: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    blocks: Option<Res<BlockRegistryResource>>,
    table: Option<Res<super::CircuitTable>>,
    mut moves: ResMut<UnfinishedMoves>,
    mut stirred: ResMut<Stirred>,
) {
    let (Ok(chunk), Some(blocks)) = (chunks.get(added.entity), blocks) else {
        return;
    };
    stirred.0.extend(around((chunk.inner.x, chunk.inner.z)));
    moves.loaded = true;
    for actor in chunk.inner.block_entities() {
        let pos = IVec3::from_array(actor.position());
        if let Some(Ok(actor)) = actor.bedrock_compound() {
            moves.moves.extend(Unfinished::read(&blocks.0, pos, &actor));
        }
    }
    if let Some(table) = table {
        chunk.inner.for_each_block(
            |state| table.0.get(state).kind.wakes_circuit(),
            |pos, _| moves.parts.push(pos),
        );
    }
}

/// Outside changes made while the circuit steps (block updates its own
/// changes caused), handed to it when the step ends.
#[derive(Resource, Default)]
struct Deferred {
    changes: Vec<(IVec3, u32, u8)>,
    /// What [`give_out`] was told meanwhile.
    told: Vec<(IVec3, u8)>,
}

/// Whether `world` has its circuit at hand, which starts with the first change
/// or tick: what is built before the first tick belongs to it too. There is
/// none in a world without a circuit table (no server loaded it), and it is out
/// of the world while it steps.
fn has_circuit(world: &mut World) -> bool {
    if world.contains_resource::<Redstone>() {
        return true;
    }
    if world.contains_resource::<Deferred>() {
        return false;
    }
    let Some(table) = world.get_resource::<super::CircuitTable>() else {
        return false;
    };
    let redstone = Redstone::new(table.0.clone());
    world.insert_resource(redstone);
    true
}

/// A block at `pos` changed from `old` outside the circuit (no-op in a world
/// without one). The circuit's own writes are not noted
/// ([`crate::server::game::blocks::write_circuit_block`]); a change made
/// while the circuit steps (it is out of the world then) lands in
/// [`Deferred`].
pub(crate) fn note_change(world: &mut World, pos: IVec3, old: u32, new: u32) {
    if old == new {
        return;
    }
    let late = late_watchers(world, pos);
    if has_circuit(world) {
        let mut redstone = world.resource_mut::<Redstone>();
        redstone.outside_change(pos, old, late);
    } else if let Some(mut deferred) = world.get_resource_mut::<Deferred>() {
        deferred.changes.push((pos, old, late));
    }
}

/// A player placed `state` at `pos`: a door set beside power stays shut until the
/// power comes anew (BDS 1.26.51, `measured/block_surroundings.json`).
pub(crate) fn door_placed(world: &mut World, pos: IVec3, state: u32) {
    let is_door = world
        .registry()
        .get_by_runtime_id(state)
        .is_some_and(|entry| entry.state_value(state, "door_hinge_bit").is_some());
    if is_door && let Some(mut redstone) = world.get_resource_mut::<Redstone>() {
        redstone.powered.insert(pos, true);
    }
}

/// A block actor that keeps whether its block is powered was put at `pos`: the
/// circuit tells it anew.
pub(crate) fn look_again(world: &mut World, pos: IVec3) {
    if has_circuit(world) {
        world.resource_mut::<Redstone>().look_again(pos);
    }
}

/// The signal the block on side `from` of `pos` gives it now.
pub(crate) fn signal_into(world: &mut World, pos: IVec3, from: Face) -> u8 {
    if !world.contains_resource::<Redstone>() {
        return 0;
    }
    world.resource_scope(|world, redstone: Mut<Redstone>| {
        redstone.signal_into(&Live(world), pos, from)
    })
}

/// Have the circuit forget the chunks that were unloaded. Before anything new is said
/// of them: one may be back within the tick.
fn forget_gone(world: &mut World) {
    if !world.contains_resource::<Redstone>() {
        return;
    }
    let Some(mut moves) = world.get_resource_mut::<UnfinishedMoves>() else {
        return;
    };
    if moves.gone.is_empty() {
        return;
    }
    let gone = std::mem::take(&mut moves.gone);
    world.resource_mut::<Redstone>().forget(&gone);
}

/// The target, trapped chest or jukebox at `pos` gives `power` from now on.
pub(crate) fn give_out(world: &mut World, pos: IVec3, power: u8) {
    forget_gone(world);
    if has_circuit(world) {
        world.resource_mut::<Redstone>().give_out(pos, power);
    } else if let Some(mut deferred) = world.get_resource_mut::<Deferred>() {
        deferred.told.push((pos, power));
    }
}

/// Run `work` on the circuit, if there is one. What is written meanwhile and is not the
/// circuit's own is an outside change of this tick.
fn with_circuit<R>(
    world: &mut World,
    work: impl FnOnce(&mut Redstone, &BlockRegistry, &mut Live<'_>) -> R,
) -> Option<R> {
    let registry = world.get_resource::<BlockRegistryResource>()?.0.clone();
    if !has_circuit(world) {
        return None;
    }
    Some(in_order(world, |world| {
        world.resource_scope(|world, mut redstone: Mut<Redstone>| {
            world.insert_resource(Deferred::default());
            let done = work(&mut redstone, &registry, &mut Live(world));
            if let Some(deferred) = world.remove_resource::<Deferred>() {
                for (pos, old, late) in deferred.changes {
                    redstone.outside_change(pos, old, late);
                }
                for (pos, power) in deferred.told {
                    redstone.give_out(pos, power);
                }
            }
            done
        })
    }))
}

/// A tick begins, before the first chunk's turn ([`super::turns`]).
pub(crate) fn begin(world: &mut World) {
    if !world.contains_resource::<BlockRegistryResource>() || !has_circuit(world) {
        return;
    }
    forget_gone(world);
    if let Some(mut moves) = world.get_resource_mut::<UnfinishedMoves>()
        && moves.loaded
    {
        let UnfinishedMoves {
            moves,
            mut parts,
            waiting,
            loaded: _,
            gone: _,
        } = std::mem::take(&mut *moves);
        world.resource_scope(|world, mut redstone: Mut<Redstone>| {
            let news = waiting.iter().filter(|(_, wait, _)| *wait == Wait::Power);
            parts.extend(news.map(|(pos, ..)| *pos));
            redstone.finish_moves(moves);
            redstone.resume(&*world, &waiting);
            redstone.go_on(&mut Live(world), parts);
        });
    }
    // The block updates of the circuit's changes of the last tick run now,
    // as outside changes (a dust on a trapdoor the circuit opened pops).
    in_order(world, |world| {
        let written = world.resource_mut::<Redstone>().take_written();
        for pos in written {
            crate::server::game::block_update::world_changed(world, pos, false);
        }
    });
    with_circuit(world, |redstone, _, live| redstone.begin(live));
}

/// Whether hoppers act in this tick ([`Redstone::moves_items`]); always in a world
/// without a circuit.
pub(crate) fn hopper_tick(world: &World) -> bool {
    world
        .get_resource::<Redstone>()
        .is_none_or(Redstone::moves_items)
}

/// Whether the circuit has something to do in the turn of `chunk`.
pub(crate) fn is_busy(world: &World, chunk: Column) -> bool {
    world
        .get_resource::<Redstone>()
        .is_some_and(|redstone| redstone.is_busy(chunk))
}

/// The pistons of `chunk` end their moves.
pub(crate) fn land_pistons(world: &mut World, chunk: Column) {
    with_circuit(world, |redstone, registry, live| {
        redstone.land(registry, live, Some(chunk));
    });
}

/// The pistons of `chunk` that start to move in this tick, and whether out.
pub(crate) fn starting_pistons(world: &mut World, chunk: Column) -> Vec<(IVec3, bool)> {
    world
        .get_resource_mut::<Redstone>()
        .map_or_else(Vec::new, |mut redstone| redstone.starting(Some(chunk)))
}

/// `piston` of [`starting_pistons`] starts to move.
pub(crate) fn start_piston(world: &mut World, piston: (IVec3, bool)) {
    with_circuit(world, |redstone, registry, live| {
        redstone.start_piston(registry, live, piston);
    });
}

/// What the last update decided for `chunk`.
pub(crate) fn carry_out(world: &mut World, chunk: Column) {
    with_circuit(world, |redstone, registry, live| {
        redstone.carry_out(registry, live, Some(chunk));
    });
}

/// All chunks had their turns.
pub(crate) fn finish(world: &mut World) {
    with_circuit(world, |redstone, registry, live| {
        redstone.finish(registry, live);
    });
}

/// System (exclusive), after the entities: the circuit decides what it does in the
/// next tick.
pub(crate) fn decide(world: &mut World) {
    let stirred = world.get_resource_mut::<Stirred>();
    let stirred = stirred.map(|mut stirred| std::mem::take(&mut stirred.0));
    with_circuit(world, |redstone, registry, live| {
        redstone.stir(stirred.into_iter().flatten());
        redstone.decide(registry, live);
    });
}

/// The circuit's part of a tick alone, every chunk at once.
#[cfg(test)]
pub(crate) fn tick_redstone(world: &mut World) {
    in_order(world, |world| {
        begin(world);
        with_circuit(world, |redstone, registry, live| {
            redstone.go_through(registry, live);
        });
        decide(world);
    });
}

/// The signal at `pos` for an actor there (an armor stand): the level of the
/// dust it stands in, else what a block in its place would get. `None` in a
/// chunk that is not loaded and in a world without a circuit.
pub(crate) fn signal_at(world: &World, pos: IVec3) -> Option<u8> {
    let redstone = world.get_resource::<Redstone>()?;
    let view = Settled {
        world,
        redstone,
        table: redstone.table.as_deref()?,
    };
    view.state(pos)?;
    if let Kind::Dust { signal } = view.kind(pos) {
        return Some(signal);
    }
    let dust = power::shown_around(&view, pos);
    Some(power::power(&view, &dust, pos))
}

/// The actors that can press plates: every one with a body (dying mobs too),
/// projectiles, and players that are not spectating.
fn pressers(world: &mut World) -> Vec<Presser> {
    use crate::entity::components::{
        DroppedItem, GameMode, Health, PhysicsBody, Player, Position, Projectile,
    };
    use crate::entity::definition::components::RawCollisionBox;
    use crate::entity::projectile::ProjectileConfig;
    use crate::entity::vehicle::{Vehicle, VehicleClass};
    use crate::registry::collision::Aabb;
    let mut out = Vec::new();
    let mut actors = world.query_filtered::<(
        &Position,
        &PhysicsBody,
        Has<DroppedItem>,
        Has<Health>,
        Option<&Vehicle>,
    ), Without<Player>>();
    for (position, body, item, lives, vehicle) in actors.iter(world) {
        out.push(Presser {
            aabb: Aabb::from_feet(position.0, body.width, body.height),
            lifeless: item || !lives || vehicle.is_some(),
            cart: vehicle.is_some_and(|vehicle| vehicle.class == VehicleClass::Minecart),
        });
    }
    // Projectiles fly without a body.
    let mut projectiles = world.query_filtered::<(&Position, &RawCollisionBox), (With<Projectile>, With<ProjectileConfig>)>();
    for (position, size) in projectiles.iter(world) {
        out.push(Presser {
            aabb: Aabb::from_feet(
                position.0,
                f64::from(size.width.clamp(0.0, 1.0)),
                f64::from(size.height.clamp(0.0, 1.0)),
            ),
            lifeless: true,
            cart: false,
        });
    }
    let mut players = world.query_filtered::<(&Position, Option<&GameMode>), With<Player>>();
    for (position, mode) in players.iter(world) {
        if mode == Some(&GameMode::Spectator) {
            continue;
        }
        let feet = position.0 - glam::DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
        out.push(Presser {
            aabb: Aabb::from_feet(
                feet,
                crate::entity::mob::constants::PLAYER_BOX_WIDTH,
                crate::entity::mob::constants::PLAYER_BOX_HEIGHT,
            ),
            lifeless: false,
            cart: false,
        });
    }
    out.retain(|presser| presser.aabb.min.is_finite() && presser.aabb.max.is_finite());
    out
}

/// Move the actors the circuit's piston moves of this tick push or carry
/// (`super::piston_actors`), players too: BDS 1.26.51 moves its own copy of one, whatever
/// its client says (`corpus-moved.json`). A body that passes through blocks is left
/// alone: BDS 1.26.51 never moves a vex, but a bat like a pig
/// (`pistons/pistons_fliers.json`). A projectile has no body of its own and is
/// pushed by its collision box when its definition says so
/// (`minecraft:pushable_by_block`). One that stuck in a block comes loose with
/// the last push of a move: it falls, or sticks again in what it still touches. First it
/// is moved clear of the block it sticks in, and one that has a block behind it stays
/// there (`mobs/pushed.json`). A cushion breaks, and shulkers see to themselves
/// (`mob::life::shulker`).
///
/// Provisional: that a push ends at the blocks in a mob's way too, as any other move
/// does. The sweeps have no mob with a block behind it. Without this a block coming down
/// on a mob put it under the floor, and it fell out of the world. That a cushion leaves
/// its item.
pub(crate) fn push_actors(world: &mut World) {
    use crate::entity::components::{OnGround, PhysicsBody, Player, Position, Projectile};
    use crate::entity::definition::components::RawCollisionBox;
    use crate::entity::mob::MobKind;
    use crate::entity::mob::components::Pushable;
    use crate::entity::mob::life::shulker::Shell;
    use crate::entity::player_life::authority::{movable_players, move_player};
    use crate::entity::projectile::Stuck;
    use crate::entity::solid;
    use crate::registry::collision::Aabb;
    let Some(pushes) = world
        .get_resource::<Redstone>()
        .map(Redstone::actor_pushes)
        .filter(|pushes| !pushes.is_empty())
    else {
        return;
    };
    for (player, aabb) in movable_players(world) {
        let (push, thrown) = super::piston_actors::player_moved(&aabb, &pushes);
        if push != glam::DVec3::ZERO {
            move_player(world, player, push, thrown);
        }
    }
    break_cushions(world, &pushes);
    let mut actors = world.query_filtered::<(Entity, &Position, &PhysicsBody), (
        Without<Player>,
        Without<Shell>,
        Without<Cushion>,
    )>();
    let bodies =
        actors
            .iter(world)
            .filter(|(_, _, body)| body.collides)
            .map(|(actor, position, body)| {
                let aabb = Aabb::from_feet(position.0, body.width, body.height);
                (actor, aabb)
            });
    let mut boxes: Vec<(Entity, Aabb)> = bodies.collect();
    let mut projectiles = world.query_filtered::<
        (Entity, &Position, &RawCollisionBox, &Pushable),
        (With<Projectile>, Without<PhysicsBody>),
    >();
    boxes.extend(
        projectiles
            .iter(world)
            .filter(|(.., pushable)| pushable.by_block)
            .map(|(actor, position, size, _)| {
                let (width, height) = (f64::from(size.width), f64::from(size.height));
                (actor, Aabb::from_feet(position.0, width, height))
            }),
    );
    // `carry_once` marks the second and last tick of a move.
    let last = pushes.iter().any(|push| push.carry_once);
    for (actor, aabb) in boxes {
        let slips = world
            .get::<MobKind>(actor)
            .is_some_and(|kind| matches!(kind.0.actor_type, Some(ActorType::Bat | ActorType::Npc)));
        let way = if slips {
            super::piston_actors::squeezed
        } else {
            super::piston_actors::moved
        };
        if way(&aabb, &pushes) == glam::DVec3::ZERO {
            continue;
        }
        let sticks = world.get::<Stuck>(actor).is_some();
        let out = if sticks {
            out_of_blocks(world, &aabb, &pushes)
        } else {
            glam::DVec3::ZERO
        };
        let aabb = aabb.offset(out);
        let push = way(&aabb, &pushes);
        let moved = solid::room(world, aabb, push, &[]);
        if let Some(mut position) = world.get_mut::<Position>(actor) {
            position.0 += out + moved;
        }
        // Held between the pusher and a block it stays where it is.
        let held = (push - moved).length_squared() > 1e-12;
        if last && sticks && !held {
            world
                .entity_mut(actor)
                .insert(OnGround(false))
                .remove::<Stuck>();
        }
    }
}

/// The cushions one of `pushes` pushes at break.
fn break_cushions(world: &mut World, pushes: &[ActorPush]) {
    use crate::entity::components::{PhysicsBody, Position};
    use crate::registry::collision::Aabb;
    let mut cushions = world.query_filtered::<(Entity, &Position, &PhysicsBody), With<Cushion>>();
    let broken: Vec<Entity> = cushions
        .iter(world)
        .filter(|(_, position, body)| {
            let aabb = Aabb::from_feet(position.0, body.width, body.height);
            super::piston_actors::touched(&aabb, pushes)
        })
        .map(|(cushion, ..)| cushion)
        .collect();
    for cushion in broken {
        crate::entity::cushion::shatter(world, cushion, true);
    }
}

/// The way out of the blocks something with box `aabb` sticks in, but for the piston's
/// own and those it moves, which push it.
fn out_of_blocks(
    world: &World,
    aabb: &crate::registry::collision::Aabb,
    pushes: &[ActorPush],
) -> glam::DVec3 {
    use crate::registry::collision::{Aabb, block_collision_aabbs};
    let (min, max) = (
        aabb.min.floor().as_ivec3(),
        (aabb.max.ceil() - 1.0).as_ivec3(),
    );
    let mut out = glam::DVec3::ZERO;
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                let cell = IVec3::new(x, y, z);
                let corner = cell.as_dvec3();
                let whole = Aabb::new(corner, corner + 1.0);
                let Some(state) = world
                    .block_at(cell)
                    .filter(|_| !super::piston_actors::touched(&whole, pushes))
                else {
                    continue;
                };
                for shape in block_collision_aabbs(state) {
                    out += super::piston_actors::way_out(&aabb.offset(out), &shape.offset(corner));
                }
            }
        }
    }
    out
}

/// Press and release the pressure plates actors touch (`super::plates`),
/// before the circuit steps: a plate's change is an outside change.
pub(crate) fn press_plates(world: &mut World) {
    // In the first tick the circuit has not stepped yet, and would never hear
    // of a plate that is pressed in it.
    has_circuit(world);
    let now = world
        .get_resource::<crate::ecs::resources::TickCounter>()
        .map_or(0, |ticks| ticks.current);
    let pressers = pressers(world);
    let mut candidates: std::collections::HashSet<IVec3> = world
        .get_resource::<Plates>()
        .map(|plates| plates.pressed().collect())
        .unwrap_or_default();
    let air = *crate::world::chunk::blocks::AIR;
    let pressable = |pos: &IVec3| {
        let state = world.block_at(*pos).filter(|state| *state != air);
        let entry = state.and_then(|state| world.registry().get_by_runtime_id(state));
        entry.is_some_and(|entry| PlateKind::of(&entry.string_id).is_some())
    };
    for presser in &pressers {
        let min = presser.aabb.min.floor().as_ivec3();
        let max = presser.aabb.max.floor().as_ivec3();
        for x in min.x..=max.x {
            for z in min.z..=max.z {
                for y in min.y..=min.y.max(max.y.min(min.y + 1)) {
                    candidates.extend(Some(IVec3::new(x, y, z)).filter(pressable));
                }
            }
        }
    }
    let mut plates = world.remove_resource::<Plates>().unwrap_or_default();
    super::plates::press(
        world,
        &mut plates,
        now,
        candidates,
        &pressers,
        changed_by_actors,
    );
    world.insert_resource(plates);
}

/// A plate, string or hook actors changed: stored and announced, with the
/// block updates of a change (not of a placement).
fn changed_by_actors(world: &mut World, pos: IVec3, state: u32) {
    let before = world.block_at(pos);
    crate::server::game::blocks::write_block(world, pos, state, false);
    if let Some(sound) = before.and_then(|before| plate_sound(world, before, state)) {
        let at = pos.as_dvec3() + glam::DVec3::new(0.5, 0.1, 0.5);
        let data = crate::server::game::types::block_network_ids(world).to_wire(state);
        crate::entity::mob::net::sound::play_level_sound(world, None, at, sound, data as i32);
    }
    crate::server::game::block_update::world_changed(world, pos, false);
}

/// The sound of a pressure plate that goes from `before` to `after`. BDS 1.26.51 sends
/// the click of one that is pressed; that of one let go is provisional, and that a
/// weighted plate clicks for its first and last actor only.
fn plate_sound(world: &World, before: u32, after: u32) -> Option<&'static str> {
    let block = world.registry().get_by_runtime_id(after)?;
    if !block.string_id.ends_with("_pressure_plate") {
        return None;
    }
    let signal = |state| match block.state_value(state, "redstone_signal") {
        Some(crate::registry::block::StateValue::Int(signal)) => signal,
        _ => 0,
    };
    match (signal(before) > 0, signal(after) > 0) {
        (false, true) => Some("pressure_plate.click_on"),
        (true, false) => Some("pressure_plate.click_off"),
        _ => None,
    }
}

/// Ticks from a player cutting string to its hooks letting go of the line
/// (Java Edition; not measured on BDS).
const CUT_TICKS: u64 = 10;

/// Bring the line of the hook at `pos` up to date: the tick due there. Whether
/// `entry` is a hook.
pub(super) fn hook_due(world: &mut World, pos: IVec3, entry: &BlockEntry) -> bool {
    if entry.string_id != tripwire::HOOK {
        return false;
    }
    for (at, next) in tripwire::update_lines(&*world, &[pos]) {
        changed_by_actors(world, at, next);
    }
    true
}

/// A player broke the block `state` at `pos`, `sheared` with shears. String of a
/// line that was whole gives a pulse as it goes, unless it is sheared, and the
/// line comes apart a moment later.
pub(crate) fn string_cut(world: &mut World, pos: IVec3, state: u32, sheared: bool) {
    if !world.contains_resource::<BlockRegistryResource>() {
        return;
    }
    if !world.registry().is(state, BlockId::TRIP_WIRE) {
        return;
    }
    for (hook, next) in tripwire::pulled(&*world, pos) {
        if !sheared {
            changed_by_actors(world, hook, next);
        }
        crate::server::game::scheduled::schedule(world, hook, CUT_TICKS);
    }
}

/// The block `state` at `pos` broke: what a hook held comes apart.
pub(crate) fn hook_gone(world: &mut World, pos: IVec3, state: u32) {
    if !world.registry().is(state, BlockId::TRIPWIRE_HOOK) {
        return;
    }
    for (at, next) in tripwire::without_hook(&*world, pos, state) {
        changed_by_actors(world, at, next);
    }
}

#[cfg(test)]
mod tests {
    use bevy_ecs::message::Messages;
    use bevy_ecs::prelude::*;
    use glam::IVec3;

    use super::tick_redstone;
    use crate::registry::BlockRegistry;
    use crate::registry::block::StateValue;
    use crate::server::game::blocks::{block_at, set_block};
    use crate::world::ecs::{BlockBroadcastEvent, ChunkData, ChunkManager, ChunkPosition};

    fn id(name: &str) -> u32 {
        BlockRegistry::vanilla()
            .default_state_id_by_name(name)
            .unwrap()
    }

    fn name(world: &World, pos: IVec3) -> String {
        let state = block_at(world, (pos.x, pos.y, pos.z)).unwrap();
        BlockRegistry::vanilla()
            .get_by_runtime_id(state)
            .unwrap()
            .string_id
            .clone()
    }

    /// The live world: a block set through the game's block path reaches the
    /// circuit, which lights dust and a lamp in its first update.
    #[test]
    fn redstone_block_lights_dust_and_lamp_in_the_live_world() {
        let mut world = World::new();
        world.insert_resource(ChunkManager::new(
            crate::world::WorldConfig::void_spawn_platform(1),
        ));
        world.insert_resource(crate::server::game::types::BlockRegistryResource(
            std::sync::Arc::new(BlockRegistry::vanilla().clone()),
        ));
        world.insert_resource(crate::server::game::redstone::CircuitTable(
            std::sync::Arc::new(
                crate::server::game::redstone::kinds::Table::build(BlockRegistry::vanilla())
                    .unwrap(),
            ),
        ));
        world.insert_resource(Messages::<BlockBroadcastEvent>::default());
        let mut chunk = crate::world::chunk::Chunk::new(0, 0);
        for x in 0..8 {
            chunk.set_block(x, 64, 1, id("minecraft:stone"));
        }
        let chunk = world.spawn(ChunkData::new(chunk)).id();
        world
            .resource_mut::<ChunkManager>()
            .insert(ChunkPosition::new(0, 0), chunk);
        let (dust, lamp) = (IVec3::new(3, 65, 1), IVec3::new(4, 65, 1));
        set_block(&mut world, dust, id("minecraft:redstone_wire"), false);
        set_block(&mut world, lamp, id("minecraft:redstone_lamp"), false);
        tick_redstone(&mut world);
        tick_redstone(&mut world);
        set_block(
            &mut world,
            IVec3::new(2, 65, 1),
            id("minecraft:redstone_block"),
            false,
        );
        // Tick 3 hides the change; tick 4 is the next update.
        tick_redstone(&mut world);
        assert_eq!(name(&world, lamp), "minecraft:redstone_lamp");
        tick_redstone(&mut world);
        assert_eq!(name(&world, lamp), "minecraft:lit_redstone_lamp");
        let state = block_at(&world, (dust.x, dust.y, dust.z)).unwrap();
        let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        assert_eq!(
            entry.state_value(state, "redstone_signal"),
            Some(StateValue::Int(15))
        );
    }

    /// A running server presses a wooden plate under a dropped item and lights
    /// the lamp behind it, and a stone plate ignores the item (the plate rules
    /// of `redstone::plates`, replayed against BDS in `redstone/tests.rs`).
    #[test]
    fn a_dropped_item_presses_a_wooden_plate_in_a_running_server() {
        use crate::world::chunk::Chunk;

        let mut server = crate::GameServer::with_config(crate::ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..crate::ServerConfig::default()
        });
        {
            let world = server.ecs.world_mut();
            let mut column = Chunk::new(0, 0);
            for x in 0..16 {
                for z in 0..16 {
                    column.set_block(x, 63, z, id("minecraft:stone"));
                }
            }
            let chunk = world.spawn(ChunkData::new(column)).id();
            world
                .resource_mut::<ChunkManager>()
                .insert(ChunkPosition::new(0, 0), chunk);
            set_block(
                world,
                IVec3::new(4, 64, 4),
                id("minecraft:wooden_pressure_plate"),
                false,
            );
            set_block(
                world,
                IVec3::new(5, 64, 4),
                id("minecraft:redstone_lamp"),
                false,
            );
            set_block(
                world,
                IVec3::new(8, 64, 4),
                id("minecraft:stone_pressure_plate"),
                false,
            );
        }
        for _ in 0..4 {
            server.tick();
        }
        for x in [4.5, 8.5] {
            let world = server.ecs.world_mut();
            let item = crate::entity::spawn_item_drop(
                world,
                glam::DVec3::new(x, 64.1, 4.5),
                crate::item::test_support::stack("minecraft:stone", 1),
                None,
            )
            .expect("an item");
            // Dropped straight down (a drop scatters at random otherwise).
            world
                .get_mut::<crate::entity::components::Velocity>(item)
                .expect("an item moves")
                .0 = glam::DVec3::ZERO;
        }
        for _ in 0..40 {
            server.tick();
        }
        let world = server.ecs.world_mut();
        let signal = |pos: IVec3| {
            let state = block_at(world, (pos.x, pos.y, pos.z)).unwrap();
            let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
            entry.state_value(state, "redstone_signal")
        };
        use crate::registry::block::StateValue;
        assert_eq!(signal(IVec3::new(4, 64, 4)), Some(StateValue::Int(1)));
        assert_eq!(signal(IVec3::new(8, 64, 4)), Some(StateValue::Int(0)));
        let lamp = block_at(world, (5, 64, 4)).unwrap();
        assert_eq!(lamp, id("minecraft:lit_redstone_lamp"));
    }
}
