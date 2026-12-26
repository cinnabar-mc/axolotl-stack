//! Every enchanting request of `testdata/bds-enchanting-requests.json` (BDS
//! 1.26.51): who may take an offer, with which lapis named, and what it costs.

use serde::Deserialize;

use super::*;

#[derive(Deserialize)]
struct Table {
    rows: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    mode: String,
    levels: i32,
    /// Lapis in the table, and how much of it the request names.
    lapis: u8,
    pays: u8,
    /// The offer asked for, and the levels it shows.
    offer: u32,
    cost: i32,
    result: String,
    levels_left: i32,
    lapis_left: u8,
}

fn status(name: &str) -> Status {
    [
        Status::Success,
        Status::ExpectedItemSlotNotFullyConsumed,
        Status::FailedToMatchExpectedSlotConsumedItem,
        Status::InsufficientPlayerLevelToEnchant,
        Status::MissingMaterialItem,
    ]
    .into_iter()
    .find(|status| format!("{status:?}").eq_ignore_ascii_case(name))
    .unwrap_or_else(|| panic!("{name}"))
}

#[test]
fn enchanting_requests_are_answered_and_paid_like_bds() {
    let table: Table =
        serde_json::from_str(include_str!("../../testdata/bds-enchanting-requests.json")).unwrap();
    assert!(table.rows.len() > 50);
    for row in &table.rows {
        let (mut bench, sword, lapis) = super::table(row.lapis.max(1));
        if row.lapis == 0 {
            bench.ui.set_item(15, ItemStack::empty()).unwrap();
        }
        bench.offered.as_mut().unwrap().offers[row.offer as usize].cost = row.cost;
        bench.levels = row.levels;
        bench.creative = row.mode == "creative";
        let request = |id| {
            let mut actions = enchant(row.offer, sword, lapis, row.pays)(id);
            if row.pays == 0 {
                actions.remove(2);
            }
            actions
        };
        let case = format!(
            "{} with {} levels and {} lapis, offer {} for {}, naming {}",
            row.mode, row.levels, row.lapis, row.offer, row.cost, row.pays
        );
        let mut levels = row.levels;
        match status(&row.result) {
            Status::Success => {
                let outcome = bench.run(&[], request);
                let answer = outcome.response.expect("answered").result;
                assert_eq!(answer, Status::Success, "{case}");
                let used = outcome.station_use.expect("an enchant");
                // `window::before_response` charges a creative player nothing.
                if !bench.creative {
                    levels -= used.levels();
                }
                assert!(bench.held(14).is_empty(), "{case}");
            }
            refused => bench.refuse(refused, &[], request),
        }
        assert_eq!(levels, row.levels_left, "{case}");
        let left = bench.held(15);
        let left = if left.is_empty() { 0 } else { left.count };
        assert_eq!(left, row.lapis_left, "{case}");
    }
}
