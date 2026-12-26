//! The random play: plays a [`List`] of steps in a [`Room`] through the server's
//! packets and counts all items after every tick.
//!
//! Each kind of [`census::worth`](super::census::worth) may only change by what
//! [`allowed`] says. A failure names the seed, the tick, its steps and where the
//! items were before and after; `write_down_what_the_steps_lead_to` writes the
//! list of a seed to a file, or plays one from a file.
//!
//! What the rules let come and go: food that is eaten, fuel that burns, gold a
//! piglin is paid with (and the potion it may pay back), a blown-up block, what
//! ends on the ground, a sword ground into another, lapis for an enchantment, what
//! a villager's trade takes and gives, a block that needs a better tool than a hand, an arrow that
//! hits somebody, the leads and the drink a wandering trader has. What the
//! console's commands change is not counted, nor is loot, and the despawn timer
//! is held back.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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
    BlockPos, CerealizerNetworkItemStackDescriptorSerializedData as WireItem, CommandRequestPacket,
    EnumsInteractPacketPayloadAction, EnumsInventorySourceType, InteractPacket, InventoryAction,
    InventorySource, MobEquipmentPacket, RespawnPacket,
};

use super::census::{Kind, Snapshot, worth};
use super::steps::{LED, List, SERVER, Shape, Step, generate};
use super::{Room, in_room};
use crate::command::{CommandSource, Operator, execute};
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{DespawnTimer, MainInventory, Position, RuntimeId};
use crate::entity::loose_harm::Destroyed;
use crate::entity::mob::interaction::naming::CustomName;
use crate::entity::mob::leash::held_by;
use crate::entity::player_life::Dead;
use crate::entity::projectile::Stuck;
use crate::registry::BlockRegistry;
use crate::server::game::inventory::bundles::all_named;
use crate::server::game::operator_blocks::stored as store_command;
use crate::server::game::packet_queues::{BlockAction, BlockPacketQueue};
use crate::world::chunk::blocks::AIR;

type Amounts = BTreeMap<Kind, i64>;

/// What happened in a tick that lets items come or go.
#[derive(Default)]
struct Facts {
    actions: i64,
    /// Station crafts that may have used up inputs.
    stations: i64,
    /// Powers paid for at a beacon.
    beacons: i64,
    /// TNT that was lit.
    lit: i64,
    /// Blocks broken that drop nothing by hand, what trades cost, and what a craft in
    /// the grid made and nobody took.
    lost: Amounts,
    /// What trades gave.
    won: Amounts,
}

/// How a play went.
#[derive(Default)]
struct Play {
    facts: Facts,
    /// Seats that leave after this tick.
    leaving: Vec<usize>,
    /// How often each action was in the list, and how often it could be done.
    actions: BTreeMap<String, [u32; 2]>,
    /// How often each command of the console did something.
    commands: BTreeMap<String, u32>,
}

/// How much of each kind a tick may lose and win.
fn allowed(facts: &Facts, before: &Snapshot, after: &Snapshot) -> (Amounts, Amounts) {
    let mut loss = facts.lost.clone();
    let mut lose = |kind: Kind, units: i64| *loss.entry(kind).or_default() += units;
    // Eaten by players, one each, and fed to animals.
    for food in ["bread", "potato"] {
        lose(food, facts.actions + super::steps::PLAYERS as i64);
    }
    // The dearest fuel there is, a chest.
    let burnt = after.furnaces.iter().filter(|furnace| furnace.started);
    lose("wood", 16 * burnt.count() as i64);
    lose("gold", 9 * before.owed);
    lose("sword", facts.stations);
    lose("lapis", 3 * facts.stations);
    // A beacon takes one of either.
    lose("gold", 9 * facts.beacons);
    lose("emerald", facts.beacons);
    // One that hits somebody is gone.
    let shot = after.shot.iter().filter(|hit| !before.shot.contains(hit));
    lose("arrow", shot.count() as i64);
    for (kind, units) in &before.doomed {
        lose(*kind, *units);
    }
    let tnt = |snapshot: &Snapshot| snapshot.mobs.get("minecraft:tnt").copied().unwrap_or(0);
    if tnt(before) + facts.lit > tnt(after) {
        for (kind, units) in &before.blocks {
            lose(*kind, *units);
        }
    }
    let gear = before.furnaces.iter().filter(|f| f.smelts_gear).count();
    let mut gain = facts.won.clone();
    *gain.entry("bottle").or_default() += before.owed;
    *gain.entry("gold").or_default() += gear as i64;
    // A piglin may pay with up to 12 arrows.
    *gain.entry("arrow").or_default() += 12 * before.owed;
    let brought = after.traders_leads - before.traders_leads;
    *gain.entry("lead").or_default() += brought.max(0);
    // A trader that dies as it drinks may drop the drink.
    let ended = (before.drinks - after.drinks).max(0);
    for kind in ["bottle", "bucket"] {
        *gain.entry(kind).or_default() += ended;
    }
    (loss, gain)
}

/// Play `list`, then let `finish` look at the room.
fn play(list: List, finish: impl FnOnce(&mut Room, &Play) + Send + 'static) {
    let (players, seed) = (list.players.len() as u64, list.seed);
    in_room(players, seed, move |room| {
        for seat in 0..list.players.len() {
            let player = room.player(seat);
            let commands = room.world().get::<Operator>(player).is_some();
            assert!(commands, "the steps of a player have commands among them");
        }
        let mut play = Play::default();
        let mut steps = list.steps.iter().peekable();
        let last = list.steps.last().map_or(0, |step| step.tick);
        let (mut busy, mut moved) = (0, 0);
        let mut before = room.snapshot();
        for tick in 0..=last {
            let mut now = Vec::new();
            while let Some(step) = steps.next_if(|step| step.tick == tick) {
                now.push(step);
            }
            play.facts = Facts::default();
            for step in &now {
                play.step(room, &list, step);
            }
            hold_back_despawning(room);
            room.world().insert_resource(Destroyed::default());
            room.tick();
            for stack in room.world().resource_mut::<Destroyed>().0.drain(..) {
                if let Some((kind, units)) = worth(stack.item_id()) {
                    *play.facts.lost.entry(kind).or_default() += units * i64::from(stack.count);
                }
            }
            for seat in std::mem::take(&mut play.leaving) {
                room.leave(seat);
            }
            check_ids(room, seed, tick, &now);
            let after = room.snapshot();
            // What the console gives and takes away is no player's doing.
            if !now.iter().any(|step| step.who == SERVER) {
                check(seed, tick, &now, &play.facts, &before, &after);
                busy += usize::from(!now.is_empty());
                moved += usize::from(!now.is_empty() && before.items != after.items);
            }
            before = after;
        }
        // Play in which nothing ever happens would find nothing.
        assert!(
            moved * 10 > busy,
            "seed {seed}: items moved in {moved} of {busy} ticks; done of what was in the \
             list: {:?}",
            play.actions
        );
        finish(room, &play);
    });
}

fn check(seed: u64, tick: u32, now: &[&Step], facts: &Facts, before: &Snapshot, after: &Snapshot) {
    let (loss, gain) = allowed(facts, before, after);
    let (was, is) = (before.items.totals(), after.items.totals());
    let of = |amounts: &Amounts, kind: Kind| amounts.get(kind).copied().unwrap_or(0);
    let mut kinds: Vec<Kind> = was.keys().chain(is.keys()).copied().collect();
    kinds.sort_unstable();
    kinds.dedup();
    // All of them: what is missing beside it tells a lost stack from a lost
    // inventory.
    let mut wrong = Vec::new();
    for kind in kinds {
        let change = of(&is, kind) - of(&was, kind);
        let (loss, gain) = (of(&loss, kind), of(&gain, kind));
        if !(-loss..=gain).contains(&change) {
            let mut moved = before.items.moved(&after.items, kind);
            for (when, here, there) in [("gone", before, after), ("new", after, before)] {
                let only = here
                    .standing
                    .iter()
                    .filter(|it| !there.standing.contains(it));
                let only = only.filter(|(other, _)| *other == kind);
                moved.extend(only.map(|(_, block)| format!("{when}: {block}")));
            }
            wrong.push(format!(
                "{kind} changed by {change}, from {} (the rules allow -{loss} to +{gain}).\n  {}",
                of(&was, kind),
                moved.join("\n  "),
            ));
        }
    }
    let steps = now
        .iter()
        .map(|step| format!("{} {}", step.who, step.action));
    assert!(
        wrong.is_empty(),
        "seed {seed}, tick {tick}: {}\nThe steps:\n  {}",
        wrong.join("\n"),
        steps.collect::<Vec<_>>().join("\n  "),
    );
}

/// No two stacks a player can name share an id: a request for one would take the
/// other, whatever the counts say.
fn check_ids(room: &mut Room, seed: u64, tick: u32, now: &[&Step]) {
    for seat in 0..room.seats.len() {
        let Some(player) = room.seats[seat].player else {
            continue;
        };
        let mut seen = BTreeMap::new();
        for stack in all_named(room.world(), player) {
            let what = format!("{} {}", stack.count, stack.item_id());
            let id = stack.net_id;
            if let Some(other) = seen.insert(id, what.clone()) {
                let steps: Vec<_> = now
                    .iter()
                    .map(|step| format!("{} {}", step.who, step.action))
                    .collect();
                panic!(
                    "seed {seed}, tick {tick}: {} has two stacks {id}, {other} and {what}.\n  {}",
                    room.seats[seat].name(),
                    steps.join("\n  ")
                );
            }
        }
    }
}

/// Items on the ground and thrown tridents do not grow old: how long they lie there
/// is not what the play is about.
fn hold_back_despawning(room: &mut Room) {
    let world = room.world();
    let mut timers = world.query::<&mut DespawnTimer>();
    for mut timer in timers.iter_mut(world) {
        *timer = DespawnTimer::default();
    }
    let now = world.resource::<TickCounter>().current;
    let mut stuck = world.query::<&mut Stuck>();
    for mut stuck in stuck.iter_mut(world) {
        // Long enough to be picked up, and for Loyalty.
        stuck.since = stuck.since.max(now.saturating_sub(100));
    }
}

fn numbers<const N: usize>(text: &str) -> [i32; N] {
    let numbers: Vec<i32> = text
        .split(' ')
        .map(|number| number.parse().expect(text))
        .collect();
    numbers.try_into().expect(text)
}

fn block_pos(pos: IVec3) -> BlockPos {
    BlockPos {
        x: pos.x,
        y: pos.y,
        z: pos.z,
    }
}

/// The mob a step names: one by its name tag, or behind [`LED`] the one on the
/// lead of the mob so called that is nearest to the player in `seat`.
fn meant(room: &mut Room, seat: usize, name: &str) -> Option<Entity> {
    let Some(leader) = name.strip_prefix(LED) else {
        return named(room, name);
    };
    let leader = named(room, leader)?;
    let player = room.seats[seat].player?;
    let world = room.world();
    let at = world.get::<Position>(player)?.0;
    let led = held_by(world, leader).into_iter();
    led.filter(|mob| world.get::<Dead>(*mob).is_none())
        .filter_map(|mob| Some((world.get::<Position>(mob)?.0.distance(at), mob)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, mob)| mob)
}

/// The youngest living mob with the name tag `name`.
fn named(room: &mut Room, name: &str) -> Option<Entity> {
    let world = room.world();
    let mut mobs = world.query_filtered::<(Entity, &RuntimeId, &CustomName), Without<Dead>>();
    let mobs = mobs.iter(world).filter(|(.., named)| named.0 == name);
    let youngest = mobs.max_by_key(|(_, id, _)| id.0);
    youngest.map(|(mob, ..)| mob)
}

impl Play {
    fn step(&mut self, room: &mut Room, list: &List, step: &Step) {
        let action = step.action.as_str();
        if step.who == SERVER {
            if let Some(stored) = action.strip_prefix("stored ") {
                let words: Vec<&str> = stored.splitn(4, ' ').collect();
                let [x, y, z, command] = words[..] else {
                    panic!("where, and what: {action}");
                };
                let pos = [x, y, z].map(|at| at.parse().expect(action));
                store_command(room.world(), IVec3::from_array(pos), command, 7);
                return;
            }
            if action.starts_with('/')
                && execute(room.world(), CommandSource::server(), action).is_success()
            {
                *self.commands.entry(action.to_owned()).or_default() += 1;
            }
            return;
        }
        let seat = list.players.iter().position(|name| *name == step.who);
        let seat = seat.expect("a list has only its players' steps");
        let (word, rest) = action.split_once(' ').unwrap_or((action, ""));
        let done = self.act(room, seat, word, rest).is_some();
        let [asked, could] = self.actions.entry(word.to_owned()).or_default();
        *asked += 1;
        *could += u32::from(done);
    }

    /// Do one action of the client in `seat`; `None` if there is nothing it could
    /// be done with.
    fn act(&mut self, room: &mut Room, seat: usize, word: &str, rest: &str) -> Option<()> {
        if word == "join" {
            if room.seats[seat].player.is_some() {
                return None;
            }
            room.join(seat);
            return Some(());
        }
        let player = room.seats[seat].player?;
        self.facts.actions += 1;
        match word {
            "run" => {
                self.facts.lit += i64::from(rest.starts_with("/summon tnt "));
                let request = CommandRequestPacket {
                    command: rest.into(),
                    ..Default::default()
                };
                room.send(seat, request);
            }
            "click" => {
                let [x, y, z, face] = numbers(rest);
                room.click(seat, IVec3::new(x, y, z), face as u8);
            }
            "hit" => {
                let hit = PlayerBlockActionData {
                    player_action_type: EnumsPlayerActionType::Startdestroyblock,
                    position: block_pos(IVec3::from_array(numbers(rest))),
                    facing: 1,
                };
                let mut queue = room.world().resource_mut::<BlockPacketQueue>();
                queue
                    .0
                    .push((player, BlockAction::AuthInputActions(vec![hit])));
            }
            "break" => self.break_block(room, player, IVec3::from_array(numbers(rest)))?,
            "use-on" => {
                let mob = meant(room, seat, rest)?;
                room.touch(seat, mob, Touch::Interact);
            }
            "attack" => {
                let mob = meant(room, seat, rest)?;
                room.touch(seat, mob, Touch::Attack);
            }
            "use" | "finish-use" | "let-go" => {
                // It may be a piglin's, loaded.
                if room.held(seat).1.item_id() == "minecraft:crossbow" {
                    *self.facts.won.entry("arrow").or_default() += 1;
                }
                use_in_air(room, seat, word);
            }
            "select" => {
                let slot = rest.parse().expect(rest);
                let select = MobEquipmentPacket {
                    slot,
                    selected_slot: slot,
                    ..Default::default()
                };
                room.send(seat, select);
            }
            "open" => {
                let open = InteractPacket {
                    action: EnumsInteractPacketPayloadAction::Openinventory,
                    ..Default::default()
                };
                room.send(seat, open);
            }
            "close" => room.close(seat),
            "request" => {
                room.send_request(seat, rest)?;
                let used = |part: &str| part.starts_with("grind ") || part.starts_with("offer ");
                self.facts.stations += rest.split(" ; ").filter(|part| used(part)).count() as i64;
                let powers = rest.split(" ; ").filter(|part| part.starts_with("beacon "));
                self.facts.beacons += powers.count() as i64;
            }
            "trade" => {
                let offer = room.send_trade(seat, rest.parse().expect(rest))?;
                let units = |(item, count): &(String, u8)| {
                    worth(item).map(|(kind, units)| (kind, units * i64::from(*count)))
                };
                for (kind, units) in offer.wants.iter().filter_map(units) {
                    *self.facts.lost.entry(kind).or_default() += units;
                }
                if let Some((kind, units)) = units(&offer.gives) {
                    *self.facts.won.entry(kind).or_default() += units;
                }
            }
            "swap-old" | "claim-old" => old_transaction(room, seat, rest, word == "swap-old"),
            "respawn" => {
                room.world().get::<Dead>(player)?;
                let ready = RespawnPacket {
                    state: EnumsPlayerRespawnState::Clientreadytospawn,
                    ..Default::default()
                };
                room.send(seat, ready);
            }
            "leave" if self.leaving.contains(&seat) => return None,
            "leave" => self.leaving.push(seat),
            "reload" => room.reload(),
            _ => panic!("no such action: {word} {rest}"),
        }
        Some(())
    }

    /// What the plugin manager gets once a break's time is up.
    fn break_block(&mut self, room: &mut Room, entity: Entity, pos: IVec3) -> Option<()> {
        let state = room.block(pos);
        if state == *AIR {
            return None;
        }
        let name = &BlockRegistry::vanilla().get_by_runtime_id(state)?.string_id;
        // Nobody can break a block in motion.
        if name == "minecraft:moving_block" {
            return None;
        }
        if matches!(name.as_str(), "minecraft:gold_block" | "minecraft:glass")
            && let Some((kind, units)) = worth(name)
        {
            *self.facts.lost.entry(kind).or_default() += units;
        }
        let broken = ServerEvent::BlockBreak {
            entity,
            player_id: String::new(),
            position: (pos.x, pos.y, pos.z),
            block_id: state,
        };
        room.world().resource_mut::<EventBuffer>().push(broken);
        Some(())
    }
}

/// Start, end or stop using what is in the hand.
fn use_in_air(room: &mut Room, seat: usize, how: &str) {
    let slot = i32::from(room.held(seat).0);
    let release = |action_type| {
        InventoryTransactionPacketTransaction::ItemReleaseInventoryTransaction(
            ItemReleaseInventoryTransaction {
                action_type,
                slot,
                ..Default::default()
            },
        )
    };
    let transaction = match how {
        "finish-use" => release(Release::Use),
        "let-go" => release(Release::Release),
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

/// Swap two inventory slots the old way, or claim to have got one for nothing.
fn old_transaction(room: &mut Room, seat: usize, slots: &str, honest: bool) {
    let [a, b] = numbers::<2>(slots).map(|slot| slot as usize);
    let player = room.player(seat);
    let world = room.world();
    let ids = crate::server::game::types::block_network_ids(world);
    let main = &world.get::<MainInventory>(player).unwrap().0;
    let [in_a, in_b] = [a, b].map(|slot| {
        let stack = main.item(slot).expect("a main-inventory slot");
        crate::server::game::inventory::wire_item(stack, ids).unwrap_or_default()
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
    if honest {
        actions.push(change(a, &in_a, &in_b));
    }
    let transaction = NormalTransactionData {
        actions: InventoryTransaction { actions },
    };
    room.transact(
        seat,
        InventoryTransactionPacketTransaction::NormalTransactionData(transaction),
    );
}

/// Steps of a run with the normal tests, a few seconds of play.
const STEPS: u32 = 400;

fn play_seed(seed: u64, steps: u32) {
    let list = generate(&Shape::ours(seed, steps));
    if let Some(file) = std::env::var_os("CONSERVATION_WRITE") {
        std::fs::write(file, list.to_string()).unwrap();
    }
    play(list, |_, play| {
        println!("done of what was in the list: {:?}", play.actions);
    });
}

#[test]
fn nothing_is_doubled_or_lost_from_seed_1() {
    play_seed(1, STEPS);
}

#[test]
fn nothing_is_doubled_or_lost_from_seed_2() {
    play_seed(2, STEPS);
}

#[test]
fn nothing_is_doubled_or_lost_from_seed_3() {
    play_seed(3, STEPS);
}

/// The kind of list BDS plays too, cut short.
#[test]
fn nothing_is_doubled_or_lost_in_a_list_for_both_servers() {
    let shape = Shape {
        steps: 100,
        ..Shape::both(4)
    };
    play(generate(&shape), |_, _| {});
}

/// What long runs found, each cut down to the steps that matter.
fn play_find(list: &str) {
    play(List::parse(list).unwrap(), |_, _| {});
}

#[test]
fn a_piston_pushes_no_mob_through_the_floor() {
    play_find(include_str!("finds/piston_over_a_mob.steps"));
}

/// Somebody broke the head of a sticky piston and put a frame in its place, before the
/// piston pulled its block back.
#[test]
fn a_piston_pulls_nothing_over_what_stands_before_it() {
    play_find(include_str!("finds/frame_before_a_piston.steps"));
}

#[test]
fn a_mob_at_a_wall_does_not_leave_through_it() {
    play_find(include_str!("finds/mob_at_a_wall.steps"));
}

#[test]
fn a_boat_that_breaks_leaves_its_lead() {
    play_find(include_str!("finds/leashed_boat.steps"));
}

#[test]
fn a_trident_that_hits_a_mob_at_a_wall_stays_before_the_wall() {
    play_find(include_str!("finds/mob_before_a_wall.steps"));
}

#[test]
fn who_is_sent_to_somebody_in_a_boat_does_not_stand_in_the_floor() {
    play_find(include_str!("finds/death_beside_a_rider.steps"));
}

#[test]
fn an_ingot_a_piglin_took_off_a_stack_does_not_keep_its_id() {
    play_find(include_str!("finds/a_piglins_ingot.steps"));
}

#[test]
fn a_trader_in_a_boat_brings_its_llamas_above_the_floor() {
    play_find(include_str!("finds/trader_in_a_boat.steps"));
}

#[test]
fn a_trader_that_leaves_lets_a_llama_with_a_chest_go() {
    let list = include_str!("finds/trader_leaves.steps");
    play(List::parse(list).unwrap(), |room, _| {
        let left = room.snapshot().mobs;
        assert_eq!(left.get("minecraft:wandering_trader"), None, "{left:?}");
        let end = room.ending();
        let bread = "item\tminecraft:bread\t8\ton minecraft:trader_llama";
        assert!(end.contains(bread), "{end}");
    });
}

#[test]
fn a_player_that_dies_in_a_boat_drops_everything_above_the_floor() {
    play_find(include_str!("finds/death_in_a_boat.steps"));
}

fn setting(name: &str, default: u64) -> u64 {
    std::env::var(name).map_or(default, |value| value.parse().expect(name))
}

/// `CONSERVATION_SEED` (default 100) is the first seed, `CONSERVATION_RUNS`
/// (default 20) how many follow, `CONSERVATION_STEPS` (default 20000) the steps
/// of each.
#[test]
#[ignore = "runs for a long time; for changes to items, containers, saving or deaths"]
fn nothing_is_doubled_or_lost_in_a_long_run() {
    let first = setting("CONSERVATION_SEED", 100);
    let steps = setting("CONSERVATION_STEPS", 20_000) as u32;
    for seed in first..first + setting("CONSERVATION_RUNS", 20) {
        println!("seed {seed}");
        play_seed(seed, steps);
    }
}

/// Write the lists of `CONSERVATION_RUNS` (default 20) seeds from
/// `CONSERVATION_SEED` (default 1) on for another server to play, and beside each
/// what it leads to here. With `CONSERVATION_LIST` the list in that file is played
/// instead. The files go to `CONSERVATION_OUT` (default
/// `target/conservation`): `seed-1.steps` and `seed-1.unastar.tsv`.
#[test]
#[ignore = "writes files; for comparing with BDS"]
fn write_down_what_the_steps_lead_to() {
    let out = std::env::var_os("CONSERVATION_OUT").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/conservation"),
        PathBuf::from,
    );
    std::fs::create_dir_all(&out).unwrap();
    if let Some(file) = std::env::var_os("CONSERVATION_LIST").map(PathBuf::from) {
        let list = List::parse(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let name = file.file_stem().unwrap().to_string_lossy().into_owned();
        return write_ending(list, out.join(format!("{name}.unastar.tsv")));
    }
    let first = setting("CONSERVATION_SEED", 1);
    for seed in first..first + setting("CONSERVATION_RUNS", 20) {
        let list = generate(&Shape::both(seed));
        std::fs::write(out.join(format!("seed-{seed}.steps")), list.to_string()).unwrap();
        write_ending(list, out.join(format!("seed-{seed}.unastar.tsv")));
    }
}

/// Play `list` and write to `file` what there is at the end.
fn write_ending(list: List, file: PathBuf) {
    play(list, move |room, play| {
        let mut text = room.ending();
        for (command, times) in &play.commands {
            text.push_str(&format!("command\t{command}\t{times}\tdone\n"));
        }
        for (action, [asked, could]) in &play.actions {
            text.push_str(&format!("action\t{action}\t{could}\tof {asked}\n"));
        }
        std::fs::write(&file, text).unwrap();
        println!("{}", file.display());
    });
}
