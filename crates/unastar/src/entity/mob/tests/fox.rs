//! The fox: its native AddActor, its coats, sleeping and hiding, hunting,
//! what it carries in its mouth, picking berries, whom it trusts and its
//! voice, driven through the real tick and interaction paths.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::EnumsActorEvent;
use jolyne::valentine::{McpePacketData, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::game_rules::GameRuleValue;
use uuid::Uuid;

use super::facets::{Arena, SURFACE, block};
use super::hostile::{assert_add_actor_matches, native};
use super::pets::{flag, target, wait};
use super::rabbit::{adult_with_variant, breed, field, others, variant};
use crate::ecs::TickCounter;
use crate::entity::components::{
    DroppedItem, GameMode, Health, ItemEntityStack, PlayerState, PlayerUuid, Position,
};
use crate::entity::definition::DefinitionState;
use crate::entity::mob::components::raid_garden::GROWTH_STATE;
use crate::entity::mob::components::{
    AvoidMobTypeGoal, KnockbackPower, LookAroundAndSitGoal, MeleeAttackGoal, RandomStrollGoal,
};
use crate::entity::mob::gear::{GearSlot, MobEquipment, PendingEquip, mainhand};
use crate::entity::mob::life::trust;
use crate::entity::mob::*;
use crate::entity::player_life::hurt_player;
use crate::entity::spawn_item_drop;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::world_stack;
use crate::world::ecs::ChunkData;
use crate::world::rules::GameRules;
use crate::world::weather::WeatherLevels;

const FOX: &str = "minecraft:fox";
const CHICKEN: &str = "minecraft:chicken";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
/// Within the 32 blocks of [`GROUND`] beyond which a mob despawns by chance.
const FAR: DVec3 = DVec3::new(-20.5, SURFACE, -20.5);
const NOON: i64 = 6_000;
const PLAYER: Uuid = Uuid::from_u128(0x3333);

/// A field with the player in creative far from its middle.
fn quiet(seed: u64, build: impl Fn(IVec3) -> Option<u32>) -> Arena {
    let mut a = field(seed, GameMode::Creative, 2, build);
    a.move_player(FAR);
    a
}

/// A grown fox at `feet` with an empty mouth that neither strolls nor sits
/// about.
fn fox(a: &mut Arena, feet: DVec3) -> Entity {
    let fox = a.adult(FOX, feet);
    let world = a.world();
    world
        .entity_mut(fox)
        .remove::<(RandomStrollGoal, LookAroundAndSitGoal, MobEquipment)>();
    fox
}

/// Leaves over the blocks `x` from 6 to 14 and `z` from -4 to 4.
fn roof(pos: IVec3) -> Option<u32> {
    (pos.y == 67 && (6..=14).contains(&pos.x) && (-4..=4).contains(&pos.z))
        .then(|| block("minecraft:oak_leaves"))
}

fn under_roof(feet: DVec3) -> bool {
    (6.0..15.0).contains(&feet.x) && (-4.0..5.0).contains(&feet.z)
}

/// Every loaded chunk is `biome`.
pub(super) fn set_biome(a: &mut Arena, biome: &str) {
    let id = unastar_data::biomes::get(biome).unwrap().id;
    let world = a.world();
    for mut chunk in world.query::<&mut ChunkData>().iter_mut(world) {
        chunk.inner.set_biome(id);
    }
}

fn storm(a: &mut Arena) {
    set_biome(a, "minecraft:plains");
    let world = a.world();
    let now = world.resource::<TickCounter>().current;
    world.insert_resource(WeatherLevels::holding(now, 1.0, 1.0));
}

fn drop_item(a: &mut Arena, feet: DVec3, item: &str, count: u8) {
    let stack = world_stack(a.world(), item, count).expect(item);
    spawn_item_drop(a.world(), feet, stack, None);
}

fn mouth(a: &mut Arena, fox: Entity) -> Option<String> {
    mainhand(a.world(), fox).map(|stack| stack.item_id().to_owned())
}

/// Every `item` there is: on the ground, in the fox's mouth and on its way
/// there.
fn count(a: &mut Arena, fox: Entity, item: &str) -> u32 {
    let world = a.world();
    let mut found: Vec<crate::item::ItemStack> = world
        .query_filtered::<&ItemEntityStack, With<DroppedItem>>()
        .iter(world)
        .map(|stack| stack.0.clone())
        .collect();
    found.extend(mainhand(world, fox).cloned());
    found.extend(world.get::<PendingEquip>(fox).map(|item| item.0.clone()));
    found
        .iter()
        .filter(|stack| stack.item_id() == item)
        .map(|stack| u32::from(stack.count))
        .sum()
}

#[test]
fn spawned_fox_add_actor_matches_native_summon() {
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/fox.bin"
    ));
    let mut a = field(1, GameMode::Creative, 1, |_| None);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    let fox = adult_with_variant(&mut a, FOX, feet, 0);
    assert_add_actor_matches(a.world(), FOX, fox, &native);
}

/// `is_snow_covered` of the spawn event: red foxes in the taiga, arctic ones
/// in the snow, and a cub of two arctic foxes is arctic wherever it is born.
#[test]
fn a_foxs_coat_follows_its_biome_and_its_parents() {
    let mut a = quiet(2, |_| None);
    for (biome, coat) in [("minecraft:taiga", 0), ("minecraft:ice_plains", 1)] {
        set_biome(&mut a, biome);
        for _ in 0..20 {
            let fox = a.adult(FOX, GROUND);
            assert_eq!(variant(a.world(), fox), coat, "{biome}");
            a.world().despawn(fox);
        }
    }
    let parents = [a.adult(FOX, GROUND), a.adult(FOX, GROUND)];
    set_biome(&mut a, "minecraft:taiga");
    let cub = breed(&mut a, parents);
    assert_eq!(variant(a.world(), cub), 1);
}

/// `behavior.nap` and `find_cover`: by day a fox walks from the open under
/// the leaves and sleeps there. A sneaking player beside it does not wake it,
/// one that stands up does; without cover it never sleeps.
#[test]
fn a_fox_sleeps_by_day_under_cover_until_someone_comes() {
    let mut a = quiet(3, roof);
    crate::world::clock::set_time(a.world(), NOON);
    let sleeper = fox(&mut a, GROUND);
    wait(&mut a, 3000, "a fox asleep", |a| {
        flag(a, sleeper, actor_flags::SLEEPING)
    });
    let bed = a.feet(sleeper);
    assert!(under_roof(bed), "asleep in the open at {bed}");
    let player = a.player;
    a.world().entity_mut(player).insert(PlayerState {
        sneaking: true,
        ..Default::default()
    });
    a.move_player(bed + DVec3::Z * 3.0);
    a.ticks(60);
    assert!(flag(&mut a, sleeper, actor_flags::SLEEPING));
    a.world().get_mut::<PlayerState>(player).unwrap().sneaking = false;
    wait(&mut a, 20, "awake", |a| {
        !flag(a, sleeper, actor_flags::SLEEPING)
    });

    let mut a = quiet(3, |_| None);
    crate::world::clock::set_time(a.world(), NOON);
    let fox = fox(&mut a, GROUND);
    for _ in 0..1000 {
        a.ticks(1);
        assert!(!flag(&mut a, fox, actor_flags::SLEEPING));
    }
}

/// A hurt wakes a sleeping fox, and at night it does not sleep at all.
#[test]
fn a_hurt_or_the_night_ends_a_foxs_nap() {
    let mut a = quiet(4, |pos| {
        (pos.y == 67).then(|| block("minecraft:oak_leaves"))
    });
    crate::world::clock::set_time(a.world(), NOON);
    let fox = fox(&mut a, GROUND);
    wait(&mut a, 600, "a fox asleep", |a| {
        flag(a, fox, actor_flags::SLEEPING)
    });
    combat::hurt_mob(a.world(), fox, hit(ActorDamageCause::Magic, None));
    a.ticks(1);
    assert!(!flag(&mut a, fox, actor_flags::SLEEPING));
    crate::world::clock::set_time(a.world(), 18_000);
    a.ticks(3);
    for _ in 0..400 {
        a.ticks(1);
        assert!(!flag(&mut a, fox, actor_flags::SLEEPING));
    }
}

fn hit(cause: ActorDamageCause, attacker: Option<Entity>) -> combat::Hit {
    combat::Hit {
        damage: 1.0,
        cause,
        attacker,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

/// `weather_at_position` and the thunderstorm group: also at night a fox
/// runs for cover from a thunderstorm.
#[test]
fn a_fox_hides_from_a_thunderstorm() {
    let mut a = quiet(5, roof);
    let fox = fox(&mut a, GROUND);
    a.ticks(200);
    assert!(!under_roof(a.feet(fox)), "nothing drives it there");
    storm(&mut a);
    wait(&mut a, 1500, "a fox under cover", |a| {
        under_roof(a.feet(fox))
    });
}

/// `stalk_and_pounce_on_target`: a fox creeps up on a chicken, stares, leaps
/// over three blocks high and bites it.
#[test]
fn a_fox_stalks_and_pounces_on_a_chicken() {
    let mut a = quiet(6, |_| None);
    let fox = fox(&mut a, GROUND);
    let chicken = a.adult(CHICKEN, GROUND + DVec3::X * 9.0);
    a.world().entity_mut(chicken).remove::<ai::MobBrain>();
    let (mut stalked, mut stared, mut highest) = (false, false, SURFACE);
    let mut bitten = false;
    for _ in 0..2000 {
        a.ticks(1);
        stalked |= flag(&mut a, fox, actor_flags::STALKING);
        stared |= flag(&mut a, fox, actor_flags::INTERESTED);
        highest = highest.max(a.feet(fox).y);
        let health = a.world().get::<Health>(chicken);
        bitten = health.is_none_or(|health| health.current < health.max);
        if bitten {
            break;
        }
    }
    assert!(bitten, "the chicken is unharmed");
    assert!(stalked && stared, "stalked {stalked}, stared {stared}");
    assert!(highest > SURFACE + 3.0, "leapt to {highest}");
    a.ticks(10);
    let health = a.world().get::<Health>(fox).unwrap();
    assert_eq!(health.current, health.max, "it lands unhurt");
}

/// Prey on ground a fox cannot get to costs it a search for a way every ten
/// ticks, not every tick.
#[test]
fn a_fox_rests_between_searches_for_prey_out_of_reach() {
    // The chicken's island: nothing under the three blocks around it.
    let mut a = quiet(6, |pos| {
        let off = (pos.x - 9).abs().max(pos.z.abs());
        (pos.y == 63 && (2..=4).contains(&off)).then(|| block("minecraft:air"))
    });
    let fox = fox(&mut a, GROUND);
    // Its melee goal searches too.
    a.world().entity_mut(fox).remove::<MeleeAttackGoal>();
    let chicken = a.adult(CHICKEN, GROUND + DVec3::X * 9.0);
    a.world().entity_mut(chicken).remove::<ai::MobBrain>();
    wait(&mut a, 400, "a fox after the chicken", |a| {
        target(a, fox) == Some(chicken)
    });
    let searches = |a: &mut Arena| a.world().get::<ai::MobBrain>(fox).unwrap().searches();
    let before = searches(&mut a);
    a.ticks(100);
    assert_eq!(target(&mut a, fox), Some(chicken));
    let made = searches(&mut a) - before;
    assert!((5..=20).contains(&made), "{made} searches in 100 ticks");
}

/// `stuck_blocks`: a fox whose prey got away lands head down in the snow and
/// is stuck for `stuck_time`; on grass it is not.
#[test]
fn a_fox_that_misses_is_stuck_in_the_snow() {
    for snow in [true, false] {
        let mut a = quiet(7, |pos| {
            (snow && pos.y == 64).then(|| block("minecraft:snow_layer"))
        });
        let fox = fox(&mut a, GROUND);
        a.world().entity_mut(fox).remove::<MeleeAttackGoal>();
        let chicken = a.adult(CHICKEN, GROUND + DVec3::X * 4.0);
        a.world().entity_mut(chicken).remove::<ai::MobBrain>();
        wait(&mut a, 2000, "a leap", |a| a.feet(fox).y > SURFACE + 1.0);
        a.world().get_mut::<Position>(chicken).unwrap().0 = GROUND + DVec3::new(4.0, 0.0, 9.0);
        let mut stuck = 0;
        for _ in 0..100 {
            a.ticks(1);
            stuck += u32::from(flag(&mut a, fox, actor_flags::STUNNED));
        }
        if snow {
            assert!((39..=41).contains(&stuck), "stuck for {stuck} ticks");
        } else {
            assert_eq!(stuck, 0);
        }
    }
}

/// `pickup_items`, `equip_item`, `shareables` and `eat_carried_item`: a fox
/// takes one item, gives it up for food, and eats that after half a minute.
/// Until then nothing is lost or doubled.
#[test]
fn a_fox_carries_one_item_and_prefers_food() {
    let mut a = quiet(8, |_| None);
    let fox = fox(&mut a, GROUND);
    let (emerald, apple) = ("minecraft:emerald", "minecraft:apple");
    drop_item(&mut a, GROUND + DVec3::X, emerald, 2);
    wait(&mut a, 600, "an emerald", |a| {
        assert_eq!(count(a, fox, emerald), 2);
        mouth(a, fox).as_deref() == Some(emerald)
    });
    assert_eq!(mainhand(a.world(), fox).unwrap().count, 1);
    drop_item(&mut a, GROUND + DVec3::Z, apple, 3);
    wait(&mut a, 600, "an apple", |a| {
        assert_eq!((count(a, fox, emerald), count(a, fox, apple)), (2, 3));
        mouth(a, fox).as_deref() == Some(apple)
    });
    let mut carried = 0;
    while mouth(&mut a, fox).as_deref() == Some(apple) {
        assert_eq!(
            (count(&mut a, fox, emerald), count(&mut a, fox, apple)),
            (2, 3)
        );
        a.ticks(1);
        carried += 1;
        assert!(carried < 1000, "never eaten");
    }
    // Every fox of BDS 1.26.71 had its food for 70 ticks.
    assert!((69..=71).contains(&carried), "eaten after {carried} ticks");
    assert_eq!(
        (count(&mut a, fox, emerald), count(&mut a, fox, apple)),
        (2, 2)
    );
}

/// `eat_carried_item` as nine foxes of BDS 1.26.71 did it: `EATING` 28 ticks
/// after they got an apple, its crumbs in the tick after and every fifth, nine
/// times in all, gone after 70, and no sound of it.
#[test]
fn a_fox_eats_its_apple_as_on_bds() {
    let mut a = quiet(15, |_| None);
    let fox = fox(&mut a, GROUND);
    a.ticks(2);
    a.move_player(GROUND + DVec3::X * 14.0);
    a.ticks(1);
    a.packets();
    let apple = world_stack(a.world(), "minecraft:apple", 1).unwrap();
    let mut gear = MobEquipment::default();
    gear.set(GearSlot::Mainhand, apple, true);
    a.world().entity_mut(fox).insert(gear);
    let (mut eats, mut crumbs, mut gone) = (Vec::new(), Vec::new(), None);
    for tick in 0..80 {
        a.ticks(1);
        if flag(&mut a, fox, actor_flags::EATING) {
            eats.push(tick);
        }
        for packet in a.packets() {
            match packet {
                McpePacketData::ActorEventPacket(sent)
                    if sent.event_id == EnumsActorEvent::Feed =>
                {
                    crumbs.push(tick);
                }
                McpePacketData::LevelSoundEventPacket(sound) => {
                    assert_ne!(&*sound.sound_event, "eat");
                }
                _ => {}
            }
        }
        if gone.is_none() && mouth(&mut a, fox).is_none() {
            gone = Some(tick);
        }
    }
    let start = eats[0];
    assert!((27..=29).contains(&start), "it eats from tick {start}");
    let wanted: Vec<i32> = (0..9).map(|n| start + 1 + 5 * n).collect();
    assert_eq!(crumbs, wanted);
    assert_eq!(gone, Some(start + 42));
    assert!(eats.len() <= 43, "{} ticks", eats.len());
}

/// `nap`: a fox that comes to be under a roof by day sleeps at once and keeps
/// the food in its mouth while it does (18 of BDS's, 1,100 ticks long).
#[test]
fn a_sleeping_fox_does_not_eat() {
    let mut a = quiet(16, |pos| (pos.y == 68).then(|| block("minecraft:stone")));
    crate::world::clock::set_time(a.world(), NOON);
    let fox = fox(&mut a, GROUND);
    let apple = world_stack(a.world(), "minecraft:apple", 1).unwrap();
    let mut gear = MobEquipment::default();
    gear.set(GearSlot::Mainhand, apple, true);
    a.world().entity_mut(fox).insert(gear);
    wait(&mut a, 5, "it sleeps", |a| {
        flag(a, fox, actor_flags::SLEEPING)
    });
    a.ticks(300);
    assert!(flag(&mut a, fox, actor_flags::SLEEPING));
    assert_eq!(mouth(&mut a, fox).as_deref(), Some("minecraft:apple"));
}

/// What a fox eats does to it what it does to a player (BDS 1.26.71): a golden
/// apple gives its effects, a chorus fruit takes it elsewhere.
#[test]
fn food_acts_on_the_fox_that_eats_it() {
    for item in ["minecraft:golden_apple", "minecraft:chorus_fruit"] {
        let mut a = quiet(14, |_| None);
        let fox = fox(&mut a, GROUND);
        let stack = world_stack(a.world(), item, 1).unwrap();
        let mut gear = MobEquipment::default();
        gear.set(GearSlot::Mainhand, stack, true);
        a.world().entity_mut(fox).insert(gear);
        let mut before = a.feet(fox);
        let mut jumped = false;
        for _ in 0..75 {
            a.ticks(1);
            let feet = a.feet(fox);
            jumped |= feet.distance(before) > 1.0;
            before = feet;
        }
        assert_eq!(mouth(&mut a, fox), None, "{item}");
        let effects = a.world().get::<crate::entity::components::Effects>(fox);
        let regeneration = crate::entity::components::EffectType::REGENERATION;
        let healed = effects.is_some_and(|effects| effects.active.contains_key(&regeneration));
        assert_eq!(healed, item == "minecraft:golden_apple");
        assert_eq!(jumped, item == "minecraft:chorus_fruit");
    }
}

/// Eating stew leaves the bowl, and what a dying fox carries drops once.
#[test]
fn a_fox_keeps_the_bowl_and_drops_what_it_carries_when_it_dies() {
    let mut a = quiet(9, |_| None);
    let fox = fox(&mut a, GROUND);
    let stew = world_stack(a.world(), "minecraft:mushroom_stew", 1).unwrap();
    let mut gear = MobEquipment::default();
    gear.set(GearSlot::Mainhand, stew, true);
    a.world().entity_mut(fox).insert(gear);
    let bowl = "minecraft:bowl";
    wait(&mut a, 700, "a bowl", |a| {
        mouth(a, fox).as_deref() == Some(bowl)
    });
    let world = a.world();
    world.get_mut::<Health>(fox).unwrap().current = 1.0;
    combat::hurt_mob(world, fox, hit(ActorDamageCause::Magic, None));
    a.ticks(30);
    assert!(a.world().get_entity(fox).is_err());
    assert_eq!(a.take_drops(), [(bowl.to_owned(), 1)]);
}

/// `raid_garden` and the `damage_sensor`'s `is_block`: a fox walks into a
/// ripe sweet berry bush unharmed and picks it: the berries drop, it takes one
/// in its mouth, and the bush is back at its first stage.
#[test]
fn a_fox_picks_sweet_berries_unharmed() {
    let spot = IVec3::new(5, 64, 0);
    let bush = BlockRegistry::vanilla()
        .get_by_name("minecraft:sweet_berry_bush")
        .unwrap();
    let ripe = bush
        .with_state_value(bush.default_state_id, GROWTH_STATE, StateValue::Int(3))
        .unwrap();
    let mut a = quiet(10, move |pos| (pos == spot).then_some(ripe));
    a.world()
        .resource_mut::<GameRules>()
        .set_value("randomtickspeed", GameRuleValue::Int(0))
        .expect("a BDS rule");
    let fox = fox(&mut a, GROUND);
    super::rabbit::looks_near(&mut a, fox);
    let berries = "minecraft:sweet_berries";
    wait(&mut a, 1500, "berries", |a| {
        mouth(a, fox).as_deref() == Some(berries)
    });
    let state = a.world().block_at(spot).unwrap();
    assert_eq!(
        bush.state_value(state, GROWTH_STATE),
        Some(StateValue::Int(1))
    );
    // A ripe bush drops two or three.
    let picked = count(&mut a, fox, berries);
    assert!((2..=3).contains(&picked), "{picked} berries");
    // It stays in the thorns for a while.
    a.ticks(60);
    let health = a.world().get::<Health>(fox).unwrap();
    assert_eq!(health.current, health.max);
}

/// `behavior.avoid_mob_type`: a fox runs from a player who comes within ten
/// blocks, not from one who sneaks.
#[test]
fn a_fox_runs_from_players_who_do_not_sneak() {
    for sneaking in [true, false] {
        let mut a = quiet(16, |_| None);
        let fox = fox(&mut a, GROUND);
        a.ticks(5);
        let player = a.player;
        a.world().entity_mut(player).insert(PlayerState {
            sneaking,
            ..Default::default()
        });
        let place = GROUND + DVec3::X * 5.0;
        a.move_player(place);
        let mut fled = 0.0f64;
        for _ in 0..200 {
            a.ticks(1);
            fled = fled.max(a.feet(fox).distance(place));
        }
        if sneaking {
            assert!(fled < 5.5, "it ran {fled} blocks from a sneaking player");
        } else {
            assert!(fled > 9.0, "it got only {fled} blocks away");
        }
    }
}

#[test]
fn a_fox_leaves_berries_alone_without_mob_griefing() {
    let spot = IVec3::new(5, 64, 0);
    let vines = block("minecraft:cave_vines_body_with_berries");
    let mut a = quiet(11, move |pos| (pos == spot).then_some(vines));
    a.world().resource_mut::<GameRules>().mob_griefing = false;
    let fox = fox(&mut a, GROUND);
    a.ticks(800);
    assert_eq!(a.world().block_at(spot), Some(vines));
    assert_eq!(mouth(&mut a, fox), None);
}

/// Two foxes the player fed, and their cub.
fn family(a: &mut Arena) -> ([Entity; 2], Entity) {
    let player = a.player;
    a.world()
        .entity_mut(player)
        .insert((PlayerUuid(PLAYER), Health::new(10_000.0)));
    let parents = [fox(a, GROUND), fox(a, GROUND + DVec3::X * 2.0)];
    a.move_player(GROUND + DVec3::new(1.0, 0.0, 2.0));
    for parent in parents {
        a.world().entity_mut(parent).remove::<AvoidMobTypeGoal>();
        a.hold("minecraft:sweet_berries", 1);
        a.interact(parent);
    }
    let mut born = Vec::new();
    for _ in 0..590 {
        a.ticks(1);
        born = others(a, &parents);
        if !born.is_empty() {
            break;
        }
    }
    assert_eq!(born.len(), 1, "one cub");
    (parents, born[0])
}

/// `trust` and `defend_trusted_target`: the cub trusts who fed its parents,
/// also after a reload, and goes for what hurts them. Its parents do neither.
#[test]
fn a_bred_fox_defends_the_player_who_fed_its_parents() {
    let mut a = quiet(12, |_| None);
    let (parents, cub) = family(&mut a);
    let player = a.player;
    for parent in parents {
        assert!(!trust::trusts(a.world(), parent, player));
    }
    assert!(trust::trusts(a.world(), cub, player));

    let world = a.world();
    let record = persistence::encode_for_tests(world, cub);
    world.despawn(cub);
    let cub = persistence::restore_mob(world, &record).unwrap();
    assert!(trust::trusts(a.world(), cub, player));

    a.move_player(GROUND + DVec3::Z * 6.0);
    a.ticks(5);
    let attacker = a.adult("minecraft:husk", GROUND + DVec3::Z * 9.0);
    a.world().entity_mut(attacker).remove::<ai::MobBrain>();
    let bite = hit(ActorDamageCause::EntityAttack, Some(attacker));
    a.world().entity_mut(player).insert(GameMode::Survival);
    assert!(hurt_player(a.world(), player, &bite) > 0.0);
    wait(&mut a, 20, "a defender", |a| {
        target(a, cub) == Some(attacker)
    });
    a.ticks(2);
    assert!(worn(&mut a, cub, "minecraft:defending_fox"));
    wait(&mut a, 400, "a bite", |a| {
        let health = a.world().get::<Health>(attacker).unwrap();
        health.current < health.max
    });
    for parent in parents {
        assert_eq!(target(&mut a, parent), None);
    }
    // With its target gone it is docile again.
    a.world().despawn(attacker);
    wait(&mut a, 20, "a docile fox", |a| {
        worn(a, cub, "minecraft:docile_fox")
    });
}

/// A fox never turns on a player it trusts, whatever that player did, and a
/// BDS record's trusted players are kept.
#[test]
fn a_fox_spares_whom_it_trusts_and_keeps_bds_trust() {
    let mut a = quiet(13, |_| None);
    let (_, cub) = family(&mut a);
    let player = a.player;
    a.move_player(GROUND);
    a.world().entity_mut(player).insert(GameMode::Survival);
    let own = hit(ActorDamageCause::EntityAttack, Some(player));
    hurt_player(a.world(), player, &own);
    a.ticks(20);
    assert_eq!(target(&mut a, cub), None);

    a.world().entity_mut(cub).insert(trust::Trusted {
        players: Vec::new(),
        native_ids: vec![-4_294_967_295, 7],
    });
    let world = a.world();
    let record = persistence::encode_for_tests(world, cub);
    world.despawn(cub);
    let cub = persistence::restore_mob(world, &record).unwrap();
    let trusted = world.get::<trust::Trusted>(cub).unwrap();
    assert_eq!(trusted.native_ids, [-4_294_967_295, 7]);
    assert!(!trust::trusts(world, cub, player));
}

/// Whether `mob` wears the component group.
fn worn(a: &mut Arena, mob: Entity, group: &str) -> bool {
    let state = a.world().get::<DefinitionState>(mob).unwrap();
    state
        .group_history()
        .any(|(name, added)| added && name == group)
}

/// The fox's last scheduled voice.
fn voice(a: &mut Arena, fox: Entity) -> Option<String> {
    let state = a.world().get::<DefinitionState>(fox).unwrap();
    state
        .group_history()
        .filter(|(name, added)| *added && name.starts_with("minecraft:fox_ambient"))
        .last()
        .map(|(name, _)| name.to_owned())
}

/// `scheduler`: a fox screeches at night while no player is within 16
/// blocks and is itself again when one comes, and snores asleep.
#[test]
fn a_foxs_voice_follows_its_schedule() {
    let mut a = quiet(14, |pos| {
        (pos.y == 67).then(|| block("minecraft:oak_leaves"))
    });
    let fox = fox(&mut a, GROUND);
    a.world().entity_mut(fox).remove::<AvoidMobTypeGoal>();
    a.ticks(15);
    assert_eq!(
        voice(&mut a, fox).as_deref(),
        Some("minecraft:fox_ambient_night")
    );
    a.move_player(GROUND + DVec3::X * 13.0);
    a.ticks(15);
    assert_eq!(
        voice(&mut a, fox).as_deref(),
        Some("minecraft:fox_ambient_normal")
    );
    a.move_player(FAR);
    crate::world::clock::set_time(a.world(), NOON);
    wait(&mut a, 600, "a snoring fox", |a| {
        voice(a, fox).as_deref() == Some("minecraft:fox_ambient_sleep")
    });
    assert!(flag(&mut a, fox, actor_flags::SLEEPING));
}

/// `random_look_around_and_sit`: a fox with nothing to do sits for two to
/// five looks of 80 to 100 ticks.
#[test]
fn an_idle_fox_sits_and_looks_around() {
    let mut a = quiet(15, |_| None);
    let fox = a.adult(FOX, GROUND);
    let mut goal = a.world().get_mut::<LookAroundAndSitGoal>(fox).unwrap();
    goal.probability = 1.0;
    wait(&mut a, 100, "a sitting fox", |a| {
        flag(a, fox, actor_flags::SITTING)
    });
    a.world()
        .get_mut::<LookAroundAndSitGoal>(fox)
        .unwrap()
        .probability = 0.0;
    let mut sat = 0;
    while flag(&mut a, fox, actor_flags::SITTING) {
        a.ticks(1);
        sat += 1;
        assert!(sat < 600, "it never gets up");
    }
    assert!((160..=505).contains(&sat), "sat for {sat} ticks");
}
