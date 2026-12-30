//! Differential checks against the full block scan, grid walk and ray loop.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::{Rng, SeedableRng, rngs::StdRng};

use super::super::{
    BlastIndex, EXPOSURE_LIFT, ExplosionBlocks, ExplosionScratch, MOB_HITS, RAY_BASE, RAY_SPREAD,
    RESISTANCE_FACTOR, RESISTANCE_OFFSET, STEP, STEP_COST, Sight, Target, blasted_blocks,
    cell_cost, cells::SIGHT_RAYS, exposure, hurt_actors, open_blast, prime_tnt, push,
    ray_directions,
};
use super::{Cell, Reads, TNT_POWER, id, registry, uncached};
use crate::entity::components::{PhysicsBody, Position, Velocity};
use crate::entity::mob::ai::sensing::cell_boxes;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::collision::{Aabb, block_collision_aabbs, collision_reach};
use crate::server::game::respawn_anchor::anchor_blast;
use crate::world::Chunk;
use crate::world::ecs::{ChunkData, ChunkManager, ChunkPosition};

/// Walk every original lifted sample against the full physics scan.
fn full_exposure(blocks: &impl BlockSource, centre: DVec3, aabb: &Aabb) -> f64 {
    let size = aabb.max - aabb.min;
    let step = DVec3::ONE / (size * 2.0 + DVec3::ONE);
    if step.x < 0.0 || step.y < 0.0 || step.z < 0.0 {
        return 0.0;
    }
    // Centre the sample grid on the box's horizontal faces.
    let offset_x = (1.0 - (1.0 / step.x).floor() * step.x) / 2.0;
    let offset_z = (1.0 - (1.0 / step.z).floor() * step.z) / 2.0;
    let (mut seen, mut total) = (0u32, 0u32);
    let mut x = 0.0;
    while x <= 1.0 {
        let mut y = 0.0;
        while y <= 1.0 {
            let mut z = 0.0;
            while z <= 1.0 {
                let point = DVec3::new(
                    aabb.min.x + size.x * x + offset_x,
                    aabb.min.y + size.y * y + EXPOSURE_LIFT,
                    aabb.min.z + size.z * z + offset_z,
                );
                if uncached(blocks, point, centre) {
                    seen += 1;
                }
                total += 1;
                z += step.z;
            }
            y += step.y;
        }
        x += step.x;
    }
    if total == 0 {
        0.0
    } else {
        f64::from(seen) / f64::from(total)
    }
}

#[test]
fn every_state_fits_the_three_cell_scan() {
    let mut cell = Cell::new();
    let mut below = false;
    for entry in registry().iter() {
        for state in entry.min_state_id..=entry.max_state_id {
            let reach = collision_reach(registry(), state);
            for part in block_collision_aabbs(state) {
                assert!(reach.has_collision_box);
                assert!(
                    part.min.x >= 0.0 && part.min.z >= 0.0 && part.min.y >= -1.0,
                    "{state}"
                );
                assert!(
                    part.max.x <= 1.0 && part.max.z <= 1.0 && part.max.y <= 2.0,
                    "{state}"
                );
                assert!(part.min.y >= 0.0 || reach.reaches_below_cell);
                assert!(part.max.y <= 1.0 || reach.reaches_above_cell);
                below |= part.min.y < 0.0;
            }
            cell.set_state(IVec3::ZERO, state);
            let reads = Reads(&cell, std::cell::Cell::new(0));
            let _ = cell_boxes(&reads, IVec3::ZERO).unwrap();
            assert!(reads.1.get() <= 3);
        }
    }
    assert!(below);
}

#[test]
fn exposure_matches_full_scan_across_boundaries_and_shapes() {
    use crate::registry::block::StateValue;
    let door = registry().get_by_name("minecraft:wooden_door").unwrap();
    let crop = registry().get_by_name("minecraft:pitcher_crop").unwrap();
    let dipping = (crop.min_state_id..=crop.max_state_id)
        .find(|&s| block_collision_aabbs(s).any(|part| part.min.y < 0.0))
        .unwrap();
    for state in [
        id("air"),
        id("oak_fence"),
        id("cobblestone_wall"),
        id("glass_pane"),
        id("oak_slab"),
        id("wooden_door"),
        dipping,
        id("stone"),
    ] {
        let mut cell = Cell::new();
        cell.set_state(IVec3::new(1, 1, 0), state);
        if state == door.default_state_id {
            let upper = door
                .with_state_value(state, "upper_block_bit", StateValue::Byte(1))
                .unwrap();
            cell.set_state(IVec3::new(1, 2, 0), upper);
        }
        cell.set(IVec3::new(1, 1, 1), "stone");
        for centre in [
            DVec3::new(0.0, 1.0, 0.0),
            DVec3::new(-0.5, 0.96, 0.5),
            DVec3::new(0.5, 2.25, 0.5),
            DVec3::new(3.0, 2.0, 1.0),
        ] {
            let mut sight = Sight::around(&cell, centre, 8.0);
            for (width, height) in [(0.25, 0.25), (0.98, 0.98), (0.6, 1.8), (1.4, 2.9)] {
                for y in [0.86, 0.9, 1.0, 1.9, 2.0, 2.4] {
                    let aabb = Aabb::from_feet(DVec3::new(2.75, y, 0.5), width, height);
                    assert_eq!(
                        exposure(&mut sight, centre, &aabb).to_bits(),
                        full_exposure(&cell, centre, &aabb).to_bits(),
                        "{state} {centre} {aabb:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn only_loaded_columns_need_a_border_and_only_actual_samples_need_air() {
    let mut cell = Cell::new();
    // Lift puts every sample above this floor. The raw box still crosses it.
    for x in 0..=6 {
        cell.set(IVec3::new(x, 0, 0), "stone");
    }
    let centre = DVec3::new(0.0, 1.0, 0.0);
    let targets = [0.25, 0.98].map(|width| {
        Target::mob(
            Entity::PLACEHOLDER,
            DVec3::new(4.0, 0.92, 0.5),
            &PhysicsBody::living(width, width),
        )
    });
    let mut sight = Sight::around(&cell, centre, 8.0);
    SIGHT_RAYS.set(0);
    assert!(open_blast(&mut sight, centre, &targets));
    for target in &targets {
        assert_eq!(exposure(&mut sight, centre, &target.aabb), 1.0);
    }
    assert_eq!(SIGHT_RAYS.get(), 0);

    struct Edge(Cell);
    impl BlockSource for Edge {
        fn block_at(&self, pos: IVec3) -> Option<u32> {
            (pos.x >= 0).then(|| self.0.block_at(pos).unwrap())
        }
        fn registry(&self) -> &crate::registry::BlockRegistry {
            registry()
        }
    }
    let edge = Edge(cell);
    let mut sight = Sight::around(&edge, centre, 8.0);
    assert!(!open_blast(&mut sight, centre, &targets));
    for target in &targets {
        assert_eq!(
            exposure(&mut sight, centre, &target.aabb).to_bits(),
            full_exposure(&edge, centre, &target.aabb).to_bits()
        );
    }
    assert_eq!(SIGHT_RAYS.get(), 8 + 27);
}

#[test]
fn a_small_item_samples_past_its_box_and_only_it_needs_rays() {
    let mut cell = Cell::new();
    cell.set(IVec3::new(1, 1, 0), "stone");
    let centre = DVec3::new(0.5, 1.25, 0.5);
    let targets = [0.825, -0.5].map(|x| {
        Target::mob(
            Entity::PLACEHOLDER,
            DVec3::new(x, 1.0, 0.5),
            &PhysicsBody::living(0.25, 0.25),
        )
    });
    let mut sight = Sight::around(&cell, centre, 8.0);
    SIGHT_RAYS.set(0);
    assert!(!open_blast(&mut sight, centre, &targets));
    for (target, expected) in targets.iter().zip([0.5, 1.0]) {
        assert_eq!(full_exposure(&cell, centre, &target.aabb), expected);
        assert_eq!(exposure(&mut sight, centre, &target.aabb), expected);
    }
    assert_eq!(SIGHT_RAYS.get(), 8);
}

/// Trace without caching directions, positions, costs or hit markers.
fn trace_all(cell: &Cell, centre: DVec3, rng: &mut StdRng) -> (Vec<IVec3>, Vec<IVec3>) {
    use std::collections::HashSet;
    let (mut broken, mut reached) = (Vec::new(), Vec::new());
    let (mut breaks, mut hits) = (HashSet::new(), HashSet::new());
    let air = id("air");
    for direction in ray_directions() {
        let mut strength = TNT_POWER * (RAY_BASE + RAY_SPREAD * rng.r#gen::<f32>());
        let mut point = centre.as_vec3();
        while strength > 0.0 {
            let pos = point.floor().as_ivec3();
            if let Some((resistance, can_break)) = cell_cost(cell, pos, air) {
                strength -= (resistance.min(2.0) + RESISTANCE_OFFSET) * RESISTANCE_FACTOR;
                if can_break && strength > 0.0 && breaks.insert(pos) {
                    broken.push(pos);
                }
            }
            if strength > 0.0 && hits.insert(pos) {
                reached.push(pos);
            }
            point += direction * STEP;
            strength -= STEP_COST;
        }
    }
    (broken, reached)
}

#[test]
fn ray_steps_preserve_first_hit_order_and_all_draws() {
    let ids = ExplosionBlocks::resolve(registry()).unwrap();
    assert_eq!(ray_directions().count(), 1352);
    let mut cell = Cell::new();
    for x in -3..=3 {
        cell.set(IVec3::new(x, 1, 1), "oak_slab");
        cell.waterlog(IVec3::new(x, 1, 1));
    }
    for centre in [DVec3::ZERO, DVec3::new(-1.0, 0.1, 1.25), DVec3::splat(0.5)] {
        let mut rng = StdRng::seed_from_u64(51);
        let mut expected = rng.clone();
        let mut reached = Vec::new();
        let broken = blasted_blocks(
            &cell,
            &ids,
            centre,
            TNT_POWER,
            2.0,
            &mut rng,
            Some(&mut reached),
        );
        assert_eq!((broken, reached), trace_all(&cell, centre, &mut expected));
        assert_eq!(rng.r#gen::<u64>(), expected.r#gen::<u64>());
    }
}

/// A world with the chosen palette and no loaded columns.
fn empty_world(registry: std::sync::Arc<BlockRegistry>) -> World {
    let mut world = World::new();
    world.insert_resource(ChunkManager::new(
        crate::world::WorldConfig::void_spawn_platform(1),
    ));
    world.insert_resource(crate::server::game::types::BlockRegistryResource(registry));
    world
}

/// Load an air column and return it for direct revision-changing edits.
fn load(world: &mut World, x: i32) -> Entity {
    let column = world.spawn(ChunkData::new(Chunk::new(x, 0))).id();
    world
        .resource_mut::<ChunkManager>()
        .insert(ChunkPosition::new(x, 0), column);
    column
}

#[test]
fn next_blast_sees_a_fence_arm_change_across_a_chunk_border() {
    let mut world = empty_world(BlockRegistry::shared_vanilla());
    let west = load(&mut world, 0);
    let east = load(&mut world, 1);
    world
        .get_mut::<ChunkData>(west)
        .unwrap()
        .inner
        .set_block(15, 64, 4, id("oak_fence"));
    let from = DVec3::new(15.85, 65.25, 3.5);
    let to = from + DVec3::Z * 2.0;
    let mut sight = Sight::reuse(&world, from, 8.0, Default::default());
    assert!(sight.clear(from, to));
    let cold = super::super::cells::COLD_CELLS.get();
    let mut sight = Sight::reuse(&world, to, 8.0, sight.scratch);
    assert!(sight.clear(from, to));
    assert_eq!(super::super::cells::COLD_CELLS.get(), cold);
    let scratch = sight.scratch;
    world
        .get_mut::<ChunkData>(east)
        .unwrap()
        .inner
        .set_block(0, 64, 4, id("stone"));
    let mut sight = Sight::reuse(&world, to, 8.0, scratch);
    assert!(!sight.clear(from, to));
    let scratch = sight.scratch;
    world
        .get_mut::<ChunkData>(east)
        .unwrap()
        .inner
        .set_block(0, 64, 4, id("air"));
    let mut sight = Sight::reuse(&world, to, 8.0, scratch);
    assert!(sight.clear(from, to));
}

#[test]
fn chained_tnt_pushes_match_the_full_hurt_path_bit_for_bit() {
    use super::super::{blast_push, hit_for, hurt_mob, worn_knockback_resistance};
    let mut server = crate::GameServer::with_config(crate::ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..Default::default()
    });
    let world = server.ecs.world_mut();
    load(world, 0);
    world.insert_resource(super::super::ExplosionRandom::seeded(91));
    let mut scratch = ExplosionScratch::default();
    BlastIndex::begin(world);
    let tnt = prime_tnt(world, IVec3::new(8, 65, 8), Some("from_explosion")).unwrap();
    assert!(world.get::<crate::entity::mob::ai::MobBrain>(tnt).is_some());
    let mut expected = world.get::<Velocity>(tnt).unwrap().0;
    MOB_HITS.set(0);
    SIGHT_RAYS.set(0);
    for x in [6, 9, 5, 11] {
        let mut blast = anchor_blast(IVec3::new(x, 65, 7));
        blast.power = TNT_POWER;
        let target = Target::mob(
            tnt,
            world.get::<Position>(tnt).unwrap().0,
            world.get::<PhysicsBody>(tnt).unwrap(),
        );
        let seen = full_exposure(world, blast.centre, &target.aabb);
        let (hit, impact) = hit_for(world, &blast, target.distance(blast.damage_centre), seen);
        hurt_mob(world, tnt, hit);
        let resistance = worn_knockback_resistance(world, tnt).value();
        expected += push(blast.centre, target.eyes, impact, resistance) * blast_push(world, tnt);
        hurt_actors(world, &blast, &mut scratch);
        assert_eq!(scratch.targets.len(), 1);
        assert_eq!(
            world
                .get::<Velocity>(tnt)
                .unwrap()
                .0
                .to_array()
                .map(f64::to_bits),
            expected.to_array().map(f64::to_bits)
        );
    }
    BlastIndex::end(world);
    assert_eq!(MOB_HITS.get(), 0);
    assert_eq!(SIGHT_RAYS.get(), 0);
}

#[test]
fn shared_costs_keep_separate_hit_order_and_forget_edited_blocks() {
    use super::super::{Rays, ray_length};
    let mut world = empty_world(BlockRegistry::shared_vanilla());
    let column = load(&mut world, 0);
    let ids = ExplosionBlocks::resolve(registry()).unwrap();
    let centre = DVec3::new(8.5, 64.5, 8.5);
    let mut rays = Rays::default();
    for (change, warm) in [(Some("dirt"), false), (None, true), (Some("air"), false)] {
        if let Some(name) = change {
            world
                .get_mut::<ChunkData>(column)
                .unwrap()
                .inner
                .set_block(9, 64, 8, id(name));
        }
        assert_eq!(
            rays.costs.reuse(&world, centre, ray_length(TNT_POWER)),
            warm
        );
        let mut reached = Vec::new();
        let mut rng = StdRng::seed_from_u64(12);
        let mut expected = Vec::new();
        let broken = blasted_blocks(
            &world,
            &ids,
            centre,
            TNT_POWER,
            f32::MAX,
            &mut rng.clone(),
            Some(&mut expected),
        );
        rays.trace(
            &world,
            &ids,
            centre,
            TNT_POWER,
            f32::MAX,
            &mut rng,
            Some(&mut reached),
        );
        assert_eq!(rays.broken, broken);
        assert_eq!(reached, expected);
        assert_eq!(broken.is_empty(), change == Some("air"));
    }
}

/// A fresh index must agree on who the second blast hit and where.
fn check_second_blast(
    world: &mut World,
    blast: &super::super::Blast,
    scratch: &mut ExplosionScratch,
    moved: Entity,
) {
    hurt_actors(world, blast, scratch);
    BlastIndex::end(world);
    let mut fresh = Vec::new();
    BlastIndex::targets(world, blast, &mut scratch.near, &mut fresh);
    assert!(fresh.iter().any(|t| t.entity == moved));
    let positions = |targets: &[Target]| {
        targets
            .iter()
            .map(|t| (t.entity, t.feet, t.eyes))
            .collect::<Vec<_>>()
    };
    assert_eq!(positions(&scratch.targets), positions(&fresh));
}

/// A first blast breaks the minecart. Its rider steps down three blocks before the next hit.
fn blasts_on_a_ledge(player: bool) {
    use crate::entity::components::Health;
    use crate::entity::mob::{SpawnCause, spawn_mob};
    use crate::entity::riding::{self, Boarding};
    use crate::server::game::capture_replay::Replay;

    let mut replay = Replay::new();
    let floor = if player { 63 } else { 64 };
    for x in 5..=11 {
        for z in 5..=11 {
            replay.set(IVec3::new(x, floor, z), "minecraft:stone");
        }
    }
    let who = replay.player;
    let world = replay.world();
    let at = DVec3::new(8.5, f64::from(floor) + 3.99, 8.5);
    let cart = spawn_mob(world, "minecraft:minecart", at, 0.0, SpawnCause::Spawned).unwrap();
    let rider = if player {
        who
    } else {
        spawn_mob(world, "minecraft:cow", at, 0.0, SpawnCause::Spawned).unwrap()
    };
    world.entity_mut(rider).insert(Health {
        current: 200.0,
        max: 200.0,
    });
    riding::mount(world, rider, cart, Boarding::Belongs).unwrap();
    assert!(world.get::<Position>(rider).unwrap().0.y >= 68.0);
    let mut scratch = ExplosionScratch::default();
    BlastIndex::begin(world);
    let mut blast = anchor_blast(IVec3::new(8, 68, 8));
    blast.power = 2.0;
    hurt_actors(world, &blast, &mut scratch);
    assert!(world.get_entity(cart).is_err());
    assert!(riding::mount_of(world, rider).is_none());
    let mut feet = world.get::<Position>(rider).unwrap().0;
    if player {
        feet.y -= crate::entity::PLAYER_EYE_HEIGHT;
    }
    assert_eq!(feet.y, f64::from(floor) + 1.0);
    blast.centre = feet - DVec3::Y * if player { 3.9 } else { 4.3 };
    blast.damage_centre = blast.centre;
    check_second_blast(world, &blast, &mut scratch, rider);
}

#[test]
fn next_blast_finds_a_mob_below_its_shattered_cart() {
    blasts_on_a_ledge(false);
}

#[test]
fn next_blast_finds_a_player_below_their_shattered_cart() {
    blasts_on_a_ledge(true);
}

#[test]
fn next_blast_finds_a_woken_player_across_a_bucket_boundary() {
    use crate::entity::player_life::sleep::{Sleeping, sleeping_eye};
    use crate::registry::block::StateValue;
    use crate::server::game::{blocks::write_block, capture_replay::Replay};

    let mut replay = Replay::new();
    let player = replay.player;
    let head = IVec3::new(8, 65, 8);
    // Only the spot behind the foot has ground.
    replay.set(head - IVec3::Z * 2 - IVec3::Y, "minecraft:stone");
    let world = replay.world();
    let bed = registry().get_by_name("minecraft:bed").unwrap();
    let foot = bed
        .with_state_value(id("bed"), "direction", StateValue::Int(0))
        .unwrap();
    let pillow = bed
        .with_state_value(foot, "head_piece_bit", StateValue::Byte(1))
        .unwrap();
    write_block(world, head - IVec3::Z, foot, false);
    write_block(world, head, pillow, false);
    world
        .entity_mut(player)
        .insert((Sleeping { head, since: 0 }, Position(sleeping_eye(head))));
    let mut scratch = ExplosionScratch::default();
    BlastIndex::begin(world);
    let mut blast = anchor_blast(head + IVec3::Y * 3);
    blast.power = 2.0;
    hurt_actors(world, &blast, &mut scratch);
    assert!(world.get::<Sleeping>(player).is_none());
    let eyes = world.get::<Position>(player).unwrap().0;
    assert_eq!(eyes.z, 6.5);
    blast.centre = eyes - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT - DVec3::Z * 3.95;
    blast.damage_centre = blast.centre;
    check_second_blast(world, &blast, &mut scratch, player);
}

#[test]
fn next_blast_sees_an_overhanging_pack_block_across_a_column_boundary() {
    use crate::registry::{
        addons::{Addons, tests::pack},
        block::BlockNetworkIds,
        tables::Tables,
    };
    let block = serde_json::json!({"format_version": "1.21.100", "minecraft:block": {
        "description": {"identifier":"test:overhang"},
        "components": {"minecraft:collision_box":{"origin":[-24,0,-8],"size":[16,16,16]}}
    }});
    let mut addons = Addons::read(vec![pack("test", &[("blocks/overhang.json", block)])]);
    let registry = addons.blocks(BlockNetworkIds::Hashed, Tables::vanilla());
    let state = registry.default_state_id_by_name("test:overhang").unwrap();
    let mut world = empty_world(registry);
    load(&mut world, 0);
    let east = load(&mut world, 1);
    let centre = DVec3::new(15.5, 64.5, 6.5);
    let target = Aabb::from_feet(DVec3::new(15.5, 64.0, 10.5), 0.25, 0.25);
    let mut sight = Sight::reuse(&world, centre, 8.0, Default::default());
    assert_eq!(exposure(&mut sight, centre, &target), 1.0);
    let scratch = sight.scratch;
    world
        .get_mut::<ChunkData>(east)
        .unwrap()
        .inner
        .set_block(0, 64, 8, state);
    let mut sight = Sight::reuse(&world, centre, 8.0, scratch);
    let expected = full_exposure(&world, centre, &target);
    assert_eq!(expected, 0.0);
    assert_eq!(exposure(&mut sight, centre, &target), expected);
}

#[test]
fn sight_refreshes_when_a_column_loads_or_unloads_between_blasts() {
    let mut world = empty_world(BlockRegistry::shared_vanilla());
    load(&mut world, 0);
    let from = DVec3::new(15.5, 64.5, 8.5);
    let cell = from.floor().as_ivec3();
    let check = |world: &World, scratch, loaded| {
        let mut sight = Sight::reuse(world, from, 8.0, scratch);
        assert_eq!(sight.open(cell, cell), loaded);
        assert_eq!(sight.clear(from, from + DVec3::X), loaded);
        sight.scratch
    };
    let scratch = check(&world, Default::default(), false);
    let east = load(&mut world, 1);
    let scratch = check(&world, scratch, true);
    world.resource_mut::<ChunkManager>().remove_by_coords(1, 0);
    world.despawn(east);
    check(&world, scratch, false);
}

#[test]
fn healthless_special_hits_and_resisted_pushes_take_the_full_path() {
    use super::super::{blast_push, hit_for, push_only, worn_knockback_resistance};
    use crate::entity::components::{ArmourInventory, Health};
    use crate::entity::cushion::Cushion;
    use crate::entity::end_crystal::EndCrystal;
    use crate::entity::mob::attributes::KnockbackResistance;
    use crate::entity::mob::gear::{GearSlot, MobEquipment, body::BodyGear};
    use crate::entity::mob::life::shulker::Shell;
    use crate::entity::vehicle::{Vehicle, VehicleClass};
    use crate::item::{enchant::with_enchantments, test_support::stack};
    use unastar_rules::ids::Enchantment;

    // Start each case with the same unprotected body so just one component excludes it.
    fn actor(world: &mut World, part: impl Component) -> Entity {
        let entity = prime_tnt(world, IVec3::new(8, 65, 8), Some("from_explosion")).unwrap();
        assert!(world.get::<Health>(entity).is_none());
        assert!(push_only(world, entity));
        world.entity_mut(entity).insert((part, Velocity::default()));
        assert!(!push_only(world, entity));
        entity
    }

    let mut server = crate::GameServer::with_config(crate::ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..Default::default()
    });
    let world = server.ecs.world_mut();
    load(world, 0);
    let boots = with_enchantments(
        &stack("minecraft:netherite_boots", 1),
        [(Enchantment::BlastProtection, 4)],
    );
    let mut gear = MobEquipment::default();
    gear.set(GearSlot::Feet, boots.clone(), false);
    let mut armour = ArmourInventory::new();
    armour.set_boots(boots).unwrap();
    let vehicle = actor(world, Vehicle::new(VehicleClass::Minecart));
    let cushion = actor(world, Cushion);
    let crystal = actor(world, EndCrystal);
    let shell = actor(world, Shell::default());
    let resistant = actor(
        world,
        KnockbackResistance {
            base: 0.5,
            spawn_bonus: None,
        },
    );
    let equipped = actor(world, gear);
    let armoured = actor(world, armour);
    let mount = actor(world, BodyGear(stack("minecraft:netherite_horse_armor", 1)));
    let blast = anchor_blast(IVec3::new(6, 65, 8));
    let mut scratch = ExplosionScratch::default();
    MOB_HITS.set(0);
    hurt_actors(world, &blast, &mut scratch);
    assert_eq!(MOB_HITS.get(), 8);
    assert!(world.get_entity(vehicle).is_err());
    assert!(world.get_entity(cushion).is_err());
    for entity in [crystal, shell, resistant, equipped, armoured, mount] {
        let target = scratch.targets.iter().find(|t| t.entity == entity).unwrap();
        let (_, impact) = hit_for(world, &blast, target.distance(blast.damage_centre), 1.0);
        let resistance = worn_knockback_resistance(world, entity).value();
        let protection = blast_push(world, entity);
        let expected = push(blast.centre, target.eyes, impact, resistance) * protection;
        assert_eq!(world.get::<Velocity>(entity).unwrap().0, expected);
        assert!(impact > 0.0);
        assert_eq!(protection < 1.0, [equipped, armoured].contains(&entity));
        assert_eq!(resistance > 0.0, entity != armoured);
        assert_eq!(expected == DVec3::ZERO, [crystal, shell].contains(&entity));
    }
}
