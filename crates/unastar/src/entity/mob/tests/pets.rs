//! The wolf and the rules every pet shares: taming, sitting, following,
//! fighting for the owner, healing, breeding and saving, driven through the
//! real item-use path and the scheduled tick. No BDS capture has a tamed mob;
//! the native `AddActor`s of the wolf, cat and ocelot are compared here.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{DataItemEntryPayload, EnumsActorEvent, PropertySyncData};
use jolyne::valentine::{McpePacket, McpePacketData, actor_data_i_ds as ids, actor_flags};
use tokio::sync::mpsc;
use unastar_data::actor_components::body::ActorDamageCause;
use uuid::Uuid;
use zuri_nbt::{NBTTag, encoding::LittleEndian, tag};

use super::drowned::summon;
use super::facets::{Arena, SURFACE, arena, block, floor};
use super::hostile::{assert_add_actor_matches, native};
use crate::entity::components::{
    GameMode, Health, HeldSlot, ItemEntityStack, MainInventory, Player, PlayerSession, PlayerUuid,
    Position, Rotation, RuntimeEntityId,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::ActorProperties;
use crate::entity::definition::{GroupChange, apply_pending_definitions, queue_group_change};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::color::color_of;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{
    AttackConfig, AvoidMobTypeGoal, FollowOwnerGoal, KnockbackPower, LeashableConfig,
    LookAtPlayerGoal, RandomStrollGoal, TameableConfig, TeleportToOwnerGoal,
};
use crate::entity::mob::gear::body::BodyGear;
use crate::entity::mob::leash;
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::life::pets::{self, PetOwner, Sitting};
use crate::entity::mob::persistence::{RestoreError, encode_for_tests, restore_mob};
use crate::entity::mob::state::{AttackTarget, BreedCooldown, InLove, MateRequest, Persistent};
use crate::entity::mob::*;
use crate::entity::player_life::hurt_player;
use crate::entity::systems::BlockSource;
use crate::item::enchant::{durability_damage, with_durability_damage};
use crate::item::test_support::stack;
use crate::server::game::telemetry::tests::told_as_bds;
use crate::world::rules::{Difficulty, GameRules};
use crate::world::scoreboard::PlayerUniqueId;

pub(super) const WOLF: &str = "minecraft:wolf";
const COW: &str = "minecraft:cow";
pub(super) const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
const OWNER: Uuid = Uuid::from_u128(0x1111);
pub(super) const STRANGER: Uuid = Uuid::from_u128(0x2222);

/// [`floor`] with an identified player two blocks east of [`GROUND`].
pub(super) fn yard(seed: u64, mode: GameMode) -> Arena {
    prepare(floor(seed, Difficulty::Normal, mode))
}

pub(super) fn prepare(mut a: Arena) -> Arena {
    let player = a.player;
    let world = a.world();
    world
        .entity_mut(player)
        .insert((PlayerUuid(OWNER), Health::new(10_000.0)));
    a.move_player(GROUND + DVec3::X * 2.0);
    a
}

pub(super) fn flag(a: &mut Arena, mob: Entity, index: u32) -> bool {
    let flags = a.world().get::<ActorFlags>(mob).unwrap();
    flags.get(index).unwrap()
}

pub(super) fn target(a: &mut Arena, mob: Entity) -> Option<Entity> {
    a.world().get::<AttackTarget>(mob).map(|target| target.0)
}

/// Tick until `done`, at most `ticks` times.
pub(super) fn wait(
    a: &mut Arena,
    ticks: u32,
    what: &str,
    mut done: impl FnMut(&mut Arena) -> bool,
) {
    for _ in 0..ticks {
        if done(a) {
            return;
        }
        a.ticks(1);
    }
    assert!(done(a), "{what}: not within {ticks} ticks");
}

pub(super) fn held_count(a: &mut Arena) -> u8 {
    let player = a.player;
    let inventory = a.world().get::<MainInventory>(player).unwrap();
    inventory.0.item(0).map_or(0, |stack| stack.count)
}

fn empty_hand(a: &mut Arena) {
    let player = a.player;
    let mut inventory = a.world().get_mut::<MainInventory>(player).unwrap();
    inventory
        .0
        .set_item(0, crate::item::ItemStack::empty())
        .unwrap();
}

/// An actor that never moves by itself.
pub(super) fn still(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let actor = a.adult(identifier, feet);
    a.world().entity_mut(actor).remove::<MobBrain>();
    actor
}

/// Keep `mob` from strolling.
pub(super) fn settle(a: &mut Arena, mob: Entity) {
    a.world()
        .entity_mut(mob)
        .remove::<(RandomStrollGoal, LookAtPlayerGoal)>();
}

/// Use `item` on `mob` until it is tamed; how many items that took. The
/// player stands beside it, in survival mode while it tames, and holds
/// nothing afterwards.
pub(super) fn tame(a: &mut Arena, mob: Entity, item: &str) -> u32 {
    let feet = a.feet(mob);
    a.move_player(feet + DVec3::X * 2.0);
    let player = a.player;
    let mode = *a.world().get::<GameMode>(player).unwrap();
    a.world().entity_mut(player).insert(GameMode::Survival);
    for used in 1..=200 {
        a.hold(item, 64);
        a.interact(mob);
        assert_eq!(held_count(a), 63, "every try uses one item");
        if pets::is_tamed(a.world(), mob) {
            apply_pending_definitions(a.world());
            empty_hand(a);
            a.world().entity_mut(player).insert(mode);
            return used;
        }
    }
    panic!("200 items did not tame it");
}

/// A tamed adult wolf at `feet`, standing.
pub(super) fn pet_wolf(a: &mut Arena, feet: DVec3) -> Entity {
    let wolf = a.adult(WOLF, feet);
    settle(a, wolf);
    tame(a, wolf, "minecraft:bone");
    pets::set_sitting(a.world(), wolf, false);
    // The environment sensor gives it 40 health.
    wait(a, 10, "a tamed wolf's health", |a| {
        a.world().get::<Health>(wolf).unwrap().max == 40.0
    });
    wolf
}

pub(super) fn hit(attacker: Entity, damage: f32) -> combat::Hit {
    combat::Hit {
        damage,
        cause: ActorDamageCause::EntityAttack,
        attacker: Some(attacker),
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

pub(super) fn punch(a: &mut Arena, mob: Entity) {
    let player = a.player;
    combat::player_attack(a.world(), player, mob, &Default::default());
}

fn owner_data(a: &mut Arena, mob: Entity) -> i64 {
    match a
        .world()
        .get::<EntityMetadata>(mob)
        .unwrap()
        .get(ids::OWNER)
    {
        Some(DataItemEntryPayload::DataItemInt64Payload(owner)) => owner.value,
        other => panic!("owner {other:?}"),
    }
}

fn variant(world: &World, mob: Entity) -> Option<i32> {
    appearance_id(world.get::<EntityMetadata>(mob)?, ids::VARIANT)
}

fn synced(world: &World, mob: Entity) -> PropertySyncData {
    let mut data = PropertySyncData::default();
    world
        .get::<ActorProperties>(mob)
        .unwrap()
        .copy_synced(&mut data);
    data
}

/// Another survival player standing at `feet`, and what it is sent.
fn other_player(a: &mut Arena, uuid: Uuid, feet: DVec3) -> (Entity, mpsc::Receiver<McpePacket>) {
    let (tx, rx) = mpsc::channel(1 << 12);
    let player = a
        .world()
        .spawn((
            Player,
            Position(feet + DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT),
            Rotation::default(),
            GameMode::Survival,
            MainInventory::default(),
            HeldSlot(0),
            Health::default(),
            PlayerUuid(uuid),
            RuntimeEntityId(2),
            PlayerSession::new(2, "alex".into(), None, None, tx),
        ))
        .id();
    (player, rx)
}

fn events(packets: &[McpePacketData], event: EnumsActorEvent) -> usize {
    packets
        .iter()
        .filter(|packet| {
            matches!(packet, McpePacketData::ActorEventPacket(sent) if sent.event_id == event)
        })
        .count()
}

/// The wolf, cat and ocelot BDS 1.26.51 summoned: type, attributes, actor
/// data (box, scale, variant, no owner) and synced properties. Spawns are
/// drawn until one has the native one's age, variant and sound.
#[test]
fn wolf_cat_and_ocelot_add_actors_match_the_native_summons() {
    for (identifier, bytes) in [
        (
            WOLF,
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/wolf.bin"
            )[..],
        ),
        (
            "minecraft:cat",
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/cat.bin"
            )[..],
        ),
        (
            "minecraft:ocelot",
            &include_bytes!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/ocelot.bin"
            )[..],
        ),
    ] {
        let native = native(bytes);
        let feet = DVec3::new(
            f64::from(native.position.x),
            f64::from(native.position.y),
            f64::from(native.position.z),
        );
        let wanted = |key: u32| {
            let entry = native.actor_data.data.iter().find(|entry| entry.id == key);
            entry.map(|entry| entry.payload.clone())
        };
        let mut a = yard(1, GameMode::Creative);
        let world = a.world();
        let mob = (0..3000)
            .find_map(|_| {
                let mob = spawn_mob(world, identifier, feet, 0.0, SpawnCause::Spawned).unwrap();
                let metadata = world.get::<EntityMetadata>(mob).unwrap();
                let alike = [ids::RESERVED_0, ids::VARIANT]
                    .into_iter()
                    .all(|key| metadata.get(key).cloned() == wanted(key))
                    && synced(world, mob) == native.synched_properties;
                if !alike {
                    world.despawn(mob);
                }
                alike.then_some(mob)
            })
            .unwrap_or_else(|| panic!("no {identifier} like the native one in 3000 spawns"));
        assert_add_actor_matches(world, identifier, mob, &native);
    }
}

/// `tameable`, `is_tamed`, `color`, `environment_sensor`, `health`, `attack`:
/// bones tame a wolf after about three tries; it is then the player's, stays on
/// its feet (BDS 1.26.71), wears a red collar, never despawns, has 40 health and
/// bites for 4.
#[test]
fn bones_tame_a_wolf() {
    let mut tries = 0;
    for seed in 0..20 {
        let mut a = yard(100 + seed, GameMode::Survival);
        let wolf = a.adult(WOLF, GROUND);
        settle(&mut a, wolf);
        // The player becomes a viewer.
        a.ticks(1);
        assert_eq!(owner_data(&mut a, wolf), -1);
        a.packets();
        let used = tame(&mut a, wolf, "minecraft:bone");
        tries += used;
        let packets = a.packets();
        assert_eq!(events(&packets, EnumsActorEvent::TamingSucceeded), 1);
        assert_eq!(
            events(&packets, EnumsActorEvent::TamingFailed),
            used as usize - 1
        );
        assert_eq!(told_as_bds(&packets), ["Taming"]);
        assert!(flag(&mut a, wolf, actor_flags::TAMED));
        assert!(!flag(&mut a, wolf, actor_flags::SITTING));
        assert_eq!(owner_data(&mut a, wolf), 1, "the player's actor id");
        a.ticks(3);
        let world = a.world();
        assert_eq!(color_of(world, wolf), Some(14));
        assert!(world.get::<Persistent>(wolf).is_some());
        assert!(world.get::<TameableConfig>(wolf).is_none());
        let health = world.get::<Health>(wolf).unwrap();
        assert_eq!((health.current, health.max), (40.0, 40.0));
        assert_eq!(world.get::<AttackConfig>(wolf).unwrap().damage_min, 4.0);
        // Another bone is not eaten: it only tells the wolf to sit down.
        a.hold("minecraft:bone", 5);
        a.packets();
        a.interact(wolf);
        assert_eq!(told_as_bds(&a.packets()), ["Commanding"]);
        assert_eq!(held_count(&mut a), 5);
        assert!(flag(&mut a, wolf, actor_flags::SITTING));
    }
    // A chance of 0.33 takes 61 bones on average, give or take 11.
    assert!((25..=110).contains(&tries), "{tries} bones for 20 wolves");
}

/// A player the server could never find again as the owner (no UUID) tames
/// nothing and loses no bone.
#[test]
fn a_player_without_an_identity_cannot_tame() {
    let mut a = yard(2, GameMode::Survival);
    let wolf = a.adult(WOLF, GROUND);
    let player = a.player;
    a.world().entity_mut(player).remove::<PlayerUuid>();
    a.hold("minecraft:bone", 64);
    for _ in 0..40 {
        a.interact(wolf);
    }
    assert_eq!(held_count(&mut a), 64);
    assert!(!pets::is_tamed(a.world(), wolf));
}

/// `sittable`: only the owner makes a pet sit and stand.
#[test]
fn only_the_owner_makes_a_wolf_sit_and_stand() {
    let mut a = yard(3, GameMode::Survival);
    let wolf = a.adult(WOLF, GROUND);
    let player = a.player;
    a.interact(wolf);
    assert!(!flag(&mut a, wolf, actor_flags::SITTING), "a wild wolf");
    tame(&mut a, wolf, "minecraft:bone");
    for (uuid, sits) in [
        (STRANGER, false),
        (OWNER, true),
        (STRANGER, true),
        (OWNER, false),
    ] {
        a.world().entity_mut(player).insert(PlayerUuid(uuid));
        a.interact(wolf);
        assert_eq!(flag(&mut a, wolf, actor_flags::SITTING), sits, "{uuid}");
    }
}

/// The points of wear on what `wolf` wears, if it wears something.
fn armour_wear(a: &mut Arena, wolf: Entity) -> Option<i32> {
    let gear = a.world().get::<BodyGear>(wolf)?;
    Some(durability_damage(&gear.0))
}

/// `interact` of a tame wolf: its owner alone puts armour on it, which leaves the
/// hand; it takes a hit in the wolf's place, a point of wear each; a scute mends
/// 8 of a sitting wolf's; shears take it off as worn as it is.
#[test]
fn wolf_armour_takes_the_hits_is_mended_and_comes_off() {
    let mut a = yard(980, GameMode::Survival);
    let wolf = pet_wolf(&mut a, GROUND);
    let player = a.player;
    let feet = a.feet(wolf);
    a.move_player(feet + DVec3::X * 2.0);
    a.ticks(2);
    a.world().entity_mut(player).insert(PlayerUuid(STRANGER));
    a.hold("minecraft:wolf_armor", 1);
    a.interact(wolf);
    assert_eq!(armour_wear(&mut a, wolf), None, "a stranger's");
    a.world().entity_mut(player).insert(PlayerUuid(OWNER));
    a.interact(wolf);
    assert_eq!(armour_wear(&mut a, wolf), Some(0));
    assert_eq!(held_count(&mut a), 0, "it is on the wolf now");

    let cow = a.adult("minecraft:cow", feet + DVec3::Z * 8.0);
    let whole = a.world().get::<Health>(wolf).unwrap().current;
    a.packets();
    combat::hurt_mob(a.world(), wolf, hit(cow, 9.5));
    assert_eq!(armour_wear(&mut a, wolf), Some(10));
    assert_eq!(a.world().get::<Health>(wolf).unwrap().current, whole);
    let sounds: Vec<String> = a
        .packets()
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) => Some(sound.sound_event.to_string()),
            _ => None,
        })
        .collect();
    // The resource pack's `hurt.reduced` is never sent (BDS 1.26.71).
    assert_eq!(sounds, ["armor.crack_wolf"]);
    // Magic goes past it.
    a.ticks(20);
    let magic = combat::Hit {
        cause: ActorDamageCause::Magic,
        ..hit(cow, 2.0)
    };
    combat::hurt_mob(a.world(), wolf, magic);
    assert_eq!(a.world().get::<Health>(wolf).unwrap().current, whole - 2.0);
    assert_eq!(armour_wear(&mut a, wolf), Some(10));

    a.world().despawn(cow);
    pets::set_sitting(a.world(), wolf, true);
    for (scutes, wear) in [(1, 2), (1, 0)] {
        a.ticks(2);
        a.hold("minecraft:armadillo_scute", scutes);
        a.interact(wolf);
        assert_eq!(armour_wear(&mut a, wolf), Some(wear));
        assert_eq!(held_count(&mut a), 0);
    }
    a.world().get_mut::<BodyGear>(wolf).unwrap().0 =
        with_durability_damage(&stack("minecraft:wolf_armor", 1), 5);
    a.ticks(2);
    a.hold("minecraft:shears", 1);
    a.interact(wolf);
    assert_eq!(armour_wear(&mut a, wolf), None);
    let world = a.world();
    let mut dropped = world.query::<&ItemEntityStack>();
    let armour: Vec<i32> = dropped
        .iter(world)
        .filter(|stack| stack.0.item_id() == "minecraft:wolf_armor")
        .map(|stack| durability_damage(&stack.0))
        .collect();
    assert_eq!(armour, [5], "once, as it was");
}

/// Armour that breaks still takes the whole hit, and is gone; a wolf that dies
/// drops what it wears.
#[test]
fn broken_wolf_armour_is_gone_and_a_dead_wolfs_drops() {
    let mut a = yard(981, GameMode::Survival);
    let wolf = pet_wolf(&mut a, GROUND);
    let cow = a.adult("minecraft:cow", GROUND + DVec3::Z * 8.0);
    let whole = a.world().get::<Health>(wolf).unwrap().current;
    let armour = with_durability_damage(&stack("minecraft:wolf_armor", 1), 63);
    a.world().entity_mut(wolf).insert(BodyGear(armour));
    combat::hurt_mob(a.world(), wolf, hit(cow, 20.0));
    assert_eq!(a.world().get::<Health>(wolf).unwrap().current, whole);
    assert_eq!(armour_wear(&mut a, wolf), None, "it is broken");
    a.world()
        .entity_mut(wolf)
        .insert(BodyGear(stack("minecraft:wolf_armor", 1)));
    combat::kill_mob(a.world(), wolf);
    a.ticks(40);
    let drops = a.take_drops();
    let armour = drops.iter().filter(|(id, _)| id == "minecraft:wolf_armor");
    assert_eq!(armour.map(|(_, count)| count).sum::<u32>(), 1, "{drops:?}");
}

/// `behavior.stay_while_sitting`, `behavior.follow_owner`: a sitting wolf or
/// cat stays where it is; told to stand, it walks to an owner 11 blocks away.
#[test]
fn a_sitting_pet_stays_and_a_standing_one_walks_to_its_owner() {
    for (identifier, treat) in [(WOLF, "minecraft:bone"), ("minecraft:cat", "minecraft:cod")] {
        let mut a = yard(4, GameMode::Survival);
        let pet = a.adult(identifier, GROUND);
        settle(&mut a, pet);
        tame(&mut a, pet, treat);
        pets::set_sitting(a.world(), pet, true);
        let away = GROUND + DVec3::X * 11.0;
        a.move_player(away);
        let start = a.feet(pet);
        a.ticks(100);
        assert!(a.feet(pet).distance(start) < 0.1, "{identifier} moved");

        a.move_player(GROUND + DVec3::X * 2.0);
        a.interact(pet);
        a.move_player(away);
        let mut before = a.feet(pet);
        wait(&mut a, 400, "the pet reaches its owner", |a| {
            let feet = a.feet(pet);
            assert!(
                feet.distance(before) < 1.0,
                "it teleported: {before} {feet}"
            );
            before = feet;
            feet.distance(away) <= 2.5
        });
    }
}

/// `behavior.teleport_to_owner`: a wolf busy with a target teleports to an
/// owner more than 24 blocks away (without `behavior.follow_owner`, which
/// would bring it too once the fight pauses), within the 20 ticks between two
/// looks at its filter and exactly 2 blocks off (BDS 1.26.71, 44 of 44).
#[test]
fn a_fighting_wolf_teleports_to_a_far_owner() {
    for teleports in [true, false] {
        let mut a = yard(23, GameMode::Creative);
        let start = DVec3::new(-10.5, SURFACE, -10.5);
        let wolf = pet_wolf(&mut a, start);
        a.world().entity_mut(wolf).remove::<FollowOwnerGoal>();
        if !teleports {
            a.world().entity_mut(wolf).remove::<TeleportToOwnerGoal>();
        }
        let cow = still(&mut a, COW, start + DVec3::X * 6.0);
        // It must outlive the wolf's bites.
        *a.world().get_mut::<Health>(cow).unwrap() = Health::new(10_000.0);
        a.move_player(start + DVec3::X * 4.0);
        punch(&mut a, cow);
        wait(&mut a, 40, "the wolf fights", |a| {
            target(a, wolf) == Some(cow)
        });
        let owner = DVec3::new(20.5, SURFACE, 20.5);
        a.move_player(owner);
        let landed = (1..=100).find_map(|tick| {
            a.ticks(1);
            let off = a.feet(wolf) - owner;
            (off.length() < 8.0).then_some((tick, off))
        });
        assert_eq!(landed.is_some(), teleports);
        if let Some((tick, off)) = landed {
            assert!(tick <= 21, "after {tick} ticks");
            assert!((off.x.abs().max(off.z.abs()) - 2.0).abs() < 0.1, "{off}");
            assert_eq!(off.y, 0.0);
        }
    }
}

/// `behavior.panic` of the wolf (`damage_sources` fire, `ignore_mob_damage`):
/// on fire it runs faster than it ever strolls.
#[test]
fn a_burning_wolf_panics() {
    let mut a = yard(24, GameMode::Creative);
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let wolf = a.adult(WOLF, GROUND);
    settle(&mut a, wolf);
    a.world().get_mut::<Health>(wolf).unwrap().max = 100.0;
    a.world().get_mut::<Health>(wolf).unwrap().current = 100.0;
    combat::fire::ignite(a.world(), wolf, 100);
    let mut before = a.feet(wolf);
    // Strolling tops out at 0.194; 1.25 times the speed at 0.304.
    wait(&mut a, 140, "the wolf runs", |a| {
        let feet = a.feet(wolf);
        let moved = (feet - before).with_y(0.0).length();
        before = feet;
        moved > 0.22
    });
}

/// A pet on a lead stays with its holder: it neither walks nor teleports to
/// an owner far away, and the lead does not break. While it sits it does not
/// walk after the holder either.
#[test]
fn a_pet_on_a_lead_stays_with_its_holder() {
    let mut a = yard(29, GameMode::Creative);
    let wolf = pet_wolf(&mut a, GROUND);
    let start = a.feet(wolf);
    // Farther than a lead lets its mob be, not so far that it pulls.
    let post = still(&mut a, COW, start + DVec3::Z * 6.0);
    assert!(leash::attach(a.world(), wolf, post));
    pets::set_sitting(a.world(), wolf, true);
    a.move_player(DVec3::new(20.5, SURFACE, 20.5));
    a.ticks(60);
    assert!(a.feet(wolf).distance(start) < 0.1, "a sitting wolf walked");
    pets::set_sitting(a.world(), wolf, false);
    wait(&mut a, 200, "the wolf walks to its holder", |a| {
        a.feet(wolf).distance(a.feet(post)) <= 4.0
    });
    a.ticks(200);
    assert!(a.feet(wolf).distance(a.feet(post)) <= 7.0);
    let lead = a.world().get::<leash::Leashed>(wolf);
    assert_eq!(lead.and_then(|lead| lead.holder), Some(post));
}

/// An angry wolf loses `minecraft:leashable` but not its lead
/// (`unleash_on_removal` is false), also when it is saved in that state.
#[test]
fn an_angry_wolf_keeps_its_lead_over_a_reload() {
    let mut a = yard(30, GameMode::Survival);
    let wolf = a.adult(WOLF, GROUND);
    let post = still(&mut a, COW, GROUND + DVec3::Z * 3.0);
    assert!(leash::attach(a.world(), wolf, post));
    punch(&mut a, wolf);
    wait(&mut a, 20, "the wolf is angry", |a| {
        flag(a, wolf, actor_flags::ANGRY)
    });
    let world = a.world();
    assert!(world.get::<LeashableConfig>(wolf).is_none());
    assert!(world.get::<leash::Leashed>(wolf).is_some());
    let nbt = encode_for_tests(world, wolf);
    world.despawn(wolf);
    let restored = restore_mob(world, &nbt).unwrap();
    assert!(world.get::<LeashableConfig>(restored).is_none());
    wait(&mut a, 40, "the lead is tied again", |a| {
        let lead = a.world().get::<leash::Leashed>(restored);
        lead.and_then(|lead| lead.holder) == Some(post)
    });
}

/// `behavior.follow_owner` far away: the wolf teleports beside its owner,
/// onto the one kind of ground it can stand on. West of the owner lies lava.
#[test]
fn a_far_wolf_teleports_onto_safe_ground_beside_its_owner() {
    let lava = block("minecraft:lava");
    let owner = DVec3::new(20.5, SURFACE, 20.5);
    for seed in 0..5 {
        let mut a = prepare(arena(
            200 + seed,
            Difficulty::Normal,
            GameMode::Creative,
            move |pos| (pos.y == 63 && (15..=20).contains(&pos.x)).then_some(lava),
        ));
        let wolf = pet_wolf(&mut a, GROUND);
        a.move_player(owner);
        wait(&mut a, 400, "the wolf teleports", |a| {
            a.feet(wolf).distance(owner) < 8.0
        });
        let feet = a.feet(wolf);
        let offset = (feet - owner).abs();
        assert!(offset.x.max(offset.z) <= 4.1, "landed at {feet}");
        assert_eq!(feet.y, SURFACE);
        let below = (feet - DVec3::Y * 0.5).floor().as_ivec3();
        assert_ne!(a.world().block_at(below), Some(lava), "stands on lava");
        assert_eq!(a.world().get::<Health>(wolf).unwrap().current, 40.0);
    }
}

/// With nothing to stand on around the owner, the wolf stays where it is.
#[test]
fn a_wolf_does_not_teleport_without_a_safe_place() {
    let lava = block("minecraft:lava");
    let mut a = prepare(arena(
        6,
        Difficulty::Normal,
        GameMode::Creative,
        move |pos| (pos.y == 63 && pos.x >= 12 && pos.z >= 12).then_some(lava),
    ));
    let wolf = pet_wolf(&mut a, GROUND);
    let start = a.feet(wolf);
    a.move_player(DVec3::new(20.5, SURFACE, 20.5));
    a.ticks(120);
    assert!(a.feet(wolf).distance(start) < 1.0, "at {}", a.feet(wolf));
}

/// `behavior.owner_hurt_target`: a standing wolf attacks the cow its owner
/// hit, a sitting one does not, and none attacks a creeper.
#[test]
fn a_wolf_attacks_what_its_owner_hits() {
    for (identifier, sits, joins) in [
        (COW, false, true),
        (COW, true, false),
        ("minecraft:creeper", false, false),
    ] {
        let mut a = yard(7, GameMode::Creative);
        let wolf = pet_wolf(&mut a, GROUND);
        pets::set_sitting(a.world(), wolf, sits);
        let victim = still(&mut a, identifier, GROUND + DVec3::X * 5.0);
        a.ticks(5);
        assert_eq!(target(&mut a, wolf), None, "{identifier} before the hit");
        punch(&mut a, victim);
        let mut joined = false;
        for _ in 0..40 {
            a.ticks(1);
            joined |= target(&mut a, wolf) == Some(victim);
        }
        assert_eq!(joined, joins, "{identifier}, sitting {sits}");
    }
}

/// `behavior.owner_hurt_by_target`: the wolf takes on the cow that hurt its
/// owner and bites it for its tamed damage. A player who hurt the owner is
/// left alone while the `pvp` game rule is off.
#[test]
fn a_wolf_avenges_its_owner() {
    let mut a = yard(8, GameMode::Survival);
    let wolf = pet_wolf(&mut a, GROUND);
    let player = a.player;
    let cow = still(&mut a, COW, GROUND + DVec3::Z * 4.0);
    a.ticks(5);
    assert_eq!(target(&mut a, wolf), None);
    hurt_player(a.world(), player, &hit(cow, 1.0));
    wait(&mut a, 20, "the wolf takes the cow on", |a| {
        target(a, wolf) == Some(cow)
    });
    wait(&mut a, 200, "the wolf bites", |a| {
        a.world().get::<Health>(cow).unwrap().current <= 6.0
    });

    let mut a = yard(9, GameMode::Survival);
    a.world().resource_mut::<GameRules>().pvp = false;
    let wolf = pet_wolf(&mut a, GROUND);
    let player = a.player;
    let (enemy, _packets) = other_player(&mut a, STRANGER, GROUND + DVec3::Z * 4.0);
    hurt_player(a.world(), player, &hit(enemy, 1.0));
    for _ in 0..20 {
        a.ticks(1);
        assert_eq!(target(&mut a, wolf), None);
    }
}

/// `behavior.hurt_by_target` of a pet spares its owner and the owner's other
/// pets; a wild wolf hit by the same player turns on it.
#[test]
fn a_pet_spares_its_owner_and_the_owners_pets() {
    let mut a = yard(10, GameMode::Survival);
    let first = pet_wolf(&mut a, GROUND);
    let second = pet_wolf(&mut a, GROUND + DVec3::Z * 3.0);
    a.move_player(GROUND + DVec3::X * 2.0);
    punch(&mut a, first);
    combat::hurt_mob(a.world(), second, hit(first, 1.0));
    for _ in 0..30 {
        a.ticks(1);
        assert_eq!(target(&mut a, first), None);
        assert_eq!(target(&mut a, second), None);
    }
    let mut a = yard(10, GameMode::Survival);
    let (wild, player) = (a.adult(WOLF, GROUND), a.player);
    punch(&mut a, wild);
    wait(&mut a, 20, "a wild wolf fights back", |a| {
        target(a, wild) == Some(player)
    });
}

/// A sitting pet gets up when what hurts it makes it panic: a cat always, a wolf
/// by fire alone (BDS 1.26.71, six of each).
#[test]
fn a_hurt_pet_gets_up_if_it_panics() {
    let harm = |cause| combat::Hit {
        cause,
        attacker: None,
        ..hit(Entity::PLACEHOLDER, 1.0)
    };
    for (identifier, treat, stays) in [
        (WOLF, "minecraft:bone", true),
        ("minecraft:cat", "minecraft:cod", false),
    ] {
        let mut a = yard(11, GameMode::Creative);
        let pet = a.adult(identifier, GROUND);
        settle(&mut a, pet);
        tame(&mut a, pet, treat);
        let cow = still(&mut a, COW, GROUND + DVec3::Z * 9.0);
        for (hurt, stays) in [
            (harm(ActorDamageCause::Magic), stays),
            (hit(cow, 1.0), stays),
            (harm(ActorDamageCause::Fire), false),
        ] {
            pets::set_sitting(a.world(), pet, true);
            let cause = hurt.cause;
            combat::hurt_mob(a.world(), pet, hurt);
            let sits = flag(&mut a, pet, actor_flags::SITTING);
            assert_eq!(sits, stays, "{identifier} by {cause:?}");
            a.ticks(25);
        }
    }
}

/// `angry` (`broadcast_anger`), `on_target_acquired`, `behavior.hurt_by_target`:
/// a hurt wild wolf turns its pack on the player. Once the player cannot be
/// fought the pack drops it at once but stays angry until its 25 seconds are
/// over, as BDS 1.26.51's zombie pigmen and zoglin do (`anger.rs`), whose
/// `minecraft:angry` has no filter either; then it is wild again.
#[test]
fn a_hurt_wolf_turns_its_pack_on_the_attacker() {
    let mut a = yard(12, GameMode::Survival);
    // Nothing else to hunt while the anger lasts.
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    let player = a.player;
    let hurt = a.adult(WOLF, GROUND);
    let friend = a.adult(WOLF, GROUND + DVec3::Z * 8.0);
    let pet = pet_wolf(&mut a, GROUND - DVec3::Z * 6.0);
    // Standing, it would fight the wolf its owner hits.
    pets::set_sitting(a.world(), pet, true);
    a.move_player(GROUND + DVec3::X * 2.0);
    punch(&mut a, hurt);
    wait(&mut a, 20, "both wild wolves attack", |a| {
        [hurt, friend]
            .into_iter()
            .all(|wolf| target(a, wolf) == Some(player) && flag(a, wolf, actor_flags::ANGRY))
    });
    assert_eq!(target(&mut a, pet), None, "the pet joined them");
    assert!(a.world().get::<TameableConfig>(friend).is_none(), "angry");
    a.world().entity_mut(player).insert(GameMode::Creative);
    wait(&mut a, 2, "the pack drops the player", |a| {
        [hurt, friend]
            .into_iter()
            .all(|wolf| target(a, wolf).is_none())
    });
    for wolf in [hurt, friend] {
        assert!(flag(&mut a, wolf, actor_flags::ANGRY), "angry at nobody");
    }
    wait(&mut a, 25 * 20 + 2, "the pack calms down", |a| {
        [hurt, friend].into_iter().all(|wolf| {
            target(a, wolf).is_none()
                && !flag(a, wolf, actor_flags::ANGRY)
                && a.world().get::<TameableConfig>(wolf).is_some()
        })
    });
}

/// `behavior.nearest_attackable_target`, `behavior.melee_box_attack`,
/// `attack`, `behavior.leap_at_target`: a wild wolf hunts and kills a sheep,
/// not a cow.
#[test]
fn a_wild_wolf_hunts_sheep_and_not_cows() {
    let mut a = yard(13, GameMode::Creative);
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let wolf = a.adult(WOLF, GROUND);
    settle(&mut a, wolf);
    let cow = still(&mut a, COW, GROUND + DVec3::X * 4.0);
    a.ticks(60);
    assert_eq!(target(&mut a, wolf), None, "a cow is no prey");
    let sheep = still(&mut a, "minecraft:sheep", GROUND + DVec3::Z * 8.0);
    wait(&mut a, 100, "the wolf sees the sheep", |a| {
        target(a, wolf) == Some(sheep)
    });
    wait(&mut a, 600, "the wolf kills the sheep", |a| {
        a.world().get_entity(sheep).is_err()
            || a.world()
                .get::<crate::entity::mob::state::Dead>(sheep)
                .is_some()
    });
    let health = a.world().get::<Health>(cow).unwrap();
    assert_eq!(health.current, health.max);
}

/// `movement`: the fastest tick of a strolling wolf (0.3) and cat (0.3,
/// strolling at 0.8 of it) is the steady ground speed of that value on
/// grass, `0.98 s² / (1 - 0.546)` blocks (the ground push and drag replayed
/// against BDS cows in `ai::control`).
#[test]
fn wolves_and_cats_stroll_at_their_authored_speed() {
    for (identifier, speed) in [(WOLF, 0.3_f64), ("minecraft:cat", 0.24)] {
        let steady = f64::from(constants::MOVE_INPUT_DECAY) * speed * speed
            / (1.0 - constants::NORMAL_GROUND_FRICTION);
        let mut a = yard(22, GameMode::Creative);
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        let mob = a.adult(identifier, GROUND);
        a.world().entity_mut(mob).remove::<AvoidMobTypeGoal>();
        let (mut fastest, mut before) = (0.0f64, GROUND);
        for _ in 0..2400 {
            a.ticks(1);
            let feet = a.feet(mob);
            fastest = fastest.max((feet - before).with_y(0.0).length());
            before = feet;
        }
        assert!(
            (fastest - steady).abs() < 1e-3,
            "{identifier}: fastest tick {fastest}, expected {steady}"
        );
    }
}

/// `behavior.beg`: a wolf looks up at a player who holds a bone or, by its
/// legacy name, mutton, and stops when the food is gone.
#[test]
fn a_wolf_begs_for_food() {
    for food in ["minecraft:bone", "minecraft:mutton"] {
        let mut a = yard(14, GameMode::Creative);
        let wolf = a.adult(WOLF, GROUND);
        settle(&mut a, wolf);
        a.hold("minecraft:dirt", 1);
        a.ticks(20);
        assert!(!flag(&mut a, wolf, actor_flags::INTERESTED), "for dirt");
        a.hold(food, 1);
        wait(&mut a, 5, "the wolf begs", |a| {
            flag(a, wolf, actor_flags::INTERESTED)
        });
        // East is yaw -90.
        wait(&mut a, 40, "the wolf looks at the player", |a| {
            let yaw = a.world().get::<Rotation>(wolf).unwrap().head_yaw;
            (yaw + 90.0).abs() < 5.0
        });
        for _ in 0..100 {
            a.ticks(1);
            assert!(flag(&mut a, wolf, actor_flags::INTERESTED), "it goes on");
        }
        a.hold("minecraft:dirt", 1);
        wait(&mut a, 5, "the wolf stops begging", |a| {
            !flag(a, wolf, actor_flags::INTERESTED)
        });
    }
}

/// `healable`: food heals a hurt wolf by its amount, legacy item names
/// included, up to its maximum; `breedable` (`require_tame`,
/// `require_full_health`): the same food puts only a healthy pet in love.
#[test]
fn food_heals_a_hurt_wolf_and_then_makes_it_breed() {
    let mut a = yard(15, GameMode::Survival);
    let wild = a.adult(WOLF, GROUND - DVec3::Z * 2.0);
    a.hold("minecraft:cooked_beef", 1);
    a.interact(wild);
    assert_eq!(held_count(&mut a), 1, "a healthy wild wolf refuses food");
    a.world().despawn(wild);

    let wolf = pet_wolf(&mut a, GROUND);
    let mut health = 10.0;
    a.world().get_mut::<Health>(wolf).unwrap().current = health;
    for (food, amount) in [
        ("minecraft:cooked_beef", 16.0),
        ("minecraft:mutton", 4.0),
        ("minecraft:cod", 4.0),
        ("minecraft:tropical_fish", 2.0),
        ("minecraft:rabbit_stew", 4.0),
    ] {
        a.hold(food, 1);
        a.interact(wolf);
        health += amount;
        assert_eq!(held_count(&mut a), 0, "{food} was not eaten");
        assert_eq!(a.world().get::<Health>(wolf).unwrap().current, health);
        assert!(a.world().get::<InLove>(wolf).is_none(), "{food}");
    }
    assert_eq!(health, 40.0);
    a.hold("minecraft:mutton", 1);
    a.interact(wolf);
    assert_eq!(held_count(&mut a), 0);
    assert!(a.world().get::<InLove>(wolf).is_some());
}

/// An adult that drew `event`, one of the variant spawn events.
fn adult_of(a: &mut Arena, identifier: &str, event: &str, feet: DVec3) -> Entity {
    for _ in 0..500 {
        let mob = summon(a, identifier, event, feet, 0.0);
        if !flag(a, mob, actor_flags::BABY) {
            return mob;
        }
        a.world().despawn(mob);
    }
    panic!("no adult {identifier} from {event}");
}

/// `behavior.breed`, `offspring` (`combine_parent_colors`), `variant`,
/// `is_dyeable`: sitting wolves do not breed (`allow_sitting` is false);
/// standing ones have one pup that belongs to their owner, has their coat
/// and a collar in the mix of theirs.
#[test]
fn a_pup_has_its_parents_owner_coat_and_mixed_collar() {
    let mut a = yard(16, GameMode::Survival);
    let player = a.player;
    let parents = [0.0, 2.0].map(|z| {
        let feet = GROUND + DVec3::Z * z;
        let wolf = adult_of(&mut a, WOLF, "minecraft:spawn_wild_ashen", feet);
        settle(&mut a, wolf);
        tame(&mut a, wolf, "minecraft:bone");
        pets::set_sitting(a.world(), wolf, true);
        wolf
    });
    a.ticks(5);
    // One keeps its red collar, the other gets a yellow one.
    a.hold("minecraft:yellow_dye", 1);
    a.interact(parents[1]);
    assert_eq!(color_of(a.world(), parents[1]), Some(4));
    for wolf in parents {
        a.hold("minecraft:beef", 1);
        a.interact(wolf);
        assert!(a.world().get::<InLove>(wolf).is_some());
        assert!(flag(&mut a, wolf, actor_flags::SITTING));
    }
    let wolves = |a: &mut Arena| -> Vec<Entity> {
        let world = a.world();
        let mut query = world.query_filtered::<Entity, With<MobKind>>();
        query.iter(world).collect()
    };
    a.ticks(150);
    assert_eq!(wolves(&mut a).len(), 2, "sitting wolves bred");
    for wolf in parents {
        pets::set_sitting(a.world(), wolf, false);
    }
    wait(&mut a, 300, "a pup is born", |a| wolves(a).len() == 3);
    let pup = wolves(&mut a)
        .into_iter()
        .find(|wolf| !parents.contains(wolf))
        .unwrap();
    assert!(flag(&mut a, pup, actor_flags::BABY));
    assert!(flag(&mut a, pup, actor_flags::TAMED));
    assert!(!flag(&mut a, pup, actor_flags::SITTING));
    let world = a.world();
    assert!(pets::owns(world, player, pup));
    assert!(world.get::<Persistent>(pup).is_some());
    assert_eq!(variant(world, pup), Some(1), "ashen");
    assert_eq!(color_of(world, pup), Some(1), "red and yellow make orange");
    for wolf in parents {
        assert!(world.get::<BreedCooldown>(wolf).is_some());
    }
}

/// `offspring` of other mobs: a lamb's wool is its parents' two colours mixed
/// (`combine_parent_colors`), and a mooshroom calf has a parent's colour.
#[test]
fn lambs_mix_their_parents_wool_and_calves_keep_their_colour() {
    let born = |a: &mut Arena, parents: [Entity; 2]| {
        for parent in parents {
            a.hold("minecraft:wheat", 1);
            a.interact(parent);
            assert!(a.world().get::<InLove>(parent).is_some());
        }
        let world = a.world();
        world.write_message(MateRequest {
            a: parents[0],
            b: parents[1],
        });
        a.ticks(1);
        let world = a.world();
        let mut query = world.query_filtered::<Entity, With<MobKind>>();
        let babies: Vec<Entity> = query
            .iter(world)
            .filter(|mob| !parents.contains(mob))
            .collect();
        assert_eq!(babies.len(), 1);
        babies[0]
    };
    let spots = [GROUND, GROUND + DVec3::Z * 2.0];

    let mut a = yard(27, GameMode::Survival);
    let sheep = spots.map(|feet| a.adult("minecraft:sheep", feet));
    for (mob, dye) in sheep.into_iter().zip(["red", "yellow"]) {
        a.hold(&format!("minecraft:{dye}_dye"), 1);
        a.interact(mob);
    }
    a.packets();
    let lamb = born(&mut a, sheep);
    assert_eq!(color_of(a.world(), lamb), Some(1), "an orange lamb");
    let told = told_as_bds(&a.packets());
    assert_eq!(told, ["Feeding", "Feeding", "Breeding", "MobBorn"]);

    let mut a = yard(28, GameMode::Survival);
    let brown = spots.map(|feet| {
        let mob = a.adult("minecraft:mooshroom", feet);
        let world = a.world();
        let definition = &world.get::<MobKind>(mob).unwrap().0.definition;
        let group = definition.group("minecraft:mooshroom_brown").unwrap();
        queue_group_change(world, mob, GroupChange::Add(group)).unwrap();
        apply_pending_definitions(world);
        mob
    });
    let calf = born(&mut a, brown);
    assert_eq!(variant(a.world(), calf), Some(1), "a brown calf");
}

/// `ageable`: meat brings a pup's adulthood a tenth of its youth closer, and
/// a pup that grew up is an adult of full size.
#[test]
fn meat_makes_a_pup_grow_up_sooner() {
    let mut a = yard(17, GameMode::Survival);
    let world = a.world();
    let pup = spawn_mob(world, WOLF, GROUND, 0.0, SpawnCause::Born).unwrap();
    settle(&mut a, pup);
    let now = |a: &mut Arena| a.world().resource::<crate::ecs::TickCounter>().current;
    let left = |a: &mut Arena| {
        let tick = now(a);
        a.world().get::<BabyAge>(pup).unwrap().remaining(tick)
    };
    let before = left(&mut a).unwrap();
    a.hold("minecraft:mutton", 1);
    a.interact(pup);
    assert_eq!(held_count(&mut a), 0);
    assert_eq!(left(&mut a), Some(before - 1200 * 20 / 10));
    let grow_tick = now(&mut a) + 2;
    a.world()
        .entity_mut(pup)
        .insert(BabyAge::Growing { grow_tick });
    wait(&mut a, 10, "the pup grows up", |a| {
        !flag(a, pup, actor_flags::BABY)
    });
}

/// `variant`: the biome a wolf spawns in picks its coat.
#[test]
fn the_biome_picks_a_wolfs_coat() {
    for (biome, coat) in [
        ("minecraft:taiga", 0),
        ("minecraft:cold_taiga", 1),
        ("minecraft:mega_taiga", 2),
        ("minecraft:redwood_taiga_mutated", 3),
        ("minecraft:jungle_edge", 4),
        ("minecraft:grove", 5),
        ("minecraft:savanna_plateau", 6),
        ("minecraft:mesa_plateau_stone", 7),
        ("minecraft:forest", 8),
    ] {
        let mut a = yard(18, GameMode::Creative);
        let id = unastar_data::biomes::get(biome).expect(biome).id;
        let world = a.world();
        let chunk = world
            .resource::<crate::world::ecs::ChunkManager>()
            .get_by_coords(0, 0)
            .unwrap();
        world
            .get_mut::<crate::world::ecs::ChunkData>(chunk)
            .unwrap()
            .inner
            .set_biome(id);
        let wolf = a.adult(WOLF, GROUND);
        assert_eq!(variant(a.world(), wolf), Some(coat), "{biome}");
    }
}

/// `experience_reward`, `killed_by_player`: the owner's hit counts for twenty
/// seconds, whoever bites last. A pet's kill gives the experience by itself,
/// but not what the spider's table keeps for players; a wild wolf's gives
/// neither.
#[test]
fn an_owners_hit_counts_although_the_pet_bites_last() {
    // The owner hits, ticks until the last bite, a pet bites; eyes, points.
    for (owner_hits, ticks, tamed, eyes, points) in [
        (true, 1, true, true, 5),
        (true, 1, false, true, 5),
        (true, 390, false, true, 5),
        (true, 401, false, false, 0),
        (false, 1, true, false, 5),
        (false, 1, false, false, 0),
    ] {
        let case = format!("owner {owner_hits}, {ticks} ticks before, pet {tamed}");
        let mut a = yard(25, GameMode::Creative);
        let wolf = if tamed {
            pet_wolf(&mut a, GROUND)
        } else {
            a.adult(WOLF, GROUND)
        };
        let player = a.player;
        let kill = |a: &mut Arena| {
            let spider = a.adult("minecraft:spider", GROUND + DVec3::X * 8.0);
            let world = a.world();
            if owner_hits {
                let by_player = combat::Hit {
                    by_player: true,
                    ..hit(player, 1.0)
                };
                assert_eq!(combat::hurt_mob(world, spider, by_player), 1.0);
            }
            world.resource_mut::<crate::ecs::TickCounter>().current += ticks;
            combat::hurt_mob(world, spider, hit(wolf, 1000.0));
            spider
        };
        let mut found = 0;
        for _ in 0..30 {
            let spider = kill(&mut a);
            found += a
                .take_drops()
                .iter()
                .filter(|(item, _)| item == "minecraft:spider_eye")
                .count();
            a.world().despawn(spider);
        }
        assert_eq!(found > 0, eyes, "{case}: {found} eyes of 30 spiders");
        kill(&mut a);
        a.ticks(u64::from(constants::DEATH_TICKS) + 1);
        let world = a.world();
        let mut orbs = world.query::<&crate::entity::xp_orb::XpOrb>();
        let given: u32 = orbs.iter(world).map(|orb| orb.value).sum();
        assert_eq!(given, points, "{case}");
    }
}

/// `killed_by_player_or_pets`: the copper ingot a drowned drops in one of
/// nine kills falls for a pet wolf, never for a wild one.
#[test]
fn a_pets_kill_counts_as_its_owners() {
    for tamed in [true, false] {
        let mut a = yard(19, GameMode::Creative);
        let wolf = if tamed {
            pet_wolf(&mut a, GROUND)
        } else {
            a.adult(WOLF, GROUND)
        };
        let mut ingots = 0;
        for _ in 0..200 {
            let drowned = a.adult("minecraft:drowned", GROUND + DVec3::X * 8.0);
            let world = a.world();
            world
                .entity_mut(drowned)
                .remove::<crate::entity::mob::gear::MobEquipment>();
            combat::hurt_mob(world, drowned, hit(wolf, 1000.0));
            let drops = a.take_drops();
            ingots += drops
                .iter()
                .filter(|(item, _)| item == "minecraft:copper_ingot")
                .count();
            a.world().despawn(drowned);
        }
        // 22 expected.
        assert_eq!(ingots > 0, tamed, "{ingots} ingots, tamed {tamed}");
    }
}

// ----- the saved record -----

pub(super) type Fields = std::collections::HashMap<String, NBTTag>;

pub(super) fn decode(mut nbt: &[u8]) -> Fields {
    match NBTTag::read(&mut nbt, LittleEndian).unwrap() {
        NBTTag::Compound(fields) => fields.0,
        other => panic!("{other:?}"),
    }
}

pub(super) fn encode(fields: Fields) -> Vec<u8> {
    let mut nbt = Vec::new();
    NBTTag::Compound(fields.into())
        .write(&mut nbt, LittleEndian)
        .unwrap();
    nbt
}

/// A saved pet comes back tamed, sitting, hurt as it was, with its dyed
/// collar and its owner, whose actor id viewers see only while the owner is
/// in the world.
#[test]
fn a_saved_pet_keeps_its_owner_collar_and_pose() {
    let mut a = yard(20, GameMode::Survival);
    let player = a.player;
    let wolf = pet_wolf(&mut a, GROUND);
    a.hold("minecraft:blue_dye", 1);
    a.interact(wolf);
    a.world().get_mut::<Health>(wolf).unwrap().current = 23.0;
    pets::set_sitting(a.world(), wolf, true);
    let nbt = encode_for_tests(a.world(), wolf);
    a.world().despawn(wolf);

    let restored = restore_mob(a.world(), &nbt).unwrap();
    assert!(flag(&mut a, restored, actor_flags::TAMED));
    assert!(flag(&mut a, restored, actor_flags::SITTING));
    let world = a.world();
    assert!(pets::owns(world, player, restored));
    assert_eq!(color_of(world, restored), Some(11));
    let health = world.get::<Health>(restored).unwrap();
    assert_eq!((health.current, health.max), (23.0, 40.0));
    a.ticks(2);
    assert_eq!(owner_data(&mut a, restored), 1);
    // Another player in the owner's place: the owner is away.
    a.world().entity_mut(player).insert(PlayerUuid(STRANGER));
    a.ticks(2);
    assert_eq!(owner_data(&mut a, restored), -1);
    a.world().entity_mut(player).insert(PlayerUuid(OWNER));
    a.ticks(2);
    assert_eq!(owner_data(&mut a, restored), 1);
}

/// A pet saved by BDS names its owner by an actor id only: it stays tamed,
/// obeys nobody, and is saved with the same id. A damaged owner refuses the
/// record instead of setting the pet free.
#[test]
fn a_bds_pet_keeps_its_owner_id_and_a_damaged_owner_is_refused() {
    let mut a = yard(21, GameMode::Survival);
    let wolf = pet_wolf(&mut a, GROUND);
    let nbt = encode_for_tests(a.world(), wolf);
    a.world().despawn(wolf);

    let mut damaged = decode(&nbt);
    damaged.insert(
        "OwnerUUID".into(),
        NBTTag::String(tag::String("nobody".into())),
    );
    assert!(matches!(
        restore_mob(a.world(), &encode(damaged)),
        Err(RestoreError::Decode(_))
    ));

    let native_id = -4_294_967_295i64;
    let mut fields = decode(&nbt);
    fields.remove("OwnerUUID").expect("the owner is saved");
    fields.insert("OwnerNew".into(), NBTTag::Long(native_id.into()));
    let restored = restore_mob(a.world(), &encode(fields)).unwrap();
    a.ticks(2);
    assert!(flag(&mut a, restored, actor_flags::TAMED));
    assert_eq!(
        a.world().get::<PetOwner>(restored),
        Some(&PetOwner {
            player: None,
            native_id,
            online: None
        })
    );
    empty_hand(&mut a);
    a.interact(restored);
    assert!(a.world().get::<Sitting>(restored).is_none());
    let saved = decode(&encode_for_tests(a.world(), restored));
    assert_eq!(saved.get("OwnerNew"), Some(&NBTTag::Long(native_id.into())));
    assert!(!saved.contains_key("OwnerUUID"));
}

/// `OwnerNew` as BDS has it, the unique id of the owner: BDS drops our own tag with
/// its first save, and the pet still knows its owner afterwards. Nobody else's id
/// does.
#[test]
fn a_pet_knows_its_owner_by_the_id_bds_keeps() {
    let mut a = yard(22, GameMode::Survival);
    let player = a.player;
    let id = PlayerUniqueId(-4_294_967_295);
    a.world().entity_mut(player).insert(id);
    let wolf = pet_wolf(&mut a, GROUND);
    a.ticks(1);
    let nbt = encode_for_tests(a.world(), wolf);
    a.world().despawn(wolf);
    let mut fields = decode(&nbt);
    assert_eq!(fields.get("OwnerNew"), Some(&NBTTag::Long(id.0.into())));
    fields.remove("OwnerUUID").expect("ours, too");
    let as_bds_saves_it = encode(fields.clone());

    let wolf = restore_mob(a.world(), &as_bds_saves_it).unwrap();
    a.ticks(1);
    assert!(pets::owns(a.world(), player, wolf));
    let saved = decode(&encode_for_tests(a.world(), wolf));
    assert!(saved.contains_key("OwnerUUID"), "known again");
    a.world().despawn(wolf);

    a.world().entity_mut(player).insert(PlayerUniqueId(7));
    let wolf = restore_mob(a.world(), &as_bds_saves_it).unwrap();
    a.ticks(1);
    assert!(!pets::owns(a.world(), player, wolf), "somebody else");
    let saved = decode(&encode_for_tests(a.world(), wolf));
    assert_eq!(saved.get("OwnerNew"), Some(&NBTTag::Long(id.0.into())));
    a.world().despawn(wolf);

    // A pet of an older world of ours gets the id as soon as its owner is here.
    let account = a.world().get::<PlayerUuid>(player).unwrap().0;
    fields.insert("OwnerNew".into(), NBTTag::Long((-1i64).into()));
    fields.insert(
        "OwnerUUID".into(),
        NBTTag::String(tag::String(account.to_string())),
    );
    let wolf = restore_mob(a.world(), &encode(fields)).unwrap();
    a.ticks(1);
    let saved = decode(&encode_for_tests(a.world(), wolf));
    assert_eq!(saved.get("OwnerNew"), Some(&NBTTag::Long(7i64.into())));
}
