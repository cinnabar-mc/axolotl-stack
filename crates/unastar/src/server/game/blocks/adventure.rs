//! What an adventure player may do to blocks: use them (doors, chests, beds)
//! like anyone, but break a block only with an item whose can-destroy list
//! names it, and use an item on one only when the item's can-place-on list
//! does. `/give` writes the lists; the server reads them from its own stack,
//! never from the client's.
//!
//! The rule is public reference (Minecraft Wiki "Adventure", Bedrock Edition);
//! what BDS answers a refused click with is not measured.

use bevy_ecs::prelude::*;

use super::{block_at, held_item};
use crate::entity::components::GameMode;
use crate::item::ItemStack;
use crate::item::enchant::block_lists;
use crate::server::game::types::BlockRegistryResource;

/// Whether `player`'s game mode lets it break the block at `position`.
pub(super) fn may_break(world: &World, player: Entity, position: (i32, i32, i32)) -> bool {
    allows(world, player, position, |stack| block_lists(stack).1)
}

/// Whether `player`'s game mode lets it use its item on the block at
/// `clicked`.
pub(super) fn may_use_item_on(world: &World, player: Entity, clicked: (i32, i32, i32)) -> bool {
    allows(world, player, clicked, |stack| block_lists(stack).0)
}

fn allows(
    world: &World,
    player: Entity,
    position: (i32, i32, i32),
    list: fn(&ItemStack) -> Vec<String>,
) -> bool {
    if world.get::<GameMode>(player) != Some(&GameMode::Adventure) {
        return true;
    }
    let listed = held_item(world, player).map(|stack| list(&stack));
    let block = block_at(world, position).and_then(|state| {
        world
            .get_resource::<BlockRegistryResource>()?
            .0
            .get_by_runtime_id(state)
    });
    // A list may leave the namespace out.
    let bare = |name: &str| name.trim_start_matches("minecraft:").to_owned();
    listed.zip(block).is_some_and(|(listed, block)| {
        let block = bare(&block.string_id);
        listed.iter().any(|name| bare(name) == block)
    })
}

#[cfg(test)]
mod tests {
    use glam::IVec3;
    use jolyne::valentine::types::ItemUseInventoryTransaction;

    use super::super::infested_tests::{MINED, mine, server};
    use super::super::tile_drops_tests::take_drops;
    use super::super::*;
    use crate::entity::components::{GameMode, MainInventory, Rotation};
    use crate::entity::systems::BlockSource;
    use crate::item::ItemStack;
    use crate::item::enchant::with_block_lists;
    use crate::item::test_support::stack;
    use crate::registry::BlockRegistry;
    use crate::server::game::inventory::wire_item;

    fn state(name: &str) -> u32 {
        BlockRegistry::vanilla()
            .default_state_id_by_name(name)
            .expect(name)
    }

    fn hold(world: &mut World, player: Entity, stack: ItemStack) {
        let mut main = world.get_mut::<MainInventory>(player).unwrap();
        main.0.set_item(0, stack).unwrap();
    }

    /// The player clicks the top of [`MINED`] with what it holds.
    fn click(world: &mut World, player: Entity) {
        let held = held_item(world, player).unwrap_or_else(ItemStack::empty);
        let ids = crate::server::game::types::block_network_ids(world);
        let data = ItemUseInventoryTransaction {
            position: BlockPos {
                x: MINED.x,
                y: MINED.y,
                z: MINED.z,
            },
            face: 1,
            slot: 0,
            item: wire_item(&held, ids).unwrap(),
            click_position: Vec3 {
                x: 0.5,
                y: 1.0,
                z: 0.5,
            },
            ..Default::default()
        };
        handle_block_click(world, player, &data);
        let events = world.resource_mut::<EventBuffer>().drain();
        for event in &events {
            if matches!(event, ServerEvent::BlockPlace { .. }) {
                commit_block_event(world, event);
            }
        }
    }

    fn breaks(world: &mut World, player: Entity) -> bool {
        let start = jolyne::valentine::PlayerBlockActionData {
            player_action_type: EnumsPlayerActionType::Startdestroyblock,
            position: BlockPos {
                x: MINED.x,
                y: MINED.y,
                z: MINED.z,
            },
            facing: 3,
        };
        world.entity_mut(player).insert(BreakingState::default());
        process_auth_input_block_actions(world, player, &[start]);
        world
            .get::<BreakingState>(player)
            .is_some_and(|breaking| breaking.position.is_some())
    }

    /// Without a list an adventure player breaks nothing, by hand or with any
    /// tool; with one, the named blocks only, and they drop as in survival.
    #[test]
    fn adventure_players_break_what_their_tool_names() {
        let (mut server, player) = server();
        let world = server.ecs.world_mut();
        *world.get_mut::<GameMode>(player).unwrap() = GameMode::Adventure;
        let pickaxe = stack("minecraft:diamond_pickaxe", 1);
        let named = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
            with_block_lists(&pickaxe, &[], &names)
        };
        set_block(world, MINED, state("minecraft:cobblestone"), false);
        for (held, may) in [
            (ItemStack::empty(), false),
            (pickaxe.clone(), false),
            (named(&["minecraft:stone"]), false),
            (named(&["dirt", "cobblestone"]), true),
        ] {
            hold(world, player, held);
            assert_eq!(breaks(world, player), may);
        }
        hold(world, player, named(&["minecraft:cobblestone"]));
        mine(world, player);
        assert_eq!(world.block_at(MINED), Some(*blocks::AIR));
        let (drops, _) = take_drops(world);
        assert_eq!(drops.get("minecraft:cobblestone"), Some(&1));
    }

    /// An adventure player places only onto the blocks its item names, and
    /// pays for it; doors it uses like anyone.
    #[test]
    fn adventure_players_place_onto_what_their_block_names() {
        let (mut server, player) = server();
        let world = server.ecs.world_mut();
        world.entity_mut(player).insert(Rotation::default());
        *world.get_mut::<GameMode>(player).unwrap() = GameMode::Adventure;
        let above = MINED + IVec3::Y;
        let air = Some(*blocks::AIR);
        set_block(world, MINED, state("minecraft:cobblestone"), false);
        let planks = stack("minecraft:oak_planks", 5);
        for (list, placed) in [
            (Vec::new(), false),
            (vec!["minecraft:stone".to_owned()], false),
            (vec!["cobblestone".to_owned()], true),
        ] {
            hold(world, player, with_block_lists(&planks, &list, &[]));
            click(world, player);
            assert_eq!(world.block_at(above) != air, placed, "{list:?}");
            let left = held_item(world, player).unwrap().count;
            assert_eq!(left, if placed { 4 } else { 5 }, "{list:?}");
        }

        set_block(world, above, *blocks::AIR, false);
        hold(world, player, ItemStack::empty());
        let trapdoor = state("minecraft:trapdoor");
        set_block(world, MINED, trapdoor, false);
        click(world, player);
        assert_ne!(world.block_at(MINED), Some(trapdoor), "it opened");
    }
}
