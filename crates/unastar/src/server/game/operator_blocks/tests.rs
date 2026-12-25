//! Operator blocks through the server's packet entry point and its tick.
//! `hostile` is what players without the right to them try.

mod carts;
mod circuits;
mod hostile;
mod structures;

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::types::{
    BlockPos, CommandBlockUpdatePacketPayloadBlockCommandData, CommandBlockUpdatePacketTarget,
};
use jolyne::valentine::{
    BlockActorDataPacket, CommandBlockUpdatePacket, ContainerOpenPacket, McpePacket, McpePacketData,
};
use zuri_nbt::{NBTTag, tag};

use super::runner::CommandBlocks;
use crate::command::{CommandOutput, CommandSource, execute};
use crate::entity::components::GameMode;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::block_actors;
use crate::server::game::capture_replay::Replay;
use crate::server::game::client_packets::limits::RelayBudget;

/// A place within reach of the player.
const HERE: IVec3 = IVec3::new(2, -60, 0);
/// Where the commands of these tests put their mark.
const MARK: IVec3 = IVec3::new(-3, -56, -3);
const IMPULSE: u32 = 0;
const REPEATING: u32 = 1;
const CHAIN: u32 = 2;

/// A server whose player is an operator in creative.
struct Bench(Replay);

impl Bench {
    fn new() -> Self {
        let mut bench = Self(Replay::new());
        bench.mode(GameMode::Creative);
        // The mobs and what the operator is told are the tests' own.
        bench.console("gamerule domobspawning false");
        bench.0.drain();
        bench
    }

    fn world(&mut self) -> &mut World {
        self.0.world()
    }

    fn mode(&mut self, mode: GameMode) {
        let player = self.0.player;
        *self.world().get_mut::<GameMode>(player).unwrap() = mode;
    }

    fn console(&mut self, line: &str) -> CommandOutput {
        execute(self.world(), CommandSource::server(), line)
    }

    fn done(&mut self, line: &str) {
        let output = self.console(line);
        assert!(output.is_success(), "{line}: {output:?}");
    }

    /// Sends `packet` as the player, never too fast.
    fn send(&mut self, packet: impl Into<McpePacket>) {
        let player = self.0.player;
        self.world().entity_mut(player).remove::<RelayBudget>();
        self.0.route(packet.into());
    }

    fn tick(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.0.tick();
        }
    }

    fn block(&mut self, pos: IVec3) -> String {
        let state = self.world().block_at(pos).expect("a loaded block");
        let block = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        block.string_id.clone()
    }

    fn state(&mut self, pos: IVec3, name: &str) -> Option<StateValue> {
        let state = self.world().block_at(pos).expect("a loaded block");
        let block = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        block.state_value(state, name)
    }

    /// Whether the mark is set; it is taken away again.
    fn marked(&mut self) -> bool {
        let marked = self.block(MARK) == "minecraft:gold_block";
        self.0.set(MARK, "minecraft:air");
        marked
    }

    /// A command block at `pos` pointing along `facing` (`facing_direction`).
    fn command_block(&mut self, pos: IVec3, facing: i32) {
        let IVec3 { x, y, z } = pos;
        self.done(&format!(
            r#"setblock {x} {y} {z} command_block ["facing_direction"={facing}]"#
        ));
    }

    fn actor(&mut self, pos: IVec3) -> tag::Compound {
        block_actors::read(self.world(), pos).expect("a block actor")
    }

    fn text(&mut self, pos: IVec3, field: &str) -> String {
        match self.actor(pos).0.get(field) {
            Some(NBTTag::String(text)) => text.0.clone(),
            other => panic!("{field} is {other:?}"),
        }
    }

    fn score(&mut self, holder: &str) -> i32 {
        (0..200)
            .find(|score| {
                let line = format!("scoreboard players test {holder} runs {score} {score}");
                self.console(&line).is_success()
            })
            .unwrap_or(-1)
    }
}

/// The command that sets the mark.
fn mark() -> String {
    format!("setblock {} {} {} gold_block", MARK.x, MARK.y, MARK.z)
}

/// The command that counts a run for `holder`.
fn count(holder: &str) -> String {
    format!("scoreboard players add {holder} runs 1")
}

fn block_pos(pos: IVec3) -> BlockPos {
    BlockPos {
        x: pos.x,
        y: pos.y,
        z: pos.z,
    }
}

/// An edit of the command block at `pos` that needs power.
fn edit(pos: IVec3, mode: u32, command: &str) -> CommandBlockUpdatePacket {
    CommandBlockUpdatePacket {
        target: CommandBlockUpdatePacketTarget::BlockCommandData(
            CommandBlockUpdatePacketPayloadBlockCommandData {
                block_position: block_pos(pos),
                command_block_mode: mode,
                redstone_mode: true,
                is_conditional: false,
            },
        ),
        command: command.into(),
        // What a client may claim and the server does not read.
        last_output: "commands.op.success".into(),
        track_output: true,
        execute_on_first_tick: true,
        ..Default::default()
    }
}

/// `packet` with its block always active, and conditional or not.
fn always(mut packet: CommandBlockUpdatePacket, conditional: bool) -> CommandBlockUpdatePacket {
    if let CommandBlockUpdatePacketTarget::BlockCommandData(block) = &mut packet.target {
        block.redstone_mode = false;
        block.is_conditional = conditional;
    }
    packet
}

/// Power runs an impulse block once, and again only after it was gone.
#[test]
fn power_runs_an_impulse_block_once() {
    let mut bench = Bench::new();
    bench.command_block(HERE, 1);
    bench.send(edit(HERE, IMPULSE, &mark()));
    bench.tick(10);
    assert!(!bench.marked(), "it runs without power");
    for _ in 0..2 {
        bench.0.set(HERE + IVec3::X, "minecraft:redstone_block");
        bench.tick(6);
        assert!(bench.marked());
        bench.tick(10);
        assert!(!bench.marked(), "it runs again while the power stays");
        bench.0.set(HERE + IVec3::X, "minecraft:air");
        bench.tick(6);
        assert!(!bench.marked(), "it runs when the power goes");
    }
    assert_eq!(bench.text(HERE, "Command"), mark());
    assert_eq!(bench.text(HERE, "LastOutput"), "commands.setblock.success");
}

/// The delay counts from the power, and a block that lost it meanwhile still
/// runs.
#[test]
fn an_impulse_block_waits_its_delay() {
    let mut bench = Bench::new();
    bench.command_block(HERE, 1);
    bench.send(CommandBlockUpdatePacket {
        tick_delay: 30,
        execute_on_first_tick: false,
        ..edit(HERE, IMPULSE, &mark())
    });
    bench.0.set(HERE + IVec3::X, "minecraft:redstone_block");
    bench.tick(6);
    bench.0.set(HERE + IVec3::X, "minecraft:air");
    bench.tick(20);
    assert!(!bench.marked());
    bench.tick(12);
    assert!(bench.marked());
}

/// An edit changes the block to its mode, keeps its direction, and an always
/// active one runs at once: an impulse block once, a repeating one each period.
#[test]
fn edits_change_the_mode_and_start_an_active_block() {
    let mut bench = Bench::new();
    bench.done("scoreboard objectives add runs dummy");
    bench.command_block(HERE, 4);
    bench.send(always(edit(HERE, IMPULSE, &count("once")), false));
    bench.tick(10);
    assert_eq!(bench.score("once"), 1);

    let repeating = |first| CommandBlockUpdatePacket {
        tick_delay: 5,
        execute_on_first_tick: first,
        ..always(edit(HERE, REPEATING, &count("often")), true)
    };
    bench.send(always(repeating(true), false));
    assert_eq!(bench.block(HERE), "minecraft:repeating_command_block");
    assert_eq!(
        bench.state(HERE, "facing_direction"),
        Some(StateValue::Int(4))
    );
    // Ticks 1, 6, 11 and 16; with the first run after a period 6, 11 and 16.
    bench.tick(20);
    assert_eq!(bench.score("often"), 4);
    bench.send(always(repeating(false), false));
    bench.tick(20);
    assert_eq!(bench.score("often"), 7);
    // Conditional, with no command block behind it.
    bench.send(repeating(true));
    assert_eq!(
        bench.state(HERE, "conditional_bit"),
        Some(StateValue::Byte(1))
    );
    bench.tick(20);
    assert_eq!(bench.score("often"), 7);
    // Broken, it stops.
    bench.send(always(repeating(true), false));
    bench.0.set(HERE, "minecraft:air");
    bench.tick(20);
    assert_eq!(bench.score("often"), 7);
}

/// A repeating block, then chain blocks in a row along `+x`; `links` are their
/// commands, whether each is conditional and whether it is always active.
fn chain(bench: &mut Bench, head: &str, links: &[(String, bool, bool)]) {
    let start = IVec3::new(-3, -60, 2);
    for (i, (command, conditional, active)) in links.iter().enumerate() {
        let pos = start + IVec3::X * (i as i32 + 1);
        bench.command_block(pos, 5);
        let mut packet = always(edit(pos, CHAIN, command), *conditional);
        if let CommandBlockUpdatePacketTarget::BlockCommandData(block) = &mut packet.target {
            block.redstone_mode = !active;
        }
        bench.send(packet);
    }
    bench.command_block(start, 5);
    bench.send(always(edit(start, IMPULSE, head), false));
}

/// A chain runs in one tick: a conditional block only after a success, and a
/// block that needs power is passed over.
#[test]
fn a_chain_follows_its_conditions() {
    let mut bench = Bench::new();
    bench.done("scoreboard objectives add runs dummy");
    let links = [
        (count("a"), true, true),
        ("testfor @a[name=Nobody]".into(), false, true),
        (count("after_failure"), true, true),
        // The conditional block above did not succeed either.
        (count("still"), true, true),
        (count("unpowered"), false, false),
        (count("b"), false, true),
    ];
    // `/say` answers nothing and still counts as a success.
    chain(&mut bench, "say hello", &links);
    bench.tick(1);
    assert_eq!(bench.score("a"), -1);
    bench.tick(1);
    for (holder, runs) in [("a", 1), ("after_failure", -1), ("still", -1), ("b", 1)] {
        assert_eq!(bench.score(holder), runs, "{holder}");
    }
    assert_eq!(bench.score("unpowered"), -1);
}

/// `maxCommandChainLength` bounds the chain blocks of a tick.
#[test]
fn a_chain_stops_at_the_rule() {
    for (rule, runs) in [(3, 3), (0, -1), (-5, -1)] {
        let mut bench = Bench::new();
        bench.done("scoreboard objectives add runs dummy");
        bench.console(&format!("gamerule maxcommandchainlength {rule}"));
        let links = vec![(count("chain"), false, true); 6];
        chain(&mut bench, &count("head"), &links);
        bench.tick(10);
        assert_eq!((bench.score("head"), bench.score("chain")), (1, runs));
    }
}

/// Chain blocks in a ring, reached by a block that repeats every tick: each
/// runs once a tick, and a ring that only passes the chain on ends as well.
#[test]
fn a_chain_that_bites_its_tail_ends() {
    for active in [true, false] {
        let mut bench = Bench::new();
        bench.done("scoreboard objectives add runs dummy");
        // East, south, west and north around a square.
        let ring = [
            (IVec3::new(1, -60, 2), 5),
            (IVec3::new(2, -60, 2), 3),
            (IVec3::new(2, -60, 3), 4),
            (IVec3::new(1, -60, 3), 2),
        ];
        for (pos, facing) in ring {
            bench.command_block(pos, facing);
            let packet = edit(pos, CHAIN, &count("ring"));
            bench.send(if active {
                always(packet, false)
            } else {
                packet
            });
        }
        let head = IVec3::new(0, -60, 2);
        bench.command_block(head, 5);
        bench.send(always(edit(head, REPEATING, &count("head")), false));
        bench.tick(5);
        assert_eq!(bench.score("head"), 5);
        assert_eq!(bench.score("ring"), if active { 20 } else { -1 });
    }
}

/// A chain block with a delay holds the rest of the chain back.
#[test]
fn a_delayed_chain_block_goes_on_later() {
    let mut bench = Bench::new();
    bench.done("scoreboard objectives add runs dummy");
    let links = [
        (count("first"), false, true),
        (count("second"), false, true),
    ];
    chain(&mut bench, "say hello", &links);
    let first = IVec3::new(-2, -60, 2);
    bench.send(CommandBlockUpdatePacket {
        tick_delay: 8,
        ..always(edit(first, CHAIN, &count("first")), false)
    });
    // The head runs in the second tick.
    bench.tick(9);
    assert_eq!((bench.score("first"), bench.score("second")), (-1, -1));
    bench.tick(1);
    assert_eq!((bench.score("first"), bench.score("second")), (1, 1));
}

/// A command that replaces its own block, or cuts the chain behind it, ends
/// nothing but itself.
#[test]
fn a_command_may_replace_its_own_block() {
    let mut bench = Bench::new();
    bench.done("scoreboard objectives add runs dummy");
    let links = [
        ("setblock ~ ~ ~ stone".into(), false, true),
        (count("after"), false, true),
    ];
    chain(&mut bench, "say hello", &links);
    bench.tick(3);
    assert_eq!(bench.block(IVec3::new(-2, -60, 2)), "minecraft:stone");
    assert_eq!(bench.score("after"), 1);
}

/// A comparator reads the last run's successes.
#[test]
fn a_comparator_reads_the_success_count() {
    let mut bench = Bench::new();
    bench.command_block(HERE, 1);
    let commands = [("say hi", 1), ("testfor @a[name=Nobody]", 0), ("", 0)];
    for (command, signal) in commands {
        bench.send(always(edit(HERE, IMPULSE, command), false));
        bench.tick(2);
        assert_eq!(
            super::comparator_signal(bench.world(), HERE),
            Some(signal),
            "{command}"
        );
    }
}

/// While `commandBlocksEnabled` is off nothing runs, not even later what was
/// set off meanwhile; a repeating block goes on when it is on again.
#[test]
fn command_blocks_stop_while_the_rule_is_off() {
    let mut bench = Bench::new();
    bench.done("scoreboard objectives add runs dummy");
    let repeating = HERE + IVec3::new(0, 0, 2);
    bench.command_block(HERE, 1);
    bench.command_block(repeating, 1);
    bench.send(always(edit(repeating, REPEATING, &count("often")), false));
    bench.console("gamerule commandblocksenabled false");
    bench.send(always(edit(HERE, IMPULSE, &mark()), false));
    bench.send(edit(HERE, IMPULSE, &mark()));
    bench.0.set(HERE + IVec3::X, "minecraft:redstone_block");
    bench.tick(10);
    assert_eq!(bench.score("often"), -1);
    bench.console("gamerule commandblocksenabled true");
    bench.tick(5);
    assert!(!bench.marked());
    assert_eq!(bench.score("often"), 5);
}

/// Operators see `[!: Block placed]` while `commandBlockOutput` is on, with
/// the block's own name when it has one; without `track_output` the block
/// keeps no message.
#[test]
fn operators_are_told_what_a_block_did() {
    let mut bench = Bench::new();
    bench.command_block(HERE, 1);
    let told = |bench: &mut Bench, name: &str, track_output: bool| -> Vec<String> {
        bench.0.set(MARK, "minecraft:air");
        bench.send(CommandBlockUpdatePacket {
            name: name.into(),
            track_output,
            ..always(edit(HERE, IMPULSE, &mark()), false)
        });
        bench.0.drain();
        bench.tick(2);
        let texts = bench
            .0
            .drain()
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::TextPacket(text) => Some(format!("{:?}", text.body)),
                _ => None,
            });
        texts
            .filter(|text| text.contains("commands.setblock.success"))
            .collect()
    };
    let default = told(&mut bench, "", true);
    assert_eq!(default.len(), 1);
    assert!(default[0].contains('!'), "{default:?}");
    assert_eq!(bench.text(HERE, "LastOutput"), "commands.setblock.success");
    let named = told(&mut bench, "Gate", false);
    assert!(named[0].contains("Gate"), "{named:?}");
    assert_eq!(bench.text(HERE, "LastOutput"), "");
    bench.console("gamerule commandblockoutput false");
    assert!(told(&mut bench, "", true).is_empty());
}

/// Using a block shows the operator what it holds now, then opens its editor.
#[test]
fn using_a_block_opens_its_editor() {
    for (block, window) in [("command_block", 16), ("structure_block", 14)] {
        let mut bench = Bench::new();
        let IVec3 { x, y, z } = HERE;
        bench.done(&format!("setblock {x} {y} {z} {block}"));
        bench.0.drain();
        let player = bench.0.player;
        assert_eq!(super::used(bench.world(), player, HERE), Some(false));
        let sent: Vec<McpePacketData> = bench
            .0
            .drain()
            .into_iter()
            .filter(|packet| {
                matches!(
                    packet,
                    McpePacketData::BlockActorDataPacket(_)
                        | McpePacketData::ContainerOpenPacket(_)
                )
            })
            .collect();
        let [
            McpePacketData::BlockActorDataPacket(BlockActorDataPacket { block_position, .. }),
            McpePacketData::ContainerOpenPacket(ContainerOpenPacket {
                container_type,
                position,
                ..
            }),
        ] = sent.as_slice()
        else {
            panic!("{block}: {sent:?}");
        };
        assert_eq!(*container_type, window);
        assert_eq!(
            (block_position, position),
            (&block_pos(HERE), &block_pos(HERE))
        );
    }
}

/// A saved block is what it was: a repeating one goes on when its chunk
/// loads, one that stayed powered does not run again for that.
#[test]
fn saved_blocks_come_back_as_they_were() {
    use crate::world::chunk::Chunk;
    use crate::world::ecs::{ChunkManager, ChunkPosition};
    let mut bench = Bench::new();
    bench.done("scoreboard objectives add runs dummy");
    bench.command_block(HERE, 1);
    bench.send(CommandBlockUpdatePacket {
        name: "Clock".into(),
        ..always(edit(HERE, REPEATING, &count("often")), false)
    });
    let mut saved = bench.actor(HERE);
    let state = bench.world().block_at(HERE).unwrap();
    bench.0.set(HERE, "minecraft:air");
    bench.tick(3);
    assert_eq!(bench.score("often"), -1);

    // The same block in a chunk that loads later, far from anybody.
    let pos = IVec3::new(100 * 16 + 1, -60, 1);
    for (key, value) in [("x", pos.x), ("y", pos.y), ("z", pos.z)] {
        saved.0.insert(key.into(), block_actors::int(value));
    }
    let mut chunk = Chunk::new(100, 0);
    chunk.set_block(1, -60, 1, state);
    let actor = crate::world::block_entity::BlockEntity::from_bedrock_compound(saved).unwrap();
    assert!(chunk.set_block_entity(actor));
    let world = bench.world();
    let chunk = world.spawn(crate::world::ecs::ChunkData::new(chunk)).id();
    world
        .resource_mut::<ChunkManager>()
        .insert(ChunkPosition::new(100, 0), chunk);
    assert!(world.resource::<CommandBlocks>().knows(pos));
    bench.tick(3);
    assert_eq!(bench.score("often"), 3);
    assert_eq!(bench.text(pos, "CustomName"), "Clock");

    // The circuit says "powered" about a block that knows it already.
    bench.command_block(HERE, 1);
    bench.send(edit(HERE, IMPULSE, &mark()));
    bench.0.set(HERE + IVec3::X, "minecraft:redstone_block");
    bench.tick(6);
    assert!(bench.marked());
    super::powered(bench.world(), HERE, true);
    bench.tick(6);
    assert!(!bench.marked());
}

/// What the server does not read of a saved block is written back.
#[test]
fn unknown_fields_of_a_saved_block_are_kept() {
    let mut bench = Bench::new();
    bench.command_block(HERE, 1);
    bench.send(edit(HERE, IMPULSE, "say old"));
    let mut saved = bench.actor(HERE);
    saved.0.insert("Version".into(), block_actors::int(33));
    block_actors::write(bench.world(), HERE, saved);
    super::copied(bench.world(), HERE);
    bench.send(edit(HERE, CHAIN, "say new"));
    let actor = bench.actor(HERE);
    assert_eq!(actor.0.get("Version"), Some(&block_actors::int(33)));
    assert_eq!(bench.text(HERE, "Command"), "say new");
}
