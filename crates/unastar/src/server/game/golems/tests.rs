//! Golem patterns in every orientation, and golems built by a survival
//! player's clicks.

use jolyne::valentine::types::BlockPos;

use super::*;
use crate::entity::components::{DroppedItem, MainInventory, Position};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::HurtByTargetGoal;
use crate::entity::systems::physics::tests::TestBlocks;
use crate::server::game::capture_replay::Replay;
use crate::server::game::packet_queues::{BlockAction, BlockPacketQueue};
use crate::server::game::world_stack;

const HEAD: IVec3 = IVec3::new(0, 70, 0);
const CARVED: &str = "minecraft:carved_pumpkin";
const LIT: &str = "minecraft:lit_pumpkin";
const SNOW: &str = "minecraft:snow";
const IRON: &str = "minecraft:iron_block";

fn ids() -> GolemBlocks {
    GolemBlocks::resolve(BlockRegistry::vanilla()).expect("vanilla has every golem block")
}

/// The iron golem's body leading `down` from [`HEAD`], its arms along `arm`.
fn iron_body(head: &str, down: IVec3, arm: IVec3) -> TestBlocks {
    let mut blocks = TestBlocks::default();
    blocks.set(HEAD, head);
    for offset in [down, down + arm, down - arm, down * 2] {
        blocks.set(HEAD + offset, IRON);
    }
    blocks
}

#[test]
fn golems_stand_in_every_orientation_with_either_pumpkin() {
    let (mut snow, mut iron) = (0, 0);
    for head in [CARVED, LIT] {
        for down in DIRECTIONS {
            let mut blocks = TestBlocks::default();
            blocks.set(HEAD, head);
            blocks.set(HEAD + down, SNOW);
            blocks.set(HEAD + down * 2, SNOW);
            let built = built_at(&blocks, &ids(), HEAD).expect("a snow golem");
            assert_eq!(built.actor, SNOW_GOLEM);
            assert_eq!(built.blocks, [HEAD, HEAD + down, HEAD + down * 2]);
            snow += 1;
            for arm in [IVec3::X, IVec3::Y, IVec3::Z] {
                if arm.dot(down) != 0 {
                    continue;
                }
                let built = built_at(&iron_body(head, down, arm), &ids(), HEAD)
                    .unwrap_or_else(|| panic!("an iron golem down {down}, arms {arm}"));
                assert_eq!(built.actor, IRON_GOLEM);
                assert_eq!(built.blocks.len(), 5);
                assert_eq!(built.blocks[4], HEAD + down * 2, "it stands at its legs");
                iron += 1;
            }
        }
    }
    assert_eq!((snow, iron), (12, 24));
}

#[test]
fn an_incomplete_body_or_a_plain_pumpkin_builds_nothing() {
    let (down, arm) = (IVec3::NEG_Y, IVec3::X);
    assert!(built_at(&iron_body(CARVED, down, arm), &ids(), HEAD).is_some());
    assert!(built_at(&iron_body("minecraft:pumpkin", down, arm), &ids(), HEAD).is_none());
    // Every body block is needed.
    for offset in [down, down + arm, down - arm, down * 2] {
        let mut blocks = iron_body(CARVED, down, arm);
        blocks.set(HEAD + offset, "minecraft:stone");
        assert!(
            built_at(&blocks, &ids(), HEAD).is_none(),
            "without {offset}"
        );
    }
    // The corners beside the head and the legs must be empty.
    for corner in [arm, -arm, down * 2 + arm, down * 2 - arm] {
        let mut blocks = iron_body(CARVED, down, arm);
        blocks.set(HEAD + corner, "minecraft:dirt");
        assert!(built_at(&blocks, &ids(), HEAD).is_none(), "with {corner}");
    }
    // A block of the wrong golem.
    let mut mixed = TestBlocks::default();
    mixed.set(HEAD, CARVED);
    mixed.set(HEAD + down, SNOW);
    mixed.set(HEAD + down * 2, IRON);
    assert!(built_at(&mixed, &ids(), HEAD).is_none());
}

/// The player clicks the top of `clicked` with the held stack.
fn click_top(replay: &mut Replay, clicked: IVec3) {
    let player = replay.player;
    let world = replay.world();
    let stack = world
        .get::<MainInventory>(player)
        .unwrap()
        .0
        .item(0)
        .unwrap()
        .clone();
    let id = stack.item().unwrap().network_id();
    let block_runtime_id = crate::server::game::types::block_network_ids(world)
        .item_block_to_wire(id, u32::try_from(stack.runtime_id).unwrap());
    let click = jolyne::valentine::ItemUseInventoryTransaction {
        position: BlockPos {
            x: clicked.x,
            y: clicked.y,
            z: clicked.z,
        },
        face: 1,
        slot: 0,
        item: jolyne::valentine::CerealizerNetworkItemStackDescriptorSerializedData {
            id: i16::try_from(id).unwrap(),
            stacksize: u16::from(stack.count),
            block_runtime_id,
            ..Default::default()
        },
        ..Default::default()
    };
    world
        .resource_mut::<BlockPacketQueue>()
        .0
        .push((player, BlockAction::BlockClick(click)));
    replay.tick();
}

/// Every mob's identifier and feet.
fn mobs(world: &mut World) -> Vec<(String, DVec3)> {
    world
        .query::<(&MobKind, &Position)>()
        .iter(world)
        .map(|(kind, position)| (kind.0.identifier.to_string(), position.0))
        .collect()
}

/// `minecraft:carved_pumpkin`, `minecraft:lit_pumpkin`: placed last by a
/// survival player, the pumpkin and the body turn into the golem, one pumpkin
/// is used and nothing drops. The same body under a block that is no pumpkin
/// stays.
#[test]
fn a_survival_player_builds_golems_with_a_pumpkin_placed_last() {
    let feet = IVec3::new(2, -60, 0);
    let snow: &[(IVec3, &str)] = &[(IVec3::ZERO, SNOW), (IVec3::Y, SNOW)];
    let iron: &[(IVec3, &str)] = &[
        (IVec3::ZERO, IRON),
        (IVec3::Y, IRON),
        (IVec3::new(0, 1, 1), IRON),
        (IVec3::new(0, 1, -1), IRON),
    ];
    for (body, top, golem) in [
        (snow, CARVED, Some("minecraft:snow_golem")),
        (iron, LIT, Some("minecraft:iron_golem")),
        (iron, "minecraft:stone", None),
    ] {
        let mut replay = Replay::new();
        for &(offset, name) in body {
            replay.set(feet + offset, name);
        }
        let held = world_stack(replay.world(), top, 2).unwrap();
        replay.put(0, held);
        replay.drain();
        click_top(&mut replay, feet + IVec3::Y);

        let player = replay.player;
        let world = replay.world();
        let left = world.get::<MainInventory>(player).unwrap().0.item(0);
        assert_eq!(left.unwrap().count, 1, "{top}: one block used");
        let built = mobs(world);
        let head = feet + IVec3::Y * 2;
        let Some(golem) = golem else {
            assert!(built.is_empty(), "{top}: {built:?}");
            assert_ne!(world.block_at(head), Some(ids().air), "{top} was placed");
            continue;
        };
        assert_eq!(
            built,
            [(golem.to_owned(), DVec3::new(2.5, -60.0, 0.5))],
            "{top}"
        );
        for pos in body.iter().map(|(offset, _)| feet + *offset).chain([head]) {
            assert_eq!(world.block_at(pos), Some(ids().air), "{top}: {pos}");
        }
        let drops = world
            .query_filtered::<Entity, With<DroppedItem>>()
            .iter(world)
            .count();
        assert_eq!(drops, 0, "{top}");
        if golem == "minecraft:iron_golem" {
            // `minecraft:player_created` leaves players out of its anger.
            let spares = |goal: &HurtByTargetGoal| format!("{:?}", goal.base.entries);
            let entries = world
                .query::<&HurtByTargetGoal>()
                .iter(world)
                .map(spares)
                .collect::<String>();
            assert!(entries.contains("player"), "{entries}");
        }
    }
}

/// A pumpkin on a copper block, waxed or not: the golem stands in the
/// pumpkin's place, as oxidised as the block, which is a copper chest as old
/// now.
#[test]
fn a_pumpkin_on_copper_makes_a_copper_golem_and_its_chest() {
    use crate::entity::definition::properties::ActorProperties;
    let feet = IVec3::new(2, -60, 0);
    for (copper, stage, chest) in [
        ("minecraft:copper_block", "unoxidized", "copper_chest"),
        (
            "minecraft:waxed_weathered_copper",
            "weathered",
            "weathered_copper_chest",
        ),
        (
            "minecraft:oxidized_copper",
            "oxidized",
            "oxidized_copper_chest",
        ),
    ] {
        let mut replay = Replay::new();
        replay.set(feet, copper);
        let held = world_stack(replay.world(), CARVED, 1).unwrap();
        replay.put(0, held);
        click_top(&mut replay, feet);
        let world = replay.world();
        let built = mobs(world);
        let [(golem, at)] = built.as_slice() else {
            panic!("{built:?}");
        };
        assert_eq!(golem, "minecraft:copper_golem");
        // On the chest, which is lower than the block was.
        assert!(at.distance(DVec3::new(2.5, -59.0, 0.5)) < 0.2, "{at}");
        let properties = world
            .query_filtered::<&ActorProperties, With<MobKind>>()
            .single(world)
            .unwrap();
        let slot = properties.layout().slot("minecraft:oxidation_level");
        let slot = slot.unwrap();
        let value = properties.value(&slot).unwrap();
        assert_eq!(properties.layout().enum_value(&slot, value), Some(stage));
        let state = world.block_at(feet).unwrap();
        let block = world.registry().get_by_runtime_id(state).unwrap();
        assert_eq!(block.string_id, format!("minecraft:{chest}"));
        let slots = crate::server::game::containers::command_container_slots(world, feet);
        assert_eq!(slots.map(|slots| slots.len()), Some(27));
        assert_eq!(world.block_at(feet + IVec3::Y), Some(ids().air));
    }
}
