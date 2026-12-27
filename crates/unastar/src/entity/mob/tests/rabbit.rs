//! The rabbit: its native AddActor, its hops, fleeing players, eating
//! carrots, its coats and breeding, driven through the real tick and
//! interaction paths.

use std::collections::BTreeSet;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use unastar_data::game_rules::GameRuleValue;

use super::facets::{Arena, SURFACE, arena_of, block};
use super::hostile::{assert_add_actor_matches, native};
use crate::entity::components::{GameMode, OnGround, PlayerInput};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::raid_garden::GROWTH_STATE;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{RaidGardenGoal, RandomStrollGoal};
use crate::entity::mob::state::{BreedCooldown, InLove, MateRequest, Persistent};
use crate::entity::mob::*;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::world::chunk::blocks::AIR;
use crate::world::ecs::{ChunkData, ChunkManager};
use crate::world::rules::{Difficulty, GameRules};

const RABBIT: &str = "minecraft:rabbit";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
const CARROT: IVec3 = IVec3::new(5, 64, 0);

pub(super) fn variant(world: &World, mob: Entity) -> i32 {
    appearance_id(world.get::<EntityMetadata>(mob).unwrap(), ids::VARIANT).unwrap()
}

/// An adult of `identifier` whose `VARIANT` is `wanted`.
pub(super) fn adult_with_variant(
    a: &mut Arena,
    identifier: &str,
    feet: DVec3,
    wanted: i32,
) -> Entity {
    for _ in 0..2000 {
        let mob = a.adult(identifier, feet);
        if variant(a.world(), mob) == wanted {
            return mob;
        }
        a.world().despawn(mob);
    }
    panic!("no {identifier} with variant {wanted}");
}

fn is_baby(world: &World, mob: Entity) -> bool {
    let flags = world.get::<ActorFlags>(mob).unwrap();
    flags.get(actor_flags::BABY).unwrap()
}

/// [`arena_of`] on Normal difficulty where no mob spawns by itself.
pub(super) fn field(
    seed: u64,
    mode: GameMode,
    chunks: i32,
    build: impl Fn(IVec3) -> Option<u32>,
) -> Arena {
    let mut a = arena_of(seed, Difficulty::Normal, mode, chunks, build);
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    a
}

/// Every mob but the listed ones.
pub(super) fn others(a: &mut Arena, known: &[Entity]) -> Vec<Entity> {
    let world = a.world();
    world
        .query_filtered::<Entity, With<MobKind>>()
        .iter(world)
        .filter(|mob| !known.contains(mob))
        .collect()
}

/// The baby two mobs in love have when they meet.
pub(super) fn breed(a: &mut Arena, parents: [Entity; 2]) -> Entity {
    for parent in parents {
        a.world()
            .entity_mut(parent)
            .insert(InLove {
                until_tick: u64::MAX,
                player: None,
            })
            .remove::<BreedCooldown>();
    }
    let [first, second] = parents;
    a.world().write_message(MateRequest {
        a: first,
        b: second,
    });
    a.ticks(1);
    let born = others(a, &parents);
    assert_eq!(born.len(), 1, "one baby");
    born[0]
}

/// One hop: how high it rose, and the ground ticks before the next.
#[derive(Debug)]
struct Hop {
    rise: f64,
    rest: Option<u32>,
}

/// The rabbit's hops over `ticks` ticks. On the ground it may only slow
/// down: whatever moves it is a hop.
fn hops(a: &mut Arena, rabbit: Entity, ticks: u32) -> Vec<Hop> {
    let mut hops: Vec<Hop> = Vec::new();
    let mut last = a.feet(rabbit);
    let (mut step, mut grounded, mut rest) = (0.0, true, 0);
    for _ in 0..ticks {
        a.ticks(1);
        let feet = a.feet(rabbit);
        let on_ground = a.world().get::<OnGround>(rabbit).unwrap().0;
        let moved = (feet - last).with_y(0.0).length();
        if on_ground {
            assert!(
                !grounded || moved <= step + 1.0e-9,
                "sped up from {step} to {moved} on the ground"
            );
            rest += 1;
        } else {
            if grounded {
                if let Some(previous) = hops.last_mut() {
                    previous.rest = Some(rest);
                }
                hops.push(Hop {
                    rise: 0.0,
                    rest: None,
                });
                rest = 0;
            }
            let hop = hops.last_mut().expect("in a hop");
            hop.rise = hop.rise.max(feet.y - SURFACE);
        }
        (last, step, grounded) = (feet, moved, on_ground);
    }
    if !grounded {
        // Still in the air: its rise is not known.
        hops.pop();
    }
    hops
}

#[test]
fn spawned_rabbit_add_actor_matches_native_summon() {
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/rabbit.bin"
    ));
    let mut a = field(1, GameMode::Creative, 1, |_| None);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    // BDS drew a brown one.
    let rabbit = adult_with_variant(&mut a, RABBIT, feet, 0);
    assert_add_actor_matches(a.world(), RABBIT, rabbit, &native);
}

/// The first 34 ticks of a rabbit of BDS 1.26.71 on its way to a carrot nine
/// blocks off: how far it got across and how high it was, tick by tick.
const TEMPTED: [(f64, f64); 34] = [
    (0.608, 0.150),
    (0.955, 0.219),
    (1.271, 0.207),
    (1.572, 0.118),
    (1.854, 0.000),
    (2.110, 0.000),
    (2.377, 0.250),
    (2.530, 0.417),
    (2.676, 0.501),
    (2.815, 0.506),
    (2.949, 0.432),
    (3.078, 0.282),
    (3.195, 0.056),
    (3.302, 0.000),
    (3.399, 0.000),
    (3.578, 0.250),
    (3.683, 0.417),
    (3.786, 0.501),
    (3.887, 0.506),
    (3.985, 0.432),
    (4.082, 0.282),
    (4.170, 0.056),
    (4.250, 0.000),
    (4.323, 0.000),
    (4.490, 0.250),
    (4.588, 0.417),
    (4.684, 0.501),
    (4.779, 0.506),
    (4.872, 0.432),
    (4.964, 0.282),
    (5.048, 0.056),
    (5.124, 0.000),
    (5.193, 0.000),
    (5.358, 0.250),
];

/// `movement.skip` and `jump.dynamic`: a tempted rabbit sets out with the fast
/// hop and goes on with regular ones, a tick on the ground between them, as
/// BDS's did, some six hundredths farther; a strolling one takes only the regular hop. It moves by nothing
/// but hops.
#[test]
fn a_rabbit_moves_only_by_the_hops_its_definition_gives_it() {
    let mut a = field(5, GameMode::Creative, 2, |_| None);
    a.move_player(DVec3::new(-24.5, SURFACE, -24.5));
    let rabbit = a.adult(RABBIT, GROUND);
    // More than 32 blocks from the player it may despawn after 30 seconds.
    a.world().entity_mut(rabbit).insert(Persistent);
    let slow = hops(&mut a, rabbit, 4000);
    assert!(slow.len() > 3, "{} hops", slow.len());
    for hop in &slow {
        assert!((hop.rise - 0.506).abs() < 1.0e-3, "{hop:?}");
        assert!(hop.rest.is_none_or(|rest| rest >= 1), "{hop:?}");
    }

    let mut a = field(5, GameMode::Survival, 2, |_| None);
    let rabbit = a.adult(RABBIT, GROUND);
    a.world().entity_mut(rabbit).remove::<RandomStrollGoal>();
    a.move_player(GROUND + DVec3::X * 9.0);
    let player = a.player;
    a.world().entity_mut(player).insert(PlayerInput {
        sneaking: true,
        ..PlayerInput::default()
    });
    a.hold("minecraft:carrot", 1);
    super::pets::wait(&mut a, 40, "it sets out", |a| {
        a.feet(rabbit).distance(GROUND) > 0.1
    });
    let first = a.feet(rabbit) - GROUND;
    assert!((first.x - TEMPTED[0].0).abs() < 0.01, "{first}");
    let mut gaps = Vec::new();
    for (tick, (across, up)) in TEMPTED.into_iter().enumerate().skip(1) {
        a.ticks(1);
        let feet = a.feet(rabbit) - GROUND;
        gaps.push(feet.with_y(0.0).length() - across);
        assert!((feet.y - up).abs() < 0.01, "{} at {tick}, BDS {up}", feet.y);
    }
    // BDS's does not push itself on in the last ticks of a hop, ours does.
    assert!(
        gaps.iter().all(|gap| (-0.02..0.35).contains(gap)),
        "{gaps:?}"
    );
}

#[test]
fn a_tempted_rabbit_jumps_up_a_block() {
    let stone = block("minecraft:stone");
    let mut a = field(6, GameMode::Survival, 1, |pos| {
        (pos.y == 64 && pos.x >= 4).then_some(stone)
    });
    let rabbit = a.adult(RABBIT, GROUND);
    a.move_player(DVec3::new(9.5, SURFACE + 1.0, 0.5));
    a.hold("minecraft:carrot", 1);
    let climbed = (0..400).any(|_| {
        a.ticks(1);
        let feet = a.feet(rabbit);
        feet.x > 4.0 && feet.y == SURFACE + 1.0
    });
    assert!(climbed, "stuck at {}", a.feet(rabbit));
}

/// `behavior.avoid_mob_type`: a player within 8 blocks sends the rabbit
/// `max_flee` (10) blocks away, less the reach of its last waypoint; one 12
/// blocks off does not.
#[test]
fn a_rabbit_flees_a_player_that_comes_near() {
    let mut a = field(7, GameMode::Survival, 2, |_| None);
    let rabbit = a.adult(RABBIT, GROUND);
    a.world().entity_mut(rabbit).remove::<RandomStrollGoal>();
    a.move_player(DVec3::new(12.5, SURFACE, 0.5));
    a.ticks(60);
    assert!(a.feet(rabbit).distance(GROUND) < 0.1, "nobody is near");
    let player = DVec3::new(4.5, SURFACE, 0.5);
    a.move_player(player);
    let fled = (0..400).any(|_| {
        a.ticks(1);
        a.feet(rabbit).distance(player) >= 9.0
    });
    assert!(fled, "at {}", a.feet(rabbit));
}

/// A field of one ripe carrot, five blocks from a rabbit nobody disturbs.
fn garden(seed: u64) -> (Arena, Entity) {
    let ripe = {
        let carrots = BlockRegistry::vanilla()
            .get_by_name("minecraft:carrots")
            .unwrap();
        carrots
            .with_state_value(carrots.default_state_id, GROWTH_STATE, StateValue::Int(7))
            .unwrap()
    };
    let farmland = block("minecraft:farmland");
    let mut a = field(seed, GameMode::Creative, 2, move |pos| {
        if pos == CARROT {
            Some(ripe)
        } else {
            (pos == CARROT - IVec3::Y).then_some(farmland)
        }
    });
    a.move_player(DVec3::new(-24.5, SURFACE, -24.5));
    // The crop must not grow back between two bites.
    a.world()
        .resource_mut::<GameRules>()
        .set_value("randomtickspeed", GameRuleValue::Int(0))
        .expect("a BDS rule");
    let rabbit = a.adult(RABBIT, GROUND);
    // More than 32 blocks from the player it may despawn after 30 seconds.
    a.world()
        .entity_mut(rabbit)
        .insert(Persistent)
        .remove::<RandomStrollGoal>();
    looks_near(&mut a, rabbit);
    (a, rabbit)
}

/// Let `mob` look for its crop in 121 blocks around it instead of thousands.
pub(super) fn looks_near(a: &mut Arena, mob: Entity) {
    let mut goal = a.world().get_mut::<RaidGardenGoal>(mob).unwrap();
    (goal.search_range, goal.search_height) = (5, 0);
}

fn growth(world: &World) -> Option<i32> {
    let state = world.block_at(CARROT).unwrap();
    if state == *AIR {
        return None;
    }
    match world
        .registry()
        .get_by_runtime_id(state)
        .unwrap()
        .state_value(state, GROWTH_STATE)
    {
        Some(StateValue::Int(stage)) => Some(stage),
        other => panic!("{other:?}"),
    }
}

/// `behavior.raid_garden`: the rabbit eats the ripe carrot a stage every
/// two seconds and is full after six bites.
#[test]
fn a_rabbit_eats_a_ripe_carrot_until_it_is_full() {
    let (mut a, rabbit) = garden(8);
    let mut bites = Vec::new();
    let mut last = growth(a.world());
    for tick in 0..2000u32 {
        a.ticks(1);
        let now = growth(a.world());
        if now != last {
            bites.push((tick, now));
            last = now;
        }
    }
    let stages: Vec<_> = bites.iter().map(|(_, stage)| *stage).collect();
    assert_eq!(stages, [6, 5, 4, 3, 2, 1].map(Some));
    for pair in bites.windows(2) {
        assert!(pair[1].0 - pair[0].0 >= 40, "{bites:?}");
    }
    let beside = CARROT.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    assert!(a.feet(rabbit).distance(beside) < 2.0);
}

/// `CarrotsEaten` and `MoreCarrotTicks`: a rabbit that ate its fill is
/// still full after its chunk was unloaded, and its coat is the one it
/// showed even when no component group of it says so.
#[test]
fn a_reloaded_rabbit_is_as_full_and_as_coloured_as_before() {
    let (mut a, rabbit) = garden(12);
    let ripe = a.world().block_at(CARROT).unwrap();
    super::pets::wait(&mut a, 2000, "its six bites", |a| {
        growth(a.world()) == Some(1)
    });
    a.ticks(5);
    crate::server::game::blocks::set_block(a.world(), CARROT, ripe, false);
    let coat = 5 - variant(a.world(), rabbit);
    let world = a.world();
    world
        .get_mut::<EntityMetadata>(rabbit)
        .unwrap()
        .set_int(ids::VARIANT, coat);
    let record = persistence::encode_for_tests(world, rabbit);
    world.despawn(rabbit);
    let rabbit = persistence::restore_mob(world, &record).unwrap();
    assert_eq!(variant(world, rabbit), coat);
    a.ticks(600);
    assert_eq!(growth(a.world()), Some(7), "full for 100 seconds");
}

/// `search_range`, `search_height`: how soon a rabbit goes for a garden is the
/// number of ripe carrots over the blocks of its box, a tick. BDS 1.26.71's
/// rabbits among 36 and 100 of them took 66 ticks a carrot found on average.
#[test]
fn a_rabbit_finds_a_field_sooner_than_a_carrot() {
    let mut found = Vec::new();
    for side in [3, 9] {
        let ripe = {
            let carrots = BlockRegistry::vanilla()
                .get_by_name("minecraft:carrots")
                .unwrap();
            let first = carrots.default_state_id;
            carrots
                .with_state_value(first, GROWTH_STATE, StateValue::Int(7))
                .unwrap()
        };
        let mut a = field(31, GameMode::Creative, 2, move |pos| {
            let inside = (4..4 + side).contains(&pos.x) && (4..4 + side).contains(&pos.z);
            (inside && pos.y == 64).then_some(ripe)
        });
        a.move_player(DVec3::new(-24.5, SURFACE, -24.5));
        let mut waited = 0;
        for _ in 0..12 {
            let rabbit = a.adult(RABBIT, GROUND);
            a.world().entity_mut(rabbit).remove::<RandomStrollGoal>();
            while a.feet(rabbit).distance(GROUND) < 0.5 {
                a.ticks(1);
                waited += 1;
                assert!(waited < 40_000, "none of {side} x {side}");
            }
            a.world().despawn(rabbit);
        }
        found.push(f64::from(waited) / 12.0);
    }
    // 33 x 33 x 3 blocks over 9 and 81 carrots: 363 and 40 ticks.
    assert!((180.0..=700.0).contains(&found[0]), "{found:?}");
    assert!((20.0..=95.0).contains(&found[1]), "{found:?}");
}

#[test]
fn a_rabbit_leaves_carrots_alone_without_mob_griefing() {
    let (mut a, _) = garden(8);
    a.world().resource_mut::<GameRules>().mob_griefing = false;
    a.ticks(600);
    assert_eq!(growth(a.world()), Some(7));
}

/// The coats of 150 rabbits spawned in each biome, as their spawn event
/// draws them: gold in the desert, white and splotched in the snow, brown,
/// black and salt elsewhere.
#[test]
fn a_rabbits_coat_follows_its_biome() {
    for (biome, coats) in [
        ("minecraft:desert", vec![4]),
        ("minecraft:ice_plains", vec![1, 3]),
        ("minecraft:flower_forest", vec![0, 2, 5]),
    ] {
        let mut a = field(9, GameMode::Creative, 1, |_| None);
        let id = unastar_data::biomes::get(biome).unwrap().id;
        let world = a.world();
        let chunk = world
            .resource::<ChunkManager>()
            .get_by_coords(0, 0)
            .unwrap();
        world
            .get_mut::<ChunkData>(chunk)
            .unwrap()
            .inner
            .set_biome(id);
        let seen: BTreeSet<i32> = (0..150)
            .map(|_| {
                let rabbit =
                    spawn_mob(world, RABBIT, GROUND, 0.0, SpawnCause::Spawned).expect(RABBIT);
                let coat = variant(world, rabbit);
                world.despawn(rabbit);
                coat
            })
            .collect();
        assert_eq!(Vec::from_iter(seen), coats, "{biome}");
    }
}

/// `breedable` and `behavior.breed`, fed by hand: two rabbits make a kit.
#[test]
fn two_fed_rabbits_make_a_baby() {
    let mut a = field(10, GameMode::Survival, 1, |_| None);
    let parents = [
        a.adult(RABBIT, GROUND),
        a.adult(RABBIT, GROUND + DVec3::X * 3.0),
    ];
    a.hold("minecraft:dandelion", 2);
    a.move_player(GROUND + DVec3::X * 1.5);
    for parent in parents {
        a.interact(parent);
        assert!(a.world().get::<InLove>(parent).is_some());
    }
    // Rabbits run from a player this near.
    a.move_player(DVec3::new(12.5, SURFACE, 12.5));
    let mut born = Vec::new();
    for _ in 0..600 {
        a.ticks(1);
        born = others(&mut a, &parents);
        if !born.is_empty() {
            break;
        }
    }
    assert_eq!(born.len(), 1, "one baby");
    assert!(is_baby(a.world(), born[0]));
}

/// `offspring.mutation_factor.variant` 0.2: four kits in five wear a
/// parent's coat; the rest draw their own, about one in eight ends up with another.
#[test]
fn kits_take_a_parents_coat_four_times_in_five() {
    let mut a = field(11, GameMode::Creative, 1, |_| None);
    let parents = [
        adult_with_variant(&mut a, RABBIT, GROUND, 2),
        adult_with_variant(&mut a, RABBIT, GROUND, 2),
    ];
    let mut inherited = 0;
    for _ in 0..200 {
        let kit = breed(&mut a, parents);
        inherited += u32::from(variant(a.world(), kit) == 2);
        a.world().despawn(kit);
    }
    // 0.8 inherit it, and 0.4 of the others draw black anyway: 176 of 200.
    assert!((156..=194).contains(&inherited), "{inherited} of 200");
}
