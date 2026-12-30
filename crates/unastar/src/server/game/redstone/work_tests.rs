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

/// A torch that lights a line of dust with a lamp at its end, `x` blocks along.
fn line(cell: &mut Cell, x: i32, z: i32) {
    cell.set(IVec3::new(x, 0, z), id("redstone_torch"), false);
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

    // One of them loses its torch.
    cell.set(IVec3::new(3, 0, 8), id("air"), false);
    let one = reads(&mut cell, 12);
    assert!(
        (1..20_000).contains(&one),
        "{one} blocks read for a circuit of nine"
    );
    assert!(!lit(&cell, IVec3::new(11, 0, 8)));
    assert!(lit(&cell, IVec3::new(32 + 11, 0, 8)));
    assert_eq!(reads(&mut cell, 40), 0);
}

/// Circuits over chunk borders, a clock and what waits by itself: whatever is stirred in
/// one of them, every update decides what one of the whole world would.
#[test]
fn leaving_out_circuits_at_rest_changes_nothing() {
    use rand::rngs::StdRng;
    use rand::{Rng, SeedableRng};

    let palette = [
        id("air"),
        id("stone"),
        id("redstone_wire"),
        id("redstone_wire"),
        id("redstone_wire"),
        id("redstone_torch"),
        id("redstone_block"),
        id("redstone_lamp"),
        id("glass"),
        id("piston"),
        id("sticky_piston"),
        id("slime"),
        with("piston", "facing_direction", StateValue::Int(1)),
        with(
            "observer",
            "minecraft:facing_direction",
            StateValue::Str("up"),
        ),
        with(
            "observer",
            "minecraft:facing_direction",
            StateValue::Str("west"),
        ),
        id("golden_rail"),
        id("tnt"),
        id("bell"),
        id("noteblock"),
        id("copper_bulb"),
        id("chest"),
        id("hopper"),
        with("unpowered_repeater", "repeater_delay", StateValue::Int(2)),
        id("unpowered_repeater"),
        id("unpowered_comparator"),
        with(
            "unpowered_comparator",
            "output_subtract_bit",
            StateValue::Byte(1),
        ),
    ];
    let mut acted = 0;
    for seed in 0..24 {
        let mut rng = StdRng::seed_from_u64(seed);
        let mut cell = Cell::new(Redstone::new(table()));
        // Around the corner of four chunks, so that circuits end at and cross the borders.
        let spot = |rng: &mut StdRng| {
            IVec3::new(
                rng.gen_range(-9..9),
                rng.gen_range(0..3),
                rng.gen_range(-9..9),
            )
        };
        for _ in 0..260 {
            let state = palette[rng.gen_range(0..palette.len())];
            cell.set(spot(&mut rng), state, rng.gen_bool(0.5));
        }
        for tick in 0..160 {
            // Then it is left alone for a while, to come to rest.
            if tick % 40 < 12 {
                let state = palette[rng.gen_range(0..palette.len())];
                cell.set(spot(&mut rng), state, true);
                let filled = rng.gen_range(0..64);
                let chest = cell.containers.entry(spot(&mut rng)).or_default();
                chest.insert(0, (filled, 64));
            }
            let before = cell.blocks.clone();
            cell.step();
            acted += usize::from(before != cell.blocks);
        }
    }
    assert!(
        acted > 500,
        "the circuits did something in {acted} ticks only"
    );
}
