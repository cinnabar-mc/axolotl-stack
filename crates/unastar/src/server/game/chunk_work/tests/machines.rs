//! Machines whose parts meet in one chunk and tick, against the BDS 1.26.51
//! recordings `technical/order_ticks.json`, `order_rest.json` and `hoppers.json`.
//! The scenes are those of `tools/bds-sweep/technical/scenarios/`.

use super::*;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use crate::server::game::redstone::Redstone;
use crate::server::game::{containers, utility, world_stack};

const ORIGIN: IVec3 = IVec3::new(6, 70, 6);
pub(super) type Offset = [i32; 3];

pub(super) fn cases(file: &str) -> serde_json::Map<String, Value> {
    let path = format!(
        "{}/../unastar-data/data/measured/technical/{file}.json",
        env!("CARGO_MANIFEST_DIR"),
    );
    let recorded: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    recorded["cases"].as_object().unwrap().clone()
}

pub(super) struct Scene(Harness);

impl Scene {
    pub(super) fn new(seed: u64) -> Self {
        let mut h = Harness::new();
        h.world().insert_resource(ChunkOrder::seeded(seed));
        Self(h)
    }

    fn set(&mut self, at: Offset, name: &str, facing: Option<i32>) {
        let entry = BlockRegistry::vanilla()
            .get_by_name(&format!("minecraft:{name}"))
            .unwrap();
        let state = match facing {
            Some(facing) => entry
                .with_state_value(
                    entry.default_state_id,
                    "facing_direction",
                    StateValue::Int(facing),
                )
                .unwrap(),
            None => entry.default_state_id,
        };
        set_block(self.0.world(), ORIGIN + IVec3::from_array(at), state, false);
    }

    fn fill(&mut self, from: Offset, to: Offset, name: &str) {
        for x in from[0]..=to[0] {
            for y in from[1]..=to[1] {
                for z in from[2]..=to[2] {
                    self.set([x, y, z], name, None);
                }
            }
        }
    }

    fn put(&mut self, at: Offset, item: &str, count: u8) {
        let world = self.0.world();
        let stack = world_stack(world, &format!("minecraft:{item}"), count).unwrap();
        let at = ORIGIN + IVec3::from_array(at);
        assert!(containers::command_set_container_slot(world, at, 0, stack));
    }

    /// How many items the container at `at` holds; `None` without one.
    fn items(&mut self, at: Offset) -> Option<u64> {
        let at = ORIGIN + IVec3::from_array(at);
        let slots = containers::command_container_slots(self.0.world(), at)?;
        Some(slots.iter().map(|stack| u64::from(stack.count)).sum())
    }

    /// The block's name, with the depth of a liquid.
    fn block(&mut self, at: Offset) -> String {
        let world = self.0.world();
        let state = world.block_at(ORIGIN + IVec3::from_array(at)).unwrap();
        let entry = world.registry().get_by_runtime_id(state).unwrap();
        let name = entry.string_id.strip_prefix("minecraft:").unwrap();
        match entry.state_value(state, "liquid_depth") {
            Some(StateValue::Int(depth)) => format!("{name}[liquid_depth={depth}]"),
            _ => name.to_owned(),
        }
    }

    pub(super) fn player(&mut self, name: &str) -> Entity {
        self.0.player(name, false)
    }

    pub(super) fn world(&mut self) -> &mut World {
        self.0.world()
    }

    /// What a server tick does with blocks before the entities.
    pub(super) fn do_blocks(&mut self) {
        let world = self.0.world();
        containers::begin_tick(world);
        utility::begin_tick(world);
        tick_chunks(world);
    }

    /// What it does with them after the entities.
    pub(super) fn decide(&mut self) {
        redstone::decide(self.0.world());
    }

    pub(super) fn tick(&mut self) {
        self.do_blocks();
        self.decide();
    }

    /// A tick of the whole server.
    pub(super) fn server_tick(&mut self) {
        self.0.server.tick();
    }

    /// Let the scene come to rest, up to a tick 0 on the recording's phase: there the
    /// circuit decides at the end of the odd ticks.
    pub(super) fn settle(&mut self) {
        for _ in 0..30 {
            self.tick();
        }
        if self
            .0
            .world()
            .resource::<Redstone>()
            .ticks()
            .is_multiple_of(2)
        {
            self.tick();
        }
    }
}

/// Still water due in the very tick a piston leaves the cell beside it, or TNT there is
/// lit, finds the cell full: waits end before the block actors move and before the
/// circuit's work is done.
#[test]
fn waits_end_before_pistons_and_the_circuit_as_on_bds() {
    let cases = cases("order_ticks");
    assert_eq!(cases.len(), 36);
    for (name, case) in &cases {
        let mut parts = name.split('_');
        assert_eq!(parts.next(), Some("water"));
        let piston = parts.next() == Some("piston");
        let mut number = |prefix: &str| -> u64 {
            let part = parts.next().unwrap();
            part.strip_prefix(prefix).unwrap().parse().unwrap()
        };
        let (input, wake) = (number("input"), number("wake"));
        let mut scene = Scene::new(1);
        scene.fill([-1, -1, -1], [5, 1, 1], "glass");
        scene.set([1, 0, 0], "stone", None);
        scene.set([0, 0, 0], "water", None);
        if piston {
            scene.set([3, 0, 0], "sticky_piston", Some(5));
            scene.set([2, 0, 0], "air", None);
            scene.set([4, 0, 0], "redstone_block", None);
        } else {
            scene.set([1, 0, 0], "tnt", None);
        }
        scene.settle();
        let watched: &[(&str, Offset)] = if piston {
            &[("cell", [1, 0, 0]), ("arm", [2, 0, 0])]
        } else {
            &[("cell", [1, 0, 0])]
        };
        let mut last = vec![String::new(); watched.len()];
        let mut ours = Vec::new();
        for tick in 0..30 {
            if tick == input && piston {
                scene.set([4, 0, 0], "glass", None);
            } else if tick == input {
                scene.set([1, 1, 0], "redstone_block", None);
            }
            if tick == wake {
                scene.set([0, 1, 0], "stone", None);
            }
            for ((what, at), last) in watched.iter().zip(&mut last) {
                let now = scene.block(*at);
                if now != *last {
                    ours.push((tick, (*what).to_owned(), now.clone()));
                    *last = now;
                }
            }
            scene.tick();
        }
        let bds: Vec<(u64, String, String)> = (case["rows"].as_array().unwrap().iter())
            .map(|row| {
                let text = |at: usize| row[at].as_str().unwrap().to_owned();
                (row[0].as_u64().unwrap(), text(1), text(2))
            })
            .collect();
        assert_eq!(ours, bds, "{name}");
    }
}

/// A chest over a hopper gets an item about the tick in which a piston carries the
/// chest off. In the one tick in which both are due either may come first.
#[test]
fn pistons_and_hoppers_share_one_random_order_as_on_bds() {
    /// The hopper had the item, of so many runs.
    fn share(of: &[bool]) -> f64 {
        of.iter().filter(|had| **had).count() as f64 / of.len() as f64
    }
    let cases = cases("order_rest");
    for item in 19..=24 {
        let runs: Vec<bool> = cases
            .iter()
            .filter(|(name, _)| name.starts_with(&format!("shared, item {item},")))
            .flat_map(|(_, case)| {
                let rows = |rows: &Value| -> bool {
                    let rows = rows.as_array().into_iter().flatten();
                    let mut hopper = rows.filter(|row| row[1] == "in hopper");
                    hopper.any(|row| row[2].as_array().is_some_and(|held| !held.is_empty()))
                };
                let both = rows(&case["rows"]);
                match case.get("only") {
                    Some(only) => (0..2).map(|run| both || rows(&only[run])).collect(),
                    None => vec![both; 2],
                }
            })
            .collect();
        assert_eq!(runs.len(), 32);
        let ours: Vec<bool> = (0..64)
            .map(|seed| {
                let mut scene = Scene::new(seed);
                scene.set([0, 0, 0], "hopper", Some(0));
                scene.set([0, 1, 0], "chest", None);
                scene.set([-1, 1, 0], "piston", Some(4));
                scene.settle();
                for tick in 0..30 {
                    if tick == 20 {
                        scene.set([-1, 2, 0], "redstone_block", None);
                    }
                    if tick == item && scene.block([0, 1, 0]) == "chest" {
                        scene.put([0, 1, 0], "stone", 1);
                    }
                    scene.tick();
                }
                assert_eq!(scene.block([1, 1, 0]), "chest", "it was carried off");
                let held = scene.items([0, 0, 0]).unwrap();
                let left = scene.items([1, 1, 0]).unwrap();
                assert_eq!(held + left, u64::from(item < 24), "none lost, none doubled");
                held == 1
            })
            .collect();
        let (bds, ours) = (share(&runs), share(&ours));
        if bds == 0.0 || bds == 1.0 {
            assert_eq!(ours, bds, "item {item}");
        } else {
            assert!(
                (0.25..0.75).contains(&ours),
                "item {item}: {ours}, BDS {bds}"
            );
        }
    }
}

/// Hoppers act on every second tick, all on the same phase, and wait 8 ticks after a
/// move.
#[test]
fn hoppers_keep_the_clock_of_bds() {
    let cases = cases("hoppers");
    type Build = fn(&mut Scene);
    let through: Build = |scene| {
        scene.set([0, 0, 0], "chest", None);
        scene.set([0, 1, 0], "hopper", Some(0));
        scene.set([0, 2, 0], "chest", None);
    };
    let row: Build = |scene| {
        for x in 0..4 {
            scene.set([x, 0, 0], "hopper", Some(5));
        }
        scene.set([4, 0, 0], "chest", None);
    };
    let facing: Build = |scene| {
        scene.set([0, 0, 0], "hopper", Some(5));
        scene.set([1, 0, 0], "hopper", Some(4));
    };
    let pipe: &[(&str, Offset)] = &[
        ("in above", [0, 2, 0]),
        ("in hopper", [0, 1, 0]),
        ("in below", [0, 0, 0]),
    ];
    let line: &[(&str, Offset)] = &[
        ("in a", [0, 0, 0]),
        ("in b", [1, 0, 0]),
        ("in c", [2, 0, 0]),
        ("in d", [3, 0, 0]),
        ("in end", [4, 0, 0]),
    ];
    for (name, build, watched, (when, at, count)) in [
        ("through, phase 0", through, pipe, (4, [0, 2, 0], 5)),
        ("through, phase 1", through, pipe, (5, [0, 2, 0], 5)),
        ("row towards east", row, line, (4, [0, 0, 0], 3)),
        (
            "two that face each other",
            facing,
            &line[..2],
            (4, [0, 0, 0], 1),
        ),
    ] {
        let mut scene = Scene::new(2);
        build(&mut scene);
        scene.settle();
        let mut last = vec![u64::MAX; watched.len()];
        let mut ours = Vec::new();
        for tick in 0..60 {
            if tick == when {
                scene.put(at, "stone", count);
            }
            for ((what, at), last) in watched.iter().zip(&mut last) {
                let now = scene.items(*at).unwrap();
                if now != *last {
                    ours.push((tick, (*what).to_owned(), now));
                    *last = now;
                }
            }
            scene.tick();
        }
        // Only the numbers: `["stone*5"]` is five.
        let held = |stacks: &Value| -> u64 {
            let stacks = stacks.as_array().unwrap().iter();
            stacks
                .filter_map(|stack| stack.as_str()?.split_once('*')?.1.parse::<u64>().ok())
                .sum()
        };
        let bds: Vec<(u64, String, u64)> = (cases[name]["rows"].as_array().unwrap().iter())
            .map(|row| {
                let what = row[1].as_str().unwrap().to_owned();
                (row[0].as_u64().unwrap(), what, held(&row[2]))
            })
            .collect();
        assert_eq!(ours, bds, "{name}");
    }
}

/// A hopper puts disc 11 into a jukebox and the one below gets it 1,442 ticks later;
/// a comparator beside reads it for as long.
#[test]
fn a_hopper_takes_a_disc_when_it_ended_as_on_bds() {
    let cases = cases("order_rest");
    let recorded: Vec<[u64; 2]> = (cases.iter())
        .filter(|(name, _)| name.starts_with("jukebox"))
        .map(|(_, case)| {
            let rows = case["rows"].as_array().unwrap();
            let discs = |what: &str, held: usize| {
                (rows.iter().rev())
                    .find(|row| {
                        row[1] == what && row[2].as_array().is_some_and(|d| d.len() == held)
                    })
                    .and_then(|row| row[0].as_u64())
                    .unwrap()
            };
            let reads: Vec<u64> = (rows.iter())
                .filter(|row| row[1] == "comparator")
                .map(|row| row[0].as_u64().unwrap())
                .collect();
            // From when the hopper above is empty again.
            [
                discs("in hopper", 1) - discs("in above", 0),
                reads[2] - reads[1],
            ]
        })
        .collect();
    assert!(recorded.len() >= 8);
    assert!(recorded.iter().all(|times| *times == [1442, 1442]));

    let mut scene = Scene::new(1);
    scene.set([0, 0, 0], "hopper", Some(0));
    scene.set([0, 1, 0], "jukebox", None);
    scene.set([0, 2, 0], "hopper", Some(0));
    let jukebox = ORIGIN + IVec3::Y;
    for _ in 0..20 {
        scene.server_tick();
    }
    scene.put([0, 2, 0], "music_disc_11", 1);
    let read = |scene: &mut Scene| {
        crate::server::game::jukebox::comparator_signal(scene.world(), jukebox).unwrap()
    };
    let (mut went_in, mut came_out) = (None, None);
    for tick in 0..1_500u64 {
        scene.server_tick();
        let discs = scene.items([0, 0, 0]).unwrap() + scene.items([0, 2, 0]).unwrap();
        let inside = read(&mut scene);
        assert_eq!(
            discs + u64::from(inside == 11),
            1,
            "none lost, none doubled"
        );
        if inside == 11 {
            went_in.get_or_insert(tick);
        } else if went_in.is_some() {
            came_out.get_or_insert(tick);
        }
    }
    assert_eq!(scene.items([0, 0, 0]), Some(1));
    assert_eq!(came_out.unwrap() - went_in.unwrap(), 1442);
}
