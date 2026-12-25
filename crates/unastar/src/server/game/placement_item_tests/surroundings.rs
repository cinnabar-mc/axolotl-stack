//! Block items on, under, in and beside other blocks: what a survival player's
//! click changes is what it changed on BDS 1.26.51.
//!
//! `block_surroundings.json` (`tools/bds-sweep/technical.py run situations`)
//! holds the clicks: `holders` on top of 52 blocks and in water, `hangers`
//! under and beside 40, `dark` on six soils in eight lights, and `scenes`,
//! each with the blocks it is set in. The player stands at the arena's origin
//! and looks along +z.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Map;

use super::clicked::written;
use super::*;
use crate::entity::components::PlayerState;
use crate::entity::systems::LayeredBlocks as _;

/// How ours answers otherwise than BDS, by the name of a trial or, with a `*`
/// at the end, the start of several. An entry that no trial needs any more must
/// leave the list.
const DIFFERS: &[(&str, &[&str])] = &[
    (
        "needs more of the clicked face on BDS to be placed than to stay: ours asks only whether it would stay",
        &[
            "turtle_egg on *",
            "lever on *",
            "wooden_door on *",
            "snow_layer on *",
            "candle on *",
            "glow_lichen on *",
            "sculk_vein on *",
            "resin_clump on *",
            "twisting_vines on *",
            "pointed_dripstone on *",
            "sulfur_spike on *",
            "scaffolding on *",
            "sweet_berries on pale_moss_block",
            "big_dripleaf on pale_moss_block",
            "lever under *",
            "lever beside *",
            "bell under *",
            "bell beside *",
            "oak_hanging_sign beside *",
            "glow_lichen under *",
            "glow_lichen beside *",
            "sculk_vein under *",
            "sculk_vein beside *",
            "resin_clump under *",
            "resin_clump beside *",
            "vine beside *",
            "glow_berries under *",
            "pale_hanging_moss under *",
            "amethyst_cluster under *",
            "amethyst_cluster beside *",
            "pointed_dripstone under *",
            "sulfur_spike under *",
            "weeping_vines under *",
            "shelf_mushroom beside *",
        ],
    ),
    (
        "is placed on anything; BDS wants clay or moss, or dirt and the like in water",
        &[
            "small_dripleaf_block on *",
            "small_dripleaf_block in water on *",
        ],
    ),
    (
        "is refused under and beside a block over air; BDS places it, and it falls",
        &["scaffolding under *", "scaffolding beside *"],
    ),
    (
        "grows on stripped jungle logs too",
        &["cocoa_beans beside stripped_jungle_log"],
    ),
    (
        "goes on top of hanging roots and structure voids, and takes the place of leaf litter, resin clumps and sculk veins",
        &[
            "cobblestone clicked on hanging_roots",
            "cobblestone clicked on structure_void",
            "cobblestone clicked on leaf_litter",
            "cobblestone clicked on resin_clump",
            "cobblestone clicked on sculk_vein",
            "oak_fence clicked on hanging_roots",
            "oak_fence clicked on structure_void",
            "oak_fence clicked on leaf_litter",
            "oak_fence clicked on resin_clump",
            "oak_fence clicked on sculk_vein",
        ],
    ),
    (
        "clicked under a block goes to a wall beside it or onto the floor",
        &[
            "torch under a block beside a wall east",
            "torch under a block beside walls east and west",
            "torch under a block beside a floor",
            "redstone_torch under a block beside a wall east",
            "redstone_torch under a block beside walls east and west",
            "redstone_torch under a block beside a floor",
            "soul_torch under a block beside a wall east",
            "soul_torch under a block beside walls east and west",
            "soul_torch under a block beside a floor",
            "copper_torch under a block beside a wall east",
            "copper_torch under a block beside walls east and west",
            "copper_torch under a block beside a floor",
        ],
    ),
    (
        "faces up and down by the pitch; on BDS by how near and how high it stands",
        &[
            "piston at *",
            "dispenser at *",
            "barrel at *",
            "observer at *",
        ],
    ),
    ("always faces down; on BDS the player", &["jigsaw at *"]),
    (
        "stands while there is a floor, whatever the pitch",
        &[
            "pointed_dripstone between floor and ceiling, clicking a wall, pitch -60",
            "pointed_dripstone between floor and ceiling, clicking a wall, pitch -1",
            "sulfur_spike between floor and ceiling, clicking a wall, pitch -60",
            "sulfur_spike between floor and ceiling, clicking a wall, pitch -1",
        ],
    ),
];

type States = Map<String, Value>;

#[derive(Deserialize)]
struct Measured {
    /// The blocks clicked, by the name the lists below use.
    supports: BTreeMap<String, (String, States)>,
    scenes: BTreeMap<String, Scene>,
    holders: BTreeMap<String, Vec<Answers>>,
    hangers: BTreeMap<String, Vec<Answers>>,
    dark: BTreeMap<String, Vec<Answers>>,
    /// By `ITEM, pitch PITCH`: which way it faces, and the cells where it does.
    facing: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

#[derive(Deserialize)]
struct Answers {
    gives: Changes,
    /// `on NAME`, `in water on NAME`, `under NAME`, `beside NAME`, and in the
    /// dark `on NAME, light LEVEL`.
    #[serde(rename = "where")]
    places: Vec<String>,
}

#[derive(Deserialize)]
struct Scene {
    item: String,
    set: Vec<(i32, i32, i32, String, States)>,
    on: [i32; 3],
    #[serde(default)]
    face: u8,
    #[serde(default)]
    yaw: f32,
    #[serde(default)]
    pitch: f32,
    /// The clicked point in thousandths, else the middle of the face.
    point: Option<[f64; 3]>,
    #[serde(default)]
    sneak: bool,
    gives: Changes,
}

/// The blocks that changed, by cell, and what else came of a click.
#[derive(Clone, Deserialize)]
struct Changes {
    used: Option<u8>,
    #[serde(default)]
    actors: Vec<String>,
    #[serde(flatten)]
    blocks: BTreeMap<String, String>,
}

struct Trial {
    name: String,
    item: String,
    click: Click,
    sneak: bool,
    gives: Changes,
}

/// Where the sweep built and looked.
fn cells() -> impl Iterator<Item = IVec3> {
    (-3..=3).flat_map(|x| (-1..=4).flat_map(move |y| (0..=6).map(move |z| IVec3::new(x, y, z))))
}

fn block(name: &str, states: &States) -> u32 {
    let name = full(name);
    let from = super::super::placement::unclicked_state(BlockRegistry::vanilla(), entry(&name));
    overlay(from, &Value::Object(states.clone()))
}

/// Liquids on their way are no answer (`FLOWS` of `situations.js`).
fn flows(block: &str) -> bool {
    matches!(
        block.split('[').next(),
        Some("air" | "water" | "flowing_water" | "lava" | "flowing_lava")
    )
}

impl Scene {
    fn trial(&self, name: &str) -> Trial {
        let stone = entry("minecraft:stone").default_state_id;
        let mut setup: Vec<(IVec3, u32)> = cells()
            .filter(|at| at.y == -1)
            .map(|at| (at, stone))
            .collect();
        setup.extend(
            self.set
                .iter()
                .map(|(x, y, z, name, states)| (IVec3::new(*x, *y, *z), block(name, states))),
        );
        let out = super::super::placement::face_offset(self.face).expect("a face");
        let middle = DVec3::splat(0.5) + out.as_dvec3() / 2.0;
        Trial {
            name: name.to_owned(),
            item: full(&self.item),
            click: Click {
                name: name.to_owned(),
                setup,
                spot: Spot {
                    feet: DVec3::new(0.5, 0.0, 0.5),
                    yaw: self.yaw,
                    pitch: self.pitch,
                    clicked: IVec3::from_array(self.on),
                    face: self.face,
                    at: self
                        .point
                        .map_or(middle, |point| DVec3::from_array(point) / 1000.0),
                },
                count: items::get(&full(&self.item)).unwrap().max_stack_size.min(2),
                used: false,
                want: Want::Blocks(Vec::new()),
                unmeasured: &[],
            },
            sneak: self.sneak,
            gives: self.gives.clone(),
        }
    }
}

/// The trials the short lists stand for, as `situations.py` builds them.
fn listed(bds: &Measured) -> Vec<Trial> {
    let mut trials = Vec::new();
    for (item, answers) in [&bds.holders, &bds.hangers, &bds.dark]
        .into_iter()
        .flatten()
    {
        for answer in answers {
            for place in &answer.places {
                let (place, light) = match place.split_once(", light ") {
                    Some((place, light)) => (place, Some(light.parse::<u8>().unwrap())),
                    None => (place.as_str(), None),
                };
                let (how, name) = ["in water on ", "on ", "under ", "beside "]
                    .iter()
                    .find_map(|how| Some((*how, place.strip_prefix(how)?)))
                    .unwrap_or_else(|| panic!("{place}"));
                let (on, face, pitch) = match how {
                    "under " => ([0, 2, 3], 0, -30.0),
                    "beside " => ([0, 1, 4], 2, 0.0),
                    _ => ([0, 0, 3], 1, 30.0),
                };
                let (support, states) = &bds.supports[name];
                let none = States::new;
                let mut set = vec![(on[0], on[1], on[2], support.clone(), states.clone())];
                if how == "in water on " {
                    set.push((0, 1, 3, "water".to_owned(), none()));
                }
                if let Some(light) = light {
                    set.extend(lamps(light));
                }
                let suffix = light.map_or(String::new(), |light| format!(", light {light}"));
                trials.push(
                    Scene {
                        item: item.clone(),
                        set,
                        on,
                        face,
                        yaw: 0.0,
                        pitch,
                        point: None,
                        sneak: false,
                        gives: answer.gives.clone(),
                    }
                    .trial(&format!("{item} {place}{suffix}")),
                );
            }
        }
    }
    trials
}

/// A closed stone box around the clicked cell, and what lights it to `level`.
fn lamps(level: u8) -> Vec<(i32, i32, i32, String, States)> {
    let mut set: Vec<_> = (-2..=2)
        .flat_map(|x| (0..=4).flat_map(move |y| (1..=5).map(move |z| (x, y, z))))
        .filter(|&(x, y, z)| x == -2 || x == 2 || y == 4 || z == 1 || z == 5)
        .map(|(x, y, z)| (x, y, z, "stone".to_owned(), States::new()))
        .collect();
    let mut lamp = |x, y, z, name: String| set.push((x, y, z, name, States::new()));
    // The cell over the soil gets one less than the light block over it.
    match level {
        0 => {}
        15 => {
            lamp(0, 1, 4, "glowstone".to_owned());
            lamp(0, 2, 3, "light_block_15".to_owned());
        }
        level => lamp(0, 2, 3, format!("light_block_{}", level + 1)),
    }
    set
}

/// Blocks that can face up and down, set on a stone in cells near and far.
fn facing(bds: &Measured) -> Vec<Trial> {
    let mut trials = Vec::new();
    for (what, ways) in &bds.facing {
        let (item, pitch) = what.split_once(", pitch ").unwrap();
        for (way, cells) in ways {
            for cell in cells {
                let at: Vec<i32> = cell.split(' ').map(|part| part.parse().unwrap()).collect();
                let (x, y, z) = (at[0], at[1], at[2]);
                let set = [("air", y), ("stone", y - 1)]
                    .map(|(block, y)| (x, y, z, block.to_owned(), States::new()));
                trials.push(
                    Scene {
                        item: item.to_owned(),
                        set: set.into(),
                        on: [x, y - 1, z],
                        face: 1,
                        yaw: 0.0,
                        pitch: pitch.parse().unwrap(),
                        point: None,
                        sneak: false,
                        gives: Changes {
                            used: None,
                            actors: Vec::new(),
                            blocks: BTreeMap::from([(cell.clone(), format!("{FACES}{way}"))]),
                        },
                    }
                    .trial(&format!("{item} at {cell}, pitch {pitch}")),
                );
            }
        }
    }
    trials
}

/// Stands for any block of the item that faces this way.
const FACES: &str = "faces ";

impl Arena {
    /// `state` as the sweep wrote it, with ` in water` for a waterlogged block.
    fn seen(&mut self, at: IVec3) -> String {
        let world = self.0.world();
        let block = written(world.block_at(ORIGIN + at).unwrap());
        let water = entry("minecraft:water");
        let wet = world
            .second_layer_at(ORIGIN + at)
            .is_some_and(|layer| (water.min_state_id..=water.max_state_id).contains(&layer));
        if wet { block + " in water" } else { block }
    }

    /// What differs from BDS after one trial.
    fn tries(&mut self, trial: &Trial) -> Option<String> {
        self.clear();
        let world = self.0.world();
        for &(at, block) in &trial.click.setup {
            super::super::blocks::set_block(world, ORIGIN + at, block, false);
        }
        let before: Vec<(IVec3, String)> = cells().map(|at| (at, self.seen(at))).collect();
        let player = self.0.player;
        let mut state = self.0.world().get_mut::<PlayerState>(player).unwrap();
        state.sneaking = trial.sneak;
        let left = self.act(&trial.item, &trial.click, false);
        let mut ours = BTreeMap::new();
        for (at, before) in before {
            let now = self.seen(at);
            if now != before && !(flows(&now) && flows(&before)) {
                ours.insert(format!("{} {} {}", at.x, at.y, at.z), now);
            }
        }
        let world = self.0.world();
        let falling = world.query::<&FallingBlock>().iter(world).count();
        let actors = vec!["minecraft:falling_block".to_owned(); falling];
        let used = trial.click.count - left;

        let bds = &trial.gives;
        let changed = !bds.blocks.is_empty() || !bds.actors.is_empty();
        let bds_used = bds.used.unwrap_or(u8::from(changed));
        let bds_blocks: BTreeMap<String, String> = bds
            .blocks
            .iter()
            .filter(|(_, block)| !flows(block) || block.as_str() == "air")
            // ` of 54`: the slots of a chest, which its block does not show.
            .map(|(at, block)| {
                let block = block.split_once(" of ").map_or(block.as_str(), |(b, _)| b);
                (at.clone(), block.to_owned())
            })
            .collect();
        for (at, want) in &bds_blocks {
            if let Some(way) = want.strip_prefix(FACES)
                && let Some(block) = ours.get_mut(at)
                && block.starts_with(bare(&trial.item))
                && [",", "]"]
                    .iter()
                    .any(|end| block.contains(&format!("facing_direction={way}{end}")))
            {
                block.clone_from(want);
            }
        }
        (ours != bds_blocks || actors != bds.actors || used != bds_used).then(|| {
            format!(
                "{}: {ours:?} {actors:?}, {used} used; BDS {bds_blocks:?} {:?}, {bds_used} used",
                trial.name, bds.actors
            )
        })
    }
}

#[test]
fn block_items_answer_what_is_around_them_like_bds() {
    let bds: Measured = serde_json::from_value(test_data(
        "../unastar-data/data/measured/block_surroundings.json",
    ))
    .unwrap();
    let mut trials: Vec<Trial> = bds
        .scenes
        .iter()
        .map(|(name, scene)| scene.trial(name))
        .collect();
    trials.extend(listed(&bds));
    trials.extend(facing(&bds));
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(6));
    let mut answers: Vec<(&Trial, Option<String>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|worker| {
                let trials = &trials;
                std::thread::Builder::new()
                    .stack_size(64 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let mut arena = Arena::new();
                        trials
                            .iter()
                            .skip(worker)
                            .step_by(workers)
                            .map(|trial| (trial, arena.tries(trial)))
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
    answers.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    let covers = |entry: &str, name: &str| match entry.strip_suffix('*') {
        Some(start) => name.starts_with(start),
        None => name == entry,
    };
    let entries = || DIFFERS.iter().flat_map(|(_, names)| names.iter().copied());
    let wrong: Vec<&str> = answers
        .iter()
        .filter(|(trial, _)| !entries().any(|entry| covers(entry, &trial.name)))
        .filter_map(|(_, differs)| differs.as_deref())
        .collect();
    assert!(
        wrong.is_empty(),
        "{} of {} trials differ:\n{}",
        wrong.len(),
        trials.len(),
        wrong.join("\n")
    );
    let mended: Vec<&str> = entries()
        .filter(|entry| {
            !answers
                .iter()
                .any(|(trial, differs)| differs.is_some() && covers(entry, &trial.name))
        })
        .collect();
    assert!(
        mended.is_empty(),
        "{mended:?} answer like BDS now: take them out of DIFFERS"
    );
}
