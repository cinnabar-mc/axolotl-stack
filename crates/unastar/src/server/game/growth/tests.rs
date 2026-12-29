//! Growth on the superflat field of the random tick tests, and in a running
//! server by random ticks and by clicks. Randomness is seeded; the loops wait
//! for an outcome and give up long after it must have come.

use std::collections::BTreeSet;

use glam::IVec3;

use super::{StateValue, feed, kind};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::server::game::block_update::{UpdateTarget, changed};
#[cfg(feature = "java-data")]
use crate::server::game::random_ticks::CROP_MIN_LIGHT;
use crate::server::game::random_ticks::tests::{Field, Mix};
use crate::server::game::random_ticks::{LitTarget, random_tick, tick_subchunk};

mod eggs;
mod live;
mod measured;
mod shade;

/// Where the plant under test stands, on the field's grass.
const SPOT: IVec3 = IVec3::new(8, 1, 8);

fn registry() -> &'static BlockRegistry {
    BlockRegistry::vanilla()
}

/// `block` (without `minecraft:`) with integer and bit `properties` set.
fn state(block: &str, properties: &[(&str, StateValue)]) -> u32 {
    let name = format!("minecraft:{block}");
    let entry = registry().get_by_name(&name).expect(&name);
    properties
        .iter()
        .fold(entry.default_state_id, |state, &(property, value)| {
            entry
                .with_state_value(state, property, value)
                .unwrap_or_else(|| panic!("{name} has no {property} {value:?}"))
        })
}

fn name(world: &impl BlockSource, pos: IVec3) -> &'static str {
    let state = world.block_at(pos).expect("a loaded cell");
    let name = &registry().get_by_runtime_id(state).unwrap().string_id;
    name.strip_prefix("minecraft:").unwrap()
}

fn value(world: &impl BlockSource, pos: IVec3, property: &str) -> StateValue {
    let state = world.block_at(pos).expect("a loaded cell");
    registry()
        .get_by_runtime_id(state)
        .unwrap()
        .state_value(state, property)
        .unwrap_or_else(|| panic!("no {property} at {pos}"))
}

fn put(field: &mut Field, pos: IVec3, block: &str) {
    field.write(pos, state(block, &[]));
}

/// The cells of the two ticked sub-chunks (0..16, 0..32, 0..16).
fn cells() -> impl Iterator<Item = IVec3> {
    (0..16).flat_map(|x| (0..32).flat_map(move |y| (0..16).map(move |z| IVec3::new(x, y, z))))
}

/// The cells that hold `block`.
fn find(field: &Field, block: &str) -> Vec<IVec3> {
    cells().filter(|&pos| name(field, pos) == block).collect()
}

/// Random ticks for the plant at `pos` until `done`; `false` if it never was.
fn tick_until<T: LitTarget>(world: &mut T, pos: IVec3, done: impl Fn(&T) -> bool) -> bool {
    let mut rng = Mix(17);
    for _ in 0..3000 {
        if done(world) {
            return true;
        }
        let state = world.block_at(pos).expect("a loaded cell");
        random_tick(world, pos, state, &mut rng);
    }
    done(world)
}

/// `ticks` game ticks of the field, a quarter of a random tick per block each.
fn run(field: &mut Field, ticks: usize) {
    let mut rng = Mix(23);
    for _ in 0..ticks {
        for y in [0, 16] {
            tick_subchunk(field, IVec3::new(0, y, 0), 512, &mut rng);
        }
    }
}

/// Bone meal on `pos` until `done`; how often it was used, or `None` when it
/// was refused or never helped.
fn feed_until<T: LitTarget>(world: &mut T, pos: IVec3, done: impl Fn(&T) -> bool) -> Option<u32> {
    let mut rng = Mix(29);
    for used in 0..200 {
        if done(world) {
            return Some(used);
        }
        let state = world.block_at(pos)?;
        let kind = kind(registry().get_by_runtime_id(state)?)?;
        if feed(world, pos, state, kind, &mut rng) != Some(true) {
            return None;
        }
    }
    None
}

#[cfg(feature = "java-data")]
#[test]
fn a_sapling_grows_into_the_tree_of_its_wood() {
    for wood in ["oak", "spruce", "birch", "jungle", "acacia", "cherry"] {
        let mut field = Field::new();
        put(&mut field, SPOT, &format!("{wood}_sapling"));
        let log = format!("{wood}_log");
        assert!(
            tick_until(&mut field, SPOT, |field| name(field, SPOT) == log),
            "{wood} never grew"
        );
        let leaves = find(&field, &format!("{wood}_leaves"));
        assert!(leaves.len() > 10, "{wood}: {} leaves", leaves.len());
        for leaf in leaves {
            assert_eq!(value(&field, leaf, "persistent_bit"), StateValue::Byte(0));
        }
        assert_eq!(name(&field, SPOT - IVec3::Y), "dirt", "{wood}");
    }
}

/// A poplar has 7 to 10 logs in its trunk, one to four stubs, leaves of one colour in a
/// crown of 6 or 7 layers, and shelf mushrooms that face away from the trunk.
#[test]
fn a_poplar_sapling_grows_into_a_poplar() {
    let mut colours = std::collections::BTreeSet::new();
    let mut mushrooms = 0;
    for seed in 0..60 {
        let mut field = Field::new();
        put(&mut field, SPOT, "poplar_sapling");
        let mut rng = Mix(seed);
        for _ in 0..3000 {
            if name(&field, SPOT) == "poplar_log" {
                break;
            }
            let state = field.block_at(SPOT).unwrap();
            random_tick(&mut field, SPOT, state, &mut rng);
        }
        let logs = find(&field, "poplar_log");
        let upright = |at: &&IVec3| (at.x, at.z) == (SPOT.x, SPOT.z);
        let trunk = logs.iter().filter(upright).count() as i32;
        assert!((7..=10).contains(&trunk), "{seed}: {trunk}");
        assert_eq!(name(&field, SPOT - IVec3::Y), "dirt");
        let stubs = |at: &&IVec3| at.y == SPOT.y + trunk - 5 && !upright(at);
        assert!(
            (1..=4).contains(&logs.iter().filter(stubs).count()),
            "{seed}"
        );
        let leaves: Vec<_> = ["orange", "red", "yellow"]
            .into_iter()
            .map(|colour| (colour, find(&field, &format!("{colour}_poplar_leaves"))))
            .filter(|(_, leaves)| !leaves.is_empty())
            .collect();
        let [(colour, leaves)] = &leaves[..] else {
            panic!("{seed}: leaves of one colour");
        };
        colours.insert(*colour);
        let heights = leaves.iter().map(|at| at.y);
        let (low, high) = (heights.clone().min().unwrap(), heights.max().unwrap());
        assert_eq!(low, SPOT.y + trunk - 5, "{seed}");
        assert!((5..=6).contains(&(high - low)), "{seed}: {low} to {high}");
        for at in find(&field, "shelf_mushroom") {
            let away = match value(&field, at, "minecraft:cardinal_direction") {
                StateValue::Str("north") => IVec3::NEG_Z,
                StateValue::Str("south") => IVec3::Z,
                StateValue::Str("west") => IVec3::NEG_X,
                _ => IVec3::X,
            };
            assert_eq!(name(&field, at - away), "poplar_log", "{seed}: {at}");
            mushrooms += 1;
        }
    }
    assert_eq!(colours.len(), 3);
    assert!(mushrooms > 10, "{mushrooms}");
}

/// A poplar grows neither through a stone over it nor beside a chunk that is not loaded.
#[test]
fn a_poplar_needs_room() {
    let mut field = Field::new();
    put(&mut field, SPOT, "poplar_sapling");
    put(&mut field, SPOT + IVec3::Y * 5, "stone");
    let grown = |world: &Field| name(world, SPOT) == "poplar_log";
    assert!(!tick_until(&mut field, SPOT, grown));
    assert!(find(&field, "poplar_log").is_empty());
    put(&mut field, SPOT + IVec3::Y * 5, "air");
    assert!(feed_until(&mut field, SPOT, grown).is_some(), "bone meal");

    let mut field = Field::new();
    put(&mut field, SPOT, "poplar_sapling");
    let edge = SPOT.x + 2;
    let mut world = Edge { field, edge };
    let grown = |world: &Edge| name(world, SPOT) == "poplar_log";
    assert!(!tick_until(&mut world, SPOT, grown));
    assert!(find(&world.field, "poplar_log").is_empty());
}

#[test]
fn a_sapling_gets_ready_before_it_grows() {
    let mut field = Field::new();
    put(&mut field, SPOT, "birch_sapling");
    let grown = |field: &Field| name(field, SPOT) != "birch_sapling";
    assert!(tick_until(&mut field, SPOT, |field| {
        grown(field) || value(field, SPOT, "age_bit") == StateValue::Byte(1)
    }));
    assert!(!grown(&field), "it skipped its second stage");
    assert_eq!(
        tick_until(&mut field, SPOT, grown),
        cfg!(feature = "java-data")
    );
}

#[cfg(not(feature = "java-data"))]
#[test]
fn unavailable_features_leave_ready_plants_and_bone_meal_alone() {
    let mut field = Field::new();
    let ready = state("birch_sapling", &[("age_bit", StateValue::Byte(1))]);
    for plant in [
        ready,
        state("azalea", &[]),
        state("brown_mushroom", &[]),
        state("mangrove_propagule", &[]),
        state("moss_block", &[]),
    ] {
        field.write(SPOT, plant);
        let kind = kind(registry().get_by_runtime_id(plant).unwrap()).unwrap();
        assert_eq!(
            feed(&mut field, SPOT, plant, kind, &mut Mix(29)),
            Some(false)
        );
        assert_eq!(field.block_at(SPOT), Some(plant));
    }
}

/// Four saplings in a square grow together, whichever of them is ticked.
#[cfg(feature = "java-data")]
#[test]
fn four_saplings_grow_one_giant_tree() {
    let square = [IVec3::ZERO, IVec3::X, IVec3::Z, IVec3::new(1, 0, 1)].map(|o| SPOT + o);
    for wood in ["spruce", "jungle", "dark_oak", "pale_oak"] {
        for ticked in square {
            let mut field = Field::new();
            for at in square {
                put(&mut field, at, &format!("{wood}_sapling"));
            }
            let log = format!("{wood}_log");
            assert!(
                tick_until(&mut field, ticked, |field| name(field, ticked) == log),
                "{wood} never grew from {ticked}"
            );
            for at in square {
                assert_eq!(name(&field, at), log, "{wood} from {ticked}");
            }
        }
    }
}

#[test]
fn a_lone_dark_or_pale_oak_sapling_never_grows() {
    for wood in ["dark_oak", "pale_oak"] {
        let sapling = format!("{wood}_sapling");
        let mut field = Field::new();
        put(&mut field, SPOT, &sapling);
        assert!(!tick_until(&mut field, SPOT, |field| name(field, SPOT) != sapling));
    }
}

/// A blocked sapling stays, and grows once there is room; one in the dark
/// stays too.
#[cfg(feature = "java-data")]
#[test]
fn a_sapling_needs_room_and_light() {
    let grown = |field: &Field| name(field, SPOT) == "birch_log";
    let mut field = Field::new();
    put(&mut field, SPOT, "birch_sapling");
    let roof = SPOT + IVec3::Y * 3;
    put(&mut field, roof, "stone");
    assert!(!tick_until(&mut field, SPOT, grown), "grew through stone");
    assert_eq!(name(&field, SPOT), "birch_sapling");
    assert!(find(&field, "birch_leaves").is_empty());
    put(&mut field, roof, "air");
    assert!(tick_until(&mut field, SPOT, grown));

    let mut field = Field::new();
    field.light = CROP_MIN_LIGHT - 1;
    put(&mut field, SPOT, "birch_sapling");
    assert!(!tick_until(&mut field, SPOT, |field| {
        value(field, SPOT, "age_bit") != StateValue::Byte(0)
    }));
}

/// A field whose chunks end at `edge` on the x axis.
struct Edge {
    field: Field,
    edge: i32,
}

impl BlockSource for Edge {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        (pos.x < self.edge)
            .then(|| self.field.block_at(pos))
            .flatten()
    }

    fn registry(&self) -> &BlockRegistry {
        registry()
    }

    fn brightness_at(&self, pos: IVec3) -> Option<u8> {
        self.field.brightness_at(pos)
    }
}

impl UpdateTarget for Edge {
    fn write(&mut self, pos: IVec3, state: u32) {
        assert!(pos.x < self.edge, "wrote {pos} outside the loaded chunks");
        self.field.write(pos, state);
    }

    fn pop(&mut self, pos: IVec3, state: u32) {
        self.field.pop(pos, state);
    }
}

impl LitTarget for Edge {
    #[cfg(feature = "java-data")]
    fn light_at(&self, pos: IVec3) -> u8 {
        self.field.light_at(pos)
    }

    fn light_now(&self, pos: IVec3) -> u8 {
        self.field.light_now(pos)
    }
}

/// A tree whose leaves would reach a chunk that is not loaded does not grow,
/// not even the part that fits.
#[cfg(feature = "java-data")]
#[test]
fn a_tree_does_not_grow_into_an_unloaded_chunk() {
    let planted = |edge| {
        let mut field = Field::new();
        put(&mut field, SPOT, "birch_sapling");
        Edge { field, edge }
    };
    let grown = |world: &Edge| name(world, SPOT) == "birch_log";
    let mut world = planted(SPOT.x + 2);
    assert!(!tick_until(&mut world, SPOT, grown));
    assert!(find(&world.field, "birch_log").is_empty());
    assert!(find(&world.field, "birch_leaves").is_empty());
    // With the chunk beside it loaded it does.
    assert!(tick_until(&mut planted(SPOT.x + 9), SPOT, grown));
}

/// A chorus flower that cannot see all the room around it does nothing: taken
/// for full, the chunks that are not loaded would kill it.
#[test]
fn a_chorus_flower_waits_for_the_chunks_beside_it() {
    let flower = state("chorus_flower", &[]);
    for edge in [SPOT.x + 1, SPOT.x + 2] {
        let mut field = Field::new();
        put(&mut field, SPOT - IVec3::Y, "end_stone");
        field.write(SPOT, flower);
        let mut world = Edge { field, edge };
        let acted = |world: &Edge| world.block_at(SPOT) != Some(flower);
        assert!(!tick_until(&mut world, SPOT, acted), "chunks end at {edge}");
        world.edge = SPOT.x + 9;
        assert!(tick_until(&mut world, SPOT, acted));
        assert_eq!(name(&world, SPOT), "chorus_plant");
    }
}

/// Every plant that grows in a column holds the next one up (or down): block
/// changes beside a column leave it whole.
#[test]
fn stacked_plants_hold_each_other() {
    let up = [
        ("sand", "cactus", "cactus_flower"),
        ("sand", "reeds", "reeds"),
        ("dirt", "bamboo", "bamboo"),
        ("stone", "kelp", "kelp"),
        ("netherrack", "twisting_vines", "twisting_vines"),
        ("end_stone", "chorus_plant", "chorus_flower"),
    ];
    let down = [
        ("netherrack", "weeping_vines", "weeping_vines"),
        ("stone", "cave_vines", "cave_vines_head_with_berries"),
    ];
    let columns = up
        .map(|row| (row, IVec3::Y))
        .into_iter()
        .chain(down.map(|row| (row, IVec3::NEG_Y)));
    let root = SPOT + IVec3::Y * 6;
    for ((soil, plant, last), step) in columns {
        let mut field = Field::new();
        let cells = [0, 1, 2, 3].map(|i: i32| root + step * i);
        let column = [plant, plant, plant, last];
        put(&mut field, root - step, soil);
        if plant == "reeds" {
            put(&mut field, root - step + IVec3::Z, "water");
        }
        for (at, block) in cells.into_iter().zip(column) {
            put(&mut field, at, block);
        }
        for at in cells {
            changed(&mut field, at + IVec3::X, false);
        }
        changed(&mut field, cells[3] + step, false);
        assert_eq!(cells.map(|at| name(&field, at)), column, "on {soil}");
    }

    // Vines hang from each other where nothing is beside them.
    let mut field = Field::new();
    let cells = [0, 1, 2, 3].map(|i: i32| root - IVec3::Y * i);
    put(&mut field, root + IVec3::NEG_X, "stone");
    for at in cells {
        // Bit 2: held by the block to the west.
        field.write(
            at,
            state("vine", &[("vine_direction_bits", StateValue::Int(2))]),
        );
    }
    for at in &cells[1..] {
        changed(&mut field, *at + IVec3::NEG_X, false);
    }
    assert_eq!(cells.map(|at| name(&field, at)), ["vine"; 4]);
}

#[test]
fn a_propagule_ripens_under_leaves_and_grows_a_mangrove_when_planted() {
    let mut field = Field::new();
    let hanging = SPOT + IVec3::Y * 5;
    put(&mut field, hanging + IVec3::Y, "mangrove_leaves");
    field.write(
        hanging,
        state("mangrove_propagule", &[("hanging", StateValue::Byte(1))]),
    );
    assert!(tick_until(&mut field, hanging, |field| {
        value(field, hanging, "propagule_stage") == StateValue::Int(4)
    }));

    let mut field = Field::new();
    put(&mut field, SPOT, "mangrove_propagule");
    if !cfg!(feature = "java-data") {
        assert_eq!(feed_until(&mut field, SPOT, |_| false), None);
        return;
    }
    assert!(tick_until(&mut field, SPOT, |field| {
        name(field, SPOT) != "mangrove_propagule"
    }));
    assert!(!find(&field, "mangrove_log").is_empty());
    assert!(!find(&field, "mangrove_roots").is_empty());
}

#[cfg(feature = "java-data")]
#[test]
fn bone_meal_grows_azaleas_mushrooms_and_fungi() {
    for (plant, soil, trunk) in [
        ("azalea", "grass_block", "oak_log"),
        ("flowering_azalea", "moss_block", "oak_log"),
        ("red_mushroom", "mycelium", "mushroom_stem"),
        ("brown_mushroom", "grass_block", "mushroom_stem"),
        ("crimson_fungus", "crimson_nylium", "crimson_stem"),
        ("warped_fungus", "warped_nylium", "warped_stem"),
    ] {
        let mut field = Field::new();
        put(&mut field, SPOT - IVec3::Y, soil);
        put(&mut field, SPOT, plant);
        let used = feed_until(&mut field, SPOT, |field| name(field, SPOT) == trunk);
        assert!(used.is_some_and(|used| used > 0), "{plant}: {used:?}");
    }
    // A fungus on the other forest's nylium does not take it.
    let mut field = Field::new();
    put(&mut field, SPOT - IVec3::Y, "warped_nylium");
    put(&mut field, SPOT, "crimson_fungus");
    assert_eq!(feed_until(&mut field, SPOT, |_| false), None);
}

#[cfg(feature = "java-data")]
#[test]
fn bone_meal_covers_nylium_and_moss() {
    let floor = SPOT - IVec3::Y;
    for (nylium, plants) in [
        ("crimson_nylium", &["crimson_roots"][..]),
        ("warped_nylium", &["warped_roots", "nether_sprouts"][..]),
    ] {
        let mut field = Field::new();
        for pos in cells().filter(|pos| pos.y == 0) {
            put(&mut field, pos, nylium);
        }
        let mut rng = Mix(29);
        let grown = |field: &Field| plants.iter().all(|plant| !find(field, plant).is_empty());
        for _ in 0..50 {
            // What grew over the clicked block is taken away again.
            put(&mut field, SPOT, "air");
            let state = field.block_at(floor).expect("a loaded cell");
            let kind = kind(registry().get_by_runtime_id(state).unwrap()).unwrap();
            assert_eq!(feed(&mut field, floor, state, kind, &mut rng), Some(true));
            if grown(&field) {
                break;
            }
        }
        assert!(grown(&field), "{nylium} did not grow {plants:?}");
        // Nothing grows under a block, so the bone meal is kept.
        put(&mut field, SPOT, "stone");
        assert_eq!(feed_until(&mut field, floor, |_| false), None, "{nylium}");
    }

    for moss in ["moss_block", "pale_moss_block"] {
        let mut field = Field::new();
        put(&mut field, floor, moss);
        let grown = |field: &Field| find(field, moss).len() > 5;
        assert!(feed_until(&mut field, floor, grown).is_some(), "{moss}");
        put(&mut field, SPOT, "stone");
        assert_eq!(feed_until(&mut field, floor, |_| false), None, "{moss}");
    }
}

/// Bone meal on any block of a bamboo grows its top, until it is full-grown.
#[test]
fn bone_meal_grows_bamboo_to_its_full_height() {
    let mut field = Field::new();
    put(&mut field, SPOT, "bamboo_sapling");
    let height = |field: &Field| find(field, "bamboo").len();
    assert_eq!(
        feed_until(&mut field, SPOT, |field| height(field) == 2),
        Some(1)
    );
    // One block a use.
    let used = feed_until(&mut field, SPOT, |field| height(field) >= 12);
    assert_eq!(used, Some(10));
    assert_eq!(feed_until(&mut field, SPOT, |_| false), None);
    assert!((12..=16).contains(&height(&field)), "{}", height(&field));
}

/// Netherrack takes the nylium beside it, where nothing is on it.
#[test]
fn bone_meal_turns_netherrack_into_the_nylium_beside_it() {
    let floor = SPOT - IVec3::Y;
    for nylium in ["crimson_nylium", "warped_nylium"] {
        let mut field = Field::new();
        put(&mut field, floor, "netherrack");
        assert_eq!(feed_until(&mut field, floor, |_| false), None, "alone");
        put(&mut field, floor + IVec3::X, nylium);
        put(&mut field, SPOT, "stone");
        assert_eq!(feed_until(&mut field, floor, |_| false), None, "covered");
        put(&mut field, SPOT, "air");
        let turned = |field: &Field| name(field, floor) == nylium;
        assert_eq!(feed_until(&mut field, floor, turned), Some(1));
    }
}

/// Of the plants that only take bone meal none has a random tick, or all of the Nether's
/// floor would be asked.
#[test]
fn what_only_takes_bone_meal_has_no_random_tick() {
    let ticks = |block: &str| {
        let entry = registry().get_by_runtime_id(state(block, &[])).unwrap();
        kind(entry).unwrap().has_random_ticks()
    };
    for block in [
        "netherrack",
        "dandelion",
        "bush",
        "short_grass",
        "rose_bush",
    ] {
        assert!(!ticks(block), "{block}");
    }
    assert!(ticks("kelp") && ticks("sweet_berry_bush"));
}

#[test]
fn bone_meal_grows_kelp_a_block_up_to_the_surface() {
    let mut field = Field::new();
    for y in 1..=4 {
        put(&mut field, IVec3::new(8, y, 8), "water");
    }
    put(&mut field, SPOT, "kelp");
    let full = |field: &Field| find(field, "kelp").len() == 4;
    assert_eq!(feed_until(&mut field, SPOT, full), Some(3));
    assert_eq!(feed_until(&mut field, SPOT, |_| false), None);
}

#[test]
fn bone_meal_grows_torchflowers_and_pitcher_crops_a_stage() {
    let planted = |crop: &str| {
        let mut field = Field::new();
        put(&mut field, SPOT - IVec3::Y, "farmland");
        put(&mut field, SPOT, crop);
        field
    };
    let mut field = planted("torchflower_crop");
    let flower = |field: &Field| name(field, SPOT) == "torchflower";
    assert_eq!(feed_until(&mut field, SPOT, flower), Some(2));

    let above = SPOT + IVec3::Y;
    let stage = |field: &Field, pos| value(field, pos, "growth");
    let mut field = planted("pitcher_crop");
    put(&mut field, above, "stone");
    // Without room for its upper half it stops at stage 2.
    assert_eq!(feed_until(&mut field, SPOT, |_| false), None);
    assert_eq!(stage(&field, SPOT), StateValue::Int(2));
    put(&mut field, above, "air");
    let tall = |field: &Field| stage(field, SPOT) == StateValue::Int(3);
    assert_eq!(feed_until(&mut field, SPOT, tall), Some(1));
    // The upper half takes it for both.
    let grown = |field: &Field| stage(field, above) == StateValue::Int(4);
    assert_eq!(feed_until(&mut field, above, grown), Some(1));
    assert_eq!(stage(&field, SPOT), StateValue::Int(4));
    for half in [SPOT, above] {
        assert_eq!(feed_until(&mut field, half, |_| false), None);
    }
}

#[test]
fn bone_meal_ripens_and_grows_propagules() {
    let mut field = Field::new();
    let hanging = SPOT + IVec3::Y * 5;
    put(&mut field, hanging + IVec3::Y, "mangrove_leaves");
    field.write(
        hanging,
        state("mangrove_propagule", &[("hanging", StateValue::Byte(1))]),
    );
    let ripe = |field: &Field| value(field, hanging, "propagule_stage") == StateValue::Int(4);
    assert_eq!(feed_until(&mut field, hanging, ripe), Some(4));
    assert_eq!(feed_until(&mut field, hanging, |_| false), None);

    let mut field = Field::new();
    put(&mut field, SPOT, "mangrove_propagule");
    if !cfg!(feature = "java-data") {
        assert_eq!(feed_until(&mut field, SPOT, |_| false), None);
        return;
    }
    let grown = |field: &Field| !find(field, "mangrove_log").is_empty();
    assert!(feed_until(&mut field, SPOT, grown).is_some_and(|used| used > 0));
}

#[test]
fn stems_bear_fruit_again_when_it_is_taken() {
    for (stem, fruit) in [("melon_stem", "melon_block"), ("pumpkin_stem", "pumpkin")] {
        let mut field = Field::new();
        field.write(
            SPOT - IVec3::Y,
            state("farmland", &[("moisturized_amount", StateValue::Int(7))]),
        );
        put(&mut field, SPOT, stem);
        let sides = [
            (IVec3::NEG_Z, 2),
            (IVec3::Z, 3),
            (IVec3::NEG_X, 4),
            (IVec3::X, 5),
        ];
        for _ in 0..2 {
            assert!(
                tick_until(&mut field, SPOT, |field| !find(field, fruit).is_empty()),
                "{stem} bore nothing"
            );
            assert_eq!(value(&field, SPOT, "growth"), StateValue::Int(7));
            let fruits = find(&field, fruit);
            let &(side, facing) = sides
                .iter()
                .find(|(side, _)| fruits == [SPOT + *side])
                .expect("one fruit beside the stem");
            assert_eq!(
                value(&field, SPOT, "facing_direction"),
                StateValue::Int(facing)
            );
            // It bears no second one meanwhile.
            tick_until(&mut field, SPOT, |_| false);
            assert_eq!(find(&field, fruit), fruits);
            put(&mut field, SPOT + side, "air");
            changed(&mut field, SPOT + side, false);
            assert_eq!(value(&field, SPOT, "facing_direction"), StateValue::Int(0));
        }
    }
}

#[test]
fn small_crops_grow_to_their_last_stage() {
    for (crop, soil, property, last) in [
        ("nether_wart", "soul_sand", "age", 3),
        ("cocoa", "jungle_log", "age", 2),
        ("sweet_berry_bush", "grass_block", "growth", 3),
    ] {
        let mut field = Field::new();
        put(&mut field, SPOT - IVec3::Y, soil);
        put(&mut field, SPOT, crop);
        let ripe = |field: &Field| value(field, SPOT, property) == StateValue::Int(last);
        assert!(tick_until(&mut field, SPOT, ripe), "{crop}");
        tick_until(&mut field, SPOT, |_| false);
        assert!(ripe(&field), "{crop} went past its last stage");
    }

    let mut field = Field::new();
    put(&mut field, SPOT - IVec3::Y, "farmland");
    put(&mut field, SPOT, "torchflower_crop");
    assert!(tick_until(&mut field, SPOT, |field| {
        name(field, SPOT) == "torchflower"
    }));

    let mut field = Field::new();
    put(&mut field, SPOT - IVec3::Y, "farmland");
    put(&mut field, SPOT, "pitcher_crop");
    let above = SPOT + IVec3::Y;
    // It stays small until it has room for its upper half.
    put(&mut field, above, "stone");
    tick_until(&mut field, SPOT, |_| false);
    assert_eq!(value(&field, SPOT, "growth"), StateValue::Int(2));
    put(&mut field, above, "air");
    assert!(tick_until(&mut field, SPOT, |field| {
        value(field, SPOT, "growth") == StateValue::Int(4)
    }));
    assert_eq!(name(&field, above), "pitcher_crop");
    assert_eq!(value(&field, above, "growth"), StateValue::Int(4));
    assert_eq!(value(&field, above, "upper_block_bit"), StateValue::Byte(1));
}

/// Bone meal grows a sweet berry bush one stage, and is kept by a ripe one.
#[test]
fn bone_meal_grows_berries_and_cocoa_by_a_stage() {
    for (crop, property, last) in [("sweet_berry_bush", "growth", 3), ("cocoa", "age", 2)] {
        let mut field = Field::new();
        put(&mut field, SPOT, crop);
        let ripe = |field: &Field| value(field, SPOT, property) == StateValue::Int(last);
        assert_eq!(
            feed_until(&mut field, SPOT, ripe),
            Some(last as u32),
            "{crop}"
        );
        assert_eq!(feed_until(&mut field, SPOT, |_| false), None, "{crop}");
    }
}

#[test]
fn bamboo_grows_to_at_most_sixteen_blocks_with_its_leaves_on_top() {
    let mut field = Field::new();
    put(&mut field, SPOT, "bamboo_sapling");
    run(&mut field, 1500);
    let stalk = find(&field, "bamboo");
    let height = stalk.len() as i32;
    assert!((12..=16).contains(&height), "{height}");
    let top = SPOT + IVec3::Y * (height - 1);
    assert_eq!(value(&field, top, "age_bit"), StateValue::Byte(1));
    let leaves = |down: i32| value(&field, top - IVec3::Y * down, "bamboo_leaf_size");
    assert_eq!(
        [0, 1, 2, 3].map(leaves),
        ["large_leaves", "large_leaves", "small_leaves", "no_leaves"].map(StateValue::Str)
    );
    for pos in stalk {
        assert_eq!(
            value(&field, pos, "bamboo_stalk_thickness"),
            StateValue::Str("thick")
        );
    }
}

#[test]
fn kelp_grows_to_the_surface_and_no_further() {
    let mut field = Field::new();
    for y in 1..=12 {
        put(&mut field, IVec3::new(8, y, 8), "water");
    }
    put(&mut field, SPOT, "kelp");
    run(&mut field, 1500);
    let kelp: Vec<i32> = find(&field, "kelp").iter().map(|pos| pos.y).collect();
    assert_eq!(kelp, (1..=12).collect::<Vec<_>>());
}

/// Nether vines grow a block per step of age, up or down, and stop at 25.
#[test]
fn nether_vines_stop_at_their_last_age() {
    let twenty = StateValue::Int(20);
    let ceiling = IVec3::new(4, 12, 4);
    let mut field = Field::new();
    put(&mut field, ceiling, "netherrack");
    field.write(
        SPOT,
        state("twisting_vines", &[("twisting_vines_age", twenty)]),
    );
    field.write(
        ceiling - IVec3::Y,
        state("weeping_vines", &[("weeping_vines_age", twenty)]),
    );
    run(&mut field, 1500);
    let heights = |block| -> Vec<i32> { find(&field, block).iter().map(|pos| pos.y).collect() };
    assert_eq!(heights("twisting_vines"), (1..=6).collect::<Vec<_>>());
    assert_eq!(heights("weeping_vines"), (6..=11).collect::<Vec<_>>());
}

#[test]
fn cave_vines_grow_down_with_some_berries() {
    let mut field = Field::new();
    let heads: Vec<IVec3> = cells()
        .filter(|pos| pos.y == 13 && pos.x % 2 == 0 && pos.z % 2 == 0)
        .collect();
    for &head in &heads {
        put(&mut field, head + IVec3::Y, "stone");
        field.write(
            head,
            state("cave_vines", &[("growing_plant_age", StateValue::Int(15))]),
        );
    }
    run(&mut field, 1500);
    let ripe_heads = find(&field, "cave_vines_head_with_berries");
    let ripe = ripe_heads.len() + find(&field, "cave_vines_body_with_berries").len();
    let bare = find(&field, "cave_vines").len();
    assert_eq!(ripe + bare, heads.len() * 11, "ten blocks each");
    assert!((30..=130).contains(&ripe), "{ripe} of 640 with berries");
    // Only the lowest block of a plant is a head.
    for head in ripe_heads {
        assert_eq!(name(&field, head - IVec3::Y), "air");
    }
}

#[test]
fn bone_meal_extends_climbing_plants() {
    let mut field = Field::new();
    put(&mut field, SPOT, "twisting_vines");
    let tall = |field: &Field| find(field, "twisting_vines").len() > 1;
    assert_eq!(feed_until(&mut field, SPOT, tall), Some(1));

    let mut field = Field::new();
    put(&mut field, SPOT + IVec3::Y, "cave_vines");
    put(&mut field, SPOT, "cave_vines");
    let ripe = |field: &Field| name(field, SPOT) == "cave_vines_head_with_berries";
    assert_eq!(feed_until(&mut field, SPOT, ripe), Some(1));
    let upper = SPOT + IVec3::Y;
    let ripe = |field: &Field| name(field, upper) == "cave_vines_body_with_berries";
    assert_eq!(feed_until(&mut field, upper, ripe), Some(1));

    // Sugar cane grows to three at once, then takes no more.
    let mut field = Field::new();
    put(&mut field, SPOT - IVec3::Y + IVec3::X, "water");
    put(&mut field, SPOT, "reeds");
    let full = |field: &Field| find(field, "reeds").len() == 3;
    assert_eq!(feed_until(&mut field, SPOT, full), Some(1));
    assert_eq!(feed_until(&mut field, SPOT, |_| false), None);
}

#[test]
fn a_chorus_plant_grows_branches_and_ends() {
    let mut field = Field::new();
    put(&mut field, SPOT - IVec3::Y, "end_stone");
    put(&mut field, SPOT, "chorus_flower");
    run(&mut field, 2000);
    let (stem, flowers) = (find(&field, "chorus_plant"), find(&field, "chorus_flower"));
    assert!(stem.contains(&SPOT) && stem.len() > 1, "{stem:?}");
    assert!(!flowers.is_empty());
    let size = stem.len() + flowers.len();
    run(&mut field, 500);
    let later = find(&field, "chorus_plant").len() + find(&field, "chorus_flower").len();
    assert_eq!(later, size, "a grown plant still grows");
}

#[test]
fn mycelium_spreads_and_nylium_dies_under_blocks() {
    let mut field = Field::new();
    for pos in cells().filter(|pos| pos.y == 0) {
        put(&mut field, pos, "dirt");
    }
    put(&mut field, SPOT - IVec3::Y, "mycelium");
    run(&mut field, 200);
    assert!(find(&field, "mycelium").len() > 5);

    let mut field = Field::new();
    let (open, covered) = (IVec3::new(4, 0, 4), IVec3::new(8, 0, 8));
    put(&mut field, open, "crimson_nylium");
    put(&mut field, covered, "crimson_nylium");
    put(&mut field, covered + IVec3::Y, "stone");
    run(&mut field, 100);
    assert_eq!(name(&field, open), "crimson_nylium");
    assert_eq!(name(&field, covered), "netherrack");
}

/// Mushrooms spread on any opaque floor in the dark, but in the light only
/// on the blocks they like.
#[test]
fn mushrooms_spread_where_they_can_stand() {
    let after = |floor: &str, light: u8| {
        let mut field = Field::new();
        field.light = light;
        for pos in cells().filter(|pos| pos.y == 0) {
            put(&mut field, pos, floor);
        }
        put(&mut field, SPOT, "brown_mushroom");
        run(&mut field, 1500);
        find(&field, "brown_mushroom").len()
    };
    assert!(after("stone", 7) > 1);
    assert_eq!(after("stone", 15), 1);
    assert!(after("mycelium", 15) > 1);
}

#[test]
fn budding_amethyst_grows_a_cluster_on_every_side() {
    let mut field = Field::new();
    let budding = IVec3::new(8, 8, 8);
    put(&mut field, budding, "budding_amethyst");
    run(&mut field, 2500);
    for (side, face) in [
        (IVec3::NEG_Y, "down"),
        (IVec3::Y, "up"),
        (IVec3::NEG_Z, "north"),
        (IVec3::Z, "south"),
        (IVec3::NEG_X, "west"),
        (IVec3::X, "east"),
    ] {
        assert_eq!(name(&field, budding + side), "amethyst_cluster", "{face}");
        assert_eq!(
            value(&field, budding + side, "minecraft:block_face"),
            StateValue::Str(face)
        );
    }
}

/// Vines spread over a wall and hang down from it, every one of them on a
/// block or under another vine.
#[test]
fn vines_spread_over_a_wall() {
    let mut field = Field::new();
    for y in 4..=9 {
        for z in 3..=12 {
            put(&mut field, IVec3::new(8, y, z), "stone");
        }
    }
    // Bit 2: held by the block to the west.
    let first = IVec3::new(9, 8, 8);
    field.write(
        first,
        state("vine", &[("vine_direction_bits", StateValue::Int(2))]),
    );
    run(&mut field, 600);
    let vines: BTreeSet<[i32; 3]> = find(&field, "vine").iter().map(IVec3::to_array).collect();
    assert!(vines.len() > 5, "{vines:?}");
    assert!(vines.iter().any(|vine| vine[2] != first.z), "{vines:?}");
    for &[x, y, z] in &vines {
        let beside = |dx: i32, dz: i32| name(&field, IVec3::new(x + dx, y, z + dz)) == "stone";
        assert!(
            beside(1, 0)
                || beside(-1, 0)
                || beside(0, 1)
                || beside(0, -1)
                || vines.contains(&[x, y + 1, z]),
            "a vine at {x} {y} {z} holds on to nothing"
        );
    }
}

#[test]
fn bone_meal_spreads_sea_pickles_over_coral() {
    let mut field = Field::new();
    for x in 4..=12 {
        for z in 4..=12 {
            put(&mut field, IVec3::new(x, 0, z), "brain_coral_block");
            put(&mut field, IVec3::new(x, 1, z), "water");
        }
    }
    let pickle = state("sea_pickle", &[("dead_bit", StateValue::Byte(0))]);
    field.write(SPOT, pickle);
    let spread = |field: &Field| find(field, "sea_pickle").len() > 1;
    assert!(feed_until(&mut field, SPOT, spread).is_some());
    assert_eq!(value(&field, SPOT, "cluster_count"), StateValue::Int(3));

    // Off the coral it does not take it.
    let mut field = Field::new();
    field.write(SPOT, pickle);
    assert_eq!(feed_until(&mut field, SPOT, |_| false), None);
}

/// Nothing grows past the top of the world, where every cell reads as air.
#[test]
fn nothing_grows_out_of_the_world() {
    let top = IVec3::new(8, crate::world::Chunk::STORAGE.end - 1, 8);
    for plant in [
        "cactus",
        "bamboo_sapling",
        "twisting_vines",
        "birch_sapling",
    ] {
        let mut field = Field::new();
        put(&mut field, top, plant);
        tick_until(&mut field, top, |_| false);
        assert_eq!(name(&field, top), plant);
        assert_eq!(name(&field, top + IVec3::Y), "air", "{plant}");
    }
}
