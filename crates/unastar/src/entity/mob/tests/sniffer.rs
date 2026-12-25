//! The sniffer: its native AddActor, sniffing out and digging up seeds, the
//! places it remembers, and laying an egg instead of having a baby, driven
//! through the real tick and interaction paths. The egg itself is a block
//! (`server::game::growth::sniffer_egg`).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;

use super::facets::{Arena, SURFACE, block};
use super::hostile::{assert_add_actor_matches, native};
use super::pets::{flag, wait};
use super::rabbit::{field, others};
use crate::entity::components::{GameMode, Health};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::dig::SearchAndDigGoal;
use crate::entity::mob::components::{RandomStrollGoal, SelfEvent};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::state::InLove;
use crate::entity::mob::*;
use crate::entity::xp_orb::XpOrb;

const SNIFFER: &str = "minecraft:sniffer";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
/// Within the 32 blocks of [`GROUND`] beyond which a mob despawns by chance.
const FAR: DVec3 = DVec3::new(-20.5, SURFACE, -20.5);
const SEEDS: [&str; 2] = ["minecraft:torchflower_seeds", "minecraft:pitcher_pod"];

fn quiet(seed: u64, build: impl Fn(IVec3) -> Option<u32>) -> Arena {
    let mut a = field(seed, GameMode::Survival, 2, build);
    a.move_player(FAR);
    a
}

/// A grown sniffer whose nose just caught something: its scenting takes
/// eight minutes.
fn scenting(a: &mut Arena) -> Entity {
    let sniffer = a.adult(SNIFFER, GROUND);
    a.world().entity_mut(sniffer).remove::<RandomStrollGoal>();
    a.ticks(5);
    scent(a, sniffer);
    sniffer
}

fn scent(a: &mut Arena, sniffer: Entity) {
    let event = SelfEvent("on_scenting_success".into());
    fire_named(a.world(), sniffer, &event, None, "test");
    a.ticks(2);
}

fn searching(a: &mut Arena, sniffer: Entity) -> bool {
    a.world().get::<SearchAndDigGoal>(sniffer).is_some()
}

fn dug(a: &mut Arena, sniffer: Entity) -> Vec<IVec3> {
    let brain = a.world().get::<MobBrain>(sniffer).unwrap();
    brain.dug_blocks().collect()
}

#[test]
fn spawned_sniffer_add_actor_matches_native_summon() {
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/sniffer.bin"
    ));
    let mut a = field(1, GameMode::Creative, 1, |_| None);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    // BDS drew a snifflet.
    let sniffer = a.spawn(SNIFFER, feet, true);
    assert_add_actor_matches(a.world(), SNIFFER, sniffer, &native);
}

/// `timer_flag_1`: a grown sniffer scents for two seconds after 400 to 500
/// seconds, and then searches; a snifflet scents and does not.
#[test]
fn a_sniffer_scents_and_then_searches() {
    let mut a = quiet(2, |_| None);
    let grown = a.adult(SNIFFER, GROUND);
    let baby = a.spawn(SNIFFER, GROUND + DVec3::Z * 8.0, true);
    for sniffer in [grown, baby] {
        a.world().entity_mut(sniffer).remove::<RandomStrollGoal>();
    }
    let mut scented = None;
    for tick in 0..10_200u32 {
        a.ticks(1);
        assert!(!searching(&mut a, baby));
        if scented.is_none() && flag(&mut a, grown, actor_flags::TIMER_FLAG_1) {
            scented = Some(tick);
        }
        if searching(&mut a, grown) {
            let scented = scented.expect("it scents first");
            assert!(scented >= 7990, "scented at {scented}");
            assert!((40..=43).contains(&(tick - scented)), "{tick}");
            return;
        }
    }
    panic!("it never searched");
}

/// `random_search_and_dig` and its events: the sniffer walks to a place
/// (`SEARCHING`), digs for eight to ten seconds (`DIGGING`), has a seed after
/// six and stands up again. It remembers the block, also after a reload.
#[test]
fn a_sniffer_digs_up_a_seed_and_remembers_the_place() {
    let mut a = quiet(3, |_| None);
    let sniffer = scenting(&mut a);
    let mut searched = false;
    wait(&mut a, 1500, "a digging sniffer", |a| {
        searched |= flag(a, sniffer, actor_flags::SEARCHING);
        if !searching(a, sniffer) {
            // Its nose was over the wrong spot: it has to scent again.
            scent(a, sniffer);
        }
        flag(a, sniffer, actor_flags::DIGGING)
    });
    assert!(searched);
    let place = a.feet(sniffer);
    let (mut digging, mut seed_at, mut happy) = (0, None, false);
    while flag(&mut a, sniffer, actor_flags::DIGGING) {
        a.ticks(1);
        digging += 1;
        happy |= flag(&mut a, sniffer, actor_flags::TIMER_FLAG_3);
        assert!(digging < 300, "it never ends");
        let found = a.take_drops();
        if !found.is_empty() {
            assert_eq!(seed_at, None, "one seed a dig");
            let [(seed, 1)] = found.as_slice() else {
                panic!("{found:?}");
            };
            assert!(SEEDS.contains(&seed.as_str()), "{seed}");
            seed_at = Some(digging);
        }
    }
    assert!((157..=202).contains(&digging), "dug for {digging} ticks");
    let seed_at = seed_at.expect("a seed");
    assert!((117..=122).contains(&seed_at), "a seed after {seed_at}");
    assert!(happy, "a seed makes it happy");
    assert!(a.feet(sniffer).distance(place) < 0.5, "it stays there");
    wait(&mut a, 5, "standing up", |a| {
        !searching(a, sniffer) && flag(a, sniffer, actor_flags::TIMER_FLAG_2)
    });

    let blocks = dug(&mut a, sniffer);
    let [spot] = blocks.as_slice() else {
        panic!("{blocks:?}");
    };
    let ahead = (spot.as_dvec3() + DVec3::new(0.5, 1.0, 0.5)).distance(place);
    assert!((1.5..=3.0).contains(&ahead), "{ahead} blocks ahead");
    let world = a.world();
    let record = persistence::encode_for_tests(world, sniffer);
    world.despawn(sniffer);
    let sniffer = persistence::restore_mob(world, &record).unwrap();
    assert_eq!(dug(&mut a, sniffer), blocks);
}

/// It digs the block it chose. Every other block both ways is dirt, so no
/// neighbour of a dirt block is, straight or across: a search that finds one
/// ends in digging it, whichever way the sniffer comes.
#[test]
fn a_sniffer_digs_the_block_it_chose() {
    let (stone, dirt) = (block("minecraft:stone"), block("minecraft:dirt"));
    let is_dirt = |pos: IVec3| pos.x.rem_euclid(2) == 1 && pos.z.rem_euclid(2) == 1;
    for seed in 10..14 {
        let mut a = quiet(seed, move |pos| {
            (pos.y == 64).then(|| if is_dirt(pos) { dirt } else { stone })
        });
        let sniffer = a.adult(SNIFFER, GROUND + DVec3::Y);
        a.world().entity_mut(sniffer).remove::<RandomStrollGoal>();
        a.ticks(5);
        // Five tries mostly find no dirt: it has to scent again.
        wait(&mut a, 800, "a search", |a| {
            if !searching(a, sniffer) {
                scent(a, sniffer);
            }
            flag(a, sniffer, actor_flags::SEARCHING)
        });
        wait(&mut a, 600, "the end of the search", |a| {
            !flag(a, sniffer, actor_flags::SEARCHING)
        });
        assert!(flag(&mut a, sniffer, actor_flags::DIGGING), "seed {seed}");
        let place = a.feet(sniffer);
        wait(&mut a, 130, "a seed", |a| !dug(a, sniffer).is_empty());
        let spot = dug(&mut a, sniffer)[0];
        assert!(is_dirt(spot), "{spot} is stone, seed {seed}");
        let ahead = (spot.as_dvec3() + DVec3::new(0.5, 1.0, 0.5)).distance(place);
        assert!((1.5..=2.1).contains(&ahead), "{ahead} blocks away");
    }
}

/// The last twenty places are remembered, the oldest goes first.
#[test]
fn a_sniffer_forgets_its_oldest_dig() {
    let mut a = quiet(4, |_| None);
    let sniffer = a.adult(SNIFFER, GROUND);
    let mut brain = a.world().get_mut::<MobBrain>(sniffer).unwrap();
    brain.remember_dug((0..25).map(|x| IVec3::new(x, 63, 0)));
    let expected: Vec<IVec3> = (5..25).map(|x| IVec3::new(x, 63, 0)).collect();
    assert_eq!(dug(&mut a, sniffer), expected);
}

/// On stone there is nothing to dig: the search fails after its retries and
/// the sniffer goes back to scenting.
#[test]
fn a_sniffer_gives_up_on_stone() {
    let stone = block("minecraft:stone");
    let mut a = quiet(5, move |pos| (pos.y == 64).then_some(stone));
    let sniffer = a.adult(SNIFFER, GROUND + DVec3::Y);
    a.world().entity_mut(sniffer).remove::<RandomStrollGoal>();
    a.ticks(5);
    scent(&mut a, sniffer);
    assert!(searching(&mut a, sniffer));
    for _ in 0..40 {
        a.ticks(1);
        assert!(!flag(&mut a, sniffer, actor_flags::DIGGING));
    }
    assert!(!searching(&mut a, sniffer), "it still searches");
    assert!(a.take_drops().is_empty());
}

/// `causes_pregnancy`, `is_pregnant` and `spawn_entity`: two fed sniffers
/// have no baby; one of them lays one egg and is not pregnant after it.
#[test]
fn sniffers_lay_an_egg_instead_of_having_a_baby() {
    let mut a = quiet(6, |_| None);
    let parents = [
        a.adult(SNIFFER, GROUND),
        a.adult(SNIFFER, GROUND + DVec3::X * 4.0),
    ];
    a.move_player(GROUND + DVec3::new(2.0, 0.0, 2.0));
    a.hold("minecraft:torchflower_seeds", 2);
    for parent in parents {
        a.world().entity_mut(parent).remove::<RandomStrollGoal>();
        a.interact(parent);
        assert!(a.world().get::<InLove>(parent).is_some());
    }
    a.move_player(FAR);
    let mut pregnant = 0;
    wait(&mut a, 590, "an egg", |a| {
        for parent in parents {
            pregnant += u32::from(flag(a, parent, actor_flags::IS_PREGNANT));
        }
        a.take_drops() == [("minecraft:sniffer_egg".to_owned(), 1)]
    });
    assert!(pregnant > 0, "nobody carried it");
    a.ticks(40);
    assert!(others(&mut a, &parents).is_empty(), "no baby");
    assert!(a.take_drops().is_empty(), "one egg");
    let world = a.world();
    let orbs: u32 = world.query::<&XpOrb>().iter(world).map(|o| o.value).sum();
    assert!((1..=7).contains(&orbs), "{orbs} experience");
    for parent in parents {
        assert!(!flag(&mut a, parent, actor_flags::IS_PREGNANT));
    }
}

/// `healable`: torchflower seeds heal a hurt sniffer by two.
#[test]
fn torchflower_seeds_heal_a_hurt_sniffer() {
    let mut a = quiet(7, |_| None);
    let sniffer = a.adult(SNIFFER, GROUND);
    a.move_player(GROUND + DVec3::X * 3.0);
    a.world().get_mut::<Health>(sniffer).unwrap().current = 5.0;
    a.hold("minecraft:torchflower_seeds", 1);
    a.interact(sniffer);
    assert_eq!(a.world().get::<Health>(sniffer).unwrap().current, 7.0);
    assert!(a.world().get::<InLove>(sniffer).is_none());
}
