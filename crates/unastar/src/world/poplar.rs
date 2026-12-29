//! The crown of a poplar, for the saplings and the Bedrock-style generator.
//!
//! Read off the 96 poplars recorded on BDS 1.26.51
//! (`technical.py run grown_trees`): every leaf of every tree is where this says, and
//! every one that is missing is on the outside of its layer.

/// The shape of one crown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Crown {
    /// Layers but for the lowest one.
    pub height: i32,
    /// Reach of the widest layer.
    pub widest: i32,
    /// 1 for a crown that is wider towards north-west and south-east, -1 for one that
    /// is towards north-east and south-west; as often the one as the other.
    pub lean: i32,
}

impl Crown {
    /// How far the lowest layer is below the cell over the trunk.
    pub const BELOW: i32 = 5;
    /// The layer, from the top, in which arms of logs hold a wide crown.
    pub const ARMS_DEPTH: i32 = 3;

    /// Logs of each of the four arms.
    pub fn arms(self) -> i32 {
        self.widest - 4
    }

    /// Reach of the layer `depth` below the top: the crown widens to the fourth layer,
    /// keeps that but for the last two, and ends in a layer of 2 around the stubs of the
    /// trunk.
    pub fn reach(self, depth: i32) -> i32 {
        match self.height - depth {
            0 => 2,
            1 => self.widest - 1,
            _ => self.widest - (3 - depth).max(0),
        }
    }

    /// Whether the cell `dx`, `dz` from the trunk is in the layer `depth` below the top:
    /// a diamond, wider by a cell towards the two corners it leans to, and by two in the
    /// two layers at the top.
    pub fn holds(self, dx: i32, depth: i32, dz: i32) -> bool {
        let reach = self.reach(depth);
        let wider = match (dx * dz * self.lean > 0, depth) {
            (false, _) => 0,
            (true, 0 | 1) => 2,
            (true, _) => 1,
        };
        dx.abs().max(dz.abs()) <= reach && dx.abs() + dz.abs() <= reach + wider
    }

    /// Whether a cell of the crown is on the outside of its layer, where leaves may be
    /// missing.
    pub fn is_outside(self, dx: i32, depth: i32, dz: i32) -> bool {
        [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .into_iter()
            .any(|(x, z)| !self.holds(dx + x, depth, dz + z))
    }

    /// The cells of the layer `depth` below the top.
    pub fn layer(self, depth: i32) -> impl Iterator<Item = (i32, i32)> {
        let reach = self.reach(depth);
        (-reach..=reach)
            .flat_map(move |dx| (-reach..=reach).map(move |dz| (dx, dz)))
            .filter(move |&(dx, dz)| self.holds(dx, depth, dz))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The poplar at (-492, -253) of the seed-1 world BDS saved: the reach of its layers
    /// from the top down, and the rows of the widest.
    #[test]
    fn a_crown_has_the_layers_of_bds() {
        let crown = |height, widest| Crown {
            height,
            widest,
            lean: 1,
        };
        let reaches = |crown: Crown| -> Vec<i32> {
            let depths = 0..=crown.height;
            depths.map(|depth| crown.reach(depth)).collect()
        };
        assert_eq!(reaches(crown(5, 4)), [1, 2, 3, 4, 3, 2]);
        assert_eq!(reaches(crown(6, 7)), [4, 5, 6, 7, 7, 6, 2]);
        let row = |dz: i32| (-6..=6).filter(move |&dx| crown(5, 4).holds(dx, 3, dz));
        let rows: Vec<_> = (-4..=4)
            .map(|dz| (row(dz).min().unwrap(), row(dz).max().unwrap()))
            .collect();
        let bds = [
            (-1, 0),
            (-2, 1),
            (-3, 2),
            (-4, 3),
            (-4, 4),
            (-3, 4),
            (-2, 3),
            (-1, 2),
            (0, 1),
        ];
        assert_eq!(rows, bds);
        // The cells of whole layers, as counted over the recorded trees.
        for lean in [1, -1] {
            let cells = |widest, depth| {
                let crown = Crown {
                    height: 6,
                    widest,
                    lean,
                };
                crown.layer(depth).count()
            };
            assert_eq!([0, 1, 2, 3].map(|depth| cells(5, depth)), [19, 35, 49, 71]);
            assert_eq!(cells(7, 0), 55);
            assert_eq!(cells(7, 6), 17);
        }
    }

    /// Each of the 96 poplars of `plants/poplars.json` has the leaves of a crown, but for
    /// some at its outside, its arms and its stubs.
    #[test]
    fn the_recorded_poplars_have_these_crowns() {
        let trees: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../unastar-data/data/measured/plants/poplars.json"
        )))
        .unwrap();
        let int = |value: &serde_json::Value| value.as_i64().unwrap() as i32;
        let trees = trees.as_array().unwrap();
        assert_eq!(trees.len(), 96);
        for tree in trees {
            let trunk = int(&tree["trunk"]);
            assert!((7..=10).contains(&trunk));
            let layers = tree["layers"].as_object().unwrap();
            let heights = layers.keys().map(|y| y.parse::<i32>().unwrap());
            let top = heights.max().unwrap();
            let crown = Crown {
                height: top - trunk + Crown::BELOW,
                widest: int(&tree["reach"]),
                lean: 1,
            };
            assert!((5..=6).contains(&crown.height), "{tree}");
            assert_eq!(layers.len() as i32, crown.height + 1);
            let logs: Vec<[i32; 3]> = tree["branches"]
                .as_array()
                .unwrap()
                .iter()
                .map(|at| [0, 1, 2].map(|axis| int(&at[axis])))
                .collect();
            let arms = logs.iter().filter(|at| at[1] == top - Crown::ARMS_DEPTH);
            assert_eq!(arms.count() as i32, 4 * crown.arms(), "{tree}");
            for depth in 0..=crown.height {
                let y = top - depth;
                let wood = logs.iter().filter(|at| at[1] == y).count() + usize::from(y < trunk);
                let most = crown.layer(depth).count() - wood;
                let edge = crown
                    .layer(depth)
                    .filter(|&(dx, dz)| crown.is_outside(dx, depth, dz));
                let leaves = int(&layers[&y.to_string()]) as usize;
                assert!(
                    (most - edge.count()..=most).contains(&leaves),
                    "{leaves} of {most} at {y}: {tree}"
                );
            }
        }
    }
}
