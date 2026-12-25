//! Random play: three players act at once in a [`Room`] full of containers,
//! stations and animals, and after every tick all items are counted.
//!
//! Each step sends the packets of one to six actions into one tick, half of the
//! time all at the same block, with hostile variants among them (wrong stack
//! ids, absurd amounts, crafts that do not pay or take twice), and lets
//! explosions, deaths, leaves and reloads fall into the same tick. Then each
//! kind of [`census::worth`](super::census::worth) may only have changed by what
//! [`allowed`] says. A failure names the seed, the step, its actions and where
//! the items were before and after.
//!
//! What the rules let come and go: food that is eaten, fuel that burns, gold a
//! piglin is paid with (and the potion it may pay back), a blown-up block, a
//! sword ground into another, lapis for an enchantment, a block that needs a
//! better tool than a hand. The despawn timer is held back; loot is not counted.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::types::{
    EnumsItemReleaseInventoryTransactionActionType as Release,
    EnumsItemUseInventoryTransactionActionType as Use,
    EnumsItemUseOnActorInventoryTransactionActionType as Touch, EnumsPlayerActionType,
    EnumsPlayerRespawnState, InventoryTransaction, InventoryTransactionPacketTransaction,
    ItemReleaseInventoryTransaction, ItemUseInventoryTransaction, NormalTransactionData,
    PlayerBlockActionData,
};
use jolyne::valentine::{
    BlockPos, CerealizerNetworkItemStackDescriptorSerializedData as WireItem,
    EnumsContainerEnumName as Name, EnumsInteractPacketPayloadAction, EnumsInventorySourceType,
    InteractPacket, InventoryAction, InventorySource, ItemStackRequestCerealConsumeActionData,
    ItemStackRequestCerealCraftRecipeActionData,
    ItemStackRequestCerealCraftRecipeOptionalActionData,
    ItemStackRequestCerealCraftRepairAndDisenchantActionData, ItemStackRequestCerealDropActionData,
    ItemStackRequestCerealPlaceActionData, ItemStackRequestCerealSlotInfoData,
    ItemStackRequestCerealSwapActionData,
    ItemStackRequestPacketDataRequestDataActionsItem as Action, MobEquipmentPacket, RespawnPacket,
    TypedServerNetIdstructRecipeNetIdTag,
};
use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};

use super::census::{Kind, Snapshot, worth};
use super::{GROUND, INSIDE, Room, Slot, in_room, slot, state, state_with, take};
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::entity::components::{
    DespawnTimer, Experience, Health, Hunger, MainInventory, Position, ScreenKind, StationKind,
};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::mob::components::EnvironmentSensorConfig;
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::entity::player_life::{Dead, kill_player};
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use crate::server::game::containers::triggered;
use crate::server::game::explosion::{Blast, explode};
use crate::server::game::inventory::stations::enchanting::PlayerEnchanting;
use crate::server::game::inventory::test_support::recipe_id;
use crate::server::game::item_use::ItemUsing;
use crate::server::game::packet_queues::{BlockAction, BlockPacketQueue};
use crate::server::game::respawn_anchor::anchor_blast;

const PLAYERS: u64 = 3;
/// The top face of a block click.
const TOP: u8 = 1;
/// Steps between two rounds of putting back what the play used up.
const RESTOCK: usize = 40;

fn at(x: i32, y: i32, z: i32) -> IVec3 {
    IVec3::new(x, y, z)
}

/// The blocks the room is built with.
fn fixtures() -> Vec<(IVec3, u32)> {
    let facing = |name, side| state_with(name, "facing_direction", StateValue::Int(side));
    let y = GROUND;
    vec![
        (at(3, y, 3), state("minecraft:chest")),
        (at(3, y, 6), state("minecraft:barrel")),
        (at(3, y, 9), state("minecraft:furnace")),
        (at(3, y, 12), state("minecraft:anvil")),
        (at(6, y, 3), state("minecraft:undyed_shulker_box")),
        (at(6, y, 6), state("minecraft:grindstone")),
        (at(6, y, 9), state("minecraft:crafting_table")),
        (at(6, y, 12), facing("minecraft:frame", 1)),
        // A chest over a hopper over a barrel.
        (at(9, y, 3), state("minecraft:barrel")),
        (at(9, y + 1, 3), facing("minecraft:hopper", 0)),
        (at(9, y + 2, 3), state("minecraft:chest")),
        (at(9, y, 6), state("minecraft:enchanting_table")),
        (at(9, y, 9), state("minecraft:lectern")),
        (at(9, y, 12), state("minecraft:jukebox")),
        (at(12, y, 3), state("minecraft:ender_chest")),
        (at(13, y, 4), state("minecraft:flower_pot")),
        // A dropper into a chest, and a dispenser into the open.
        (DROPPER, facing("minecraft:dropper", 5)),
        (at(13, y, 6), state("minecraft:chest")),
        (DISPENSER, facing("minecraft:dispenser", 4)),
        (at(12, y, 12), state("minecraft:soul_campfire")),
    ]
}

const DROPPER: IVec3 = IVec3::new(12, GROUND, 6);
const DISPENSER: IVec3 = IVec3::new(12, GROUND, 9);

const ANIMALS: [&str; 4] = [
    "minecraft:pig",
    "minecraft:cow",
    "minecraft:sheep",
    "minecraft:piglin",
];
/// What a piglin becomes outside the nether.
const UNDEAD: &str = "minecraft:zombie_pigman";
const HARMING: i16 = 23;

/// What players are given.
static SUPPLIES: [(&str, u8); 24] = [
    ("minecraft:oak_log", 8),
    ("minecraft:oak_planks", 16),
    ("minecraft:stick", 8),
    ("minecraft:chest", 2),
    ("minecraft:gold_ingot", 12),
    ("minecraft:gold_block", 2),
    ("minecraft:gold_nugget", 20),
    ("minecraft:raw_gold", 5),
    ("minecraft:bucket", 2),
    ("minecraft:water_bucket", 1),
    ("minecraft:potato", 16),
    ("minecraft:bread", 8),
    ("minecraft:sand", 12),
    ("minecraft:saddle", 1),
    ("minecraft:lead", 4),
    ("minecraft:shears", 1),
    ("minecraft:music_disc_cat", 1),
    ("minecraft:writable_book", 1),
    ("minecraft:frame", 2),
    ("minecraft:dandelion", 3),
    ("minecraft:undyed_shulker_box", 1),
    ("minecraft:diamond_sword", 1),
    ("minecraft:lapis_lazuli", 16),
    ("minecraft:potion", 1),
];

/// A grid recipe of one ingredient that keeps its worth.
struct Recipe {
    id: &'static str,
    ingredient: &'static str,
    cells: u8,
    makes: u8,
}

const fn recipe(id: &'static str, ingredient: &'static str, cells: u8, makes: u8) -> Recipe {
    Recipe {
        id,
        ingredient,
        cells,
        makes,
    }
}

static RECIPES: [Recipe; 5] = [
    recipe("minecraft:oak_planks", "minecraft:oak_log", 1, 4),
    recipe("minecraft:gold_nugget", "minecraft:gold_ingot", 1, 9),
    recipe(
        "minecraft:gold_ingot_from_block",
        "minecraft:gold_block",
        1,
        9,
    ),
    recipe("minecraft:gold_block", "minecraft:gold_ingot", 9, 1),
    recipe(
        "minecraft:gold_ingot_from_nuggets",
        "minecraft:gold_nugget",
        9,
        1,
    ),
];

/// What happened in a step that lets items come or go.
#[derive(Default)]
struct Facts {
    actions: i64,
    exploded: bool,
    /// Station crafts that may have used up inputs.
    stations: i64,
    /// Worth of the blocks broken that drop nothing by hand.
    broken: BTreeMap<Kind, i64>,
}

struct Play {
    rng: StdRng,
    log: Vec<String>,
    facts: Facts,
    /// Seats that leave after this tick.
    leaving: Vec<usize>,
}

/// How much of each kind a step may lose and win.
fn allowed(
    facts: &Facts,
    before: &Snapshot,
    after: &Snapshot,
) -> (BTreeMap<Kind, i64>, BTreeMap<Kind, i64>) {
    let mut loss = facts.broken.clone();
    let mut lose = |kind: Kind, units: i64| *loss.entry(kind).or_default() += units;
    // Eaten by players, one each, and fed to animals.
    for food in ["bread", "potato"] {
        lose(food, facts.actions + PLAYERS as i64);
    }
    // The dearest fuel there is, a chest.
    let burnt = after.furnaces.iter().filter(|furnace| furnace.started);
    lose("wood", 16 * burnt.count() as i64);
    lose("gold", 9 * before.owed);
    lose("sword", facts.stations);
    lose("lapis", 3 * facts.stations);
    if facts.exploded {
        for (kind, units) in &before.blocks {
            lose(*kind, *units);
        }
    }
    let gear = before.furnaces.iter().filter(|f| f.smelts_gear).count();
    let gain = BTreeMap::from([("bottle", before.owed), ("gold", gear as i64)]);
    (loss, gain)
}

/// Play `steps` steps from `seed`.
fn play(seed: u64, steps: usize) {
    in_room(PLAYERS, seed, move |room| {
        let mut play = Play {
            rng: StdRng::seed_from_u64(seed),
            log: Vec::new(),
            facts: Facts::default(),
            leaving: Vec::new(),
        };
        let mut moved = 0;
        for step in 0..steps {
            if step % RESTOCK == 0 {
                restock(room, &mut play);
            }
            freshen(room);
            let before = room.snapshot();
            play.log.clear();
            play.facts = Facts::default();
            let focus = play.rng.gen_bool(0.5).then(|| spot(&mut play.rng));
            for _ in 0..play.rng.gen_range(1..=6) {
                act(room, &mut play, focus);
                play.facts.actions += 1;
            }
            room.tick();
            for seat in std::mem::take(&mut play.leaving) {
                room.leave(seat);
            }
            let after = room.snapshot();
            check(seed, step, &play, &before, &after);
            moved += usize::from(before.items != after.items);
        }
        // Play in which nothing ever happens would find nothing.
        assert!(
            moved * 10 > steps,
            "seed {seed}: items moved in {moved} of {steps} steps"
        );
    });
}

fn check(seed: u64, step: usize, play: &Play, before: &Snapshot, after: &Snapshot) {
    let (loss, gain) = allowed(&play.facts, before, after);
    let (was, is) = (before.items.totals(), after.items.totals());
    let of = |amounts: &BTreeMap<Kind, i64>, kind: Kind| amounts.get(kind).copied().unwrap_or(0);
    let mut kinds: Vec<Kind> = was.keys().chain(is.keys()).copied().collect();
    kinds.sort_unstable();
    kinds.dedup();
    for kind in kinds {
        let change = of(&is, kind) - of(&was, kind);
        let (loss, gain) = (of(&loss, kind), of(&gain, kind));
        assert!(
            (-loss..=gain).contains(&change),
            "seed {seed}, step {step}: {kind} changed by {change}, from {} (the rules allow -{loss} to +{gain}).\n\
             Where it was and is: {:#?}\nThe step:\n  {}",
            of(&was, kind),
            before.items.moved(&after.items, kind),
            play.log.join("\n  "),
        );
    }
}

fn spot(rng: &mut StdRng) -> IVec3 {
    let fixtures = fixtures();
    fixtures[rng.gen_range(0..fixtures.len())].0
}

fn floor_cell(rng: &mut StdRng) -> IVec3 {
    at(rng.gen_range(INSIDE), GROUND, rng.gen_range(INSIDE))
}

/// A cell on the floor diagonal to `pos`, from where its block is in reach.
fn beside(rng: &mut StdRng, pos: IVec3) -> IVec3 {
    let mut step = || if rng.r#gen() { 1 } else { -1 };
    let inside = |value: i32| value.clamp(INSIDE.start, INSIDE.end - 1);
    at(inside(pos.x + step()), GROUND, inside(pos.z + step()))
}

/// Put back the blocks, animals and items the play used up. Not part of a step:
/// the count starts after it.
fn restock(room: &mut Room, play: &mut Play) {
    let air = *crate::world::chunk::blocks::AIR;
    let registry = BlockRegistry::vanilla();
    for x in INSIDE {
        for z in INSIDE {
            for y in GROUND..GROUND + 4 {
                if registry.liquid_state(room.block(at(x, y, z))).is_some() {
                    set_block(room.world(), at(x, y, z), air, false);
                }
            }
        }
    }
    for (pos, state) in fixtures() {
        if room.block(pos) == air {
            room.build(pos, state);
        }
    }
    let alive: Vec<String> = animals(room).into_iter().map(|(_, name)| name).collect();
    for name in ANIMALS {
        if alive.iter().any(|alive| alive == name) {
            continue;
        }
        let feet = floor_cell(&mut play.rng).as_dvec3() + glam::DVec3::new(0.5, 0.0, 0.5);
        let world = room.world();
        let animal = spawn_mob(world, name, feet, 0.0, SpawnCause::Spawned).expect(name);
        apply_pending_definitions(world);
        // A piglin turns undead outside the nether.
        world.entity_mut(animal).remove::<EnvironmentSensorConfig>();
    }
    for seat in 0..room.seats.len() {
        let Some(player) = room.seats[seat].player else {
            continue;
        };
        for _ in 0..5 {
            let main = &room.world().get::<MainInventory>(player).unwrap().0;
            let Some(empty) = main.first_empty() else {
                break;
            };
            let (item, count) = SUPPLIES[play.rng.gen_range(0..SUPPLIES.len())];
            let mut stack = room.stack(item, count);
            if item == "minecraft:potion" {
                stack = stack.with_damage(HARMING);
            }
            room.give(seat, empty, stack);
        }
    }
}

/// Living animals, with their identifiers.
fn animals(room: &mut Room) -> Vec<(Entity, String)> {
    let world = room.world();
    let mut mobs = world.query_filtered::<(Entity, &MobKind), Without<Dead>>();
    let mobs = mobs.iter(world);
    let mut mobs: Vec<_> = mobs
        .map(|(mob, kind)| (mob, kind.0.identifier.to_string()))
        .collect();
    mobs.sort();
    mobs
}

/// Between steps: players stay fed and alive (one that drinks its potion
/// barely), nothing despawns, and no piglin stays undead.
fn freshen(room: &mut Room) {
    for (mob, name) in animals(room) {
        if name == UNDEAD {
            room.world().despawn(mob);
        }
    }
    let world = room.world();
    let mut timers = world.query::<&mut DespawnTimer>();
    for mut timer in timers.iter_mut(world) {
        *timer = DespawnTimer::default();
    }
    let players: Vec<Entity> = room.seats.iter().filter_map(|seat| seat.player).collect();
    for player in players {
        let world = room.world();
        if world.get::<Dead>(player).is_some() {
            continue;
        }
        let drinks = world.get::<ItemUsing>(player).is_some();
        let mut health = world.get_mut::<Health>(player).unwrap();
        health.current = if drinks { 1.0 } else { health.max };
        let mut hunger = world.get_mut::<Hunger>(player).unwrap();
        (hunger.food_level, hunger.saturation) = (10, 0.0);
        world.get_mut::<Experience>(player).unwrap().level = 30;
    }
}

/// One thing somebody does, or that happens, in the coming tick.
fn act(room: &mut Room, play: &mut Play, focus: Option<IVec3>) {
    let seat = play.rng.gen_range(0..room.seats.len());
    let Some(player) = room.seats[seat].player else {
        if play.rng.gen_bool(0.3) {
            play.log.push(format!("player {seat} joins"));
            room.join(seat);
        }
        return;
    };
    if room.world().get::<Dead>(player).is_some() && play.rng.gen_bool(0.5) {
        play.log.push(format!("player {seat} respawns"));
        let ready = RespawnPacket {
            state: EnumsPlayerRespawnState::Clientreadytospawn,
            ..Default::default()
        };
        return room.send(seat, ready);
    }
    let pos = focus.unwrap_or_else(|| spot(&mut play.rng));
    match play.rng.gen_range(0..100) {
        0..30 => rearrange(room, play, seat),
        30..42 => craft(room, play, seat),
        42..55 => click(room, play, seat, pos),
        55..60 => {
            play.log.push(format!("player {seat} closes its window"));
            room.close(seat);
        }
        60..67 => {
            let slot = play.rng.gen_range(0..9);
            play.log.push(format!("player {seat} selects slot {slot}"));
            let select = MobEquipmentPacket {
                slot,
                selected_slot: slot,
                ..Default::default()
            };
            room.send(seat, select);
        }
        67..76 => touch(room, play, seat),
        76..81 => use_in_air(room, play, seat),
        81..84 => {
            play.log.push(format!("player {seat} hits {pos}"));
            let cell = beside(&mut play.rng, pos);
            room.stand(seat, cell);
            let hit = PlayerBlockActionData {
                player_action_type: EnumsPlayerActionType::Startdestroyblock,
                position: block_pos(pos),
                facing: 1,
            };
            let mut queue = room.world().resource_mut::<BlockPacketQueue>();
            queue
                .0
                .push((player, BlockAction::AuthInputActions(vec![hit])));
        }
        84..87 => break_block(room, play, seat, pos),
        87..91 => {
            let pos = *[DROPPER, DISPENSER].choose(&mut play.rng).unwrap();
            play.log.push(format!("power reaches {pos}"));
            triggered(room.world(), pos);
        }
        91 => {
            play.log.push(format!("something explodes at {pos}"));
            play.facts.exploded = true;
            let blast = Blast {
                power: 3.0,
                causes_fire: false,
                ..anchor_blast(pos)
            };
            explode(room.world(), &blast);
        }
        92 => {
            play.log.push(format!("player {seat} dies"));
            kill_player(room.world(), player);
        }
        93 => {
            if !play.leaving.contains(&seat) {
                play.log.push(format!("player {seat} leaves"));
                play.leaving.push(seat);
            }
        }
        94 => {
            play.log.push("the room loads as it was saved".into());
            room.reload();
        }
        95..97 => {
            play.log.push(format!("player {seat} opens its inventory"));
            open_inventory(room, seat);
        }
        _ => {
            let cell = floor_cell(&mut play.rng);
            play.log.push(format!("player {seat} goes to {cell}"));
            room.stand(seat, cell);
        }
    }
}

fn block_pos(pos: IVec3) -> BlockPos {
    BlockPos {
        x: pos.x,
        y: pos.y,
        z: pos.z,
    }
}

fn open_inventory(room: &mut Room, seat: usize) {
    let open = InteractPacket {
        action: EnumsInteractPacketPayloadAction::Openinventory,
        ..Default::default()
    };
    room.send(seat, open);
}

/// Click a fixture, or put something on the floor.
fn click(room: &mut Room, play: &mut Play, seat: usize, pos: IVec3) {
    let (_, held) = room.held(seat);
    // Glass that is placed cannot be taken back.
    if held.item_id() == "minecraft:glass" {
        return;
    }
    let pos = if play.rng.gen_bool(0.7) {
        pos
    } else {
        floor_cell(&mut play.rng) - IVec3::Y
    };
    let cell = beside(&mut play.rng, pos);
    room.stand(seat, cell);
    play.log.push(format!(
        "player {seat} clicks {pos} with {} x{}",
        held.item_id(),
        held.count
    ));
    room.click(seat, pos, TOP);
}

/// Break the block at `pos`, or one that somebody placed.
fn break_block(room: &mut Room, play: &mut Play, seat: usize, pos: IVec3) {
    let pos = if play.rng.gen_bool(0.4) {
        pos
    } else {
        floor_cell(&mut play.rng)
    };
    let state = room.block(pos);
    if state == *crate::world::chunk::blocks::AIR {
        return;
    }
    let cell = beside(&mut play.rng, pos);
    room.stand(seat, cell);
    let name = &BlockRegistry::vanilla()
        .get_by_runtime_id(state)
        .unwrap()
        .string_id;
    play.log
        .push(format!("player {seat} breaks {name} at {pos}"));
    if matches!(name.as_str(), "minecraft:gold_block" | "minecraft:glass")
        && let Some((kind, units)) = worth(name)
    {
        *play.facts.broken.entry(kind).or_default() += units;
    }
    // What the plugin manager gets once a break's time is up.
    let entity = room.player(seat);
    let broken = ServerEvent::BlockBreak {
        entity,
        player_id: String::new(),
        position: (pos.x, pos.y, pos.z),
        block_id: state,
    };
    room.world().resource_mut::<EventBuffer>().push(broken);
}

/// Use or hit an animal with what is in the hand.
fn touch(room: &mut Room, play: &mut Play, seat: usize) {
    let animals = animals(room);
    let Some((mob, name)) = animals.choose(&mut play.rng) else {
        return;
    };
    let feet = room.world().get::<Position>(*mob).unwrap().0;
    let cell = beside(&mut play.rng, feet.floor().as_ivec3());
    room.stand(seat, cell);
    let hits = name != "minecraft:piglin" && play.rng.gen_bool(0.2);
    let how = if hits { Touch::Attack } else { Touch::Interact };
    let (_, held) = room.held(seat);
    play.log.push(format!(
        "player {seat} {} the {name} with {}",
        if hits { "hits" } else { "uses" },
        held.item_id()
    ));
    room.touch(seat, *mob, how);
}

/// Start, end or stop using what is in the hand.
fn use_in_air(room: &mut Room, play: &mut Play, seat: usize) {
    let (slot, held) = room.held(seat);
    let slot = i32::from(slot);
    let what = play.rng.gen_range(0..4);
    play.log.push(format!(
        "player {seat} {} {}",
        ["uses", "uses", "finishes using", "lets go of"][what],
        held.item_id()
    ));
    let release = |action_type| {
        InventoryTransactionPacketTransaction::ItemReleaseInventoryTransaction(
            ItemReleaseInventoryTransaction {
                action_type,
                slot,
                ..Default::default()
            },
        )
    };
    let transaction = match what {
        2 => release(Release::Use),
        3 => release(Release::Release),
        _ => InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(Box::new(
            ItemUseInventoryTransaction {
                action_type: Use::Use,
                slot,
                ..Default::default()
            },
        )),
    };
    room.transact(seat, transaction);
}

/// Move, split, swap and drop stacks between the slots of the open screen.
fn rearrange(room: &mut Room, play: &mut Play, seat: usize) {
    if play.rng.gen_bool(0.1) {
        return legacy_move(room, play, seat);
    }
    let slots = room.slots(seat);
    let filled: Vec<&Slot> = slots.iter().filter(|slot| !slot.stack.is_empty()).collect();
    let rng = &mut play.rng;
    let mut actions = Vec::new();
    for _ in 0..rng.gen_range(1..=3) {
        let from = match filled.choose(rng) {
            Some(filled) if rng.gen_bool(0.9) => *filled,
            _ => slots.choose(rng).expect("every screen has slots"),
        };
        let to = slots.choose(rng).expect("every screen has slots");
        let amount = match rng.gen_range(0..10) {
            0 => 0,
            1 => u8::MAX,
            2 => rng.r#gen(),
            _ => rng.gen_range(1..=from.stack.count.max(1)),
        };
        let [source, destination] = [from, to].map(|slot| {
            if rng.gen_bool(0.95) {
                slot.info()
            } else {
                slot.with_id(rng.gen_range(-9..200))
            }
        });
        let (action, name) = match rng.gen_range(0..10) {
            0..5 => (take(amount, source, destination), "takes"),
            5..7 => (place(amount, source, destination), "places"),
            7 | 8 => (swap(source, destination), "swaps"),
            _ => (drop_some(amount, source), "drops"),
        };
        play.log.push(format!(
            "player {seat} {name} {amount} of {} x{} from {:?} {} (to {:?} {})",
            from.stack.item_id(),
            from.stack.count,
            from.name,
            from.slot,
            to.name,
            to.slot
        ));
        actions.push(action);
    }
    room.request(seat, &[], |_| actions);
}

/// Swap two inventory slots the old way, or claim to have got one for nothing.
fn legacy_move(room: &mut Room, play: &mut Play, seat: usize) {
    let player = room.player(seat);
    let world = room.world();
    let ids = crate::server::game::types::block_network_ids(world);
    let main = &world.get::<MainInventory>(player).unwrap().0;
    let [a, b] = [0; 2].map(|_: i32| play.rng.gen_range(0..main.size()));
    let [in_a, in_b] = [a, b].map(|slot| {
        crate::server::game::inventory::wire_item(main.item(slot).unwrap(), ids).unwrap_or_default()
    });
    let change = |slot: usize, from: &WireItem, to: &WireItem| InventoryAction {
        source: InventorySource {
            source_type: EnumsInventorySourceType::Containerinventory,
            container_id: Some(0),
            ..Default::default()
        },
        slot: slot as u32,
        from_item: from.clone(),
        to_item: to.clone(),
    };
    let mut actions = vec![change(b, &in_b, &in_a)];
    let honest = play.rng.gen_bool(0.5);
    if honest {
        actions.push(change(a, &in_a, &in_b));
    }
    play.log.push(format!(
        "player {seat} says slot {b} has what slot {a} has{}",
        if honest {
            " and the other way round"
        } else {
            ""
        }
    ));
    let transaction = NormalTransactionData {
        actions: InventoryTransaction { actions },
    };
    room.transact(
        seat,
        InventoryTransactionPacketTransaction::NormalTransactionData(transaction),
    );
}

fn place(
    amount: u8,
    source: ItemStackRequestCerealSlotInfoData,
    destination: ItemStackRequestCerealSlotInfoData,
) -> Action {
    Action::PlaceActionData(ItemStackRequestCerealPlaceActionData {
        amount,
        source,
        destination,
        ..Default::default()
    })
}

fn swap(
    source: ItemStackRequestCerealSlotInfoData,
    destination: ItemStackRequestCerealSlotInfoData,
) -> Action {
    Action::SwapActionData(ItemStackRequestCerealSwapActionData {
        source,
        destination,
        ..Default::default()
    })
}

fn drop_some(amount: u8, source: ItemStackRequestCerealSlotInfoData) -> Action {
    Action::DropActionData(ItemStackRequestCerealDropActionData {
        amount,
        source,
        ..Default::default()
    })
}

fn consume(amount: u8, source: ItemStackRequestCerealSlotInfoData) -> Action {
    Action::ConsumeActionData(ItemStackRequestCerealConsumeActionData {
        amount,
        source,
        ..Default::default()
    })
}

fn craft_recipe(raw_id: u32, crafts: u8) -> Action {
    Action::CraftRecipeActionData(ItemStackRequestCerealCraftRecipeActionData {
        recipe_net_id: TypedServerNetIdstructRecipeNetIdTag { raw_id },
        numberofrequestedcrafts: crafts,
        ..Default::default()
    })
}

/// Take `amount` of what request `request` made into `to`.
fn take_made(request: i32, amount: u8, to: &Slot) -> Action {
    let made = slot(Name::Createdoutputcontainer, 50, request);
    take(amount, made, to.with_id(0))
}

/// Make something with what the open screen is for.
fn craft(room: &mut Room, play: &mut Play, seat: usize) {
    match room.screen(seat) {
        ScreenKind::None => {
            play.log.push(format!("player {seat} opens its inventory"));
            open_inventory(room, seat);
        }
        ScreenKind::Inventory => craft_in_grid(room, play, seat, 28, 4),
        ScreenKind::Workbench => craft_in_grid(room, play, seat, 32, 9),
        ScreenKind::Station(station) => match station.kind {
            StationKind::Grindstone => grind(room, play, seat),
            StationKind::Anvil => rename(room, play, seat),
            StationKind::EnchantingTable => enchant(room, play, seat),
            _ => rearrange(room, play, seat),
        },
        ScreenKind::Block(_) => rearrange(room, play, seat),
    }
}

/// The main-inventory slots of `slots`.
fn main_slots(slots: &[Slot]) -> impl Iterator<Item = &Slot> {
    slots
        .iter()
        .filter(|slot| slot.name == Name::Combinedhotbarandinventorycontainer)
}

fn craft_in_grid(room: &mut Room, play: &mut Play, seat: usize, first: u8, cells: u8) {
    let recipe = &RECIPES[play.rng.gen_range(0..RECIPES.len())];
    let slots = room.slots(seat);
    let grid_is_empty = slots
        .iter()
        .filter(|slot| slot.name == Name::Craftinginputcontainer)
        .all(|slot| slot.stack.is_empty());
    let source = main_slots(&slots)
        .find(|slot| slot.stack.item_id() == recipe.ingredient && slot.stack.count >= recipe.cells);
    let free = main_slots(&slots).find(|slot| slot.stack.is_empty());
    let (Some(source), Some(free), true) = (source, free, grid_is_empty && recipe.cells <= cells)
    else {
        return rearrange(room, play, seat);
    };
    let most = (source.stack.count / recipe.cells).min(64 / recipe.makes);
    let crafts = play.rng.gen_range(1..=most);
    // Most crafts are honest; the others keep what they should pay, take what
    // they made twice or not at all, or mix the order up.
    let trick = play.rng.gen_range(0..12);
    play.log.push(format!(
        "player {seat} crafts {} x{crafts}, trick {trick}",
        recipe.id
    ));
    let rng = &mut play.rng;
    room.request(seat, &[], |id| {
        let cell = |index: u8, id: i32| slot(Name::Craftinginputcontainer, first + index, id);
        let mut actions: Vec<Action> = (0..recipe.cells)
            .map(|index| take(crafts, source.info(), cell(index, 0)))
            .collect();
        let craft = actions.len();
        actions.push(craft_recipe(recipe_id(recipe.id), crafts));
        actions.extend((0..recipe.cells).map(|index| consume(crafts, cell(index, id))));
        actions.push(take_made(id, crafts * recipe.makes, free));
        match trick {
            0 => {
                actions.pop();
            }
            1 => {
                actions.remove(craft + 1);
            }
            2 => actions.push(take_made(id, crafts * recipe.makes, source)),
            3 => actions.push(craft_recipe(recipe_id(recipe.id), crafts)),
            4 => actions.shuffle(rng),
            5 => actions[craft] = craft_recipe(recipe_id(recipe.id), crafts + 1),
            _ => {}
        }
        actions
    });
}

/// The main-inventory slots with a sword.
fn swords(slots: &[Slot]) -> Vec<Slot> {
    main_slots(slots)
        .filter(|slot| slot.stack.item_id() == "minecraft:diamond_sword")
        .cloned()
        .collect()
}

/// Whether the open station's slot `name` is empty.
fn is_free(slots: &[Slot], name: Name) -> bool {
    slots
        .iter()
        .any(|slot| slot.name == name && slot.stack.is_empty())
}

fn grind(room: &mut Room, play: &mut Play, seat: usize) {
    let slots = room.slots(seat);
    let swords = swords(&slots);
    let ([first, rest @ ..], true) = (&swords[..], is_free(&slots, Name::Grindstoneinputcontainer))
    else {
        return rearrange(room, play, seat);
    };
    play.log.push(format!(
        "player {seat} grinds {} swords",
        1 + rest.len().min(1)
    ));
    play.facts.stations += 1;
    room.request(seat, &[], |id| {
        let input = |id| slot(Name::Grindstoneinputcontainer, 16, id);
        let additional = |id| slot(Name::Grindstoneadditionalcontainer, 17, id);
        let mut actions = vec![take(1, first.info(), input(0))];
        actions.extend(
            rest.first()
                .map(|second| take(1, second.info(), additional(0))),
        );
        actions.push(Action::CraftRepairAndDisenchantActionData(
            ItemStackRequestCerealCraftRepairAndDisenchantActionData {
                recipe_net_id: first.stack.net_id,
                numberofrequestedcrafts: 1,
                ..Default::default()
            },
        ));
        actions.push(consume(1, input(id)));
        actions.extend(rest.first().map(|_| consume(1, additional(id))));
        actions.push(take_made(id, 1, first));
        actions
    });
}

fn rename(room: &mut Room, play: &mut Play, seat: usize) {
    let slots = room.slots(seat);
    let swords = swords(&slots);
    let (Some(sword), true) = (swords.first(), is_free(&slots, Name::Anvilinputcontainer)) else {
        return rearrange(room, play, seat);
    };
    let name = format!("sword {}", play.rng.gen_range(0..1000));
    play.log
        .push(format!("player {seat} names a sword {name:?}"));
    room.request(seat, &[name.as_str()], |id| {
        vec![
            take(1, sword.info(), slot(Name::Anvilinputcontainer, 1, 0)),
            Action::CraftRecipeOptionalActionData(
                ItemStackRequestCerealCraftRecipeOptionalActionData::default(),
            ),
            consume(1, slot(Name::Anvilinputcontainer, 1, id)),
            take_made(id, 1, sword),
        ]
    });
}

/// Put a sword and lapis into the table, then take one of its offers.
fn enchant(room: &mut Room, play: &mut Play, seat: usize) {
    let slots = room.slots(seat);
    let swords = swords(&slots);
    let named = |name| slots.iter().find(|slot| slot.name == name);
    let (Some(item), Some(lapis)) = (
        named(Name::Enchantinginputcontainer),
        named(Name::Enchantingmaterialcontainer),
    ) else {
        return;
    };
    if item.stack.is_empty() {
        let mut actions = Vec::new();
        actions.extend(
            swords
                .first()
                .map(|sword| take(1, sword.info(), item.with_id(0))),
        );
        let held = main_slots(&slots)
            .find(|slot| slot.stack.item_id() == "minecraft:lapis_lazuli" && slot.stack.count >= 3);
        if lapis.stack.is_empty() {
            actions.extend(held.map(|held| take(3, held.info(), lapis.with_id(0))));
        }
        if actions.is_empty() {
            return rearrange(room, play, seat);
        }
        play.log.push(format!("player {seat} fills the table"));
        return room.request(seat, &[], |_| actions);
    }
    let player = room.player(seat);
    let first_offer = room
        .world()
        .get::<PlayerEnchanting>(player)
        .and_then(PlayerEnchanting::offered)
        .map(|offered| offered.first_id);
    let free = main_slots(&slots).find(|slot| slot.stack.is_empty());
    let (Some(first_offer), Some(free)) = (first_offer, free) else {
        return rearrange(room, play, seat);
    };
    let offer = play.rng.gen_range(0..3u8);
    play.log
        .push(format!("player {seat} takes offer {offer} of the table"));
    play.facts.stations += 1;
    room.request(seat, &[], |id| {
        vec![
            craft_recipe(first_offer + u32::from(offer), 1),
            consume(1, item.info()),
            consume(offer + 1, lapis.info()),
            take_made(id, 1, free),
        ]
    });
}

/// Steps of a run with the normal tests, a few seconds of play.
const STEPS: usize = 400;

#[test]
fn nothing_is_doubled_or_lost_from_seed_1() {
    play(1, STEPS);
}

#[test]
fn nothing_is_doubled_or_lost_from_seed_2() {
    play(2, STEPS);
}

#[test]
fn nothing_is_doubled_or_lost_from_seed_3() {
    play(3, STEPS);
}

#[test]
fn nothing_is_doubled_or_lost_from_seed_4() {
    play(4, STEPS);
}

/// `CONSERVATION_SEED` (default 100) is the first seed, `CONSERVATION_RUNS`
/// (default 20) how many follow, `CONSERVATION_STEPS` (default 20000) the steps
/// of each.
#[test]
#[ignore = "runs for a long time; for changes to items, containers, saving or deaths"]
fn nothing_is_doubled_or_lost_in_a_long_run() {
    let setting = |name: &str, default: u64| {
        std::env::var(name).map_or(default, |value| value.parse().expect(name))
    };
    let first = setting("CONSERVATION_SEED", 100);
    let steps = setting("CONSERVATION_STEPS", 20_000) as usize;
    for seed in first..first + setting("CONSERVATION_RUNS", 20) {
        println!("seed {seed}");
        play(seed, steps);
    }
}
