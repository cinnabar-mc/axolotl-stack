//! The ender dragon through whole fights on a floor of the test's: its native
//! `AddActor`, its rounds and landings, its breath and fireballs, what hurts and
//! heals it, what it breaks, its death; and the dragon egg. No capture shows a
//! dragon act, so all but the `AddActor` is checked against its definition's
//! groups and the published numbers of its goals. How it steers and where its
//! parts are has tests next to the code.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    BlockPos, DataItemEntryPayload, EnumsActorEvent, EnumsBossEventUpdateType as BarEvent,
    EnumsPlayerActionType,
};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, arena_of, block};
use super::hostile::{assert_add_actor_matches, native};
use crate::entity::components::{GameMode, Health, MainInventory, Position, Rotation, Velocity};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::dragon::{
    self, Dragon, FIRST_EXPERIENCE, HealsDragons, LATER_EXPERIENCE, Phase, Stage,
};
use crate::entity::mob::components::dragon::{DragonHoldingPattern, DragonLanding};
use crate::entity::mob::components::{KnockbackPower, OnDeath};
use crate::entity::mob::state::{Dead, LastHurt};
use crate::entity::mob::*;
use crate::entity::projectile::ProjectileFlight;
use crate::entity::projectile::cloud::{Breath, breathe};
use crate::entity::systems::BlockSource;
use crate::entity::xp_orb::XpOrb;
use crate::server::game::item_use::{ItemUseQueue, UseRequest};
use crate::server::game::packet_queues::{BlockAction, BlockPacketQueue};
use crate::world::rules::{Difficulty, GameRules};

const DRAGON: &str = "minecraft:ender_dragon";
const COW: &str = "minecraft:cow";
const FIREBALL: &str = "minecraft:dragon_fireball";
const CLOUD: &str = "minecraft:area_effect_cloud";
const CENTRE: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
/// In a hundred simulated fights a dragon never took longer than 3600 ticks to
/// come down to its perch.
const LONG: u32 = 9_000;

/// A floor wide enough for a dragon's rounds, without other spawns; its player
/// outlives the test. Mobs break no blocks unless the test turns `mobGriefing`
/// on.
fn island(seed: u64, mode: GameMode) -> Arena {
    let mut a = arena_of(seed, Difficulty::Normal, mode, 5, |_| None);
    let player = a.player;
    let world = a.world();
    let mut rules = world.resource_mut::<GameRules>();
    rules.do_mob_spawning = false;
    rules.mob_griefing = false;
    world.entity_mut(player).insert(Health::new(100_000.0));
    a
}

fn phase(a: &mut Arena, dragon: Entity) -> Phase {
    a.world().get::<Dragon>(dragon).unwrap().phase()
}

/// Tick at most [`LONG`] ticks until `wanted`; whether it came.
fn until(a: &mut Arena, mut wanted: impl FnMut(&mut Arena) -> bool) -> bool {
    (0..LONG).any(|_| {
        a.ticks(1);
        wanted(a)
    })
}

/// A dragon that just came down onto its perch.
fn perched(a: &mut Arena) -> Entity {
    let dragon = a.adult(DRAGON, CENTRE + DVec3::Y * 20.0);
    let down = until(a, |a| phase(a, dragon).perched());
    assert!(down, "{:?}", phase(a, dragon));
    dragon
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

/// A mob without its AI that outlives the test.
fn tough(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    a.world()
        .entity_mut(mob)
        .remove::<ai::MobBrain>()
        .insert(Health::new(10_000.0));
    mob
}

/// The radius the viewers of a cloud are told.
fn radius(a: &mut Arena, cloud: Entity) -> f32 {
    let metadata = a.world().get::<EntityMetadata>(cloud).unwrap();
    match metadata.get(ids::DATA_RADIUS) {
        Some(DataItemEntryPayload::DataItemFloatPayload(radius)) => radius.value,
        other => panic!("{other:?}"),
    }
}

fn health(a: &mut Arena, mob: Entity) -> f32 {
    a.world().get::<Health>(mob).unwrap().current
}

fn sits(a: &mut Arena, dragon: Entity) -> bool {
    let flags = a.world().get::<ActorFlags>(dragon).unwrap();
    flags.get(actor_flags::SITTING).unwrap()
}

fn hit(damage: f32, cause: ActorDamageCause, attacker: Option<Entity>) -> combat::Hit {
    combat::Hit {
        damage,
        cause,
        attacker,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

fn block_name(a: &mut Arena, pos: IVec3) -> String {
    let world = a.world();
    let state = world.block_at(pos).unwrap();
    let entry = world.registry().get_by_runtime_id(state).unwrap();
    entry.string_id.clone()
}

/// `health`, `movement`, `collision_box`, `fire_immune` and the native actor data
/// against the BDS summon.
#[test]
fn a_dragons_add_actor_matches_the_native_summon() {
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/ender_dragon.bin"
    ));
    let mut a = island(1, GameMode::Creative);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    let dragon = a.adult(DRAGON, feet);
    assert_add_actor_matches(a.world(), DRAGON, dragon, &native);
}

/// `behavior.dragonholdingpattern`, `behavior.dragonlanding`,
/// `behavior.dragonscanning`, `behavior.dragontakeoff`, `on_start_landing`,
/// `on_start_takeoff`, `flying_speed`: a dragon nobody disturbs flies around the
/// place it appeared at, comes down there with its sitting group, and with nobody
/// near leaves after five seconds, its flying group back.
#[test]
fn a_dragon_flies_rounds_perches_and_leaves_again() {
    let mut a = island(2, GameMode::Creative);
    let dragon = a.adult(DRAGON, CENTRE + DVec3::Y * 20.0);
    a.ticks(2);
    assert_eq!(phase(&mut a, dragon), Phase::Circling);
    let (mut highest, mut farthest) = (0.0f64, 0.0f64);
    let down = until(&mut a, |a| {
        let feet = a.feet(dragon);
        highest = highest.max(feet.y);
        farthest = farthest.max((feet - CENTRE).with_y(0.0).length());
        phase(a, dragon).perched()
    });
    assert!(down && highest > SURFACE + 8.0, "{down}, up to {highest}");
    assert!((25.0..90.0).contains(&farthest), "{farthest} blocks away");
    let perch = a.feet(dragon);
    assert!(perch.distance(CENTRE) < 1.0, "{perch}");
    assert!(sits(&mut a, dragon));
    assert!(a.world().get::<DragonLanding>(dragon).is_some());
    assert!(a.world().get::<DragonHoldingPattern>(dragon).is_none());

    a.ticks(90);
    assert_eq!(a.feet(dragon), perch, "it sits still");
    a.ticks(20);
    assert!(!phase(&mut a, dragon).perched() && !sits(&mut a, dragon));
    assert!(a.world().get::<DragonHoldingPattern>(dragon).is_some());
    let up = until(&mut a, |a| phase(a, dragon) == Phase::Circling);
    assert!(up, "{:?}", phase(&mut a, dragon));
    let feet = a.feet(dragon);
    assert!(feet.distance(CENTRE) > 9.0, "{feet}");
}

/// `behavior.dragonflaming`: with a player near its perch it breathes four times,
/// ten seconds apart, and takes off. Each breath leaves a cloud that harms who is
/// in it, not the dragon, and that fills a bottle.
#[test]
fn a_perched_dragon_breathes_four_clouds_that_can_be_bottled() {
    let mut a = island(3, GameMode::Survival);
    a.move_player(CENTRE + DVec3::X * 14.0);
    let dragon = perched(&mut a);
    a.packets();
    // Its fireballs left some on the way.
    let before = all(&mut a, CLOUD);
    let mut clouds: Vec<(Entity, u32)> = Vec::new();
    let mut cow = None;
    let mut harmed = false;
    for tick in 0..1200 {
        a.ticks(1);
        for cloud in all(&mut a, CLOUD) {
            let known = clouds.iter().any(|(known, _)| *known == cloud);
            if known || before.contains(&cloud) {
                continue;
            }
            clouds.push((cloud, tick));
            assert_eq!(radius(&mut a, cloud), 5.0);
            if cow.is_none() {
                let at = a.feet(cloud);
                assert_eq!(at.y, SURFACE, "it lies on the ground");
                cow = Some(tough(&mut a, COW, at));
            }
        }
        if let Some(cow) = cow {
            let hurt = a.world().get::<LastHurt>(cow);
            harmed |= hurt.is_some_and(|hurt| hurt.cause == ActorDamageCause::Magic);
        }
        if !phase(&mut a, dragon).perched() {
            break;
        }
    }
    assert_eq!(clouds.len(), 4, "{clouds:?}");
    for pair in clouds.windows(2) {
        let apart = pair[1].1 - pair[0].1;
        assert!((200..=240).contains(&apart), "{clouds:?}");
    }
    let puffs = a
        .packets()
        .into_iter()
        .filter(|packet| {
            matches!(packet, McpePacketData::ActorEventPacket(event)
                if event.event_id == EnumsActorEvent::Puke)
        })
        .count();
    assert_eq!(puffs, 4);
    assert!(harmed, "the cloud harms who is in it");
    assert_eq!(health(&mut a, dragon), 200.0);
}

/// `minecraft:glass_bottle` used beside a dragon's cloud becomes dragon's breath
/// and takes half a block off the cloud; away from it nothing happens.
#[test]
fn a_bottle_takes_breath_from_a_dragons_cloud() {
    let mut a = island(4, GameMode::Survival);
    let player = a.player;
    let dragon = a.adult(DRAGON, CENTRE + DVec3::Y * 40.0);
    let breath = Breath {
        radius: 5.0,
        ticks: 400,
        colour: -1,
    };
    let at = CENTRE + DVec3::X * 30.0;
    breathe(a.world(), dragon, at, &breath);
    let cloud = all(&mut a, CLOUD)[0];
    a.hold("minecraft:glass_bottle", 2);
    let fill = |a: &mut Arena, away: f64| {
        a.move_player(at + DVec3::Z * away);
        let mut uses = a.world().get_resource_or_init::<ItemUseQueue>();
        uses.0.push((player, UseRequest::UseAir));
        a.ticks(1);
        let slots = a.world().get::<MainInventory>(player).unwrap();
        let count = |name: &str| -> u32 {
            let named = slots.0.slots().iter().filter(|s| s.item_id() == name);
            named.map(|stack| u32::from(stack.count)).sum()
        };
        (
            count("minecraft:glass_bottle"),
            count("minecraft:dragon_breath"),
        )
    };
    assert_eq!(fill(&mut a, 9.0), (2, 0), "out of reach");
    assert_eq!(fill(&mut a, 6.0), (1, 1));
    assert_eq!(fill(&mut a, 6.0), (0, 2));
    assert_eq!(radius(&mut a, cloud), 4.0);
}

/// `behavior.dragonstrafeplayer`, `shooter` and `dragon_fireball`'s `projectile`:
/// it spits a fireball at a player, which breaks into a cloud of its breath.
#[test]
fn a_dragon_spits_fireballs_that_leave_clouds() {
    let mut a = island(5, GameMode::Survival);
    let dragon = a.adult(DRAGON, CENTRE + DVec3::Y * 20.0);
    let mut fireball = None;
    let spat = until(&mut a, |a| {
        fireball = all(a, FIREBALL).first().copied();
        fireball.is_some()
    });
    assert!(spat, "{:?}", phase(&mut a, dragon));
    let fireball = fireball.unwrap();
    let flight = *a.world().get::<ProjectileFlight>(fireball).unwrap();
    assert_eq!(flight.owner, Some(dragon));
    let speed = a.world().get::<Velocity>(fireball).unwrap().0.length();
    assert!((1.0..1.6).contains(&speed), "{speed}: its power is 1.3");
    assert_eq!(phase(&mut a, dragon), Phase::Circling, "and flies on");
    let burst = (0..200).any(|_| {
        a.ticks(1);
        a.world().get_entity(fireball).is_err()
    });
    assert!(burst);
    let clouds = all(&mut a, CLOUD);
    assert!(!clouds.is_empty());
    assert_eq!(radius(&mut a, clouds[0]), 6.0);
}

/// `behavior.dragonchargeplayer`: with nobody near its perch, it charges at a
/// player farther off, fast, and flies on once it was there.
#[test]
fn a_dragon_leaves_its_perch_charging_at_a_far_player() {
    let mut a = island(6, GameMode::Survival);
    a.move_player(CENTRE + DVec3::X * 45.0);
    let dragon = perched(&mut a);
    let charging = until(&mut a, |a| {
        matches!(phase(a, dragon), Phase::Charging { .. })
    });
    assert!(charging, "{:?}", phase(&mut a, dragon));
    let mut nearest = f64::INFINITY;
    let over = until(&mut a, |a| {
        nearest = nearest.min(a.feet(dragon).distance(CENTRE + DVec3::X * 45.0));
        phase(a, dragon) == Phase::Circling
    });
    assert!(over && nearest < 12.0, "{over}, {nearest} blocks off");
}

/// A blow on the head counts in full, one on the body a quarter and one more.
/// Mobs, falls and fire do nothing, explosions do, and a player who reaches its
/// box but none of its parts misses.
#[test]
fn what_hurts_a_dragon_depends_on_who_hits_it_where() {
    let mut a = island(7, GameMode::Survival);
    a.hold("minecraft:diamond_sword", 1);
    let player = a.player;
    // At yaw 0 it looks north: its head is 6.5 blocks that way.
    let eye = |x: f64, y: f64, z: f64| CENTRE + DVec3::new(x, y, z);
    let mut blow = |from: DVec3, yaw: f32, pitch: f32| {
        let dragon = a.adult(DRAGON, CENTRE);
        let world = a.world();
        world
            .entity_mut(player)
            .insert((Position(from), Rotation::new(yaw, pitch)));
        combat::player_attack(world, player, dragon, &Default::default());
        let lost = 200.0 - world.get::<Health>(dragon).unwrap().current;
        world.despawn(dragon);
        lost
    };
    let head = blow(eye(0.0, 0.5, -10.0), 0.0, 0.0);
    let body = blow(eye(0.0, 6.0, -0.5), 0.0, 90.0);
    assert!(head > 5.0, "{head}");
    assert!((body - (head / 4.0 + 1.0)).abs() < 1.0e-4, "{body}, {head}");
    // Five blocks from its box, 13 wide, but farther from its neck.
    let aside = blow(eye(-6.4, 0.2, -11.5), 0.0, 0.0);
    assert_eq!(aside, 0.0);

    let dragon = a.adult(DRAGON, CENTRE);
    let cow = a.adult(COW, CENTRE + DVec3::X * 30.0);
    use ActorDamageCause as Cause;
    for (cause, by, lost) in [
        (Cause::EntityAttack, Some(cow), 0.0),
        (Cause::Projectile, Some(cow), 0.0),
        (Cause::Fall, None, 0.0),
        (Cause::Lava, None, 0.0),
        (Cause::Suffocation, None, 0.0),
        (Cause::EntityExplosion, None, 6.0),
        (Cause::Override, None, 20.0),
    ] {
        let world = a.world();
        world.entity_mut(dragon).remove::<combat::HurtTimer>();
        let lost_now = combat::hurt_mob(world, dragon, hit(20.0, cause, by));
        assert_eq!(lost_now, lost, "{cause:?}");
    }
}

/// On its perch a dragon shrugs off arrows, and flies up once it lost a quarter
/// of its health.
#[test]
fn a_perched_dragon_shrugs_off_arrows_and_is_driven_off_by_blows() {
    let mut a = island(8, GameMode::Creative);
    let player = a.player;
    let dragon = perched(&mut a);
    let arrow = hit(20.0, ActorDamageCause::Projectile, Some(player));
    assert_eq!(combat::hurt_mob(a.world(), dragon, arrow), 0.0);
    for (damage, stays) in [(100.0, true), (100.0, false)] {
        let world = a.world();
        world.entity_mut(dragon).remove::<combat::HurtTimer>();
        let blow = hit(damage, ActorDamageCause::EntityAttack, Some(player));
        assert_eq!(combat::hurt_mob(world, dragon, blow), 26.0);
        a.ticks(1);
        assert_eq!(phase(&mut a, dragon).perched(), stays);
    }
    let arrow = hit(20.0, ActorDamageCause::Projectile, Some(player));
    a.world().entity_mut(dragon).remove::<combat::HurtTimer>();
    assert_eq!(combat::hurt_mob(a.world(), dragon, arrow), 6.0);
}

/// Crystals near it heal a dragon, a point every half second; the one that does
/// takes ten with it when it is destroyed, and the player who did it is next.
#[test]
fn crystals_heal_a_dragon_and_hurt_it_as_they_go() {
    let mut a = island(9, GameMode::Survival);
    let player = a.player;
    let dragon = a.adult(DRAGON, CENTRE + DVec3::Y * 20.0);
    let crystal = a.world().spawn((Position(CENTRE), HealsDragons)).id();
    a.world().get_mut::<Health>(dragon).unwrap().current = 100.0;
    // It stays with the dragon, so that it is always the one that heals it.
    let follow = |a: &mut Arena| {
        a.ticks(1);
        let feet = a.feet(dragon);
        a.world().get_mut::<Position>(crystal).unwrap().0 = feet;
    };
    for _ in 0..100 {
        follow(&mut a);
    }
    let healed = health(&mut a, dragon) - 100.0;
    assert!((3.0..=10.0).contains(&healed), "{healed}");
    let circling = (0..LONG).any(|_| {
        follow(&mut a);
        phase(&mut a, dragon) == Phase::Circling
    });
    assert!(circling);

    let before = health(&mut a, dragon);
    let world = a.world();
    dragon::crystal_destroyed(world, crystal, Some(player));
    world.despawn(crystal);
    assert_eq!(before - health(&mut a, dragon), 10.0);
    a.ticks(1);
    let after = phase(&mut a, dragon);
    assert!(
        matches!(after, Phase::Strafing { target, .. } if target == player),
        "{after:?}"
    );
}

/// A dragon breaks what its head, neck and body come through, without drops,
/// but not obsidian or bedrock, and nothing without `mobGriefing`. It hurts and
/// throws aside a cow that stands under it as it lands.
#[test]
fn a_landing_dragon_clears_its_perch_and_hurts_who_stands_there() {
    let cells = [
        (IVec3::new(1, 64, 1), "minecraft:dirt"),
        (IVec3::new(-1, 64, 0), "minecraft:oak_planks"),
        (IVec3::new(0, 64, 1), "minecraft:obsidian"),
        (IVec3::new(1, 64, -1), "minecraft:bedrock"),
    ];
    for griefing in [true, false] {
        let mut a = island(10, GameMode::Creative);
        a.world().resource_mut::<GameRules>().mob_griefing = griefing;
        let start = CENTRE + DVec3::X * 4.0;
        let cow = tough(&mut a, COW, start);
        for (pos, name) in cells {
            a.set_block(pos, name);
        }
        a.take_drops();
        let dragon = a.adult(DRAGON, CENTRE + DVec3::Y * 20.0);
        let struck = until(&mut a, |a| health(a, cow) < 10_000.0);
        assert!(struck, "{:?}", phase(&mut a, dragon));
        let cause = a.world().get::<LastHurt>(cow).map(|hurt| hurt.cause);
        assert_eq!(cause, Some(ActorDamageCause::EntityAttack));
        assert!(until(&mut a, |a| phase(a, dragon).perched()));
        for (index, (pos, name)) in cells.into_iter().enumerate() {
            let left = if griefing && index < 2 {
                "minecraft:air"
            } else {
                name
            };
            assert_eq!(block_name(&mut a, pos), left, "{griefing}");
        }
        let drops = a.take_drops();
        assert!(drops.is_empty(), "{drops:?}");
        assert!(a.feet(cow).distance(start) > 1.0, "thrown aside");
    }
}

/// `on_death`, `behavior.dragondeath`, `boss`: a dragon without health flies to
/// its centre and fades there for ten seconds, its bar still shown, while its
/// experience comes: 12,000 for a world's first, 500 for the others.
#[test]
fn a_dragon_dies_over_its_centre_and_leaves_its_experience() {
    for (fought, experience) in [(false, LATER_EXPERIENCE), (true, FIRST_EXPERIENCE)] {
        let mut a = island(11, GameMode::Creative);
        a.move_player(CENTRE + DVec3::X * 60.0);
        let dragon = a.adult(DRAGON, CENTRE + DVec3::new(40.0, 25.0, 0.0));
        let centre = if fought {
            let stage = Stage {
                centre: CENTRE,
                experience,
            };
            dragon::enter(a.world(), dragon, stage);
            CENTRE
        } else {
            CENTRE + DVec3::X * 40.0
        };
        a.ticks(30);
        assert!(a.world().get::<OnDeath>(dragon).is_some());
        let blow = hit(1000.0, ActorDamageCause::Override, None);
        combat::hurt_mob(a.world(), dragon, blow);
        assert!(a.world().get::<Dead>(dragon).is_some());
        a.packets();
        let mut fading = false;
        let mut ticks = 0;
        let gone = until(&mut a, |a| {
            let Some(state) = a.world().get::<Dragon>(dragon) else {
                return true;
            };
            if matches!(state.phase(), Phase::Fading(_)) {
                if !fading {
                    let feet = a.feet(dragon);
                    assert!(feet.distance(centre) < 14.0, "{feet}");
                }
                fading = true;
                ticks += 1;
            }
            false
        });
        assert!(gone && fading);
        assert!((195..=205).contains(&ticks), "it faded for {ticks} ticks");
        let packets = a.packets();
        let shown = packets
            .iter()
            .filter(|packet| {
                matches!(packet, McpePacketData::ActorEventPacket(event)
                    if event.event_id == EnumsActorEvent::DragonStartDeathAnim)
            })
            .count();
        assert_eq!(shown, 1);
        let bar = packets.iter().rev().find_map(|packet| match packet {
            McpePacketData::BossEventPacket(bar) => Some(bar.event_type),
            _ => None,
        });
        assert_eq!(bar, Some(BarEvent::Remove));
        let world = a.world();
        let orbs: u32 = world.query::<&XpOrb>().iter(world).map(|o| o.value).sum();
        assert_eq!(orbs, experience);
    }
}

/// A dragon saved on its perch lands there again, one saved in flight flies on.
#[test]
fn a_restored_dragon_goes_on_by_its_groups() {
    for down in [true, false] {
        let mut a = island(12, GameMode::Creative);
        let dragon = if down {
            perched(&mut a)
        } else {
            let dragon = a.adult(DRAGON, CENTRE + DVec3::Y * 20.0);
            a.ticks(20);
            dragon
        };
        a.ticks(1);
        a.world().get_mut::<Health>(dragon).unwrap().current = 77.0;
        let world = a.world();
        let record = persistence::encode_for_tests(world, dragon);
        world.despawn(dragon);
        let dragon = persistence::restore_mob(world, &record).unwrap();
        assert_eq!(health(&mut a, dragon), 77.0);
        a.ticks(3);
        let after = phase(&mut a, dragon);
        if down {
            let back = until(&mut a, |a| phase(a, dragon).perched());
            assert!(back, "{after:?}");
            assert!(a.feet(dragon).distance(CENTRE) < 3.0);
        } else {
            assert_eq!(after, Phase::Circling);
        }
    }
}

/// `minecraft:dragon_egg`: a click or a survival player's hit sends it to another
/// place, with its particles, and there it falls to the ground.
#[test]
fn a_dragon_egg_teleports_when_it_is_used_or_hit() {
    let start = IVec3::new(2, 64, 2);
    let stone = block("minecraft:stone");
    for punch in [false, true] {
        let mut a = arena_of(13, Difficulty::Normal, GameMode::Survival, 2, |pos| {
            (pos.y < 63).then_some(stone)
        });
        a.move_player(DVec3::new(4.5, SURFACE, 2.5));
        a.set_block(start, "minecraft:dragon_egg");
        a.packets();
        let position = BlockPos {
            x: start.x,
            y: start.y,
            z: start.z,
        };
        let action = if punch {
            BlockAction::AuthInputActions(vec![jolyne::valentine::PlayerBlockActionData {
                player_action_type: EnumsPlayerActionType::Startdestroyblock,
                position,
                facing: 1,
            }])
        } else {
            BlockAction::BlockClick(jolyne::valentine::ItemUseInventoryTransaction {
                position,
                face: 1,
                ..Default::default()
            })
        };
        let player = a.player;
        a.world()
            .resource_mut::<BlockPacketQueue>()
            .0
            .push((player, action));
        a.ticks(1);
        assert_eq!(block_name(&mut a, start), "minecraft:air", "{punch}");
        let trails = a
            .packets()
            .iter()
            .filter(|packet| {
                matches!(packet, McpePacketData::LevelEventPacket(event)
                    if event.event_id == 2010)
            })
            .count();
        assert_eq!(trails, 1);
        a.ticks(100);
        let mut eggs = Vec::new();
        for x in -16..=18 {
            for z in -16..=18 {
                for y in 56..80 {
                    let pos = IVec3::new(x, y, z);
                    if block_name(&mut a, pos) == "minecraft:dragon_egg" {
                        eggs.push(pos);
                    }
                }
            }
        }
        let [egg] = eggs[..] else {
            panic!("{eggs:?}");
        };
        assert!(egg != start && egg.y == 64, "{egg}");
    }
}
