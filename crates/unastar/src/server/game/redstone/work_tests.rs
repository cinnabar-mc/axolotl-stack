//! What the circuits of a world cost while nothing happens to them, and that what is left
//! out changes nothing. Every update these tests run is also decided a second time in full
//! (`super::turns::whole`), unless its work is counted.

use std::cell::Cell as Count;

use glam::IVec3;

use super::tests::{Cell, registry, table};
use super::turns::without_whole_updates;
use super::{Circuit, PowerSource, Redstone};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;

/// A [`Cell`] that counts the blocks its circuit reads.
struct Counted<'a> {
    cell: &'a mut Cell,
    reads: Count<usize>,
}

impl BlockSource for Counted<'_> {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        self.reads.set(self.reads.get() + 1);
        self.cell.block_at(pos)
    }

    fn registry(&self) -> &BlockRegistry {
        registry()
    }
}

impl PowerSource for Counted<'_> {}

impl Circuit for Counted<'_> {
    fn write(&mut self, pos: IVec3, state: u32) {
        Circuit::write(self.cell, pos, state);
    }

    fn container_signal(&mut self, pos: IVec3) -> Option<u8> {
        self.cell.container_signal(pos)
    }

    fn break_block(&mut self, pos: IVec3) {
        self.cell.break_block(pos);
    }
}

fn id(name: &str) -> u32 {
    let name = format!("minecraft:{name}");
    registry().default_state_id_by_name(&name).expect(&name)
}

fn with(name: &str, property: &'static str, value: StateValue) -> u32 {
    let entry = registry()
        .get_by_name(&format!("minecraft:{name}"))
        .unwrap();
    entry
        .with_state_value(entry.default_state_id, property, value)
        .unwrap()
}

/// The blocks the circuit of `cell` reads in `ticks` ticks.
fn reads(cell: &mut Cell, ticks: usize) -> usize {
    let mut redstone = cell.redstone.take().expect("circuit");
    let mut counted = Counted {
        cell,
        reads: Count::new(0),
    };
    without_whole_updates(|| {
        for _ in 0..ticks {
            redstone.take_written();
            redstone.step(registry(), &mut counted);
        }
    });
    let reads = counted.reads.get();
    cell.redstone = Some(redstone);
    reads
}

/// A redstone block that powers a line of dust with a lamp at its end, from `x` on.
fn line(cell: &mut Cell, x: i32, z: i32) {
    cell.set(IVec3::new(x, 0, z), id("redstone_block"), false);
    for step in 1..8 {
        cell.set(IVec3::new(x + step, 0, z), id("redstone_wire"), false);
    }
    cell.set(IVec3::new(x + 8, 0, z), id("redstone_lamp"), false);
}

fn lit(cell: &Cell, pos: IVec3) -> bool {
    cell.block_at(pos) == Some(id("lit_redstone_lamp"))
}

/// A hundred circuits at rest are not read at all, and one that runs does not wake the
/// others.
#[test]
fn circuits_at_rest_are_not_read() {
    let mut cell = Cell::new(Redstone::new(table()));
    for chunk in 0..100 {
        line(&mut cell, chunk % 10 * 32 + 3, chunk / 10 * 32 + 8);
    }
    for _ in 0..12 {
        cell.step();
    }
    assert!(lit(&cell, IVec3::new(11, 0, 8)));
    assert!(lit(&cell, IVec3::new(9 * 32 + 11, 0, 9 * 32 + 8)));
    assert_eq!(cell.redstone.as_ref().unwrap().parts(), 900);
    assert_eq!(reads(&mut cell, 40), 0);

    // One of them loses its power.
    cell.set(IVec3::new(3, 0, 8), id("air"), false);
    let one = reads(&mut cell, 12);
    assert!(
        (1..60_000).contains(&one),
        "{one} blocks read for a circuit of nine"
    );
    assert!(!lit(&cell, IVec3::new(11, 0, 8)));
    assert!(lit(&cell, IVec3::new(32 + 11, 0, 8)));
    assert_eq!(reads(&mut cell, 40), 0);
}

/// A repeater that goes while it waits, as a player's break takes it without a word to the
/// circuit, leaves nothing that keeps its chunk awake.
#[test]
fn a_repeater_that_went_while_it_waited_wakes_nothing() {
    let repeater = registry()
        .get_by_name("minecraft:unpowered_repeater")
        .unwrap();
    let (input, delay) = (StateValue::Str("west"), StateValue::Int(3));
    let slow = repeater
        .with_state_value(repeater.default_state_id, "repeater_delay", delay)
        .and_then(|slow| repeater.with_state_value(slow, "minecraft:cardinal_direction", input))
        .unwrap();
    let mut cell = Cell::new(Redstone::new(table()));
    let at = IVec3::new(4, 0, 8);
    line(&mut cell, 5, 8);
    cell.set(IVec3::new(5, 0, 8), id("redstone_wire"), false);
    cell.set(at, slow, false);
    for _ in 0..12 {
        cell.step();
    }
    cell.set(IVec3::new(3, 0, 8), id("redstone_block"), false);
    for _ in 0..4 {
        cell.step();
    }
    let circuit = cell.redstone.as_mut().unwrap();
    assert!(circuit.repeaters.contains_key(&at), "it waits");
    // All that is heard of the break is that a block changed.
    circuit.stir(super::parts::readers(at));
    cell.blocks.insert(at, id("air"));
    for _ in 0..20 {
        cell.step();
    }
    // It is asked after once an update.
    let idle = reads(&mut cell, 40);
    assert!(idle <= 20, "{idle} blocks read for a repeater that is gone");
}

/// Circuits over chunk borders, of all that waits by itself: whatever is switched in one of
/// them, every update decides what one of the whole world would.
#[test]
fn leaving_out_circuits_at_rest_changes_nothing() {
    use rand::rngs::StdRng;
    use rand::seq::SliceRandom;
    use rand::{Rng, SeedableRng};

    let facing = |way| {
        with(
            "observer",
            "minecraft:facing_direction",
            StateValue::Str(way),
        )
    };
    let subtracts = StateValue::Byte(1);
    let parts = [
        id("stone"),
        id("glass"),
        id("redstone_lamp"),
        id("piston"),
        with("piston", "facing_direction", StateValue::Int(1)),
        with("sticky_piston", "facing_direction", StateValue::Int(1)),
        id("slime"),
        facing("up"),
        facing("west"),
        id("golden_rail"),
        id("tnt"),
        id("bell"),
        id("noteblock"),
        id("copper_bulb"),
        id("chest"),
        id("hopper"),
        // The default torch hangs on nothing and pops.
        with(
            "redstone_torch",
            "torch_facing_direction",
            StateValue::Str("top"),
        ),
        id("unpowered_repeater"),
        with("unpowered_repeater", "repeater_delay", StateValue::Int(2)),
        id("unpowered_comparator"),
        with("unpowered_comparator", "output_subtract_bit", subtracts),
    ];
    let (air, on, dust) = (id("air"), id("redstone_block"), id("redstone_wire"));
    let mut acted = 0;
    for seed in 0..24 {
        let mut rng = StdRng::seed_from_u64(seed);
        let mut cell = Cell::new(Redstone::new(table()));
        // Around the corner of four chunks, so that circuits end at and cross the borders.
        let spot = |rng: &mut StdRng| {
            let (x, z) = (rng.gen_range(-9..9), rng.gen_range(-9..9));
            IVec3::new(x, rng.gen_range(0..2), z)
        };
        for _ in 0..420 {
            let state = match rng.gen_bool(0.4) {
                true => dust,
                false => *parts.choose(&mut rng).unwrap(),
            };
            cell.set(spot(&mut rng), state, rng.gen_bool(0.5));
        }
        let switches: Vec<IVec3> = (0..24).map(|_| spot(&mut rng)).collect();
        for tick in 0..160 {
            // Then all is left alone for a while, to come to rest.
            if tick % 40 < 16 {
                let switch = *switches.choose(&mut rng).unwrap();
                let turned = if cell.block_at(switch) == Some(on) {
                    air
                } else {
                    on
                };
                cell.set(switch, turned, true);
                let filled = rng.gen_range(0..64);
                let chest = cell.containers.entry(spot(&mut rng)).or_default();
                chest.insert(0, (filled, 64));
            }
            let before = cell.blocks.clone();
            cell.step();
            acted += usize::from(before != cell.blocks);
        }
    }
    assert!(acted > 400, "circuits did something in {acted} ticks only");
}
