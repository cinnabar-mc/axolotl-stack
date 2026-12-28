//! Every way in for somebody who may not use operator blocks, and every field
//! an operator's client could overfill.

use jolyne::valentine::types::{
    CommandBlockUpdatePacketPayloadEntityCommandTarget, InventoryTransactionPacketTransaction,
    ItemUseInventoryTransaction, StructureEditorData, Vec3,
};
use jolyne::valentine::{
    BlockPickRequestPacket, InventoryTransactionPacket, StructureBlockUpdatePacket,
};

use super::*;
use crate::command::exec::Kicked;
use crate::command::parser::tests::every_overload;
use crate::command::{CommandSchema, Operator, SourceKind};
use crate::entity::components::{HeldSlot, MainInventory, PlayerName, Position, Rotation};
use crate::entity::player_life::Dead;
use crate::item::enchant::with_item_tag;
use crate::server::game::client_packets::permissions::{Access, set_access};
use crate::server::game::operator_blocks::{Refusal, command_block_update, runner};
use unastar_data::commands::CommandPermission;

/// Makes the player somebody who may not use operator blocks, or takes that
/// back.
pub(super) type Change = fn(&mut World, Entity);

/// The players who may not, and the way back to one who may.
pub(super) fn outsiders() -> [(&'static str, Change, Change); 6] {
    fn operator(world: &mut World, player: Entity) {
        set_access(world, player, Access::from(true));
    }
    fn mode(world: &mut World, player: Entity, mode: GameMode) {
        *world.get_mut::<GameMode>(player).unwrap() = mode;
    }
    [
        (
            "a member in creative",
            |world, player| set_access(world, player, Access::from(false)),
            operator,
        ),
        (
            "a custom player with every ability",
            |world, player| set_access(world, player, Access::custom(u32::MAX)),
            operator,
        ),
        (
            "an operator in survival",
            |world, player| mode(world, player, GameMode::Survival),
            |world, player| mode(world, player, GameMode::Creative),
        ),
        (
            "an operator in adventure",
            |world, player| mode(world, player, GameMode::Adventure),
            |world, player| mode(world, player, GameMode::Creative),
        ),
        (
            "a kicked operator",
            |world, player| {
                world.entity_mut(player).insert(Kicked);
            },
            |world, player| {
                world.entity_mut(player).remove::<Kicked>();
            },
        ),
        (
            "a dead operator",
            |world, player| {
                world.entity_mut(player).insert(Dead);
            },
            |world, player| {
                world.entity_mut(player).remove::<Dead>();
            },
        ),
    ]
}

/// The answer to `packet` for the player, whose budget is full.
pub(super) fn answer(bench: &mut Bench, packet: &CommandBlockUpdatePacket) -> Result<(), Refusal> {
    let player = bench.0.player;
    bench.world().entity_mut(player).remove::<RelayBudget>();
    command_block_update(bench.world(), player, packet)
}

/// Only an operator in creative writes a command: for everybody else the block
/// stays as it is and nothing runs, though the block is there and in reach.
#[test]
fn outsiders_write_no_command() {
    let mut bench = Bench::new();
    bench.command_block(HERE, 1);
    bench.send(edit(HERE, IMPULSE, "say mine"));
    let packet = always(edit(HERE, REPEATING, &mark()), false);
    let player = bench.0.player;
    for (who, change, back) in outsiders() {
        change(bench.world(), player);
        let before = bench.actor(HERE);
        assert_eq!(
            answer(&mut bench, &packet),
            Err(Refusal::NotAllowed),
            "{who}"
        );
        bench.send(packet.clone());
        assert_eq!(bench.actor(HERE), before, "{who}");
        assert_eq!(bench.block(HERE), "minecraft:command_block", "{who}");
        assert!(
            super::super::used(bench.world(), player, HERE).is_none(),
            "{who}"
        );
        assert!(
            !super::super::may_break(bench.world(), player, HERE),
            "{who}"
        );
        back(bench.world(), player);
    }
    bench.tick(3);
    assert!(!bench.marked());
    // The same packet from who may.
    assert_eq!(answer(&mut bench, &packet), Ok(()));
    bench.tick(2);
    assert!(bench.marked());
}

/// An edit is refused for what is wrong with it: the place, the block there, a
/// field.
#[test]
fn an_edit_names_a_command_block_in_reach_and_keeps_its_bounds() {
    let mut bench = Bench::new();
    let IVec3 { x, y, z } = HERE;
    bench.command_block(HERE, 1);
    bench.done(&format!("setblock {x} {y} {} structure_block", z + 1));
    bench.0.set(HERE - IVec3::Z, "minecraft:stone");
    let far = IVec3::new(8, y, 0);
    bench.command_block(far, 1);
    bench.send(edit(HERE, IMPULSE, "say mine"));
    let before = bench.actor(HERE);

    let minecart = CommandBlockUpdatePacket {
        target: CommandBlockUpdatePacketTarget::EntityCommandTarget(
            CommandBlockUpdatePacketPayloadEntityCommandTarget::default(),
        ),
        ..edit(HERE, IMPULSE, "say hi")
    };
    // Long in bytes, not in characters.
    let long = "\u{1F600}".repeat(MAX_COMMAND / 4 + 1);
    let cases = [
        (edit(far, IMPULSE, "say hi"), Refusal::OutOfReach),
        (
            edit(IVec3::new(1_000_000, y, 0), IMPULSE, "say hi"),
            Refusal::OutOfReach,
        ),
        (
            edit(IVec3::new(i32::MAX, i32::MIN, i32::MAX), IMPULSE, "say hi"),
            Refusal::OutOfReach,
        ),
        (
            edit(HERE - IVec3::Z, IMPULSE, "say hi"),
            Refusal::WrongBlock,
        ),
        (
            edit(HERE + IVec3::Z, IMPULSE, "say hi"),
            Refusal::WrongBlock,
        ),
        (
            edit(HERE + IVec3::Y, IMPULSE, "say hi"),
            Refusal::WrongBlock,
        ),
        (minecart, Refusal::WrongBlock),
        (edit(HERE, 3, "say hi"), Refusal::BadValue),
        (edit(HERE, u32::MAX, "say hi"), Refusal::BadValue),
        (edit(HERE, IMPULSE, &long), Refusal::BadValue),
        (
            CommandBlockUpdatePacket {
                name: "n".repeat(257).into(),
                ..edit(HERE, IMPULSE, "say hi")
            },
            Refusal::BadValue,
        ),
        (
            CommandBlockUpdatePacket {
                tick_delay: -1,
                ..edit(HERE, IMPULSE, "say hi")
            },
            Refusal::BadValue,
        ),
    ];
    for (index, (packet, refusal)) in cases.iter().enumerate() {
        assert_eq!(answer(&mut bench, packet), Err(*refusal), "case {index}");
    }
    assert_eq!(bench.actor(HERE), before);

    // The largest values that pass are saved, and set nothing off now.
    let longest = CommandBlockUpdatePacket {
        tick_delay: i32::MAX,
        name: "n".repeat(256).into(),
        ..always(edit(HERE, IMPULSE, &"x".repeat(MAX_COMMAND)), false)
    };
    assert_eq!(answer(&mut bench, &longest), Ok(()));
    assert_eq!(bench.text(HERE, "Command").len(), MAX_COMMAND);
    // The client's own idea of the last output is not kept.
    assert_eq!(bench.text(HERE, "LastOutput"), "");
    bench.tick(2);
}

/// The longest command, in bytes.
const MAX_COMMAND: usize = 32_767;

/// Edits take from the budget every packet of a player takes from.
#[test]
fn edits_have_a_rate() {
    let mut bench = Bench::new();
    bench.command_block(HERE, 1);
    let player = bench.0.player;
    let packet = edit(HERE, IMPULSE, &"x".repeat(MAX_COMMAND));
    let answers: Vec<_> = (0..3)
        .map(|_| command_block_update(bench.world(), player, &packet))
        .collect();
    assert_eq!(
        answers,
        [Ok(()), Err(Refusal::TooFast), Err(Refusal::TooFast)]
    );
}

/// Every command a stored command may run, by its canonical name. A command that is not
/// here gives or takes rights, stops or saves the server, changes its settings or sends
/// players to another one. `/kick` is here: BDS gives it to operators.
#[rustfmt::skip]
const STORED: &[&str] = &[
    "aimassist",
    "camera",
    "camerashake",
    "clear",
    "clearspawnpoint",
    "clone",
    "controlscheme",
    "damage",
    "daylock",
    "dialogue",
    "difficulty",
    "effect",
    "enchant",
    "event",
    "execute",
    "fill",
    "fog",
    "function",
    "gamemode",
    "gamerule",
    "gametest",
    "give",
    "help",
    "hud",
    "inputpermission",
    "kick",
    "kill",
    "list",
    "locate",
    "loot",
    "me",
    "mobevent",
    "music",
    "packstack",
    "particle",
    "playanimation",
    "playsound",
    "recipe",
    "replaceitem",
    "ride",
    "say",
    "schedule",
    "scoreboard",
    "scriptevent",
    "setblock",
    "setworldspawn",
    "spawnpoint",
    "spreadplayers",
    "stopsound",
    "structure",
    "summon",
    "tag",
    "teleport",
    "tell",
    "tellraw",
    "testfor",
    "testforblock",
    "testforblocks",
    "tickingarea",
    "time",
    "title",
    "titleraw",
    "toggledownfall",
    "weather",
    "xp",
];

/// A stored command may run these and no others: a new command, or one whose level is
/// another, is for somebody to decide on (decision 0111), not to slip in.
#[test]
fn a_stored_command_may_run_these_commands_only() {
    let bench = &mut Bench::new();
    let source = CommandSource::stored_command(
        bench.world(),
        SourceKind::CommandBlock,
        HERE.as_dvec3(),
        "!".into(),
    );
    let schema = CommandSchema::vanilla();
    let mut may = std::collections::BTreeSet::new();
    for overload in every_overload(&schema) {
        match crate::command::prepare(bench.world(), &schema, &source, &overload.text) {
            Ok(_) => {
                may.insert(overload.command.name.as_str());
            }
            Err(refused) => {
                let key = &refused.messages[0].key;
                let line = &overload.text;
                assert_eq!(key, "commands.generic.error.permissions", "{line}");
            }
        }
    }
    assert_eq!(may.into_iter().collect::<Vec<_>>(), STORED);
}

/// No command above `gamedirectors` runs from a block, whatever source the
/// runner is given and whoever it runs as: the refusal is all it answers, but
/// for the `commands.execute.failed` that `/execute` adds to every failure (the
/// last message, which the block keeps).
#[test]
fn stored_commands_have_no_console_rights() {
    let mut bench = Bench::new();
    let player = bench.0.player;
    set_access(bench.world(), player, Access::from(false));
    let name = bench.world().get::<PlayerName>(player).unwrap().0.clone();
    let schema = CommandSchema::vanilla();
    let sources = [
        CommandSource::stored_command(
            bench.world(),
            SourceKind::CommandBlock,
            HERE.as_dvec3(),
            "!".into(),
        ),
        CommandSource::stored_command(
            bench.world(),
            SourceKind::Actor(crate::dimension::ActorRef::new(
                crate::dimension::Dimension::Overworld,
                player,
            )),
            HERE.as_dvec3(),
            "!".into(),
        ),
        CommandSource::server(),
    ];
    let mut lines = 0;
    for overload in every_overload(&schema) {
        if overload.command.permission <= CommandPermission::GameDirectors {
            continue;
        }
        let typed = overload.text.split(' ').next().unwrap().to_owned();
        let refused = (
            "commands.generic.error.permissions".to_owned(),
            vec![overload.command.name.clone()],
        );
        let failed = (
            "commands.execute.failed".to_owned(),
            vec![typed, name.clone()],
        );
        for (line, answers) in [
            (overload.text.clone(), vec![refused.clone()]),
            (
                format!("execute as @a run {}", overload.text),
                vec![refused, failed],
            ),
        ] {
            for source in &sources {
                let ran = runner::run_stored(bench.world(), source.clone(), &line);
                assert_eq!(ran.success_count, 0, "{line}");
                assert_eq!(ran.last_output.as_ref(), answers.last(), "{line}");

                // Every message, with the rights the runner leaves a source.
                let mut source = source.clone();
                source.permission = CommandPermission::GameDirectors;
                let output = execute(bench.world(), source, &line);
                let messages: Vec<_> = output
                    .messages
                    .into_iter()
                    .map(|message| (message.key, message.params))
                    .collect();
                assert_eq!(messages, answers, "{line}");
                lines += 1;
            }
        }
    }
    assert!(lines > 100, "{lines}");
    assert!(bench.world().get::<Operator>(player).is_none());
}

/// The same through a block in the world: `/op`, alone, borrowed and from a
/// function that it schedules.
#[test]
fn a_command_block_makes_no_operator() {
    use crate::command::exec::FunctionRegistry;
    let mut bench = Bench::new();
    let mut functions = FunctionRegistry::default();
    functions.insert("lend", "op @a\npermission set @a operator\n");
    bench.world().insert_resource(functions);
    bench.command_block(HERE, 1);
    let player = bench.0.player;
    for command in [
        "op BDSSweep",
        "/op @a",
        "execute as @a at @s run op @a",
        "function lend",
        "schedule delay add lend 2",
    ] {
        set_access(bench.world(), player, Access::from(true));
        bench.send(always(edit(HERE, IMPULSE, command), false));
        assert_eq!(bench.text(HERE, "Command"), command);
        set_access(bench.world(), player, Access::from(false));
        bench.tick(6);
        assert!(bench.world().get::<Operator>(player).is_none(), "{command}");
    }
}

/// The commands that would put a filled command block into the world, and the
/// ones that would make an item of it, are operators'.
#[test]
fn members_reach_no_command_that_copies_blocks() {
    let mut bench = Bench::new();
    let IVec3 { x, y, z } = HERE;
    bench.command_block(HERE, 1);
    bench.send(always(edit(HERE, REPEATING, &mark()), false));
    bench.done(&format!("structure save trap {x} {y} {z} {x} {y} {z}"));
    bench.0.set(HERE, "minecraft:air");
    let player = bench.0.player;
    set_access(bench.world(), player, Access::from(false));
    for line in [
        "structure load trap 2 -60 2",
        "clone 2 -60 0 2 -60 0 2 -60 2",
        "setblock 2 -60 2 command_block",
        "fill 2 -60 2 2 -60 2 repeating_command_block",
        "give @s command_block",
        "replaceitem entity @s slot.hotbar 0 command_block",
    ] {
        let output = crate::command::run_as_player(bench.world(), player, line).unwrap();
        let key = &output.messages[0].key;
        // Who is no operator selects nobody, and hears of that first.
        let refusal = if line.contains('@') {
            "commands.generic.permission.selector"
        } else {
            "commands.generic.error.permissions"
        };
        assert_eq!(key, refusal, "{line}");
    }
    bench.tick(3);
    assert!(!bench.marked());
    assert_eq!(bench.block(IVec3::new(2, -60, 2)), "minecraft:air");
}

/// The user data a hostile client or a doctored save could give an item: a
/// command block's fields where a block actor's data might be looked for.
fn loaded_item(bench: &mut Bench, block: &str) -> crate::item::ItemStack {
    let mut fields = std::collections::HashMap::from([
        ("Command".to_owned(), block_actors::string(&mark())),
        ("auto".to_owned(), block_actors::byte(1)),
        ("powered".to_owned(), block_actors::byte(1)),
        ("structureName".to_owned(), block_actors::string("trap")),
    ]);
    let nested = NBTTag::Compound(tag::Compound(fields.clone()));
    for key in ["BlockEntityTag", "block_entity_data", "Block"] {
        fields.insert(key.to_owned(), nested.clone());
    }
    let stack = crate::server::game::world_stack(bench.world(), block, 1).expect("vanilla item");
    with_item_tag(&stack, tag::Compound(fields)).into_slot()
}

/// Clicks the top of the floor at `HERE` with what the player holds, as its
/// client does.
fn click(bench: &mut Bench) {
    let player = bench.0.player;
    let world = bench.world();
    let held = world
        .get::<MainInventory>(player)
        .unwrap()
        .0
        .item(0)
        .cloned();
    let ids = crate::server::game::types::block_network_ids(world);
    let item = crate::server::game::inventory::wire_item(&held.unwrap(), ids);
    let eye = world.get::<Position>(player).unwrap().0;
    bench.send(InventoryTransactionPacket {
        transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(Box::new(
            ItemUseInventoryTransaction {
                position: block_pos(HERE - IVec3::Y),
                face: 1,
                slot: 0,
                item: item.expect("the stack goes on the wire"),
                from_position: Vec3 {
                    x: eye.x as f32,
                    y: eye.y as f32,
                    z: eye.z as f32,
                },
                click_position: Vec3 {
                    x: 0.5,
                    y: 1.0,
                    z: 0.5,
                },
                ..Default::default()
            },
        )),
        ..Default::default()
    });
    bench.tick(2);
}

/// Outsiders place none of the blocks; what an operator places is blank,
/// whatever its item carries, and turned to the one who placed it.
#[test]
fn an_item_never_carries_a_command() {
    let blocks = [
        "minecraft:command_block",
        "minecraft:repeating_command_block",
        "minecraft:chain_command_block",
        "minecraft:structure_block",
    ];
    let mut bench = Bench::new();
    let player = bench.0.player;
    let world = bench.world();
    *world.get_mut::<HeldSlot>(player).unwrap() = HeldSlot(0);
    // Facing south, level.
    *world.get_mut::<Rotation>(player).unwrap() = Rotation::new(0.0, 0.0);
    for block in blocks {
        for (who, change, back) in outsiders() {
            let item = loaded_item(&mut bench, block);
            bench.0.put(0, item);
            change(bench.world(), player);
            click(&mut bench);
            assert_eq!(bench.block(HERE), "minecraft:air", "{block} of {who}");
            back(bench.world(), player);
        }
        let item = loaded_item(&mut bench, block);
        bench.0.put(0, item);
        click(&mut bench);
        assert_eq!(bench.block(HERE), block);
        if block == "minecraft:structure_block" {
            assert_eq!(bench.text(HERE, "structureName"), "");
            let mode = bench.state(HERE, "structure_block_type");
            assert_eq!(mode, Some(StateValue::Str("data")), "as BDS shows it");
        } else {
            assert_eq!(bench.text(HERE, "Command"), "");
            let north = Some(StateValue::Int(2));
            assert_eq!(bench.state(HERE, "facing_direction"), north);
        }
        bench.tick(5);
        assert!(!bench.marked(), "{block}");
        bench.0.set(HERE, "minecraft:air");
    }
}

/// Picking a command block "with its data" gives the plain item.
#[test]
fn a_picked_block_leaves_its_command_behind() {
    let mut bench = Bench::new();
    bench.command_block(HERE, 1);
    bench.send(edit(HERE, IMPULSE, "say secret"));
    let player = bench.0.player;
    for operator in [true, false] {
        set_access(bench.world(), player, Access::from(operator));
        bench.0.clear();
        bench.send(BlockPickRequestPacket {
            position: block_pos(HERE),
            with_data: true,
            max_slots: 9,
        });
        bench.tick(1);
        let inventory = bench.world().get::<MainInventory>(player).unwrap();
        for stack in inventory.0.slots() {
            let data = stack.user_data();
            let secret = data.windows(6).any(|bytes| bytes == b"secret");
            assert!(!secret, "{}", stack.item_id());
        }
    }
}

/// A window that is open when the rights go is closed, and what the client
/// still sends for it is refused.
#[test]
fn an_open_editor_gives_no_rights() {
    let mut bench = Bench::new();
    bench.command_block(HERE, 1);
    let player = bench.0.player;
    assert!(super::super::used(bench.world(), player, HERE).is_some());
    bench.0.drain();
    set_access(bench.world(), player, Access::from(false));
    let closed = bench.0.drain().into_iter().any(|packet| {
        matches!(packet, McpePacketData::ContainerClosePacket(close) if close.server_initiated_close)
    });
    assert!(closed);
    let packet = always(edit(HERE, IMPULSE, &mark()), false);
    assert_eq!(answer(&mut bench, &packet), Err(Refusal::NotAllowed));
}

/// The structure block's packet does not reach a command block, nor the other
/// way round.
#[test]
fn each_packet_edits_its_own_block() {
    let mut bench = Bench::new();
    bench.command_block(HERE, 1);
    bench.send(edit(HERE, IMPULSE, "say mine"));
    let before = bench.actor(HERE);
    let player = bench.0.player;
    let packet = StructureBlockUpdatePacket {
        block_position: block_pos(HERE),
        structure_data: StructureEditorData {
            structure_name: jolyne::valentine::types::BedrockSafetyRedactableString {
                unredacted: "trap".into(),
                redacted: None,
            },
            ..Default::default()
        },
        trigger: true,
        is_waterlogged: false,
        keep_structure_void: false,
    };
    let answer = crate::server::game::operator_blocks::structure_block_update(
        bench.world(),
        player,
        &packet,
    );
    assert_eq!(answer, Err(Refusal::WrongBlock));
    assert_eq!(bench.actor(HERE), before);
}
