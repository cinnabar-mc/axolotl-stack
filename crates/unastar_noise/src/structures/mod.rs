//! Java-style structures: templates, processors, placement and pieces.

#[cfg(feature = "java-data")]
pub mod beardifier;
#[cfg(feature = "java-data")]
pub mod context;
#[cfg(feature = "java-data")]
pub mod jigsaw;
#[cfg(feature = "java-data")]
pub mod kinds;
#[cfg(feature = "java-data")]
pub mod locate;
#[cfg(feature = "java-data")]
pub mod manager;
pub mod native_actor;
#[cfg(feature = "java-data")]
pub mod piece;
#[cfg(feature = "java-data")]
pub mod placement;
#[cfg(feature = "java-data")]
pub mod processor;
#[cfg(feature = "java-data")]
pub mod rings;
#[cfg(feature = "java-data")]
pub mod ruined;
#[cfg(feature = "java-data")]
pub mod start;
#[cfg(feature = "java-data")]
pub mod template;
#[cfg(feature = "java-data")]
pub mod template_data;
#[cfg(feature = "java-data")]
pub mod template_piece;
#[cfg(feature = "java-data")]
pub mod transform;
#[cfg(feature = "java-data")]
pub mod util;

/// Generated structure data (`structures.rs`): processor lists, pools,
/// structures and structure sets.
#[allow(clippy::all, missing_docs)]
#[cfg(feature = "java-data")]
pub mod generated {
    include!(concat!(env!("OUT_DIR"), "/structures.rs"));
}

/// The regions `ring` steps around (`x`, `z`), row by row.
pub fn ring_around(x: i32, z: i32, ring: i32) -> impl Iterator<Item = (i32, i32)> {
    (-ring..=ring).flat_map(move |dx| {
        let step = if dx.abs() == ring { 1 } else { 2 * ring };
        (-ring..=ring)
            .step_by(step.max(1) as usize)
            .map(move |dz| (x + dx, z + dz))
    })
}
