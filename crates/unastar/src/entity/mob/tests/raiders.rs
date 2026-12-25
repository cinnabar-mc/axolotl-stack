//! What the witch, vindicator, pillager, evoker and ravager share with every mob,
//! checked on each of them: their native `AddActor`, body, idle goals,
//! retaliation, loot and despawning. What each does alone is in
//! [`witch`](super::witch), [`illagers`](super::illagers),
//! [`evoker`](super::evoker) and [`ravager`](super::ravager).

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::DataItemEntryPayload;
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, arena, arena_of, block, floor};
use super::hostile::{assert_add_actor_matches, native};
use crate::entity::components::{
    ActiveEffect, EffectType, GameMode, Health, PhysicsBody, Position, Rotation, Velocity,
};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::{
    KnockbackPower, NearestAttackableTargetGoal, PrioritizedTargetGoal, RandomLookAroundGoal,
    RandomStrollGoal,
};
use crate::entity::mob::events::is_family;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::state::{AttackTarget, Dead, Persistent};
use crate::entity::mob::*;
use crate::entity::xp_orb::XpOrb;
use crate::server::game::world_stack;
use crate::world::rules::Difficulty;

pub(super) const WITCH: &str = "minecraft:witch";
pub(super) const VINDICATOR: &str = "minecraft:vindicator";
pub(super) const PILLAGER: &str = "minecraft:pillager";
pub(super) const EVOKER: &str = "minecraft:evocation_illager";
pub(super) const RAVAGER: &str = "minecraft:ravager";
pub(super) const RAIDERS: [&str; 5] = [WITCH, VINDICATOR, PILLAGER, EVOKER, RAVAGER];
pub(super) const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

pub(super) fn without<T: Component>(a: &mut Arena, mob: Entity) {
    a.world().entity_mut(mob).remove::<T>();
}

/// A hit without knockback.
pub(super) fn hit(damage: f32, cause: ActorDamageCause, attacker: Option<Entity>) -> combat::Hit {
    combat::Hit {
        damage,
        cause,
        attacker,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

/// An actor of `identifier` with its AI removed.
pub(super) fn still(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    without::<MobBrain>(a, mob);
    mob
}

/// Hold `mob` where it stands, as the BDS sweeps do: slowness 255.
pub(super) fn freeze(a: &mut Arena, mob: Entity) {
    crate::entity::effects::give(
        a.world(),
        mob,
        EffectType::SLOWNESS,
        ActiveEffect::new(255, 1_000_000),
    );
}

/// Let the player live through anything.
pub(super) fn tough_player(a: &mut Arena) -> Entity {
    let player = a.player;
    *a.world().get_mut::<Health>(player).unwrap() = Health::new(10_000.0);
    player
}

pub(super) fn health(a: &mut Arena, actor: Entity) -> f32 {
    a.world().get::<Health>(actor).unwrap().current
}

pub(super) fn target(a: &mut Arena, mob: Entity) -> Option<Entity> {
    a.world().get::<AttackTarget>(mob).map(|target| target.0)
}

/// The item in `mob`'s main hand and its data value.
pub(super) fn held(a: &mut Arena, mob: Entity) -> Option<(String, i16)> {
    gear::mainhand(a.world(), mob).map(|stack| (stack.item_id().to_owned(), stack.damage))
}

/// Swap `mob`'s weapon for the same item without enchantments, which it may
/// have spawned with.
pub(super) fn plain_weapon(a: &mut Arena, mob: Entity) {
    let world = a.world();
    let held = gear::mainhand(world, mob).unwrap().item_id().to_owned();
    let plain = world_stack(world, &held, 1).unwrap();
    let mut gear = world.get_mut::<MobEquipment>(mob).unwrap();
    gear.set(GearSlot::Mainhand, plain, false);
}

/// A whole number of `actor`'s actor data, whatever its width.
pub(super) fn data(a: &mut Arena, actor: Entity, key: u32) -> Option<i64> {
    use DataItemEntryPayload as Row;
    match a.world().get::<EntityMetadata>(actor)?.get(key)? {
        Row::DataItemBytePayload(row) => Some(row.value.into()),
        Row::DataItemIntPayload(row) => Some(row.value.into()),
        Row::DataItemInt64Payload(row) => Some(row.value),
        _ => None,
    }
}

/// Each raider's `AddActor` equals the one BDS sends for its summon: health,
/// movement, box, flags and actor data (the witch's `USING_ITEM` included).
#[test]
fn spawned_raiders_add_actor_matches_native_summons() {
    macro_rules! summon {
        ($name:literal) => {
            &include_bytes!(concat!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/",
                $name,
                ".bin"
            ))[..]
        };
    }
    for (identifier, bytes) in [
        (WITCH, summon!("witch")),
        (VINDICATOR, summon!("vindicator")),
        (PILLAGER, summon!("pillager")),
        (EVOKER, summon!("evocation_illager")),
        (RAVAGER, summon!("ravager")),
    ] {
        let mut a = floor(300, Difficulty::Normal, GameMode::Creative);
        let native = native(bytes);
        let at = DVec3::new(
            f64::from(native.position.x),
            f64::from(native.position.y),
            f64::from(native.position.z),
        );
        let mob = a.adult(identifier, at);
        assert_add_actor_matches(a.world(), identifier, mob, &native);
    }
}

/// `type_family`, `health`: every authored family and one it lacks; one
/// point less than its health leaves it alive, the last one kills it.
#[test]
fn raiders_have_their_authored_families_and_health() {
    let cases: [(&str, &[&str], &str, f32); 4] = [
        (WITCH, &["witch"], "illager", 26.0),
        (VINDICATOR, &["vindicator", "illager"], "witch", 24.0),
        (PILLAGER, &["pillager", "illager"], "witch", 24.0),
        (EVOKER, &["evocation_illager", "illager"], "witch", 24.0),
    ];
    for (identifier, families, absent, points) in cases {
        let mut a = floor(301, Difficulty::Normal, GameMode::Creative);
        let mob = still(&mut a, identifier, GROUND);
        let world = a.world();
        for family in families.iter().chain(&["monster", "mob"]) {
            assert!(is_family(world, mob, family), "{identifier}: {family}");
        }
        assert!(!is_family(world, mob, absent), "{identifier}: {absent}");
        combat::hurt_mob(
            world,
            mob,
            hit(points - 1.0, ActorDamageCause::Override, None),
        );
        assert!(world.get::<Dead>(mob).is_none(), "{identifier} died early");
        combat::hurt_mob(world, mob, hit(1.0, ActorDamageCause::Override, None));
        assert!(world.get::<Dead>(mob).is_some(), "{identifier} lives on");
    }
}

/// `physics`, `behavior.random_stroll`, `navigation.walk`, `movement`: each
/// raider dropped from three blocks up lands, then walks about on the floor.
#[test]
fn raiders_land_and_stroll() {
    for identifier in RAIDERS {
        let mut a = floor(302, Difficulty::Normal, GameMode::Creative);
        let mob = a.adult(identifier, GROUND + DVec3::Y * 3.0);
        a.ticks(40);
        let landed = a.feet(mob);
        assert!((landed.y - SURFACE).abs() < 1e-6, "{identifier}: {landed}");
        let walked = (0..2400).any(|_| {
            a.ticks(1);
            let feet = a.feet(mob);
            assert!(feet.y >= SURFACE - 1e-6, "{identifier} sank to {feet}");
            (feet - landed).with_y(0.0).length() > 2.0
        });
        assert!(walked, "{identifier} never strolled");
    }
}

/// `behavior.float`: each raider deep under water comes up.
#[test]
fn raiders_float_up_in_water() {
    let (glass, water) = (block("minecraft:glass"), block("minecraft:water"));
    for identifier in RAIDERS {
        let mut a = arena(
            303,
            Difficulty::Normal,
            GameMode::Creative,
            move |pos| match pos.y {
                52 => Some(glass),
                53..=63 => Some(water),
                _ => None,
            },
        );
        let mob = a.adult(identifier, DVec3::new(0.5, 56.0, 0.5));
        a.ticks(160);
        let feet = a.feet(mob);
        assert!(feet.y > 61.0, "{identifier} still sunk at {feet}");
    }
}

/// `behavior.look_at_player`: each raider turns its head to a creative
/// player 2.5 blocks east (the evoker looks no farther than 3). The ravager only
/// sees what is before it ([`ravager`](super::ravager)).
#[test]
fn raiders_look_at_a_player_beside_them() {
    for identifier in [WITCH, VINDICATOR, PILLAGER, EVOKER] {
        let mut a = floor(304, Difficulty::Normal, GameMode::Creative);
        let mob = a.adult(identifier, GROUND);
        without::<RandomStrollGoal>(&mut a, mob);
        without::<RandomLookAroundGoal>(&mut a, mob);
        without::<crate::entity::mob::components::AvoidMobTypeGoal>(&mut a, mob);
        a.move_player(GROUND + DVec3::X * 2.5);
        // East is yaw -90.
        let turned = (0..2400).any(|_| {
            a.ticks(1);
            let rotation = *a.world().get::<Rotation>(mob).unwrap();
            (rotation.head_yaw + 90.0).abs() < 1.0
        });
        assert!(turned, "{identifier} never looked at the player");
    }
}

/// `behavior.hurt_by_target`: each raider turns on the cow that hurt it; an
/// illager and a ravager forgive an illager, the witch does not.
#[test]
fn raiders_turn_on_what_hurt_them_but_illagers_spare_illagers() {
    for identifier in RAIDERS {
        for (attacker, fought) in [("minecraft:cow", true), (VINDICATOR, identifier == WITCH)] {
            let mut a = floor(305, Difficulty::Normal, GameMode::Creative);
            let mob = a.adult(identifier, GROUND);
            without::<NearestAttackableTargetGoal>(&mut a, mob);
            without::<PrioritizedTargetGoal>(&mut a, mob);
            let other = still(&mut a, attacker, GROUND + DVec3::X * 4.0);
            a.ticks(1);
            let blow = hit(1.0, ActorDamageCause::EntityAttack, Some(other));
            combat::hurt_mob(a.world(), mob, blow);
            a.ticks(5);
            assert_eq!(
                target(&mut a, mob),
                fought.then_some(other),
                "{identifier} hurt by {attacker}"
            );
        }
    }
}

/// The nearest-target goals: a survival player six blocks away is hunted, a
/// creative one is not.
#[test]
fn raiders_hunt_survival_players_only() {
    for identifier in RAIDERS {
        for (mode, hunted) in [(GameMode::Survival, true), (GameMode::Creative, false)] {
            let mut a = floor(306, Difficulty::Normal, mode);
            let player = tough_player(&mut a);
            let mob = a.adult(identifier, GROUND);
            a.move_player(GROUND + DVec3::X * 6.0);
            let found = (0..40).any(|_| {
                a.ticks(1);
                target(&mut a, mob) == Some(player)
            });
            assert_eq!(found, hunted, "{identifier}, {mode:?}");
        }
    }
}

/// `loot`, `experience_reward`: killed by a player and without equipment,
/// each drops only what its table lists, everything in it at least once
/// over the kills, and its experience.
#[test]
fn raiders_drop_their_loot_and_experience() {
    let witch: &[&str] = &[
        "minecraft:glowstone_dust",
        "minecraft:sugar",
        "minecraft:spider_eye",
        "minecraft:glass_bottle",
        "minecraft:gunpowder",
        "minecraft:stick",
        "minecraft:redstone",
    ];
    let cases: [(&str, &[&str], u32); 4] = [
        (WITCH, witch, 5),
        (VINDICATOR, &["minecraft:emerald"], 5),
        (PILLAGER, &["minecraft:arrow"], 5),
        (
            EVOKER,
            &["minecraft:emerald", "minecraft:totem_of_undying"],
            10,
        ),
    ];
    for (identifier, table, experience) in cases {
        let mut a = floor(307, Difficulty::Normal, GameMode::Creative);
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..60 {
            let mob = still(&mut a, identifier, GROUND);
            without::<MobEquipment>(&mut a, mob);
            a.move_player(GROUND - DVec3::X * 2.0);
            let player = a.player;
            let world = a.world();
            world.get_mut::<Health>(mob).unwrap().current = 1.0;
            combat::player_attack(world, player, mob, &Default::default());
            assert!(world.get::<Dead>(mob).is_some(), "{identifier}");
            for (item, _) in a.take_drops() {
                assert!(table.contains(&item.as_str()), "{identifier}: {item}");
                seen.insert(item);
            }
            a.move_player(GROUND + DVec3::X * 14.0);
            a.ticks(u64::from(constants::DEATH_TICKS) + 1);
            let world = a.world();
            let orbs: Vec<(Entity, u32)> = world
                .query::<(Entity, &XpOrb)>()
                .iter(world)
                .map(|(entity, orb)| (entity, orb.value))
                .collect();
            let points: u32 = orbs.iter().map(|(_, value)| value).sum();
            assert_eq!(points, experience, "{identifier}: experience");
            for (orb, _) in orbs {
                world.despawn(orb);
            }
        }
        assert_eq!(seen.len(), table.len(), "{identifier} dropped {seen:?}");
    }
}

/// `hurt_on_condition`: lava hurts each by 4 at a time and kills it.
#[test]
fn raiders_die_in_lava() {
    let lava = block("minecraft:lava");
    for identifier in RAIDERS {
        let mut a = arena(308, Difficulty::Normal, GameMode::Creative, move |pos| {
            ((64..=66).contains(&pos.y) && pos.x.abs() < 4 && pos.z.abs() < 4).then_some(lava)
        });
        let mob = still(&mut a, identifier, GROUND);
        let died = (0..400).any(|_| {
            let world = a.world();
            world.get_mut::<Position>(mob).unwrap().0 = GROUND;
            world.get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
            a.ticks(1);
            a.world().get::<Dead>(mob).is_some()
        });
        assert!(died, "{identifier} survives lava");
    }
}

/// `despawn`, `persistent`: far from every player the witch and pillager go
/// at once; the evoker, and any of them that came for a raid, stays.
#[test]
fn raiders_despawn_far_from_players_unless_persistent() {
    const RAID: &str = "minecraft:spawn_for_raid";
    for (identifier, event, stays) in [
        (WITCH, None, false),
        (PILLAGER, None, false),
        (EVOKER, None, true),
        (RAVAGER, None, false),
        (WITCH, Some(RAID), true),
        (PILLAGER, Some(RAID), true),
        (VINDICATOR, Some(RAID), true),
        (RAVAGER, Some(RAID), true),
    ] {
        let mut a = floor(309, Difficulty::Normal, GameMode::Creative);
        let mob = match event {
            Some(event) => super::drowned::summon(&mut a, identifier, event, GROUND, 0.0),
            None => a.adult(identifier, GROUND),
        };
        without::<MobBrain>(&mut a, mob);
        a.ticks(5);
        assert_eq!(
            a.world().get::<Persistent>(mob).is_some(),
            stays,
            "{identifier}"
        );
        a.move_player(DVec3::new(200.5, SURFACE, 0.5));
        a.ticks(2);
        assert_eq!(a.world().get_entity(mob).is_ok(), stays, "{identifier}");
    }
}

/// The raider of kind `identifier` that `minecraft:spawn_for_raid` makes.
fn raiding(a: &mut Arena, identifier: &str) -> Entity {
    super::drowned::summon(a, identifier, "minecraft:spawn_for_raid", GROUND, 0.0)
}

/// `despawn` of the raid groups: once `minecraft:raid_expired` takes away
/// what keeps it, a raider far from every player goes at once.
#[test]
fn a_raider_goes_when_its_raid_is_over() {
    for identifier in RAIDERS {
        let mut a = floor(312, Difficulty::Normal, GameMode::Creative);
        let mob = raiding(&mut a, identifier);
        without::<MobBrain>(&mut a, mob);
        let world = a.world();
        let events = &world.get::<MobKind>(mob).unwrap().0.events;
        let over = events.event("minecraft:raid_expired").unwrap();
        crate::entity::mob::events::fire_event(world, mob, &over, None).unwrap();
        a.ticks(2);
        assert!(a.world().get_entity(mob).is_ok(), "{identifier} near");
        a.move_player(DVec3::new(200.5, SURFACE, 0.5));
        a.ticks(2);
        assert!(a.world().get_entity(mob).is_err(), "{identifier} stays");
    }
}

/// `ambient_sound_interval`: a raider in a raid sounds every 2 to 6 seconds, a
/// ravager every 4 to 12, and by another name than one at home.
#[test]
fn raiders_sound_like_a_raid_while_they_are_in_one() {
    use DataItemEntryPayload::{DataItemFloatPayload, DataItemStringPayload};
    use jolyne::valentine::actor_data_i_ds as ids;
    let ambient = |a: &mut Arena, mob: Entity| {
        let metadata = a.world().get::<EntityMetadata>(mob).unwrap();
        let seconds = |key| match metadata.get(key) {
            Some(DataItemFloatPayload(row)) => row.value,
            other => panic!("{key}: {other:?}"),
        };
        let name = match metadata.get(ids::AMBIENT_SOUND_EVENT_NAME) {
            Some(DataItemStringPayload(row)) => row.value.to_string(),
            other => panic!("{other:?}"),
        };
        let interval = seconds(ids::AMBIENT_SOUND_INTERVAL);
        let range = seconds(ids::AMBIENT_SOUND_INTERVAL_RANGE);
        (name, interval, range)
    };
    for identifier in RAIDERS {
        let mut a = floor(313, Difficulty::Normal, GameMode::Creative);
        let home = a.adult(identifier, GROUND);
        assert_eq!(ambient(&mut a, home).0, "ambient", "{identifier}");
        let mob = raiding(&mut a, identifier);
        a.ticks(2);
        let (interval, range) = if identifier == RAVAGER {
            (4.0, 8.0)
        } else {
            (2.0, 4.0)
        };
        let raid = ("ambient.in.raid".to_owned(), interval, range);
        assert_eq!(ambient(&mut a, mob), raid, "{identifier}");
    }
}

/// `loot` of the raid groups: beside its own, a pillager or vindicator killed
/// in a raid leaves what `raider_drops` lists, emeralds most often.
#[test]
fn raiders_killed_in_a_raid_leave_the_raids_loot() {
    let mut a = floor(314, Difficulty::Normal, GameMode::Creative);
    let player = a.player;
    a.move_player(GROUND - DVec3::X * 2.0);
    for (identifier, own) in [
        (PILLAGER, "minecraft:arrow"),
        (VINDICATOR, "minecraft:emerald"),
    ] {
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..60 {
            let mob = raiding(&mut a, identifier);
            without::<MobEquipment>(&mut a, mob);
            let world = a.world();
            world.get_mut::<Health>(mob).unwrap().current = 0.1;
            combat::player_attack(world, player, mob, &Default::default());
            assert!(world.get::<Dead>(mob).is_some(), "{identifier}");
            seen.extend(a.take_drops().into_iter().map(|(item, _)| item));
        }
        assert!(seen.contains(own) && seen.contains("minecraft:emerald"));
        // The iron and the books of `raider_drops`, which neither has at home.
        let raid = |item: &String| item.starts_with("minecraft:iron_") || item.contains("book");
        assert!(seen.iter().any(raid), "{identifier}: {seen:?}");
    }
}

/// `follow_range` (64): an illager keeps the player that hit it 60 blocks away
/// and lets it go beyond 64. The `within_radius` of a target goal (12 blocks for
/// the vindicator, 16 for the pillager) goes before it, so that goal is out.
#[test]
fn illagers_keep_their_target_within_their_follow_range() {
    for identifier in [VINDICATOR, PILLAGER, EVOKER] {
        for (distance, kept) in [(60.0, true), (68.0, false)] {
            let mut a = arena_of(315, Difficulty::Normal, GameMode::Survival, 5, |_| None);
            let player = tough_player(&mut a);
            a.move_player(GROUND + DVec3::Z * distance);
            let mob = a.adult(identifier, GROUND);
            without::<RandomStrollGoal>(&mut a, mob);
            without::<NearestAttackableTargetGoal>(&mut a, mob);
            a.ticks(1);
            let blow = hit(1.0, ActorDamageCause::EntityAttack, Some(player));
            combat::hurt_mob(a.world(), mob, blow);
            a.ticks(10);
            let found = target(&mut a, mob);
            assert_eq!(found, kept.then_some(player), "{identifier}, {distance}");
        }
    }
}

/// `behavior.look_at_entity`: with no player to look at, an evoker turns its
/// head to the cow beside it.
#[test]
fn an_evoker_looks_at_the_mob_beside_it() {
    for goal in [true, false] {
        let mut a = floor(316, Difficulty::Normal, GameMode::Creative);
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        let mob = a.adult(EVOKER, GROUND);
        without::<RandomStrollGoal>(&mut a, mob);
        if !goal {
            without::<crate::entity::mob::components::LookAtEntityGoal>(&mut a, mob);
        }
        still(&mut a, "minecraft:cow", GROUND + DVec3::X * 3.0);
        // East is yaw -90.
        let turned = (0..1200).any(|_| {
            a.ticks(1);
            let rotation = *a.world().get::<Rotation>(mob).unwrap();
            (rotation.head_yaw + 90.0).abs() < 1.0
        });
        assert_eq!(turned, goal);
    }
}

/// `pushable`: two of a kind standing in each other move apart.
#[test]
fn overlapping_raiders_push_each_other_apart() {
    for identifier in RAIDERS {
        let mut a = floor(310, Difficulty::Normal, GameMode::Creative);
        let pair = [0.4, 0.6].map(|x| still(&mut a, identifier, DVec3::new(x, SURFACE, 0.5)));
        let width = a.world().get::<PhysicsBody>(pair[0]).unwrap().width;
        a.ticks(120);
        let gap = (a.feet(pair[1]).x - a.feet(pair[0]).x).abs();
        assert!(gap >= width - 0.05, "{identifier}: {gap} apart");
    }
}

/// `behavior.pickup_items`, `shareables`, `equip_item`,
/// `behavior.equip_item`: an illager takes one of the banners of the
/// illagers' data value (15) lying beside it, wears it on the chest and keeps
/// its enchanted weapon; it leaves a white one.
#[test]
fn illagers_wear_the_illager_banner_and_keep_their_weapon() {
    for (identifier, weapon) in [
        (VINDICATOR, Some("minecraft:iron_axe")),
        (PILLAGER, Some("minecraft:crossbow")),
        (EVOKER, None),
    ] {
        for (data, taken) in [(15, true), (0, false)] {
            let mut a = floor(311, Difficulty::Normal, GameMode::Creative);
            let mob = a.adult(identifier, GROUND);
            without::<RandomStrollGoal>(&mut a, mob);
            let armed = held(&mut a, mob).map(|(item, _)| item);
            assert_eq!(armed.as_deref(), weapon, "{identifier}");
            let world = a.world();
            let mut banner = world_stack(world, "minecraft:banner", 3).unwrap();
            banner.damage = data;
            crate::entity::spawn_item_drop(world, GROUND + DVec3::X * 0.8, banner, None).unwrap();
            let worn = |a: &mut Arena| {
                let gear = a.world().get::<MobEquipment>(mob)?;
                let chest = gear.get(GearSlot::Chest);
                (!chest.is_empty()).then(|| (chest.item_id().to_owned(), chest.damage, chest.count))
            };
            let took = (0..300).any(|_| {
                a.ticks(1);
                worn(&mut a).is_some()
            });
            assert_eq!(took, taken, "{identifier}, banner {data}");
            let banner = ("minecraft:banner".to_owned(), 15, 1);
            assert_eq!(worn(&mut a), taken.then_some(banner), "{identifier}");
            let still_armed = held(&mut a, mob).map(|(item, _)| item);
            assert_eq!(still_armed.as_deref(), weapon, "{identifier} was disarmed");
            let left: u32 = a
                .take_drops()
                .iter()
                .map(|(item, count)| {
                    assert_eq!(item, "minecraft:banner", "{identifier} dropped {item}");
                    *count
                })
                .sum();
            assert_eq!(left, if taken { 2 } else { 3 }, "{identifier}");
        }
    }
}
