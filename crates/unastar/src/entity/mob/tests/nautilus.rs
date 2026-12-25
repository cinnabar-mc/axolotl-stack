//! The nautilus and the zombie nautilus: their summons against the BDS 1.26.51
//! captures, then taming, food, saddle and armour, the ride through the water,
//! the dash, the charge at whoever hurt them, and the drowned that rides one,
//! through the real interactions, inputs and ticks.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::EnumsPlayerAuthInputPacketPayloadInputData;
use jolyne::valentine::{PlayerAuthInputPacket, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;
use uuid::Uuid;

use super::aquatic::with_groups;
use super::facets::{Arena, SURFACE, block};
use super::hostile::{assert_add_actor_matches, native};
use super::rabbit::{breed, field, others};
use crate::entity::components::{
    EffectType, Effects, GameMode, Health, MainInventory, PlayerInput, PlayerUuid, Position,
    Rotation, Velocity,
};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::components::swim::{RandomSwimGoal, SwimIdleGoal, SwimWanderGoal};
use crate::entity::mob::components::{
    AquaticChargeGoal, DashConfig, FreeCameraControlled, Home, HomeRange, KnockbackPower,
    MountPathingGoal, NearestAttackableTargetGoal, Pushable, RideableConfig, TameableConfig,
    TemptGoal,
};
use crate::entity::mob::events::is_family;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::mounts::steer::{DriverInput, DriverInputs};
use crate::entity::mob::mounts::storage::{BODY_SLOT, equip};
use crate::entity::mob::state::{Dead, InLove};
use crate::entity::mob::*;
use crate::entity::player_life::breath::PlayerBreath;
use crate::entity::riding::{Boarding, Leave, dismount, mount, mount_of, riders_of};
use crate::entity::xp_orb::XpOrb;
use crate::server::game::world_stack;

const NAUTILUS: &str = "minecraft:nautilus";
const ZOMBIE: &str = "minecraft:zombie_nautilus";
const WILD: [&str; 2] = [
    "minecraft:nautilus<minecraft:spawn_wild_adult>",
    "minecraft:zombie_nautilus<minecraft:spawn_wild>",
];
const TAME: [&str; 2] = [
    "minecraft:nautilus<minecraft:spawn_tame_adult>",
    "minecraft:zombie_nautilus<minecraft:spawn_tame>",
];
const SADDLE: &str = "minecraft:saddle";
const ARMOUR: &str = "minecraft:diamond_nautilus_armor";
const WATER_BUCKET: &str = "minecraft:water_bucket";
/// In the middle of [`sea`], six blocks above its floor.
const DEEP: DVec3 = DVec3::new(0.5, 70.0, 0.5);
const NOON: i64 = 6_000;

/// Water from the floor at y 64 up to 78, where nothing spawns by itself, and
/// a player with a lot of health in it.
fn sea(seed: u64, mode: GameMode) -> Arena {
    let water = block("minecraft:water");
    let mut a = field(seed, mode, 2, move |pos| {
        (64..=77).contains(&pos.y).then_some(water)
    });
    let player = a.player;
    a.world()
        .entity_mut(player)
        .insert((PlayerUuid(Uuid::from_u128(7)), Health::new(10_000.0)));
    a.move_player(DEEP + DVec3::X * 3.0);
    a
}

/// `reference` (`actor<event>`) at `feet`, without the goals that move it about
/// by itself.
fn calm(a: &mut Arena, reference: &str, feet: DVec3) -> Entity {
    let world = a.world();
    let parsed: ActorReference = reference.parse().unwrap();
    let mob = spawn_mob_as(world, &parsed, feet, 0.0, SpawnCause::Spawned)
        .unwrap_or_else(|error| panic!("{reference}: {error}"));
    apply_pending_definitions(world);
    world
        .entity_mut(mob)
        .remove::<(RandomSwimGoal, SwimWanderGoal, SwimIdleGoal)>();
    mob
}

fn flag(a: &mut Arena, mob: Entity, index: u32) -> bool {
    let flags = a.world().get::<ActorFlags>(mob).unwrap();
    flags.get(index).unwrap()
}

fn has<T: Component>(a: &mut Arena, mob: Entity) -> bool {
    a.world().get::<T>(mob).is_some()
}

fn held(a: &mut Arena) -> (String, u8) {
    let player = a.player;
    let inventory = a.world().get::<MainInventory>(player).unwrap();
    let stack = inventory.0.item(0).cloned().unwrap_or_default();
    (stack.item_id().to_owned(), stack.count)
}

/// The player beside `mob` uses one `item` on it.
fn feed(a: &mut Arena, mob: Entity, item: &str) {
    let beside = a.feet(mob) + DVec3::X * 2.0;
    a.move_player(beside);
    a.hold(item, 1);
    a.interact(mob);
}

fn hit(damage: f32, attacker: Option<Entity>) -> combat::Hit {
    combat::Hit {
        damage,
        cause: ActorDamageCause::EntityAttack,
        attacker,
        by_player: attacker.is_some(),
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

/// The player's client holds these keys (left, ahead) for `ticks` ticks.
fn drive(a: &mut Arena, (left, ahead): (f32, f32), jump: bool, ticks: u64) {
    let player = a.player;
    for _ in 0..ticks {
        let world = a.world();
        world.entity_mut(player).insert(PlayerInput {
            move_x: left,
            move_z: ahead,
            ..Default::default()
        });
        let mut packet = PlayerAuthInputPacket::default();
        if jump {
            packet
                .input_data
                .push(EnumsPlayerAuthInputPacketPayloadInputData::Jumpdown);
        }
        // Where the client says it is does not matter.
        packet.position.x = 4_000.0;
        let input = DriverInput::of(&packet);
        world.resource_mut::<DriverInputs>().0.push((player, input));
        a.ticks(1);
    }
}

/// The player looks along +z, `pitch` degrees down.
fn look(a: &mut Arena, pitch: f32) {
    let player = a.player;
    a.world()
        .entity_mut(player)
        .insert(Rotation::new(0.0, pitch));
}

/// A tame, saddled mount at `feet` with the player on it, looking along +z.
fn ridden(a: &mut Arena, reference: &str, feet: DVec3) -> Entity {
    let mob = calm(a, reference, feet);
    let world = a.world();
    let saddle = world_stack(world, SADDLE, 1).unwrap();
    assert!(equip(world, mob, 0, saddle));
    a.ticks(2);
    let player = a.player;
    mount(a.world(), player, mob, Boarding::Asked).unwrap();
    look(a, 0.0);
    a.ticks(2);
    mob
}

/// The spawned mob's `AddActor` equals the native summon's, for the spawns the
/// captures happened to draw: a wild grown nautilus.
#[test]
fn nautilus_add_actors_match_the_native_summons() {
    macro_rules! summon {
        ($name:literal) => {
            native(include_bytes!(concat!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/",
                $name,
                ".bin"
            )))
        };
    }
    let mut a = field(1, GameMode::Creative, 1, |_| None);
    let drawn: [(&str, &[&str], _); 2] = [
        (
            NAUTILUS,
            &[
                "minecraft:nautilus_adult",
                "minecraft:nautilus_wild_adult_calm",
                "minecraft:nautilus_ai_controlled",
                "minecraft:nautilus_leashable",
            ],
            summon!("nautilus"),
        ),
        (
            ZOMBIE,
            &[
                "minecraft:zombie_nautilus_wild",
                "minecraft:zombie_nautilus_wild_unmounted",
                "minecraft:zombie_nautilus_wild_calm",
                "minecraft:zombie_nautilus_leashable",
                "minecraft:zombie_nautilus_tameable",
                "minecraft:zombie_nautilus_ai_controlled",
            ],
            summon!("zombie_nautilus"),
        ),
    ];
    for (identifier, groups, native) in drawn {
        let mob = with_groups(&mut a, identifier, DVec3::new(0.5, SURFACE, 0.5), groups);
        assert_add_actor_matches(a.world(), identifier, mob, &native);
        a.world().despawn(mob);
    }
}

// ----- taming, food and young -----

/// `tameable` with a `result_item`, `set_home_position`: pufferfish buckets
/// leave the water bucket in the hand, whether they work or not, and in the end
/// the nautilus is tame, belongs to the player and is at home where it was
/// tamed. The rider's seat, saddle slot and healing food come with it.
#[test]
fn a_pufferfish_bucket_tames_a_nautilus_and_leaves_the_bucket() {
    for (seed, reference) in (2..).zip(WILD) {
        let mut a = sea(seed, GameMode::Survival);
        let mob = calm(&mut a, reference, DEEP);
        assert!(has::<TameableConfig>(&mut a, mob), "{reference}");
        a.world().get_mut::<Position>(mob).unwrap().0 = DEEP + DVec3::Z * 4.0;
        let mut there = DEEP;
        let tamed = (0..60).any(|_| {
            there = a.feet(mob);
            feed(&mut a, mob, "minecraft:pufferfish_bucket");
            assert_eq!(held(&mut a), (WATER_BUCKET.to_owned(), 1), "{reference}");
            a.ticks(2);
            flag(&mut a, mob, actor_flags::TAMED)
        });
        assert!(tamed, "{reference}: 60 buckets did not tame it");
        let world = a.world();
        let home = world.get::<Home>(mob).unwrap().0;
        assert!(
            home.distance(there) < 1.0,
            "{reference} is at home at {home}"
        );
        assert_eq!(world.get::<HomeRange>(mob).unwrap().radius, 32.0);
        assert!(world.get::<RideableConfig>(mob).is_some(), "{reference}");
        assert!(world.get::<MobInventory>(mob).is_some(), "{reference}");
        assert!(world.get::<TameableConfig>(mob).is_none(), "{reference}");
    }
}

/// `healable` with a `result_item`: a hurt tame one eats a cod out of its
/// bucket for 4 health and a cooked salmon for 12.
#[test]
fn food_heals_a_tame_nautilus() {
    for (seed, reference) in (4..).zip(TAME) {
        let mut a = sea(seed, GameMode::Survival);
        let mob = calm(&mut a, reference, DEEP);
        a.world().get_mut::<Health>(mob).unwrap().current = 2.0;
        feed(&mut a, mob, "minecraft:cod_bucket");
        assert_eq!(held(&mut a), (WATER_BUCKET.to_owned(), 1), "{reference}");
        assert_eq!(a.world().get::<Health>(mob).unwrap().current, 6.0);
        feed(&mut a, mob, "minecraft:cooked_salmon");
        assert_eq!(held(&mut a).1, 0, "{reference}");
        assert_eq!(a.world().get::<Health>(mob).unwrap().current, 15.0);
    }
}

/// `breedable`, `offspring`, `ageable`: two tame nautiluses at full health fall
/// in love over fish and have a tame baby, which a bucket of fish makes grow
/// faster. A wild one does not fall in love.
#[test]
fn tame_nautiluses_breed() {
    let mut a = sea(6, GameMode::Survival);
    let wild = calm(&mut a, WILD[0], DEEP + DVec3::Z * 6.0);
    feed(&mut a, wild, "minecraft:cod");
    assert!(!has::<InLove>(&mut a, wild));
    assert_eq!(held(&mut a).1, 1);
    a.world().despawn(wild);

    let parents = [DEEP, DEEP + DVec3::Z * 1.5].map(|feet| calm(&mut a, TAME[0], feet));
    for parent in parents {
        feed(&mut a, parent, "minecraft:salmon_bucket");
        assert!(has::<InLove>(&mut a, parent));
        assert_eq!(held(&mut a), (WATER_BUCKET.to_owned(), 1));
    }
    let baby = breed(&mut a, parents);
    a.ticks(1);
    assert!(flag(&mut a, baby, actor_flags::BABY));
    assert!(flag(&mut a, baby, actor_flags::TAMED));
    assert!(!has::<RideableConfig>(&mut a, baby));
    let grows = |a: &mut Arena| match a.world().get::<BabyAge>(baby) {
        Some(BabyAge::Growing { grow_tick }) => *grow_tick,
        other => panic!("{other:?}"),
    };
    let before = grows(&mut a);
    feed(&mut a, baby, "minecraft:cod_bucket");
    assert_eq!(held(&mut a), (WATER_BUCKET.to_owned(), 1));
    assert!(grows(&mut a) < before);
    // Grown, it can be ridden.
    a.world()
        .entity_mut(baby)
        .insert(BabyAge::Growing { grow_tick: 1 });
    a.ticks(3);
    assert!(!flag(&mut a, baby, actor_flags::BABY));
    assert!(has::<RideableConfig>(&mut a, baby));
}

/// `spawn_egg_interaction`: its egg used on a nautilus gives a baby. `leashable`
/// with `on_unleash`: where its lead comes off it is at home.
#[test]
fn a_nautilus_has_a_baby_from_its_egg_and_a_home_where_it_was_let_go() {
    let mut a = sea(42, GameMode::Survival);
    let mob = calm(&mut a, TAME[0], DEEP);
    feed(&mut a, mob, "minecraft:nautilus_spawn_egg");
    a.ticks(1);
    let born = others(&mut a, &[mob]);
    assert_eq!(born.len(), 1);
    assert!(flag(&mut a, born[0], actor_flags::BABY));
    for reference in TAME {
        let mob = calm(&mut a, reference, DEEP);
        let there = DEEP + DVec3::Z * 3.0;
        a.move_player(there + DVec3::X * 2.0);
        let player = a.player;
        let world = a.world();
        assert!(leash::attach(world, mob, player), "{reference}");
        world.get_mut::<Position>(mob).unwrap().0 = there;
        leash::release(world, mob, Some(player));
        assert_eq!(world.get::<Home>(mob), Some(&Home(there)), "{reference}");
        world.despawn(mob);
    }
}

/// `behavior.tempt` with `on_tempt_end`: it comes for its food, and where it
/// loses interest is its new home.
#[test]
fn a_nautilus_is_at_home_where_its_food_led_it() {
    for (seed, reference) in (7..).zip(TAME) {
        let mut a = sea(seed, GameMode::Survival);
        let mob = calm(&mut a, reference, DEEP);
        assert_eq!(a.world().get::<Home>(mob), Some(&Home(DEEP)));
        assert!(has::<TemptGoal>(&mut a, mob));
        a.move_player(DEEP + DVec3::X * 8.0);
        a.hold("minecraft:cod", 1);
        let came = (0..600).any(|_| {
            a.ticks(1);
            a.feet(mob).x > 4.0
        });
        assert!(came, "{reference} is at {}", a.feet(mob));
        a.hold("minecraft:stick", 1);
        a.ticks(3);
        let home = a.world().get::<Home>(mob).unwrap().0;
        assert!(home.x > 3.5, "{reference} is at home at {home}");
    }
}

// ----- gear -----

/// `equippable`, `interact`, `inventory`: saddle and armour from the hand, off
/// again with shears; the saddle brings the free camera under water.
#[test]
fn a_nautilus_wears_a_saddle_and_armour() {
    for (seed, reference) in (9..).zip(TAME) {
        let mut a = sea(seed, GameMode::Survival);
        let mob = calm(&mut a, reference, DEEP);
        a.ticks(1);
        for item in [SADDLE, ARMOUR] {
            feed(&mut a, mob, item);
            assert_eq!(held(&mut a).1, 0, "{reference} did not take the {item}");
            a.ticks(2);
        }
        assert!(flag(&mut a, mob, actor_flags::SADDLED), "{reference}");
        assert!(has::<FreeCameraControlled>(&mut a, mob), "{reference}");
        let radius = a.world().get::<HomeRange>(mob).unwrap().radius;
        assert_eq!(radius, 16.0, "{reference}");
        for item in [SADDLE, ARMOUR] {
            feed(&mut a, mob, "minecraft:shears");
            a.ticks(2);
            let dropped = a.take_drops();
            assert_eq!(dropped.len(), 1, "{reference}: {dropped:?}");
            assert!(
                [SADDLE, ARMOUR].contains(&&*dropped[0].0),
                "{reference}: {item}"
            );
        }
        assert!(!flag(&mut a, mob, actor_flags::SADDLED), "{reference}");
        assert!(!has::<FreeCameraControlled>(&mut a, mob), "{reference}");
        assert!(!has::<DashConfig>(&mut a, mob), "{reference}");
    }
}

/// Nautilus armour takes its share of a blow, falls with the saddle when the
/// mob dies, and keeps a zombie nautilus from burning in the sun
/// (`burns_in_daylight`).
#[test]
fn nautilus_armour_protects() {
    let mut a = sea(11, GameMode::Creative);
    let mut lost = |armour: Option<&str>| {
        let mob = calm(&mut a, TAME[0], DEEP);
        let world = a.world();
        if let Some(armour) = armour {
            let armour = world_stack(world, armour, 1).unwrap();
            assert!(equip(world, mob, BODY_SLOT, armour));
        }
        let lost = combat::hurt_mob(world, mob, hit(10.0, None));
        world.despawn(mob);
        lost
    };
    assert_eq!(lost(None), 10.0);
    let (copper, diamond) = (
        lost(Some("minecraft:copper_nautilus_armor")),
        lost(Some(ARMOUR)),
    );
    assert!(diamond < copper && copper < 10.0, "{diamond} {copper}");

    let mob = calm(&mut a, TAME[1], DEEP);
    let world = a.world();
    for (slot, item) in [(0, SADDLE), (BODY_SLOT, ARMOUR)] {
        let stack = world_stack(world, item, 1).unwrap();
        assert!(equip(world, mob, slot, stack));
    }
    combat::hurt_mob(world, mob, hit(1_000.0, None));
    a.ticks(u64::from(constants::DEATH_TICKS) + 2);
    let drops = a.take_drops();
    for item in [SADDLE, ARMOUR] {
        let count: u32 = drops
            .iter()
            .filter(|(name, _)| name == item)
            .map(|(_, count)| count)
            .sum();
        assert_eq!(count, 1, "{item}: {drops:?}");
    }

    let mut a = field(12, GameMode::Creative, 1, |_| None);
    crate::world::clock::set_time(a.world(), NOON);
    for armoured in [false, true] {
        let mob = calm(&mut a, TAME[1], DVec3::new(0.5, SURFACE, 0.5));
        if armoured {
            let world = a.world();
            let armour = world_stack(world, ARMOUR, 1).unwrap();
            assert!(equip(world, mob, BODY_SLOT, armour));
        }
        a.ticks(6);
        let burns = combat::fire::is_burning(a.world(), mob);
        assert_eq!(burns, !armoured, "armoured {armoured}");
        a.world().despawn(mob);
    }
}

/// What a tame nautilus is and wears comes back from a save.
#[test]
fn a_saved_nautilus_comes_back_as_it_was() {
    let mut a = sea(13, GameMode::Creative);
    let mob = calm(&mut a, TAME[0], DEEP);
    let world = a.world();
    for (slot, item) in [(0, SADDLE), (BODY_SLOT, ARMOUR)] {
        let stack = world_stack(world, item, 1).unwrap();
        assert!(equip(world, mob, slot, stack));
    }
    a.ticks(2);
    let world = a.world();
    let home = Home(DVec3::new(3.5, 71.0, -2.5));
    world.entity_mut(mob).insert(home);
    let record = persistence::encode_for_tests(world, mob);
    world.despawn(mob);
    let mob = persistence::restore_mob(world, &record).unwrap();
    a.ticks(2);
    assert!(flag(&mut a, mob, actor_flags::TAMED));
    assert!(flag(&mut a, mob, actor_flags::SADDLED));
    let world = a.world();
    assert_eq!(world.get::<Home>(mob), Some(&home));
    let worn: Vec<&str> = world
        .get::<MobInventory>(mob)
        .unwrap()
        .slots()
        .iter()
        .take(2)
        .map(|stack| stack.item_id())
        .collect();
    assert_eq!(worn, [SADDLE, ARMOUR]);
}

// ----- the ride -----

/// `rideable`, `player_ride_tamed`, `free_camera_controlled`: under water the
/// mount goes where its rider looks, by its own speed, whatever position the
/// client reports; sideways at 0.7 of it and back at half. Nothing pulls it
/// down while no key is held.
#[test]
fn a_nautilus_goes_where_its_rider_looks() {
    for (seed, reference) in (14..).zip(TAME) {
        let mut a = sea(seed, GameMode::Survival);
        let mob = ridden(&mut a, reference, DEEP);
        assert!(flag(&mut a, mob, actor_flags::WASD_FREE_CAMERA_CONTROLLED));
        assert!(!flag(&mut a, mob, actor_flags::WASD_CONTROLLED));
        // 30 degrees up.
        look(&mut a, -30.0);
        let start = a.feet(mob);
        drive(&mut a, (0.0, 1.0), false, 40);
        let went = a.feet(mob) - start;
        // 0.055 x 0.98 a tick against a drag of a fifth is 0.27 blocks a tick.
        assert!((7.0..11.0).contains(&went.length()), "{reference}: {went}");
        assert!(
            (went.y / went.length() - 0.5).abs() < 0.02,
            "{reference}: {went}"
        );
        assert!(went.x.abs() < 0.01, "{reference}: {went}");

        look(&mut a, 0.0);
        drive(&mut a, (0.0, 0.0), false, 30);
        let rests = a.feet(mob);
        drive(&mut a, (0.0, 0.0), false, 40);
        assert!(a.feet(mob).distance(rests) < 0.05, "{reference} drifts");

        let mut leg = |keys: (f32, f32)| {
            let from = a.feet(mob);
            drive(&mut a, keys, false, 20);
            let went = a.feet(mob) - from;
            drive(&mut a, (0.0, 0.0), false, 30);
            went
        };
        let (ahead, left, back) = (leg((0.0, 1.0)), leg((1.0, 0.0)), leg((0.0, -1.0)));
        assert!((left.x / ahead.z - 0.7).abs() < 0.01, "{left} {ahead}");
        assert!((back.z / ahead.z + 0.5).abs() < 0.01, "{back} {ahead}");
        // Keys longer than one gain nothing.
        let cheat = leg((0.0, 50.0));
        assert!((cheat.z - ahead.z).abs() < 0.01, "{cheat} {ahead}");
    }
}

/// `dash_action` under water: letting go of the jump key throws the mount
/// ahead along its rider's view at 154 times its movement of 0.015, some 12
/// blocks far, once in 40 ticks.
#[test]
fn a_nautilus_dashes_under_water() {
    for (seed, reference) in (16..).zip(TAME) {
        let mut a = sea(seed, GameMode::Survival);
        let mob = ridden(&mut a, reference, DEEP - DVec3::Z * 20.0);
        drive(&mut a, (0.0, 0.0), true, 12);
        let start = a.feet(mob);
        drive(&mut a, (0.0, 0.0), false, 1);
        let step = a.feet(mob) - start;
        assert!((step.z - 2.31).abs() < 0.01, "{reference}: {step}");
        assert!(flag(&mut a, mob, actor_flags::HAS_DASH_COOLDOWN));
        // A second one in the cooldown is lost.
        drive(&mut a, (0.0, 0.0), true, 12);
        drive(&mut a, (0.0, 0.0), false, 12);
        let went = a.feet(mob) - start;
        assert!((10.0..13.0).contains(&went.z), "{reference}: {went}");
        drive(&mut a, (0.0, 0.0), false, 20);
        assert!(!flag(&mut a, mob, actor_flags::HAS_DASH_COOLDOWN));
    }
}

/// `environment_sensor`, `input_ground_controlled`: out of the water a ridden
/// nautilus heeds the keys on the ground, very slowly, and dashes weakly.
#[test]
fn a_nautilus_crawls_on_land() {
    for (seed, reference) in (18..).zip(TAME) {
        let mut a = field(seed, GameMode::Survival, 2, |_| None);
        let mob = ridden(&mut a, reference, DVec3::new(0.5, SURFACE, 0.5));
        assert!(
            flag(&mut a, mob, actor_flags::WASD_CONTROLLED),
            "{reference}"
        );
        assert!(!flag(&mut a, mob, actor_flags::WASD_FREE_CAMERA_CONTROLLED));
        assert!(!has::<FreeCameraControlled>(&mut a, mob), "{reference}");
        let dash = *a.world().get::<DashConfig>(mob).unwrap();
        assert!(!dash.underwater && dash.horizontal == 42.0, "{dash:?}");
        let start = a.feet(mob);
        drive(&mut a, (0.0, 1.0), false, 40);
        let went = a.feet(mob).distance(start);
        assert!((0.5..2.5).contains(&went), "{reference}: {went}");
    }
}

/// `underwater_mount_breathing`, `mob_effect` with `is_riding_self`: the rider
/// gets Breath of the Nautilus and its air stays as it is; off the mount it
/// runs down again once the effect is over.
#[test]
fn the_breath_of_a_rider_pauses() {
    for (seed, reference) in (20..).zip(TAME) {
        let mut a = sea(seed, GameMode::Survival);
        let player = a.player;
        let mob = ridden(&mut a, reference, DEEP);
        a.world().entity_mut(player).insert(PlayerBreath {
            air: 100,
            breathing: false,
        });
        a.ticks(60);
        let air = |a: &mut Arena| a.world().get::<PlayerBreath>(player).unwrap().air;
        assert_eq!(air(&mut a), 100, "{reference}");
        let effects = a.world().get::<Effects>(player).unwrap();
        assert!(effects.has(EffectType::BREATH_OF_THE_NAUTILUS));
        dismount(a.world(), player, Leave::Asked);
        a.world().despawn(mob);
        a.move_player(DEEP);
        a.ticks(100);
        assert!(air(&mut a) < 60, "{reference}: {}", air(&mut a));
    }
}

// ----- the charge -----

/// `behavior.hurt_by_target`, `on_target_acquired`, `angry`,
/// `behavior.aquatic_charge_attack`, `attack`: whoever hurts a wild nautilus is
/// dashed at, 1.2 blocks a tick (a zombie's 0.96), hit once for 3 and left
/// alone for the 4 seconds of the cooldown. Tame ones do not strike back.
#[test]
fn a_hurt_nautilus_charges_at_who_hurt_it() {
    for (seed, reference, speed) in [(22, WILD[0], 1.2), (23, WILD[1], 0.96)] {
        let mut a = sea(seed, GameMode::Survival);
        let player = a.player;
        a.move_player(DEEP + DVec3::X * 8.0);
        let mob = calm(&mut a, reference, DEEP);
        // The player it passes would push it on.
        a.world().entity_mut(mob).remove::<Pushable>();
        a.ticks(2);
        assert!(combat::hurt_mob(a.world(), mob, hit(1.0, Some(player))) > 0.0);
        let (mut fastest, mut struck) = (0.0f64, None);
        for tick in 0..60 {
            let before = a.feet(mob);
            a.ticks(1);
            fastest = fastest.max(a.feet(mob).distance(before));
            let lost = 10_000.0 - a.world().get::<Health>(player).unwrap().current;
            if lost > 0.0 {
                struck.get_or_insert((tick, lost));
            }
        }
        assert!(flag(&mut a, mob, actor_flags::ANGRY), "{reference}");
        assert!(has::<AquaticChargeGoal>(&mut a, mob), "{reference}");
        assert!((fastest - speed).abs() < 0.01, "{reference}: {fastest}");
        let (_, lost) = struck.unwrap_or_else(|| panic!("{reference} never hit"));
        assert_eq!(lost, 3.0, "{reference}");
        let left = a.world().get::<Health>(player).unwrap().current;
        assert_eq!(left, 9_997.0, "{reference}: a second hit too soon");
        // It passed its target.
        assert!(a.feet(mob).x > 8.0, "{reference}: {}", a.feet(mob));
    }
    let mut a = sea(24, GameMode::Survival);
    let player = a.player;
    a.move_player(DEEP + DVec3::X * 8.0);
    let mob = calm(&mut a, TAME[0], DEEP);
    combat::hurt_mob(a.world(), mob, hit(1.0, Some(player)));
    let fled = (0..100).any(|_| {
        a.ticks(1);
        a.feet(mob).distance(DEEP) > 1.0
    });
    assert!(fled, "`behavior.panic`: it is at {}", a.feet(mob));
    assert!(!flag(&mut a, mob, actor_flags::ANGRY));
    assert_eq!(a.world().get::<Health>(player).unwrap().current, 10_000.0);
}

/// `behavior.nearest_attackable_target`: now and then a wild one goes for a
/// pufferfish, and leaves a cod alone.
#[test]
fn a_wild_nautilus_hunts_pufferfish() {
    for (seed, reference) in (40..).zip(WILD) {
        for (prey, hunted) in [("minecraft:pufferfish", true), ("minecraft:cod", false)] {
            let mut a = sea(seed, GameMode::Creative);
            let mob = calm(&mut a, reference, DEEP);
            // The definition lets it look once in some minutes.
            let world = a.world();
            let mut goal = world.get_mut::<NearestAttackableTargetGoal>(mob).unwrap();
            goal.attack_interval_ticks = 1;
            goal.target_acquisition_probability = 1.0;
            let prey_mob = a.adult(prey, DEEP + DVec3::Z * 6.0);
            a.world().entity_mut(prey_mob).remove::<ai::MobBrain>();
            let full = a.world().get::<Health>(prey_mob).unwrap().current;
            let bitten = (0..100).any(|_| {
                a.ticks(1);
                let world = a.world();
                world
                    .get::<Health>(prey_mob)
                    .is_none_or(|health| health.current < full)
            });
            assert_eq!(bitten, hunted, "{reference} and {prey}");
        }
    }
}

// ----- the zombie's rider -----

/// `rideable` with `pull_in_entities`, `mount_pathing`, `spawn_entity`: a
/// drowned rider brings its zombie nautilus and gets on it. Ridden, it cannot
/// be tamed or led and goes for its rider's target; without the drowned it is
/// free again. A player beside it is not pulled in.
#[test]
fn a_drowned_rider_gets_on_its_zombie_nautilus() {
    let mut a = sea(25, GameMode::Survival);
    let player = a.player;
    a.move_player(DEEP);
    let drowned = with_groups(
        &mut a,
        "minecraft:drowned",
        DEEP,
        // As its `as_rider` event does: the adult's group makes it a drowned
        // to the seat.
        &["minecraft:adult_drowned", "minecraft:drowned_rider"],
    );
    a.ticks(6);
    let brought = others(&mut a, &[drowned]);
    assert_eq!(brought.len(), 1, "one zombie nautilus");
    let mob = brought[0];
    let world = a.world();
    assert_eq!(&*world.get::<MobKind>(mob).unwrap().0.identifier, ZOMBIE);
    assert_eq!(mount_of(world, drowned), Some(mob));
    assert_eq!(mount_of(world, player), None);
    a.ticks(2);
    assert!(has::<MountPathingGoal>(&mut a, mob));
    assert!(!has::<TameableConfig>(&mut a, mob));
    let prey = DEEP + DVec3::X * 14.0;
    a.move_player(prey);
    ai::provoke(a.world(), drowned, player);
    let came = (0..600).any(|_| {
        a.ticks(1);
        a.feet(mob).distance(prey) < 6.0
    });
    assert!(came, "it is at {}", a.feet(mob));
    a.world().despawn(drowned);
    a.ticks(4);
    assert!(!has::<MountPathingGoal>(&mut a, mob));
    assert!(has::<TameableConfig>(&mut a, mob));
    assert!(riders_of(a.world(), mob).is_empty());
}

/// The `minecraft:variant` property: a zombie nautilus of a warm shallow ocean
/// is a coral one.
#[test]
fn zombie_nautiluses_of_warm_oceans_wear_coral() {
    use crate::entity::definition::properties::{ActorProperties, NamedPropertyValue};
    use crate::world::ecs::{ChunkData, ChunkManager};
    for (biome, look) in [
        ("minecraft:warm_ocean", "coral"),
        ("minecraft:deep_warm_ocean", "default"),
        ("minecraft:ocean", "default"),
    ] {
        let mut a = sea(26, GameMode::Creative);
        let id = unastar_data::biomes::get(biome).unwrap().id;
        let world = a.world();
        let chunk = world
            .resource::<ChunkManager>()
            .get_by_coords(0, 0)
            .unwrap();
        let mut data = world.get_mut::<ChunkData>(chunk).unwrap();
        data.inner.set_biome(id);
        let mob = spawn_mob(world, ZOMBIE, DEEP, 0.0, SpawnCause::Spawned).unwrap();
        let shown = world
            .get::<ActorProperties>(mob)
            .unwrap()
            .named_values()
            .find(|(name, _)| *name == "minecraft:variant")
            .map(|(_, value)| value);
        assert_eq!(shown, Some(NamedPropertyValue::Enum(look)), "{biome}");
    }
}

// ----- what they share with other mobs -----

/// `random_swim`, `swim_wander`, `swim_idle`, `home`: a tame one swims about
/// and stays near its home.
#[test]
fn nautiluses_swim_about_near_their_home() {
    for (seed, reference) in (27..).zip(TAME) {
        let mut a = sea(seed, GameMode::Creative);
        a.move_player(DEEP + DVec3::Z * 20.0);
        let world = a.world();
        let parsed: ActorReference = reference.parse().unwrap();
        let mob = spawn_mob_as(world, &parsed, DEEP, 0.0, SpawnCause::Spawned).unwrap();
        apply_pending_definitions(world);
        let home = world.get::<HomeRange>(mob).unwrap().clone();
        assert_eq!(home.radius, 32.0, "{reference}");
        world.entity_mut(mob).insert(HomeRange {
            radius: 5.0,
            ..home
        });
        let mut farthest = 0.0f64;
        for _ in 0..1500 {
            a.ticks(1);
            farthest = farthest.max(a.feet(mob).distance(DEEP));
        }
        assert!((2.0..7.5).contains(&farthest), "{reference}: {farthest}");
    }
}

/// `type_family`, `mob_effect_immunity`, `knockback_resistance`,
/// `pushable_by_entity`, `despawn`, `hurt_on_condition`,
/// `ambient_sound_interval`.
#[test]
fn nautiluses_share_the_common_components() {
    for (seed, (reference, family)) in (29..).zip([(WILD[0], "nautilus"), (WILD[1], "undead")]) {
        let mut a = sea(seed, GameMode::Creative);
        let pair = [DEEP, DEEP + DVec3::X * 0.2].map(|feet| calm(&mut a, reference, feet));
        for family in [family, "aquatic", "mob"] {
            assert!(
                is_family(a.world(), pair[0], family),
                "{reference}: {family}"
            );
        }
        let world = a.world();
        let poison = crate::entity::components::ActiveEffect::new(0, 200);
        assert!(crate::entity::effects::give(world, pair[0], EffectType::POISON, poison).is_none());
        a.ticks(40);
        let apart = a.feet(pair[0]).distance(a.feet(pair[1]));
        assert!(apart > 0.3, "{reference}: {apart} apart");
        let from = a.feet(pair[0]) - DVec3::X;
        let world = a.world();
        world.get_mut::<Velocity>(pair[0]).unwrap().0 = DVec3::ZERO;
        let shoved = combat::Hit {
            knockback_from: Some(from),
            ..hit(1.0, None)
        };
        combat::hurt_mob(world, pair[0], shoved);
        let speed = world.get::<Velocity>(pair[0]).unwrap().0.x;
        let whole = constants::KNOCKBACK_HORIZONTAL;
        assert!((speed - 0.7 * whole).abs() < 1.0e-3, "{reference}: {speed}");
        a.move_player(DVec3::new(300.5, SURFACE, 0.5));
        a.ticks(2);
        for mob in pair {
            assert!(a.world().get_entity(mob).is_err(), "{reference} stayed");
        }

        let mut a = field(31, GameMode::Creative, 1, |pos| {
            let pit = (0..=2).contains(&pos.x) && (0..=2).contains(&pos.z);
            (pit && pos.y == 64).then(|| block("minecraft:lava"))
        });
        let mob = calm(&mut a, reference, DVec3::new(1.5, SURFACE, 1.5));
        a.world().entity_mut(mob).remove::<ai::MobBrain>();
        let dead = (0..300).any(|_| {
            a.ticks(1);
            let world = a.world();
            world.get_entity(mob).is_err() || world.get::<Dead>(mob).is_some()
        });
        assert!(dead, "{reference} lived in lava");
    }
}

/// `breathable`: on land a nautilus runs out of breath and is hurt; the undead
/// one is not.
#[test]
fn a_nautilus_suffocates_on_land() {
    for (reference, hurt) in [(WILD[0], true), (WILD[1], false)] {
        let mut a = field(32, GameMode::Creative, 1, |_| None);
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        let mob = calm(&mut a, reference, DVec3::new(0.5, SURFACE, 0.5));
        a.ticks(290);
        let health = |a: &mut Arena| a.world().get::<Health>(mob).unwrap().current;
        assert_eq!(health(&mut a), 15.0, "{reference}");
        a.ticks(60);
        assert_eq!(health(&mut a) < 15.0, hurt, "{reference}");
    }
}

/// `loot`, `experience_reward`: a nautilus now and then leaves its shell, a
/// zombie one flesh; each gives 1 to 3 experience to its killer.
#[test]
fn nautiluses_drop_their_loot() {
    for (seed, (reference, item)) in (33..).zip([
        (WILD[0], "minecraft:nautilus_shell"),
        (WILD[1], "minecraft:rotten_flesh"),
    ]) {
        let mut a = sea(seed, GameMode::Survival);
        let player = a.player;
        let mut dropped = 0;
        for _ in 0..120 {
            let mob = calm(&mut a, reference, DEEP);
            a.move_player(DEEP - DVec3::X * 2.0);
            let world = a.world();
            world.get_mut::<Health>(mob).unwrap().current = 0.5;
            combat::player_attack(world, player, mob, &Default::default());
            assert!(world.get::<Dead>(mob).is_some(), "{reference}");
            for (drop, count) in a.take_drops() {
                assert_eq!(drop, item, "{reference}");
                dropped += count;
            }
            a.ticks(u64::from(constants::DEATH_TICKS) + 1);
            let world = a.world();
            let orbs: Vec<(Entity, u32)> = world
                .query::<(Entity, &XpOrb)>()
                .iter(world)
                .map(|(orb, xp)| (orb, xp.value))
                .collect();
            let experience: u32 = orbs.iter().map(|(_, value)| value).sum();
            assert!((1..=3).contains(&experience), "{reference}: {experience}");
            for (orb, _) in orbs {
                world.despawn(orb);
            }
        }
        assert!(dropped > 0, "{reference} never dropped its {item}");
    }
}

/// Netherite armour holds a nautilus and a horse against a blow a little, as a piece
/// does who wears it; no other armour does.
#[test]
fn netherite_armour_resists_a_blow() {
    use crate::entity::mob::attributes::worn_knockback_resistance;
    let mut a = sea(13, GameMode::Creative);
    for (mount, kind) in [
        (TAME[0], "nautilus"),
        (TAME[1], "nautilus"),
        ("minecraft:horse<minecraft:spawn_tame_adult>", "horse"),
    ] {
        let mut resists = |material: Option<&str>| {
            let mob = calm(&mut a, mount, DEEP);
            let world = a.world();
            if let Some(material) = material {
                let armour = format!("minecraft:{material}_{kind}_armor");
                let armour = world_stack(world, &armour, 1).expect(material);
                assert!(equip(world, mob, BODY_SLOT, armour), "{mount}: {material}");
            }
            let resistance = worn_knockback_resistance(world, mob).value();
            world.despawn(mob);
            resistance
        };
        let own = resists(None);
        assert_eq!(resists(Some("diamond")), own, "{mount}");
        let more = resists(Some("netherite")) - own;
        assert!((more - 0.1).abs() < 1.0e-6, "{mount}: {more}");
    }
}
