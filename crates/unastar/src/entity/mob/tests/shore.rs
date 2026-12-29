//! The dolphin, axolotl, turtle and frog. Their summons against the BDS
//! 1.26.51 captures, then what sets them apart through real ticks: crossing
//! the shore, drying out, nests, playing dead, hunting, croaking and meals.
//! Hatching and trampling are in `server::game::eggs`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::aquatic::with_groups;
use super::drowned::pool;
use super::facets::{Arena, SURFACE, block};
use super::hostile::{assert_add_actor_matches, native};
use super::rabbit::{adult_with_variant, breed, field, others, variant};
use crate::ecs::TickCounter;
use crate::entity::components::{
    ActiveEffect, AirSupply, EffectType, Effects, GameMode, Health, MainInventory, OnGround,
    PhysicsBody, Position, Velocity,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::{GroupChange, apply_pending_definitions, queue_group_change};
use crate::entity::mob::components::swim::{FlockingConfig, RandomSwimGoal};
use crate::entity::mob::components::{
    AvoidMobTypeGoal, BreedGoal, CroakGoal, DamageOverTime, GoHomeGoal, Home, JumpToBlockGoal,
    KnockbackPower, LayEggGoal, MoveToLandGoal, MoveToWaterGoal, OffspringConfig, RandomBreachGoal,
    RandomLookAroundGoal, RandomStrollGoal, SwimUpForBreathGoal, SwimWithEntityGoal,
};
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::life::drying::{Drying, splash_water};
use crate::entity::mob::state::{AttackTarget, Dead, InLove, LastHurt};
use crate::entity::mob::*;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::living_liquid;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockId, LiquidKind};
use crate::registry::collision::Aabb;

const DOLPHIN: &str = "minecraft:dolphin";
const AXOLOTL: &str = "minecraft:axolotl";
const TURTLE: &str = "minecraft:turtle";
const FROG: &str = "minecraft:frog";
/// The middle of the pool's water (x 3..=19, y 64..=70, z -7..=7).
const MIDDLE: DVec3 = DVec3::new(11.5, 66.0, 0.5);
/// On the floor outside the pool.
const ASIDE: DVec3 = DVec3::new(-4.5, SURFACE, 12.5);
const ASHORE: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
/// In the pond of [`beach`].
const AFLOAT: DVec3 = DVec3::new(9.5, 62.0, 0.5);

/// A flat of sand with a pond three deep let into it (x 5..=14, z -6..=6),
/// the player out of the way.
fn beach(seed: u64) -> Arena {
    let [sand, water] = [block("minecraft:sand"), block("minecraft:water")];
    let mut a = field(seed, GameMode::Creative, 1, move |pos| {
        let pond = (5..=14).contains(&pos.x) && (-6..=6).contains(&pos.z);
        match pos.y {
            61..=63 if pond => Some(water),
            60..=63 => Some(sand),
            _ => None,
        }
    });
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    a
}

fn flag(a: &mut Arena, mob: Entity, index: u32) -> bool {
    a.world()
        .get::<ActorFlags>(mob)
        .unwrap()
        .get(index)
        .unwrap()
}

fn has<T: Component>(a: &mut Arena, mob: Entity) -> bool {
    a.world().get::<T>(mob).is_some()
}

fn in_water(a: &mut Arena, mob: Entity) -> bool {
    let feet = a.feet(mob);
    let world = a.world();
    let body = world.get::<PhysicsBody>(mob).unwrap();
    let aabb = Aabb::from_feet(feet, body.width, body.height);
    living_liquid(world, aabb) == Some(LiquidKind::Water)
}

/// Take away the goals that move a mob about by themselves.
fn calm(a: &mut Arena, mob: Entity) {
    a.world().entity_mut(mob).remove::<(
        RandomSwimGoal,
        RandomStrollGoal,
        RandomLookAroundGoal,
        RandomBreachGoal,
        JumpToBlockGoal,
        FlockingConfig,
    )>();
}

fn hit(damage: f32) -> combat::Hit {
    combat::Hit {
        damage,
        cause: ActorDamageCause::EntityAttack,
        attacker: None,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

fn add_group(a: &mut Arena, mob: Entity, name: &str) {
    let world = a.world();
    let definition = world.get::<MobKind>(mob).unwrap().0.definition.clone();
    queue_group_change(
        world,
        mob,
        GroupChange::Add(definition.group(name).unwrap()),
    )
    .unwrap();
    apply_pending_definitions(world);
}

/// Every position up to 14 blocks from the middle of the field whose block
/// is `id`.
fn blocks_of(a: &mut Arena, id: BlockId) -> Vec<IVec3> {
    let world = a.world();
    let mut found = Vec::new();
    for y in 60..=66 {
        for x in -14..=14 {
            for z in -14..=14 {
                let pos = IVec3::new(x, y, z);
                if world
                    .block_at(pos)
                    .is_some_and(|state| BlockRegistry::vanilla().is(state, id))
                {
                    found.push(pos);
                }
            }
        }
    }
    found
}

fn survival(a: &mut Arena) {
    let player = a.player;
    *a.world().get_mut::<GameMode>(player).unwrap() = GameMode::Survival;
}

fn held(a: &mut Arena) -> (String, u8) {
    let player = a.player;
    let inventory = a.world().get::<MainInventory>(player).unwrap();
    let stack = inventory.0.item(0).cloned().unwrap_or_default();
    (stack.item_id().to_owned(), stack.count)
}

/// The spawned mob's `AddActor` equals the native summon's, for the spawns
/// the captures happened to draw: a golden axolotl, a baby dolphin.
#[test]
fn shore_animal_add_actors_match_the_native_summons() {
    macro_rules! summon {
        ($name:literal) => {
            native(include_bytes!(concat!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/",
                $name,
                ".bin"
            )))
        };
    }
    let mut a = beach(1);
    let drawn: [(&str, &[&str], _); 4] = [
        (
            AXOLOTL,
            &["axolotl_adult", "axolotl_in_water", "axolotl_gold"],
            summon!("axolotl"),
        ),
        (
            DOLPHIN,
            &["dolphin_baby", "dolphin_swimming_navigation"],
            summon!("dolphin"),
        ),
        (TURTLE, &["minecraft:adult"], summon!("turtle")),
        (FROG, &["temperate_frog"], summon!("frog")),
    ];
    for (identifier, groups, native) in drawn {
        let mob = with_groups(&mut a, identifier, ASHORE, groups);
        assert_add_actor_matches(a.world(), identifier, mob, &native);
        a.world().despawn(mob);
    }
}

// ----- the shore -----

/// `move_to_water`, `movement.amphibious`, `navigation.generic`: a dolphin,
/// an axolotl, a turtle and a pregnant frog on land look for water and get into
/// it, the wide turtle over the bank's edge too. Without the goal a turtle stays dry.
#[test]
fn stranded_animals_go_back_to_the_water() {
    for (identifier, looks) in [
        (DOLPHIN, true),
        (AXOLOTL, true),
        (TURTLE, true),
        (FROG, true),
        (TURTLE, false),
    ] {
        let mut a = beach(2);
        let mob = a.adult(identifier, ASHORE);
        calm(&mut a, mob);
        if identifier == FROG {
            // Only a pregnant one looks for water, beside its spot for the spawn.
            add_group(&mut a, mob, "pregnant");
            a.world()
                .entity_mut(mob)
                .remove::<(LayEggGoal, CroakGoal)>();
        }
        if !looks {
            a.world().entity_mut(mob).remove::<MoveToWaterGoal>();
        }
        let ticks = if looks { 4000 } else { 600 };
        let wet = (0..ticks).any(|_| {
            a.ticks(1);
            in_water(&mut a, mob)
        });
        assert_eq!(wet, looks, "{identifier} at {}", a.feet(mob));
    }
}

/// `move_to_land`: a frog and a turtle in the pond climb out over its bank
/// and stay a while; a frog without the goal keeps its height in the water.
#[test]
fn swimming_animals_come_ashore() {
    for (identifier, looks) in [(FROG, true), (TURTLE, true), (FROG, false)] {
        let mut a = beach(3);
        let mob = a.adult(identifier, AFLOAT);
        calm(&mut a, mob);
        if !looks {
            a.world().entity_mut(mob).remove::<MoveToLandGoal>();
        }
        let ticks = if looks { 4000 } else { 300 };
        let landed = (0..ticks).any(|_| {
            a.ticks(1);
            !in_water(&mut a, mob) && a.world().get::<OnGround>(mob).unwrap().0
        });
        let feet = a.feet(mob);
        assert_eq!(landed, looks, "{identifier} at {feet}");
        if !looks {
            assert!((feet.y - AFLOAT.y).abs() < 0.2, "it sank to {feet}");
            continue;
        }
        assert!((feet.y - SURFACE).abs() < 1.0e-6, "{identifier} at {feet}");
        for _ in 0..constants::SEEK_REST_TICKS - 20 {
            a.ticks(1);
            assert!(!in_water(&mut a, mob), "{identifier} went straight back");
        }
    }
}

/// `panic` with `prefer_water`: a hurt turtle beside the pond flees into it.
#[test]
fn a_hurt_turtle_flees_into_the_water() {
    let mut a = beach(4);
    let turtle = a.adult(TURTLE, DVec3::new(3.0, SURFACE, 0.5));
    calm(&mut a, turtle);
    a.world().entity_mut(turtle).remove::<MoveToWaterGoal>();
    let fled = (0..1200).any(|tick| {
        // Its panic lasts two seconds a hit.
        if tick % 30 == 0 {
            combat::hurt_mob(a.world(), turtle, hit(0.0));
        }
        a.ticks(1);
        in_water(&mut a, turtle)
    });
    assert!(fled, "it is at {}", a.feet(turtle));
}

// ----- drying out -----

/// `environment_sensor`, `drying_out_timer`, `damage_over_time`: on land an
/// axolotl's and a dolphin's timer runs down and then they are hurt again
/// and again; back in water it stops. A splash of water brings a dried out
/// axolotl back for a while, a dolphin not.
#[test]
fn water_animals_dry_out_on_land() {
    for (identifier, seconds, bottle) in [(AXOLOTL, 300, true), (DOLPHIN, 120, false)] {
        let mut a = beach(5);
        let mob = a.adult(identifier, ASHORE);
        calm(&mut a, mob);
        let now = |a: &mut Arena| a.world().resource::<TickCounter>().current;
        let drying = |a: &mut Arena| a.world().get::<Drying>(mob).copied();
        let left = (0..60).find_map(|_| {
            a.ticks(1);
            let now = now(&mut a);
            match drying(&mut a) {
                Some(Drying::Until(tick)) => Some(tick - now),
                _ => None,
            }
        });
        let full: u64 = seconds * 20;
        assert!(
            left.is_some_and(|left| (full - 1..=full).contains(&left)),
            "{identifier}: {left:?} ticks left"
        );
        // Hold it there, the timer all but run down.
        a.world().entity_mut(mob).remove::<MoveToWaterGoal>();
        let soon = now(&mut a) + 2;
        a.world().entity_mut(mob).insert(Drying::Until(soon));
        a.ticks(5);
        assert_eq!(drying(&mut a), Some(Drying::DriedOut), "{identifier}");
        assert!(has::<DamageOverTime>(&mut a, mob), "{identifier}");
        let health = |a: &mut Arena| a.world().get::<Health>(mob).unwrap().current;
        let before = health(&mut a);
        a.ticks(40);
        // One a time, as often as the hurt timer lets.
        let lost = before - health(&mut a);
        assert!((3.0..=5.0).contains(&lost), "{identifier} lost {lost}");

        splash_water(a.world(), ASHORE + DVec3::X);
        a.ticks(2);
        assert_eq!(has::<DamageOverTime>(&mut a, mob), !bottle, "{identifier}");
        let dries = matches!(drying(&mut a), Some(Drying::Until(_)));
        assert_eq!(dries, bottle, "{identifier}");

        a.world().get_mut::<Position>(mob).unwrap().0 = AFLOAT;
        a.ticks(4);
        assert!(!has::<DamageOverTime>(&mut a, mob), "{identifier}");
        assert!(!has::<Drying>(&mut a, mob), "{identifier}");
    }
}

/// `HomePos` and `TicksRemainingUntilDryOut`: a turtle and a drying axolotl
/// that were unloaded go on where they were.
#[test]
fn reloaded_animals_keep_their_home_and_their_timer() {
    let mut a = beach(6);
    let reload = |a: &mut Arena, mob: Entity| {
        let world = a.world();
        let record = persistence::encode_for_tests(world, mob);
        world.despawn(mob);
        persistence::restore_mob(world, &record).unwrap()
    };
    let turtle = a.adult(TURTLE, ASHORE);
    a.world().get_mut::<Position>(turtle).unwrap().0 = ASHORE + DVec3::Z * 9.0;
    let turtle = reload(&mut a, turtle);
    assert_eq!(a.world().get::<Home>(turtle).unwrap().0, ASHORE);

    let axolotl = adult_with_variant(&mut a, AXOLOTL, ASHORE, 2);
    a.ticks(4);
    let now = a.world().resource::<TickCounter>().current;
    a.world()
        .entity_mut(axolotl)
        .insert(Drying::Until(now + 700));
    let axolotl = reload(&mut a, axolotl);
    let world = a.world();
    assert_eq!(
        world.get::<Drying>(axolotl),
        Some(&Drying::Until(now + 700))
    );
    assert_eq!(variant(world, axolotl), 2);
}

// ----- nests -----

/// `breedable` with `causes_pregnancy`, `home`, `go_home`, `lay_egg`: of two
/// fed turtles one gets pregnant instead of having a baby, goes to its beach
/// and lays one to four eggs into the sand, showing `LAYING_EGG`.
#[test]
fn a_fed_pair_of_turtles_leaves_eggs_on_its_beach() {
    let mut a = beach(7);
    let parents = [ASHORE, ASHORE + DVec3::Z * 2.0].map(|feet| {
        let turtle = a.adult(TURTLE, feet);
        calm(&mut a, turtle);
        a.world().entity_mut(turtle).remove::<MoveToWaterGoal>();
        turtle
    });
    a.move_player(ASHORE - DVec3::X * 2.0);
    a.hold("minecraft:seagrass", 2);
    for parent in parents {
        a.interact(parent);
        assert!(has::<InLove>(&mut a, parent));
    }
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let pregnant = (0..700).find_map(|_| {
        a.ticks(1);
        parents
            .into_iter()
            .find(|&parent| has::<GoHomeGoal>(&mut a, parent))
    });
    let mother = pregnant.expect("one is pregnant");
    assert!(others(&mut a, &parents).is_empty(), "a baby without an egg");
    // Not the authored 700 ticks on average.
    a.world().get_mut::<GoHomeGoal>(mother).unwrap().interval = 1;
    let (mut nesting, mut digging) = (false, false);
    let laid = (0..3000).any(|_| {
        a.ticks(1);
        digging |= flag(&mut a, mother, actor_flags::LAYING_EGG);
        let wants = has::<LayEggGoal>(&mut a, mother);
        nesting |= wants;
        nesting && !wants
    });
    assert!(laid && digging, "laid {laid}, dug {digging}");
    let eggs = blocks_of(&mut a, BlockId::TURTLE_EGG);
    assert_eq!(eggs.len(), 1);
    let below = a.world().block_at(eggs[0] - IVec3::Y);
    assert_eq!(below, Some(block("minecraft:sand")));
    a.ticks(2);
    assert!(!flag(&mut a, mother, actor_flags::LAYING_EGG));
}

/// `go_home`: a pregnant turtle away from its beach goes back there first,
/// here through the pond that lies between.
#[test]
fn a_pregnant_turtle_goes_home_to_lay() {
    let mut a = beach(8);
    let turtle = a.adult(TURTLE, DVec3::new(17.5, SURFACE, 0.5));
    calm(&mut a, turtle);
    a.world()
        .entity_mut(turtle)
        .remove::<(MoveToWaterGoal, MoveToLandGoal)>();
    let home = ASHORE;
    a.world().get_mut::<Home>(turtle).unwrap().0 = home;
    add_group(&mut a, turtle, "minecraft:pregnant");
    a.world().get_mut::<GoHomeGoal>(turtle).unwrap().interval = 1;
    let arrived = (0..4000).any(|_| {
        a.ticks(1);
        has::<LayEggGoal>(&mut a, turtle)
    });
    let feet = a.feet(turtle);
    assert!(arrived, "it is at {feet}");
    assert!(feet.distance(home) < 5.0, "it lays at {feet}");
}

/// `lay_egg` on water: a pregnant frog swims under the surface of the pond
/// and leaves its spawn on it. Its definition names sand as well, but frog
/// spawn does not stay there: of all the blocks around, only the pond's top
/// layer takes it, so the draw of the block does not matter.
#[test]
fn a_pregnant_frog_lays_its_spawn_on_water() {
    let mut a = beach(9);
    let frog = a.adult(FROG, DVec3::new(3.5, SURFACE, 0.5));
    calm(&mut a, frog);
    a.world().entity_mut(frog).remove::<CroakGoal>();
    add_group(&mut a, frog, "pregnant");
    let goal = a.world().get::<LayEggGoal>(frog).unwrap().clone();
    let sand = BlockRegistry::vanilla().block_id(block("minecraft:sand"));
    assert!(goal.on.contains(&sand.unwrap().0), "the pack names sand");
    let mut takes = 0;
    for x in -14..=14 {
        for y in 60..=66 {
            for z in -14..=14 {
                let on = IVec3::new(x, y, z);
                if ai::shore::takes_egg(a.world(), &goal, on) {
                    assert_eq!(a.world().block_at(on), Some(block("minecraft:water")));
                    takes += 1;
                }
            }
        }
    }
    assert_eq!(takes, 10 * 13, "the top of the pond");

    let laid = (0..4000).any(|_| {
        a.ticks(1);
        !has::<LayEggGoal>(&mut a, frog)
    });
    assert!(laid, "the frog is at {}", a.feet(frog));
    let spawn = blocks_of(&mut a, BlockId::FROG_SPAWN)[0];
    let below = a.world().block_at(spawn - IVec3::Y);
    assert_eq!(below, Some(block("minecraft:water")));
}

/// `ageable.drop_items`: a turtle that grows up leaves a scute.
#[test]
fn a_grown_turtle_drops_a_scute() {
    let mut a = beach(10);
    let baby = a.spawn(TURTLE, ASHORE, true);
    let now = a.world().resource::<TickCounter>().current;
    a.world()
        .entity_mut(baby)
        .insert(BabyAge::Growing { grow_tick: now + 1 });
    a.ticks(4);
    assert!(!flag(&mut a, baby, actor_flags::BABY));
    assert_eq!(a.take_drops(), [("minecraft:turtle_scute".to_owned(), 1)]);
}

// ----- the axolotl -----

/// `play_dead`: an axolotl hurt below 8 health in water lies still with
/// `PLAYING_DEAD`, heals, and wakes after ten seconds. On land it does not.
#[test]
fn a_badly_hurt_axolotl_plays_dead_in_water() {
    let mut a = pool(20, GameMode::Creative, false);
    a.move_player(ASIDE);
    let axolotl = a.adult(AXOLOTL, MIDDLE);
    calm(&mut a, axolotl);
    a.ticks(2);
    combat::hurt_mob(a.world(), axolotl, hit(7.0));
    a.ticks(1);
    assert!(flag(&mut a, axolotl, actor_flags::PLAYING_DEAD));
    let world = a.world();
    assert!(ai::play_dead::plays_dead(world, axolotl));
    let effects = world.get::<Effects>(axolotl).unwrap();
    assert!(effects.has(EffectType::REGENERATION));
    let start = a.feet(axolotl);
    a.ticks(50);
    // Another hit does not keep it down for longer.
    assert!(combat::hurt_mob(a.world(), axolotl, hit(0.5)) > 0.0);
    a.ticks(145);
    assert!(flag(&mut a, axolotl, actor_flags::PLAYING_DEAD));
    assert!(a.feet(axolotl).distance(start) < 1.0, "it swam off");
    let healed = a.world().get::<Health>(axolotl).unwrap().current;
    assert!(healed > 7.0, "{healed}");
    a.ticks(10);
    assert!(!flag(&mut a, axolotl, actor_flags::PLAYING_DEAD));

    let dry = a.adult(AXOLOTL, ASIDE + DVec3::Z * 2.0);
    combat::hurt_mob(a.world(), dry, hit(7.0));
    a.ticks(2);
    assert!(!flag(&mut a, dry, actor_flags::PLAYING_DEAD));
}

/// No mob keeps or takes a target that plays dead.
#[test]
fn a_hunter_loses_an_axolotl_that_plays_dead() {
    let mut a = pool(21, GameMode::Creative, false);
    a.move_player(ASIDE);
    let axolotl = a.adult(AXOLOTL, MIDDLE);
    a.world().entity_mut(axolotl).remove::<ai::MobBrain>();
    let drowned = a.adult("minecraft:drowned", MIDDLE + DVec3::X * 5.0);
    let hunts = |a: &mut Arena| {
        a.world()
            .get::<AttackTarget>(drowned)
            .is_some_and(|target| target.0 == axolotl)
    };
    let found = (0..600).any(|_| {
        a.ticks(1);
        hunts(&mut a)
    });
    assert!(found, "the drowned never hunts an axolotl");
    let mut mob = a.world().entity_mut(axolotl);
    ai::set_flag(&mut mob, actor_flags::PLAYING_DEAD, true);
    for _ in 0..100 {
        a.ticks(1);
        if a.world().get_entity(axolotl).is_err() {
            break;
        }
    }
    assert!(!hunts(&mut a), "it still hunts it");
}

/// `nearest_attackable_target`, `melee_box_attack`, `attack` and
/// `attack_cooldown`: an axolotl goes for a cod beside it and rests after
/// the attack.
#[test]
fn an_axolotl_hunts_fish() {
    let mut a = pool(22, GameMode::Creative, false);
    a.move_player(ASIDE);
    let axolotl = a.adult(AXOLOTL, MIDDLE);
    calm(&mut a, axolotl);
    let cod = a.adult("minecraft:cod", MIDDLE + DVec3::X * 3.0);
    a.world().entity_mut(cod).remove::<ai::MobBrain>();
    let bitten = (0..600).any(|_| {
        a.ticks(1);
        a.world().get::<LastHurt>(cod).is_some()
    });
    assert!(bitten, "the axolotl is at {}", a.feet(axolotl));
    a.ticks(3);
    assert!(has::<crate::entity::mob::components::AttackCooldown>(
        &mut a, axolotl
    ));
}

/// `combat_regeneration`: a player that kills what an axolotl hunts gets
/// Regeneration and loses Mining Fatigue; a kill of its own gives nothing.
#[test]
fn killing_an_axolotls_target_helps_the_killer() {
    for hunted in [true, false] {
        let mut a = beach(23);
        let axolotl = a.adult(AXOLOTL, ASHORE + DVec3::Z * 3.0);
        let cod = a.adult("minecraft:cod", ASHORE);
        if hunted {
            a.world().entity_mut(axolotl).insert(AttackTarget(cod));
        }
        let player = a.player;
        let fatigue = ActiveEffect::new(0, 6_000);
        crate::entity::effects::give(a.world(), player, EffectType::MINING_FATIGUE, fatigue);
        a.world().get_mut::<Health>(cod).unwrap().current = 0.5;
        a.move_player(ASHORE - DVec3::X * 2.0);
        combat::player_attack(a.world(), player, cod, &Default::default());
        assert!(has::<Dead>(&mut a, cod));
        let effects = a.world().get::<Effects>(player).unwrap();
        assert_eq!(effects.has(EffectType::REGENERATION), hunted);
        assert_eq!(effects.has(EffectType::MINING_FATIGUE), !hunted);
    }
}

/// `breed_items` and `feed_items` with a `result_item`: an axolotl eats the
/// tropical fish out of its bucket and leaves the water.
#[test]
fn an_axolotl_leaves_the_water_of_a_fish_bucket() {
    for baby in [false, true] {
        let mut a = beach(24);
        survival(&mut a);
        // The spawn event makes adults only; babies are born.
        let age = if baby {
            "axolotl_baby"
        } else {
            "axolotl_adult"
        };
        let axolotl = with_groups(&mut a, AXOLOTL, ASHORE, &[age, "axolotl_in_water"]);
        assert_eq!(flag(&mut a, axolotl, actor_flags::BABY), baby);
        a.move_player(ASHORE - DVec3::X * 2.0);
        a.hold("minecraft:tropical_fish_bucket", 1);
        a.interact(axolotl);
        assert_eq!(held(&mut a), ("minecraft:water_bucket".to_owned(), 1));
        assert_eq!(has::<InLove>(&mut a, axolotl), !baby);
        assert!(a.world().get_entity(axolotl).is_ok());
    }
}

/// `offspring.mutation_factor`: baby axolotls look like a parent, except for
/// the rare blue one, which no parent has to be; the baby from a spawn egg
/// takes the looks of the axolotl it was used on.
#[test]
fn baby_axolotls_look_like_a_parent_or_are_blue() {
    let mut a = beach(25);
    let parents = [2, 3].map(|coat| adult_with_variant(&mut a, AXOLOTL, ASHORE, coat));
    for parent in parents {
        a.world().entity_mut(parent).remove::<ai::MobBrain>();
    }
    for _ in 0..6 {
        let baby = breed(&mut a, parents);
        assert!([2, 3].contains(&variant(a.world(), baby)));
        a.world().despawn(baby);
    }
    a.hold("minecraft:axolotl_spawn_egg", 1);
    a.move_player(ASHORE - DVec3::X * 2.0);
    a.interact(parents[0]);
    let hatched = others(&mut a, &parents);
    assert_eq!(hatched.len(), 1);
    assert_eq!(variant(a.world(), hatched[0]), 2);
    a.world().despawn(hatched[0]);

    for parent in parents {
        let mut offspring = a.world().get_mut::<OffspringConfig>(parent).unwrap();
        offspring.variant_mutation = 1.0;
    }
    let baby = breed(&mut a, parents);
    assert_eq!(variant(a.world(), baby), 4, "blue");
}

// ----- the dolphin -----

/// `swim_up_for_breath`, `breathable`: a dolphin short of air comes up from
/// the bottom of the pool and breathes in; without the goal it drowns there.
#[test]
fn a_dolphin_comes_up_for_air() {
    for comes_up in [true, false] {
        let mut a = pool(30, GameMode::Creative, false);
        a.move_player(ASIDE);
        let dolphin = a.adult(DOLPHIN, DVec3::new(11.5, 64.2, 0.5));
        calm(&mut a, dolphin);
        a.world().entity_mut(dolphin).remove::<SwimWithEntityGoal>();
        if !comes_up {
            a.world()
                .entity_mut(dolphin)
                .remove::<SwimUpForBreathGoal>();
        }
        let full = a.world().get::<AirSupply>(dolphin).unwrap().max_ticks;
        assert_eq!(full, 4800);
        a.ticks(2);
        let mut air = a.world().get_mut::<AirSupply>(dolphin).unwrap();
        air.current_ticks = constants::BREATH_ALARM_TICKS;
        // Out of air after 140 ticks, one that stays down is dead of five hits
        // 80 ticks later.
        a.ticks(if comes_up { 400 } else { 180 });
        let world = a.world();
        let refilled = world.get::<AirSupply>(dolphin).unwrap().current_ticks > full - 400;
        let hurt = world.get::<LastHurt>(dolphin).is_some();
        assert_eq!((refilled, hurt), (comes_up, !comes_up));
    }
}

/// `random_breach`: a dolphin leaps clear of the water and falls back into
/// it.
#[test]
fn a_dolphin_leaps_out_of_the_water() {
    let mut a = pool(31, GameMode::Creative, false);
    a.move_player(ASIDE);
    let dolphin = a.adult(DOLPHIN, DVec3::new(6.5, 68.0, 0.5));
    a.world()
        .entity_mut(dolphin)
        .remove::<(SwimWithEntityGoal, FlockingConfig)>();
    let mut goal = a.world().get_mut::<RandomBreachGoal>(dolphin).unwrap();
    (goal.interval, goal.priority) = (0, 0);
    let (mut highest, mut dry) = (0.0f64, 0);
    for _ in 0..3000 {
        a.ticks(1);
        highest = highest.max(a.feet(dolphin).y);
        dry = if in_water(&mut a, dolphin) {
            0
        } else {
            dry + 1
        };
        assert!(dry < 60, "it left the pool for {}", a.feet(dolphin));
    }
    assert!(highest > 71.5, "it rose to {highest} over the water at 71");
}

/// `swim_with_entity`: a dolphin joins a player that swims, not one that
/// stands beside the pool.
#[test]
fn a_dolphin_swims_with_a_swimming_player() {
    for (swims, player) in [
        (true, DVec3::new(17.5, 66.0, 0.5)),
        (false, DVec3::new(21.5, SURFACE, 0.5)),
    ] {
        let mut a = pool(32, GameMode::Creative, false);
        a.move_player(player);
        let dolphin = a.adult(DOLPHIN, DVec3::new(5.5, 66.0, 0.5));
        calm(&mut a, dolphin);
        let joined = (0..600).any(|_| {
            a.ticks(1);
            a.feet(dolphin).distance(player) < 3.0
        });
        assert_eq!(joined, swims, "it is at {}", a.feet(dolphin));
    }
}

/// `bribeable`: a dolphin takes one fish and shows `BRIBED`; it takes the
/// next only after the cooldown, and never seagrass.
#[test]
fn a_dolphin_takes_one_bribe_at_a_time() {
    let mut a = beach(33);
    survival(&mut a);
    let dolphin = a.adult(DOLPHIN, ASHORE);
    a.world().entity_mut(dolphin).remove::<ai::MobBrain>();
    a.move_player(ASHORE - DVec3::X * 2.0);
    a.hold("minecraft:seagrass", 1);
    a.interact(dolphin);
    assert_eq!(held(&mut a).1, 1);
    a.hold("minecraft:cod", 3);
    for _ in 0..2 {
        a.interact(dolphin);
        assert_eq!(held(&mut a).1, 2);
        assert!(flag(&mut a, dolphin, actor_flags::BRIBED));
    }
    a.ticks(42);
    assert!(!flag(&mut a, dolphin, actor_flags::BRIBED));
    a.interact(dolphin);
    assert_eq!(held(&mut a).1, 1);
}

/// `find_underwater_treasure`: a dolphin that was given a fish swims toward a
/// shipwreck its chunk knows; without the fish, or toward a mineshaft, it does
/// not.
#[test]
fn a_bribed_dolphin_leads_to_a_shipwreck() {
    use crate::world::ChunkPos;
    use crate::world::ecs::ChunkData;
    use crate::world::known_structures::{BlockBox, KnownStructure};
    for (fed, structure, leads) in [
        (true, "minecraft:shipwreck", true),
        (true, "minecraft:mineshaft", false),
        (false, "minecraft:shipwreck", false),
    ] {
        let mut a = pool(34, GameMode::Creative, false);
        let start = DVec3::new(6.5, 66.0, 0.5);
        let dolphin = a.adult(DOLPHIN, start);
        calm(&mut a, dolphin);
        a.world().entity_mut(dolphin).remove::<SwimWithEntityGoal>();
        let world = a.world();
        let mut chunks = world.query::<&mut ChunkData>();
        for mut chunk in chunks.iter_mut(world) {
            let pos = ChunkPos::new(chunk.inner.x, chunk.inner.z);
            // Its middle is far to the east.
            let wreck = BlockBox {
                min: glam::IVec3::new(100, 60, -5),
                max: glam::IVec3::new(120, 70, 5),
            };
            let here = BlockBox {
                min: glam::IVec3::new(pos.x * 16, 60, pos.z * 16),
                max: glam::IVec3::new(pos.x * 16, 60, pos.z * 16),
            };
            let known = KnownStructure::of(pos, structure, wreck, [here]).unwrap();
            chunk.inner.set_known_structures(vec![known].into());
        }
        a.move_player(start - DVec3::X * 1.5);
        a.hold("minecraft:cod", 2);
        if fed {
            a.interact(dolphin);
            assert!(flag(&mut a, dolphin, actor_flags::BRIBED));
        }
        a.move_player(ASIDE);
        let mut farthest = start.x;
        for _ in 0..200 {
            a.ticks(1);
            farthest = farthest.max(a.feet(dolphin).x);
        }
        assert_eq!(
            farthest > start.x + 6.0,
            leads,
            "{fed} {structure}: {farthest}"
        );
    }
}

// ----- the frog -----

/// `croak`: a frog on land croaks for 4.5 seconds once its interval is over;
/// one in water does not.
#[test]
fn a_frog_croaks_on_land() {
    for (feet, croaks) in [(ASHORE, true), (AFLOAT, false)] {
        let mut a = beach(40);
        let frog = a.adult(FROG, feet);
        calm(&mut a, frog);
        a.world().entity_mut(frog).remove::<MoveToLandGoal>();
        let mut ticks = 0;
        for _ in 0..600 {
            a.ticks(1);
            if flag(&mut a, frog, actor_flags::CROAKING) {
                ticks += 1;
            } else if ticks > 0 {
                break;
            }
        }
        assert_eq!(ticks, if croaks { 90 } else { 0 });
    }
}

/// `eat_mob` and its loot: a frog catches a small slime or magma cube with
/// its tongue and leaves a slime ball, or the froglight of its own kind.
#[test]
fn a_frog_eats_small_slimes() {
    let meals = [
        ("minecraft:slime", "temperate_frog", "minecraft:slime_ball"),
        (
            "minecraft:magma_cube",
            "temperate_frog",
            "minecraft:ochre_froglight",
        ),
        (
            "minecraft:magma_cube",
            "cold_frog",
            "minecraft:verdant_froglight",
        ),
        (
            "minecraft:magma_cube",
            "warm_frog",
            "minecraft:pearlescent_froglight",
        ),
    ];
    for (prey, coat, left) in meals {
        let mut a = beach(41);
        let frog = with_groups(&mut a, FROG, ASHORE, &[coat]);
        calm(&mut a, frog);
        let slime =
            super::drowned::summon(&mut a, prey, "spawn_small", ASHORE + DVec3::X * 3.0, 0.0);
        let mut caught = false;
        let eaten = (0..600).any(|_| {
            a.ticks(1);
            caught |= flag(&mut a, frog, actor_flags::EAT_MOB);
            a.world().get_entity(slime).is_err()
        });
        assert!(eaten && caught, "{coat} and {prey}: {eaten} {caught}");
        assert_eq!(a.take_drops(), [(left.to_owned(), 1)], "{coat}");
        let tongue = a.packets().into_iter().any(|packet| {
            matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                if &*sound.sound_event == "tongue")
        });
        assert!(tongue);
        a.ticks(2);
        assert!(!flag(&mut a, frog, actor_flags::EAT_MOB));
    }
}

/// A frog that hunts a slime on ground it cannot get to.
fn stranded_prey(seed: u64) -> (Arena, Entity, Entity) {
    // The slime's island: nothing under the three blocks around it.
    let mut a = field(seed, GameMode::Creative, 1, |pos| {
        let off = (pos.x - 7).abs().max(pos.z.abs());
        (pos.y == 63 && (2..=4).contains(&off)).then(|| block("minecraft:air"))
    });
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let frog = with_groups(&mut a, FROG, ASHORE, &["temperate_frog"]);
    calm(&mut a, frog);
    let island = ASHORE + DVec3::X * 7.0;
    let slime = super::drowned::summon(&mut a, "minecraft:slime", "spawn_small", island, 0.0);
    a.world().entity_mut(slime).remove::<ai::MobBrain>();
    let found = (0..600).any(|_| {
        a.ticks(1);
        hunts(&mut a, frog, slime)
    });
    assert!(found, "the frog never saw the slime");
    (a, frog, slime)
}

fn hunts(a: &mut Arena, mob: Entity, prey: Entity) -> bool {
    let target = a.world().get::<AttackTarget>(mob);
    target.is_some_and(|target| target.0 == prey)
}

/// Prey on ground a frog cannot get to costs it a search for a way every ten
/// ticks, not every tick.
#[test]
fn a_frog_rests_between_searches_for_prey_out_of_reach() {
    let (mut a, frog, slime) = stranded_prey(46);
    let searches = |a: &mut Arena| a.world().get::<ai::MobBrain>(frog).unwrap().searches();
    let before = searches(&mut a);
    a.ticks(100);
    assert!(hunts(&mut a, frog, slime));
    let made = searches(&mut a) - before;
    assert!((3..=15).contains(&made), "{made} searches in 100 ticks");
}

/// A frog that knows it has no way on foot still looks for one across the shore.
/// It waits its turn for that, and the search counts among those of its tick.
#[test]
fn a_frog_looks_across_the_shore_in_its_turn() {
    let (mut a, frog, slime) = stranded_prey(46);
    let counts = |a: &mut Arena| {
        let brain = a.world().get::<ai::MobBrain>(frog).unwrap();
        (brain.searches(), brain.served(), brain.walk_searches())
    };
    // Whether the frog asked in this tick and knew that it cannot walk there.
    let knew = |a: &mut Arena| {
        let before = counts(a);
        a.ticks(1);
        let after = counts(a);
        after.1 > before.1 && after.2 == before.2
    };
    // It comes as near as it can. From where it stands then it knows.
    let mut feet = a.feet(frog);
    let stands = (0..40).any(|_| {
        a.ticks(20);
        std::mem::replace(&mut feet, a.feet(frog)) == feet
    });
    assert!(stands, "it never stood still");
    assert!((0..40).any(|_| knew(&mut a)), "it never knew");

    a.world().insert_resource(ai::WalkBudget::of(0));
    let before = counts(&mut a);
    a.ticks(40);
    let after = counts(&mut a);
    assert_eq!(a.feet(frog), feet);
    assert!(hunts(&mut a, frog, slime));
    assert!(after.0 >= before.0 + 3, "{before:?}, {after:?}");
    assert_eq!(after.1, before.1, "there were no nodes left for it");

    a.world().insert_resource(ai::WalkBudget::of(4_096));
    assert!((0..200).any(|_| knew(&mut a)), "it never got its turn");
    let kept = a.world().resource::<ai::WalkBudget>().kept();
    assert!(kept > 1, "{kept} nodes");
}

/// A frog leaves a slime of a larger size alone.
#[test]
fn a_frog_leaves_big_slimes_alone() {
    let mut a = beach(42);
    let frog = with_groups(&mut a, FROG, ASHORE, &["temperate_frog"]);
    calm(&mut a, frog);
    let feet = ASHORE + DVec3::X * 3.0;
    let slime = super::drowned::summon(&mut a, "minecraft:slime", "spawn_large", feet, 0.0);
    a.world().entity_mut(slime).remove::<ai::MobBrain>();
    for _ in 0..200 {
        a.ticks(1);
        assert!(!has::<AttackTarget>(&mut a, frog));
    }
    assert!(a.world().get_entity(slime).is_ok());
}

/// `jump_to_block` with `preferred_blocks`: a frog that only looks for its
/// preferred blocks leaps onto lily pads, though the block under them is one
/// it never jumps onto.
#[test]
fn a_frog_leaps_onto_lily_pads() {
    let mut a = beach(43);
    for (x, z) in [(6, -2), (6, 0), (6, 2), (7, -1), (7, 1), (5, 0), (5, 2)] {
        a.set_block(IVec3::new(x, 64, z), "minecraft:waterlily");
    }
    let shore = DVec3::new(3.5, SURFACE, 0.5);
    let frog = a.adult(FROG, shore);
    a.world()
        .entity_mut(frog)
        .remove::<(RandomStrollGoal, CroakGoal)>();
    a.world()
        .get_mut::<JumpToBlockGoal>(frog)
        .unwrap()
        .preferred_chance = 1.0;
    let mut leaps = 0;
    for _ in 0..6000 {
        a.ticks(1);
        if !flag(&mut a, frog, actor_flags::JUMP_GOAL_JUMP) {
            continue;
        }
        let landed = (0..80).any(|_| {
            a.ticks(1);
            a.world().get::<OnGround>(frog).unwrap().0
        });
        let feet = a.feet(frog);
        assert!(landed, "it fell off at {feet}");
        let on = a.world().block_at(feet.floor().as_ivec3()).unwrap();
        assert_eq!(on, block("minecraft:waterlily"), "at {feet}");
        leaps += 1;
        if leaps == 3 {
            return;
        }
        // Back to where it started, for another.
        a.world().get_mut::<Position>(frog).unwrap().0 = shore;
        a.world().get_mut::<Velocity>(frog).unwrap().0 = DVec3::ZERO;
    }
    panic!("{leaps} leaps in five minutes");
}

/// `jump_to_block`: a ledge two blocks up, to which no path leads, is worth a
/// leap, though the paths of a frog end as close to it as they get.
#[test]
fn a_frog_leaps_onto_a_ledge_it_cannot_walk_to() {
    let stone = block("minecraft:stone");
    // All around a floor of three by three: one on open ground leaps about on
    // it, out of reach of the ledge.
    let floor = |pos: IVec3| (1..=3).contains(&pos.x) && (-1..=1).contains(&pos.z);
    let mut a = field(45, GameMode::Creative, 1, move |pos| {
        (!floor(pos) && (64..=65).contains(&pos.y)).then_some(stone)
    });
    a.move_player(DVec3::new(-14.5, SURFACE + 2.0, -14.5));
    let frog = a.adult(FROG, DVec3::new(2.5, SURFACE, 0.5));
    a.world()
        .entity_mut(frog)
        .remove::<(RandomStrollGoal, CroakGoal)>();
    let up = (0..6000).any(|_| {
        a.ticks(1);
        let up = (a.feet(frog).y - SURFACE - 2.0).abs() < 1.0e-6;
        up && a.world().get::<OnGround>(frog).unwrap().0
    });
    assert!(up, "it is at {}", a.feet(frog));
}

/// `variant` and the spawn event: a frog's looks follow the biome it spawns
/// in, a summoned one's and a grown tadpole's alike.
#[test]
fn a_frogs_looks_follow_its_biome() {
    use crate::world::ecs::{ChunkData, ChunkManager};
    for (biome, looks) in [
        ("minecraft:swampland", 0),
        ("minecraft:ice_plains", 1),
        ("minecraft:mangrove_swamp", 2),
        ("minecraft:desert", 2),
    ] {
        let mut a = beach(44);
        let id = unastar_data::biomes::get(biome).unwrap().id;
        let world = a.world();
        let chunk = world
            .resource::<ChunkManager>()
            .get_by_coords(0, 0)
            .unwrap();
        let mut data = world.get_mut::<ChunkData>(chunk).unwrap();
        data.inner.set_biome(id);
        for cause in [SpawnCause::Spawned, SpawnCause::Transformed] {
            let frog = spawn_mob(world, FROG, ASHORE, 0.0, cause).unwrap();
            assert_eq!(variant(world, frog), looks, "{biome} {cause:?}");
            world.despawn(frog);
        }
    }
}

/// `breed`: only mobs of the shore that are fed meet; a turtle without the
/// goal never gets pregnant.
#[test]
fn turtles_without_the_goal_do_not_meet() {
    let mut a = beach(45);
    let parents = [ASHORE, ASHORE + DVec3::Z * 3.0].map(|feet| {
        let turtle = a.adult(TURTLE, feet);
        calm(&mut a, turtle);
        a.world()
            .entity_mut(turtle)
            .remove::<(MoveToWaterGoal, BreedGoal)>()
            .insert(InLove {
                until_tick: u64::MAX,
                player: None,
            });
        turtle
    });
    a.ticks(200);
    for parent in parents {
        assert!(!has::<GoHomeGoal>(&mut a, parent));
    }
}

/// `avoid_mob_type`: a dolphin keeps away from a guardian's family only; a
/// cod beside it does not bother it.
#[test]
fn a_dolphin_does_not_flee_from_fish() {
    let mut a = pool(46, GameMode::Creative, false);
    a.move_player(ASIDE);
    let dolphin = a.adult(DOLPHIN, MIDDLE);
    calm(&mut a, dolphin);
    assert!(has::<AvoidMobTypeGoal>(&mut a, dolphin));
    let cod = a.adult("minecraft:cod", MIDDLE + DVec3::X * 2.0);
    a.world().entity_mut(cod).remove::<ai::MobBrain>();
    a.ticks(100);
    let away = a.feet(dolphin).distance(MIDDLE);
    assert!(away < 1.0, "it moved {away}");
}
