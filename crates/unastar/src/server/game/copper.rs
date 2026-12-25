//! Copper blocks: how they age, what an axe scrapes and what honeycomb waxes,
//! resolved once from the block registry for random ticks
//! ([`super::random_ticks`]) and item use ([`super::item_use::on_block`]).
//!
//! Every copper block is a family member: a base block (`copper_block`,
//! `cut_copper_stairs`, `lightning_rod`, ...), an oxidation stage (none,
//! `exposed_`, `weathered_`, `oxidized_`) and whether it is `waxed_`. The
//! registry's names spell those out (the unaged, unwaxed `copper_block` is
//! `exposed_copper`/`waxed_copper` with the stage or wax prefix), so the
//! relations below are derived from registered names when the registry
//! loads and kept by block id; a relation exists only when both blocks are
//! registered.

use std::collections::HashMap;
use std::sync::LazyLock;

use glam::IVec3;

use crate::entity::mob::constants::DOOR_UPPER_STATE;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockEntry, StateValue};

/// Oxidation stages, youngest first, by name prefix.
const STAGES: [&str; 4] = ["", "exposed_", "weathered_", "oxidized_"];
/// The age of oxidised copper, which ages no further.
pub(crate) const OXIDISED: u8 = (STAGES.len() - 1) as u8;
const WAXED: &str = "waxed_";
/// The unaged, unwaxed copper block, named apart from its family.
const COPPER_BLOCK: &str = "copper_block";
/// What `COPPER_BLOCK` is called after a stage or wax prefix.
const COPPER_BLOCK_PREFIXED: &str = "copper";
/// Families an axe and honeycomb leave alone: copper golem statues, which were
/// not measured. They age like the others (BDS random tick fields). A copper
/// chest opens instead, unless the player sneaks.
const LEFT_ALONE: [&str; 1] = ["copper_golem_statue"];

/// What an axe does to a copper block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scrape {
    /// Removes the wax: the same stage unwaxed.
    WaxOff(u32),
    /// Removes one oxidation stage.
    Deoxidize(u32),
}

impl Scrape {
    /// The block id the scrape turns the block into.
    pub(crate) fn into_block(self) -> u32 {
        match self {
            Self::WaxOff(id) | Self::Deoxidize(id) => id,
        }
    }
}

#[derive(Default)]
struct Relations {
    /// Unwaxed block id to its age in stages.
    age: HashMap<u32, u8>,
    /// Unwaxed block id to the block one stage older.
    older: HashMap<u32, u32>,
    /// Block id to what an axe makes of it.
    scrape: HashMap<u32, Scrape>,
    /// Unwaxed block id to its waxed block id.
    wax: HashMap<u32, u32>,
}

/// A registered name's family member: base, stage index, waxed.
fn member(name: &str) -> Option<(String, usize, bool)> {
    let base = name.strip_prefix("minecraft:")?;
    let (base, waxed) = match base.strip_prefix(WAXED) {
        Some(rest) => (rest, true),
        None => (base, false),
    };
    let (stage, base) = STAGES
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(stage, prefix)| Some((stage, base.strip_prefix(prefix)?)))
        .unwrap_or((0, base));
    let base = if base == COPPER_BLOCK_PREFIXED && (stage > 0 || waxed) {
        COPPER_BLOCK
    } else {
        base
    };
    Some((base.to_owned(), stage, waxed))
}

/// The registered name of a family member.
fn name(base: &str, stage: usize, waxed: bool) -> String {
    let base = if base == COPPER_BLOCK && (stage > 0 || waxed) {
        COPPER_BLOCK_PREFIXED
    } else {
        base
    };
    let wax = if waxed { WAXED } else { "" };
    format!("minecraft:{wax}{}{base}", STAGES[stage])
}

fn relations(registry: &BlockRegistry) -> Relations {
    let id = |name: &str| {
        registry
            .get_by_name(name)
            .map(|entry: &BlockEntry| entry.id)
    };
    let mut out = Relations::default();
    for entry in registry.iter() {
        let Some((base, stage, waxed)) = member(&entry.string_id) else {
            continue;
        };
        // Only names that round-trip are family members (`copper_ore` is
        // not: no `waxed_copper_ore` or `exposed_copper_ore` exists, so it
        // gains no relation below either).
        if name(&base, stage, waxed) != entry.string_id {
            continue;
        }
        let left_alone = LEFT_ALONE.contains(&base.as_str());
        if waxed {
            if !left_alone && let Some(unwaxed) = id(&name(&base, stage, false)) {
                out.scrape.insert(entry.id, Scrape::WaxOff(unwaxed));
            }
            continue;
        }
        let older = (stage + 1 < STAGES.len())
            .then(|| id(&name(&base, stage + 1, false)))
            .flatten();
        let younger = stage
            .checked_sub(1)
            .and_then(|stage| id(&name(&base, stage, false)));
        if older.is_some() || younger.is_some() {
            out.age.insert(entry.id, stage as u8);
        }
        if let Some(older) = older {
            out.older.insert(entry.id, older);
        }
        if left_alone {
            continue;
        }
        if let Some(waxed) = id(&name(&base, stage, true)) {
            out.wax.insert(entry.id, waxed);
        }
        if let Some(younger) = younger {
            out.scrape.insert(entry.id, Scrape::Deoxidize(younger));
        }
    }
    out
}

static VANILLA: LazyLock<Relations> = LazyLock::new(|| relations(BlockRegistry::vanilla()));

/// The oxidation stages `block_id` has aged by (0 to [`OXIDISED`]), if it is
/// unwaxed copper.
pub(crate) fn age(block_id: u32) -> Option<u8> {
    VANILLA.age.get(&block_id).copied()
}

/// The block `block_id` oxidises to, if it does.
pub(crate) fn older(block_id: u32) -> Option<u32> {
    VANILLA.older.get(&block_id).copied()
}

/// What an axe does to the block `block_id`, if anything.
pub(crate) fn scrape(block_id: u32) -> Option<Scrape> {
    VANILLA.scrape.get(&block_id).copied()
}

/// The waxed block honeycomb makes of `block_id`, if it waxes.
pub(crate) fn wax(block_id: u32) -> Option<u32> {
    VANILLA.wax.get(&block_id).copied()
}

/// When the copper block at `pos` is a door half about to become the state
/// `next`: the other half's position and the state it takes with it. Write
/// both before either updates its neighbours, or each half sees the other
/// gone and pops. `None` for every other block.
pub(crate) fn other_half(blocks: &impl BlockSource, pos: IVec3, next: u32) -> Option<(IVec3, u32)> {
    let registry = blocks.registry();
    let half = blocks.block_at(pos)?;
    let door = registry.get_by_runtime_id(half)?;
    let into = registry.get_by_runtime_id(next)?;
    let side = door.state_value(half, DOOR_UPPER_STATE)?;
    let at = if side == StateValue::Byte(0) {
        pos + IVec3::Y
    } else {
        pos - IVec3::Y
    };
    let other = blocks.block_at(at)?;
    let paired = (door.min_state_id..=door.max_state_id).contains(&other)
        && door.state_value(other, DOOR_UPPER_STATE) != Some(side);
    paired.then(|| (at, into.state_like(door, other)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(name: &str) -> u32 {
        BlockRegistry::vanilla().get_by_name(name).expect(name).id
    }

    #[test]
    fn axes_scrape_one_stage_or_the_wax() {
        for (from, to) in [
            ("minecraft:exposed_copper", "minecraft:copper_block"),
            ("minecraft:oxidized_copper", "minecraft:weathered_copper"),
            (
                "minecraft:weathered_cut_copper_stairs",
                "minecraft:exposed_cut_copper_stairs",
            ),
            ("minecraft:exposed_lightning_rod", "minecraft:lightning_rod"),
            ("minecraft:exposed_copper_bulb", "minecraft:copper_bulb"),
            ("minecraft:exposed_copper_chest", "minecraft:copper_chest"),
        ] {
            assert_eq!(scrape(id(from)), Some(Scrape::Deoxidize(id(to))), "{from}");
        }
        for (from, to) in [
            ("minecraft:waxed_copper", "minecraft:copper_block"),
            (
                "minecraft:waxed_oxidized_cut_copper_slab",
                "minecraft:oxidized_cut_copper_slab",
            ),
        ] {
            assert_eq!(scrape(id(from)), Some(Scrape::WaxOff(id(to))), "{from}");
        }
        for name in [
            "minecraft:copper_block",
            "minecraft:copper_ore",
            "minecraft:stone",
            "minecraft:copper_chest",
            "minecraft:exposed_copper_golem_statue",
        ] {
            assert_eq!(scrape(id(name)), None, "{name}");
        }
    }

    #[test]
    fn every_unwaxed_family_ages_to_oxidised() {
        for (block, stage, next) in [
            (
                "minecraft:copper_block",
                0,
                Some("minecraft:exposed_copper"),
            ),
            (
                "minecraft:weathered_copper",
                2,
                Some("minecraft:oxidized_copper"),
            ),
            (
                "minecraft:lightning_rod",
                0,
                Some("minecraft:exposed_lightning_rod"),
            ),
            (
                "minecraft:exposed_copper_chest",
                1,
                Some("minecraft:weathered_copper_chest"),
            ),
            // Left alone by axes and honeycomb, but aged by random ticks.
            ("minecraft:oxidized_copper_golem_statue", OXIDISED, None),
        ] {
            assert_eq!(age(id(block)), Some(stage), "{block}");
            assert_eq!(older(id(block)), next.map(id), "{block}");
        }
        for block in [
            "minecraft:waxed_copper",
            "minecraft:copper_ore",
            "minecraft:raw_copper_block",
            "minecraft:copper_torch",
            "minecraft:stone",
        ] {
            assert_eq!(age(id(block)), None, "{block}");
            assert_eq!(older(id(block)), None, "{block}");
        }
    }

    #[test]
    fn honeycomb_waxes_every_unwaxed_stage() {
        assert_eq!(
            wax(id("minecraft:copper_block")),
            Some(id("minecraft:waxed_copper"))
        );
        assert_eq!(
            wax(id("minecraft:exposed_cut_copper_stairs")),
            Some(id("minecraft:waxed_exposed_cut_copper_stairs"))
        );
        assert_eq!(wax(id("minecraft:waxed_copper")), None);
        assert_eq!(wax(id("minecraft:copper_ore")), None);
        assert_eq!(
            wax(id("minecraft:copper_chest")),
            Some(id("minecraft:waxed_copper_chest"))
        );
        assert_eq!(wax(id("minecraft:copper_golem_statue")), None);
        // Every waxed block in the registry but the families left alone is
        // reached from its unwaxed one.
        let waxed = BlockRegistry::vanilla()
            .iter()
            .filter(|entry| entry.string_id.starts_with("minecraft:waxed_"))
            .filter(|entry| {
                !LEFT_ALONE
                    .iter()
                    .any(|base| entry.string_id.ends_with(base))
            })
            .count();
        assert_eq!(VANILLA.wax.len(), waxed);
        assert!(waxed > 50, "{waxed}");
    }
}
