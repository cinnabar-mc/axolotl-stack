//! The shulker and its bullet: its summon against BDS 1.26.51's, and what the
//! shell, the shot and the colours do. No capture shows a shulker act; the rules
//! are in `mob::life::shulker` and `entity::projectile::homing`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    ActorRuntimeId, EnumsItemUseOnActorInventoryTransactionActionType as ActionType,
    ItemUseOnActorInventoryTransaction,
};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids};
use unastar_data::actor_components::body::ActorDamageCause;

use super::drowned::pool;
use super::facets::{Arena, SURFACE, arena_of};
use super::hostile::{assert_add_actor_matches, native};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    AirSupply, EffectType, Effects, GameMode, Health, Position, RuntimeId, Velocity,
};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::ranged::shoot;
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::interaction::actions::MobActionQueue;
use crate::entity::mob::life::shulker::{Shell, is_shut, teleport};
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::state::{AttackTarget, Dead};
use crate::entity::mob::*;
use crate::entity::projectile::ProjectileFlight;
use crate::entity::riding::{Boarding, mount, mount_of};
use crate::world::rules::{Difficulty, GameRules};

const SHULKER: &str = "minecraft:shulker";
const BULLET: &str = "minecraft:shulker_bullet";
const ARROW: &str = "minecraft:arrow";
const COW: &str = "minecraft:cow";

const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
/// More health than any test takes.
const TOUGH: f32 = 10_000.0;

/// A flat arena without natural spawning.
fn quiet(seed: u64, mode: GameMode) -> Arena {
    let mut a = arena_of(seed, Difficulty::Normal, mode, 2, |_| None);
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    a
}

fn shulker(a: &mut Arena, feet: DVec3) -> Entity {
    spawn_mob(a.world(), SHULKER, feet, 0.0, SpawnCause::Spawned)
        .unwrap_or_else(|error| panic!("{SHULKER}: {error}"))
}

/// A mob without its AI that outlives the test.
fn dummy(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    a.world()
        .entity_mut(mob)
        .remove::<MobBrain>()
        .insert(Health::new(TOUGH));
    mob
}

/// `mob`, a dummy, opens its shell all the way for `target`.
fn open_for(a: &mut Arena, mob: Entity, target: Entity) {
    a.world().entity_mut(mob).insert(AttackTarget(target));
    a.ticks(25);
    assert_eq!(peek(a, mob), 100);
}

fn data(a: &mut Arena, mob: Entity, key: u32) -> i32 {
    a.world()
        .get::<EntityMetadata>(mob)
        .unwrap()
        .int(key)
        .unwrap()
}

fn peek(a: &mut Arena, mob: Entity) -> i32 {
    data(a, mob, ids::PEEK_ID)
}

fn face(a: &mut Arena, mob: Entity) -> u8 {
    a.world().get::<Shell>(mob).unwrap().face as u8
}

fn lost(a: &mut Arena, actor: Entity) -> f32 {
    let health = a.world().get::<Health>(actor).unwrap();
    health.max - health.current
}

fn hit(damage: f32, cause: ActorDamageCause) -> combat::Hit {
    combat::Hit {
        damage,
        cause,
        attacker: None,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

fn all(a: &mut Arena, identifier: &str) -> Vec<Entity> {
    let world = a.world();
    world
        .query::<(Entity, &MobKind)>()
        .iter(world)
        .filter(|(_, kind)| kind.0.identifier.as_ref() == identifier)
        .map(|(entity, _)| entity)
        .collect()
}

fn sounds(packets: &[McpePacketData]) -> Vec<String> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) => Some(sound.sound_event.to_string()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_summoned_shulkers_add_actor_matches_bds() {
    let mut a = quiet(1, GameMode::Creative);
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/shulker.bin"
    ));
    let at = &native.position;
    let feet = DVec3::new(f64::from(at.x), f64::from(at.y), f64::from(at.z));
    let mob = shulker(&mut a, feet);
    assert_eq!(a.world().get::<Velocity>(mob).unwrap().0, DVec3::ZERO);
    assert_add_actor_matches(a.world(), SHULKER, mob, &native);
}

/// `peek`, `physics`, `movement`: an idle shulker opens a third of the way now and
/// then and shuts again, is heard doing both, and nothing moves it.
#[test]
fn an_idle_shulker_looks_around_and_stays_where_it_is() {
    let mut a = quiet(2, GameMode::Creative);
    let mob = shulker(&mut a, GROUND);
    a.ticks(1);
    a.packets();
    let mut seen = Vec::new();
    for _ in 0..1000 {
        a.world().get_mut::<Velocity>(mob).unwrap().0 = DVec3::new(0.4, 0.4, 0.4);
        a.ticks(1);
        assert_eq!(a.feet(mob), GROUND);
        let now = peek(&mut a, mob);
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    assert!(seen.len() >= 4, "{seen:?}");
    assert!(seen.iter().all(|peek| [0, 30].contains(peek)), "{seen:?}");
    let heard = sounds(&a.packets());
    for sound in ["shulker.open", "shulker.close"] {
        assert!(heard.iter().any(|name| name == sound), "no {sound}");
    }
}

/// `behavior.ranged_attack`, `behavior.nearest_attackable_target`, `shooter`, the
/// bullet's `homing`, `impact_damage` and `mob_effect`: a shulker opens for a
/// player 8 blocks away, and its bullet finds them, takes 4 health and lifts them.
#[test]
fn a_shulkers_bullet_finds_the_player_and_lifts_them() {
    let mut a = quiet(3, GameMode::Survival);
    a.move_player(GROUND + DVec3::X * 8.0);
    let player = a.player;
    let mob = shulker(&mut a, GROUND);
    let mut shot = false;
    for _ in 0..3000 {
        a.ticks(1);
        shot |= !all(&mut a, BULLET).is_empty();
        let world = a.world();
        let lifted = world
            .get::<Effects>(player)
            .is_some_and(|effects| effects.has(EffectType::LEVITATION));
        if lifted {
            assert!(shot, "lifted without a bullet");
            assert_eq!(lost(&mut a, player), 4.0);
            assert_eq!(
                a.world().get::<AttackTarget>(mob).map(|target| target.0),
                Some(player)
            );
            assert_eq!(peek(&mut a, mob), 100);
            assert_eq!(a.feet(mob), GROUND);
            return;
        }
    }
    panic!("no bullet hit in 3000 ticks (shot: {shot})");
}

/// Out of the shooter's reach a player is safe, and so is one in creative.
#[test]
fn a_shulker_leaves_far_and_creative_players_alone() {
    for (mode, away) in [(GameMode::Creative, 6.0), (GameMode::Survival, 24.0)] {
        let mut a = quiet(4, mode);
        a.move_player(GROUND + DVec3::X * away);
        shulker(&mut a, GROUND);
        for _ in 0..200 {
            a.ticks(1);
            assert!(all(&mut a, BULLET).is_empty(), "{mode:?} at {away}");
        }
    }
}

/// `destroy_on_hurt`: a player's hit breaks a bullet in reach, and only there.
#[test]
fn a_player_breaks_a_bullet_in_reach() {
    for (away, breaks) in [(2.0, true), (12.0, false)] {
        let mut a = quiet(5, GameMode::Survival);
        a.move_player(GROUND);
        let player = a.player;
        let at = GROUND + DVec3::new(away, 1.0, 0.0);
        let bullet = spawn_mob(a.world(), BULLET, at, 0.0, SpawnCause::Spawned).unwrap();
        let id = a.world().get::<RuntimeId>(bullet).unwrap().0;
        a.packets();
        a.world().resource_mut::<MobActionQueue>().0.push((
            player,
            ItemUseOnActorInventoryTransaction {
                runtime_id: ActorRuntimeId {
                    actor_runtime_id: id as u64,
                },
                action_type: ActionType::Attack,
                ..Default::default()
            },
        ));
        a.ticks(1);
        assert_eq!(a.world().get_entity(bullet).is_err(), breaks, "{away}");
        let crit = a.packets().iter().any(|packet| {
            matches!(packet, McpePacketData::LevelEventPacket(event)
                if (event.event_id, event.data) == (2009, 3))
        });
        assert_eq!(crit, breaks, "{away}");
    }
}

/// A bullet spares the shulker that shot it until it has left it, then may hit it.
/// (Shot at its own shooter it flies off first, and comes back.)
#[test]
fn a_bullet_hits_its_own_shooter_once_it_has_left_it() {
    let mut a = quiet(6, GameMode::Creative);
    let cow = dummy(&mut a, COW, GROUND + DVec3::new(-10.0, 0.0, -10.0));
    let mob = dummy(&mut a, SHULKER, GROUND);
    for _ in 0..40 {
        open_for(&mut a, mob, cow);
        let home = a.feet(mob);
        shoot(a.world(), mob, mob);
        let bullet = all(&mut a, BULLET)[0];
        let mut farthest = 0.0f64;
        for _ in 0..600 {
            a.ticks(1);
            if lost(&mut a, mob) > 0.0 {
                assert_eq!(lost(&mut a, mob), 4.0);
                assert!(farthest > 1.0, "it never left: {farthest}");
                return;
            }
            if a.world().get_entity(bullet).is_err() {
                break;
            }
            farthest = farthest.max(a.feet(bullet).distance(home));
        }
        if let Ok(bullet) = a.world().get_entity_mut(bullet) {
            bullet.despawn();
        }
    }
    panic!("no bullet came back in 40 shots");
}

/// The levitation of a bullet that broke its target finds nobody to lift.
#[test]
fn a_bullet_that_breaks_a_boat_lifts_nobody() {
    let mut a = quiet(7, GameMode::Creative);
    let mob = dummy(&mut a, SHULKER, GROUND);
    let at = GROUND + DVec3::X * 3.0;
    let boat = spawn_mob(a.world(), "minecraft:boat", at, 0.0, SpawnCause::Spawned).unwrap();
    for _ in 0..12 {
        let world = a.world();
        let bullet = spawn_mob(world, BULLET, at + DVec3::Y, 0.0, SpawnCause::Spawned).unwrap();
        world.get_mut::<ProjectileFlight>(bullet).unwrap().owner = Some(mob);
        world
            .entity_mut(bullet)
            .insert(Velocity(DVec3::NEG_Y * 0.8));
        a.ticks(3);
        if a.world().get_entity(boat).is_err() {
            return;
        }
    }
    panic!("the boat never broke");
}

/// A bullet that reaches nothing does not fly for good.
#[test]
fn a_bullet_ends_after_a_minute() {
    let mut a = quiet(18, GameMode::Creative);
    let mob = dummy(&mut a, SHULKER, GROUND);
    let cow = dummy(&mut a, COW, GROUND + DVec3::X * 20.0);
    shoot(a.world(), mob, cow);
    a.ticks(3);
    assert_eq!(all(&mut a, BULLET).len(), 1);
    a.world().resource_mut::<TickCounter>().current += 1200;
    a.ticks(1);
    assert!(all(&mut a, BULLET).is_empty());
    assert_eq!(lost(&mut a, cow), 0.0);
}

/// An arrow of nobody flies at `mob` from three blocks east.
fn arrow_at(a: &mut Arena, mob: Entity) {
    let from = a.feet(mob) + DVec3::new(3.0, 0.5, 0.0);
    let arrow = spawn_mob(a.world(), ARROW, from, 0.0, SpawnCause::Spawned).unwrap();
    a.world()
        .entity_mut(arrow)
        .insert(Velocity(DVec3::NEG_X * 2.0));
    a.ticks(4);
}

/// Tick until `mob` has been shut for ten ticks, its lid down.
fn wait_until_shut(a: &mut Arena, mob: Entity) {
    let mut shut = 0;
    for _ in 0..2000 {
        a.ticks(1);
        shut = if peek(a, mob) == 0 { shut + 1 } else { 0 };
        if shut == 10 {
            return;
        }
    }
    panic!("it never shut");
}

/// Shut, a shulker takes no arrow and little of a blow; open, all of both.
#[test]
fn a_shut_shell_turns_arrows_away_and_softens_blows() {
    let mut a = quiet(8, GameMode::Creative);
    let cow = dummy(&mut a, COW, GROUND + DVec3::new(-10.0, 0.0, -10.0));
    let mob = dummy(&mut a, SHULKER, GROUND);
    // Now and then it looks around just as the arrow comes.
    let turned_away = (0..20).any(|_| {
        wait_until_shut(&mut a, mob);
        let before = lost(&mut a, mob);
        arrow_at(&mut a, mob);
        let stayed_shut = peek(&mut a, mob) == 0;
        if stayed_shut {
            assert_eq!(lost(&mut a, mob), before);
        }
        stayed_shut
    });
    assert!(turned_away, "it was never shut for an arrow");

    let blow = hit(10.0, ActorDamageCause::EntityAttack);
    // The hurt timer of an arrow that hit runs out too.
    wait_until_shut(&mut a, mob);
    let softened = combat::hurt_mob(a.world(), mob, blow);
    assert!(softened > 0.0 && softened < 5.0, "{softened}");

    open_for(&mut a, mob, cow);
    assert_eq!(combat::hurt_mob(a.world(), mob, blow), 10.0);
    let before = lost(&mut a, mob);
    a.ticks(20);
    arrow_at(&mut a, mob);
    assert!(lost(&mut a, mob) > before);
}

/// Boats pull shulkers in. In one the shell opens for a target and shields no
/// more, as anywhere, and a shulker that teleports is out of the boat.
#[test]
fn a_shulker_in_a_boat_opens_and_teleports_out() {
    let mut a = quiet(19, GameMode::Creative);
    let cow = dummy(&mut a, COW, GROUND + DVec3::new(-10.0, 0.0, -10.0));
    let mob = dummy(&mut a, SHULKER, GROUND + DVec3::Z * 4.0);
    let world = a.world();
    let boat = spawn_mob(world, "minecraft:boat", GROUND, 0.0, SpawnCause::Spawned).unwrap();
    mount(world, mob, boat, Boarding::Placed).unwrap();
    assert!(is_shut(world, mob));

    open_for(&mut a, mob, cow);
    assert_eq!(mount_of(a.world(), mob), Some(boat));
    let blow = hit(10.0, ActorDamageCause::EntityAttack);
    assert_eq!(combat::hurt_mob(a.world(), mob, blow), 10.0);

    assert!((0..500).any(|_| teleport(a.world(), mob)));
    assert_eq!(mount_of(a.world(), mob), None);
    let feet = a.feet(mob);
    assert_eq!(feet, feet.floor() + DVec3::new(0.5, 0.0, 0.5));
}

/// `peek`, persistence of the side: a shulker whose block goes turns to another
/// that holds it, and teleports when there is none.
#[test]
fn a_shulker_whose_block_goes_turns_or_teleports() {
    let mut a = quiet(9, GameMode::Creative);
    let cell = IVec3::new(0, 65, 0);
    a.set_block(cell - IVec3::Y, "minecraft:stone");
    a.set_block(cell + IVec3::X, "minecraft:stone");
    let feet = GROUND + DVec3::Y;
    let mob = shulker(&mut a, feet);
    a.ticks(3);
    assert_eq!((a.feet(mob), face(&mut a, mob)), (feet, 0));

    a.set_block(cell - IVec3::Y, "minecraft:air");
    a.ticks(1);
    assert_eq!((a.feet(mob), face(&mut a, mob)), (feet, 5));
    a.packets();

    a.set_block(cell + IVec3::X, "minecraft:air");
    for _ in 0..200 {
        a.ticks(1);
        if a.feet(mob) != feet {
            break;
        }
    }
    let there = a.feet(mob);
    assert!(there != feet, "it hangs in the air");
    assert!((there - feet).abs().max_element() <= 8.0, "{there}");
    assert!(sounds(&a.packets()).iter().any(|name| name == "teleport"));
    // It found a place that holds it: it stays there.
    a.ticks(20);
    assert_eq!(a.feet(mob), there);
}

/// In the air with nothing within its reach to hold it a shulker stays.
#[test]
fn a_shulker_with_nothing_to_hold_it_hangs_in_the_air() {
    let mut a = quiet(10, GameMode::Creative);
    let far = DVec3::new(0.5, 200.0, 0.5);
    let mob = shulker(&mut a, far);
    a.ticks(40);
    assert_eq!(a.feet(mob), far);
}

/// A hit that leaves a shulker under half its health may make it teleport; above
/// that none does.
#[test]
fn only_a_weak_shulker_teleports_from_hits() {
    for (health, flees) in [(30.0, false), (14.0, true)] {
        let mut a = quiet(11, GameMode::Creative);
        let mob = shulker(&mut a, GROUND);
        a.world().get_mut::<Health>(mob).unwrap().current = health;
        for _ in 0..60 {
            // `override` ignores the hurt timer.
            combat::hurt_mob(a.world(), mob, hit(0.1, ActorDamageCause::Override));
        }
        assert_eq!(a.feet(mob) != GROUND, flees, "at {health}");
    }
}

/// A bullet of `shooter` flies into the opening of `mob`'s shell.
fn bullet_into(a: &mut Arena, mob: Entity, shooter: Entity) {
    let middle = a.feet(mob) + DVec3::Y * 0.5;
    let world = a.world();
    let out = -world.get::<Shell>(mob).unwrap().face.offset().as_dvec3();
    let from = middle + out * 1.2;
    let bullet = spawn_mob(world, BULLET, from, 0.0, SpawnCause::Spawned).unwrap();
    world.get_mut::<ProjectileFlight>(bullet).unwrap().owner = Some(shooter);
    world.entity_mut(bullet).insert(Velocity(-out));
    a.ticks(2);
}

/// A bullet that hits an open shulker makes it teleport and leaves another of its
/// colour in its place, but never many of them.
#[test]
fn bullets_multiply_open_shulkers_within_bounds() {
    let mut a = quiet(12, GameMode::Creative);
    let cow = dummy(&mut a, COW, GROUND + DVec3::new(-20.0, 0.0, -20.0));
    let shooter = dummy(&mut a, SHULKER, GROUND + DVec3::X * 6.0);
    let mob = dummy(&mut a, SHULKER, GROUND);
    let red = {
        let world = a.world();
        world
            .get::<MobKind>(mob)
            .unwrap()
            .0
            .events
            .event("minecraft:turn_red")
    };
    events::fire_event(a.world(), mob, &red.unwrap(), None).unwrap();
    apply_pending_definitions(a.world());

    for _ in 0..200 {
        let from = a.feet(mob);
        open_for(&mut a, mob, cow);
        bullet_into(&mut a, mob, shooter);
        let new = all(&mut a, SHULKER)
            .into_iter()
            .find(|other| ![shooter, mob].contains(other));
        if let Some(new) = new {
            assert!(a.feet(mob) != from, "the one that was hit went away");
            assert_eq!(a.feet(new), from);
            assert_eq!(data(&mut a, new, ids::VARIANT), 1);
            return;
        }
        assert_eq!(all(&mut a, SHULKER).len(), 2);
    }
    panic!("no new shulker in 200 hits");
}

/// Six shulkers together make no seventh.
#[test]
fn a_crowd_of_shulkers_makes_no_more() {
    let mut a = quiet(13, GameMode::Creative);
    let cow = dummy(&mut a, COW, GROUND + DVec3::new(-20.0, 0.0, -20.0));
    let mob = dummy(&mut a, SHULKER, GROUND);
    for x in 0..6 {
        dummy(
            &mut a,
            SHULKER,
            GROUND + DVec3::new(f64::from(x) - 3.0, 0.0, 3.0),
        );
    }
    for _ in 0..20 {
        a.world().entity_mut(mob).insert(Position(GROUND));
        open_for(&mut a, mob, cow);
        bullet_into(&mut a, mob, cow);
        assert_eq!(all(&mut a, SHULKER).len(), 7);
    }
}

/// `interact`, `variant`: a creative player colours a shulker with every dye, old
/// ones too, and keeps it; a survival player cannot.
#[test]
fn a_creative_player_dyes_a_shulker() {
    for mode in [GameMode::Creative, GameMode::Survival] {
        let mut a = quiet(14, mode);
        a.move_player(GROUND - DVec3::X * 2.0);
        let mob = dummy(&mut a, SHULKER, GROUND);
        assert_eq!(data(&mut a, mob, ids::VARIANT), 16);
        for (item, colour) in [
            ("black_dye", 0),
            ("red_dye", 1),
            ("green_dye", 2),
            ("brown_dye", 3),
            ("blue_dye", 4),
            ("purple_dye", 5),
            ("cyan_dye", 6),
            ("light_gray_dye", 7),
            ("gray_dye", 8),
            ("pink_dye", 9),
            ("lime_dye", 10),
            ("yellow_dye", 11),
            ("light_blue_dye", 12),
            ("magenta_dye", 13),
            ("orange_dye", 14),
            ("white_dye", 15),
            ("ink_sac", 0),
            ("cocoa_beans", 3),
            ("lapis_lazuli", 4),
            ("bone_meal", 15),
        ] {
            // A mob answers one click a tick.
            a.ticks(1);
            a.hold(&format!("minecraft:{item}"), 2);
            a.interact(mob);
            apply_pending_definitions(a.world());
            let shown = data(&mut a, mob, ids::VARIANT);
            let expected = if mode == GameMode::Creative {
                colour
            } else {
                16
            };
            assert_eq!(shown, expected, "{item} in {mode:?}");
        }
    }
}

/// A shulker comes back from its record on its side and in its colour.
#[test]
fn a_shulkers_record_keeps_its_side_and_colour() {
    let mut a = quiet(15, GameMode::Creative);
    let cell = IVec3::new(0, 66, 0);
    a.set_block(cell + IVec3::NEG_Z, "minecraft:stone");
    let feet = GROUND + DVec3::Y * 2.0;
    let mob = shulker(&mut a, feet);
    let blue = {
        let world = a.world();
        world
            .get::<MobKind>(mob)
            .unwrap()
            .0
            .events
            .event("minecraft:turn_blue")
    };
    events::fire_event(a.world(), mob, &blue.unwrap(), None).unwrap();
    a.ticks(3);
    assert_eq!((a.feet(mob), face(&mut a, mob)), (feet, 2));

    let record = encode_for_tests(a.world(), mob);
    a.world().despawn(mob);
    let mob = restore_mob(a.world(), &record).unwrap();
    assert_eq!((a.feet(mob), face(&mut a, mob)), (feet, 2));
    assert_eq!(data(&mut a, mob, ids::VARIANT), 4);
    a.ticks(20);
    assert_eq!((a.feet(mob), face(&mut a, mob)), (feet, 2));
}

/// `health`: 30, to the point.
#[test]
fn a_shulker_dies_of_its_authored_health() {
    let mut a = quiet(16, GameMode::Creative);
    let mob = shulker(&mut a, GROUND);
    let world = a.world();
    combat::hurt_mob(world, mob, hit(29.0, ActorDamageCause::Override));
    assert!(world.get::<Dead>(mob).is_none());
    combat::hurt_mob(world, mob, hit(1.0, ActorDamageCause::Override));
    assert!(world.get::<Dead>(mob).is_some());
}

/// `breathable`: held under water without its shell, which would take it out, it
/// loses a tick of air a tick.
#[test]
fn a_shulker_runs_out_of_air_under_water() {
    let mut a = pool(17, GameMode::Creative, false);
    let feet = DVec3::new(8.5, SURFACE + 1.0, 0.5);
    let mob = shulker(&mut a, feet);
    a.world().entity_mut(mob).remove::<(MobBrain, Shell)>();
    a.ticks(1);
    let full = a.world().get::<AirSupply>(mob).unwrap().current_ticks;
    assert_eq!(full, 300);
    a.ticks(5);
    let left = a.world().get::<AirSupply>(mob).unwrap().current_ticks;
    assert_eq!(left, full - 5);
}
