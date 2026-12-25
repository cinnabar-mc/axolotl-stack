//! What ice leaves when a player mines it.

use unastar_rules::ids::Enchantment;

use super::infested_tests::{MINED, mine, server};
use super::*;
use crate::entity::components::{GameMode, MainInventory};
use crate::item::ItemStack;
use crate::item::enchant::with_enchantments;
use crate::item::test_support::stack;
use crate::registry::BlockRegistry;

fn id(name: &str) -> u32 {
    BlockRegistry::vanilla()
        .default_state_id_by_name(name)
        .expect(name)
}

/// Mined ice and frosted ice leave water over ground or a liquid; nothing in the
/// open, by Silk Touch or in creative, and packed ice never does.
#[test]
fn mined_ice_leaves_water() {
    let silk = with_enchantments(
        &stack("minecraft:diamond_pickaxe", 1),
        [(Enchantment::SilkTouch, 1)],
    );
    let bare = ItemStack::empty;
    let survival = GameMode::Survival;
    for (ice, below, tool, mode, leaves) in [
        ("ice", "stone", bare(), survival, "water"),
        ("frosted_ice", "stone", bare(), survival, "water"),
        ("ice", "water", bare(), survival, "water"),
        ("ice", "air", bare(), survival, "air"),
        ("ice", "stone", silk, survival, "air"),
        ("ice", "stone", bare(), GameMode::Creative, "air"),
        ("packed_ice", "stone", bare(), survival, "air"),
    ] {
        let case = format!("{ice} over {below}, {mode:?}");
        let (mut server, player) = server();
        let world = server.ecs.world_mut();
        world.entity_mut(player).insert(mode);
        let mut main = world.get_mut::<MainInventory>(player).unwrap();
        main.0.set_item(0, tool).unwrap();
        set_block(
            world,
            MINED - IVec3::Y,
            id(&format!("minecraft:{below}")),
            false,
        );
        set_block(world, MINED, id(&format!("minecraft:{ice}")), false);
        mine(world, player);
        let left = block_at(world, (MINED.x, MINED.y, MINED.z));
        assert_eq!(left, Some(id(&format!("minecraft:{leaves}"))), "{case}");
    }
}
