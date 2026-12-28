//! The villager through a real server: its `AddActor`, the bed, job site and
//! bell it claims, the hours it keeps, the doors it opens, what a zombie, a
//! cure and lightning make of it, and its saved record. Trading is in
//! [`trading`](super::trading), what it shares with other mobs in the lists
//! of [`facets`](super::facets) and [`spawnable_facets`](super::spawnable_facets).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;
use zuri_nbt::{NBTTag, tag};

use super::facets::{Arena, SURFACE, arena, arena_of, block, floor};
use super::hostile::{assert_add_actor_matches, native};
use super::pets::{decode, encode, flag, wait};
use super::raiders::{GROUND, data, health, hit, still, tough_player, without};
use super::spawnable_facets::oak_door_halves;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    ActiveEffect, ContainerWindows, EffectType, GameMode, Health, PhysicsBody, Position,
};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::effects;
use crate::entity::mob::combat::hurt_mob;
use crate::entity::mob::components::village::{MingleGoal, SleepGoal, WorkComposterGoal, WorkGoal};
use crate::entity::mob::components::{
    AvoidMobTypeGoal, EnvironmentSensorConfig, RandomStrollGoal, RangedAttackGoal, SelfEvent,
    TransformationDue,
};
use crate::entity::mob::events::{fire_named, is_family};
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::persistence::{encode_for_tests, restore_mob, unload_mob};
use crate::entity::mob::state::Dead;
#[cfg(feature = "java-data")]
use crate::entity::mob::trade::make_maps;
use crate::entity::mob::trade::{Trades, stock};
use crate::entity::mob::village::bed::Asleep;
use crate::entity::mob::village::poi::{Claims, JOB_SITES, Poi, PointsOfInterest, Search};
use crate::entity::mob::village::{NextLook, PLACE_REACH};
use crate::entity::mob::*;
use crate::entity::spawn_item_drop;
use crate::entity::systems::BlockSource;
#[cfg(feature = "java-data")]
use crate::item::ItemStack;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
#[cfg(feature = "java-data")]
use crate::server::game::maps::Maps;
use crate::server::game::world_stack;
#[cfg(feature = "java-data")]
use crate::world::ecs::ChunkPosition;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords};
use crate::world::rules::{Difficulty, GameRules};
use crate::world::weather::lightning;

pub(super) const VILLAGER: &str = "minecraft:villager_v2";
const ZOMBIE_VILLAGER: &str = "minecraft:zombie_villager_v2";
pub(super) const ZOMBIE: &str = "minecraft:zombie";
pub(super) const UNSKILLED: &str = "minecraft:become_unskilled";
const LIBRARIAN: &str = "minecraft:become_librarian";
const FLETCHER: &str = "minecraft:become_fletcher";

/// Early in the hours the packs give each part of a villager's day.
pub(super) const WORK: i64 = 1_000;
const GATHER: i64 = 8_100;
const NIGHT: i64 = 14_000;
/// The longest a villager waits to follow its schedule: it looks at the clock
/// every second and follows within ten.
const SCHEDULE: u32 = 225;

/// `a` without natural spawning, at `time` of day.
pub(super) fn quiet(mut a: Arena, time: i64) -> Arena {
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    crate::world::clock::set_time(a.world(), time);
    a
}

/// The plain floor at `time` of day.
pub(super) fn village(seed: u64, time: i64) -> Arena {
    let a = floor(seed, Difficulty::Normal, GameMode::Creative);
    quiet(a, time)
}

/// [`village`] over chunks `-chunks..=chunks` on x and z.
pub(super) fn wide_village(seed: u64, time: i64, chunks: i32) -> Arena {
    let (difficulty, mode) = (Difficulty::Normal, GameMode::Creative);
    quiet(arena_of(seed, difficulty, mode, chunks, |_| None), time)
}

pub(super) fn fire(a: &mut Arena, mob: Entity, event: &str) {
    let world = a.world();
    fire_named(world, mob, &SelfEvent(event.into()), None, "test");
    apply_pending_definitions(world);
}

/// An adult at `feet` that `event` was fired on and that does not stroll.
pub(super) fn villager(a: &mut Arena, event: &str, feet: DVec3) -> Entity {
    let mob = a.adult(VILLAGER, feet);
    fire(a, mob, event);
    without::<RandomStrollGoal>(a, mob);
    mob
}

/// Put a block down as the server does for a player.
pub(super) fn put(a: &mut Arena, pos: IVec3, name: &str) {
    set_block(a.world(), pos, block(name), false);
}

/// The foot and head of a bed that points south.
fn bed_halves() -> (u32, u32) {
    let entry = BlockRegistry::vanilla()
        .get_by_name("minecraft:bed")
        .unwrap();
    let foot = entry.default_state_id;
    let head = entry.with_state_value(foot, "head_piece_bit", StateValue::Byte(1));
    (foot, head.unwrap())
}

/// Put a bed down with its head at `head`.
pub(super) fn put_bed(a: &mut Arena, head: IVec3) {
    let (foot_half, head_half) = bed_halves();
    set_block(a.world(), head, head_half, false);
    set_block(a.world(), head - IVec3::Z, foot_half, false);
}

pub(super) fn claims(a: &mut Arena, mob: Entity) -> Claims {
    let claims = a.world().get::<Claims>(mob);
    claims.copied().unwrap_or_default()
}

/// Let `mob` look around now, until it has seen everything in its reach.
pub(super) fn look(a: &mut Arena, mob: Entity) {
    a.world().entity_mut(mob).insert(NextLook(0));
    wait(a, 40, "the look around", |a| {
        let now = a.world().resource::<TickCounter>().current;
        let next = a.world().get::<NextLook>(mob).unwrap().0;
        next > now + 20
    });
    // What it took up applies.
    a.ticks(1);
}

pub(super) fn family(a: &mut Arena, mob: Entity, family: &str) -> bool {
    is_family(a.world(), mob, family)
}

/// The kinds of the living mobs.
fn kinds(a: &mut Arena) -> Vec<(Entity, String)> {
    let world = a.world();
    world
        .query_filtered::<(Entity, &MobKind), Without<Dead>>()
        .iter(world)
        .map(|(mob, kind)| (mob, kind.0.identifier.to_string()))
        .collect()
}

/// The one living mob of `identifier`.
pub(super) fn only(a: &mut Arena, identifier: &str) -> Entity {
    let kinds = kinds(a);
    let mut found = kinds.iter().filter(|(_, kind)| kind == identifier);
    match (found.next(), found.next()) {
        (Some((mob, _)), None) => *mob,
        _ => panic!("not one {identifier}: {kinds:?}"),
    }
}

/// The librarian of skin 3 that `/summon minecraft:villager` gave on BDS: a
/// `villager_v2`, as here.
#[test]
fn a_summoned_villagers_add_actor_matches_the_native_summon() {
    let mut a = floor(1, Difficulty::Easy, GameMode::Creative);
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.71/operator/summons/villager.bin"
    ));
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    for _ in 0..2000 {
        let mob = a.adult("minecraft:villager", feet);
        let looks = [ids::VARIANT, ids::SKIN_ID, ids::MARK_VARIANT];
        if looks.map(|key| data(&mut a, mob, key)) == [Some(5), Some(3), Some(0)] {
            assert_add_actor_matches(a.world(), VILLAGER, mob, &native);
            return;
        }
        a.world().despawn(mob);
    }
    panic!("no librarian of skin 3 in 2000 spawns");
}

/// `dweller`: a villager without a bed claims nothing. With one it claims the
/// nearest free job site and takes up its trade, whichever block it is.
#[test]
fn a_villager_with_a_bed_learns_the_trade_of_the_job_site_it_claims() {
    let mut a = village(2, WORK);
    let (site, bed) = (IVec3::new(4, 64, 0), IVec3::new(-4, 64, 1));
    for (name, profession) in JOB_SITES {
        put(&mut a, site, name);
        let mob = villager(&mut a, UNSKILLED, GROUND);
        look(&mut a, mob);
        assert_eq!(claims(&mut a, mob), Claims::default(), "{name}");
        assert!(family(&mut a, mob, "unskilled"), "{name}");

        put_bed(&mut a, bed);
        look(&mut a, mob);
        let both = Claims {
            bed: Some(bed),
            job: Some(site),
            bell: None,
        };
        assert_eq!(claims(&mut a, mob), both, "{name}");
        // The packs call the mason's family by its old name.
        let kin = match profession {
            "mason" => "stone_mason",
            other => other,
        };
        assert!(family(&mut a, mob, kin), "{name}");
        assert!(!family(&mut a, mob, "unskilled"), "{name}");
        assert_eq!(data(&mut a, mob, ids::MAX_TRADE_TIER), Some(4), "{name}");

        a.world().despawn(mob);
        put(&mut a, bed, "minecraft:air");
        put(&mut a, bed - IVec3::Z, "minecraft:air");
    }
}

/// A bed and a job site are one villager's until it is gone; babies and
/// nitwits claim no job site; a bell is everyone's.
#[test]
fn beds_and_job_sites_have_one_owner() {
    let mut a = village(3, WORK);
    let (site, bed) = (IVec3::new(4, 64, 0), IVec3::new(-4, 64, 1));
    let bell = IVec3::new(0, 64, 10);
    put(&mut a, site, "minecraft:lectern");
    put(&mut a, bell, "minecraft:bell");
    put_bed(&mut a, bed);
    let nitwit = villager(&mut a, UNSKILLED, GROUND);
    let world = a.world();
    let kind = world.get::<MobKind>(nitwit).unwrap().0.clone();
    let group = kind.definition.group("nitwit").unwrap();
    crate::entity::definition::queue_group_change(
        world,
        nitwit,
        crate::entity::definition::GroupChange::Add(group),
    )
    .unwrap();
    apply_pending_definitions(world);
    look(&mut a, nitwit);
    let idle = Claims {
        bed: Some(bed),
        job: None,
        bell: Some(bell),
    };
    assert_eq!(claims(&mut a, nitwit), idle);

    let other = villager(&mut a, UNSKILLED, GROUND + DVec3::Z * 2.0);
    look(&mut a, other);
    assert_eq!(claims(&mut a, other), Claims::default());
    let second_bed = bed + IVec3::Z * 4;
    put_bed(&mut a, second_bed);
    look(&mut a, other);
    let working = Claims {
        bed: Some(second_bed),
        job: Some(site),
        bell: Some(bell),
    };
    assert_eq!(claims(&mut a, other), working);

    // The nitwit's bed is free once it is gone, its own is not looked for.
    a.world().despawn(nitwit);
    let third = villager(&mut a, UNSKILLED, GROUND);
    look(&mut a, third);
    assert_eq!(claims(&mut a, third), idle);
}

/// A broken job site costs a villager nobody traded with its trade; one that
/// traded keeps it and works at no other kind of site.
#[test]
fn only_a_villager_that_traded_keeps_its_trade_without_a_job_site() {
    let mut a = village(4, WORK);
    let (site, bed) = (IVec3::new(4, 64, 0), IVec3::new(-4, 64, 1));
    put_bed(&mut a, bed);
    put(&mut a, site, "minecraft:lectern");
    let mob = villager(&mut a, UNSKILLED, GROUND);
    look(&mut a, mob);
    assert!(stock(a.world(), mob));

    put(&mut a, site, "minecraft:air");
    look(&mut a, mob);
    assert!(family(&mut a, mob, "unskilled"));
    assert!(a.world().get::<Trades>(mob).is_none(), "its offers");
    assert!(!stock(a.world(), mob), "it has no trade");

    put(&mut a, site, "minecraft:lectern");
    look(&mut a, mob);
    assert!(stock(a.world(), mob));
    a.world().get_mut::<Trades>(mob).unwrap().sold(0, 1);
    let offers = a.world().get::<Trades>(mob).unwrap().offers.clone();
    put(&mut a, site, "minecraft:barrel");
    look(&mut a, mob);
    assert!(family(&mut a, mob, "librarian"));
    assert_eq!(claims(&mut a, mob).job, None);
    put(&mut a, site, "minecraft:lectern");
    look(&mut a, mob);
    assert_eq!(claims(&mut a, mob).job, Some(site));
    assert_eq!(a.world().get::<Trades>(mob).unwrap().offers, offers);
}

/// A cartographer whose table is taken away and brought back has new offers each time, but
/// no map is made before somebody looks at them: a piston cannot fill the world with maps.
#[cfg(feature = "java-data")]
#[test]
fn a_table_that_comes_and_goes_makes_no_maps() {
    crate::world::search::tests::with_java_chunks(|mut chunks| {
        let mut a = village(27, WORK);
        // The floor of the test in a world that has structures to lead to.
        let old = a.world().resource::<ChunkManager>();
        for x in -1..=1 {
            for z in -1..=1 {
                let chunk = old.get_by_coords(x, z).unwrap();
                chunks.insert(ChunkPosition::new(x, z), chunk);
            }
        }
        a.world().insert_resource(chunks);
        a.world().init_resource::<Maps>();
        let table = IVec3::new(3, 64, -3);
        put_bed(&mut a, IVec3::new(-4, 64, 1));
        let mob = villager(&mut a, UNSKILLED, GROUND);
        let maps = |a: &mut Arena| a.world().resource::<Maps>().count_with_promised();
        let mut sold = 0;
        for _ in 0..100 {
            put(&mut a, table, "minecraft:cartography_table");
            // It takes the trade up, and with the next look it has its offers.
            look(&mut a, mob);
            look(&mut a, mob);
            let offers = &a.world().get::<Trades>(mob).expect("offers").offers;
            let filled = |stack: &ItemStack| stack.item_id() == "minecraft:filled_map";
            sold = offers.iter().filter(|offer| filled(&offer.gives)).count();
            assert!(sold > 0, "the fifth tier has the mansion's");
            put(&mut a, table, "minecraft:air");
            look(&mut a, mob);
            assert!(a.world().get::<Trades>(mob).is_none());
        }
        assert_eq!(maps(&mut a), 0);
        put(&mut a, table, "minecraft:cartography_table");
        look(&mut a, mob);
        look(&mut a, mob);
        let offers = |a: &mut Arena| a.world().get::<Trades>(mob).unwrap().offers.clone();
        // What is not made is saved as such.
        let before = offers(&mut a);
        let record = encode_for_tests(a.world(), mob);
        let copy = restore_mob(a.world(), &record).unwrap();
        assert_eq!(a.world().get::<Trades>(copy).unwrap().offers, before);
        a.world().despawn(copy);
        make_maps(a.world(), mob);
        let made = maps(&mut a);
        assert!((1..=before.len()).contains(&made), "{made} of {sold}");
        let after = offers(&mut a);
        make_maps(a.world(), mob);
        assert_eq!((maps(&mut a), offers(&mut a)), (made, after), "only once");
    });
}

/// The bed and the table of a villager whose chunk is unloaded are its own: nobody takes
/// them meanwhile, and it comes back to its work and its offers. When it is gone for good
/// they are free.
#[test]
fn nobody_takes_the_places_of_a_villager_that_is_not_loaded() {
    let mut a = village(28, WORK);
    let (bed, table) = (IVec3::new(3, 64, 1), IVec3::new(3, 64, -3));
    put_bed(&mut a, bed);
    put(&mut a, table, "minecraft:fletching_table");
    let owner = villager(&mut a, UNSKILLED, GROUND - DVec3::X * 9.0);
    look(&mut a, owner);
    look(&mut a, owner);
    let own = claims(&mut a, owner);
    assert_eq!((own.bed, own.job), (Some(bed), Some(table)));
    let offers = a.world().get::<Trades>(owner).unwrap().offers.clone();

    let record = encode_for_tests(a.world(), owner);
    let feet = a.feet(owner).floor().as_ivec3();
    let (x, z) = world_to_chunk_coords(feet.x, feet.z);
    assert_eq!(
        (x, z.abs() <= 1),
        (-1, true),
        "in another chunk than its places"
    );
    let world = a.world();
    let chunk = world.resource::<ChunkManager>().get_by_coords(x, z);
    let chunk = chunk.unwrap();
    // An unload takes out the blocks and then the mobs.
    let blocks = world.entity_mut(chunk).take::<ChunkData>().unwrap();
    unload_mob(world, owner);
    let rival = villager(&mut a, UNSKILLED, GROUND + DVec3::X * 8.0);
    for _ in 0..3 {
        look(&mut a, rival);
    }
    let taken = claims(&mut a, rival);
    assert_eq!((taken.bed, taken.job), (None, None));

    a.world().entity_mut(chunk).insert(blocks);
    let back = restore_mob(a.world(), &record).unwrap();
    without::<RandomStrollGoal>(&mut a, back);
    look(&mut a, back);
    let own = claims(&mut a, back);
    assert_eq!((own.bed, own.job), (Some(bed), Some(table)));
    assert_eq!(a.world().get::<Trades>(back).unwrap().offers, offers);
    a.world().despawn(back);
    look(&mut a, rival);
    look(&mut a, rival);
    let taken = claims(&mut a, rival);
    assert_eq!((taken.bed, taken.job), (Some(bed), Some(table)));
}

/// A search reads a bounded number of columns in a tick and says so, then
/// follows the blocks without reading them again; the nearest point wins.
#[test]
fn points_are_read_over_ticks_and_then_follow_the_blocks() {
    let mut a = village(5, WORK);
    let (near, far) = (IVec3::new(3, 64, 0), IVec3::new(-12, 64, 0));
    put(&mut a, far, "minecraft:bell");
    let search = |a: &mut Arena| {
        let world = a.world();
        world.resource_scope(|world, mut points: Mut<PointsOfInterest>| {
            // One block in, so that the reach touches the next columns on both sides.
            let from = GROUND.floor().as_ivec3() + IVec3::new(1, 0, 1);
            points.nearest(world, from, PLACE_REACH, |_, _, kind| kind == Poi::Bell)
        })
    };
    // Nine columns lie in reach.
    assert_eq!(search(&mut a), Search::Later);
    assert_eq!(search(&mut a), Search::Later, "in the same tick");
    a.ticks(1);
    assert_eq!(search(&mut a), Search::Found(far, Poi::Bell));
    put(&mut a, near, "minecraft:bell");
    assert_eq!(search(&mut a), Search::Found(near, Poi::Bell));
    put(&mut a, near, "minecraft:stone");
    put(&mut a, far, "minecraft:air");
    assert_eq!(search(&mut a), Search::Nothing);
}

/// A crowd that is due at once looks around over several ticks.
#[test]
fn a_crowd_does_not_look_around_in_one_tick() {
    let mut a = village(6, WORK);
    let crowd: Vec<Entity> = (0..30_i32)
        .map(|index| {
            let feet = DVec3::new(f64::from(index % 6) - 3.0, SURFACE, f64::from(index / 6));
            let mob = villager(&mut a, UNSKILLED, feet);
            a.world().entity_mut(mob).insert(NextLook(0));
            mob
        })
        .collect();
    let waiting = |a: &mut Arena| {
        let world = a.world();
        let next = |mob: &&Entity| world.get::<NextLook>(**mob) == Some(&NextLook(0));
        crowd.iter().filter(next).count()
    };
    a.ticks(1);
    assert!(waiting(&mut a) > 10, "{} wait", waiting(&mut a));
    wait(&mut a, 20, "everyone looked", |a| waiting(a) == 0);
}

/// `scheduler`: the hour decides what a villager does, and a new profession
/// starts its own day.
#[test]
fn villagers_work_meet_and_sleep_by_the_clock() {
    fn has<T: Component>(a: &mut Arena, mob: Entity) -> bool {
        a.world().get::<T>(mob).is_some()
    }
    let mut a = village(7, WORK);
    let librarian = villager(&mut a, LIBRARIAN, GROUND);
    let farmer = villager(&mut a, "minecraft:become_farmer", GROUND + DVec3::X * 2.0);
    let idle = villager(&mut a, UNSKILLED, GROUND - DVec3::X * 2.0);
    wait(&mut a, SCHEDULE, "work", |a| {
        has::<WorkGoal>(a, librarian) && has::<WorkComposterGoal>(a, farmer)
    });
    a.ticks(u64::from(SCHEDULE));
    assert!(!has::<WorkGoal>(&mut a, idle), "it has no work");

    crate::world::clock::set_time(a.world(), GATHER);
    let everyone = [librarian, farmer, idle];
    wait(&mut a, SCHEDULE, "the meeting", |a| {
        everyone.iter().all(|&mob| has::<MingleGoal>(a, mob))
    });
    assert!(!has::<SleepGoal>(&mut a, librarian));

    crate::world::clock::set_time(a.world(), NIGHT);
    wait(&mut a, SCHEDULE, "the night", |a| {
        everyone.iter().all(|&mob| has::<SleepGoal>(a, mob))
    });
    for mob in everyone {
        assert!(!has::<MingleGoal>(&mut a, mob) && !has::<WorkGoal>(&mut a, mob));
    }

    // In the morning the librarian's day says work; a villager that lost its
    // trade wanders.
    crate::world::clock::set_time(a.world(), 24_000 + WORK);
    wait(&mut a, SCHEDULE, "the morning", |a| {
        has::<WorkGoal>(a, librarian)
    });
    fire(&mut a, idle, LIBRARIAN);
    wait(&mut a, SCHEDULE, "its first day", |a| {
        has::<WorkGoal>(a, idle)
    });
}

/// How far a villager looks for work, a bed and a bell, scene by scene as BDS 1.26.51 answered
/// in both sessions: 16 blocks west and north but 15 east and south, 4 down but 3 up.
/// Without a bed there is no work, and one place is one villager's.
#[test]
fn a_villager_looks_as_far_as_on_bds() {
    let recording: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/village_reach.json"
    ))
    .unwrap();
    let base = IVec3::new(8, 64, 8);
    let feet = base.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    let mut played = 0;
    for what in ["work", "bed", "bell"] {
        for (scene, sessions) in recording[what].as_object().unwrap() {
            let mut answers = sessions.as_array().unwrap().iter();
            let taken = |answer: &serde_json::Value| answer.is_u64() || *answer == true;
            let expected = taken(answers.next().unwrap());
            assert!(answers.all(|answer| taken(answer) == expected), "{scene}");
            let mut a = village(10, WORK);
            let aside = base + IVec3::new(0, 0, 3);
            let table = "minecraft:fletching_table";
            let (place, bed) = match scene.as_str() {
                "a job, no bed" => (base + IVec3::X * 3, false),
                "two villagers, one table" => (base + IVec3::X * 3, true),
                away => {
                    // The hour, where it is named, makes no difference.
                    let mut words = away.split(' ');
                    let blocks: i32 = words.next().unwrap().parse().unwrap();
                    let way = match words.next().unwrap() {
                        "away" | "east" => IVec3::X,
                        "west" => IVec3::NEG_X,
                        "south" => IVec3::Z,
                        "north" => IVec3::NEG_Z,
                        "up" => IVec3::Y,
                        "down" => IVec3::NEG_Y,
                        other => panic!("{other}"),
                    };
                    (base + way * blocks, true)
                }
            };
            // Those 33 and 49 blocks away have no chunk here.
            let there = a.world().block_at(place).is_some();
            assert!(there || !expected, "{scene}");
            if what == "work" {
                if there {
                    put(&mut a, place, table);
                }
                if bed {
                    put_bed(&mut a, aside);
                    put_bed(&mut a, aside + IVec3::X * 2);
                }
            } else if what == "bed" {
                put_bed(&mut a, place);
            } else {
                put_bed(&mut a, aside);
                if there {
                    if place.y != base.y {
                        // It falls off without a block below it.
                        put(&mut a, place - IVec3::Y, "minecraft:stone");
                    }
                    put(&mut a, place, "minecraft:bell");
                }
            }
            let mob = villager(&mut a, UNSKILLED, feet);
            look(&mut a, mob);
            let own = claims(&mut a, mob);
            let ours = match what {
                "work" => own.job,
                "bed" => own.bed,
                _ => own.bell,
            };
            assert_eq!(ours, expected.then_some(place), "{what}: {scene}");
            if scene.starts_with("two villagers") {
                let other = villager(&mut a, UNSKILLED, feet);
                look(&mut a, other);
                assert!(claims(&mut a, other).bed.is_some());
                assert_eq!(claims(&mut a, other).job, None);
            }
            played += 1;
        }
    }
    assert!(played >= 45, "{played}");
}

/// A click at a trader opens its screen at any hour, but not while it sleeps: then it
/// wakes it, and the next click opens the screen. As each click of the two sessions with
/// BDS 1.26.51.
#[test]
fn a_click_wakes_a_sleeping_trader_and_opens_nothing_as_on_bds() {
    let recording: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/trade_asleep.json"
    ))
    .unwrap();
    let scene = &recording["cases"]["asleep"];
    let sessions = scene["only"].as_array().unwrap().iter();
    let mut clicks = [0, 0];
    for row in sessions
        .chain([&scene["rows"]])
        .flat_map(|rows| rows.as_array().unwrap())
    {
        if row[1] == "click" {
            let asleep = row[2][1].as_bool().unwrap();
            assert_eq!(row[2][5] == "no screen", asleep, "{row}");
            clicks[usize::from(asleep)] += 1;
        }
    }
    assert!(clicks[0] > 40 && clicks[1] >= 5, "{clicks:?}");

    let mut a = village(9, NIGHT);
    let head = IVec3::new(6, 64, 1);
    let mob = villager(&mut a, "minecraft:become_fletcher", GROUND);
    put(&mut a, IVec3::new(4, 64, -3), "minecraft:fletching_table");
    put_bed(&mut a, head);
    look(&mut a, mob);
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let asleep = |a: &mut Arena| a.world().get::<Asleep>(mob).is_some();
    wait(&mut a, 600, "the trader sleeps", asleep);
    let screens = |a: &mut Arena| {
        let packets = a.packets().into_iter();
        packets
            .filter(|packet| matches!(packet, McpePacketData::UpdateTradePacket(_)))
            .count()
    };
    a.move_player(head.as_dvec3() + DVec3::new(2.0, 0.0, 0.5));
    let player = a.player;
    let windows = ContainerWindows::default();
    a.world().entity_mut(player).insert(windows);
    screens(&mut a);
    a.interact(mob);
    assert!(!asleep(&mut a), "the click wakes it");
    // It gets up half a block above the floor, and trades with its feet on it.
    a.ticks(10);
    assert_eq!(screens(&mut a), 0);
    assert!(!asleep(&mut a), "it does not lie down at once");
    a.interact(mob);
    a.ticks(1);
    assert_eq!(screens(&mut a), 1, "awake it trades at night too");
}

/// `behavior.sleep`: at night a villager lies in the bed it claimed, as BDS
/// 1.26.51's did: 0.6 up, 1 wide and 0.3 high, the bed not marked as taken. A click
/// on the bed and a blow wake it. The morning does at once, and heals it.
#[test]
fn a_villager_sleeps_in_its_bed_until_it_is_woken() {
    let mut a = village(8, NIGHT);
    let head = IVec3::new(6, 64, 1);
    let mob = villager(&mut a, UNSKILLED, GROUND);
    put_bed(&mut a, head);
    look(&mut a, mob);
    let asleep = |a: &mut Arena| a.world().get::<Asleep>(mob).is_some();
    let size = |a: &mut Arena| {
        let body = a.world().get::<PhysicsBody>(mob).unwrap();
        (body.width as f32, body.height as f32)
    };
    let marked = |a: &mut Arena| {
        let state = a.world().block_at(head).unwrap();
        let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        entry.state_value(state, "occupied_bit") == Some(StateValue::Byte(1))
    };
    wait(&mut a, 600, "the villager sleeps", asleep);
    assert!(flag(&mut a, mob, actor_flags::SLEEPING) && !marked(&mut a));
    let bed = head.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    let lies = a.feet(mob) - bed;
    assert!((lies - DVec3::Y * 0.6).length() < 1e-6, "at {lies}");
    assert_eq!(size(&mut a), (1.0, 0.3));

    // The click is one by day, or the player would lie down there itself.
    let player = a.player;
    a.move_player(bed + DVec3::X * 1.5);
    crate::world::clock::set_time(a.world(), WORK);
    crate::entity::player_life::sleep::used(a.world(), player, head);
    crate::world::clock::set_time(a.world(), NIGHT);
    wait(&mut a, 5, "the click wakes it", |a| !asleep(a));
    assert!(!flag(&mut a, mob, actor_flags::SLEEPING));

    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    wait(&mut a, 600, "it goes back to bed", asleep);
    let blow = hit(1.0, ActorDamageCause::EntityAttack, None);
    hurt_mob(a.world(), mob, blow);
    wait(&mut a, 5, "the blow wakes it", |a| !asleep(a));
    let health = |a: &mut Arena| a.world().get::<Health>(mob).unwrap().current;
    assert_eq!(health(&mut a), 19.0);

    wait(&mut a, 600, "it sleeps again", asleep);
    a.ticks(50);
    assert_eq!(health(&mut a), 19.0, "it does not heal asleep");
    crate::world::clock::set_time(a.world(), 24_000);
    a.ticks(1);
    assert!(!asleep(&mut a), "the morning wakes it");
    assert_eq!(health(&mut a), 20.0);
    assert_eq!(size(&mut a), (0.6, 1.9));
    let beside = (a.feet(mob) - bed).with_y(0.0).length();
    assert!((0.9..1.5).contains(&beside), "{beside} from the pillow");
    a.ticks(200);
    assert!(!asleep(&mut a), "it does not lie down again");
}

/// `behavior.work`, `trade_resupply`: a villager walks to its job site and
/// restocks there, once in a stretch of work.
#[test]
fn a_villager_restocks_at_its_job_site_once_in_a_stretch_of_work() {
    let mut a = village(9, WORK);
    let site = IVec3::new(8, 64, 0);
    put_bed(&mut a, IVec3::new(-4, 64, 1));
    put(&mut a, site, "minecraft:lectern");
    let mob = villager(&mut a, LIBRARIAN, GROUND);
    look(&mut a, mob);
    assert_eq!(claims(&mut a, mob).job, Some(site));
    assert!(stock(a.world(), mob));
    let uses = |a: &mut Arena| a.world().get::<Trades>(mob).unwrap().offers[0].uses;
    a.world().get_mut::<Trades>(mob).unwrap().sold(0, 3);
    wait(&mut a, 600, "it restocks", |a| uses(a) == 0);
    let way = site.as_dvec3() + DVec3::new(0.5, 0.0, 0.5) - a.feet(mob);
    assert!(way.length() < 2.0, "{} from the site", way.length());

    // It goes to work again within these ticks, and that restocks nothing.
    a.world().get_mut::<Trades>(mob).unwrap().sold(0, 3);
    a.ticks(1000);
    assert_eq!(uses(&mut a), 3);
}

/// `behavior.mingle`: villagers meet at the bell they claimed.
#[test]
fn villagers_meet_at_the_bell() {
    let mut a = village(10, GATHER);
    // As far south as they look.
    let bell = IVec3::new(0, 64, 8);
    put(&mut a, bell, "minecraft:bell");
    put_bed(&mut a, IVec3::new(-8, 64, -7));
    put_bed(&mut a, IVec3::new(8, 64, -7));
    let pair = [-6.5, 6.5].map(|x| villager(&mut a, UNSKILLED, DVec3::new(x, SURFACE, -6.5)));
    for mob in pair {
        look(&mut a, mob);
        assert_eq!(claims(&mut a, mob).bell, Some(bell));
    }
    let middle = bell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    wait(&mut a, 900, "both are at the bell", |a| {
        pair.iter().all(|&mob| a.feet(mob).distance(middle) < 5.5)
    });
    wait(&mut a, 400, "they stand together", |a| {
        a.feet(pair[0]).distance(a.feet(pair[1])) < 2.5
    });
}

/// The lower half of the door of [`house`].
const DOOR: IVec3 = IVec3::new(3, 64, 0);

/// A wall across x = 3, three blocks high, with a closed oak door in it.
fn house(seed: u64, mode: GameMode) -> Arena {
    let stone = block("minecraft:stone");
    let (lower, upper) = oak_door_halves();
    let a = arena(seed, Difficulty::Normal, mode, move |pos| {
        if pos.x != DOOR.x || !(64..=66).contains(&pos.y) {
            return None;
        }
        Some(match (pos.z, pos.y) {
            (0, 64) => lower,
            (0, 65) => upper,
            _ => stone,
        })
    });
    quiet(a, NIGHT)
}

fn door_is_open(a: &mut Arena) -> bool {
    let state = a.world().block_at(DOOR).unwrap();
    let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
    entry.state_value(state, "open_bit") == Some(StateValue::Byte(1))
}

/// `mob` comes from the west through the door, which it closes again.
fn comes_through_the_door(a: &mut Arena, mob: Entity) {
    assert!(!door_is_open(a));
    wait(a, 600, "the door opens", door_is_open);
    wait(a, 200, "it walks through", |a| a.feet(mob).x > 4.5);
    wait(a, 200, "the door closes", |a| !door_is_open(a));
    assert!(a.feet(mob).x > 4.0, "it is on the other side");
}

/// `annotation.open_door`: a villager on its way to bed opens the oak door of
/// the wall between them and closes it behind it; so do a piglin brute, a piglin
/// and a copper golem after a player.
#[test]
fn mobs_open_a_door_on_their_way_and_close_it_behind_them() {
    let mut a = house(11, GameMode::Creative);
    let mob = villager(&mut a, UNSKILLED, GROUND);
    put_bed(&mut a, IVec3::new(8, 64, 1));
    look(&mut a, mob);
    comes_through_the_door(&mut a, mob);

    let mut a = house(21, GameMode::Survival);
    let player = tough_player(&mut a);
    a.move_player(DVec3::new(9.5, SURFACE, 0.5));
    let brute = a.adult("minecraft:piglin_brute", GROUND);
    // It would turn undead outside the nether.
    without::<EnvironmentSensorConfig>(&mut a, brute);
    let blow = hit(1.0, ActorDamageCause::EntityAttack, Some(player));
    hurt_mob(a.world(), brute, blow);
    comes_through_the_door(&mut a, brute);

    // The other openers, sent after the player as the brute goes.
    for identifier in ["minecraft:piglin", "minecraft:copper_golem"] {
        let mut a = house(22, GameMode::Survival);
        tough_player(&mut a);
        a.move_player(DVec3::new(9.5, SURFACE, 0.5));
        let mob = a.adult(identifier, GROUND);
        a.world()
            .entity_mut(mob)
            .remove::<(EnvironmentSensorConfig, RangedAttackGoal, AvoidMobTypeGoal)>();
        super::row_facets::borrow_hunt(&mut a, mob, "minecraft:piglin_brute");
        comes_through_the_door(&mut a, mob);
    }
}

/// `behavior.move_towards_dwelling_restriction`: a villager far from its bed
/// walks back until it is within 32 blocks of it.
#[test]
fn a_villager_that_strayed_walks_home() {
    let mut a = village(22, WORK);
    put_bed(&mut a, IVec3::new(-14, 64, 1));
    let mob = villager(&mut a, UNSKILLED, DVec3::new(-10.5, SURFACE, 0.5));
    look(&mut a, mob);
    assert!(claims(&mut a, mob).bed.is_some());
    a.world().get_mut::<Position>(mob).unwrap().0 = DVec3::new(29.5, SURFACE, 0.5);
    wait(&mut a, 900, "it walks home", |a| a.feet(mob).x < 18.6);
}

/// `damage_sensor`, `transformation`: on Hard a villager a zombie kills rises
/// as a zombie villager of its profession. Cured, it is a villager again with
/// the same offers and level, and sells cheaper.
#[test]
fn a_killed_villager_rises_as_a_zombie_and_is_cured_with_its_trades() {
    let a = floor(12, Difficulty::Hard, GameMode::Creative);
    let mut a = quiet(a, NIGHT);
    let mob = villager(&mut a, FLETCHER, GROUND);
    without::<ai::MobBrain>(&mut a, mob);
    assert!(stock(a.world(), mob));
    a.world().get_mut::<Trades>(mob).unwrap().tier = 1;
    let trades = a.world().get::<Trades>(mob).unwrap().clone();
    let zombie = a.adult(ZOMBIE, GROUND + DVec3::X * 3.0);
    wait(&mut a, 1200, "the zombie kills it", |a| {
        kinds(a).iter().any(|(_, kind)| kind == ZOMBIE_VILLAGER)
    });
    a.world().despawn(zombie);
    let risen = only(&mut a, ZOMBIE_VILLAGER);
    assert_eq!(kinds(&mut a).len(), 1, "the villager itself is gone");
    a.ticks(1);
    assert!(family(&mut a, risen, "fletcher"));
    assert_eq!(data(&mut a, risen, ids::VARIANT), Some(4));
    assert_eq!(a.world().get::<Trades>(risen), Some(&trades));

    // Weakness and a golden apple; it takes three to five minutes.
    let weakness = ActiveEffect::new(0, 100_000);
    effects::give(a.world(), risen, EffectType::WEAKNESS, weakness);
    let feet = a.feet(risen);
    a.move_player(feet + DVec3::X * 2.0);
    a.hold("minecraft:golden_apple", 1);
    a.interact(risen);
    a.ticks(2);
    let now = a.world().resource::<TickCounter>().current;
    let due = a.world().get::<TransformationDue>(risen).unwrap().0;
    assert!((3590..=6000).contains(&(due - now)), "{} ticks", due - now);
    a.world().get_mut::<TransformationDue>(risen).unwrap().0 = now;
    a.ticks(3);
    let cured = only(&mut a, VILLAGER);
    assert!(family(&mut a, cured, "fletcher"));
    let after = a.world().get::<Trades>(cured).unwrap().clone();
    assert_eq!((&after.offers, after.tier), (&trades.offers, 1));
    assert_eq!(after.cured, [-25, -20]);
    let player = a.player;
    let prices = trade::prices_for(a.world(), cured, player);
    assert_eq!(prices[0], 26, "32 sticks before");
    assert_eq!(data(&mut a, cured, ids::TRADE_TIER), Some(1));
}

/// On Easy a zombie's victim just dies, and on Hard so does anyone else's.
#[test]
fn a_villager_dies_when_no_zombie_turns_it() {
    for (difficulty, killer) in [
        (Difficulty::Easy, ZOMBIE),
        (Difficulty::Hard, "minecraft:cow"),
    ] {
        let mut a = floor(13, difficulty, GameMode::Creative);
        let killer = still(&mut a, killer, GROUND + DVec3::X * 3.0);
        let mob = villager(&mut a, FLETCHER, GROUND);
        let blow = hit(1000.0, ActorDamageCause::EntityAttack, Some(killer));
        hurt_mob(a.world(), mob, blow);
        assert!(a.world().get::<Dead>(mob).is_some(), "{difficulty:?}");
    }
    // A blow it survives leaves it a villager.
    let mut a = floor(14, Difficulty::Hard, GameMode::Creative);
    let zombie = still(&mut a, ZOMBIE, GROUND + DVec3::X * 3.0);
    let mob = villager(&mut a, FLETCHER, GROUND);
    let blow = hit(5.0, ActorDamageCause::EntityAttack, Some(zombie));
    hurt_mob(a.world(), mob, blow);
    a.ticks(3);
    assert_eq!(only(&mut a, VILLAGER), mob);
    assert_eq!(health(&mut a, mob), 15.0);
}

/// Lightning makes a witch of a villager, not on Peaceful.
#[test]
fn lightning_turns_a_villager_into_a_witch() {
    for (difficulty, becomes) in [
        (Difficulty::Easy, "minecraft:witch"),
        (Difficulty::Peaceful, VILLAGER),
    ] {
        let mut a = floor(15, difficulty, GameMode::Creative);
        let mob = villager(&mut a, FLETCHER, GROUND);
        without::<ai::MobBrain>(&mut a, mob);
        lightning::summon(a.world(), GROUND);
        a.ticks(15);
        only(&mut a, becomes);
        assert_eq!(kinds(&mut a).len(), 1, "{difficulty:?}");
    }
}

/// A saved villager comes back with its looks, profession, offers, level and
/// places, and is saved the same way again.
#[test]
fn a_saved_villager_keeps_its_trades_and_its_places() {
    let mut a = village(16, WORK);
    let site = IVec3::new(4, 64, 0);
    put_bed(&mut a, IVec3::new(-4, 64, 1));
    put(&mut a, site, "minecraft:lectern");
    put(&mut a, IVec3::new(0, 64, 6), "minecraft:bell");
    let mob = villager(&mut a, UNSKILLED, GROUND);
    look(&mut a, mob);
    assert!(stock(a.world(), mob));
    let mut trades = a.world().get_mut::<Trades>(mob).unwrap();
    trades.sold(1, 2);
    trades.tier = 2;
    trades.offers[0].demand = -7;
    trades.cured = [-25, -20];
    let trades = trades.clone();
    let places = claims(&mut a, mob);
    assert!(places.bed.is_some() && places.job.is_some() && places.bell.is_some());
    let looks = [ids::VARIANT, ids::SKIN_ID, ids::MARK_VARIANT];
    let shown = looks.map(|key| data(&mut a, mob, key));

    let record = encode_for_tests(a.world(), mob);
    a.world().despawn(mob);
    let back = restore_mob(a.world(), &record).unwrap();
    assert!(family(&mut a, back, "librarian"));
    assert_eq!(looks.map(|key| data(&mut a, back, key)), shown);
    assert_eq!(data(&mut a, back, ids::TRADE_TIER), Some(2));
    assert_eq!(a.world().get::<Trades>(back), Some(&trades));
    assert_eq!(claims(&mut a, back), places);
    let again = decode(&encode_for_tests(a.world(), back));
    let record = decode(&record);
    for name in ["Offers", "TradeTier", "TradeExperience", "UnastarBed"] {
        assert!(record.contains_key(name), "{name}");
        assert_eq!(again.get(name), record.get(name), "{name}");
    }
}

/// Offers with an item of a pack that was taken out stay in the record.
#[test]
fn a_villager_keeps_offers_of_items_nobody_registers() {
    let mut a = village(17, WORK);
    let mob = villager(&mut a, FLETCHER, GROUND);
    assert!(stock(a.world(), mob));
    let mut trades = a.world().get_mut::<Trades>(mob).unwrap();
    let offers = trades.offers.len();
    let gone = crate::registry::BlockRegistry::vanilla();
    let gone = crate::item::test_support::VANILLA.saved_stack("addon:gone", 3, gone);
    trades.offers[0].gives = gone.unwrap();
    let record = encode_for_tests(a.world(), mob);
    a.world().despawn(mob);
    let back = restore_mob(a.world(), &record).unwrap();
    let trades = a.world().get::<Trades>(back).unwrap();
    assert_eq!(trades.offers.len(), offers);
    let gives = &trades.offers[0].gives;
    assert_eq!((gives.item_id(), gives.count), ("addon:gone", 3));
    let again = decode(&encode_for_tests(a.world(), back));
    assert_eq!(again.get("Offers"), decode(&record).get("Offers"));
}

/// A villager as a published dump of a BDS world has it: its definition list
/// names the base alone, its profession is only in `Variant`, and an item it
/// wants may have any data value. It loads with its trades and level.
#[test]
fn a_villager_bds_saved_loads_with_its_profession_and_trades() {
    let mut a = village(17, WORK);
    let mob = villager(&mut a, FLETCHER, GROUND);
    assert!(stock(a.world(), mob));
    a.world().get_mut::<Trades>(mob).unwrap().tier = 3;
    let trades = a.world().get::<Trades>(mob).unwrap().clone();
    let mut record = decode(&encode_for_tests(a.world(), mob));
    a.world().despawn(mob);
    let base = NBTTag::String(tag::String(format!("+{VILLAGER}")));
    record.insert("definitions".into(), NBTTag::List(tag::List(vec![base])));
    for (name, value) in [("Variant", 4), ("SkinID", 2), ("MarkVariant", 3)] {
        record.insert(name.into(), NBTTag::Int(tag::Int(value)));
    }
    let wanted = |record: &super::pets::Fields| {
        let NBTTag::Compound(offers) = &record["Offers"] else {
            panic!("offers are a compound");
        };
        let NBTTag::List(recipes) = &offers.0["Recipes"] else {
            panic!("recipes are a list");
        };
        let NBTTag::Compound(recipe) = &recipes.0[0] else {
            panic!("a recipe is a compound");
        };
        let NBTTag::Compound(item) = &recipe.0["buyA"] else {
            panic!("an item is a compound");
        };
        item.0["Damage"].clone()
    };
    assert_eq!(wanted(&record), NBTTag::Short(tag::Short(i16::MAX)));

    let back = restore_mob(a.world(), &encode(record)).unwrap();
    assert!(family(&mut a, back, "fletcher"));
    assert_eq!(a.world().get::<Trades>(back), Some(&trades));
    for (key, value) in [
        (ids::VARIANT, 4),
        (ids::SKIN_ID, 2),
        (ids::MARK_VARIANT, 3),
        (ids::TRADE_TIER, 3),
        (ids::MAX_TRADE_TIER, 4),
    ] {
        assert_eq!(data(&mut a, back, key), Some(value), "actor data {key}");
    }
    // It wakes up to its own hours.
    wait(&mut a, SCHEDULE, "it works", |a| {
        a.world().get::<WorkGoal>(back).is_some()
    });
}

/// `behavior.avoid_mob_type` and `behavior.panic`: a villager keeps away from
/// a zombie it sees, and runs when it is hurt.
#[test]
fn a_villager_runs_from_zombies_and_from_pain() {
    let mut a = village(18, WORK);
    let mob = villager(&mut a, UNSKILLED, GROUND);
    let zombie = still(&mut a, ZOMBIE, GROUND + DVec3::X * 5.0);
    wait(&mut a, 200, "it runs from the zombie", |a| {
        a.feet(mob).distance(a.feet(zombie)) > 8.5
    });
    a.world().despawn(zombie);
    a.ticks(200);
    let before = a.feet(mob);
    a.ticks(60);
    assert!(a.feet(mob).distance(before) < 0.1, "nothing scares it");
    hurt_mob(
        a.world(),
        mob,
        hit(1.0, ActorDamageCause::EntityAttack, None),
    );
    wait(&mut a, 60, "it panics", |a| {
        a.feet(mob).distance(before) > 1.0
    });
}

/// `behavior.pickup_items`, `inventory` and `shareables`: a villager puts the
/// bread it finds into its inventory, leaves a sword alone, and has the bread
/// after a reload.
#[test]
fn a_villager_keeps_the_food_it_finds() {
    let mut a = village(19, WORK);
    let mob = villager(&mut a, UNSKILLED, GROUND);
    for (item, count) in [("minecraft:iron_sword", 1), ("minecraft:bread", 2)] {
        let stack = world_stack(a.world(), item, count).unwrap();
        spawn_item_drop(a.world(), GROUND + DVec3::X * 1.5, stack, None).unwrap();
    }
    let carried = |a: &mut Arena, mob: Entity| -> Vec<(String, u8)> {
        let inventory = a.world().get::<MobInventory>(mob).unwrap();
        inventory
            .items()
            .map(|stack| (stack.item_id().to_owned(), stack.count))
            .collect()
    };
    let bread = [("minecraft:bread".to_owned(), 2)];
    wait(&mut a, 400, "it takes the bread", |a| {
        carried(a, mob) == bread
    });
    a.ticks(100);
    assert_eq!(a.take_drops(), [("minecraft:iron_sword".to_owned(), 1)]);
    let record = encode_for_tests(a.world(), mob);
    a.world().despawn(mob);
    let back = restore_mob(a.world(), &record).unwrap();
    assert_eq!(carried(&mut a, back), bread);
}

/// `ageable`, `persistent`: a baby grows up without a trade of its own, and a
/// villager stays however far the players are.
#[test]
fn a_baby_villager_grows_up_and_no_villager_despawns() {
    let mut a = village(20, WORK);
    let baby = spawn_mob(a.world(), VILLAGER, GROUND, 0.0, SpawnCause::Born).unwrap();
    let born = a.world().resource::<TickCounter>().current;
    let grow_tick = born + 1200 * 20;
    let age = a.world().get::<BabyAge>(baby).copied();
    assert_eq!(age, Some(BabyAge::Growing { grow_tick }));
    let soon = BabyAge::Growing {
        grow_tick: born + 3,
    };
    a.world().entity_mut(baby).insert(soon);
    wait(&mut a, 10, "it grows up", |a| {
        !flag(a, baby, actor_flags::BABY)
    });
    assert!(family(&mut a, baby, "unskilled") || family(&mut a, baby, "nitwit"));

    a.move_player(DVec3::new(200.5, SURFACE, 0.5));
    a.ticks(700);
    assert!(a.world().get_entity(baby).is_ok());
}

/// After a restart nothing around a villager is read yet, and one that holds
/// its bed, job site and bell does not search. When its job site is broken
/// then, it loses its trade as any other that nobody traded with.
#[test]
fn a_restored_villager_loses_its_trade_with_its_job_site() {
    let (site, bed) = (IVec3::new(4, 64, 0), IVec3::new(-4, 64, 1));
    let build = |seed| {
        let mut a = village(seed, WORK);
        put_bed(&mut a, bed);
        put(&mut a, site, "minecraft:lectern");
        put(&mut a, IVec3::new(0, 64, 6), "minecraft:bell");
        a
    };
    let mut a = build(23);
    let mob = villager(&mut a, UNSKILLED, GROUND);
    look(&mut a, mob);
    assert!(stock(a.world(), mob));
    let record = encode_for_tests(a.world(), mob);

    let mut a = build(24);
    let mob = restore_mob(a.world(), &record).unwrap();
    without::<RandomStrollGoal>(&mut a, mob);
    assert!(family(&mut a, mob, "librarian"));
    assert_eq!(claims(&mut a, mob).job, Some(site));
    put(&mut a, site, "minecraft:air");
    look(&mut a, mob);
    assert_eq!(claims(&mut a, mob).job, None);
    assert!(family(&mut a, mob, "unskilled"));
    assert!(a.world().get::<Trades>(mob).is_none(), "its offers");
}

/// A villager restored while another one held its bed owns the bed again once
/// that one is gone: nobody else can claim it.
#[test]
fn a_restored_villager_gets_its_bed_back_when_its_holder_leaves() {
    let mut a = village(25, WORK);
    let bed = IVec3::new(-4, 64, 1);
    put_bed(&mut a, bed);
    let holder = villager(&mut a, UNSKILLED, GROUND);
    look(&mut a, holder);
    let mut record = decode(&encode_for_tests(a.world(), holder));
    record.insert("UniqueID".into(), NBTTag::Long(77i64.into()));
    let owner = restore_mob(a.world(), &encode(record)).unwrap();
    a.world().despawn(holder);
    look(&mut a, owner);
    let third = villager(&mut a, UNSKILLED, GROUND);
    look(&mut a, third);
    assert_eq!(claims(&mut a, owner).bed, Some(bed));
    assert_eq!(claims(&mut a, third).bed, None);
}

/// A cure goes on where it was after a reload, without starting again.
#[test]
fn a_cure_goes_on_after_a_reload() {
    fn left(a: &mut Arena, mob: Entity) -> u64 {
        let now = a.world().resource::<TickCounter>().current;
        a.world().get::<TransformationDue>(mob).unwrap().0 - now
    }
    fn starts(a: &mut Arena) -> bool {
        a.packets().iter().any(|packet| {
            matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                if &*sound.sound_event == "remedy")
        })
    }
    let mut a = village(26, NIGHT);
    let mob = a.adult(ZOMBIE_VILLAGER, GROUND);
    without::<ai::MobBrain>(&mut a, mob);
    fire(&mut a, mob, "villager_converted");
    a.ticks(2);
    assert!(starts(&mut a), "the cure begins with its sound");
    // Most of it is over.
    a.world().get_mut::<TransformationDue>(mob).unwrap().0 -= 3000;
    let before = left(&mut a, mob);
    let record = encode_for_tests(a.world(), mob);
    a.world().despawn(mob);

    let back = restore_mob(a.world(), &record).unwrap();
    without::<ai::MobBrain>(&mut a, back);
    a.ticks(2);
    assert_eq!(left(&mut a, back), before - 2);
    assert!(!starts(&mut a), "it does not begin again");
    let now = a.world().resource::<TickCounter>().current;
    a.world().get_mut::<TransformationDue>(back).unwrap().0 = now;
    a.ticks(3);
    only(&mut a, VILLAGER);
}
