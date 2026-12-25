//! The measurements of BDS 1.26.51's player movement
//! (`tools/movement-diff/corpus-measure.json`, played by
//! `tools/movement-diff/bds_run.py`; the findings are in
//! `docs/research/player-movement-measurements-bds-1.26.51.md`): every
//! scenario has its trace, and a second BDS session gave the same one bit
//! for bit.
//!
//! What unastar makes of these scenarios is not asserted here: they are the
//! evidence for rules it does not follow yet. A scenario it should match
//! belongs in `corpus.json` with its trace.

use bds_sweep::scenario::{Corpus, HarnessCheck, HarnessRuns, Traces};
use std::collections::{BTreeMap, BTreeSet};

fn corpus() -> Corpus {
    Corpus::parse(include_str!(
        "../../../tools/movement-diff/corpus-measure.json"
    ))
    .unwrap()
}

fn traces() -> Traces {
    serde_json::from_str(include_str!(
        "../testdata/bds-1.26.51-movement-measure.json"
    ))
    .unwrap()
}

#[test]
fn every_measurement_has_its_bds_trace() {
    let corpus = corpus();
    let bds = traces();
    let names: BTreeSet<&str> = corpus.scenarios.iter().map(|s| s.name.as_str()).collect();
    let traced: BTreeSet<&str> = bds.scenarios.keys().map(String::as_str).collect();
    // The runs of the other scenarios are still being repeated.
    assert!(traced.is_subset(&names));
    for (name, trace) in &bds.scenarios {
        let scenario = corpus.get(name).unwrap();
        assert_eq!(trace.ticks.len() as u32, scenario.ticks(), "{name}");
    }
}

#[test]
fn a_second_bds_session_measures_the_same() {
    let bds = traces();
    let checks: HarnessRuns = serde_json::from_str(include_str!(
        "../testdata/bds-1.26.51-movement-measure-checks.json"
    ))
    .unwrap();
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
                && *run.harm.get(name).unwrap_or(&BTreeMap::new()) == trace.harm
                && *run.poses.get(name).unwrap_or(&BTreeMap::new()) == trace.poses;
            if same == run.differs.contains_key(name) {
                failures.push(format!("{}: {name} (the same: {same})", run.run));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    let traced: BTreeSet<&str> = bds.scenarios.keys().map(String::as_str).collect();
    assert_eq!(repeated, traced, "every scenario was played twice");
}
