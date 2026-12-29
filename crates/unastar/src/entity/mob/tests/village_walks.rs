//! Where who lives in a village walks, through a real server: the outskirts, a
//! bookshelf, in and out of a house, children at play, the golem's round, the
//! fox at the edge, and the cats a village gets, their nights with their owner
//! and what they bring in the morning.

use bevy_ecs::prelude::*;
use bevy_ecs::system::RunSystemOnce;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_flags};

use super::drowned::summon;
use super::facets::{Arena, SURFACE, arena_of};
use super::pets::{flag, tame, wait, yard};
use super::raiders::{GROUND, tough_player, without};
use super::villager::{
    UNSKILLED, VILLAGER, WORK, claims, fire, look, put, put_bed, quiet, village, villager,
};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{DroppedItem, GameMode, ItemEntityStack, Position};
use crate::entity::mob::ai::pet_night::LiesByOwner;
use crate::entity::mob::components::pet_night::DropItemForGoal;
use crate::entity::mob::components::village::{SleepGoal, WorkGoal};
use crate::entity::mob::components::village_walks::{
    ExploreOutskirtsGoal, InspectBookshelfGoal, MoveIndoorsGoal, MoveOutdoorsGoal, PlayGoal,
    PreferredPath, StrollTowardsVillageGoal,
};
use crate::entity::mob::components::{AvoidMobTypeGoal, RandomStrollGoal};
use crate::entity::mob::life::pets;
use crate::entity::mob::trade::{Trades, carry_over, stock};
use crate::entity::mob::village::census::tick_villages;
use crate::entity::mob::village::settlement::{Bounds, Member, Role, VillageId, Villages};
use crate::entity::mob::*;
use crate::entity::player_life::sleep::Sleeping;
use crate::registry::BlockRegistry;
use crate::world::rules::{Difficulty, GameRules};
use crate::world::weather::sky::{open_to_sky, rains_on};
use crate::world::weather::{Weather, WeatherState, set_weather};

const GOLEM: &str = "minecraft:iron_golem";
const CAT: &str = "minecraft:cat";
const COD: &str = "minecraft:cod";
const LIBRARIAN: &str = "minecraft:become_librarian";
const FLETCHER: &str = "minecraft:become_fletcher";
const NIGHT: i64 = 14_000;
const BED: IVec3 = IVec3::new(-4, 64, 1);

/// A floor of 7 by 7 chunks, more than a village is wide.
fn plain(seed: u64, time: i64) -> Arena {
    let a = arena_of(seed, Difficulty::Normal, GameMode::Creative, 3, |_| None);
    quiet(a, time)
}

/// A villager with the bed at `bed`, and its village.
fn founder(a: &mut Arena, bed: IVec3) -> (Entity, VillageId) {
    put_bed(a, bed);
    let feet = bed.as_dvec3() + DVec3::new(3.5, 0.0, 0.5);
    let mob = villager(a, UNSKILLED, feet);
    look(a, mob);
    let id = a.world().get::<Member>(mob).expect("a village").village;
    (mob, id)
}

fn bounds(a: &mut Arena, id: VillageId) -> Bounds {
    let villages = a.world().resource::<Villages>();
    villages.get(id).unwrap().bounds()
}

fn near(a: &mut Arena, mob: Entity, place: IVec3, blocks: f64) -> bool {
    let middle = place.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    a.feet(mob).distance(middle) < blocks
}

/// Rebuild `mob`'s goals with `change` made to its component.
fn tune<T: Component<Mutability = bevy_ecs::component::Mutable>>(
    a: &mut Arena,
    mob: Entity,
    change: impl FnOnce(&mut T),
) {
    change(&mut a.world().get_mut::<T>(mob).expect("the goal"));
}

/// `behavior.explore_outskirts`: a villager without work walks to the border of
/// its village and looks around there.
#[test]
fn a_villager_without_work_explores_the_outskirts() {
    let mut a = plain(131, WORK);
    let (mob, id) = founder(&mut a, IVec3::new(8, 64, 8));
    fire(&mut a, mob, "minecraft:schedule_wander_villager");
    assert!(a.world().get::<ExploreOutskirtsGoal>(mob).is_some());
    let bounds = bounds(&mut a, id);
    let (low, high) = (bounds.min.as_dvec3() + 3.0, bounds.max.as_dvec3() - 2.0);
    wait(&mut a, 6_000, "it is at the border", |a| {
        let feet = a.feet(mob);
        feet.x < low.x || feet.z < low.z || feet.x > high.x || feet.z > high.z
    });
}

/// `behavior.inspect_bookshelf`: a librarian goes to a bookshelf near it.
#[test]
fn a_librarian_goes_to_a_bookshelf() {
    let mut a = village(132, WORK);
    let shelf = IVec3::new(4, 64, 0);
    put(&mut a, shelf, "minecraft:bookshelf");
    let mob = villager(&mut a, LIBRARIAN, GROUND);
    fire(&mut a, mob, "minecraft:schedule_work_librarian");
    assert!(a.world().get::<InspectBookshelfGoal>(mob).is_some());
    wait(&mut a, 400, "it is at the bookshelf", |a| {
        near(a, mob, shelf, 1.6)
    });
}

/// A stone roof three blocks up over the square of `half` blocks around `at`.
fn roof(a: &mut Arena, at: IVec3, half: i32) {
    for x in -half..=half {
        for z in -half..=half {
            put(a, at + IVec3::new(x, 3, z), "minecraft:stone");
        }
    }
}

fn outside(a: &mut Arena, mob: Entity) -> bool {
    let block = a.feet(mob).floor().as_ivec3();
    open_to_sky(a.world(), block)
}

/// `behavior.move_indoors`: a villager under the open sky goes under its roof at
/// night, and by day when it rains; on a fair day it stays out.
/// `behavior.move_outdoors`: one that celebrates comes out again.
#[test]
fn villagers_go_in_for_the_night_and_out_for_a_party() {
    let mut a = village(133, WORK);
    let (mob, _) = founder(&mut a, BED);
    roof(&mut a, BED, 2);
    let start = GROUND + DVec3::X * 6.0;
    let leave = |a: &mut Arena| {
        a.world().get_mut::<Position>(mob).unwrap().0 = start;
        // It would go to bed, or stroll about.
        without::<SleepGoal>(a, mob);
        without::<ExploreOutskirtsGoal>(a, mob);
        assert!(a.world().get::<MoveIndoorsGoal>(mob).is_some());
    };
    leave(&mut a);
    a.ticks(200);
    assert!(outside(&mut a, mob), "a fair day");
    set_weather(a.world(), Weather::lasting(WeatherState::Rain, 100_000));
    a.ticks(60);
    assert!(rains_on(a.world(), start.floor().as_ivec3()));
    wait(&mut a, 900, "out of the rain", |a| !outside(a, mob));
    set_weather(a.world(), Weather::lasting(WeatherState::Clear, 100_000));
    crate::world::clock::set_time(a.world(), NIGHT);
    leave(&mut a);
    a.ticks(1);
    wait(&mut a, 900, "in for the night", |a| {
        without::<SleepGoal>(a, mob);
        !outside(a, mob)
    });

    crate::world::clock::set_time(a.world(), WORK);
    fire(&mut a, mob, "minecraft:start_celebrating");
    assert!(a.world().get::<MoveOutdoorsGoal>(mob).is_some());
    wait(&mut a, 900, "out for the party", |a| outside(a, mob));
}

/// `behavior.play`: a child runs after another one.
#[test]
fn a_child_runs_after_another() {
    let mut a = village(134, WORK);
    let [child, friend] = [-3.0, 2.5].map(|x| {
        let child = a.spawn(VILLAGER, GROUND + DVec3::X * x, true);
        fire(&mut a, child, "minecraft:schedule_play_villager");
        without::<RandomStrollGoal>(&mut a, child);
        child
    });
    without::<PlayGoal>(&mut a, friend);
    tune::<PlayGoal>(&mut a, child, |goal| goal.chance = 1.0);
    wait(&mut a, 200, "it caught up", |a| {
        a.feet(child).distance(a.feet(friend)) < 2.6
    });
}

/// `behavior.move_through_village`: at night an iron golem goes from place to
/// place of the village it is in, by day it does not.
#[test]
fn a_golem_walks_its_round_at_night() {
    let mut a = village(135, WORK);
    let bell = IVec3::new(9, 64, -9);
    put(&mut a, bell, "minecraft:bell");
    let (mob, _) = founder(&mut a, BED);
    assert_eq!(claims(&mut a, mob).bell, Some(bell));
    a.world().get_mut::<Position>(mob).unwrap().0 = DVec3::new(-12.5, SURFACE, 12.5);
    without::<ai::MobBrain>(&mut a, mob);
    let start = DVec3::new(10.5, SURFACE, 10.5);
    let golem = summon(&mut a, GOLEM, "minecraft:from_village", start, 0.0);
    without::<RandomStrollGoal>(&mut a, golem);
    a.ticks(300);
    assert!(a.feet(golem).distance(start) < 1.0, "by day it stays");
    crate::world::clock::set_time(a.world(), NIGHT);
    let mut left = vec![BED, bell];
    wait(&mut a, 3_000, "it was at both", |a| {
        left.retain(|place| !near(a, golem, *place, 3.5));
        left.is_empty()
    });
}

/// `behavior.stroll_towards_village`: a fox goes towards a village near it.
#[test]
fn a_fox_strolls_towards_a_village() {
    let mut a = plain(136, NIGHT);
    a.move_player(DVec3::new(30.0, SURFACE, 30.0));
    let (_, id) = founder(&mut a, IVec3::new(-10, 64, 0));
    let middle = bounds(&mut a, id).centre();
    let fox = a.adult("minecraft:fox", DVec3::new(30.5, SURFACE, 0.5));
    fire(&mut a, fox, "minecraft:fox_configure_night");
    without::<RandomStrollGoal>(&mut a, fox);
    without::<AvoidMobTypeGoal>(&mut a, fox);
    tune::<StrollTowardsVillageGoal>(&mut a, fox, |goal| goal.chance = 1.0);
    let before = (a.feet(fox).x - f64::from(middle.x)).abs();
    wait(&mut a, 2_000, "it came nearer", |a| {
        (a.feet(fox).x - f64::from(middle.x)).abs() < before - 15.0
    });
}

/// `behavior.work`: the job site is heard every 100 to 200 ticks while the
/// villager works there, and rain keeps it away.
#[test]
fn work_is_heard_and_rain_stops_it() {
    let mut a = village(137, WORK);
    let site = IVec3::new(4, 64, 0);
    put(&mut a, site, "minecraft:fletching_table");
    put_bed(&mut a, BED);
    let mob = villager(&mut a, FLETCHER, GROUND);
    look(&mut a, mob);
    assert_eq!(claims(&mut a, mob).job, Some(site));
    let heard = |a: &mut Arena| {
        a.packets()
            .iter()
            .filter(|packet| {
                matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                    if sound.sound_event == "block.fletching_table.use")
            })
            .count()
    };
    heard(&mut a);
    a.ticks(1_500);
    let times = heard(&mut a);
    // Three to six stretches of 250 ticks, with 200 between them.
    assert!((2..=8).contains(&times), "heard {times} times");

    set_weather(a.world(), Weather::lasting(WeatherState::Rain, 100_000));
    a.ticks(60);
    assert!(rains_on(a.world(), site + IVec3::Y));
    a.ticks(300);
    heard(&mut a);
    a.ticks(1_000);
    assert_eq!(heard(&mut a), 0, "it rains on the table");
    assert!(a.world().get::<WorkGoal>(mob).is_some());
}

/// `preferred_path`: villagers, their children, golems and the warden have it as
/// their packs say.
#[test]
fn path_costs_are_the_packs() {
    let mut a = village(138, WORK);
    let state = |name: &str| {
        let registry = BlockRegistry::vanilla();
        registry.get_by_name(name).unwrap().default_state_id
    };
    let grown = villager(&mut a, UNSKILLED, GROUND);
    let child = a.spawn(VILLAGER, GROUND + DVec3::X * 3.0, true);
    let golem = a.adult(GOLEM, GROUND + DVec3::X * 6.0);
    let warden = a.adult("minecraft:warden", GROUND - DVec3::X * 9.0);
    for (mob, other, jump, fall) in [
        (grown, 3.0, 20.0, 1.0),
        (child, 1.5, 5.0, 1.0),
        (golem, 1.5, 5.0, 1.0),
        (warden, 0.0, 0.0, 20.0),
    ] {
        let path = a.world().get::<PreferredPath>(mob).unwrap();
        assert_eq!(path.cost(state("minecraft:grass_path")), 0.0);
        assert_eq!(path.cost(state("minecraft:dirt")), other);
        assert_eq!((path.jump_cost, path.max_fall), (jump, fall));
        if other > 0.0 {
            assert_eq!(path.cost(state("minecraft:cobblestone")), 1.0);
        }
    }
}

fn cats(a: &mut Arena) -> Vec<Entity> {
    let world = a.world();
    let mut mobs = world.query::<(Entity, &MobKind)>();
    mobs.iter(world)
        .filter(|(_, kind)| &*kind.0.identifier == CAT)
        .map(|(mob, _)| mob)
        .collect()
}

/// A village has a cat for every four beds its villagers own, at most five, and
/// makes no more; `move_towards_dwelling_restriction` brings one back that
/// strayed.
#[test]
fn a_village_gets_a_cat_for_four_owned_beds() {
    let mut a = village(139, WORK);
    a.move_player(DVec3::new(-10.5, SURFACE, -14.5));
    let mut last = None;
    for index in 0..4 {
        put_bed(&mut a, BED + IVec3::Z * 3 * index);
    }
    let mut id = None;
    for index in 0..4 {
        let feet = GROUND + DVec3::Z * 2.0 * f64::from(index);
        let mob = villager(&mut a, UNSKILLED, feet);
        without::<ai::MobBrain>(&mut a, mob);
        look(&mut a, mob);
        assert!(claims(&mut a, mob).bed.is_some());
        id = a.world().get::<Member>(mob).map(|member| member.village);
        last = Some(mob);
        a.ticks(120);
        let villages = a.world().resource::<Villages>();
        let wants = villages.get(id.unwrap()).unwrap().census.wants_cat;
        assert_eq!(wants, index == 3, "{} beds", index + 1);
    }
    a.world().resource_mut::<GameRules>().do_mob_spawning = true;
    let mut tries = 0;
    // The village alone, on its own clock.
    let pass = |a: &mut Arena| {
        a.world().resource_mut::<TickCounter>().current += 1;
        a.world().run_system_once(tick_villages).unwrap();
    };
    while cats(&mut a).is_empty() {
        pass(&mut a);
        tries += 1;
        assert!(tries <= 1_200, "no cat");
    }
    for _ in 0..5_000 {
        pass(&mut a);
    }
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    let [cat] = cats(&mut a)[..] else {
        panic!("one at a time");
    };
    let id = id.unwrap();
    let member = a.world().get::<Member>(cat).copied();
    let role = Role::Cat;
    assert_eq!(member, Some(Member { village: id, role }));
    a.ticks(120);
    let village = a.world().resource::<Villages>().get(id).unwrap();
    assert!(!village.census.wants_cat, "it has its cat");
    assert!(!village.villagers().contains(&cat));

    // The village ends 32 blocks east of its oldest bed.
    let outside = DVec3::new(31.5, SURFACE, 0.5);
    a.world().get_mut::<Position>(cat).unwrap().0 = outside;
    without::<RandomStrollGoal>(&mut a, cat);
    wait(&mut a, 900, "it walks back", |a| a.feet(cat).x < 29.0);
    // A village without beds enough wants none.
    a.world().despawn(cat);
    a.world().despawn(last.unwrap());
    a.ticks(120);
    let village = a.world().resource::<Villages>().get(id).unwrap();
    assert!(!village.census.wants_cat);
}

/// `behavior.pet_sleep_with_owner`, `on_wake_with_owner`,
/// `behavior.drop_item_for`: a tamed cat lies down by its sleeping owner, and in
/// the morning it drops one present. A cat told to sit does neither.
#[test]
fn a_cat_sleeps_by_its_owner_and_brings_one_present() {
    let mut nights = 0;
    let mut brought = 0;
    // It brings something seven times in ten.
    for (seed, sits) in (140..146).map(|seed| (seed, false)).chain([(146, true)]) {
        let mut a = quiet(yard(seed, GameMode::Survival), NIGHT);
        let cat = a.adult(CAT, GROUND);
        tame(&mut a, cat, COD);
        pets::set_sitting(a.world(), cat, sits);
        without::<RandomStrollGoal>(&mut a, cat);
        put_bed(&mut a, BED);
        let player = a.player;
        a.move_player(BED.as_dvec3() + DVec3::new(0.5, 0.6, 0.5));
        let since = a.world().resource::<TickCounter>().current;
        let head = BED;
        a.world()
            .entity_mut(player)
            .insert(Sleeping { head, since });
        let lies = |a: &mut Arena| a.world().get::<LiesByOwner>(cat).is_some();
        if sits {
            a.ticks(90);
            assert!(!lies(&mut a), "it was told to sit");
        } else {
            wait(&mut a, 95, "it lies by its owner", lies);
            assert_eq!(
                a.world().get::<LiesByOwner>(cat),
                Some(&LiesByOwner(player))
            );
            a.ticks(1);
            assert!(flag(&mut a, cat, actor_flags::RESTING));
        }
        // As on BDS 1.26.71: told that the owner woke, it is beside them the next
        // tick and has left its present, if it has one, two ticks later.
        if !sits {
            wait(&mut a, 400, "the morning", |a| {
                a.world().get::<DropItemForGoal>(cat).is_some()
                    || a.world().get::<Sleeping>(player).is_none()
            });
            let before = a.feet(cat);
            a.ticks(4);
            assert!(a.feet(cat).distance(before) > 2.0, "it teleports");
            assert!(a.world().get::<DropItemForGoal>(cat).is_none());
        }
        let mut presents = 0;
        let mut seen = std::collections::HashSet::new();
        for _ in 0..400 {
            a.ticks(1);
            let world = a.world();
            let mut items = world.query_filtered::<(Entity, &ItemEntityStack), With<DroppedItem>>();
            for (item, stack) in items.iter(world) {
                if seen.insert(item) {
                    assert!(!stack.0.is_empty());
                    presents += 1;
                }
            }
        }
        assert!(a.world().get::<Sleeping>(player).is_none(), "the morning");
        assert!(presents <= usize::from(!sits), "{presents}, sits: {sits}");
        nights += usize::from(!sits);
        brought += presents;
        assert!(a.world().get::<DropItemForGoal>(cat).is_none());
        assert!(!flag(&mut a, cat, actor_flags::RESTING));
    }
    assert!((1..=nights).contains(&brought), "{brought} of {nights}");
}

/// `economy_trade_table`: a cure earns the traders nearby their share too, one
/// too far away none, and never more than the table's most.
#[test]
fn a_cure_lowers_the_prices_of_neighbours() {
    let mut a = village(141, WORK);
    let cured = villager(&mut a, FLETCHER, GROUND);
    let neighbour = villager(&mut a, FLETCHER, GROUND + DVec3::X * 10.0);
    let far = villager(&mut a, FLETCHER, GROUND + DVec3::X * 25.0);
    assert!(stock(a.world(), far));
    let zombie = a.adult("minecraft:zombie_villager_v2", GROUND - DVec3::X * 5.0);
    let gossip = |a: &mut Arena, mob: Entity| {
        let trades = a.world().get::<Trades>(mob).expect("offers");
        trades.cured
    };
    carry_over(a.world(), zombie, cured);
    assert_eq!(gossip(&mut a, cured), [-25, -20]);
    assert_eq!(gossip(&mut a, neighbour), [-20, 0]);
    assert_eq!(gossip(&mut a, far), [0, 0]);
    for _ in 0..20 {
        carry_over(a.world(), zombie, cured);
    }
    assert_eq!(gossip(&mut a, neighbour), [-200, 0]);
    assert_eq!(gossip(&mut a, cured), [-25, -20]);
}

/// Zombies after a player on a pillar nobody can climb: each of their searches
/// fails and looks everywhere, and one or two fit in a tick here. All that ask get
/// about as many, and a villager still walks to its bed. (300 mobs without a world
/// take turns in `ai::path`.)
#[test]
fn everybody_gets_a_path_search_in_turn() {
    let mut a = plain(142, NIGHT);
    a.world().insert_resource(ai::WalkBudget::of(1_024));
    let bed = IVec3::new(40, 64, 40);
    let (mob, _) = founder(&mut a, bed);
    let player = tough_player(&mut a);
    for y in 64..70 {
        put(&mut a, IVec3::new(-20, y, 0), "minecraft:stone");
    }
    a.world().entity_mut(player).insert(GameMode::Survival);
    a.move_player(DVec3::new(-19.5, 70.0, 0.5));
    // Not at the pillar's foot: from there its top hides the player.
    let zombies: Vec<Entity> = (0..24)
        .map(|index| {
            let (x, z) = (f64::from(index % 8), f64::from(index / 8));
            let feet = DVec3::new(-26.5 + x * 2.0, SURFACE, 6.5 + z * 2.0);
            a.adult("minecraft:zombie", feet)
        })
        .collect();
    a.world().get_mut::<Position>(mob).unwrap().0 = DVec3::new(52.5, SURFACE, 52.5);
    a.ticks(250);
    let mut times = Vec::new();
    for zombie in zombies {
        // One that never asked has no way to miss.
        if let Some(brain) = a.world().get::<ai::MobBrain>(zombie)
            && brain.searches() > 0
        {
            times.push(brain.served());
        }
    }
    times.sort_unstable();
    assert!(times.len() >= 20, "{times:?}");
    let (least, most) = (times[0], times[times.len() - 1]);
    assert!(least >= 3 && most <= 3 * least, "{times:?}");
    let left = a.feet(mob).distance(bed.as_dvec3());
    assert!(left < 12.0, "the villager is {left} from its bed");
}

/// Zombies in a fence see a player outside and ask for a way to it on every
/// tick. They do not look everywhere each time, though they jostle, but at once
/// when the player goes elsewhere, and when the fence opens they come out.
#[test]
fn zombies_shut_in_do_not_search_until_something_changes() {
    const TICKS: u32 = 200;
    let mut a = plain(144, NIGHT);
    let player = tough_player(&mut a);
    a.world().entity_mut(player).insert(GameMode::Survival);
    for x in -3..=3i32 {
        for z in -3..=3i32 {
            if x.abs().max(z.abs()) == 3 {
                put(&mut a, IVec3::new(x, 64, z), "minecraft:oak_fence");
            }
        }
    }
    a.move_player(DVec3::new(8.5, SURFACE, 0.5));
    let zombies: Vec<Entity> = (0..8)
        .map(|index| {
            let (x, z) = (f64::from(index % 3), f64::from(index / 3));
            let feet = DVec3::new(-0.7 + x * 0.6, SURFACE, -0.7 + z * 0.6);
            let zombie = a.adult("minecraft:zombie", feet);
            without::<RandomStrollGoal>(&mut a, zombie);
            zombie
        })
        .collect();
    let counts = |a: &mut Arena| -> Vec<(u32, u32)> {
        let brains = zombies.iter().map(|zombie| {
            let brain = a.world().get::<ai::MobBrain>(*zombie).unwrap();
            (brain.searches(), brain.walk_searches())
        });
        brains.collect()
    };
    a.ticks(40);
    let before = counts(&mut a);
    a.ticks(u64::from(TICKS));
    let after = counts(&mut a);
    for (before, after) in before.iter().zip(&after) {
        let (asked, searched) = (after.0 - before.0, after.1 - before.1);
        assert!(asked >= TICKS * 9 / 10, "asked {asked} times");
        // One in twenty ticks, and the blocks they are pushed to.
        assert!(searched <= TICKS / 8, "searched {searched} times");
    }

    a.move_player(DVec3::new(8.5, SURFACE, 2.5));
    a.ticks(4);
    let moved = counts(&mut a);
    for (before, after) in after.iter().zip(&moved) {
        assert!(after.1 > before.1, "the player went elsewhere");
    }

    put(&mut a, IVec3::new(3, 64, 0), "minecraft:air");
    a.ticks(4);
    for zombie in &zombies {
        let brain = a.world().get::<ai::MobBrain>(*zombie).unwrap();
        assert!(brain.is_navigating(), "the fence is open");
    }
    a.ticks(200);
    let out = zombies.iter().filter(|zombie| a.feet(**zombie).x > 4.0);
    assert_eq!(out.count(), zombies.len());
}

/// A villager whose bed is walled in finds a way neither to it nor to its four
/// sides. That uses up the searches of the tick, and still it rests before it tries
/// again.
#[test]
fn a_villager_rests_when_its_bed_cannot_be_reached() {
    let mut a = plain(143, NIGHT);
    let bed = IVec3::new(8, 64, 8);
    let (mob, _) = founder(&mut a, bed);
    a.world().get_mut::<Position>(mob).unwrap().0 = DVec3::new(-1.5, SURFACE, 8.5);
    for x in -3..=3 {
        for z in -4..=3 {
            if x == -3 || x == 3 || z == -4 || z == 3 {
                for y in 0..3 {
                    put(&mut a, bed + IVec3::new(x, y, z), "minecraft:stone");
                }
            }
        }
    }
    wait(&mut a, 300, "bedtime", |a| {
        a.world().get::<SleepGoal>(mob).is_some()
    });
    // Two failing searches fit in a tick.
    a.world().insert_resource(ai::WalkBudget::of(1_600));
    let searches = |a: &mut Arena| {
        let brain = a.world().get::<ai::MobBrain>(mob).unwrap();
        brain.searches()
    };
    let before = searches(&mut a);
    a.ticks(100);
    let made = searches(&mut a) - before;
    assert!(made <= 40, "{made} searches in 100 ticks");
}
