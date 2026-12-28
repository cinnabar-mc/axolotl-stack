//! The water mobs: the fish, the tadpole and the squids. Their summons
//! against the BDS 1.26.51 captures, then swimming, schooling, flopping on
//! land, the pufferfish's puffing, squid ink and buckets through real ticks.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::EnumsActorEvent;
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};

use super::drowned::pool;
use super::facets::{Arena, SURFACE, floor};
use super::hostile::{assert_add_actor_matches, native};
use crate::ecs::TickCounter;
use crate::entity::components::{
    EffectType, Effects, GameMode, Health, MainInventory, Player, Position, RuntimeId,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::{GroupChange, apply_pending_definitions, queue_group_change};
use crate::entity::mob::components::swim::{
    FlockingConfig, RandomSwimGoal, SquidFleeGoal, SquidIdleGoal, SquidLeaveGroundGoal,
    SwimWanderGoal,
};
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{AvoidMobTypeGoal, Pushable};
use crate::entity::mob::state::BreedCooldown;
use crate::entity::mob::*;
use crate::item::ItemStack;
use crate::item::enchant::{custom_name, with_custom_name};
use crate::server::game::item_use::fish_bucket::is_fish_bucket;
use crate::server::game::item_use::on_block::use_on_block;
use crate::world::rules::Difficulty;

const COD: &str = "minecraft:cod";
const SALMON: &str = "minecraft:salmon";
const TROPICAL_FISH: &str = "minecraft:tropicalfish";
const PUFFERFISH: &str = "minecraft:pufferfish";
const TADPOLE: &str = "minecraft:tadpole";
const SQUID: &str = "minecraft:squid";
const GLOW_SQUID: &str = "minecraft:glow_squid";

/// The middle of the pool's water (x 3..=19, y 64..=70, z -7..=7).
const MIDDLE: DVec3 = DVec3::new(11.5, 66.0, 0.5);
/// On the floor outside the pool: over 6 blocks from every fish, so none
/// flees, and under 32, so none despawns.
const ASIDE: DVec3 = DVec3::new(-4.5, SURFACE, 12.5);

/// A mob of `identifier` in a pool, its player standing aside.
fn in_pool(seed: u64, identifier: &str) -> (Arena, Entity) {
    let mut a = pool(seed, GameMode::Survival, false);
    a.move_player(ASIDE);
    let mob = a.spawn(identifier, MIDDLE, identifier == TADPOLE);
    (a, mob)
}

fn int(a: &mut Arena, mob: Entity, key: u32) -> Option<i32> {
    appearance_id(a.world().get::<EntityMetadata>(mob)?, key)
}

fn flag(a: &mut Arena, mob: Entity, index: u32) -> bool {
    let flags = a.world().get::<ActorFlags>(mob).unwrap();
    flags.get(index).unwrap()
}

/// Stop the goals that would move a fish by itself.
fn hold_still(a: &mut Arena, mob: Entity) {
    a.world()
        .entity_mut(mob)
        .remove::<(AvoidMobTypeGoal, RandomSwimGoal, SwimWanderGoal, Pushable)>();
}

/// A freshly spawned mob with exactly the component groups `groups`.
pub(super) fn with_groups(a: &mut Arena, identifier: &str, feet: DVec3, groups: &[&str]) -> Entity {
    let world = a.world();
    let mob = spawn_mob(world, identifier, feet, 0.0, SpawnCause::Event).unwrap();
    let definition = world.get::<MobKind>(mob).unwrap().0.definition.clone();
    for name in groups {
        let group = definition.group(name).expect(name);
        queue_group_change(world, mob, GroupChange::Add(group)).unwrap();
    }
    apply_pending_definitions(world);
    derive_entity(world, mob);
    mob
}

/// The spawned mob's `AddActor` equals the native summon's, for the random
/// spawns the captures happened to draw.
#[test]
fn water_mob_add_actors_match_the_native_summons() {
    macro_rules! summon {
        ($name:literal) => {
            native(include_bytes!(concat!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/",
                $name,
                ".bin"
            )))
        };
    }
    let mut a = floor(1, Difficulty::Easy, GameMode::Creative);
    let drawn: [(&str, &[&str], _); 7] = [
        (COD, &[], summon!("cod")),
        (SALMON, &["scale_normal"], summon!("salmon")),
        (
            TROPICAL_FISH,
            &[
                "minecraft:tropicalfish_variant_a",
                "minecraft:tropicalfish_variant_pattern_3",
                "minecraft:tropicalfish_base_yellow",
                "minecraft:tropicalfish_pattern_lightblue",
            ],
            summon!("tropicalfish"),
        ),
        (
            PUFFERFISH,
            &["minecraft:normal_puff"],
            summon!("pufferfish"),
        ),
        (TADPOLE, &[], summon!("tadpole")),
        (SQUID, &["minecraft:squid_adult"], summon!("squid")),
        (
            GLOW_SQUID,
            &["minecraft:squid_adult"],
            summon!("glow_squid"),
        ),
    ];
    for (identifier, groups, native) in drawn {
        let mob = with_groups(&mut a, identifier, DVec3::new(0.5, SURFACE, 0.5), groups);
        assert_add_actor_matches(a.world(), identifier, mob, &native);
        a.world().despawn(mob);
    }
}

/// `random_swim` (and the squids' goals): every water mob gets around its
/// pool and stays in the water, the swimmers showing `SWIMMING` meanwhile.
/// The fish do it without their wander, which would move them too.
#[test]
fn water_mobs_swim_about_and_stay_in_the_water() {
    for (seed, identifier) in [
        COD,
        SALMON,
        TROPICAL_FISH,
        PUFFERFISH,
        TADPOLE,
        SQUID,
        GLOW_SQUID,
    ]
    .into_iter()
    .enumerate()
    {
        let (mut a, mob) = in_pool(seed as u64 + 20, identifier);
        a.world().entity_mut(mob).remove::<SwimWanderGoal>();
        let squid = matches!(identifier, SQUID | GLOW_SQUID);
        let (mut travelled, mut showed) = (0.0, false);
        let mut last = a.feet(mob);
        // The tadpole starts a swim once in 100 ticks.
        for _ in 0..1500 {
            a.ticks(1);
            let feet = a.feet(mob);
            travelled += feet.distance(last);
            last = feet;
            // A squid's stroke may carry it through the surface.
            let top = if squid { 72.0 } else { 71.0 };
            assert!(
                (3.0..=20.0).contains(&feet.x)
                    && (64.0..=top).contains(&feet.y)
                    && (-7.0..=8.0).contains(&feet.z),
                "{identifier} left the water: {feet}"
            );
            showed |= flag(&mut a, mob, actor_flags::SWIMMING);
            if travelled > 6.0 && (squid || showed) {
                break;
            }
        }
        assert!(travelled > 6.0, "{identifier} moved {travelled} blocks");
        assert_eq!(showed, !squid, "{identifier} SWIMMING");
    }
}

/// Mean distance from each of six cod to the nearest other, over the ticks
/// 200 to 600 of three pools.
fn spacing(flocking: bool) -> f64 {
    let (mut sum, mut count) = (0.0, 0.0);
    for seed in 40..43 {
        let mut a = pool(seed, GameMode::Survival, false);
        a.move_player(ASIDE);
        let school: Vec<Entity> = (0..6)
            .map(|k| {
                let offset = DVec3::new(f64::from(k % 3) - 1.0, 0.0, f64::from(k / 3) - 0.5);
                let mob = a.adult(COD, MIDDLE + offset);
                let mut fish = a.world().entity_mut(mob);
                if flocking {
                    fish.get_mut::<FlockingConfig>().unwrap().loner_chance = 0.0;
                } else {
                    fish.remove::<FlockingConfig>();
                }
                mob
            })
            .collect();
        a.ticks(200);
        for _ in 0..40 {
            a.ticks(10);
            let feet: Vec<DVec3> = school.iter().map(|&mob| a.feet(mob)).collect();
            for (i, at) in feet.iter().enumerate() {
                sum += feet
                    .iter()
                    .enumerate()
                    .filter(|(j, _)| *j != i)
                    .map(|(_, other)| other.distance(*at))
                    .fold(f64::INFINITY, f64::min);
                count += 1.0;
            }
        }
    }
    sum / count
}

/// `flocking`: cod keep together that drift apart without it.
#[test]
fn cod_swim_in_schools() {
    let (together, apart) = (spacing(true), spacing(false));
    assert!(together * 1.2 < apart, "{together} against {apart}");
}

/// On land a fish drops to the ground and flops, with BDS's `flop` sound at
/// its feet.
#[test]
fn a_fish_on_land_falls_and_flops() {
    for (identifier, baby) in [
        (COD, false),
        (TADPOLE, true),
        ("minecraft:guardian", false),
        ("minecraft:elder_guardian", false),
    ] {
        let mut a = floor(50, Difficulty::Easy, GameMode::Creative);
        a.move_player(DVec3::new(-10.5, SURFACE, -10.5));
        let mob = a.spawn(identifier, DVec3::new(0.5, SURFACE + 2.0, 0.5), baby);
        let (mut landed, mut hopped) = (false, false);
        for _ in 0..80 {
            a.ticks(1);
            let y = a.feet(mob).y;
            landed |= (y - SURFACE).abs() < 1.0e-6;
            hopped |= landed && y > SURFACE + 0.5;
        }
        assert!(landed && hopped, "{identifier}: {landed} {hopped}");
        let flop = a
            .packets()
            .into_iter()
            .find_map(|packet| match packet {
                McpePacketData::LevelSoundEventPacket(sound) if &*sound.sound_event == "flop" => {
                    Some(sound)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{identifier} made no flop sound"));
        assert_eq!(flop.actor_identifier.to_string(), identifier);
        assert_eq!((flop.data, flop.is_baby), (-1, baby));
        assert_eq!(f64::from(flop.position.y), SURFACE);
    }
}

/// `entity_sensor`, `timer`, `area_attack` and `mob_effect`: a player beside
/// a pufferfish puffs it up in two steps and, in survival, is hurt and
/// poisoned; once the player is gone it deflates again.
#[test]
fn a_pufferfish_puffs_up_beside_a_player_and_deflates_after() {
    for (mode, harmed) in [(GameMode::Survival, true), (GameMode::Creative, false)] {
        let mut a = pool(60, mode, false);
        a.move_player(ASIDE);
        let mob = a.adult(PUFFERFISH, MIDDLE);
        hold_still(&mut a, mob);
        a.ticks(60);
        assert_eq!(int(&mut a, mob, ids::VARIANT), Some(0), "nobody is near");
        a.move_player(MIDDLE);
        let mut puffs = vec![0];
        for _ in 0..100 {
            a.ticks(1);
            let puff = int(&mut a, mob, ids::VARIANT).unwrap();
            if puffs.last() != Some(&puff) {
                puffs.push(puff);
            }
        }
        assert_eq!(puffs, [0, 1, 2], "{mode:?}");
        let player = a.player;
        let world = a.world();
        let hurt = world
            .get::<Health>(player)
            .is_some_and(|h| h.current < h.max);
        let poisoned = world
            .get::<Effects>(player)
            .is_some_and(|effects| effects.has(EffectType::POISON));
        assert_eq!((hurt, poisoned), (harmed, harmed), "{mode:?}");
        a.move_player(ASIDE);
        for _ in 0..160 {
            a.ticks(1);
            let puff = int(&mut a, mob, ids::VARIANT).unwrap();
            if puffs.last() != Some(&puff) {
                puffs.push(puff);
            }
        }
        assert_eq!(puffs, [0, 1, 2, 1, 0], "{mode:?}");
    }
}

/// A hurt squid squirts ink and swims away from who hit it; one without the
/// flee goal only squirts ink. Neither drifts: that alone may take it as far.
#[test]
fn a_hurt_squid_squirts_ink_and_flees() {
    for (identifier, flees) in [(SQUID, true), (SQUID, false), (GLOW_SQUID, true)] {
        let (mut a, squid) = in_pool(70, identifier);
        // Before its first tick, which reads its goals.
        a.world()
            .entity_mut(squid)
            .remove::<(SquidIdleGoal, SquidLeaveGroundGoal)>();
        if !flees {
            a.world().entity_mut(squid).remove::<SquidFleeGoal>();
        }
        a.world().get_mut::<Health>(squid).unwrap().current = 10.0;
        a.move_player(MIDDLE - DVec3::X * 2.0);
        a.ticks(2);
        a.packets();
        let from = a.feet(squid);
        let player = a.player;
        let eye = a.world().get::<Position>(player).unwrap().0;
        combat::player_attack(a.world(), player, squid, &Default::default());
        let runtime_id = a.world().get::<RuntimeId>(squid).unwrap().0 as u64;
        let inked = a.packets().into_iter().any(|packet| {
            matches!(packet, McpePacketData::ActorEventPacket(event)
                if event.event_id == EnumsActorEvent::SquidFleeing
                    && event.target_runtime_id.actor_runtime_id == runtime_id)
        });
        assert!(inked, "no ink");
        a.ticks(100);
        let to = a.feet(squid);
        assert_eq!(
            to.distance(eye) > from.distance(eye) + 1.5,
            flees,
            "{identifier}: {from} to {to}, hit from {eye}"
        );
    }
}

/// `ageable`, `transformation`: a tadpole that grows up is a frog.
#[test]
fn a_grown_tadpole_never_just_disappears() {
    let (mut a, tadpole) = in_pool(80, TADPOLE);
    let world = a.world();
    let grow_up = world
        .get::<MobKind>(tadpole)
        .and_then(|kind| kind.0.events.event("ageable_grow_up"))
        .unwrap();
    events::fire_event(world, tadpole, &grow_up, None).unwrap();
    a.ticks(3);
    let world = a.world();
    let kinds: Vec<String> = world
        .query::<&MobKind>()
        .iter(world)
        .map(|kind| kind.0.identifier.to_string())
        .collect();
    assert_eq!(kinds, ["minecraft:frog"]);
}

fn held(a: &mut Arena) -> ItemStack {
    let player = a.player;
    let inventory = a.world().get::<MainInventory>(player).unwrap();
    inventory.0.item(0).cloned().unwrap_or_default()
}

fn hold_stack(a: &mut Arena, stack: ItemStack) {
    let player = a.player;
    a.world()
        .get_mut::<MainInventory>(player)
        .unwrap()
        .0
        .set_item(0, stack)
        .unwrap();
}

/// What tells one fish from another: variant, pattern, size and colours.
fn looks(a: &mut Arena, mob: Entity) -> Vec<String> {
    let metadata = a.world().get::<EntityMetadata>(mob).unwrap();
    [
        ids::VARIANT,
        ids::MARK_VARIANT,
        ids::RESERVED_038,
        ids::COLOR_INDEX,
        ids::COLOR_2_INDEX,
        ids::NAME,
    ]
    .iter()
    .map(|&key| format!("{:?}", metadata.get(key)))
    .collect()
}

fn only_mob(a: &mut Arena) -> Entity {
    let world = a.world();
    let mobs: Vec<Entity> = world
        .query_filtered::<Entity, (With<MobKind>, Without<Player>)>()
        .iter(world)
        .collect();
    assert_eq!(mobs.len(), 1);
    mobs[0]
}

/// A water bucket takes a fish with its looks, health and name, and gives
/// the same fish back.
#[test]
fn a_bucket_gives_back_the_fish_it_took() {
    for (identifier, bucket, sound) in [
        (COD, "minecraft:cod_bucket", "fish"),
        (SALMON, "minecraft:salmon_bucket", "fish"),
        (TROPICAL_FISH, "minecraft:tropical_fish_bucket", "fish"),
        (PUFFERFISH, "minecraft:pufferfish_bucket", "fish"),
        (TADPOLE, "minecraft:tadpole_bucket", "water"),
        ("minecraft:axolotl", "minecraft:axolotl_bucket", "water"),
    ] {
        let mut a = floor(90, Difficulty::Easy, GameMode::Survival);
        a.move_player(DVec3::new(3.5, SURFACE, 0.5));
        let fish = a.spawn(
            identifier,
            DVec3::new(1.5, SURFACE, 0.5),
            identifier == TADPOLE,
        );
        let world = a.world();
        world
            .get_mut::<EntityMetadata>(fish)
            .unwrap()
            .set_string(ids::NAME, "Bubbles".to_owned());
        world.get_mut::<Health>(fish).unwrap().current = 2.0;
        let rested = BreedCooldown {
            until_tick: world.resource::<TickCounter>().current + 900,
        };
        world.entity_mut(fish).insert(rested);
        let before = looks(&mut a, fish);
        a.hold("minecraft:water_bucket", 1);
        a.interact(fish);
        assert!(a.world().get_entity(fish).is_err(), "{identifier} stayed");
        let full = held(&mut a);
        assert_eq!((full.item_id(), full.count), (bucket, 1));
        assert_eq!(custom_name(&full).as_deref(), Some("Bubbles"));

        let player = a.player;
        assert!(use_on_block(a.world(), player, IVec3::new(1, 63, 0), 1));
        let back = only_mob(&mut a);
        assert_eq!(looks(&mut a, back), before, "{identifier}");
        assert_eq!(a.feet(back), DVec3::new(1.5, SURFACE, 0.5));
        assert_eq!(a.world().get::<Health>(back).unwrap().current, 2.0);
        let cooldown = a.world().get::<BreedCooldown>(back).map(|c| c.until_tick);
        assert_eq!(cooldown, Some(rested.until_tick), "{identifier}");
        assert_eq!(held(&mut a).item_id(), "minecraft:bucket");
        let sounds: Vec<String> = a
            .packets()
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::LevelSoundEventPacket(s) => Some(s.sound_event.to_string()),
                _ => None,
            })
            .filter(|name| name.starts_with("bucket."))
            .collect();
        assert_eq!(
            sounds,
            [
                format!("bucket.fill.{sound}"),
                format!("bucket.empty.{sound}")
            ]
        );
    }
}

/// An axolotl tied to a fence leaves its lead behind when it goes into a
/// bucket, in creative too.
#[test]
fn a_bucket_takes_a_tied_axolotl_off_its_lead() {
    for mode in [GameMode::Survival, GameMode::Creative] {
        let mut a = floor(94, Difficulty::Easy, mode);
        a.move_player(DVec3::new(3.5, SURFACE, 0.5));
        let axolotl = a.adult("minecraft:axolotl", DVec3::new(1.5, SURFACE, 0.5));
        let fence = IVec3::new(1, 64, 2);
        a.set_block(fence, "minecraft:oak_fence");
        let world = a.world();
        let knot = leash::knot::tie(world, fence);
        assert!(leash::attach(world, axolotl, knot));
        a.hold("minecraft:water_bucket", 1);
        a.interact(axolotl);
        assert!(a.world().get_entity(axolotl).is_err(), "it stayed");
        assert_eq!(a.take_drops(), [("minecraft:lead".to_owned(), 1)]);
    }
}

/// A fish out of reach, a mob without a bucket and an empty bucket take
/// nothing.
#[test]
fn a_bucket_takes_only_fish_in_reach_and_only_with_water() {
    let mut a = floor(91, Difficulty::Easy, GameMode::Survival);
    a.move_player(DVec3::new(3.5, SURFACE, 0.5));
    let cod = a.adult(COD, DVec3::new(1.5, SURFACE, 0.5));
    a.hold("minecraft:bucket", 1);
    a.interact(cod);
    assert_eq!(held(&mut a).item_id(), "minecraft:bucket");
    a.hold("minecraft:water_bucket", 1);
    a.move_player(DVec3::new(14.5, SURFACE, 0.5));
    a.interact(cod);
    let squid = a.adult(SQUID, DVec3::new(13.5, SURFACE, 0.5));
    a.interact(squid);
    assert_eq!(held(&mut a).item_id(), "minecraft:water_bucket");
    for mob in [cod, squid] {
        assert!(a.world().get_entity(mob).is_ok());
    }
}

/// Every bucket in the player's inventory with a fish in it.
fn full_buckets(a: &mut Arena) -> Vec<ItemStack> {
    let player = a.player;
    let inventory = a.world().get::<MainInventory>(player).unwrap();
    inventory
        .0
        .items()
        .map(|(_, stack)| stack.clone())
        .filter(|stack| is_fish_bucket(stack.item_id()))
        .collect()
}

/// A creative player keeps the water bucket and gets a bucket for every fish
/// it takes, also beside another of the same item, so no fish is lost: two
/// tropical fish of different looks both come back.
#[test]
fn a_creative_player_gets_a_bucket_for_every_fish() {
    let mut a = floor(94, Difficulty::Easy, GameMode::Creative);
    a.move_player(DVec3::new(3.5, SURFACE, 0.5));
    a.hold("minecraft:water_bucket", 1);
    let at = DVec3::new(1.5, SURFACE, 0.5);
    let mut taken = Vec::new();
    for groups in [
        [
            "minecraft:tropicalfish_variant_a",
            "minecraft:tropicalfish_variant_pattern_4",
            "minecraft:tropicalfish_base_blue",
            "minecraft:tropicalfish_pattern_yellow",
        ],
        [
            "minecraft:tropicalfish_variant_b",
            "minecraft:tropicalfish_variant_pattern_1",
            "minecraft:tropicalfish_base_red",
            "minecraft:tropicalfish_pattern_white",
        ],
    ] {
        let fish = with_groups(&mut a, TROPICAL_FISH, at, &groups);
        taken.push(looks(&mut a, fish));
        a.interact(fish);
        assert!(a.world().get_entity(fish).is_err(), "the fish stayed");
        assert_eq!(held(&mut a).item_id(), "minecraft:water_bucket");
        assert_eq!(full_buckets(&mut a).len(), taken.len());
    }
    assert_ne!(taken[0], taken[1]);

    let player = a.player;
    let buckets = full_buckets(&mut a);
    for (z, (bucket, looked)) in (0..).step_by(3).zip(buckets.into_iter().zip(taken)) {
        hold_stack(&mut a, bucket);
        assert!(use_on_block(a.world(), player, IVec3::new(1, 63, z), 1));
        let back = only_mob(&mut a);
        assert_eq!(looks(&mut a, back), looked);
        a.world().despawn(back);
    }
}

/// With no room for its bucket the fish is dropped in it, not lost.
#[test]
fn a_fish_bucket_without_room_is_dropped() {
    let mut a = floor(95, Difficulty::Easy, GameMode::Creative);
    a.move_player(DVec3::new(3.5, SURFACE, 0.5));
    let stone = crate::server::game::world_stack(a.world(), "minecraft:stone", 64).unwrap();
    let player = a.player;
    let mut inventory = a.world().get_mut::<MainInventory>(player).unwrap();
    inventory.0.slots_mut().fill(stone);
    a.hold("minecraft:water_bucket", 1);
    let cod = a.adult(COD, DVec3::new(1.5, SURFACE, 0.5));
    a.interact(cod);
    assert!(a.world().get_entity(cod).is_err());
    assert_eq!(a.take_drops(), [("minecraft:cod_bucket".to_owned(), 1)]);
}

/// A dead player neither takes a fish nor lets one out; the same clicks work
/// once it lives again.
#[test]
fn a_dead_player_uses_no_fish_bucket() {
    let mut a = floor(96, Difficulty::Easy, GameMode::Survival);
    a.move_player(DVec3::new(3.5, SURFACE, 0.5));
    let cod = a.adult(COD, DVec3::new(1.5, SURFACE, 0.5));
    let player = a.player;
    let ground = IVec3::new(1, 63, 0);
    for alive in [false, true] {
        let health = if alive { 20.0 } else { 0.0 };
        a.world().get_mut::<Health>(player).unwrap().current = health;
        a.hold("minecraft:cod_bucket", 1);
        let world = a.world();
        assert_eq!(use_on_block(world, player, ground, 1), alive, "let out");
        a.hold("minecraft:water_bucket", 1);
        a.interact(cod);
        let taken = a.world().get_entity(cod).is_err();
        assert_eq!(taken, alive, "taken");
    }
}

/// A bucket whose saved fish cannot be read (a pack removed its group, say)
/// still holds a fish of its kind, and never another mob.
#[test]
fn a_bucket_with_an_unreadable_record_holds_a_new_fish() {
    use zuri_nbt::{NBTTag, tag};
    let mut a = floor(92, Difficulty::Easy, GameMode::Survival);
    a.move_player(DVec3::new(3.5, SURFACE, 0.5));
    a.hold("minecraft:cod_bucket", 1);
    let groups = vec![NBTTag::String(tag::String("+no_such_group".into()))];
    let record = tag::Compound::builder()
        .with_string("identifier", "minecraft:zombie")
        .with_list("definitions", tag::List(groups))
        .build();
    let named = with_custom_name(
        &crate::item::enchant::with_item_tag(&held(&mut a), record),
        Some("Fin"),
    );
    hold_stack(&mut a, named);
    let player = a.player;
    assert!(use_on_block(a.world(), player, IVec3::new(1, 63, 0), 1));
    let mob = only_mob(&mut a);
    let world = a.world();
    assert_eq!(&*world.get::<MobKind>(mob).unwrap().0.identifier, COD);
}

/// The tropical fish's egg is spelled unlike its actor.
#[test]
fn every_water_mob_has_a_working_spawn_egg() {
    let mut a = floor(93, Difficulty::Easy, GameMode::Creative);
    for (egg, identifier) in [
        ("minecraft:cod_spawn_egg", COD),
        ("minecraft:salmon_spawn_egg", SALMON),
        ("minecraft:tropical_fish_spawn_egg", TROPICAL_FISH),
        ("minecraft:pufferfish_spawn_egg", PUFFERFISH),
        ("minecraft:tadpole_spawn_egg", TADPOLE),
        ("minecraft:squid_spawn_egg", SQUID),
        ("minecraft:glow_squid_spawn_egg", GLOW_SQUID),
        ("minecraft:dolphin_spawn_egg", "minecraft:dolphin"),
        ("minecraft:axolotl_spawn_egg", "minecraft:axolotl"),
        ("minecraft:turtle_spawn_egg", "minecraft:turtle"),
        ("minecraft:frog_spawn_egg", "minecraft:frog"),
        ("minecraft:guardian_spawn_egg", "minecraft:guardian"),
        (
            "minecraft:elder_guardian_spawn_egg",
            "minecraft:elder_guardian",
        ),
        ("minecraft:nautilus_spawn_egg", "minecraft:nautilus"),
        (
            "minecraft:zombie_nautilus_spawn_egg",
            "minecraft:zombie_nautilus",
        ),
    ] {
        a.hold(egg, 1);
        let player = a.player;
        let used =
            interaction::interact::use_spawn_egg_on_block(a.world(), player, IVec3::new(1, 64, 0));
        assert!(used, "{egg}");
        let mob = only_mob(&mut a);
        let world = a.world();
        assert_eq!(
            &*world.get::<MobKind>(mob).unwrap().0.identifier,
            identifier
        );
        world.despawn(mob);
    }
}
