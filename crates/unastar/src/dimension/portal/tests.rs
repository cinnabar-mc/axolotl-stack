//! Portals against what BDS 1.26.51 does
//! (`docs/research/dimensions-bds-1.26.51.md`, Q4 to Q6).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    EnumsPlayerActionType, EnumsPlayerPositionModeComponentPositionMode as PositionMode,
};
use jolyne::valentine::{McpePacketData, PlayerActionPacket};

use super::contact::{COOLDOWN, WAIT};
use super::link::{Exit, Passage, come_out};
use super::records::{Portal, PortalRecords};
use super::*;
use crate::dimension::tests::{Joined, inbound, join, server, succeed};
use crate::dimension::travel::exchange::Arriving;
use crate::dimension::{ActorRef, DimensionRules, OnlinePlayers, within};
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{ItemEntityStack, Position};
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::riding::{Boarding, Leave, dismount, mount};
use crate::server::game::blocks::block_at;
use crate::server::{GameServer, ServerConfig};
use crate::storage::level::records::StoredPortals;
use crate::world::ecs::ChunkLoadConfig;
use crate::world::{OtherDimensionConfig, WorldConfig};

use super::Dimension::{Nether, Overworld, TheEnd};

// ── Frames ──────────────────────────────────────────────────────────────

/// Blocks in the air.
#[derive(Default)]
struct Cells {
    blocks: HashMap<IVec3, u32>,
    reads: std::cell::Cell<usize>,
}

impl BlockSource for Cells {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        self.reads.set(self.reads.get() + 1);
        let air = *crate::world::chunk::blocks::AIR;
        Some(self.blocks.get(&pos).copied().unwrap_or(air))
    }

    fn registry(&self) -> &BlockRegistry {
        BlockRegistry::vanilla()
    }
}

fn block(name: &str) -> u32 {
    BlockRegistry::vanilla()
        .default_state_id_by_name(&format!("minecraft:{name}"))
        .unwrap()
}

/// The blocks of an obsidian frame around `width` by `height` cells from
/// `corner`, with its corners.
fn ring(corner: IVec3, axis: Axis, width: i32, height: i32) -> Vec<IVec3> {
    (-1..=width)
        .flat_map(|along| (-1..=height).map(move |up| (along, up)))
        .filter(|&(along, up)| along < 0 || up < 0 || along == width || up == height)
        .map(|(along, up)| corner + axis.along() * along + IVec3::Y * up)
        .collect()
}

impl Cells {
    fn framed(axis: Axis, width: i32, height: i32) -> Self {
        let mut cells = Self::default();
        for pos in ring(IVec3::ZERO, axis, width, height) {
            cells.blocks.insert(pos, block("obsidian"));
        }
        cells
    }

    fn lights(&self, fire: IVec3, axis: Axis) -> bool {
        matches!(frame::search(self, fire, axis), Search::Found(_))
    }
}

/// The frames of Q5's table.
#[test]
fn frames_light_as_on_bds() {
    for axis in [Axis::X, Axis::Z] {
        for (width, height, lights) in [
            (2, 3, true),
            (3, 3, true),
            (4, 5, true),
            (2, 21, true),
            (21, 3, true),
            (21, 21, true),
            (1, 3, false),
            (2, 2, false),
            (3, 2, false),
            (22, 3, false),
            (2, 22, false),
            (22, 22, false),
        ] {
            let cells = Cells::framed(axis, width, height);
            // In the first cell, in the last of the bottom row and in the middle.
            for (along, up) in [(0, 0), (width - 1, 0), (width / 2, height / 2)] {
                let fire = axis.along() * along + IVec3::Y * up;
                assert_eq!(
                    cells.lights(fire, axis),
                    lights,
                    "{axis:?} {width}x{height}, fire at {along}, {up}"
                );
            }
            let other = if axis == Axis::X { Axis::Z } else { Axis::X };
            assert!(!cells.lights(IVec3::ZERO, other), "the frame's axis only");
        }
    }
}

#[test]
fn what_spoils_a_frame_and_what_does_not() {
    let corner = IVec3::NEG_ONE.with_z(0);
    let (side, top) = (IVec3::new(-1, 1, 0), IVec3::new(1, 3, 0));
    let inside = IVec3::new(1, 1, 0);
    for (at, name, lights) in [
        (corner, "air", true),
        (corner, "crying_obsidian", true),
        (side, "air", false),
        (side, "crying_obsidian", false),
        (top, "stone", false),
        (inside, "torch", false),
        (inside, "stone", false),
        (inside, "water", false),
        (inside, "fire", true),
    ] {
        let mut cells = Cells::framed(Axis::X, 2, 3);
        cells.blocks.insert(at, block(name));
        assert_eq!(cells.lights(IVec3::ZERO, Axis::X), lights, "{name} at {at}");
    }
}

/// However much obsidian and air there is, a fire makes the server read only
/// so many blocks.
#[test]
fn a_search_reads_a_bounded_number_of_blocks() {
    let mut cells = Cells::default();
    for x in -500..500 {
        cells.blocks.insert(IVec3::new(x, 0, 0), block("obsidian"));
    }
    assert!(!cells.lights(IVec3::new(0, 1, 0), Axis::X));
    assert!(!cells.lights(IVec3::new(0, 90, 0), Axis::X));
    assert!(cells.reads.get() < 1500, "{}", cells.reads.get());
}

// ── Lighting and breaking ───────────────────────────────────────────────

/// Where the portals of these tests stand, on the platform.
const AT: IVec3 = IVec3::new(4, 16, 4);

fn set(server: &mut GameServer, dimension: Dimension, pos: IVec3, name: &str) {
    let IVec3 { x, y, z } = pos;
    let line = format!("execute in {dimension} run setblock {x} {y} {z} {name}");
    succeed(server, Overworld, &line);
}

/// Builds a frame at [`AT`] and sets a fire in it.
fn light(server: &mut GameServer, dimension: Dimension, axis: Axis, width: i32) {
    for pos in ring(AT, axis, width, 3) {
        set(server, dimension, pos, "obsidian");
    }
    set(server, dimension, AT, "fire");
    server.tick();
}

/// How many of the 2 by 3 cells at [`AT`] are portal blocks.
fn portals(server: &mut GameServer, dimension: Dimension) -> usize {
    let count = within(server.ecs.world_mut(), dimension, |world| {
        let cells = (0..2).flat_map(|along| (0..3).map(move |up| AT + IVec3::new(along, up, 0)));
        cells
            .filter(|cell| block_at(world, (cell.x, cell.y, cell.z)).is_some_and(is_portal))
            .count()
    });
    count.expect("the server runs it")
}

fn records(server: &GameServer) -> Vec<Portal> {
    let records = server.ecs.world().get_resource::<PortalRecords>();
    records.map_or_else(Vec::new, |records| records.iter().copied().collect())
}

/// What a change does to a lit portal of 2 by 3 (Q5), and to its record.
#[test]
fn a_portal_breaks_as_on_bds() {
    let beside = AT + IVec3::Z;
    for (at, name, left) in [
        (AT - IVec3::X - IVec3::Y, "air", 6),
        (AT - IVec3::X, "air", 0),
        (AT - IVec3::X, "crying_obsidian", 0),
        (AT - IVec3::Y, "stone", 0),
        (AT + IVec3::Y * 3, "stone", 0),
        (AT + IVec3::Y, "air", 0),
        (AT + IVec3::Y, "stone", 0),
        // Alone the middle block in the west stays.
        (AT + IVec3::X + IVec3::Y, "stone", 1),
        (AT + IVec3::X + IVec3::Y, "air", 0),
        (beside, "water", 6),
        (beside, "stone", 6),
        (AT, "portal [\"portal_axis\"=\"z\"]", 6),
    ] {
        let mut server = server();
        join(&mut server, 1, Overworld);
        light(&mut server, Overworld, Axis::X, 2);
        assert_eq!(portals(&mut server, Overworld), 6);
        let lit = Portal {
            dimension: Overworld,
            corner: AT,
            axis: Axis::X,
            width: 2,
        };
        assert_eq!(records(&server), [lit]);

        set(&mut server, Overworld, at, name);
        for _ in 0..20 {
            server.tick();
        }
        assert_eq!(portals(&mut server, Overworld), left, "{name} at {at}");
        assert_eq!(records(&server).len(), usize::from(left == 6), "{name}");
    }
}

/// A portal block a command sets stays until something beside it changes, and
/// nothing leads to it.
#[test]
fn a_portal_block_of_a_command_stays_until_it_is_disturbed() {
    let mut server = server();
    join(&mut server, 1, Overworld);
    set(&mut server, Overworld, AT, "portal");
    for _ in 0..5 {
        server.tick();
    }
    assert_eq!(portals(&mut server, Overworld), 1);
    assert_eq!(records(&server), []);
    set(&mut server, Overworld, AT + IVec3::X, "stone");
    server.tick();
    assert_eq!(portals(&mut server, Overworld), 0);
}

/// The Nether lights portals, the End and a server without the Nether do not.
#[test]
fn only_portals_that_lead_somewhere_light() {
    for (nether, dimension, lights) in [(true, Nether, 6), (true, TheEnd, 0), (false, Overworld, 0)]
    {
        let mut server = GameServer::with_config(ServerConfig {
            world: WorldConfig {
                nether: Some(OtherDimensionConfig {
                    enabled: nether,
                    ..Default::default()
                }),
                ..WorldConfig::void_spawn_platform(1)
            },
            ..ServerConfig::default()
        });
        join(&mut server, 1, dimension);
        light(&mut server, dimension, Axis::X, 2);
        assert_eq!(portals(&mut server, dimension), lights, "{dimension}");
    }
}

// ── Records ─────────────────────────────────────────────────────────────

/// BDS's own record is read and written back byte for byte.
#[test]
fn the_portals_record_is_the_one_bds_saves() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/bds_1_26_51_portals.json"
    ))
    .unwrap();
    let hex = fixture["record_hex"].as_str().unwrap();
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
        .collect();
    let stored = StoredPortals::decode(&bytes).unwrap();
    let records = PortalRecords::from_stored(&stored).unwrap();
    let portal = |dimension, corner: [i32; 3], axis| Portal {
        dimension,
        corner: corner.into(),
        axis,
        width: 2,
    };
    let expected = [
        portal(Overworld, [6, -60, 8], Axis::X),
        portal(Nether, [-15, 38, -1], Axis::Z),
    ];
    assert!(records.iter().eq(&expected), "{records:?}");
    assert_eq!(records.to_stored().encode(), bytes);
    // What we do not understand is an error, not an empty list.
    assert!(StoredPortals::decode(&bytes[..bytes.len() - 3]).is_err());
}

// ── Where a portal leads ────────────────────────────────────────────────

fn passage(feet: DVec3) -> Passage {
    Passage {
        feet,
        axis: Axis::X,
        share: 0.5,
        yaw: 0.0,
        pitch: 0.0,
    }
}

/// A bare world of `dimension` with these portals of 2, given by their corners.
fn linked(dimension: Dimension, corners: &[(IVec3, Axis)]) -> World {
    let mut world = World::new();
    world.insert_resource(dimension);
    world.insert_resource(DimensionRules::vanilla(dimension));
    let mut records = PortalRecords::default();
    for &(corner, axis) in corners {
        records.add(Portal {
            dimension,
            corner,
            axis,
            width: 2,
        });
    }
    world.insert_resource(records);
    world
}

/// Q5's table of offsets from the ideal point (100, 70, 100), both ways.
#[test]
fn the_nearest_portal_is_the_one_bds_takes() {
    let up = |y| IVec3::new(0, y, 0);
    let (east, west) = (IVec3::new(20, 0, 0), IVec3::new(-20, 0, 0));
    let south = IVec3::new(0, 0, 20);
    let cases: Vec<(Vec<IVec3>, Option<usize>)> = vec![
        (vec![IVec3::new(128, 0, 0)], Some(0)),
        (vec![IVec3::new(129, 0, 0)], None),
        (vec![IVec3::new(-129, 0, 0)], Some(0)),
        (vec![IVec3::new(-130, 0, 0)], None),
        (vec![IVec3::new(127, 0, 127)], Some(0)),
        (vec![up(-60)], Some(0)),
        (vec![east, west], Some(1)),
        (vec![west, east], Some(0)),
        (vec![east, south], Some(0)),
        (vec![south, east], Some(0)),
        (vec![up(20), up(-20)], Some(0)),
        (vec![up(-20), up(25)], Some(1)),
        (vec![up(26), up(-20)], Some(1)),
        (vec![up(40), up(-10)], Some(1)),
        (vec![east, IVec3::new(8, 40, 0)], Some(0)),
        (vec![IVec3::new(30, 0, 0), IVec3::new(20, 0, 20)], Some(1)),
    ];
    for (to, feet, ideal) in [
        (
            Nether,
            DVec3::new(801.0, 70.0, 800.5),
            IVec3::new(100, 70, 100),
        ),
        (
            Overworld,
            DVec3::new(100.0, 70.0, 100.0),
            IVec3::new(800, 70, 800),
        ),
    ] {
        for (offsets, taken) in &cases {
            let corners: Vec<_> = offsets.iter().map(|at| (ideal + *at, Axis::X)).collect();
            let mut world = linked(to, &corners);
            let passage = passage(feet);
            assert_eq!(
                link::builds(&world, to, &passage),
                taken.is_none(),
                "{to}: {offsets:?}"
            );
            if let Some(taken) = taken {
                let exit = come_out(&mut world, &passage);
                let middle = corners[*taken].0.as_dvec3() + DVec3::new(1.0, 0.0, 0.5);
                assert_eq!(exit.feet, middle, "{to}: {offsets:?}");
            }
        }
    }
}

/// Coordinates are cut towards zero on the way into the Nether.
#[test]
fn a_negative_place_is_cut_towards_zero() {
    let at = |x| (IVec3::new(x, 70, 0), Axis::X);
    // 128 from -111, 127 from -112: the west one is only in reach of the latter.
    let world = linked(Nether, &[at(-111 - 130)]);
    assert!(link::builds(
        &world,
        Nether,
        &passage(DVec3::new(-895.5, 70.0, 0.5))
    ));
    let world = linked(Nether, &[at(-111 - 129)]);
    assert!(!link::builds(
        &world,
        Nether,
        &passage(DVec3::new(-895.5, 70.0, 0.5))
    ));
}

/// Where in the other portal the player comes out, and which way it looks: a
/// share of the width, the middle across it, the lowest cells.
#[test]
fn the_place_in_the_portal_carries_over() {
    for (width, from, share_at, axis, to_width, yaw, expected, turned) in [
        (2, Axis::X, 0.4, Axis::X, 5, 30.0, 1.0, 30.0),
        (2, Axis::X, 0.4, Axis::Z, 21, 30.0, 4.2, 120.0),
        (5, Axis::X, 4.6, Axis::X, 2, 30.0, 1.84, 30.0),
        (4, Axis::Z, 2.4, Axis::X, 4, 0.0, 2.4, 90.0),
        (3, Axis::X, 2.5, Axis::Z, 3, 170.0, 2.5, -100.0),
    ] {
        let mut world = linked(Nether, &[]);
        let corner = IVec3::new(100, 70, 100);
        world.resource_mut::<PortalRecords>().add(Portal {
            dimension: Nether,
            corner,
            axis,
            width: to_width,
        });
        let Exit { feet, yaw, .. } = come_out(
            &mut world,
            &Passage {
                feet: DVec3::new(800.4, 71.0, 800.2),
                axis: from,
                share: share_at / f64::from(width),
                yaw,
                pitch: 10.0,
            },
        );
        let out = axis.along().as_dvec3() * expected + axis.across().as_dvec3() * 0.5;
        assert!(feet.distance(corner.as_dvec3() + out) < 1e-9, "{feet}");
        assert!((yaw - turned).abs() < 1e-4, "{yaw} for {turned}");
    }
}

/// Where nothing has room, over a lava sea: the frame along z at the ideal
/// point, its lowest row held between 69 and 117 (Q5, `forced`).
#[test]
fn a_portal_without_room_is_forced_as_on_bds() {
    for (feet, row) in [(70.0, 72), (-60.0, 69), (200.0, 117)] {
        let mut server = server();
        join(&mut server, 1, Nether);
        succeed(&mut server, Nether, "fill -16 16 -16 31 16 31 lava");
        let floor = IVec3::new(8, row, 8);
        // In the way of the room beside it, above that, and of its rim.
        let (cleared, above, rim) = (
            floor + IVec3::new(1, 2, 0),
            floor + IVec3::new(1, 4, 0),
            floor + IVec3::new(2, 0, 0),
        );
        for pos in [cleared, above, rim] {
            set(&mut server, Nether, pos, "stone");
        }
        let passage = passage(DVec3::new(64.5, feet, 64.5));
        let found = within(server.ecs.world_mut(), Nether, |world| {
            come_out(world, &passage);
            let near = (-4..=4).flat_map(|x| {
                (-4..=6).flat_map(move |y| (-4..=5).map(move |z| floor + IVec3::new(x, y, z)))
            });
            let at = |pos: IVec3| block_at(world, (pos.x, pos.y, pos.z));
            let all = |name: &str| -> HashSet<IVec3> {
                let state = Some(block(name));
                near.clone().filter(|pos| at(*pos) == state).collect()
            };
            (all("obsidian"), all("netherrack"), all("stone"))
        });
        let (obsidian, netherrack, stone) = found.expect("the server runs it");
        let beside = |cells: &[(i32, i32)]| -> HashSet<IVec3> {
            let cells = cells.iter();
            cells.map(|&(x, z)| floor + IVec3::new(x, 0, z)).collect()
        };
        let corner = floor + IVec3::Y;
        let frame: HashSet<IVec3> = ring(corner, Axis::Z, 2, 3).into_iter().collect();
        let steps = beside(&[(-1, 0), (-1, 1), (1, 0), (1, 1)]);
        assert_eq!(obsidian, &frame | &steps, "feet at {feet}");
        let around = [(-1, -1), (-1, 2), (1, -1), (1, 2), (-2, 0), (-2, 1), (2, 1)];
        assert_eq!(netherrack, beside(&around), "feet at {feet}");
        assert_eq!(stone, HashSet::from([above, rim]), "feet at {feet}");
        let built = Portal {
            dimension: Nether,
            corner,
            axis: Axis::Z,
            width: 2,
        };
        assert_eq!(records(&server), [built]);
    }
}

/// A new portal in the Bedrock-style Nether: between floor and roof, in the open or
/// with its room cleared, with all of its cells lit.
#[cfg(feature = "bedrock-worldgen")]
#[test]
fn a_portal_finds_its_place_in_the_bedrock_style_nether() {
    use crate::world::WorldGenerator;
    use crate::world::ecs::{ChunkData, ChunkPosition};
    use crate::world::generator::ChunkPipeline;
    for (seed, x, z) in [(12345, 0, 0), (12345, -40, 25), (-7, 12, -30), (1, 60, 60)] {
        let nether = WorldGenerator::bedrock(seed).build_in(Nether);
        let pipeline = ChunkPipeline::new(nether);
        let mut server = server();
        join(&mut server, 1, Nether);
        let exit = within(server.ecs.world_mut(), Nether, |world| {
            // The room it looks for reaches 18 blocks from the ideal point.
            for (dx, dz) in (-2..=2).flat_map(|dx| (-2..=2).map(move |dz| (dx, dz))) {
                let pos = crate::world::ChunkPos::new(x + dx, z + dz);
                let chunk = world.spawn(ChunkData::new(pipeline.generate(pos).unwrap()));
                let chunk = chunk.id();
                world
                    .resource_mut::<crate::world::ecs::ChunkManager>()
                    .insert(ChunkPosition::new(pos.x, pos.z), chunk);
            }
            let middle = |chunk: i32| f64::from((chunk * 16 + 8) * 8);
            come_out(world, &passage(DVec3::new(middle(x), 70.0, middle(z))))
        });
        let exit = exit.expect("the server runs it");
        let [portal] = records(&server)[..] else {
            panic!("one portal is built");
        };
        println!("seed {seed}: {portal:?}, out at {}", exit.feet);
        assert!((5..=119).contains(&portal.corner.y), "{portal:?}");
        let away = (portal.corner - IVec3::new(x * 16 + 8, 70, z * 16 + 8)).abs();
        assert!(away.x <= 17 && away.z <= 17, "{portal:?}");
        let lit = crate::dimension::within(server.ecs.world_mut(), Nether, |world| {
            let cells = (0..2).flat_map(|along| (0..3).map(move |up| (along, up)));
            let cells = cells
                .map(|(along, up)| portal.corner + portal.axis.along() * along + IVec3::Y * up);
            cells
                .filter(|cell| block_at(world, (cell.x, cell.y, cell.z)).is_some_and(is_portal))
                .count()
        });
        assert_eq!(lit, Some(6));
    }
}

/// Diamonds and emeralds lying on the ground of the Nether.
fn lying(server: &mut GameServer) -> (u32, u32) {
    let counted = within(server.ecs.world_mut(), Nether, |world| {
        let mut items = world.query::<&ItemEntityStack>();
        items
            .iter(world)
            .fold((0, 0), |(diamonds, emeralds), item| {
                let count = u32::from(item.0.count);
                match item.0.item_id() {
                    "minecraft:diamond" => (diamonds + count, emeralds),
                    "minecraft:emerald" => (diamonds, emeralds + count),
                    _ => (diamonds, emeralds),
                }
            })
    });
    counted.expect("the server runs it")
}

/// A new portal takes the place of a chest in its floor, or in its way where
/// it is forced. What was in there falls out.
#[test]
fn a_new_portal_spills_what_it_replaces() {
    let passage = passage(DVec3::new(64.5, 70.0, 64.5));
    for forced in [false, true] {
        // The same choice twice: first to see where, then with the chests there.
        let mut chests: Option<[IVec3; 2]> = None;
        for _ in 0..2 {
            let mut server = server();
            join(&mut server, 1, Nether);
            if forced {
                succeed(&mut server, Nether, "fill -16 16 -16 31 16 31 lava");
            }
            for (chest, item) in chests.into_iter().flatten().zip(["diamond 5", "emerald 7"]) {
                set(&mut server, Nether, chest, "chest");
                let IVec3 { x, y, z } = chest;
                let line = format!("replaceitem block {x} {y} {z} slot.container 0 {item}");
                succeed(&mut server, Nether, &line);
            }
            within(server.ecs.world_mut(), Nether, |world| {
                come_out(world, &passage);
            });
            let [built] = records(&server)[..] else {
                panic!("one portal");
            };
            let floor = built.corner - IVec3::Y;
            let second = if forced {
                // Beside the portal, where the air is cleared.
                built.corner + built.axis.across()
            } else {
                floor + built.axis.along() * 2
            };
            let there = [floor - built.axis.along(), second];
            if let Some(chests) = chests {
                assert_eq!(there, chests, "the same place");
                assert_eq!(lying(&mut server), (5, 7), "forced: {forced}");
            }
            chests = Some(there);
        }
    }
}

// ── Waiting and going through ───────────────────────────────────────────

/// A server with a lit portal in the Overworld and a player beside it, whose
/// client answers what `turn` finds.
struct Trip {
    server: GameServer,
    player: Joined,
    got: Vec<McpePacketData>,
}

impl Trip {
    fn new() -> Self {
        let mut server = server();
        succeed(&mut server, Overworld, "gamerule domobspawning false");
        // The server has no storage: a portal whose chunk unloads is gone.
        server
            .ecs
            .world_mut()
            .resource_mut::<ChunkLoadConfig>()
            .unload_grace_ticks = u32::MAX;
        let player = join(&mut server, 1, Overworld);
        light(&mut server, Overworld, Axis::X, 2);
        Self {
            server,
            player,
            got: Vec::new(),
        }
    }

    fn turn(&mut self) {
        self.server.tick();
        self.server.travel();
        for packet in self.player.drain() {
            if matches!(packet, McpePacketData::ChangeDimensionPacket(_)) {
                let done = PlayerActionPacket {
                    action: EnumsPlayerActionType::ChangeDimensionAck,
                    ..Default::default()
                };
                self.server.route_packets(vec![(1, inbound(done))]);
            }
            self.got.push(packet);
        }
    }

    fn actor(&self) -> ActorRef {
        let online = self.server.ecs.world().resource::<OnlinePlayers>();
        online.get(1).expect("it is online")
    }

    fn feet(&self) -> DVec3 {
        let player = self.actor().get(self.server.ecs.world()).unwrap();
        player.get::<Position>().unwrap().0 - DVec3::Y * PLAYER_EYE_HEIGHT
    }

    /// Puts the player's feet somewhere, without a journey.
    fn place(&mut self, feet: DVec3) {
        let actor = self.actor();
        actor.within(self.server.ecs.world_mut(), |world, player| {
            world.get_mut::<Position>(player).unwrap().0 = feet + DVec3::Y * PLAYER_EYE_HEIGHT;
        });
    }

    /// Whether it is on its way or gone from the Overworld.
    fn left(&self) -> bool {
        let actor = self.actor();
        let player = actor.get(self.server.ecs.world()).unwrap();
        actor.dimension() != Overworld || player.contains::<crate::dimension::travel::Departing>()
    }

    /// Turns until it leaves, at most `most`.
    fn turns_to_leave(&mut self, most: u32) -> Option<u32> {
        (1..=most).find(|_| {
            self.turn();
            self.left()
        })
    }
}

const INSIDE: DVec3 = DVec3::new(5.0, 16.0, 4.5);
const BESIDE: DVec3 = DVec3::new(5.0, 16.0, 8.5);

/// How long each game mode waits (Q6).
#[test]
fn players_wait_as_on_bds() {
    for (mode, ticks) in [
        ("survival", Some(WAIT)),
        ("adventure", Some(WAIT)),
        ("creative", Some(1)),
        ("spectator", None),
    ] {
        let mut trip = Trip::new();
        succeed(
            &mut trip.server,
            Overworld,
            &format!("gamemode {mode} Player1"),
        );
        trip.turn();
        trip.place(INSIDE);
        assert_eq!(trip.turns_to_leave(WAIT + 40), ticks, "{mode}");
    }
}

/// Outside, the wait runs down by four a tick.
#[test]
fn the_wait_runs_down_outside() {
    for (outside, left) in [(2, 48), (5, 60), (10, 80), (60, 80)] {
        let mut trip = Trip::new();
        trip.turn();
        trip.place(INSIDE);
        assert_eq!(trip.turns_to_leave(40), None);
        trip.place(BESIDE);
        assert_eq!(trip.turns_to_leave(outside), None);
        trip.place(INSIDE);
        assert_eq!(trip.turns_to_leave(200), Some(left), "{outside} outside");
    }
}

/// A player on a horse waits for nothing and stays.
#[test]
fn a_rider_does_not_go_through() {
    let mut trip = Trip::new();
    succeed(&mut trip.server, Overworld, "gamemode creative Player1");
    trip.turn();
    trip.place(INSIDE);
    let actor = trip.actor();
    let sits = actor.within(trip.server.ecs.world_mut(), |world, player| {
        let horse = "minecraft:skeleton_horse";
        let horse = spawn_mob(world, horse, INSIDE, 0.0, SpawnCause::Spawned).unwrap();
        mount(world, player, horse, Boarding::Placed).is_ok()
    });
    assert_eq!(sits, Some(true));
    assert_eq!(trip.turns_to_leave(20), None);
    actor.within(trip.server.ecs.world_mut(), |world, player| {
        dismount(world, player, Leave::Moved);
    });
    trip.place(INSIDE);
    assert!(trip.turns_to_leave(COOLDOWN + 2).is_some(), "on foot");
}

/// Through a portal without another side: BDS's packets, a new portal of 14
/// obsidian blocks, no way back before stepping out, and then the way back to
/// the first portal.
#[test]
fn a_player_goes_through_and_comes_back() {
    let mut trip = Trip::new();
    succeed(&mut trip.server, Overworld, "gamemode creative Player1");
    trip.turn();
    trip.got.clear();
    trip.place(INSIDE);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while trip.actor().dimension() == Overworld {
        assert!(std::time::Instant::now() < deadline, "it never left");
        trip.turn();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    trip.turn();
    trip.turn();

    // The ideal point is (0, 16, 0): announced at eye height, as the portal is new.
    let got = std::mem::take(&mut trip.got);
    let at = |is: &dyn Fn(&McpePacketData) -> bool| got.iter().position(is);
    let change = got.iter().find_map(|packet| match packet {
        McpePacketData::ChangeDimensionPacket(change) => Some(change.position.clone()),
        _ => None,
    });
    let change = change.expect("told to follow");
    assert_eq!((change.x, change.y, change.z), (0.0, 17.62, 0.0));
    let moved = at(&|packet| {
        matches!(packet, McpePacketData::MovePlayerPacket(moved)
            if moved.position_mode == PositionMode::Respawn)
    });
    let done = at(&|packet| matches!(packet, McpePacketData::PlayerActionPacket(_)));
    assert_eq!(moved.map(|at| at + 1), done, "directly before");

    let lit = records(&trip.server);
    let [home, built] = lit[..] else {
        panic!("{lit:?}");
    };
    assert_eq!((home.dimension, built.dimension), (Overworld, Nether));
    let middle = built.axis.along().as_dvec3() + built.axis.across().as_dvec3() * 0.5;
    let out = built.corner.as_dvec3() + middle;
    assert!(trip.feet().distance(out) < 1e-9, "{}", trip.feet());
    let frame = within(trip.server.ecs.world_mut(), Nether, |world| {
        let obsidian = block("obsidian");
        ring(built.corner, built.axis, 2, 3)
            .into_iter()
            .filter(|pos| block_at(world, (pos.x, pos.y, pos.z)) == Some(obsidian))
            .count()
    });
    assert_eq!(frame, Some(14));

    let player = trip.actor().get(trip.server.ecs.world()).unwrap();
    assert!(!player.contains::<Arriving>());
    for _ in 0..100 {
        trip.turn();
    }
    assert_eq!(trip.actor().dimension(), Nether, "it stays in the portal");
    let inside = trip.feet();
    // Too short a step out, then a long enough one.
    for (out, back) in [(COOLDOWN - 2, false), (COOLDOWN, true)] {
        trip.place(inside + built.axis.across().as_dvec3() * 5.0);
        for _ in 0..out {
            trip.turn();
        }
        trip.place(inside);
        for _ in 0..20 {
            trip.turn();
        }
        let dimension = trip.actor().dimension();
        assert_eq!(dimension == Overworld, back, "{out} ticks outside");
    }
    assert!(trip.feet().distance(INSIDE) < 1e-9, "{}", trip.feet());
    assert_eq!(records(&trip.server).len(), 2, "nothing new was built");
}

/// A portal that is gone although its record is there is not arrived at.
#[test]
fn a_record_without_its_portal_is_dropped() {
    let mut server = server();
    join(&mut server, 1, Nether);
    let ghost = Portal {
        dimension: Nether,
        corner: IVec3::new(2, 16, 2),
        axis: Axis::X,
        width: 2,
    };
    server
        .ecs
        .world_mut()
        .get_resource_or_init::<PortalRecords>()
        .add(ghost);
    let passage = passage(DVec3::new(8.0, 16.0, 8.0));
    let ready = |server: &mut GameServer| {
        within(server.ecs.world_mut(), Nether, |world| {
            link::ready(world, &passage)
        })
    };
    assert_eq!(ready(&mut server), Some(false));
    assert_eq!(records(&server), []);
    assert_eq!(ready(&mut server), Some(true), "one is built");
}
