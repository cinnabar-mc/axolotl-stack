//! The wandering trader: how it looks, the llamas it brings and leaves with,
//! what it does about raiders and by day, what it shows a player who could pay
//! for it, and its visits. The trade screen is in [`trading`](super::trading).

use bevy_ecs::prelude::*;
use bevy_ecs::system::RunSystemOnce;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::EnumsActorEvent;
use jolyne::valentine::{McpePacketData, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::drowned::summon;
use super::facets::{Arena, SURFACE};
use super::hostile::{assert_add_actor_matches, native};
use super::pets::wait;
use super::rabbit::field;
use super::raiders::{GROUND, held, hit, still, target, tough_player, without};
use super::villager::{fire, villager};
use crate::command::exec::MobEvents;
use crate::ecs::TickCounter;
use crate::entity::components::{EffectType, Effects, GameMode, Position};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::hurt_mob;
use crate::entity::mob::components::{RandomStrollGoal, RangedAttackGoal, Timer};
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::leash::{Leashed, held_by, release};
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::trade::Trades;
use crate::entity::mob::village::poi::Claims;
use crate::entity::mob::*;
use crate::entity::spawning::wanderer::{TraderVisits, send_traders};
use crate::item::ItemStack;
use crate::world::rules::GameRules;

const TRADER: &str = "minecraft:wandering_trader";
const SCHEDULED: &str = "minecraft:scheduled";
const LEAVES: &str = "minecraft:start_despawn";
/// Farther from the trader than the 24 blocks its definition asks for.
const FAR: DVec3 = DVec3::new(-20.5, SURFACE, -20.5);
const DAY: i64 = 1_000;
const NIGHT: i64 = 18_500;

/// A wide plain at `time` of day.
fn plain(seed: u64, mode: GameMode, time: i64) -> Arena {
    let mut a = field(seed, mode, 2, |_| None);
    crate::world::clock::set_time(a.world(), time);
    a
}

/// A trader as the world sends it, with its two llamas, that does not stroll.
fn caravan(a: &mut Arena) -> (Entity, Vec<Entity>) {
    let trader = summon(a, TRADER, SCHEDULED, GROUND, 0.0);
    without::<RandomStrollGoal>(a, trader);
    a.ticks(2);
    let llamas = held_by(a.world(), trader);
    assert_eq!(llamas.len(), 2, "two llamas on leads");
    (trader, llamas)
}

fn exists(a: &mut Arena, mob: Entity) -> bool {
    a.world().get_entity(mob).is_ok()
}

fn hidden(a: &mut Arena, mob: Entity) -> bool {
    a.world()
        .get::<Effects>(mob)
        .is_some_and(|effects| effects.has(EffectType::INVISIBILITY))
}

#[test]
fn a_summoned_wandering_traders_add_actor_matches_the_native_summon() {
    let mut a = plain(1, GameMode::Creative, DAY);
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/wandering_trader.bin"
    ));
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    let trader = a.adult(TRADER, feet);
    assert_add_actor_matches(a.world(), TRADER, trader, &native);
}

/// `spawn_entity`, `timer`, `despawn` with `remove_child_entities`: the trader
/// brings two llamas once. When its time is up, or when it has sold everything,
/// it goes as soon as every player is more than 24 blocks away, and so do the
/// llamas it still leads.
#[test]
fn a_trader_leaves_with_the_llamas_it_leads() {
    for (leaves, sold_out) in [(true, false), (false, true), (false, false)] {
        let mut a = plain(2, GameMode::Creative, DAY);
        let (trader, llamas) = caravan(&mut a);
        a.ticks(40);
        assert_eq!(held_by(a.world(), trader).len(), 2, "no more llamas");
        let player = a.player;
        release(a.world(), llamas[0], Some(player));
        if leaves {
            fire(&mut a, trader, LEAVES);
        }
        if sold_out {
            assert!(trade::stock(a.world(), trader));
            let mut trades = a.world().get_mut::<Trades>(trader).unwrap();
            assert_eq!(trades.offers.len(), 9, "2 + 2 + 5");
            for index in 0..9 {
                trades.sold(index, u32::MAX);
            }
        }
        a.ticks(5);
        assert!(exists(&mut a, trader), "a player is near");
        a.move_player(FAR);
        a.ticks(5);
        let gone = leaves || sold_out;
        assert_eq!(exists(&mut a, trader), !gone, "{leaves} {sold_out}");
        assert_eq!(exists(&mut a, llamas[1]), !gone, "the one it leads");
        assert!(exists(&mut a, llamas[0]), "the one that was let go");
    }
}

/// A llama somebody tamed does not vanish with the trader that leads it: it is let go.
#[test]
fn a_tamed_llama_stays_when_its_trader_leaves() {
    let mut a = plain(4, GameMode::Creative, DAY);
    let (trader, llamas) = caravan(&mut a);
    let mut tamed = a.world().entity_mut(llamas[0]);
    crate::entity::mob::ai::set_flag(&mut tamed, actor_flags::TAMED, true);
    fire(&mut a, trader, LEAVES);
    a.move_player(FAR);
    a.ticks(5);
    assert!(!exists(&mut a, trader));
    assert!(!exists(&mut a, llamas[1]), "nobody's llama goes too");
    assert!(exists(&mut a, llamas[0]));
    assert!(a.world().get::<Leashed>(llamas[0]).is_none());
}

/// `behavior.avoid_mob_type`, `behavior.drink_potion`, `behavior.drink_milk`: a
/// raider within 6 blocks makes a trader run and drink a potion of
/// invisibility, the long one in the first half of the night. By day, when
/// nobody is near, milk makes it visible again; at night it stays hidden.
#[test]
fn a_trader_hides_from_raiders_and_drinks_milk_by_day() {
    const VINDICATOR: &str = "minecraft:vindicator";
    const POTION: &str = "minecraft:potion";
    const MILK: &str = "minecraft:milk_bucket";
    for (time, distance, potion) in [
        (DAY, 4.0, Some(7)),
        (13_000, 4.0, Some(8)),
        (NIGHT, 4.0, Some(7)),
        (DAY, 9.0, None),
    ] {
        let mut a = plain(3, GameMode::Creative, time);
        a.move_player(FAR);
        let trader = a.adult(TRADER, GROUND);
        without::<RandomStrollGoal>(&mut a, trader);
        let raider = still(&mut a, VINDICATOR, GROUND + DVec3::X * distance);
        let mut drunk = None;
        for _ in 0..200 {
            a.ticks(1);
            drunk = drunk.or_else(|| held(&mut a, trader));
            if hidden(&mut a, trader) {
                break;
            }
        }
        let expected = potion.map(|potion| (POTION.to_owned(), potion));
        assert_eq!(drunk, expected, "at {time}, {distance} blocks off");
        assert_eq!(hidden(&mut a, trader), potion.is_some());
        a.world().despawn(raider);
        if potion.is_none() {
            continue;
        }
        let mut milk = false;
        for _ in 0..200 {
            a.ticks(1);
            milk |= held(&mut a, trader).is_some_and(|(item, _)| item == MILK);
        }
        assert_eq!(milk, time == DAY, "milk at {time}");
        assert_eq!(hidden(&mut a, trader), time != DAY, "at {time}");
        let seen: Vec<EnumsActorEvent> = a
            .packets()
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::ActorEventPacket(event) => Some(event.event_id),
                _ => None,
            })
            .filter(|event| {
                matches!(
                    event,
                    EnumsActorEvent::DrinkPotion | EnumsActorEvent::DrinkMilk
                )
            })
            .collect();
        let drinks = [EnumsActorEvent::DrinkPotion, EnumsActorEvent::DrinkMilk];
        assert_eq!(seen, drinks[..if milk { 2 } else { 1 }], "at {time}");
        assert_eq!(held(&mut a, trader), None, "its hand is empty");
    }
}

/// `home` with `restriction_type` `random_movement`: a trader does not stroll
/// farther than 16 blocks from where it appeared.
/// `behavior.move_towards_home_restriction`: one that is farther off walks back.
#[test]
fn a_trader_stays_around_the_place_it_came_to() {
    let mut a = plain(7, GameMode::Creative, DAY);
    a.move_player(FAR);
    let trader = a.adult(TRADER, GROUND);
    a.world().get_mut::<Position>(trader).unwrap().0 = GROUND + DVec3::X * 14.0;
    for _ in 0..2_000 {
        a.ticks(1);
        let way = a.feet(trader).distance(GROUND);
        assert!(way < 17.5, "it strolled {way} blocks from home");
    }
    without::<RandomStrollGoal>(&mut a, trader);
    a.world().get_mut::<Position>(trader).unwrap().0 = GROUND + DVec3::X * 26.0;
    wait(&mut a, 900, "it walks back", |a| {
        a.feet(trader).distance(GROUND) < 17.0
    });
}

/// `behavior.panic`: a hurt that comes from nobody sends it running.
#[test]
fn a_hurt_trader_runs() {
    let mut a = plain(8, GameMode::Creative, DAY);
    a.move_player(FAR);
    let trader = a.adult(TRADER, GROUND);
    without::<RandomStrollGoal>(&mut a, trader);
    a.ticks(5);
    let start = a.feet(trader);
    hurt_mob(a.world(), trader, hit(1.0, ActorDamageCause::Magic, None));
    let (mut panicked, mut ran) = (false, 0.0f64);
    for _ in 0..60 {
        a.ticks(1);
        panicked |= a.world().get::<MobBrain>(trader).unwrap().is_panicking();
        ran = ran.max(a.feet(trader).distance(start));
    }
    assert!(panicked && ran > 1.0, "it ran {ran}");
}

/// `damage_sensor`, `angry` with `broadcast_targets`, and the llamas'
/// `on_friendly_anger`: a player who hurts the trader has the llamas it leads
/// against them, not one that was let go.
#[test]
fn a_traders_llamas_defend_it() {
    let mut a = plain(4, GameMode::Survival, DAY);
    let player = tough_player(&mut a);
    a.move_player(GROUND + DVec3::X * 6.0);
    let (trader, llamas) = caravan(&mut a);
    release(a.world(), llamas[0], Some(player));
    let blow = hit(1.0, ActorDamageCause::EntityAttack, Some(player));
    hurt_mob(a.world(), trader, blow);
    a.ticks(5);
    assert_eq!(target(&mut a, llamas[1]), Some(player));
    let spits = |a: &mut Arena, llama| a.world().get::<RangedAttackGoal>(llama).is_some();
    assert!(spits(&mut a, llamas[1]));
    assert_eq!(target(&mut a, llamas[0]), None);
    assert!(!spits(&mut a, llamas[0]));
}

/// What viewers see in `mob`'s main hand.
fn shown(a: &mut Arena, mob: Entity) -> ItemStack {
    let equipment = a.world().get::<MobEquipment>(mob);
    equipment.map_or_else(ItemStack::empty, |equipment| {
        equipment.seen(GearSlot::Mainhand).clone()
    })
}

/// `behavior.trade_interest`: a trader or villager holds up what it sells for
/// the emerald a player within 6 blocks holds, one thing after the other (a new
/// fletcher has only one, its arrows or its flint), and puts it away when the emerald is gone. The mob never has the item: nothing to
/// drop, and nothing in its record.
#[test]
fn a_trader_shows_what_an_emerald_buys() {
    const EMERALD: &str = "minecraft:emerald";
    for villagers in [false, true] {
        let mut a = plain(5, GameMode::Survival, DAY);
        let trader = if villagers {
            villager(&mut a, "minecraft:become_fletcher", GROUND)
        } else {
            a.adult(TRADER, GROUND)
        };
        without::<RandomStrollGoal>(&mut a, trader);
        a.move_player(GROUND + DVec3::X * 4.0);
        a.hold("minecraft:dirt", 1);
        a.ticks(100);
        assert!(shown(&mut a, trader).is_empty(), "nobody buys dirt");

        a.hold(EMERALD, 1);
        let mut seen: Vec<String> = Vec::new();
        for _ in 0..200 {
            a.ticks(1);
            let item = shown(&mut a, trader);
            if !item.is_empty() && !seen.iter().any(|known| known == item.item_id()) {
                seen.push(item.item_id().to_owned());
            }
        }
        let least = if villagers { 1 } else { 2 };
        assert!(seen.len() >= least, "one after the other: {seen:?}");
        let trades = a.world().get::<Trades>(trader).unwrap();
        for item in &seen {
            let sells = trades.offers.iter().any(|offer| {
                let costs = [Some(&offer.wants), offer.also.as_ref()];
                offer.tier == 0
                    && offer.gives.item_id() == item
                    && costs
                        .into_iter()
                        .flatten()
                        .any(|cost| cost.item.item_id() == EMERALD)
            });
            assert!(sells, "{item} is not for sale");
        }
        assert_eq!(held(&mut a, trader), None, "it is only shown");

        let record = encode_for_tests(a.world(), trader);
        a.world().despawn(trader);
        let trader = restore_mob(a.world(), &record).unwrap();
        without::<RandomStrollGoal>(&mut a, trader);
        assert_eq!(held(&mut a, trader), None, "nor is it saved");
        assert!(shown(&mut a, trader).is_empty());
        wait(&mut a, 60, "it shows something again", |a| {
            !shown(a, trader).is_empty()
        });
        a.hold("minecraft:dirt", 1);
        wait(&mut a, 30, "it puts the item away", |a| {
            shown(a, trader).is_empty()
        });
        // From farther away nobody is shown anything.
        a.hold(EMERALD, 1);
        a.move_player(GROUND + DVec3::X * 8.5);
        a.ticks(100);
        assert!(shown(&mut a, trader).is_empty());
    }
}

/// The traders in the world, by their feet.
fn traders(a: &mut Arena) -> Vec<DVec3> {
    let world = a.world();
    let mut mobs = world.query::<(&MobKind, &Position)>();
    let traders = mobs
        .iter(world)
        .filter(|(kind, _)| &*kind.0.identifier == TRADER);
    traders.map(|(_, feet)| feet.0).collect()
}

/// A villager that claims a bell so many blocks east of the player's place.
fn bell(a: &mut Arena, east: i32) -> IVec3 {
    let bell = GROUND.floor().as_ivec3() + IVec3::X * east;
    let mob = a.adult("minecraft:villager_v2", GROUND + DVec3::Z * 6.0);
    without::<RandomStrollGoal>(a, mob);
    let claims = Claims {
        bell: Some(bell),
        ..Claims::default()
    };
    a.world().entity_mut(mob).insert(claims);
    bell
}

/// Let the system run at the tick `now` of the world.
fn visits_at(a: &mut Arena, now: u64, visits: TraderVisits) -> TraderVisits {
    a.world().resource_mut::<TickCounter>().current = now;
    a.world().insert_resource(visits);
    a.world().run_system_once(send_traders).unwrap();
    *a.world().resource::<TraderVisits>()
}

/// The 171 looks of BDS 1.26.51: what is announced, what waits for a village with
/// villagers and a bell, what arrives beside the bell, and the record each leaves, which
/// is compared field by field but for three looks that are named. How often one is announced fits 25 percent for each day, 75 at most.
#[test]
fn a_trader_is_announced_and_arrives_as_on_bds() {
    fn usual() -> u64 {
        160
    }
    #[derive(serde::Deserialize)]
    struct Recording {
        looks: Vec<Look>,
    }
    #[derive(serde::Deserialize)]
    struct Look {
        days: u32,
        coming: u8,
        online: u8,
        /// The tick the look is due at.
        #[serde(default = "usual")]
        ahead: u64,
        #[serde(default)]
        near: String,
        traders: Vec<[f64; 3]>,
        after: After,
    }
    #[derive(serde::Deserialize)]
    struct After {
        #[serde(rename = "daysSinceLastWTSpawn")]
        days: u32,
        #[serde(rename = "isSpawningWT")]
        coming: u8,
        #[serde(rename = "nextWTSpawnCheckTick")]
        next: u64,
        #[serde(rename = "existingWT")]
        last: Option<i64>,
    }
    let recording: Recording = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/trader_visits.json"
    ))
    .unwrap();
    assert_eq!(recording.looks.len(), 171);
    // By days: looks nobody was there for, and how many announced one.
    let mut seen = std::collections::BTreeMap::<u32, [u32; 2]>::new();
    // The looks whose record, or all of which, is not compared.
    let (mut other_record, mut skipped) = (Vec::new(), Vec::new());
    let mut nobody = plain(6, GameMode::Survival, DAY);
    nobody.world().resource_mut::<GameRules>().do_mob_spawning = true;
    let player = nobody.player;
    nobody.world().despawn(player);
    for (index, look) in recording.looks.iter().enumerate() {
        let before = TraderVisits {
            next: look.ahead,
            days: look.days,
            coming: look.coming != 0,
            last: None,
        };
        let theirs = TraderVisits {
            next: look.after.next,
            days: look.after.days,
            coming: look.after.coming != 0,
            last: look.after.last,
        };
        // The look of the day, until chance has it as it went there.
        let day = |a: &mut Arena, from: TraderVisits, coming: bool| {
            let mut tries = (0..400).map(|_| visits_at(a, look.ahead, from));
            tries.find(|visits| visits.coming == coming)
        };
        if look.online == 0 {
            let ours = if before.coming {
                Some(visits_at(&mut nobody, look.ahead, before))
            } else {
                let row = seen.entry(look.days).or_default();
                row[0] += 1;
                row[1] += u32::from(theirs.coming);
                day(&mut nobody, before, theirs.coming)
            };
            assert_eq!(ours, Some(theirs), "{index}");
            continue;
        }
        let mut a = plain(6, GameMode::Survival, DAY);
        a.world().resource_mut::<GameRules>().do_mob_spawning = true;
        a.move_player(GROUND);
        if look.traders.is_empty() {
            match look.near.as_str() {
                // A trader came to one of three such bells within half a minute: ours
                // comes to each.
                "far bell" => skipped.push(index),
                "village" => {
                    bell(&mut a, 6);
                    assert_eq!(day(&mut a, before, false), Some(theirs), "{index}");
                }
                // Nothing happens to it, though the time of a look goes by.
                near => {
                    assert_eq!(theirs, before, "{index} {near}");
                    for now in [20, 160, 400, 25_200] {
                        assert_eq!(visits_at(&mut a, now, before), before);
                    }
                }
            }
            assert!(traders(&mut a).is_empty());
            continue;
        }
        let bell = bell(&mut a, if look.near == "village" { 6 } else { 36 });
        let arrives = |a: &mut Arena, now: u64, visits: TraderVisits| {
            assert!(visits.coming && traders(a).is_empty(), "{index}");
            let after = visits_at(a, now, visits);
            let feet = traders(a);
            assert_eq!(feet.len(), 1, "{index}");
            let away = feet[0] - bell.as_dvec3() - DVec3::new(0.5, 0.0, 0.5);
            assert!((0.9..=4.1).contains(&away.length()), "{index}: {away}");
            after
        };
        let ours = if before.coming {
            let after = arrives(&mut a, 20, before);
            if theirs.next == before.next {
                Some(after)
            } else {
                // It was saved after the look of the day.
                day(&mut a, after, theirs.coming)
            }
        } else {
            let announced = day(&mut a, before, true).expect("one is announced");
            Some(arrives(&mut a, look.ahead + 20, announced))
        };
        let ours = ours.expect("a look can end so");
        assert!(ours.last.is_some() && theirs.last.is_some(), "{index}");
        // Every world has its own ids.
        let ours = TraderVisits {
            last: theirs.last,
            ..ours
        };
        if ours != theirs {
            other_record.push(index);
        }
    }
    // One was saved with no day, none coming and the next look at 24,438, with four
    // llamas: more than one visit, that ours does not have (`wanderer`, provisional).
    assert_eq!(other_record, [12]);
    assert_eq!(skipped, [11, 13]);
    assert_eq!(seen[&0][1], 0, "never in the first day");
    assert!(seen.keys().eq([0, 1, 2, 3, 4, 100].iter()));
    let mut a = plain(7, GameMode::Creative, DAY);
    a.world().resource_mut::<GameRules>().do_mob_spawning = true;
    for (days, [looks, announced]) in seen {
        let start = TraderVisits {
            days,
            ..TraderVisits::default()
        };
        let mut ours = 0.0;
        for _ in 0..4_000 {
            ours += f64::from(u8::from(visits_at(&mut a, 7, start).coming));
        }
        let share = ours / 4_000.0;
        assert!(
            (share - (0.25 * f64::from(days)).min(0.75)).abs() < 0.04,
            "{days}: {share}"
        );
        // Theirs lies within three deviations of that share.
        let looks = f64::from(looks);
        let off = (f64::from(announced) - looks * share).abs();
        assert!(
            off <= 3.0 * (looks * share * (1.0 - share)).sqrt() + 1e-9,
            "{days}"
        );
    }
}

/// `/mobevent` and `doMobSpawning` turn the visits off, and no second trader comes while
/// the first is here.
#[test]
fn a_trader_visits_unless_it_is_turned_off() {
    let on = MobEvents::default();
    let off = MobEvents {
        wandering_trader: false,
        ..on
    };
    let all_off = MobEvents {
        enabled: false,
        ..on
    };
    let waits = TraderVisits {
        next: 24_000,
        coming: true,
        ..TraderVisits::default()
    };
    for (events, spawning, comes) in [
        (on, true, true),
        (off, true, false),
        (all_off, true, false),
        (on, false, false),
    ] {
        let mut a = plain(6, GameMode::Survival, DAY);
        a.move_player(GROUND);
        bell(&mut a, 6);
        a.world().insert_resource(events);
        a.world().resource_mut::<GameRules>().do_mob_spawning = spawning;
        for _ in 0..3 {
            let after = visits_at(&mut a, 20, waits);
            assert_eq!(
                traders(&mut a).len(),
                usize::from(comes),
                "{events:?} {spawning}"
            );
            assert_eq!(after.coming, !comes || after.last.is_none());
        }
        let never = TraderVisits {
            days: 3,
            ..TraderVisits::default()
        };
        if !comes {
            assert!((0..50).all(|_| !visits_at(&mut a, 7, never).coming));
        }
    }
}

/// A new world looks at its first tick, though nobody is there, and saves the same as
/// BDS 1.26.51 then does: one day, and the next look 24,000 ticks later. What is saved
/// is read back, and nonsense is not.
#[test]
fn a_new_world_counts_its_first_day_as_bds_does() {
    let mut a = plain(10, GameMode::Creative, DAY);
    a.world().insert_resource(TraderVisits::default());
    a.world().resource_mut::<TickCounter>().current = 1;
    let player = a.player;
    a.world().despawn(player);
    a.world().run_system_once(send_traders).unwrap();
    let visits = *a.world().resource::<TraderVisits>();
    let record = visits.to_record();
    let bds = [
        &b"\x0a\0\0\x03\x14\0daysSinceLastWTSpawn\x01\0\0\0"[..],
        b"\x01\x0c\0isSpawningWT\0",
        b"\x04\x14\0nextWTSpawnCheckTick\xc1\x5d\0\0\0\0\0\0\0",
    ];
    assert_eq!(record, bds.concat());
    assert_eq!(TraderVisits::from_record(&record), Some(visits));
    let after_one = TraderVisits {
        last: Some(-8_589_934_583),
        ..visits
    };
    let four = after_one.to_record();
    assert_eq!(TraderVisits::from_record(&four), Some(after_one));
    assert_eq!(TraderVisits::from_record(&record[1..]), None);
    a.world().resource_mut::<TickCounter>().current = 24_000;
    a.world().run_system_once(send_traders).unwrap();
    assert_eq!(*a.world().resource::<TraderVisits>(), visits, "not yet");
}

/// `timer` with its `random_time_choices`: a trader stays for 40 or 60 minutes and
/// then leaves, once no player is near.
#[test]
fn a_trader_leaves_after_two_or_three_days() {
    let mut a = plain(9, GameMode::Creative, DAY);
    a.move_player(FAR);
    let mut spans = std::collections::BTreeSet::new();
    let mut last = None;
    for _ in 0..40 {
        if let Some(trader) = last {
            a.world().despawn(trader);
        }
        let trader = a.adult(TRADER, GROUND);
        spans.insert(a.world().get::<Timer>(trader).unwrap().span_ticks);
        last = Some(trader);
    }
    assert_eq!(spans.into_iter().collect::<Vec<_>>(), [48_000, 72_000]);
    let trader = last.unwrap();
    without::<RandomStrollGoal>(&mut a, trader);
    a.ticks(20);
    assert!(exists(&mut a, trader), "its time is not over");
    let now = a.world().resource::<TickCounter>().current;
    a.world().get_mut::<Timer>(trader).unwrap().deadline = now + 5;
    a.ticks(3);
    assert!(exists(&mut a, trader), "nor yet");
    a.ticks(8);
    assert!(!exists(&mut a, trader), "it left");
}
