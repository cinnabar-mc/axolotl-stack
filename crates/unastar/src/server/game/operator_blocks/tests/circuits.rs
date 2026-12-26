//! What a block is told of its power when chunks go and come back, and when
//! another block's actor is put in its place.

use jolyne::valentine::StructureBlockUpdatePacket;
use jolyne::valentine::types::{EnumsStructureBlockType, StructureEditorData, StructureSettings};

use super::*;
use crate::command::exec::test_support::Harness;
use crate::server::game::blocks::set_block;
use crate::server::game::operator_blocks::{command_block_update, structure_block_update};
use crate::world::chunk::Chunk;
use crate::world::ecs::{ChunkData, ChunkManager, ChunkPosition};

/// The block that is powered, through a repeater, from the next chunk.
const POWERED: IVec3 = IVec3::new(14, 64, 8);
const SOURCE: IVec3 = IVec3::new(16, 64, 8);
/// Where it puts gold.
const GOLD: IVec3 = IVec3::new(10, 70, 10);

fn state(name: &str, states: &[(&str, StateValue)]) -> u32 {
    let entry = BlockRegistry::vanilla().get_by_name(name).unwrap();
    states
        .iter()
        .fold(entry.default_state_id, |state, (name, value)| {
            entry.with_state_value(state, name, *value).unwrap()
        })
}

fn load(h: &mut Harness, x: i32, chunk: Chunk) {
    let world = h.world();
    let chunk = world.spawn(ChunkData::new(chunk)).id();
    world
        .resource_mut::<ChunkManager>()
        .insert(ChunkPosition::new(x, 0), chunk);
}

/// Takes the chunk at (1, 0) out of the world, as saved.
fn unload(h: &mut Harness) -> Chunk {
    let world = h.world();
    let chunk = world.resource_mut::<ChunkManager>().remove_by_coords(1, 0);
    let chunk = chunk.expect("a loaded chunk");
    let saved = world.get::<ChunkData>(chunk).unwrap().inner.clone();
    world.despawn(chunk);
    saved
}

fn tick(h: &mut Harness, ticks: usize) {
    for _ in 0..ticks {
        h.server.tick();
    }
}

/// Whether the block ran since the last look.
fn ran(h: &mut Harness) -> bool {
    let gold = h.world().block_at(GOLD) == Some(state("minecraft:gold_block", &[]));
    set_block(h.world(), GOLD, state("minecraft:air", &[]), false);
    gold
}

/// An impulse block and a structure block that loads run once for one power,
/// also when the chunk its source is in unloads before theirs and comes back,
/// and again once the power really went and came.
#[test]
fn a_source_out_of_sight_is_not_a_loss_of_power() {
    for block in ["minecraft:command_block", "minecraft:structure_block"] {
        let mut h = Harness::new();
        let feet = glam::DVec3::new(12.5, 64.0, 8.5);
        let op = h.player_at("Op", true, feet);
        *h.world().get_mut::<GameMode>(op).unwrap() = GameMode::Creative;
        load(&mut h, 1, Chunk::new(1, 0));
        // More loaded land behind the source: the circuit ends in it.
        load(&mut h, 2, Chunk::new(2, 0));
        set_block(h.world(), GOLD, state("minecraft:gold_block", &[]), false);
        assert!(
            h.run(op, "/structure save gold 10 70 10 10 70 10")
                .is_success()
        );
        assert!(ran(&mut h));

        set_block(h.world(), POWERED, state(block, &[]), false);
        if block == "minecraft:command_block" {
            let packet = edit(POWERED, IMPULSE, "setblock 10 70 10 gold_block");
            assert_eq!(command_block_update(h.world(), op, &packet), Ok(()));
        } else {
            let packet = StructureBlockUpdatePacket {
                block_position: block_pos(POWERED),
                structure_data: StructureEditorData {
                    structure_name: jolyne::valentine::types::BedrockSafetyRedactableString {
                        unredacted: "gold".into(),
                        redacted: None,
                    },
                    structure_block_type: EnumsStructureBlockType::Load,
                    structure_settings: StructureSettings {
                        structure_size: block_pos(IVec3::ONE),
                        structure_offset: block_pos(GOLD - POWERED),
                        integrity_value: 100.0,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                trigger: false,
                is_waterlogged: false,
                keep_structure_void: false,
            };
            assert_eq!(structure_block_update(h.world(), op, &packet), Ok(()));
        }
        let [repeater, passes_on] = ["un", ""].map(|not| {
            state(
                &format!("minecraft:{not}powered_repeater"),
                &[
                    ("minecraft:cardinal_direction", StateValue::Str("east")),
                    ("repeater_delay", StateValue::Int(3)),
                ],
            )
        });
        let between = POWERED + IVec3::X;
        let stone = state("minecraft:stone", &[]);
        set_block(h.world(), between - IVec3::Y, stone, false);
        set_block(h.world(), between, repeater, false);
        let source = state("minecraft:redstone_block", &[]);
        set_block(h.world(), SOURCE, source, false);
        tick(&mut h, 20);
        assert!(ran(&mut h), "{block}");

        let away = unload(&mut h);
        tick(&mut h, 60);
        // What reads a chunk that is not loaded stays as it is.
        assert_eq!(h.world().block_at(between), Some(passes_on), "{block}");
        load(&mut h, 1, away);
        tick(&mut h, 80);
        assert!(!ran(&mut h), "{block} ran again for the same power");

        set_block(h.world(), SOURCE, state("minecraft:air", &[]), false);
        tick(&mut h, 80);
        set_block(h.world(), SOURCE, source, false);
        tick(&mut h, 20);
        assert!(ran(&mut h), "{block} missed the new power");
    }
}

/// A server whose only loaded chunk is (0, 0), with a command block of `mode`
/// at [`POWERED`], beside its border, that puts gold.
fn lone_chunk(mode: u32) -> Harness {
    let mut h = Harness::new();
    let op = h.player_at("Op", true, glam::DVec3::new(12.5, 64.0, 8.5));
    *h.world().get_mut::<GameMode>(op).unwrap() = GameMode::Creative;
    let block = state("minecraft:command_block", &[]);
    set_block(h.world(), POWERED, block, false);
    let packet = edit(POWERED, mode, "setblock 10 70 10 gold_block");
    assert_eq!(command_block_update(h.world(), op, &packet), Ok(()));
    h
}

/// Beside chunks that were never loaded a clock runs an impulse block with
/// every pulse.
#[test]
fn a_clock_at_the_border_of_the_loaded_world_keeps_running() {
    let mut h = lone_chunk(IMPULSE);
    for pulse in 0..4 {
        let source = state("minecraft:redstone_block", &[]);
        set_block(h.world(), POWERED + IVec3::X, source, false);
        tick(&mut h, 8);
        assert!(ran(&mut h), "pulse {pulse}");
        let air = state("minecraft:air", &[]);
        set_block(h.world(), POWERED + IVec3::X, air, false);
        tick(&mut h, 8);
        assert!(!ran(&mut h), "after pulse {pulse}");
    }
}

/// There a repeating block stops when its lever is switched off or gone.
#[test]
fn a_lever_at_the_border_of_the_loaded_world_stops_a_repeating_block() {
    let lever = |on| {
        state(
            "minecraft:lever",
            &[
                ("lever_direction", StateValue::Str("up_north_south")),
                ("open_bit", StateValue::Byte(on)),
            ],
        )
    };
    for off in [lever(0), state("minecraft:air", &[])] {
        let mut h = lone_chunk(REPEATING);
        let at = POWERED + IVec3::X;
        let stone = state("minecraft:stone", &[]);
        set_block(h.world(), at - IVec3::Y, stone, false);
        set_block(h.world(), at, lever(1), false);
        tick(&mut h, 8);
        assert!(ran(&mut h));
        tick(&mut h, 4);
        assert!(ran(&mut h), "it repeats");
        set_block(h.world(), at, off, false);
        tick(&mut h, 8);
        ran(&mut h);
        tick(&mut h, 40);
        assert!(!ran(&mut h), "it repeats without power");
    }
}

/// A repeating block copied while it was powered does not repeat where there
/// is no power, though the circuit knew the block it replaces; it does once
/// power comes.
#[test]
fn a_copied_block_is_powered_only_where_it_stands() {
    let mut bench = Bench::new();
    let to = IVec3::new(-2, -60, 2);
    for pos in [HERE, to] {
        bench.command_block(pos, 1);
        bench.send(edit(pos, REPEATING, "setblock ~ ~2 ~ gold_block"));
    }
    bench.0.set(HERE + IVec3::X, "minecraft:redstone_block");
    bench.tick(8);
    let above = IVec3::Y * 2;
    assert_eq!(bench.block(HERE + above), "minecraft:gold_block");
    assert_eq!(bench.block(to + above), "minecraft:air");
    bench.done("clone 2 -60 0 2 -60 0 -2 -60 2");
    bench.tick(20);
    assert_eq!(bench.block(to + above), "minecraft:air");
    bench.0.set(to - IVec3::X, "minecraft:redstone_block");
    bench.tick(8);
    assert_eq!(bench.block(to + above), "minecraft:gold_block");
}
