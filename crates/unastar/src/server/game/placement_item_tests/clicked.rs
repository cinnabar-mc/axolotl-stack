//! Every item `/give` knows that places a block, clicked in 17 ways on stone:
//! the blocks our server puts there are the ones BDS 1.26.51 put there.
//!
//! `block_clicks.json` (`tools/bds-sweep/technical.py run placing`) holds what
//! a survival player's clicks changed on BDS: on a floor and under a ceiling
//! with four yaws and two steep pitches, and on the four sides of a wall.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::*;

/// How ours answers otherwise than BDS, and for which items; their rows name the
/// same gap.
/// An item that answers like BDS must leave the list.
const DIFFERS: &[(&str, &[&str])] = &[
    (
        "is placed by a survival player; BDS refuses it",
        &["allow", "border_block", "deny"],
    ),
    (
        "a steep look turns it up or down from two blocks away; on BDS not",
        &[
            "barrel",
            "dispenser",
            "dropper",
            "observer",
            "piston",
            "sticky_piston",
        ],
    ),
    (
        "goes onto a wall or under a block over air; BDS wants a block below",
        &[
            "black_candle",
            "blue_candle",
            "brain_coral_block",
            "brown_candle",
            "bubble_coral_block",
            "candle",
            "conduit",
            "cyan_candle",
            "dead_brain_coral_block",
            "dead_bubble_coral_block",
            "dead_fire_coral_block",
            "dead_horn_coral_block",
            "dead_tube_coral_block",
            "fire_coral_block",
            "gray_candle",
            "green_candle",
            "horn_coral_block",
            "light_blue_candle",
            "light_gray_candle",
            "lime_candle",
            "magenta_candle",
            "orange_candle",
            "pink_candle",
            "purple_candle",
            "red_candle",
            "tube_coral_block",
            "turtle_egg",
            "white_candle",
            "yellow_candle",
        ],
    ),
    (
        "turns its axis with the clicked face; BDS leaves it at y",
        &[
            "chiseled_quartz_block",
            "purpur_block",
            "quartz_block",
            "smooth_quartz",
        ],
    ),
    (
        "keeps signal 0; BDS sets it from the sky at once",
        &["daylight_detector"],
    ),
    ("always faces down; on BDS it faces the player", &["jigsaw"]),
    (
        "is refused on a wall over air; BDS places it, and it falls",
        &["scaffolding"],
    ),
    (
        "is placed on anything; BDS wants clay or moss, or dirt and the like in water",
        &["small_dripleaf_block"],
    ),
    (
        "is placed over air and falls; BDS refuses it there",
        &["snow_layer"],
    ),
    (
        "stays inactive; on BDS a player beside it wakes it",
        &["vault"],
    ),
];

/// States BDS draws at random, `any` in the fixture.
const RANDOM: &[&str] = &[
    "growing_plant_age",
    "twisting_vines_age",
    "weeping_vines_age",
];

#[derive(Deserialize)]
struct Measured {
    /// Per item the index of what its clicks gave.
    placing: BTreeMap<String, usize>,
    placing_classes: Vec<BTreeMap<String, Answer>>,
}

/// What one click changed: the blocks by their offset from the cell at the
/// clicked face, the actors that came, and how many of the stack it took where
/// that is not one for a change and none for no change. `{}` is the item's name.
#[derive(Deserialize)]
struct Answer {
    used: Option<u8>,
    #[serde(default)]
    actors: Vec<String>,
    #[serde(flatten)]
    blocks: BTreeMap<String, String>,
}

/// The clicks of `technical/scenarios/placing.js`: the clicked block, its
/// face, the yaw, the pitch, and how high on a side face.
const TRIES: &[(&str, [i32; 3], u8, f32, f32, f64)] = &[
    ("floor 0", [0, -1, 2], 1, 0.0, 45.0, 1.0),
    ("floor 90", [0, -1, 2], 1, 90.0, 45.0, 1.0),
    ("floor 180", [0, -1, 2], 1, 180.0, 45.0, 1.0),
    ("floor 270", [0, -1, 2], 1, -90.0, 45.0, 1.0),
    ("floor down", [0, -1, 2], 1, 0.0, 85.0, 1.0),
    ("floor up", [0, -1, 2], 1, 0.0, -85.0, 1.0),
    ("wall south", [0, 1, -3], 3, 180.0, 0.0, 0.5),
    ("wall south low", [0, 1, -3], 3, 180.0, 0.0, 0.25),
    ("wall south high", [0, 1, -3], 3, 180.0, 0.0, 0.75),
    ("wall west", [3, 1, 0], 4, -90.0, 0.0, 0.5),
    ("wall north", [0, 1, 4], 2, 0.0, 0.0, 0.5),
    ("wall east", [-3, 1, 0], 5, 90.0, 0.0, 0.5),
    ("ceiling 0", [2, 3, 2], 0, 0.0, -45.0, 0.0),
    ("ceiling 90", [2, 3, 2], 0, 90.0, -45.0, 0.0),
    ("ceiling 180", [2, 3, 2], 0, 180.0, -45.0, 0.0),
    ("ceiling 270", [2, 3, 2], 0, -90.0, -45.0, 0.0),
    ("ceiling up", [2, 3, 2], 0, 0.0, -85.0, 0.0),
];

fn face(face: u8) -> IVec3 {
    super::super::placement::face_offset(face).expect("a face")
}

fn click(name: &str) -> Click {
    let &(name, clicked, side, yaw, pitch, height) = TRIES
        .iter()
        .find(|entry| entry.0 == name)
        .unwrap_or_else(|| panic!("no click `{name}`"));
    let clicked = IVec3::from_array(clicked);
    let stone = entry("minecraft:stone").default_state_id;
    let cell = clicked + face(side);
    let mut setup = vec![(clicked, stone)];
    // The stone floor, where a block placed on it could reach.
    if side == 1 {
        setup.extend(around(cell).filter(|at| at.y == -1).map(|at| (at, stone)));
    }
    let middle = DVec3::splat(0.5) + face(side).as_dvec3() / 2.0;
    Click {
        name: name.to_owned(),
        setup,
        spot: Spot {
            feet: DVec3::new(0.5, 0.0, 0.5),
            yaw,
            pitch,
            clicked,
            face: side,
            at: middle.with_y(height),
        },
        count: 1,
        used: false,
        want: Want::Blocks(Vec::new()),
        unmeasured: &[],
    }
}

/// The cells the sweep read: one block around the placed one.
fn around(cell: IVec3) -> impl Iterator<Item = IVec3> {
    (-1..=1).flat_map(move |x| {
        (-1..=1).flat_map(move |y| (-1..=1).map(move |z| cell + IVec3::new(x, y, z)))
    })
}

/// `state` as the fixture writes it: `name[state=value,...]`, sorted, without
/// the `minecraft:` prefixes.
pub(super) fn written(state: u32) -> String {
    let block = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
    let mut states: Vec<String> = block
        .data
        .properties
        .iter()
        .map(|property| {
            let name = bare(property.name);
            let value = match block.state_value(state, property.name).unwrap() {
                _ if RANDOM.contains(&name) => "any".to_owned(),
                StateValue::Byte(value) => (value != 0).to_string(),
                StateValue::Int(value) => value.to_string(),
                StateValue::Str(value) => value.to_owned(),
            };
            format!("{name}={value}")
        })
        .collect();
    states.sort();
    let name = bare(&block.string_id);
    if states.is_empty() {
        name.to_owned()
    } else {
        format!("{name}[{}]", states.join(","))
    }
}

impl Arena {
    /// What differs from BDS after one click in survival.
    fn answers(&mut self, item: &str, name: &str, bds: &Answer) -> Option<String> {
        let mut click = click(name);
        click.count = items::get(item).unwrap().max_stack_size.min(2);
        let cell = click.spot.clicked + face(click.spot.face);
        let left = self.act(item, &click, false);
        let world = self.0.world();
        let mut ours = BTreeMap::new();
        for at in around(cell) {
            let before = click.setup.iter().find(|(set, _)| *set == at);
            let before = before.map_or_else(|| floor(at.y), |&(_, block)| block);
            let now = world.block_at(ORIGIN + at).unwrap();
            if now != before {
                let offset = at - cell;
                let key = format!("{} {} {}", offset.x, offset.y, offset.z);
                let mut block = written(now);
                // Out of water a live coral block dies after a random time; the
                // table has them alive.
                if block.ends_with("_coral_block")
                    && let Some(live) = block.strip_prefix("dead_")
                    && live == bare(item)
                {
                    block = live.to_owned();
                }
                ours.insert(key, block);
            }
        }
        let falling = world.query::<&FallingBlock>().iter(world).count();
        let actors = vec!["minecraft:falling_block".to_owned(); falling];
        let changed = !ours.is_empty() || !actors.is_empty();
        let used = click.count - left;

        let bds_changed = !bds.blocks.is_empty() || !bds.actors.is_empty();
        let bds_used = bds.used.unwrap_or(u8::from(bds_changed));
        let bds_blocks: BTreeMap<String, String> = bds
            .blocks
            .iter()
            .map(|(at, block)| (at.clone(), block.replace("{}", bare(item))))
            .collect();
        (ours != bds_blocks || actors != bds.actors || used != bds_used || changed != bds_changed)
            .then(|| {
                format!(
                    "{} {name}: {ours:?} {actors:?}, {used} used; BDS {bds_blocks:?} {:?}, \
                     {bds_used} used",
                    bare(item),
                    bds.actors
                )
            })
    }
}

#[test]
fn every_block_item_clicked_on_stone_places_what_bds_places() {
    let bds: Measured =
        serde_json::from_value(test_data("../unastar-data/data/measured/block_clicks.json"))
            .unwrap();
    // Every placer a player can hold is in the table.
    let missing: Vec<&str> = held_placers()
        .into_iter()
        .filter(|item| !bds.placing.contains_key(*item))
        .collect();
    assert!(missing.is_empty(), "not clicked on BDS: {missing:?}");

    let items: Vec<(&String, &usize)> = bds.placing.iter().collect();
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(6));
    let mut answers: Vec<(&str, Vec<String>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|worker| {
                let (items, classes) = (&items, &bds.placing_classes);
                std::thread::Builder::new()
                    .stack_size(64 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let mut arena = Arena::new();
                        items
                            .iter()
                            .skip(worker)
                            .step_by(workers)
                            .map(|&(item, &class)| {
                                assert_eq!(classes[class].len(), TRIES.len(), "{item}");
                                let differ = classes[class]
                                    .iter()
                                    .filter_map(|(name, bds)| arena.answers(item, name, bds))
                                    .collect();
                                (item.as_str(), differ)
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
    let known = |item: &str| DIFFERS.iter().any(|(_, items)| items.contains(&bare(item)));
    let wrong: Vec<&str> = answers
        .iter()
        .filter(|(item, _)| !known(item))
        .flat_map(|(_, differ)| differ.iter().map(String::as_str))
        .collect();
    assert!(
        wrong.is_empty(),
        "{} clicks differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    let mended: Vec<&str> = answers
        .iter()
        .filter(|(item, differ)| known(item) && differ.is_empty())
        .map(|(item, _)| *item)
        .collect();
    assert!(
        mended.is_empty(),
        "{mended:?} answer like BDS now: take them out of DIFFERS and update their parity rows"
    );
}
