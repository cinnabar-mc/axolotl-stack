//! Where the fixed parts of the fight stand, as BDS 1.26.51 places them for four
//! seeds (`tests/fixtures/bds_1_26_51_end_fight.json`): on rings around (0, 0),
//! each coordinate cut towards zero, in an order drawn from the world's seed.

use std::f64::consts::TAU;

use glam::{DVec3, IVec3};

use crate::world::bedrock_random::BedrockRandom;

pub const TOWERS: usize = 10;
pub const GATEWAYS: usize = 20;
const TOWER_RING: f64 = 42.0;
const GATEWAY_RING: f64 = 96.0;
const GATEWAY_Y: i32 = 75;
/// Where a dragon appears.
pub const DRAGON: DVec3 = DVec3::new(0.0, 128.0, 0.0);

/// An obsidian tower with a crystal on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tower {
    pub x: i32,
    pub z: i32,
    /// Which of the ten it is, from the lowest (0) up.
    pub rank: i32,
}

impl Tower {
    /// Its highest obsidian; the bedrock is on it.
    pub fn top(self) -> i32 {
        75 + 3 * self.rank
    }

    fn radius(self) -> i32 {
        2 + self.rank / 3
    }

    /// Its obsidian in one layer, around its middle.
    pub fn disc(self) -> impl Iterator<Item = (i32, i32)> {
        let radius = self.radius();
        square(radius).filter(move |(x, z)| x * x + z * z <= radius * radius + 1)
    }

    /// Whether iron bars cage its crystal.
    pub fn caged(self) -> bool {
        matches!(self.rank, 1 | 2)
    }

    /// The middle of its layer at `y`.
    pub fn at(self, y: i32) -> IVec3 {
        IVec3::new(self.x, y, self.z)
    }

    /// Where its crystal stands.
    pub fn crystal(self) -> DVec3 {
        self.at(self.top() + 2).as_dvec3() + DVec3::new(0.5, 0.0, 0.5)
    }
}

/// The cells up to `reach` from the middle on both axes.
pub fn square(reach: i32) -> impl Iterator<Item = (i32, i32)> {
    (-reach..=reach).flat_map(move |x| (-reach..=reach).map(move |z| (x, z)))
}

/// Place `index` of `count` on a ring.
fn on_ring(index: usize, count: usize, radius: f64) -> (i32, i32) {
    let (sin, cos) = (TAU * index as f64 / count as f64).sin_cos();
    ((radius * cos) as i32, (radius * sin) as i32)
}

/// The numbers below `N` in the order of `seed`, of which its low half counts.
fn shuffled<const N: usize>(seed: i64) -> [i32; N] {
    let mut order = std::array::from_fn(|index| index as i32);
    let mut random = BedrockRandom::new(seed as u32);
    for last in 1..N {
        order.swap(last, random.next_u32() as usize % (last + 1));
    }
    order
}

/// The towers of `seed`, around the ring.
pub fn towers(seed: i64) -> [Tower; TOWERS] {
    let ranks = shuffled::<TOWERS>(seed);
    std::array::from_fn(|index| {
        let (x, z) = on_ring(index, TOWERS, TOWER_RING);
        Tower {
            x,
            z,
            rank: ranks[index],
        }
    })
}

/// The numbers of the gateways of `seed`: the last one opens first.
pub fn gateways(seed: i64) -> [i32; GATEWAYS] {
    shuffled(seed)
}

/// Where gateway `number` is.
pub fn gateway(number: i32) -> IVec3 {
    let index = number.rem_euclid(GATEWAYS as i32) as usize;
    let (x, z) = on_ring(index, GATEWAYS, GATEWAY_RING);
    IVec3::new(x, GATEWAY_Y, z)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> serde_json::Value {
        serde_json::from_str(include_str!(
            "../../../../tests/fixtures/bds_1_26_51_end_fight.json"
        ))
        .unwrap()
    }

    #[test]
    fn the_towers_of_four_seeds_stand_where_bds_puts_them() {
        let fixture = fixture();
        let places = &fixture["pillar_places"];
        let seeds = fixture["pillars"].as_object().unwrap();
        assert_eq!(seeds.len(), 4);
        for (seed, measured) in seeds {
            for (index, tower) in towers(seed.parse().unwrap()).into_iter().enumerate() {
                let place = serde_json::json!([tower.x, tower.z]);
                assert_eq!(place, places[index], "tower {index} of {seed}");
                let shape = serde_json::json!([tower.top(), tower.caged()]);
                assert_eq!(shape, measured[index], "tower {index} of {seed}");
            }
        }
        // The layers BDS built, by rank.
        let cells = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9].map(|rank| {
            let tower = Tower { x: 0, z: 0, rank };
            tower.disc().count()
        });
        assert_eq!(cells, [21, 21, 21, 37, 37, 37, 57, 57, 57, 89]);
    }

    /// The gateways left in the records of four new worlds, and in one after its
    /// first dragon, whose gateway is (91, 75, -29).
    #[test]
    fn the_gateways_open_in_the_order_of_bds() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../testdata/bds-1.26.51-end-records.json")).unwrap();
        for (seed, order) in fixture["gateways"].as_object().unwrap() {
            let ours = gateways(seed.parse().unwrap());
            assert_eq!(serde_json::json!(ours), *order, "seed {seed}");
        }
        let first = gateways(12345)[GATEWAYS - 1];
        assert_eq!(gateway(first), IVec3::new(91, 75, -29));
    }
}
