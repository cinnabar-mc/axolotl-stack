//! The measurements of BDS 1.26.51's player movement that unastar is not held
//! to in `movement_diff.rs` alone: the measurement corpus
//! (`tools/movement-diff/corpus-measure.json`), gear and Weaving
//! (`corpus-gear.json`), falls with an elytra (`corpus-glide.json`), blocks
//! that close on a player (`corpus-closing.json`), and players that something
//! else moves (`corpus-moved.json`), all played by
//! `tools/movement-diff/bds_run.py`; the findings are in
//! `docs/research/player-movement-measurements-bds-1.26.51.md`. Every
//! scenario has its trace, and a second BDS session gave the same movement,
//! poses and fall damage bit for bit; where a command reached BDS an input
//! earlier or later, the checks say so.
//!
//! What unastar makes of the measurement corpus is asserted beside the main
//! one, in `movement_diff.rs`
//! (`unastar_moves_like_bds_in_the_measured_scenarios`).

use bds_sweep::scenario::{Corpus, Harm, HarnessCheck, HarnessRuns, Traces};
use std::collections::{BTreeMap, BTreeSet};

/// A corpus, its traces and the digests of the other sessions.
struct Measured {
    name: &'static str,
    corpus: Corpus,
    bds: Traces,
    checks: HarnessRuns,
}

macro_rules! measured {
    ($name:literal) => {
        Measured {
            name: $name,
            corpus: Corpus::parse(include_str!(concat!(
                "../../../tools/movement-diff/corpus-",
                $name,
                ".json"
            )))
            .unwrap(),
            bds: serde_json::from_str(include_str!(concat!(
                "../testdata/bds-1.26.51-movement-",
                $name,
                ".json"
            )))
            .unwrap(),
            checks: serde_json::from_str(include_str!(concat!(
                "../testdata/bds-1.26.51-movement-",
                $name,
                "-checks.json"
            )))
            .unwrap(),
        }
    };
}

fn all() -> [Measured; 6] {
    [
        measured!("measure"),
        measured!("gear"),
        measured!("glide"),
        measured!("elytra"),
        measured!("closing"),
        measured!("moved"),
    ]
}

#[test]
fn every_measurement_has_its_bds_trace() {
    for Measured {
        name, corpus, bds, ..
    } in all()
    {
        let names: BTreeSet<&str> = corpus.scenarios.iter().map(|s| s.name.as_str()).collect();
        let traced: BTreeSet<&str> = bds.scenarios.keys().map(String::as_str).collect();
        assert_eq!(names, traced, "{name}");
        for (scenario, trace) in &bds.scenarios {
            let ticks = corpus.get(scenario).unwrap().ticks();
            assert_eq!(trace.ticks.len() as u32, ticks, "{scenario}");
        }
    }
}

/// The hurt event's data for a fall.
const FALL: i32 = 5;

/// What falls cost, by input. A magma block's burn and natural regeneration
/// run on the server's clock, not on the player's inputs, and come an input
/// or two apart in two sessions.
fn falls(harm: Option<&BTreeMap<u32, Harm>>) -> BTreeMap<u32, Harm> {
    harm.into_iter()
        .flatten()
        .filter(|(_, harm)| harm.hurt == Some(FALL))
        .map(|(tick, harm)| (*tick, *harm))
        .collect()
}

#[test]
fn a_second_bds_session_measures_the_same() {
    for Measured {
        name: set,
        bds,
        checks,
        ..
    } in all()
    {
        let mut repeated = BTreeSet::new();
        let mut failures = Vec::new();
        for run in &checks.runs {
            assert_eq!(run.check, HarnessCheck::Repeat, "{}", run.run);
            for (name, digest) in &run.digests {
                repeated.insert(name.as_str());
                let trace = &bds.scenarios[name];
                let committed = trace.velocities();
                let velocities = run.velocities.get(name).is_some_and(|theirs| {
                    theirs.iter().all(|(tick, v)| {
                        committed
                            .get(tick)
                            .is_none_or(|ours| ours.0.map(f32::to_bits) == v.0.map(f32::to_bits))
                    })
                });
                let same = *digest == trace.digest()
                    && velocities
                    && falls(run.harm.get(name)) == falls(Some(&trace.harm))
                    && *run.poses.get(name).unwrap_or(&BTreeMap::new()) == trace.poses;
                if same == run.differs.contains_key(name) {
                    failures.push(format!("{}: {name} (the same: {same})", run.run));
                }
            }
        }
        assert!(failures.is_empty(), "{set}: {}", failures.join("\n"));
        let traced: BTreeSet<&str> = bds.scenarios.keys().map(String::as_str).collect();
        assert_eq!(repeated, traced, "{set}: every scenario was played twice");
    }
}
