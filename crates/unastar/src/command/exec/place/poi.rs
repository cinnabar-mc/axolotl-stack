//! `/locate poi`: the nearest point of interest of a type or a tag of types.
//!
//! The types and tags are the ones BDS 1.26.71 names in its command list, the texts of the
//! answers those of the 1.26.70 pack. The rest is not measured: which blocks a type has is
//! what villagers and bees use here ([`JOB_SITES`]), the columns that are loaded are looked
//! at up to [`REACH`] blocks away, and the distance is the one sideways, cut, as for a biome.

use bevy_ecs::prelude::*;
use glam::IVec3;

use crate::entity::mob::village::poi::{JOB_SITES, Poi, PointsOfInterest};
use crate::registry::BlockRegistry;
use crate::server::game::types::BlockRegistryResource;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords};

/// How far a point may be, sideways: what Java Edition's command has.
const REACH: i32 = 256;

/// `village` as `minecraft:village`, `#village` as `#minecraft:village`.
pub(super) fn with_namespace(name: &str) -> String {
    match name.strip_prefix('#') {
        Some(tag) => format!("#{}", super::with_namespace(tag)),
        None => super::with_namespace(name),
    }
}

/// Whether the block `state` is a point of the type or tag `name`.
fn is(points: &PointsOfInterest, registry: &BlockRegistry, name: &str, state: u32) -> bool {
    let kind = points.kind(state);
    let block = |names: &[&str]| {
        let block = registry.get_by_runtime_id(state);
        block.is_some_and(|block| names.contains(&block.string_id.as_str()))
    };
    let nests = ["minecraft:bee_nest", "minecraft:beehive"];
    match name {
        "minecraft:home" => kind == Some(Poi::Bed),
        "minecraft:meeting" => kind == Some(Poi::Bell),
        "minecraft:bee_nest" | "minecraft:beehive" | "minecraft:lodestone" => block(&[name]),
        // Of any age, waxed or not.
        "minecraft:lightning_rod" => {
            let block = registry.get_by_runtime_id(state);
            block.is_some_and(|block| block.string_id.ends_with("lightning_rod"))
        }
        "#minecraft:bee_home" => block(&nests),
        "#minecraft:acquirable_job_site" => matches!(kind, Some(Poi::Job(_))),
        "#minecraft:village" => kind.is_some(),
        _ => {
            let job = name.strip_prefix("minecraft:");
            let job = job.filter(|job| JOB_SITES.iter().any(|(_, known)| known == job));
            matches!((kind, job), (Some(Poi::Job(of)), Some(job)) if of == job)
        }
    }
}

/// The nearest point `name` means around `from`, and how far it is.
pub(super) fn nearest(world: &World, name: &str, from: IVec3) -> Option<(IVec3, i32)> {
    let points = world.get_resource::<PointsOfInterest>()?;
    let registry = &world.get_resource::<BlockRegistryResource>()?.0;
    let chunks = world.get_resource::<ChunkManager>()?;
    let first = world_to_chunk_coords(from.x - REACH, from.z - REACH);
    let last = world_to_chunk_coords(from.x + REACH, from.z + REACH);
    let sideways = |place: IVec3| (place - from).with_y(0).as_dvec3().length();
    let mut best: Option<(i32, IVec3)> = None;
    for (x, z) in (first.0..=last.0).flat_map(|x| (first.1..=last.1).map(move |z| (x, z))) {
        let chunk = chunks.get_by_coords(x, z);
        let Some(data) = chunk.and_then(|chunk| world.get::<ChunkData>(chunk)) else {
            continue;
        };
        for bottom in data.inner.block_bounds().step_by(16) {
            let wanted = |state| is(points, registry, name, state);
            if !data.inner.section_may_contain(bottom, wanted) {
                continue;
            }
            for cell in 0..4096 {
                let inside = IVec3::new(cell & 15, bottom + (cell >> 8), (cell >> 4) & 15);
                let state = data
                    .inner
                    .get_block(inside.x as u8, inside.y as i16, inside.z as u8);
                if !wanted(state) {
                    continue;
                }
                let place = inside + IVec3::new(x * 16, 0, z * 16);
                let away = (place - from).length_squared();
                if sideways(place) <= f64::from(REACH)
                    && best.is_none_or(|(nearest, _)| away < nearest)
                {
                    best = Some((away, place));
                }
            }
        }
    }
    best.map(|(_, place)| (place, sideways(place) as i32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::exec::test_support::Harness;

    /// Every type and tag of the command list means some block.
    #[test]
    fn every_type_of_the_command_list_is_known() {
        let registry = BlockRegistry::vanilla();
        let points = PointsOfInterest::new(registry);
        let syntax = unastar_data::commands::vanilla();
        for list in ["poi_type", "poi_type_tag"] {
            for name in &syntax.soft_enum_named(list).unwrap().values {
                let known = registry
                    .iter()
                    .flat_map(|block| block.min_state_id..=block.max_state_id)
                    .any(|state| is(&points, registry, name, state));
                assert!(known, "{name}");
            }
        }
    }

    #[test]
    fn a_name_is_a_type_and_one_with_a_hash_a_tag() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        for line in ["/locate poi home", "/locate poi #village"] {
            let told = &h.run(op, line).messages[0];
            assert_eq!(told.key, "commands.locate.poi.not_found", "{line}");
            assert!(told.params[0].contains("minecraft:"), "{told:?}");
        }
    }
}
