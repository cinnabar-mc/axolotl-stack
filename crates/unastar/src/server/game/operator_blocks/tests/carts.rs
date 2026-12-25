//! Minecarts with a command block: who writes their command, when it runs, and
//! that it stays with the cart.

use jolyne::valentine::actor_data_i_ds as ids;
use jolyne::valentine::types::{
    ActorRuntimeId, CommandBlockUpdatePacketPayloadEntityCommandTarget, DataItemEntryPayload,
};

use super::hostile::{answer, outsiders};
use super::*;
use crate::entity::components::{ContainerWindows, DroppedItem, ItemEntityStack, RuntimeId};
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::kill_mob;
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::server::game::operator_blocks::Refusal;
use crate::server::game::operator_blocks::minecart::used;

const CART: &str = "minecraft:command_block_minecart";

fn carts(bench: &mut Bench) -> Vec<Entity> {
    let world = bench.world();
    world
        .query::<(Entity, &MobKind)>()
        .iter(world)
        .filter(|(_, kind)| kind.0.identifier.as_ref() == CART)
        .map(|(cart, _)| cart)
        .collect()
}

/// A cart on an activator rail at [`HERE`].
fn cart(bench: &mut Bench) -> Entity {
    let IVec3 { x, y, z } = HERE;
    bench.0.set(HERE, "minecraft:activator_rail");
    bench.done(&format!("summon command_block_minecart {x} {y} {z}"));
    bench.tick(2);
    carts(bench)[0]
}

fn write(bench: &mut Bench, cart: Entity, command: &str) -> CommandBlockUpdatePacket {
    let id = bench.world().get::<RuntimeId>(cart).unwrap().0;
    CommandBlockUpdatePacket {
        target: CommandBlockUpdatePacketTarget::EntityCommandTarget(
            CommandBlockUpdatePacketPayloadEntityCommandTarget {
                target_runtime_id: ActorRuntimeId {
                    actor_runtime_id: id as u64,
                },
            },
        ),
        ..edit(HERE, IMPULSE, command)
    }
}

fn power(bench: &mut Bench, on: bool) {
    let block = if on {
        "minecraft:redstone_block"
    } else {
        "minecraft:air"
    };
    bench.0.set(HERE + IVec3::X, block);
}

/// `rail_sensor` (`tick_command_block_on_activate`): the command runs while the
/// rail under the cart is on, every `TickDelay` ticks, and never without power.
#[test]
fn a_carts_command_runs_on_a_rail_that_is_on() {
    let mut bench = Bench::new();
    bench.done("scoreboard objectives add runs dummy");
    let cart = cart(&mut bench);
    let packet = CommandBlockUpdatePacket {
        tick_delay: 5,
        ..write(&mut bench, cart, &count("cart"))
    };
    assert_eq!(answer(&mut bench, &packet), Ok(()));
    bench.tick(20);
    assert_eq!(bench.score("cart"), -1, "the rail is off");
    power(&mut bench, true);
    bench.tick(40);
    let runs = bench.score("cart");
    assert!((6..=8).contains(&runs), "{runs} runs in 40 ticks");
    power(&mut bench, false);
    bench.tick(8);
    let runs = bench.score("cart");
    bench.tick(20);
    assert_eq!(bench.score("cart"), runs, "off again");

    // The editor that opens reads what the cart holds now: it is told first.
    bench.0.drain();
    let player = bench.0.player;
    assert!(used(bench.world(), player, cart));
    let sent = bench.0.drain();
    let told = sent.iter().position(|packet| {
        matches!(packet, McpePacketData::SetActorDataPacket(data)
        if data.actor_data.data.iter().any(|row| {
            row.id == ids::LAST_COMMAND_OUTPUT
                && matches!(&row.payload, DataItemEntryPayload::DataItemStringPayload(text)
                    if !text.value.is_empty())
        }))
    });
    let opened = sent
        .iter()
        .position(|packet| matches!(packet, McpePacketData::ContainerOpenPacket(_)));
    assert!(told.expect("its data") < opened.expect("the editor"));
}

/// Only an operator in creative, near the cart, opens its editor or writes its
/// command, within the bounds a block's command has.
#[test]
fn outsiders_write_no_carts_command() {
    let mut bench = Bench::new();
    let cart = cart(&mut bench);
    power(&mut bench, true);
    let packet = write(&mut bench, cart, &mark());
    let player = bench.0.player;
    for (who, change, back) in outsiders() {
        change(bench.world(), player);
        assert_eq!(
            answer(&mut bench, &packet),
            Err(Refusal::NotAllowed),
            "{who}"
        );
        assert!(!used(bench.world(), player, cart), "{who}");
        back(bench.world(), player);
    }
    let bad = CommandBlockUpdatePacket {
        tick_delay: -1,
        ..packet.clone()
    };
    assert_eq!(answer(&mut bench, &bad), Err(Refusal::BadValue));
    let long = write(&mut bench, cart, &"x".repeat(40_000));
    assert_eq!(answer(&mut bench, &long), Err(Refusal::BadValue));
    bench.done("summon command_block_minecart 15 -60 0");
    let far = carts(&mut bench)
        .into_iter()
        .find(|other| *other != cart)
        .unwrap();
    let distant = write(&mut bench, far, &mark());
    assert_eq!(answer(&mut bench, &distant), Err(Refusal::OutOfReach));
    bench.done("summon cow 1 -60 2");
    let world = bench.world();
    let cow = world
        .query::<(Entity, &MobKind)>()
        .iter(world)
        .find(|(_, kind)| kind.0.identifier.as_ref() == "minecraft:cow")
        .map(|(cow, _)| cow)
        .unwrap();
    let other = write(&mut bench, cow, &mark());
    assert_eq!(answer(&mut bench, &other), Err(Refusal::WrongBlock));
    bench.tick(10);
    assert!(!bench.marked(), "nobody's command ran");

    // Who may opens the editor of this cart, once.
    bench.0.drain();
    assert!(used(bench.world(), player, cart));
    let windows = bench.world().get::<ContainerWindows>(player).unwrap();
    assert!(windows.open_id().is_some());
    assert_eq!(answer(&mut bench, &packet), Ok(()));
    bench.tick(5);
    assert!(bench.marked());
}

/// A cart's command has the rights a block's has: it makes nobody an operator,
/// and does not stop the server.
#[test]
fn a_cart_makes_no_operator() {
    let mut bench = Bench::new();
    let cart = cart(&mut bench);
    power(&mut bench, true);
    bench.done("summon cow 1 -60 2");
    for command in ["op @a", "stop", "permission reload"] {
        let packet = write(&mut bench, cart, command);
        assert_eq!(answer(&mut bench, &packet), Ok(()));
        bench.tick(5);
        let record = encode_for_tests(bench.world(), cart);
        let NBTTag::Compound(record) =
            NBTTag::read(&mut &record[..], zuri_nbt::encoding::LittleEndian).unwrap()
        else {
            panic!("no compound");
        };
        assert_eq!(
            record.0.get("SuccessCount"),
            Some(&NBTTag::Int(0i32.into())),
            "{command}"
        );
    }
}

/// The command is saved with the cart and runs again after a load; a broken cart
/// leaves an item without it.
#[test]
fn a_command_stays_with_its_cart() {
    let mut bench = Bench::new();
    let cart = cart(&mut bench);
    let packet = write(&mut bench, cart, &mark());
    assert_eq!(answer(&mut bench, &packet), Ok(()));
    let record = encode_for_tests(bench.world(), cart);
    bench.world().despawn(cart);
    let cart = restore_mob(bench.world(), &record).unwrap();
    power(&mut bench, true);
    bench.tick(5);
    assert!(bench.marked());

    kill_mob(bench.world(), cart);
    bench.tick(1);
    assert!(carts(&mut bench).is_empty());
    bench.0.set(MARK, "minecraft:air");
    bench.tick(5);
    assert!(!bench.marked(), "it is gone with its cart");
    let world = bench.world();
    let left: Vec<bool> = world
        .query_filtered::<&ItemEntityStack, With<DroppedItem>>()
        .iter(world)
        .map(|stack| stack.0 == crate::item::test_support::stack(stack.0.item_id(), stack.0.count))
        .collect();
    assert!(left.iter().all(|plain| *plain), "{left:?}");
}
