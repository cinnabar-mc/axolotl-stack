//! Every item that places a block, clicked through the server's packet entry
//! point, against what the committed BDS 1.26.51 evidence gives for the
//! click: the blocks put down with their states, the one item a survival
//! player uses up, and the refusal where the block could not stay.
//!
//! What a click should do never comes from the placement code. It is, in this
//! order:
//!
//! - the item's own captured clicks (`testdata/bds-placements*.json`;
//!   `placement_capture_tests` also compares the packets of these);
//! - for a block of a captured [`KINDS`] kind, the captured clicks of that
//!   kind with the block names exchanged (birch stairs as oak stairs);
//! - otherwise the state BDS describes the item's stack with
//!   (`data/measured/item_blocks.json`), put on stone, on a measured soil or
//!   under stone (`block_updates/support.json`, `soils*.json`);
//! - next to a neighbour, the state BDS stored for that block there
//!   (`connections_blocks.json`, `stairs*.json`, `rails.json`,
//!   `gate_in_wall.json`).
//!
//! Every item is also refused where no state of a block it places stayed in the
//! support sweep: on stone, beside stone over air or under stone.
//!
//! What nothing measures is named here and never compared with our own
//! choice: [`UNMEASURED`] states, [`ONLY_REFUSED`] items, the items BDS does
//! not give ([`NOT_GIVEN`]). [`DIFFERS`] names the items that do not answer as
//! the evidence says yet. Each list fails when it goes stale.

use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    BlockPos, InventoryTransactionPacketTransaction, ItemUseInventoryTransaction, Vec3,
};
use jolyne::valentine::{InventoryTransactionPacket, McpePacket};
use serde_json::{Value, json};
use unastar_data::game_rules::GameRuleValue;
use unastar_data::item_blocks::item_blocks;
use unastar_data::{blocks, item_components, items};

use super::block_update::tests::{describe, rows, state};
use super::capture_replay::{Replay, then};
use super::operator_blocks::is_for_operators;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    DroppedItem, FallingBlock, GameMode, HeldSlot, MainInventory, Position, Rotation,
};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, StateValue};
use crate::world::rules::{Difficulty, GameRules};

mod clicked;
mod surroundings;

/// Items named like a crop that place nothing: the harvested wheat and
/// beetroot. The crops are planted from their seeds (captured), and BDS
/// describes these two stacks with no block; no click with them is captured.
const PLACES_NOTHING: &[&str] = &["beetroot", "wheat"];

/// Items whose click does not answer as the evidence says, and how; their
/// `block_placer` rows are `partial` with the same gap.
const DIFFERS: &[(&str, &str)] = &[];

/// Items the evidence only shows being refused: no capture places them, and
/// the block BDS keeps them on is not measured.
const ONLY_REFUSED: &[&str] = &[
    "big_dripleaf",
    "chorus_flower",
    "chorus_plant",
    "kelp",
    "seagrass",
];

/// States no capture shows a click setting, and the items that have them; the
/// rest of the placed state is compared.
const UNMEASURED: &[(&[&str], &[&str])] = &[
    // Which way it faces.
    (
        &["minecraft:cardinal_direction"],
        &[
            "acacia_fence_gate",
            "bamboo_fence_gate",
            "big_dripleaf",
            "birch_fence_gate",
            "cherry_fence_gate",
            "crimson_fence_gate",
            "dark_oak_fence_gate",
            "dried_ghast",
            "fence_gate",
            "jungle_fence_gate",
            "mangrove_fence_gate",
            "pale_oak_fence_gate",
            "poplar_fence_gate",
            "spruce_fence_gate",
            "stonecutter_block",
            "warped_fence_gate",
        ],
    ),
    (
        &["facing_direction"],
        &[
            "barrel",
            "chain_command_block",
            "command_block",
            "dispenser",
            "dropper",
            "repeating_command_block",
        ],
    ),
    (&["facing_direction", "rotation"], &["jigsaw"]),
    // No click turns them (`clicked`).
    (
        &["pillar_axis"],
        &[
            "chiseled_quartz_block",
            "purpur_block",
            "quartz_block",
            "smooth_quartz",
        ],
    ),
    // It reads the sky at once (`clicked`).
    (&["redstone_signal"], &["daylight_detector"]),
    // It wakes for the player who placed it (`clicked`).
    (&["minecraft:cardinal_direction", "vault_state"], &["vault"]),
    // The stack describes the upper half.
    (
        &["minecraft:cardinal_direction", "upper_block_bit"],
        &["small_dripleaf_block"],
    ),
    // Whether a rail with no rail beside it turns with the look.
    (
        &["rail_direction"],
        &["activator_rail", "detector_rail", "golden_rail", "rail"],
    ),
    // The wall sweeps leave the border block out.
    (
        &[
            "wall_connection_type_east",
            "wall_connection_type_north",
            "wall_connection_type_south",
            "wall_connection_type_west",
            "wall_post_bit",
        ],
        &["border_block"],
    ),
    // Off in the stack, and turned on by the check two ticks after the click
    // (`block_update::scaffold`).
    (&["stability_check"], &["scaffolding"]),
    // Placed cave vines get a random age; these were not captured.
    (&["twisting_vines_age"], &["twisting_vines"]),
    (&["weeping_vines_age"], &["weeping_vines"]),
    // On in the stack; what a click stores was not captured.
    (&["hanging"], &["suspicious_gravel", "suspicious_sand"]),
    (&["tip"], &["pale_hanging_moss"]),
    // The light it stands in.
    (&["redstone_signal"], &["daylight_detector"]),
];

/// Properties a click can turn; a block with one needs a capture, a captured
/// kind or an entry in [`UNMEASURED`].
const TURNED: &[&str] = &[
    "direction",
    "facing_direction",
    "minecraft:cardinal_direction",
    "minecraft:facing_direction",
    "pillar_axis",
    "rail_direction",
    "rotation",
];

/// Plants the soil sweeps did not cover, by the measured plant of their kind.
const SOIL_KINDS: &[(&str, &[&str])] = &[
    ("azalea", &["flowering_azalea"]),
    ("closed_eyeblossom", &["open_eyeblossom"]),
    ("crimson_fungus", &["warped_fungus"]),
    ("crimson_roots", &["warped_roots"]),
    (
        "dandelion",
        &[
            "allium",
            "azure_bluet",
            "blue_orchid",
            "cornflower",
            "golden_dandelion",
            "lilac",
            "lily_of_the_valley",
            "orange_tulip",
            "oxeye_daisy",
            "peony",
            "pink_tulip",
            "pitcher_plant",
            "poppy",
            "red_tulip",
            "rose_bush",
            "sunflower",
            "white_tulip",
        ],
    ),
    (
        "oak_sapling",
        &[
            "acacia_sapling",
            "birch_sapling",
            "cherry_sapling",
            "dark_oak_sapling",
            "jungle_sapling",
            "pale_oak_sapling",
            "poplar_sapling",
            "spruce_sapling",
        ],
    ),
    ("short_dry_grass", &["tall_dry_grass"]),
    ("short_grass", &["fern", "large_fern", "tall_grass"]),
];

/// A captured block and the blocks taken to be placed like it.
struct Kind {
    captured: &'static str,
    member: fn(&str) -> bool,
}

const KINDS: &[Kind] = &[
    Kind {
        captured: "oak_stairs",
        member: |name| name.ends_with("_stairs"),
    },
    Kind {
        captured: "oak_slab",
        member: |name| name.ends_with("_slab") && !name.contains("double"),
    },
    Kind {
        captured: "trapdoor",
        member: |name| name.ends_with("_trapdoor"),
    },
    Kind {
        captured: "stone_button",
        member: |name| name.ends_with("_button"),
    },
    Kind {
        captured: "wooden_door",
        member: |name| name.ends_with("_door"),
    },
    Kind {
        captured: "white_glazed_terracotta",
        member: |name| name.ends_with("_glazed_terracotta"),
    },
    Kind {
        captured: "oak_hanging_sign",
        member: |name| name.ends_with("_hanging_sign"),
    },
    Kind {
        captured: "oak_shelf",
        member: |name| name.ends_with("_shelf"),
    },
    Kind {
        captured: "white_carpet",
        member: |name| name.ends_with("_carpet") && !name.ends_with("moss_carpet"),
    },
    Kind {
        captured: "small_amethyst_bud",
        member: |name| name.ends_with("_amethyst_bud") || name == "amethyst_cluster",
    },
    Kind {
        captured: "lightning_rod",
        member: |name| name.ends_with("_lightning_rod"),
    },
    Kind {
        captured: "frame",
        member: |name| name == "glow_frame",
    },
    Kind {
        captured: "copper_golem_statue",
        member: |name| name.ends_with("_copper_golem_statue"),
    },
    Kind {
        captured: "anvil",
        member: |name| name.ends_with("_anvil"),
    },
    Kind {
        captured: "campfire",
        member: |name| name == "soul_campfire",
    },
    Kind {
        captured: "lantern",
        member: |name| name.ends_with("_lantern") && name != "sea_lantern",
    },
    Kind {
        captured: "chest",
        member: |name| name.ends_with("_chest"),
    },
    Kind {
        captured: "furnace",
        member: |name| matches!(name, "blast_furnace" | "smoker"),
    },
    Kind {
        captured: "carved_pumpkin",
        member: |name| matches!(name, "lit_pumpkin" | "pumpkin"),
    },
    Kind {
        captured: "candle",
        member: |name| name.ends_with("_candle"),
    },
    Kind {
        captured: "piston",
        member: |name| name == "sticky_piston",
    },
    Kind {
        captured: "torch",
        member: |name| name.ends_with("_torch"),
    },
    Kind {
        captured: "skeleton_skull",
        member: |name| name.ends_with("_skull") || name.ends_with("_head"),
    },
    // Every block with an axis.
    Kind {
        captured: "oak_log",
        // Plain quartz and purpur keep their axis (`clicked`).
        member: |name| {
            property(entry(&full(name)), "pillar_axis")
                && !matches!(
                    name,
                    "quartz_block" | "chiseled_quartz_block" | "smooth_quartz" | "purpur_block"
                )
        },
    },
];

/// The door cases every door is put through; the other `door_hinge_*` cases
/// try more blocks beside the wooden door.
const DOOR_HINGES: &[&str] = &[
    "door_hinge_door_east",
    "door_hinge_door_left_stone_right",
    "door_hinge_door_west",
    "door_hinge_doors_both_sides",
    "door_hinge_nothing",
    "door_hinge_right_glass",
];

/// Captured clicks that are not placements into the world: plants put into
/// pots, slices eaten, and the timing and age samples of
/// `placement_capture_tests`.
const NOT_PLACEMENTS: &[&str] = &[
    "candle_onto_bitten_cake",
    "candle_onto_candle_cake",
    "cave_vines_",
    "coral_block_dies_",
    "flower_pot_with_",
    "lit_candle_cake_with_candle",
    "pot_",
    "stone_onto_cake",
];

/// Items BDS refuses to give (`not_given` in `item_blocks.json`), so no click
/// with them exists to compare: the technical block items (double slabs, wall
/// signs, candle cakes, the hidden `item.*` items), then the Education ones.
#[rustfmt::skip]
const NOT_GIVEN: &[&str] = &[
    "acacia_double_slab", "acacia_standing_sign", "acacia_wall_sign", "andesite_double_slab",
    "bamboo_double_slab", "bamboo_mosaic_double_slab", "bamboo_sapling",
    "bamboo_standing_sign", "bamboo_wall_sign", "birch_double_slab", "birch_standing_sign",
    "birch_wall_sign", "black_candle_cake", "black_concrete_double_slab",
    "black_wool_double_slab", "blackstone_double_slab", "blue_candle_cake",
    "blue_concrete_double_slab", "blue_wool_double_slab", "brain_coral_wall_fan",
    "brick_double_slab", "brown_candle_cake", "brown_concrete_double_slab",
    "brown_wool_double_slab", "bubble_column", "bubble_coral_wall_fan", "candle_cake",
    "carrots", "cave_vines", "cave_vines_body_with_berries", "cave_vines_head_with_berries",
    "cherry_double_slab", "cherry_standing_sign", "cherry_wall_sign",
    "cinnabar_brick_double_slab", "cinnabar_double_slab", "client_request_placeholder_block",
    "cobbled_deepslate_double_slab", "cobblestone_double_slab", "cocoa",
    "crimson_double_slab", "crimson_standing_sign", "crimson_wall_sign",
    "cut_red_sandstone_double_slab", "cut_sandstone_double_slab", "cyan_candle_cake",
    "cyan_concrete_double_slab", "cyan_wool_double_slab", "dark_oak_double_slab",
    "dark_prismarine_double_slab", "darkoak_standing_sign", "darkoak_wall_sign",
    "daylight_detector_inverted", "dead_brain_coral_wall_fan", "dead_bubble_coral_wall_fan",
    "dead_fire_coral_wall_fan", "dead_horn_coral_wall_fan", "dead_tube_coral_wall_fan",
    "deepslate_brick_double_slab", "deepslate_tile_double_slab", "deprecated_anvil",
    "deprecated_purpur_block_1", "deprecated_purpur_block_2", "diorite_double_slab",
    "double_cut_copper_slab", "end_gateway", "end_portal", "end_stone_brick_double_slab",
    "exposed_double_cut_copper_slab", "fire", "fire_coral_wall_fan", "flowing_lava",
    "flowing_water", "glowingobsidian", "granite_double_slab", "gray_candle_cake",
    "gray_concrete_double_slab", "gray_wool_double_slab", "green_candle_cake",
    "green_concrete_double_slab", "green_wool_double_slab", "horn_coral_wall_fan",
    "info_update", "info_update2", "invisible_bedrock", "item.bed", "item.beetroot",
    "item.brewing_stand", "item.cake", "item.camera", "item.campfire", "item.cauldron",
    "item.flower_pot", "item.frame", "item.glow_frame", "item.hopper", "item.kelp",
    "item.nether_sprouts", "item.nether_wart", "item.reeds", "item.soul_campfire",
    "item.straw_bed", "item.wheat", "jungle_double_slab", "jungle_standing_sign",
    "jungle_wall_sign", "lava", "light_blue_candle_cake", "light_blue_concrete_double_slab",
    "light_blue_wool_double_slab", "light_gray_candle_cake",
    "light_gray_concrete_double_slab", "light_gray_wool_double_slab", "lime_candle_cake",
    "lime_concrete_double_slab", "lime_wool_double_slab", "lit_blast_furnace",
    "lit_deepslate_redstone_ore", "lit_furnace", "lit_redstone_lamp", "lit_redstone_ore",
    "lit_smoker", "magenta_candle_cake", "magenta_concrete_double_slab",
    "magenta_wool_double_slab", "mangrove_double_slab", "mangrove_standing_sign",
    "mangrove_wall_sign", "melon_stem", "mossy_cobblestone_double_slab",
    "mossy_stone_brick_double_slab", "moving_block", "mud_brick_double_slab",
    "nether_brick_double_slab", "netherreactor", "normal_stone_double_slab",
    "oak_double_slab", "orange_candle_cake", "orange_concrete_double_slab",
    "orange_wool_double_slab", "oxidized_double_cut_copper_slab", "pale_oak_double_slab",
    "pale_oak_standing_sign", "pale_oak_wall_sign", "petrified_oak_double_slab",
    "pink_candle_cake", "pink_concrete_double_slab", "pink_wool_double_slab",
    "piston_arm_collision", "pitcher_crop", "polished_andesite_double_slab",
    "polished_blackstone_brick_double_slab", "polished_blackstone_double_slab",
    "polished_cinnabar_double_slab", "polished_deepslate_double_slab",
    "polished_diorite_double_slab", "polished_granite_double_slab",
    "polished_sulfur_double_slab", "polished_tuff_double_slab", "poplar_double_slab",
    "poplar_standing_sign", "poplar_wall_sign", "portal", "potatoes", "powder_snow",
    "powered_comparator", "powered_repeater", "prismarine_brick_double_slab",
    "prismarine_double_slab", "pumpkin_stem", "purple_candle_cake",
    "purple_concrete_double_slab", "purple_wool_double_slab", "purpur_double_slab",
    "quartz_double_slab", "red_candle_cake", "red_concrete_double_slab",
    "red_nether_brick_double_slab", "red_sandstone_double_slab", "red_wool_double_slab",
    "redstone_wire", "reserved6", "resin_brick_double_slab", "sandstone_double_slab",
    "smooth_quartz_double_slab", "smooth_red_sandstone_double_slab",
    "smooth_sandstone_double_slab", "smooth_stone_double_slab", "soul_fire",
    "spruce_double_slab", "spruce_standing_sign", "spruce_wall_sign", "standing_banner",
    "standing_sign", "sticky_piston_arm_collision", "stone_brick_double_slab", "stonecutter",
    "sulfur_brick_double_slab", "sulfur_double_slab", "sweet_berry_bush", "torchflower_crop",
    "trip_wire", "tube_coral_wall_fan", "tuff_brick_double_slab", "tuff_double_slab",
    "unknown", "unlit_redstone_torch", "unpowered_comparator", "unpowered_repeater",
    "wall_banner", "wall_sign", "warped_double_slab", "warped_standing_sign",
    "warped_wall_sign", "water", "waxed_double_cut_copper_slab",
    "waxed_exposed_double_cut_copper_slab", "waxed_oxidized_double_cut_copper_slab",
    "waxed_weathered_double_cut_copper_slab", "weathered_double_cut_copper_slab",
    "white_candle_cake", "white_concrete_double_slab", "white_wool_double_slab",
    "yellow_candle_cake", "yellow_concrete_double_slab", "yellow_wool_double_slab",
    // Education Edition.
    "camera", "chalkboard", "chemical_heat", "colored_torch_blue", "colored_torch_green",
    "colored_torch_purple", "colored_torch_red", "compound_creator", "element_0", "element_1",
    "element_10", "element_100", "element_101", "element_102", "element_103", "element_104",
    "element_105", "element_106", "element_107", "element_108", "element_109", "element_11",
    "element_110", "element_111", "element_112", "element_113", "element_114", "element_115",
    "element_116", "element_117", "element_118", "element_12", "element_13", "element_14",
    "element_15", "element_16", "element_17", "element_18", "element_19", "element_2",
    "element_20", "element_21", "element_22", "element_23", "element_24", "element_25",
    "element_26", "element_27", "element_28", "element_29", "element_3", "element_30",
    "element_31", "element_32", "element_33", "element_34", "element_35", "element_36",
    "element_37", "element_38", "element_39", "element_4", "element_40", "element_41",
    "element_42", "element_43", "element_44", "element_45", "element_46", "element_47",
    "element_48", "element_49", "element_5", "element_50", "element_51", "element_52",
    "element_53", "element_54", "element_55", "element_56", "element_57", "element_58",
    "element_59", "element_6", "element_60", "element_61", "element_62", "element_63",
    "element_64", "element_65", "element_66", "element_67", "element_68", "element_69",
    "element_7", "element_70", "element_71", "element_72", "element_73", "element_74",
    "element_75", "element_76", "element_77", "element_78", "element_79", "element_8",
    "element_80", "element_81", "element_82", "element_83", "element_84", "element_85",
    "element_86", "element_87", "element_88", "element_89", "element_9", "element_90",
    "element_91", "element_92", "element_93", "element_94", "element_95", "element_96",
    "element_97", "element_98", "element_99", "element_constructor",
    "hard_black_stained_glass", "hard_black_stained_glass_pane", "hard_blue_stained_glass",
    "hard_blue_stained_glass_pane", "hard_brown_stained_glass",
    "hard_brown_stained_glass_pane", "hard_cyan_stained_glass",
    "hard_cyan_stained_glass_pane", "hard_glass", "hard_glass_pane",
    "hard_gray_stained_glass", "hard_gray_stained_glass_pane", "hard_green_stained_glass",
    "hard_green_stained_glass_pane", "hard_light_blue_stained_glass",
    "hard_light_blue_stained_glass_pane", "hard_light_gray_stained_glass",
    "hard_light_gray_stained_glass_pane", "hard_lime_stained_glass",
    "hard_lime_stained_glass_pane", "hard_magenta_stained_glass",
    "hard_magenta_stained_glass_pane", "hard_orange_stained_glass",
    "hard_orange_stained_glass_pane", "hard_pink_stained_glass",
    "hard_pink_stained_glass_pane", "hard_purple_stained_glass",
    "hard_purple_stained_glass_pane", "hard_red_stained_glass", "hard_red_stained_glass_pane",
    "hard_white_stained_glass", "hard_white_stained_glass_pane", "hard_yellow_stained_glass",
    "hard_yellow_stained_glass_pane", "lab_table", "material_reducer", "underwater_tnt",
    "underwater_torch",
];

fn full(name: &str) -> String {
    format!("minecraft:{name}")
}

fn bare(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

fn entry(block: &str) -> &'static BlockEntry {
    BlockRegistry::vanilla().get_by_name(block).expect(block)
}

fn property(entry: &BlockEntry, name: &str) -> bool {
    entry.data.properties.iter().any(|p| p.name == name)
}

/// `from` with the measured `states` (booleans are byte properties).
fn overlay(from: u32, states: &Value) -> u32 {
    let block = BlockRegistry::vanilla().get_by_runtime_id(from).unwrap();
    let given = state(&block.string_id, states);
    states
        .as_object()
        .expect("states object")
        .keys()
        .fold(from, |id, name| {
            let value = block.state_value(given, name).unwrap();
            block.with_state_value(id, name, value).unwrap()
        })
}

/// The state BDS describes a stack of `item` with, for the block `block` the
/// item places; the first state of a block no stack describes.
fn stack_state(item: &str, block: &str) -> u32 {
    match item_blocks().get(item).flatten() {
        Some(described) if described.block == block => state(block, &json!(described.states)),
        _ => entry(block).default_state_id,
    }
}

/// The items with a `block_placer` parity row (the rule of
/// `crates/parity/src/sources/items.rs`): an item named like a block, or one
/// whose vanilla document places or plants one.
fn placers() -> BTreeSet<&'static str> {
    let documented: BTreeSet<String> = item_components::decode_vanilla()
        .expect("vanilla item documents decode")
        .into_iter()
        .filter(|item| {
            let components = &item.components;
            components.block_placer.is_some()
                || components.block.is_some()
                || components.seed.is_some()
        })
        .map(|item| item.identifier)
        .collect();
    items::vanilla()
        .iter()
        .map(|item| item.identifier.as_str())
        .filter(|id| {
            let block = id
                .strip_prefix("minecraft:item.")
                .map_or_else(|| (*id).to_owned(), full);
            blocks::get(&block).is_some() || documented.contains(*id)
        })
        .collect()
}

/// The placers a player can hold on BDS.
fn held_placers() -> Vec<&'static str> {
    placers()
        .into_iter()
        .filter(|id| *id != "minecraft:air" && !NOT_GIVEN.contains(&bare(id)))
        // The sweeps are of 1.26.51 and place none of the blocks of 1.26.70.
        .filter(|id| then::knew(id))
        .collect()
}

/// Where the player stands (feet, yaw, pitch) and what it clicks, relative to
/// the arena's origin.
#[derive(Clone, Copy)]
struct Spot {
    feet: DVec3,
    yaw: f32,
    pitch: f32,
    clicked: IVec3,
    face: u8,
    at: DVec3,
}

// The spots of the captures' `*_on_top_face`, `*_on_east_face`,
// `*_under_block` and `*_on_grass` cases.
const ON_TOP: Spot = Spot {
    feet: DVec3::new(0.5, 0.0, -1.5),
    yaw: 0.0,
    pitch: 35.0,
    clicked: IVec3::ZERO,
    face: 1,
    at: DVec3::new(0.5, 1.0, 0.5),
};
const ON_EAST_FACE: Spot = Spot {
    feet: DVec3::new(3.5, 0.0, 0.5),
    yaw: 90.0,
    pitch: 0.0,
    clicked: IVec3::Y,
    face: 5,
    at: DVec3::new(1.0, 0.5, 0.5),
};
const UNDER_BLOCK: Spot = Spot {
    feet: DVec3::new(0.5, 0.0, -1.5),
    yaw: 0.0,
    pitch: -20.0,
    clicked: IVec3::new(0, 2, 0),
    face: 0,
    at: DVec3::new(0.5, 0.0, 0.5),
};
const ON_FLOOR: Spot = Spot {
    clicked: IVec3::NEG_Y,
    ..ON_TOP
};

/// What the evidence says one click with an item does.
struct Click {
    name: String,
    /// Blocks set before it.
    setup: Vec<(IVec3, u32)>,
    spot: Spot,
    /// The held stack's size, and whether the click uses one up.
    count: u8,
    used: bool,
    want: Want,
    /// States of the placed block this click does not show, left out.
    unmeasured: &'static [&'static str],
}

enum Want {
    /// These blocks at these positions.
    Blocks(Vec<(IVec3, u32)>),
    /// A fence gate at the origin with cobblestone walls on these sides: the
    /// `in_wall_bit` BDS stored for a gate facing the way this one ended up
    /// (which way a click turns it is not measured).
    GateBetween([&'static str; 2]),
}

fn offset(side: &str) -> IVec3 {
    match side {
        "east" => IVec3::X,
        "west" => IVec3::NEG_X,
        "south" => IVec3::Z,
        "north" => IVec3::NEG_Z,
        other => panic!("side {other}"),
    }
}

fn ivec(value: &Value) -> IVec3 {
    let axis = |i: usize| i32::try_from(value[i].as_i64().unwrap()).unwrap();
    IVec3::new(axis(0), axis(1), axis(2))
}

fn test_data(path: &str) -> Value {
    let path = format!("{}/{path}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The captured single clicks by held item, without the groups that click
/// blocks to use them (`uses`, `pistons`, `tnt`) and [`NOT_PLACEMENTS`].
static CAPTURES: LazyLock<HashMap<String, Vec<Value>>> = LazyLock::new(|| {
    let dir = "src/server/game/testdata";
    let mut files: Vec<String> = std::fs::read_dir(format!("{}/{dir}", env!("CARGO_MANIFEST_DIR")))
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .filter(|name| {
            name.starts_with("bds-placements")
                && name.ends_with(".json")
                && !["-uses", "-pistons", "-tnt"]
                    .iter()
                    .any(|group| name.contains(group))
        })
        .collect();
    files.sort();
    let mut by_item = HashMap::<String, Vec<Value>>::new();
    for file in files {
        let mut fixture = test_data(&format!("{dir}/{file}"));
        let Value::Array(cases) = fixture["cases"].take() else {
            panic!("{file}: cases");
        };
        for case in cases {
            let key = case["key"].as_str().unwrap();
            let several = case.get("after").is_some() || case.get("before").is_some();
            if several || NOT_PLACEMENTS.iter().any(|start| key.starts_with(start)) {
                continue;
            }
            if let Some(item) = case["hand"]["item"].as_str() {
                by_item.entry(item.to_owned()).or_default().push(case);
            }
        }
    }
    by_item
});

fn captures(item: &str) -> &'static [Value] {
    CAPTURES.get(item).map_or(&[], Vec::as_slice)
}

/// What BDS left in the hand after a captured click.
fn left_in_hand(case: &Value) -> u64 {
    case["bds"]["held"][1].as_u64().unwrap_or(0)
}

/// Whether BDS placed the item in one of its own captured clicks, not only
/// added to a block of it that was there (snow onto a snow layer).
fn captured_placing(item: &str) -> bool {
    captures(item).iter().any(|case| {
        let setup = case["setup"].as_array().unwrap();
        left_in_hand(case) < case["hand"]["count"].as_u64().unwrap()
            && !setup.iter().any(|block| block[3] == item)
    })
}

/// The rows of a block-update family by their first column, the block.
fn by_block(family: &str) -> HashMap<String, Vec<Value>> {
    let mut out = HashMap::<String, Vec<Value>>::new();
    for row in rows(family) {
        let block = row[0].as_str().unwrap().to_owned();
        out.entry(block).or_default().push(row);
    }
    out
}

static SUPPORT: LazyLock<HashMap<String, Vec<Value>>> = LazyLock::new(|| by_block("support"));

static SOILS: LazyLock<HashMap<String, Vec<Value>>> = LazyLock::new(|| {
    let mut soils = by_block("soils");
    soils.extend(by_block("soils_more"));
    soils
});

/// Connecting blocks by centre: a neighbour east of it and the state BDS
/// stored for the centre.
static CONNECTIONS: LazyLock<HashMap<String, Vec<(u32, u32)>>> = LazyLock::new(|| {
    const NEIGHBOURS: [&str; 4] = ["air", "cobblestone_wall", "oak_fence", "stone"];
    let mut out = HashMap::<String, Vec<(u32, u32)>>::new();
    for row in rows("connections_blocks") {
        let neighbour = row[0].as_str().unwrap();
        if !NEIGHBOURS.contains(&bare(neighbour)) {
            continue;
        }
        let neighbour = state(neighbour, &row[1]);
        for (centre, states) in row[2].as_object().unwrap() {
            let seen = out.entry(centre.clone()).or_default();
            seen.push((neighbour, state(centre, states)));
        }
    }
    out
});

/// `weirdo_direction` of stairs placed looking south (`look_stairs_south`).
const STAIRS_LOOKING_SOUTH: i64 = 2;

/// Stairs placed looking south that turn a corner: the side of the
/// neighbour (the same block), its state, and the corner BDS stored.
type Corner = (IVec3, u32, String);

static CORNERS: LazyLock<HashMap<String, Vec<Corner>>> = LazyLock::new(|| {
    let mut out = HashMap::<String, Vec<Corner>>::new();
    let mut add = |block: &Value, side: &Value, facing: &Value, half: &Value, corner: &Value| {
        let (block, corner) = (block.as_str().unwrap(), corner.as_str().unwrap());
        if corner == "none" {
            return;
        }
        let neighbour = state(
            block,
            &json!({"weirdo_direction": facing, "upside_down_bit": half}),
        );
        out.entry(block.to_owned()).or_default().push((
            offset(side.as_str().unwrap()),
            neighbour,
            corner.to_owned(),
        ));
    };
    for row in rows("stairs_blocks") {
        if row[1] == STAIRS_LOOKING_SOUTH && row[2] == false {
            add(&row[0], &row[3], &row[4], &row[5], &row[6][0]);
        }
    }
    // Every stair block but oak is in that file.
    for row in rows("stairs") {
        let neighbours = row[2].as_array().unwrap();
        if row[0] == STAIRS_LOOKING_SOUTH
            && row[1] == false
            && row[3] == "neighbour_first"
            && let [beside] = neighbours.as_slice()
            && beside[1] == "minecraft:oak_stairs"
        {
            add(&beside[1], &beside[0], &beside[2], &beside[3], &row[4][0]);
        }
    }
    out
});

static RAILS: LazyLock<HashMap<String, Vec<Value>>> = LazyLock::new(|| by_block("rails"));

/// The double slab that drops two of a slab, by slab
/// (`data/measured/block_drops/`). The petrified oak double slab drops oak
/// slabs, so what petrified slabs merge into is not measured.
static DOUBLE_SLABS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let dir = format!(
        "{}/../unastar-data/data/measured/block_drops",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut out = HashMap::new();
    for file in std::fs::read_dir(&dir).unwrap() {
        let name = file.unwrap().file_name().into_string().unwrap();
        let name = name.trim_end_matches(".json");
        if !(name.contains("double") && name.ends_with("slab")) || name.starts_with("petrified") {
            continue;
        }
        let measured = test_data(&format!(
            "../unastar-data/data/measured/block_drops/{name}.json"
        ));
        let dropped = measured["cases"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|case| case["observed"].as_object())
            .flat_map(|observed| observed.keys())
            .find_map(|outcome| Some(outcome.split_once('@')?.0.to_owned()))
            .unwrap_or_else(|| panic!("{name} drops no slab"));
        out.insert(dropped, full(name));
    }
    out
});

/// A captured case as a click, each block name of it through `rename`; the
/// placed block of `item` keeps what its stack describes in the states the
/// case does not name.
fn from_capture(case: &Value, item: &str, rename: &dyn Fn(&str) -> String) -> Click {
    let key = case["key"].as_str().unwrap();
    let captured = u8::try_from(case["hand"]["count"].as_u64().unwrap()).unwrap();
    let number = |value: &Value| value.as_f64().unwrap();
    let (player, click) = (&case["player"], &case["click"]);
    let blocks = |list: &Value, name: usize| -> Vec<(IVec3, u32)> {
        let place = |entry: &Value| {
            let block = rename(entry[name].as_str().unwrap());
            let pos = if name == 1 {
                ivec(&entry[0])
            } else {
                ivec(entry)
            };
            (pos, overlay(stack_state(item, &block), &entry[name + 1]))
        };
        list.as_array().unwrap().iter().map(place).collect()
    };
    Click {
        name: key.to_owned(),
        setup: blocks(&case["setup"], 3),
        spot: Spot {
            feet: DVec3::new(number(&player[0]), number(&player[1]), number(&player[2])),
            yaw: number(&player[3]) as f32,
            pitch: number(&player[4]) as f32,
            clicked: ivec(click),
            face: u8::try_from(click[3].as_u64().unwrap()).unwrap(),
            at: DVec3::new(number(&click[4]), number(&click[5]), number(&click[6])) / 1000.0,
        },
        count: captured.min(items::get(item).unwrap().max_stack_size),
        used: left_in_hand(case) < u64::from(captured),
        want: Want::Blocks(blocks(&case["bds"]["reads"], 1)),
        // Drawn at random
        // (`placement_capture_tests::placed_cave_vines_get_the_measured_ages`).
        unmeasured: if item == "minecraft:glow_berries" {
            &["growing_plant_age"]
        } else {
            &[]
        },
    }
}

/// The captured kind of `item`'s block, unless it is the captured one.
fn kind(item: &str) -> Option<&'static Kind> {
    let name = bare(item);
    BlockRegistry::vanilla().get_by_name(item)?;
    KINDS
        .iter()
        .find(|kind| kind.captured != name && (kind.member)(name))
}

/// `item` clicked as the captured block of its kind was.
fn like_its_kind(item: &str, kind: &Kind) -> Vec<Click> {
    let captured = full(kind.captured);
    for property in entry(&captured).data.properties {
        assert!(
            self::property(entry(item), property.name),
            "{item} has no {}, so it is not placed like {captured}",
            property.name
        );
    }
    let double = DOUBLE_SLABS.get(item);
    let rename = |block: &str| match block {
        "minecraft:oak_double_slab" => double.expect("measured double slab").clone(),
        block if block == captured => item.to_owned(),
        block => block.to_owned(),
    };
    captures(&captured)
        .iter()
        .filter(|case| {
            let key = case["key"].as_str().unwrap();
            match key {
                "slab_merge" => double.is_some(),
                // Every candle has its own cake case.
                "candle_onto_cake" => false,
                _ => !key.starts_with("door_hinge_") || DOOR_HINGES.contains(&key),
            }
        })
        .map(|case| from_capture(case, item, &rename))
        .collect()
}

/// Where the support sweep shows a block staying.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stays {
    OnStone,
    UnderStone,
    /// Not on stone: it went at the first change beside it.
    OnSoil,
}

/// How `block` stays (the row of `placed`, else its first row), and whether
/// its cell held water.
fn stays(block: &str, placed: u32) -> (Stays, bool) {
    let rows = SUPPORT.get(block).expect(block);
    let row = rows
        .iter()
        .find(|row| state(block, &row[1]) == placed)
        .unwrap_or(&rows[0]);
    let (first, last) = (row[3][0].as_str(), row[4][0].as_str());
    // Null when the block never went.
    let left = row[3][1].as_str();
    let stays = match (first, last) {
        (None, None) | (Some("down"), Some("down")) => Stays::OnStone,
        // Farmland and grass paths turn into dirt under the stone above them.
        (Some(_), _) if left == Some("minecraft:dirt") => Stays::OnStone,
        (Some("up"), Some("up")) => Stays::UnderStone,
        _ => Stays::OnSoil,
    };
    (stays, left == Some("minecraft:water"))
}

/// A block BDS keeps `block` on: grass if it is one, else the first measured.
fn soil(block: &str) -> Option<u32> {
    let name = bare(block);
    let plant = SOIL_KINDS
        .iter()
        .find(|(_, kind)| kind.contains(&name))
        .map_or(name, |(plant, _)| plant);
    let soils = SOILS.get(&full(plant))?[0][2].as_array().unwrap();
    let holds: Vec<&Value> = soils.iter().filter(|soil| soil[2] == true).collect();
    let soil = holds
        .iter()
        .find(|soil| soil[0] == "minecraft:grass_block")
        .or(holds.first())?;
    Some(state(soil[0].as_str().unwrap(), &soil[1]))
}

/// `item` placed with the state its stack describes where its block stays.
fn as_described(item: &str) -> Vec<Click> {
    let block = entry(item);
    let placed = stack_state(item, item);
    let stone = state("minecraft:stone", &json!({}));
    let click = |name: &str, setup: (IVec3, u32), spot: Spot| Click {
        name: name.to_owned(),
        setup: vec![setup],
        spot,
        count: items::get(item).unwrap().max_stack_size.min(16),
        used: true,
        want: Want::Blocks(vec![(IVec3::Y, placed)]),
        unmeasured: unmeasured(item),
    };
    let (stays, in_water) = stays(item, placed);
    match stays {
        Stays::OnSoil => {
            let Some(soil) = soil(item) else {
                return Vec::new();
            };
            let mut click = click("on its soil", (IVec3::ZERO, soil), ON_TOP);
            // The other half of the tall plants whose lower half does not
            // stand alone (`halves.json`).
            if let Some(upper) =
                block.with_state_value(placed, "upper_block_bit", StateValue::Byte(1))
            {
                click.want = Want::Blocks(vec![(IVec3::Y, placed), (IVec3::new(0, 2, 0), upper)]);
            }
            vec![click]
        }
        Stays::UnderStone => {
            vec![click(
                "under stone",
                (IVec3::new(0, 2, 0), stone),
                UNDER_BLOCK,
            )]
        }
        // Where the water plants may go was not measured out of water.
        Stays::OnStone if in_water => Vec::new(),
        // BDS leaves one on stone that `/setblock` put there, which is no click;
        // a player needs clay or moss for it (public reference).
        Stays::OnStone if item == "minecraft:small_dripleaf_block" => {
            let clay = state("minecraft:clay", &json!({}));
            vec![click("on clay", (IVec3::ZERO, clay), ON_TOP)]
        }
        Stays::OnStone => vec![click("on stone", (IVec3::ZERO, stone), ON_TOP)],
    }
}

/// The one neighbour a block has at a swept spot.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Neighbour {
    Below,
    /// On any side: the sweep did not turn every state every way round.
    Beside,
    Above,
}

/// Whether the support sweep leaves open that some state of `block` stays
/// with this `neighbour` alone.
fn may_stay(block: &str, neighbour: Neighbour) -> bool {
    let swept = entry(block);
    // A bed's half was swept without the other one, and went with that.
    if property(swept, "head_piece_bit") {
        return true;
    }
    SUPPORT.get(block).expect(block).iter().any(|row| {
        let (forward, backward) = (&row[3], &row[4]);
        let (Some(first), Some(last)) = (forward[0].as_str(), backward[0].as_str()) else {
            return true;
        };
        // Turned into another block (farmland, live coral), or fell: a block
        // that lost its hold leaves its item.
        let turned = !matches!(
            forward[1].as_str(),
            Some("minecraft:air" | "minecraft:water")
        );
        let fell = swept.data.falling
            && [forward, backward]
                .iter()
                .all(|way| way[2].as_array().unwrap().is_empty());
        if turned || fell {
            return true;
        }
        match (first, last) {
            // The way forward takes the floor last: nothing else held it.
            ("down", _) => neighbour == Neighbour::Below,
            ("up", "up") => neighbour == Neighbour::Above,
            ("east" | "west" | "south" | "north", _) if first == last => {
                neighbour == Neighbour::Beside
            }
            // At the first change: a plant off its soil, or a half of a door
            // or tall plant without the other (`halves.json`: the two go with
            // the floor under them).
            _ => false,
        }
    })
}

/// The blocks these clicks put down, or `item`'s own when none does.
fn placed_blocks(item: &str, clicks: &[Click]) -> BTreeSet<&'static str> {
    let name = |state: u32| {
        let block = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        block.string_id.as_str()
    };
    let mut placed = BTreeSet::new();
    for click in clicks.iter().filter(|click| click.used) {
        let Want::Blocks(blocks) = &click.want else {
            continue;
        };
        for &(at, block) in blocks {
            let before = click.setup.iter().rev().find(|(pos, _)| *pos == at);
            let before = before.map_or_else(|| floor(at.y), |(_, block)| *block);
            if name(block) != "minecraft:air" && name(block) != name(before) {
                placed.insert(name(block));
            }
        }
    }
    if placed.is_empty() {
        placed.insert(entry(item).string_id.as_str());
    }
    placed
}

/// `item` refused where the support sweep keeps no state of the blocks its
/// other clicks, `known`, put down; not where one of those places it on stone
/// (a door, swept a half at a time).
fn refused_by_the_sweep(item: &str, known: &[Click]) -> Vec<Click> {
    // Clicked on BDS it goes up over air all the same, and falls (`clicked`).
    if item == "minecraft:scaffolding" {
        return Vec::new();
    }
    let stone = state("minecraft:stone", &json!({}));
    let air = state("minecraft:air", &json!({}));
    let above = IVec3::new(0, 2, 0);
    let blocks = placed_blocks(item, known);
    [
        (
            "refused on stone",
            vec![(IVec3::ZERO, stone)],
            ON_TOP,
            IVec3::Y,
            Neighbour::Below,
        ),
        (
            "refused beside stone, over air",
            vec![(IVec3::ZERO, stone), (IVec3::Y, stone)],
            ON_EAST_FACE,
            IVec3::new(1, 1, 0),
            Neighbour::Beside,
        ),
        (
            "refused under stone",
            vec![(above, stone)],
            UNDER_BLOCK,
            IVec3::Y,
            Neighbour::Above,
        ),
    ]
    .into_iter()
    .filter(|(_, _, spot, _, neighbour)| {
        let placed_there = known.iter().any(|click| {
            click.used
                && click.spot.face == spot.face
                && click.setup.contains(&(click.spot.clicked, stone))
        });
        !placed_there && !blocks.iter().any(|block| may_stay(block, *neighbour))
    })
    .map(|(name, setup, spot, at, _)| Click {
        name: name.to_owned(),
        setup,
        spot,
        count: items::get(item).unwrap().max_stack_size.min(16),
        used: false,
        want: Want::Blocks(vec![(at, air)]),
        unmeasured: &[],
    })
    .collect()
}

/// `item` clicked onto the farmland its seeds are planted on.
fn onto_farmland(item: &str) -> Click {
    Click {
        name: "onto farmland".to_owned(),
        setup: vec![(
            IVec3::ZERO,
            state("minecraft:farmland", &json!({"moisturized_amount": 7})),
        )],
        spot: ON_TOP,
        count: items::get(item).unwrap().max_stack_size.min(16),
        used: false,
        want: Want::Blocks(vec![(IVec3::Y, state("minecraft:air", &json!({})))]),
        unmeasured: &[],
    }
}

/// `item` placed on the floor beside the neighbours BDS was measured with.
fn beside_neighbours(item: &str) -> Vec<Click> {
    let click = |name: String, setup: Vec<(IVec3, u32)>, want: Want| Click {
        name,
        setup,
        spot: ON_FLOOR,
        count: 16,
        used: true,
        want,
        unmeasured: &[],
    };
    let mut clicks = Vec::new();
    for &(neighbour, centre) in CONNECTIONS.get(item).into_iter().flatten() {
        clicks.push(click(
            format!("beside {}", describe(neighbour)),
            vec![(IVec3::X, neighbour)],
            Want::Blocks(vec![(IVec3::ZERO, centre)]),
        ));
    }
    for (side, neighbour, corner) in CORNERS.get(item).into_iter().flatten() {
        let placed = state(
            item,
            &json!({
                "weirdo_direction": STAIRS_LOOKING_SOUTH,
                "upside_down_bit": false,
                "minecraft:corner": corner,
            }),
        );
        clicks.push(click(
            format!("{corner} beside {}", describe(*neighbour)),
            vec![(*side, *neighbour)],
            Want::Blocks(vec![(IVec3::ZERO, placed)]),
        ));
    }
    // Sides north, east, south, west: `raised` stands on a stone.
    for sides in [
        json!(["flat", "none", "none", "none"]),
        json!(["none", "flat", "none", "none"]),
        json!(["none", "raised", "none", "none"]),
    ] {
        let Some(row) = RAILS.get(item).and_then(|rows| {
            rows.iter()
                .find(|row| row[1] == sides && row[2] == "neighbours_first")
        }) else {
            continue;
        };
        let mut setup = Vec::new();
        let mut at = vec![IVec3::ZERO];
        for (side, rail) in ["north", "east", "south", "west"]
            .into_iter()
            .zip(sides.as_array().unwrap())
        {
            let floor = offset(side);
            let pos = match rail.as_str().unwrap() {
                "none" => continue,
                "raised" => {
                    setup.push((floor, state("minecraft:stone", &json!({}))));
                    floor + IVec3::Y
                }
                _ => floor,
            };
            setup.push((pos, state("minecraft:rail", &json!({}))));
            at.push(pos);
        }
        let reads = row[3].as_array().unwrap().iter();
        let want = at
            .into_iter()
            .zip(reads)
            .map(|(pos, read)| (pos, state(read[0].as_str().unwrap(), &read[1])))
            .collect();
        clicks.push(click(
            format!("beside rails {sides}"),
            setup,
            Want::Blocks(want),
        ));
    }
    if BlockRegistry::vanilla()
        .get_by_name(item)
        .is_some_and(|block| property(block, "in_wall_bit"))
    {
        let wall = state("minecraft:cobblestone_wall", &json!({}));
        for sides in [["east", "west"], ["south", "north"]] {
            clicks.push(click(
                format!("between walls {sides:?}"),
                sides.map(|side| (offset(side), wall)).to_vec(),
                Want::GateBetween(sides),
            ));
        }
    }
    clicks
}

/// Whether the stack's described state is the evidence for `item`: nothing
/// captured places it or a block of its kind, and no sweep gives its state
/// alone on the floor.
fn known_from_its_stack(item: &str) -> bool {
    !captured_placing(item) && kind(item).is_none() && !CONNECTIONS.contains_key(item)
}

/// Every click the evidence covers for `item`.
fn clicks(item: &str) -> Vec<Click> {
    if PLACES_NOTHING.contains(&bare(item)) {
        return vec![onto_farmland(item)];
    }
    let mut clicks: Vec<Click> = captures(item)
        .iter()
        .map(|case| from_capture(case, item, &str::to_owned))
        .collect();
    if let Some(kind) = kind(item) {
        clicks.extend(like_its_kind(item, kind));
    }
    if known_from_its_stack(item) {
        clicks.extend(as_described(item));
    }
    clicks.extend(beside_neighbours(item));
    clicks.extend(refused_by_the_sweep(item, &clicks));
    clicks
}

/// The properties of `item`'s placed block that nothing measures.
fn unmeasured(item: &str) -> &'static [&'static str] {
    UNMEASURED
        .iter()
        .find(|(_, items)| items.contains(&bare(item)))
        .map_or(&[], |(properties, _)| properties)
}

const ORIGIN: IVec3 = IVec3::new(0, -60, 0);
/// Ticks from a click to the comparison (BDS was read 4 or 10 after it).
const TICKS: usize = 4;

/// The floor BDS ran on, by height above the arena's origin.
fn floor(y: i32) -> u32 {
    entry(match y {
        -1 => "minecraft:grass_block",
        -3 | -2 => "minecraft:dirt",
        _ => "minecraft:air",
    })
    .default_state_id
}

/// The positions the clicks reach, put back between clicks.
fn reached() -> impl Iterator<Item = IVec3> {
    (-4..=4).flat_map(|x| (-3..=5).flat_map(move |y| (-5..=11).map(move |z| IVec3::new(x, y, z))))
}

/// A server with a survival player, used for many clicks.
struct Arena(Replay);

/// Set a click's blocks. The script of the sweeps set a lever where nothing holds
/// it, and it stayed; set any other way it goes at once (`surfaces.json`).
fn set_up(world: &mut World, setup: &[(IVec3, u32)]) {
    for &(at, block) in setup {
        super::blocks::set_block(world, ORIGIN + at, block, false);
    }
    let lever = entry("minecraft:lever");
    for &(at, block) in setup {
        if (lever.min_state_id..=lever.max_state_id).contains(&block) {
            super::blocks::write_block(world, ORIGIN + at, block, false);
        }
    }
}

impl Arena {
    fn new() -> Self {
        let mut arena = Self(Replay::with_difficulty(Difficulty::Peaceful));
        // The sweep world's rules (`SETUP` of `tools/bds-sweep/sweep.py`).
        let mut rules = arena.0.world().resource_mut::<GameRules>();
        rules.do_mob_spawning = false;
        rules.do_daylight_cycle = false;
        rules
            .set_value("randomtickspeed", GameRuleValue::Int(0))
            .expect("randomtickspeed is a game rule");
        // Noon, as the sweeps of `technical.py` keep it.
        arena
            .0
            .world()
            .insert_resource(crate::world::rules::WorldTime::at(6000));
        arena.open_the_sky();
        arena.clear();
        arena
    }

    /// Take away what the void world has over the arena, its spawn platform (y 0
    /// to 15): the sweep clicked in the open, where a mushroom has too much
    /// light to stand on stone.
    fn open_the_sky(&mut self) {
        let air = entry("minecraft:air").default_state_id;
        let world = self.0.world();
        for at in reached().filter(|at| at.y == 0) {
            for y in 0..16 {
                super::blocks::write_block(world, (ORIGIN + at).with_y(y), air, false);
            }
            let light = world.brightness_at(ORIGIN + at + IVec3::Y);
            assert_eq!(light, Some(crate::world::light::MAX_LIGHT), "over {at}");
        }
    }

    /// Put the floor back and drop what the last click left behind: block
    /// actors, item drops, blocks that began to fall (they would stand in the
    /// way of a later click) and scheduled block checks (a coral block's would
    /// reach a later click on the same spot).
    fn clear(&mut self) {
        let world = self.0.world();
        let mut cleared = Vec::new();
        for at in reached() {
            let (pos, floor) = (ORIGIN + at, floor(at.y));
            // Air over a block holding water leaves the water: once more.
            for _ in 0..2 {
                if world.block_at(pos) != Some(floor) {
                    super::blocks::write_block(world, pos, floor, false);
                    cleared.push(pos);
                }
            }
            assert_eq!(world.block_at(pos), Some(floor), "{at} is put back");
        }
        for pos in cleared {
            if let Some(chunk) = super::block_actors::chunk_entity(world, pos)
                && let Some(mut chunk) = world.get_mut::<crate::world::ecs::ChunkData>(chunk)
            {
                chunk.inner.remove_block_entity(pos.x, pos.y, pos.z);
            }
        }
        let left: Vec<Entity> = world
            .query_filtered::<Entity, Or<(With<DroppedItem>, With<FallingBlock>)>>()
            .iter(world)
            .collect();
        for entity in left {
            world.despawn(entity);
        }
        world.insert_resource(super::chunk_work::events::BlockEvents::default());
        self.0.clear();
    }

    /// Click with `item` and say what differs from the evidence.
    fn click(&mut self, item: &str, click: &Click) -> Option<String> {
        // Only an operator in creative may place these, and creative uses up
        // nothing.
        let creative = BlockRegistry::vanilla()
            .get_by_name(item)
            .is_some_and(|block| is_for_operators(block.block_id()));
        let left = self.act(item, click, creative);
        let mut problems = self.compare(item, click);
        let want = click.count - u8::from(click.used && !creative);
        if left != want {
            problems.push(format!("{left} left in the hand, want {want}"));
        }
        (!problems.is_empty())
            .then(|| format!("{} {}: {}", bare(item), click.name, problems.join("; ")))
    }

    /// Set the click's blocks up, send it and let [`TICKS`] pass; how many of
    /// the stack are left in the hand.
    fn act(&mut self, item: &str, click: &Click, creative: bool) -> u8 {
        self.clear();
        let player = self.0.player;
        let spot = click.spot;
        let eye = ORIGIN.as_dvec3() + spot.feet + DVec3::Y * PLAYER_EYE_HEIGHT;
        let world = self.0.world();
        set_up(world, &click.setup);
        let stack = super::world_stack(world, item, click.count).expect("vanilla item");
        let stack = stack.into_slot();
        let wire = super::inventory::wire_item(&stack, super::types::block_network_ids(world));
        *world.get_mut::<Position>(player).unwrap() = Position(eye);
        *world.get_mut::<Rotation>(player).unwrap() = Rotation::new(spot.yaw, spot.pitch);
        *world.get_mut::<HeldSlot>(player).unwrap() = HeldSlot(0);
        *world.get_mut::<GameMode>(player).unwrap() = if creative {
            GameMode::Creative
        } else {
            GameMode::Survival
        };
        self.0.put(0, stack);

        let vec3 = |v: DVec3| Vec3 {
            x: v.x as f32,
            y: v.y as f32,
            z: v.z as f32,
        };
        let clicked = ORIGIN + spot.clicked;
        let packet = InventoryTransactionPacket {
            transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(
                Box::new(ItemUseInventoryTransaction {
                    position: BlockPos {
                        x: clicked.x,
                        y: clicked.y,
                        z: clicked.z,
                    },
                    face: spot.face,
                    slot: 0,
                    item: wire.expect("the stack goes on the wire"),
                    from_position: vec3(eye),
                    click_position: vec3(spot.at),
                    ..Default::default()
                }),
            ),
            ..Default::default()
        };
        self.0.route(McpePacket::from(packet));
        for _ in 0..TICKS {
            self.0.tick();
        }
        self.0.drain();

        self.0
            .world()
            .get::<MainInventory>(player)
            .unwrap()
            .0
            .item(0)
            .map_or(0, |stack| stack.count)
    }

    fn compare(&mut self, item: &str, click: &Click) -> Vec<String> {
        let world = self.0.world();
        match &click.want {
            Want::Blocks(blocks) => blocks
                .iter()
                .filter_map(|&(at, want)| {
                    let got = world.block_at(ORIGIN + at).unwrap();
                    (without(click.unmeasured, got, want) != want)
                        .then(|| format!("at {at} {}, want {}", describe(got), describe(want)))
                })
                .collect(),
            Want::GateBetween(sides) => {
                let got = world.block_at(ORIGIN).unwrap();
                let block = entry(item);
                let facing = match block.state_value(got, "minecraft:cardinal_direction") {
                    Some(StateValue::Str(facing)) => facing,
                    _ => return vec![format!("no gate but {}", describe(got))],
                };
                let row = rows("gate_in_wall")
                    .into_iter()
                    .find(|row| {
                        row[0] == facing
                            && row[1] == false
                            && row[2] == "minecraft:cobblestone_wall"
                            && row[3] == json!(sides)
                    })
                    .expect("measured gate");
                let want = StateValue::Byte(u8::from(row[4].as_bool().unwrap()));
                if block.state_value(got, "in_wall_bit") == Some(want) {
                    Vec::new()
                } else {
                    vec![format!("{}, want in_wall_bit {want:?}", describe(got))]
                }
            }
        }
    }
}

/// `got` with `want`'s values of the `unmeasured` states.
fn without(unmeasured: &[&str], got: u32, want: u32) -> u32 {
    let registry = BlockRegistry::vanilla();
    let block = registry.get_by_runtime_id(got).unwrap();
    unmeasured.iter().fold(got, |got, name| {
        block
            .state_value(want, name)
            .and_then(|value| block.with_state_value(got, name, value))
            .unwrap_or(got)
    })
}

/// Every item a player can hold, through every click the evidence covers:
/// the blocks, their states and the item used up are BDS's, except for the
/// items [`DIFFERS`] names, which must still differ.
#[test]
fn every_block_item_places_what_bds_shows() {
    let items = held_placers();
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(6));
    // One server per worker; the codecs want a large stack.
    let mut answers: Vec<(&str, usize, Vec<String>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|worker| {
                let items = &items;
                std::thread::Builder::new()
                    .stack_size(64 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let mut arena = Arena::new();
                        items
                            .iter()
                            .skip(worker)
                            .step_by(workers)
                            .map(|item| {
                                let clicks = clicks(item);
                                let differ = clicks
                                    .iter()
                                    .filter_map(|click| arena.click(item, click))
                                    .collect();
                                (*item, clicks.len(), differ)
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap()
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap())
            .collect()
    });
    answers.sort();
    let untested: Vec<&str> = answers
        .iter()
        .filter(|(_, clicks, _)| *clicks == 0)
        .map(|(item, ..)| *item)
        .collect();
    assert!(untested.is_empty(), "no click for {untested:?}");
    let known = |item: &str| DIFFERS.iter().any(|(name, _)| *name == bare(item));
    let wrong: Vec<&str> = answers
        .iter()
        .filter(|(item, ..)| !known(item))
        .flat_map(|(_, _, differ)| differ.iter().map(String::as_str))
        .collect();
    assert!(
        wrong.is_empty(),
        "{} clicks differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    let mended: Vec<&str> = answers
        .iter()
        .filter(|(item, _, differ)| known(item) && differ.is_empty())
        .map(|(item, ..)| *item)
        .collect();
    assert!(
        mended.is_empty(),
        "{mended:?} answer like BDS now: take them out of DIFFERS and update their parity rows"
    );
}

/// The items and states without evidence are the ones this file names.
#[test]
fn the_items_without_placement_evidence_are_named() {
    let names =
        |list: &[&str]| -> BTreeSet<String> { list.iter().map(|name| full(name)).collect() };
    let owned =
        |ids: Vec<&str>| -> BTreeSet<String> { ids.into_iter().map(str::to_owned).collect() };
    let placers = placers();
    let refused_by_bds: BTreeSet<&str> =
        item_blocks().not_given.iter().map(String::as_str).collect();
    assert_eq!(
        names(NOT_GIVEN),
        owned(placers.intersection(&refused_by_bds).copied().collect()),
        "items BDS does not give"
    );
    assert!(
        PLACES_NOTHING
            .iter()
            .all(|name| placers.contains(full(name).as_str())),
        "{PLACES_NOTHING:?} are placers"
    );

    let items = held_placers();
    let only_refused: Vec<&str> = items
        .iter()
        .copied()
        .filter(|item| !PLACES_NOTHING.contains(&bare(item)))
        .filter(|item| !clicks(item).iter().any(|click| click.used))
        .collect();
    assert_eq!(
        names(ONLY_REFUSED),
        owned(only_refused),
        "items no evidence places"
    );

    let described: Vec<&str> = items
        .iter()
        .copied()
        .filter(|item| known_from_its_stack(item))
        .collect();
    for (properties, items) in UNMEASURED {
        for item in *items {
            assert!(
                described.contains(&full(item).as_str()),
                "{item} is measured now: compare its {properties:?}"
            );
            for name in *properties {
                assert!(property(entry(&full(item)), name), "{item} has no {name}");
            }
        }
    }
    let unnamed: Vec<&str> = described
        .into_iter()
        .filter(|item| {
            let block = entry(item);
            TURNED
                .iter()
                .any(|name| property(block, name) && !unmeasured(item).contains(name))
        })
        .collect();
    assert!(
        unnamed.is_empty(),
        "no evidence for the way these face: {unnamed:?}"
    );
}
