//! The order projectiles move in within a tick, beside what BDS 1.26.51 did
//! (`unastar-data/data/measured/contraptions.json`).

use serde_json::Value;
use unastar_data::actor_identifiers::ActorType;

use super::*;
use crate::entity::components::Velocity;
use crate::entity::projectile::launch;
use crate::server::game::capture_replay::FEET;

const TABLE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../unastar-data/data/measured/contraptions.json"
));

/// Rows known to differ (`docs/research/differences-found.md`); one that agrees
/// again has to leave the list.
const DIFFERS: &[&str] = &["arrows in one chunk", "arrows in four chunks in turn"];

/// Eight arrows made one after the other fall from the same height: in the tick
/// they land the sounds come in the order they moved.
#[test]
fn arrows_of_a_tick_land_in_the_order_of_bds() {
    let table: Value = serde_json::from_str(TABLE).expect("contraptions.json");
    let rounds = &table["order, in a ticking area"];
    let mut wrong = Vec::new();
    for (row, apart) in [
        ("arrows in one chunk", 1.0),
        ("arrows in four chunks in turn", 16.0),
    ] {
        // The first round: nothing was removed before it.
        let bds: Vec<usize> = serde_json::from_value(rounds[row][0].clone()).expect(row);
        let mut h = server();
        let player = h.player;
        let places: Vec<DVec3> = (0..8)
            .map(|n| {
                let (chunk, within) = (f64::from(n % 4), f64::from(n / 4));
                FEET + DVec3::new(chunk * apart, 6.0, 3.0 + within * 2.0)
            })
            .collect();
        for &place in &places {
            let arrow = launch(h.world(), player, ActorType::Arrow, None).expect("an arrow");
            h.world().get_mut::<Position>(arrow).unwrap().0 = place;
            h.world().get_mut::<Velocity>(arrow).unwrap().0 = DVec3::ZERO;
        }
        h.drain();
        let landed = (0..60)
            .find_map(|_| {
                h.tick();
                let hits: Vec<DVec3> = sounds(&h.drain())
                    .into_iter()
                    .filter(|(name, ..)| name == "bow.hit")
                    .map(|(_, at, _)| at)
                    .collect();
                (!hits.is_empty()).then_some(hits)
            })
            .expect("they land");
        let ours: Vec<usize> = landed
            .iter()
            .filter_map(|at| {
                let beside = |place: &DVec3| (place.x - at.x).hypot(place.z - at.z) < 0.4;
                places.iter().position(beside)
            })
            .collect();
        assert_eq!(ours.len(), 8, "{row}: all in one tick, {landed:?}");
        if ours != bds {
            wrong.push(row);
        }
    }
    assert_eq!(wrong, DIFFERS, "the rows that differ from BDS");
}
