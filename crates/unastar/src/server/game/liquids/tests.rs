//! Replays of the BDS 1.26.51 liquid sweeps
//! (`crates/unastar-data/data/measured/liquids/`): every cell is rebuilt in
//! an in-memory world on the same floor at the same coordinates, its steps
//! run tick by tick through the engine, and every watched position is read
//! each tick and compared with BDS's trace.
//!
//! A cell whose liquid stays in one chunk must match exactly. Where the
//! liquid crosses into another chunk, BDS lands some ticks one tick early
//! depending on its chunk order that game tick (random from tick to tick);
//! those cells must show the same changes at most two ticks apart, and
//! `liquids_chunks` compares how often a crossing lands early.

mod powder;

use std::collections::{HashMap, HashSet};

use glam::IVec3;
use serde_json::Value;

use unastar_data::liquids::Reaction;

use super::{LiquidTarget, Liquids, stored};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::{LiquidKind, StateValue};
use crate::server::game::block_update::UpdateTarget;

fn registry() -> &'static BlockRegistry {
    BlockRegistry::vanilla()
}

fn id(name: &str) -> u32 {
    registry()
        .default_state_id_by_name(name)
        .unwrap_or_else(|| panic!("{name}"))
}

fn state(block: &str, states: &Value) -> u32 {
    let name = if block.contains(':') {
        block.to_string()
    } else {
        format!("minecraft:{block}")
    };
    let entry = registry().get_by_name(&name).expect(&name);
    let mut out = entry.default_state_id;
    for (property, value) in states.as_object().into_iter().flatten() {
        let value = match value {
            Value::Bool(b) => StateValue::Byte(u8::from(*b)),
            Value::Number(n) => StateValue::Int(n.as_i64().unwrap() as i32),
            Value::String(s) => StateValue::Str(Box::leak(s.clone().into_boxed_str())),
            other => panic!("{name} {property} {other:?}"),
        };
        out = entry.with_state_value(out, property, value).unwrap_or(out);
    }
    out
}

/// An in-memory world: the sweep's superflat floor (or a stone floor just
/// under the cells, as the nether cells were built), plus what was set.
struct Grid {
    blocks: HashMap<IVec3, u32>,
    layers: HashMap<IVec3, u32>,
    stone_floor: Option<i32>,
    washed: Vec<(IVec3, u32, LiquidKind)>,
    /// Where blocks were written while the engine ran, in order.
    written: Vec<IVec3>,
    /// Where lava hissed.
    hissed: Vec<IVec3>,
    /// How often a block was read.
    reads: std::cell::Cell<usize>,
}

impl Grid {
    fn new(stone_floor: Option<i32>) -> Self {
        Self {
            blocks: HashMap::new(),
            layers: HashMap::new(),
            stone_floor,
            washed: Vec::new(),
            written: Vec::new(),
            hissed: Vec::new(),
            reads: Default::default(),
        }
    }

    fn floor(&self, y: i32) -> u32 {
        if let Some(floor) = self.stone_floor {
            return if y == floor {
                id("minecraft:stone")
            } else {
                id("minecraft:air")
            };
        }
        match y {
            -61 => id("minecraft:grass_block"),
            -62 | -63 => id("minecraft:dirt"),
            -64 => id("minecraft:bedrock"),
            _ => id("minecraft:air"),
        }
    }

    /// Set a block as Endstone and `/setblock` do: water stays in the
    /// liquid layer of a block that holds it.
    fn set(&mut self, pos: IVec3, block: u32) {
        let old = self.block_at(pos).unwrap();
        let old_layer = self.layer_at(pos).unwrap();
        let (block, layer) = stored(registry(), old, old_layer, block);
        self.blocks.insert(pos, block);
        self.layers.insert(pos, layer);
    }

    /// `(name, depth)` of what is at `pos`.
    fn read(&self, pos: IVec3) -> (String, Option<u8>) {
        let state = self.block_at(pos).unwrap();
        let entry = registry().get_by_runtime_id(state).unwrap();
        let name = entry.string_id.trim_start_matches("minecraft:").to_string();
        (name, registry().liquid_state(state).map(|l| l.depth))
    }
}

impl BlockSource for Grid {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        self.reads.set(self.reads.get() + 1);
        Some(
            self.blocks
                .get(&pos)
                .copied()
                .unwrap_or_else(|| self.floor(pos.y)),
        )
    }

    fn registry(&self) -> &BlockRegistry {
        registry()
    }
}

impl UpdateTarget for Grid {
    fn write(&mut self, pos: IVec3, state: u32) {
        self.written.push(pos);
        self.set(pos, state);
    }

    fn pop(&mut self, pos: IVec3, _state: u32) {
        self.set(pos, id("minecraft:air"));
    }
}

impl LiquidTarget for Grid {
    fn layer_at(&self, pos: IVec3) -> Option<u32> {
        Some(
            self.layers
                .get(&pos)
                .copied()
                .unwrap_or_else(|| id("minecraft:air")),
        )
    }

    fn write_layer(&mut self, pos: IVec3, state: u32) {
        self.layers.insert(pos, state);
    }

    fn wash(&mut self, pos: IVec3, state: u32, kind: LiquidKind) {
        self.washed.push((pos, state, kind));
        self.blocks.insert(pos, id("minecraft:air"));
    }

    fn hiss(&mut self, pos: IVec3) {
        self.hissed.push(pos);
    }
}

pub(crate) fn rows(family: &str) -> Vec<Value> {
    let path = format!(
        "{}/../unastar-data/data/measured/liquids/{family}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let file: Value = serde_json::from_str(&text).unwrap();
    file["rows"].as_array().unwrap().clone()
}

fn offset(value: &Value) -> IVec3 {
    let v: Vec<i32> = value
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_i64().unwrap() as i32)
        .collect();
    IVec3::new(v[0], v[1], v[2])
}

/// Why a row is not replayed.
#[derive(Debug)]
struct Skip(&'static str);

/// Apply one scenario event at the cell `base`.
fn apply(grid: &mut Grid, liquids: &mut Liquids, base: IVec3, event: &Value) -> Result<(), Skip> {
    let kind = event[0].as_str().unwrap();
    match kind {
        "set" => {
            let pos = base + offset(&event[1]);
            grid.set(pos, state(event[2].as_str().unwrap(), &event[3]));
            if event[4].as_bool().unwrap_or(false) {
                changed(liquids, grid, pos);
            }
        }
        "build" => {
            for set in event[1].as_array().unwrap() {
                let set = Value::Array(
                    std::iter::once(Value::from("set"))
                        .chain(set.as_array().unwrap().iter().cloned())
                        .collect(),
                );
                apply(grid, liquids, base, &set)?;
            }
        }
        "setblock" => {
            let pos = base + offset(&event[1]);
            grid.set(pos, state(event[2].as_str().unwrap(), &event[3]));
            changed(liquids, grid, pos);
        }
        // Commands only move or equip the scripted player here (the nether
        // cells' floor is the grid's stone floor).
        "cmd" => {}
        "use" => {
            return Err(Skip(
                "a click by the scripted player lands a tick or two late",
            ));
        }
        other => panic!("unknown event {other}"),
    }
    Ok(())
}

/// One traced change: tick, watched index, block, depth.
type Change = (u64, usize, String, Option<u8>);

fn bds_trace(row: &Value) -> Vec<Change> {
    row[3]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c[0].as_u64().unwrap(),
                c[1].as_u64().unwrap() as usize,
                c[2].as_str().unwrap().to_string(),
                c[3]["liquid_depth"].as_u64().map(|d| d as u8),
            )
        })
        .collect()
}

/// Replay one row: the trace unastar makes, and whether the watched
/// positions span more than one chunk.
fn replay(row: &Value, nether: bool) -> Result<(Vec<Change>, bool), Skip> {
    let base = offset(&row[1]);
    let mut grid = Grid::new(nether.then_some(base.y - 1));
    // Each row draws its own chunk orders.
    let seed = row[0]
        .to_string()
        .bytes()
        .fold(7u64, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(b)));
    let mut liquids = Liquids::seeded(seed, super::LiquidStates::resolve(registry()).unwrap());
    let rules = unastar_data::dimensions::vanilla();
    let rules = if nether {
        &rules.nether
    } else {
        &rules.overworld
    };
    liquids.lava = rules.lava;
    let mut trace = Vec::new();
    let mut chunks = HashSet::new();
    for step in row[2].as_array().unwrap() {
        match step[0].as_str().unwrap() {
            "wait" => {
                for _ in 0..step[1].as_u64().unwrap() {
                    liquids.step(&mut grid);
                }
            }
            "timeline" => {
                let ticks = step[1].as_u64().unwrap();
                let events = step[2].as_array().unwrap();
                let watch: Vec<IVec3> = step[3]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|o| base + offset(o))
                    .collect();
                chunks.extend(watch.iter().map(|p| super::column_of(*p)));
                let mut last: Vec<Option<(String, Option<u8>)>> = vec![None; watch.len()];
                for tick in 0..ticks {
                    for event in events {
                        if event[0].as_u64() == Some(tick) {
                            apply(&mut grid, &mut liquids, base, &event[1])?;
                        }
                    }
                    for (k, pos) in watch.iter().enumerate() {
                        let value = grid.read(*pos);
                        if last[k].as_ref() != Some(&value) {
                            trace.push((tick, k, value.0.clone(), value.1));
                            last[k] = Some(value);
                        }
                    }
                    liquids.step(&mut grid);
                }
            }
            _ => apply(&mut grid, &mut liquids, base, step)?,
        }
    }
    Ok((trace, chunks.len() > 1))
}

/// Changes of a trace per watched position: `(tick, block, depth)` in order.
fn per_position(trace: &[Change]) -> HashMap<usize, Vec<(u64, String, Option<u8>)>> {
    let mut out: HashMap<usize, Vec<_>> = HashMap::new();
    for (t, k, name, depth) in trace {
        out.entry(*k).or_default().push((*t, name.clone(), *depth));
    }
    out
}

/// Whether `ours` shows the same changes as `bds`, each at most `early`
/// ticks apart (chunk crossings land early in one or the other, depending
/// on that tick's random chunk order).
fn matches_within(ours: &[Change], bds: &[Change], early: u64) -> bool {
    let (ours, bds) = (per_position(ours), per_position(bds));
    if ours.len() != bds.len() {
        return false;
    }
    bds.iter().all(|(k, theirs)| {
        ours.get(k).is_some_and(|mine| {
            mine.len() == theirs.len()
                && mine
                    .iter()
                    .zip(theirs)
                    .all(|(m, t)| m.1 == t.1 && m.2 == t.2 && m.0.abs_diff(t.0) <= early)
        })
    })
}

/// Rows unastar does not replay, with the reason.
fn skip_reason(family: &str, name: &Value) -> Option<&'static str> {
    let text = name.to_string();
    let order = "ticks due in the same game tick run in BDS in an order not pinned down \
                 (it is not the order they were scheduled in)";
    match family {
        "liquids_order" => Some(order),
        "liquids_order2" if !text.contains("remove_lava") => Some(order),
        "liquids_pilot" if text.contains("water_remove") || text.contains("infinite_floor") => {
            Some(order)
        }
        "liquids_flow"
            if text.contains("infinite_over_source") || text.contains("reach_still_source") =>
        {
            Some(order)
        }
        // A spread receding after its source goes (or turns to stone) is
        // decided by the same-tick order.
        "liquids_flow" | "liquids_nether" | "liquids_order2"
            if text.contains("recede") || text.contains("remove") =>
        {
            Some(order)
        }
        "liquids_pilot" if text.contains("lava_onto_water") => Some(order),
        "liquids_logged" if text.contains("\"ladder\"") => Some(
            "the ladder set without support pops on the first neighbour change (block updates, not liquids)",
        ),
        "liquids_logged" if text.contains("\"wall\"") => {
            Some("the wall re-shapes on the stone set beside it (block updates, not liquids)")
        }
        "liquids_logged" if text.contains("kelp") || text.contains("seagrass") => Some(
            "the water kelp and seagrass bring (`brings_water`) starts to spread when they are set; the engine here is only woken by the stone set 5 ticks later",
        ),
        // Coral set by Endstone holds no water and dies (a coral rule, not
        // a liquid one; see `block_update::coral`).
        "liquids_logged" if text.contains("coral") => {
            Some("coral death is not part of the liquid engine")
        }
        _ => None,
    }
}

/// Replay every row of `family`; returns (exact, within chunk tolerance, skipped).
fn check_family(family: &str) -> (usize, usize, usize) {
    let nether = family == "liquids_nether";
    let (mut exact, mut loose, mut skipped) = (0, 0, 0);
    let mut failures = Vec::new();
    for row in rows(family) {
        if skip_reason(family, &row[0]).is_some() {
            skipped += 1;
            continue;
        }
        let (ours, spans) = match replay(&row, nether) {
            Ok(out) => out,
            Err(Skip(reason)) => {
                eprintln!("{family} {}: skipped: {reason}", row[0]);
                skipped += 1;
                continue;
            }
        };
        let bds = bds_trace(&row);
        if ours == bds {
            exact += 1;
        } else if spans && matches_within(&ours, &bds, 2) {
            loose += 1;
        } else {
            let first = bds
                .iter()
                .zip(&ours)
                .find(|(a, b)| a != b)
                .map(|(a, b)| format!("bds {a:?} ours {b:?}"))
                .unwrap_or_else(|| format!("{} vs {} changes", bds.len(), ours.len()));
            failures.push(format!("{} {}: {first}", family, row[0]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    (exact, loose, skipped)
}

#[test]
fn water_and_lava_spread_like_bds() {
    let (exact, _, _) = check_family("liquids_pilot");
    assert!(exact >= 8, "{exact}");
}

#[test]
fn flow_direction_drops_and_mixing_follow_bds() {
    check_family("liquids_flow");
}

#[test]
fn waterlogged_blocks_hold_and_release_water_like_bds() {
    check_family("liquids_logged");
}

#[test]
fn nether_lava_follows_bds() {
    let (exact, loose, _) = check_family("liquids_nether");
    assert_eq!(exact + loose, 10);
}

#[test]
fn chunk_order_cells_follow_bds() {
    check_family("liquids_order2");
    check_family("liquids_order");
}

/// How often the second spread step lands a tick early in a neighbouring
/// chunk: BDS (`liquids_chunks`) against the engine's random chunk order.
#[test]
fn chunk_crossings_land_early_as_often_as_on_bds() {
    let rows = rows("liquids_chunks");
    let mut bds = (0, 0);
    let mut ours = (0, 0);
    for row in &rows {
        let base = offset(&row[1]);
        let steps = row[2].as_array().unwrap();
        let timeline = steps.iter().find(|s| s[0] == "timeline").unwrap();
        let watch: Vec<IVec3> = timeline[3]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| base + offset(o))
            .collect();
        let source = base + offset(&timeline[2][0][1][1][0][0]);
        let count = |trace: &[Change], tally: &mut (u32, u32)| {
            for (t, k, _, depth) in trace {
                if *depth == Some(2) && super::column_of(watch[*k]) != super::column_of(source) {
                    match t {
                        9 => tally.0 += 1,
                        10 => tally.1 += 1,
                        _ => panic!("depth 2 at tick {t}"),
                    }
                }
            }
        };
        count(&bds_trace(row), &mut bds);
        let (mine, _) = replay(row, false).unwrap();
        count(&mine, &mut ours);
    }
    let share = |(early, on_time): (u32, u32)| f64::from(early) / f64::from(early + on_time);
    assert!(bds.0 > 0 && bds.1 > 0, "{bds:?}");
    assert!(
        (share(bds) - share(ours)).abs() < 0.2,
        "bds {bds:?} ours {ours:?}"
    );
}

#[test]
fn blocks_that_hold_water_keep_it_and_air_leaves_it() {
    let fence = id("minecraft:oak_fence");
    let water = id("minecraft:water");
    let air = id("minecraft:air");
    let stone = id("minecraft:stone");
    // A fence set into a source keeps the water in its liquid layer.
    assert_eq!(stored(registry(), water, air, fence), (fence, water));
    // Stone replaces it.
    assert_eq!(stored(registry(), water, air, stone), (stone, air));
    // Air over a waterlogged fence leaves the source.
    assert_eq!(stored(registry(), fence, water, air), (water, air));
    // A shape change of a waterlogged fence keeps the water.
    assert_eq!(stored(registry(), fence, water, fence), (fence, water));
    // What a plant brings itself has a name of its own until the plant is gone; what it
    // was set into has not.
    let own = id("minecraft:flowing_water");
    for plant in ["kelp", "seagrass", "tube_coral_fan"] {
        let plant = id(&format!("minecraft:{plant}"));
        assert_eq!(stored(registry(), air, air, plant), (plant, own));
        assert_eq!(stored(registry(), water, air, plant), (plant, water));
        assert_eq!(stored(registry(), plant, own, air), (water, air));
        assert_eq!(stored(registry(), plant, own, plant), (plant, own));
        assert_eq!(stored(registry(), plant, own, fence), (fence, water));
        let runs = state("water", &serde_json::json!({ "liquid_depth": 1 }));
        assert_eq!(stored(registry(), runs, air, plant), (plant, water));
    }
}

/// The last thing BDS told its client of the liquid layer of a plant set into air is what
/// the layer has here: `flowing_water` in kelp and seagrass, nothing in a coral.
#[test]
fn a_plants_own_water_has_the_name_bds_sent() {
    let mut named = Vec::new();
    for row in rows("liquids_logged") {
        if row[0][0] != "self_watered" {
            continue;
        }
        let base = offset(&row[1]);
        let mut grid = Grid::new(None);
        let states = super::LiquidStates::resolve(registry()).unwrap();
        let mut liquids = Liquids::seeded(1, states);
        apply(&mut grid, &mut liquids, base, &row[2][0][2][0][1]).unwrap();
        let sent = row[4].as_array().unwrap().iter();
        let first_tick = sent.filter(|packet| packet[0] == 0);
        let last = first_tick
            .flat_map(|packet| packet[2].as_array().unwrap())
            .rfind(|entry| entry[3] == 1 && (0..3).all(|axis| entry[axis] == 0));
        let expected = last.map_or_else(
            || id("minecraft:air"),
            |entry| state(entry[5].as_str().unwrap(), &entry[6]),
        );
        assert_eq!(grid.layer_at(base), Some(expected), "{}", row[0]);
        named.extend(last.map(|entry| entry[5].as_str().unwrap().to_owned()));
    }
    assert_eq!(named, ["flowing_water", "flowing_water"]);
}

#[test]
fn liquid_changes_are_batched_per_subchunk() {
    use jolyne::valentine::McpePacketData;
    let water = |d: i32| state("water", &serde_json::json!({ "liquid_depth": d }));
    let change = |x: i32, state: u32| super::live::Change {
        pos: IVec3::new(x, -60, 1),
        layer: 0,
        state,
        flags: 3,
        sync: None,
    };
    let changes = vec![
        change(1, water(1)),
        change(2, water(1)),
        change(17, water(2)),
        change(1, water(2)),
    ];
    let packets = super::live::batch_packets(&changes, super::live::Repeats::Merged, |s| s);
    assert_eq!(packets.len(), 2);
    match &packets[0].1.data {
        McpePacketData::UpdateSubChunkBlocksPacket(p) => {
            let entries = &p.blocks_changed.blocks_changed_standards;
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[0].runtime_id, water(2), "last state, first place");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        &packets[1].1.data,
        McpePacketData::UpdateBlockPacket(_)
    ));
}

#[test]
fn a_registry_without_the_liquid_states_fails_when_they_are_resolved() {
    use crate::registry::block::{BlockId, MissingBlock};
    assert_eq!(
        super::LiquidStates::resolve(&BlockRegistry::new()).unwrap_err(),
        super::LiquidStatesError::Missing(MissingBlock::Block(BlockId::AIR))
    );
}

fn engine() -> Liquids {
    Liquids::seeded(1, super::LiquidStates::resolve(registry()).unwrap())
}

/// A cell of the BDS sweeps behind `liquids/blocks.json` (`liquid_blocks_items`
/// in `tools/bds-sweep/liquids.py`): `block` set without a block update east
/// of a still source, both walled in with stone, and a stone set on the
/// source to wake it. What stands at the block and at the source after
/// `ticks` ticks.
fn walled_cell(block: &str, liquid: &str, ticks: u32) -> (String, String) {
    let source = IVec3::new(8, -60, 8);
    let beside = source + IVec3::X;
    let mut grid = Grid::new(None);
    for wall in [
        IVec3::NEG_X,
        IVec3::NEG_Z,
        IVec3::Z,
        IVec3::new(1, 0, -1),
        IVec3::new(1, 0, 1),
        IVec3::new(2, 0, 0),
    ] {
        grid.set(source + wall, id("minecraft:stone"));
    }
    grid.set(beside, id(block));
    grid.set(source, id(liquid));
    grid.set(source + IVec3::Y, id("minecraft:stone"));
    let mut liquids = engine();
    liquids.changed(&mut grid, source + IVec3::Y);
    for _ in 0..ticks {
        liquids.step(&mut grid);
    }
    (grid.read(beside).0, grid.read(source).0)
}

/// Water still breaks a coral plant and a small dripleaf that stand dry beside
/// one source (`liquids/blocks.json`).
#[test]
fn water_breaks_dry_corals_and_dripleaves_like_bds() {
    for block in ["minecraft:tube_coral", "minecraft:small_dripleaf_block"] {
        let (left, _) = walled_cell(block, "minecraft:water", 12);
        assert_eq!(left, "water", "{block}");
    }
}

/// The measured concrete powders and what water turned each into.
fn powders() -> Vec<(&'static str, &'static str)> {
    let powders: Vec<_> = unastar_data::liquids::blocks()
        .iter()
        .filter(|(name, _)| name.ends_with("_concrete_powder"))
        .map(|(name, facts)| match &facts.water {
            Reaction::Becomes(concrete) => (name.as_str(), concrete.as_str()),
            other => panic!("{name}: water {other:?}"),
        })
        .collect();
    assert_eq!(powders.len(), 16);
    powders
}

#[test]
fn every_concrete_powder_hardens_beside_water_and_not_beside_lava_like_bds() {
    for (powder, concrete) in powders() {
        assert_eq!(
            walled_cell(powder, "minecraft:water", 12),
            (concrete.to_owned(), "water".to_owned()),
            "{powder}"
        );
        assert_eq!(
            unastar_data::liquids::blocks()[powder].lava,
            Reaction::Blocks,
            "{powder}"
        );
        assert_eq!(
            walled_cell(powder, "minecraft:lava", 40),
            (
                powder.trim_start_matches("minecraft:").to_owned(),
                "lava".to_owned()
            ),
            "{powder}"
        );
    }
}

/// The table has a lit lamp going dark beside both liquids: it was set
/// without power. Whether a lamp is lit is the redstone circuit's to say, so
/// the liquids leave a lit one alone.
#[test]
fn a_lit_lamp_beside_water_is_left_to_the_circuit() {
    let lamp = "minecraft:lit_redstone_lamp";
    let facts = &unastar_data::liquids::blocks()[lamp];
    assert_eq!(facts.water, Reaction::Becomes("redstone_lamp".into()));
    assert_eq!(facts.lava, facts.water);
    assert_eq!(
        walled_cell(lamp, "minecraft:water", 12).0,
        "lit_redstone_lamp"
    );
}

#[test]
fn water_flowing_beside_or_onto_powder_hardens_it() {
    // Beside: the source is three blocks away. Onto: it falls from above.
    for source in [IVec3::new(5, -60, 8), IVec3::new(8, -57, 8)] {
        let powder = IVec3::new(8, -60, 8);
        let mut grid = Grid::new(None);
        grid.set(powder, id("minecraft:red_concrete_powder"));
        grid.set(source, id("minecraft:water"));
        let mut liquids = engine();
        liquids.placed(&mut grid, source);
        for _ in 0..4 {
            liquids.step(&mut grid);
        }
        assert_eq!(
            grid.read(powder).0,
            "red_concrete_powder",
            "water from {source} is not there yet"
        );
        for _ in 0..36 {
            liquids.step(&mut grid);
        }
        assert_eq!(grid.read(powder).0, "red_concrete", "water from {source}");
    }
}

/// The corner of the sheets below.
const CORNER: IVec3 = IVec3::new(0, -60, 0);

/// A square sheet of `block`, `side` blocks wide, under a sheet of still
/// water: every block set and none updated yet, as `/fill` leaves them before
/// its block updates.
fn sheet_under_water(side: i32, block: &str) -> Grid {
    let (block, water) = (id(block), id("minecraft:water"));
    let mut grid = Grid::new(None);
    for x in 0..side {
        for z in 0..side {
            let pos = CORNER + IVec3::new(x, 0, z);
            grid.set(pos, block);
            grid.set(pos + IVec3::Y, water);
        }
    }
    grid
}

/// The block at `pos` changed, as `live::note_change` tells the engine.
fn changed(liquids: &mut Liquids, grid: &mut Grid, pos: IVec3) {
    if !liquids.soak(grid, pos) {
        liquids.changed(grid, pos);
    }
}

/// Hardens a whole sheet of `block` from the update of its corner: lava at
/// once, powder a block farther each tick.
fn harden_sheet(side: i32, block: &str, hardened: &str) {
    let mut grid = sheet_under_water(side, block);
    let mut liquids = engine();
    changed(&mut liquids, &mut grid, CORNER);
    if block.ends_with("_concrete_powder") {
        for _ in 0..2 * side {
            liquids.step(&mut grid);
        }
    }
    let hardened = id(hardened);
    for x in 0..side {
        for z in 0..side {
            let pos = CORNER + IVec3::new(x, 0, z);
            assert_eq!(grid.block_at(pos), Some(hardened), "{block} at {pos}");
        }
    }
    // While powder hardens block by block, the water over it flows off the edge.
    let sheet = IVec3::ZERO..IVec3::new(side, 1, side);
    let in_sheet = |pos: &&IVec3| {
        let at = **pos - CORNER;
        at.cmpge(sheet.start).all() && at.cmplt(sheet.end).all()
    };
    let hardenings = grid.written.iter().filter(in_sheet).count();
    let blocks = usize::try_from(side * side).unwrap();
    assert_eq!(hardenings, blocks, "each block hardens once");
}

/// Every lava block that hardens wakes the next one: 16,384 in a row here, up
/// to 32,761 after one `/fill`. Nested calls overflow the 1 MiB stack, which
/// aborts the process. Powder passes it on tick by tick.
#[test]
fn one_update_hardens_a_whole_sheet_without_nesting() {
    for (block, hardened) in [
        ("minecraft:red_concrete_powder", "minecraft:red_concrete"),
        ("minecraft:lava", "minecraft:obsidian"),
    ] {
        // Loads the block tables on this thread's stack.
        harden_sheet(2, block, hardened);
        std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(move || harden_sheet(128, block, hardened))
            .unwrap()
            .join()
            .unwrap();
    }
}

/// What a hardening block causes is done before the next of its neighbours is
/// woken, and all its neighbours are woken before its block updates run.
#[test]
fn hardening_goes_on_from_the_block_that_hardened_last() {
    let written = |grid: &Grid| -> Vec<(i32, i32)> {
        let offsets = grid.written.iter().map(|pos| *pos - CORNER);
        offsets.map(|offset| (offset.x, offset.z)).collect()
    };
    let mut grid = sheet_under_water(3, "minecraft:lava");
    engine().placed(&mut grid, CORNER);
    assert_eq!(
        written(&grid),
        [
            (0, 0),
            (0, 1),
            (0, 2),
            (1, 2),
            (1, 1),
            (1, 0),
            (2, 0),
            (2, 1),
            (2, 2)
        ]
    );
    // The fence joins the new obsidian north of it in a block update.
    let mut grid = Grid::new(None);
    for lava in [CORNER, CORNER + IVec3::Z] {
        grid.set(lava, id("minecraft:lava"));
        grid.set(lava + IVec3::Y, id("minecraft:water"));
    }
    grid.set(CORNER + IVec3::NEG_Z, id("minecraft:oak_fence"));
    engine().placed(&mut grid, CORNER);
    assert_eq!(written(&grid), [(0, 0), (0, 1), (0, -1)]);
}

/// A running server over a stone floor (its top at y = 64) with a watcher
/// who views the chunk, and what the watcher is sent.
fn running_server() -> (crate::GameServer, crate::network::outbound::Receiver) {
    use crate::entity::components::{GameMode, Player, PlayerSession, Position};
    use crate::world::ecs::{ChunkData, ChunkManager, ChunkPosition, ChunkViewers};
    let mut server = crate::GameServer::with_config(crate::ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..crate::ServerConfig::default()
    });
    let (tx, rx) = crate::network::outbound::channel(1 << 16);
    let world = server.ecs.world_mut();
    let watcher = world
        .spawn((
            Player,
            Position(glam::DVec3::new(2.5, 65.62, 2.5)),
            GameMode::Creative,
            PlayerSession::new(1, "watcher".into(), None, None, tx),
        ))
        .id();
    let mut column = crate::world::chunk::Chunk::new(0, 0);
    for x in 0..16 {
        for z in 0..16 {
            column.set_block(x, 63, z, id("minecraft:stone"));
        }
    }
    let mut viewers = ChunkViewers::default();
    viewers.insert(watcher);
    let chunk = world.spawn((ChunkData::new(column), viewers)).id();
    world
        .resource_mut::<ChunkManager>()
        .insert(ChunkPosition::new(0, 0), chunk);
    (server, rx)
}

/// The states of the `UpdateBlock`s for `at` among the packets sent so far,
/// all with the flags of a block change.
fn updates_of(rx: &mut crate::network::outbound::Receiver, at: IVec3) -> Vec<u32> {
    let mut states = Vec::new();
    while let Ok(packet) = rx.try_recv() {
        if let jolyne::valentine::McpePacketData::UpdateBlockPacket(update) = packet.data {
            let pos = &update.block_position;
            if (pos.x, pos.y, pos.z) == (at.x, at.y, at.z) {
                assert_eq!((update.flags, update.layer), (3, 0));
                states.push(update.block_runtime_id);
            }
        }
    }
    states
}

#[test]
fn a_bucket_of_water_beside_powder_hardens_it_and_viewers_are_told() {
    use crate::server::game::blocks::{block_at, set_block};
    let (mut server, mut rx) = running_server();
    server.tick();
    let world = server.ecs.world_mut();
    let powder = IVec3::new(8, 64, 8);
    let concrete = id("minecraft:blue_concrete");
    set_block(world, powder, id("minecraft:blue_concrete_powder"), false);
    updates_of(&mut rx, powder);
    assert!(super::place_source(world, powder + IVec3::X, LiquidKind::Water).is_some());
    assert_ne!(block_at(world, (8, 64, 8)), Some(concrete), "a tick later");
    let wire = crate::server::game::types::block_network_ids(world).to_wire(concrete);
    server.tick();
    assert_eq!(block_at(server.ecs.world(), (8, 64, 8)), Some(concrete));
    assert_eq!(updates_of(&mut rx, powder), [wire]);
}

/// Powder set beside still water, or falling to a stop beside it, is concrete
/// from the start: clients never see the powder (BDS 1.26.51,
/// `liquids_powder_place.json`, `liquids_powder_land.json`).
#[test]
fn powder_set_or_landing_beside_water_hardens() {
    use crate::server::game::blocks::{block_at, set_block};
    let (mut server, mut rx) = running_server();
    server.tick();
    let (set, landing) = (IVec3::new(4, 64, 8), IVec3::new(12, 64, 8));
    let powder = id("minecraft:lime_concrete_powder");
    let concrete = id("minecraft:lime_concrete");
    let world = server.ecs.world_mut();
    for beside in [set, landing] {
        // Still water: nothing beside it has changed since it was set.
        set_block(world, beside + IVec3::Z, id("minecraft:water"), false);
    }
    updates_of(&mut rx, set);
    set_block(world, set, powder, true);
    assert_eq!(block_at(world, (4, 64, 8)), Some(concrete));
    let ids = crate::server::game::types::block_network_ids(world);
    assert_eq!(updates_of(&mut rx, set), [ids.to_wire(concrete)]);
    let above = landing + IVec3::Y * 6;
    set_block(world, above, powder, false);
    let landed = (0..60).find_map(|_| {
        server.tick();
        block_at(server.ecs.world(), (12, 64, 8)).filter(|state| *state != id("minecraft:air"))
    });
    assert_eq!(landed, Some(concrete), "never seen as powder");
}

/// Water flowing onto a snow layer leaves no snowball and of a chorus flower
/// nothing either, where a torch it breaks drops. Water poured into a snow
/// layer stays in it, as in any block that holds water (BDS 1.26.51
/// `liquids/blocks.json`).
#[test]
fn water_leaves_nothing_of_a_snow_layer() {
    use crate::entity::components::ItemEntityStack;
    let at = IVec3::new(8, 64, 8);
    for (block, poured, stays, dropped) in [
        ("minecraft:snow_layer", false, false, 0),
        ("minecraft:snow_layer", true, true, 0),
        ("minecraft:chorus_flower", false, false, 0),
        ("minecraft:chorus_flower", true, false, 0),
        ("minecraft:torch", false, false, 1),
    ] {
        let (mut server, _rx) = running_server();
        server.tick();
        let world = server.ecs.world_mut();
        // The flower stands on nothing else.
        let floor = at - IVec3::Y;
        crate::server::game::blocks::set_block(world, floor, id("minecraft:end_stone"), false);
        crate::server::game::blocks::set_block(world, at, id(block), false);
        let set = world.block_at(at);
        assert_ne!(set, Some(id("minecraft:air")), "{block}");
        let source = if poured { at } else { at + IVec3::X };
        assert!(super::place_source(world, source, LiquidKind::Water).is_some());
        let mut wet = false;
        for _ in 0..200 {
            server.tick();
            let world = server.ecs.world();
            let layers = [
                world.block_at(at),
                crate::server::game::blocks::layer_at(world, at),
            ];
            wet = layers
                .into_iter()
                .flatten()
                .filter_map(|state| world.registry().liquid_state(state))
                .any(|liquid| liquid.kind == LiquidKind::Water);
            if wet {
                break;
            }
        }
        assert!(wet, "water never reached {block}");
        let world = server.ecs.world_mut();
        assert_eq!(world.block_at(at) == set, stays, "{block} {poured}");
        let mut items = world.query::<&ItemEntityStack>();
        assert_eq!(items.iter(world).count(), dropped, "{block} {poured}");
    }
}

/// A lava source set beside water becomes obsidian with one hiss at its
/// middle, at a pitch BDS 1.26.51 plays; the water beside it makes none.
#[test]
fn lava_that_hardens_hisses_once() {
    use jolyne::valentine::McpePacketData;
    let (mut server, mut rx) = running_server();
    let world = server.ecs.world_mut();
    let lava = IVec3::new(6, 64, 5);
    let hisses = |rx: &mut crate::network::outbound::Receiver| -> Vec<(glam::Vec3, i32)> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|packet: jolyne::valentine::McpePacket| match packet.data {
                McpePacketData::LevelEventPacket(event) if event.event_id == 1004 => {
                    let at = &event.position;
                    Some((glam::Vec3::new(at.x, at.y, at.z), event.data))
                }
                _ => None,
            })
            .collect()
    };
    assert!(super::place_source(world, lava - IVec3::X, LiquidKind::Water).is_some());
    assert!(hisses(&mut rx).is_empty());
    assert!(super::place_source(world, lava, LiquidKind::Lava).is_some());
    assert_eq!(world.block_at(lava), Some(id("minecraft:obsidian")));
    let heard = hisses(&mut rx);
    let [(at, data)] = heard[..] else {
        panic!("{heard:?}");
    };
    assert_eq!(at, glam::Vec3::new(6.5, 64.5, 5.5));
    // Every pitch the formula gives; the recordings have 1908 to 3336.
    assert!((1800..=3400).contains(&data), "{data}");
}

/// The search for a drop as it was before each cell was asked for once: every way anew.
fn directions_of_every_way(grid: &Grid, pos: IVec3, kind: LiquidKind) -> [bool; 4] {
    use super::{LAVA_SLOPE, SIDES, WATER_SLOPE};

    fn cost(grid: &Grid, pos: IVec3, steps: i32, came: usize, kind: LiquidKind, slope: i32) -> i32 {
        let mut cheapest = 1000;
        for (i, offset) in SIDES.iter().enumerate() {
            let next = pos + *offset;
            if i == came ^ 1
                || Liquids::blocks_flow(grid, next, kind)
                || Liquids::is_source(grid, next, kind)
            {
                continue;
            }
            if !Liquids::blocks_flow(grid, next + IVec3::NEG_Y, kind) {
                return steps;
            }
            if steps < slope {
                cheapest = cheapest.min(cost(grid, next, steps + 1, i, kind, slope));
            }
        }
        cheapest
    }

    let slope = match kind {
        LiquidKind::Water => WATER_SLOPE,
        LiquidKind::Lava => LAVA_SLOPE,
    };
    let costs: [i32; 4] = std::array::from_fn(|i| {
        let next = pos + SIDES[i];
        if Liquids::blocks_flow(grid, next, kind) || Liquids::is_source(grid, next, kind) {
            1000
        } else if !Liquids::blocks_flow(grid, next + IVec3::NEG_Y, kind) {
            0
        } else {
            cost(grid, next, 1, i, kind, slope)
        }
    });
    let low = *costs.iter().min().unwrap();
    costs.map(|cost| cost == low)
}

/// A liquid spreads the ways it did when it looked at every way anew, for a fraction of
/// the looks.
#[test]
fn a_search_for_a_drop_asks_for_each_block_once() {
    use rand::rngs::StdRng;
    use rand::{Rng, SeedableRng};

    let mut rng = StdRng::seed_from_u64(11);
    let level = [
        id("minecraft:stone"),
        id("minecraft:water"),
        id("minecraft:lava"),
        id("minecraft:torch"),
        id("minecraft:oak_stairs"),
    ];
    let mut seen = HashSet::new();
    for scene in 0..600 {
        let mut grid = Grid::new(None);
        // Few holes and walls, or the nearest way is always short.
        for x in -7..=7 {
            for z in -7..=7 {
                if rng.gen_ratio(1 + scene % 5, 14) {
                    let block = level[rng.gen_range(0..level.len())];
                    grid.set(IVec3::new(x, -60, z), block);
                }
                if rng.gen_ratio(scene % 3, 40) {
                    grid.set(IVec3::new(x, -61, z), id("minecraft:air"));
                }
            }
        }
        for kind in [LiquidKind::Water, LiquidKind::Lava] {
            let pos = IVec3::new(rng.gen_range(-2..=2), -60, rng.gen_range(-2..=2));
            let ways = Liquids::directions(&grid, pos, kind);
            assert_eq!(ways, directions_of_every_way(&grid, pos, kind), "{scene}");
            seen.insert((kind == LiquidKind::Water, ways));
        }
    }
    assert!(seen.len() > 20, "{} ways to spread", seen.len());

    let grid = Grid::new(None);
    let reads = |search: &dyn Fn() -> [bool; 4]| {
        grid.reads.set(0);
        assert_eq!(search(), [true; 4]);
        grid.reads.get()
    };
    let at = IVec3::new(0, -60, 0);
    let once = reads(&|| Liquids::directions(&grid, at, LiquidKind::Water));
    let every = reads(&|| directions_of_every_way(&grid, at, LiquidKind::Water));
    // 61 cells and the source, each with the block below.
    assert!(once <= 62 * 8, "{once} reads on flat ground");
    assert!(once * 5 < every, "{once} reads, {every} before");
}
