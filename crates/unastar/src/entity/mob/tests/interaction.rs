//! Feeding, love mode, mating, growth and milking, driven through the real
//! item-use-on-actor path and the scheduled tick.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::McpePacketData;
use jolyne::valentine::actor_flags;
use jolyne::valentine::types::{
    ActorRuntimeId, EnumsActorEvent,
    EnumsItemUseOnActorInventoryTransactionActionType as ActionType,
    ItemUseOnActorInventoryTransaction,
};
use tokio::sync::mpsc;

use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{
    GameMode, Health, HeldSlot, MainInventory, PhysicsBody, Player, PlayerSession, PlayerUuid,
    Position, Rotation, RuntimeEntityId, RuntimeId,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::components::{AgeableConfig, BreedableConfig};
use crate::entity::mob::constants;
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::state::{BreedCooldown, InLove, MateRequest, Persistent};
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::item::ItemStack;
use crate::server::game::{GameServer, ServerConfig, world_stack};
use crate::world::chunk::{Chunk, blocks};
use crate::world::ecs::{ChunkData, ChunkManager, ChunkPosition, ChunkViewers};

struct Harness {
    server: GameServer,
    player: Entity,
    rx: mpsc::Receiver<jolyne::valentine::McpePacket>,
}

/// A grass floor at y = 63 over chunk (0, 0), viewed by one player
/// standing on it at (8.5, 64, 5.5).
fn harness(mode: GameMode) -> Harness {
    let mut server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    });
    let world = server.ecs.world_mut();
    world.insert_resource(EntityRandom::seeded(11));
    let mut column = Chunk::new(0, 0);
    for x in 0..16 {
        for z in 0..16 {
            column.set_block(x, 63, z, *blocks::GRASS_BLOCK);
        }
    }
    let chunk = world.spawn(ChunkData::new(column)).id();
    world
        .resource_mut::<ChunkManager>()
        .insert(ChunkPosition::new(0, 0), chunk);
    let (tx, rx) = mpsc::channel(1024);
    let player = world
        .spawn((
            Player,
            Position(DVec3::new(
                8.5,
                64.0 + crate::entity::PLAYER_EYE_HEIGHT,
                5.5,
            )),
            Rotation::default(),
            mode,
            MainInventory::default(),
            HeldSlot(0),
            RuntimeEntityId(1),
            PlayerSession::new(1, "feeder".into(), None, None, tx),
        ))
        .id();
    let mut viewers = ChunkViewers::default();
    viewers.insert(player);
    world.entity_mut(chunk).insert(viewers);
    Harness { server, player, rx }
}

impl Harness {
    fn world(&mut self) -> &mut World {
        self.server.ecs.world_mut()
    }

    /// The server tick systems see during the next `tick()`.
    fn now(&mut self) -> u64 {
        self.world()
            .resource::<crate::ecs::resources::TickCounter>()
            .current
    }

    /// Ticks until `calf` grows up, as of the next tick.
    fn remaining(&mut self, calf: Entity) -> Option<u64> {
        let now = self.now();
        self.world().get::<BabyAge>(calf).unwrap().remaining(now)
    }

    fn hold(&mut self, item: &str, count: u8) {
        let stack = world_stack(self.world(), item, count).expect("vanilla item");
        let player = self.player;
        self.world()
            .get_mut::<MainInventory>(player)
            .unwrap()
            .0
            .set_item(0, stack)
            .unwrap();
    }

    fn slot(&mut self, slot: usize) -> ItemStack {
        let player = self.player;
        self.world()
            .get::<MainInventory>(player)
            .unwrap()
            .0
            .item(slot)
            .unwrap()
            .clone()
    }

    fn interact(&mut self, target: Entity) {
        let runtime_id = self.world().get::<RuntimeId>(target).unwrap().0;
        let transaction = ItemUseOnActorInventoryTransaction {
            runtime_id: ActorRuntimeId {
                actor_runtime_id: runtime_id as u64,
            },
            action_type: ActionType::Interact,
            slot: 0,
            ..Default::default()
        };
        let player = self.player;
        crate::entity::mob::interaction::interact::player_interact(
            self.world(),
            player,
            target,
            &transaction,
        );
    }

    fn packets(&mut self) -> Vec<McpePacketData> {
        let mut packets = Vec::new();
        while let Ok(packet) = self.rx.try_recv() {
            packets.push(packet.data);
        }
        packets
    }

    /// An adult cow (the spawn event picks adult 95 % of the time).
    fn adult_cow(&mut self, x: f64, z: f64) -> Entity {
        self.adult("minecraft:cow", x, z)
    }

    fn adult(&mut self, identifier: &str, x: f64, z: f64) -> Entity {
        for _ in 0..200 {
            let mob = spawn_mob(
                self.world(),
                identifier,
                DVec3::new(x, 64.0, z),
                0.0,
                SpawnCause::Spawned,
            )
            .unwrap();
            if !is_baby(self.world(), mob) {
                return mob;
            }
            self.world().despawn(mob);
        }
        panic!("no adult {identifier} in 200 spawns");
    }
}

fn is_baby(world: &World, entity: Entity) -> bool {
    world
        .get::<ActorFlags>(entity)
        .unwrap()
        .get(actor_flags::BABY)
        .unwrap()
}

fn in_love_flag(world: &World, entity: Entity) -> bool {
    world
        .get::<ActorFlags>(entity)
        .unwrap()
        .get(actor_flags::INLOVE)
        .unwrap()
}

fn actor_events(packets: &[McpePacketData], runtime_id: i64) -> Vec<EnumsActorEvent> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::ActorEventPacket(event)
                if event.target_runtime_id.actor_runtime_id == runtime_id as u64 =>
            {
                Some(event.event_id)
            }
            _ => None,
        })
        .collect()
}

/// Actor events about `runtime_id` with their data.
fn actor_event_data(packets: &[McpePacketData], runtime_id: i64) -> Vec<(EnumsActorEvent, i32)> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::ActorEventPacket(event)
                if event.target_runtime_id.actor_runtime_id == runtime_id as u64 =>
            {
                Some((event.event_id, event.data))
            }
            _ => None,
        })
        .collect()
}

/// `ActorEvent` Feed data for a held `item` with aux 0.
fn feed_data(world: &World, item: &str) -> i32 {
    let network_id = world
        .resource::<crate::server::game::types::ItemRegistryResource>()
        .0
        .get_by_name(item)
        .unwrap()
        .network_id();
    network_id << constants::FEED_EVENT_ITEM_SHIFT
}

#[test]
fn wheat_puts_adult_cows_in_love_and_mating_breeds_a_baby() {
    let mut h = harness(GameMode::Survival);
    let a = h.adult_cow(6.5, 8.5);
    let b = h.adult_cow(9.5, 8.5);
    h.server.tick();
    h.packets();
    h.hold("minecraft:wheat", 3);

    h.interact(a);
    let packets = h.packets();
    let runtime_a = h.world().get::<RuntimeId>(a).unwrap().0;
    let wheat = feed_data(h.world(), "minecraft:wheat");
    assert_eq!(
        actor_event_data(&packets, runtime_a),
        [(EnumsActorEvent::Feed, wheat)]
    );
    assert!(
        packets
            .iter()
            .any(|p| matches!(p, McpePacketData::InventorySlotPacket(_))),
        "the used wheat is resent"
    );
    let now = h.now();
    let world = h.world();
    assert_eq!(
        world.get::<InLove>(a).map(|love| love.until_tick),
        Some(now + u64::from(constants::LOVE_TICKS))
    );
    assert!(in_love_flag(world, a));
    assert!(world.get::<Persistent>(a).is_some());
    assert_eq!(h.slot(0).count, 2);

    // A mob already in love refuses more food.
    h.interact(a);
    assert_eq!(h.slot(0).count, 2);
    h.interact(b);
    assert_eq!(h.slot(0).count, 1);

    let before: Vec<Entity> = {
        let world = h.world();
        world
            .query_filtered::<Entity, With<MobKind>>()
            .iter(world)
            .collect()
    };
    h.world().write_message(MateRequest { a, b });
    let mating_tick = h.now();
    h.server.tick();

    let world = h.world();
    let babies: Vec<Entity> = world
        .query_filtered::<Entity, With<MobKind>>()
        .iter(world)
        .filter(|entity| !before.contains(entity))
        .collect();
    assert_eq!(babies.len(), 1, "exactly one calf");
    let calf = babies[0];
    assert_eq!(
        world.get::<MobKind>(calf).unwrap().0.identifier.as_ref(),
        "minecraft:cow"
    );
    assert!(is_baby(world, calf));
    assert!(world.get::<AgeableConfig>(calf).is_some());
    for parent in [a, b] {
        assert!(world.get::<InLove>(parent).is_none());
        assert!(!in_love_flag(world, parent));
        assert_eq!(
            world.get::<BreedCooldown>(parent).map(|c| c.until_tick),
            Some(mating_tick + 1200)
        );
    }
    assert!(
        world
            .query::<&crate::entity::xp_orb::XpOrb>()
            .iter(world)
            .next()
            .is_some(),
        "breeding experience spawned"
    );

    // Cooling down: wheat is refused until the cooldown ends.
    h.interact(a);
    assert_eq!(h.slot(0).count, 1);
}

#[test]
fn love_mode_expires() {
    let mut h = harness(GameMode::Creative);
    let cow = h.adult_cow(8.5, 8.5);
    h.hold("minecraft:wheat", 1);
    h.interact(cow);
    assert_eq!(h.slot(0).count, 1, "creative keeps the item");
    // Love ends at its deadline: still in love on the tick before it.
    let now = h.now();
    h.world().get_mut::<InLove>(cow).unwrap().until_tick = now + 1;
    h.server.tick();
    assert!(h.world().get::<InLove>(cow).is_some());
    h.server.tick();
    let world = h.world();
    assert!(world.get::<InLove>(cow).is_none());
    assert!(!in_love_flag(world, cow));
}

#[test]
fn calf_grows_up_after_its_duration_and_wheat_speeds_it() {
    let mut h = harness(GameMode::Survival);
    let calf = spawn_mob(
        h.world(),
        "minecraft:cow",
        DVec3::new(8.5, 64.0, 8.5),
        0.0,
        SpawnCause::Born,
    )
    .unwrap();
    assert!(is_baby(h.world(), calf));
    let spawned = h.now();
    assert_eq!(
        h.world().get::<BabyAge>(calf),
        Some(&BabyAge::Growing {
            grow_tick: spawned + 1200 * 20
        }),
        "1200 s of growth"
    );
    h.server.tick();
    h.packets();
    let start = h.remaining(calf).unwrap();
    assert_eq!(start, 1200 * 20 - 1);

    // Each wheat removes a tenth of the duration.
    h.hold("minecraft:wheat", 64);
    h.interact(calf);
    let runtime_id = h.world().get::<RuntimeId>(calf).unwrap().0;
    assert_eq!(
        actor_events(&h.packets(), runtime_id),
        [EnumsActorEvent::Feed, EnumsActorEvent::BabyAge]
    );
    assert_eq!(h.remaining(calf), Some(start - 2400));
    assert_eq!(h.slot(0).count, 63);

    // Wheat brings it to the last ticks; the remaining duration elapses.
    for _ in 0..8 {
        h.interact(calf);
    }
    assert_eq!(h.remaining(calf), Some(start - 9 * 2400));
    let now = h.now();
    h.world()
        .entity_mut(calf)
        .insert(BabyAge::Growing { grow_tick: now + 3 });
    for _ in 0..3 {
        h.server.tick();
        assert!(is_baby(h.world(), calf));
    }
    h.server.tick();
    h.server.tick();
    let world = h.world();
    assert!(!is_baby(world, calf), "grown into an adult");
    assert!(world.get::<AgeableConfig>(calf).is_none());
    assert!(world.get::<BabyAge>(calf).is_none());
    assert!(world.get::<BreedableConfig>(calf).is_some());
}

#[test]
fn feeding_a_calf_sends_the_feed_and_baby_age_events_to_viewers() {
    let mut h = harness(GameMode::Survival);
    let calf = spawn_mob(
        h.world(),
        "minecraft:cow",
        DVec3::new(8.5, 64.0, 8.5),
        0.0,
        SpawnCause::Born,
    )
    .unwrap();
    h.server.tick();
    h.packets();
    let runtime_id = h.world().get::<RuntimeId>(calf).unwrap().0;
    let wheat = feed_data(h.world(), "minecraft:wheat");
    assert_ne!(wheat, 0);
    h.hold("minecraft:wheat", 2);

    // The calf eats the wheat (crumbs and eating sound at its mouth), then
    // shows the growth sparkles.
    h.interact(calf);
    assert_eq!(
        actor_event_data(&h.packets(), runtime_id),
        [
            (EnumsActorEvent::Feed, wheat),
            (EnumsActorEvent::BabyAge, 0)
        ]
    );

    // A calf whose growth is paused still eats, without the sparkles.
    h.world()
        .entity_mut(calf)
        .insert(BabyAge::Paused { remaining: 20_000 });
    h.interact(calf);
    assert_eq!(
        actor_event_data(&h.packets(), runtime_id),
        [(EnumsActorEvent::Feed, wheat)]
    );
    assert_eq!(
        h.world().get::<BabyAge>(calf),
        Some(&BabyAge::Paused {
            remaining: 20_000 - 2400
        })
    );
}

#[test]
fn feeding_wheat_alone_grows_a_calf() {
    let mut h = harness(GameMode::Survival);
    let calf = spawn_mob(
        h.world(),
        "minecraft:cow",
        DVec3::new(8.5, 64.0, 8.5),
        0.0,
        SpawnCause::Born,
    )
    .unwrap();
    h.hold("minecraft:wheat", 64);
    for _ in 0..10 {
        h.interact(calf);
    }
    assert_eq!(h.remaining(calf), Some(0));
    h.server.tick();
    h.server.tick();
    assert!(!is_baby(h.world(), calf));
}

#[test]
fn milking_a_cow_with_an_empty_bucket_gives_milk() {
    let mut h = harness(GameMode::Survival);
    let cow = h.adult_cow(8.5, 8.5);
    h.server.tick();
    h.packets();
    h.hold("minecraft:bucket", 1);
    h.interact(cow);
    assert_eq!(h.slot(0).item_id(), "minecraft:milk_bucket");
    assert_eq!(h.slot(0).count, 1);
    let packets = h.packets();
    assert!(packets.iter().any(|p| matches!(p,
        McpePacketData::LevelSoundEventPacket(sound) if sound.sound_event == "milk")));
    assert!(packets.iter().any(|p| matches!(p,
        McpePacketData::InventorySlotPacket(slot) if slot.slot == 0)));
    assert!(h.world().get::<Persistent>(cow).is_some());

    // From a stack, one bucket is used and the milk goes to a free slot. A
    // mob gives one interaction a tick.
    h.server.tick();
    h.hold("minecraft:bucket", 3);
    h.interact(cow);
    assert_eq!(
        (h.slot(0).item_id(), h.slot(0).count),
        ("minecraft:bucket", 2)
    );
    assert_eq!(h.slot(1).item_id(), "minecraft:milk_bucket");

    // A milk bucket does not milk again.
    h.server.tick();
    h.hold("minecraft:milk_bucket", 1);
    h.interact(cow);
    assert_eq!(h.slot(0).item_id(), "minecraft:milk_bucket");
    assert_eq!(h.slot(2), ItemStack::empty());
}

#[test]
fn cow_spawn_egg_on_a_cow_spawns_a_calf() {
    let mut h = harness(GameMode::Survival);
    let cow = h.adult_cow(8.5, 8.5);
    h.hold("minecraft:cow_spawn_egg", 2);
    h.interact(cow);
    assert_eq!(h.slot(0).count, 1);
    let world = h.world();
    let calves: Vec<Entity> = world
        .query_filtered::<Entity, With<MobKind>>()
        .iter(world)
        .filter(|entity| *entity != cow)
        .collect();
    assert_eq!(calves.len(), 1);
    assert!(is_baby(world, calves[0]));
    assert_eq!(
        world.get::<Position>(calves[0]).unwrap().0,
        world.get::<Position>(cow).unwrap().0
    );
}

/// A client only says which mob it means. One farther from the player's eye
/// than a hit reaches, 6 blocks to its box and 12 in creative, is not fed,
/// dyed, milked or tamed; nor is one within reach of a dead player.
#[test]
fn a_mob_out_of_reach_is_not_fed_dyed_or_milked() {
    use crate::entity::mob::components::color::{ActorColor, set_color};
    use crate::entity::mob::interaction::actions::{MobActionQueue, apply_mob_actions};
    use crate::entity::mob::life::pets::is_tamed;
    for (mode, reach) in [(GameMode::Survival, 6.0), (GameMode::Creative, 12.0)] {
        let mut h = harness(mode);
        let player = h.player;
        h.world()
            .entity_mut(player)
            .insert(PlayerUuid(uuid::Uuid::from_u128(1)));
        let wolf = h.adult("minecraft:wolf", 1.5, 8.5);
        let cow = h.adult_cow(1.5, 8.5);
        let sheep = h.adult("minecraft:sheep", 1.5, 8.5);
        set_color(&mut h.world().entity_mut(sheep), ActorColor(0));
        for (distance, health, reached) in [
            (reach + 0.2, 20.0, false),
            (reach - 0.2, 0.0, false),
            (reach - 0.2, 20.0, true),
        ] {
            h.world()
                .entity_mut(player)
                .insert(Health::with_current(health, 20.0));
            // One bone in three tames. The bucket comes last: its milk may
            // take the slot the next item would go to.
            let bones = std::iter::repeat_n(("minecraft:bone", wolf), 60);
            let uses = [
                ("minecraft:wheat", cow),
                ("minecraft:red_dye", sheep),
                ("minecraft:bucket", cow),
            ];
            for (item, target) in bones.chain(uses) {
                h.hold(item, 1);
                let world = h.world();
                let feet = world.get::<Position>(target).unwrap().0;
                let side = world.get::<PhysicsBody>(target).unwrap().width * 0.5;
                // At the height of its feet, so the distance is level.
                world.get_mut::<Position>(player).unwrap().0 = feet + DVec3::X * (side + distance);
                let transaction = ItemUseOnActorInventoryTransaction {
                    runtime_id: ActorRuntimeId {
                        actor_runtime_id: world.get::<RuntimeId>(target).unwrap().0 as u64,
                    },
                    action_type: ActionType::Interact,
                    slot: 0,
                    ..Default::default()
                };
                world
                    .resource_mut::<MobActionQueue>()
                    .0
                    .push((player, transaction));
                apply_mob_actions(world);
            }
            let case = format!("{mode:?} at {distance}, health {health}");
            let world = h.world();
            assert_eq!(world.get::<InLove>(cow).is_some(), reached, "fed, {case}");
            let colour = if reached { 14 } else { 0 };
            assert_eq!(
                world.get::<ActorColor>(sheep),
                Some(&ActorColor(colour)),
                "dyed, {case}"
            );
            assert_eq!(is_tamed(world, wolf), reached, "tamed, {case}");
            // A creative player keeps the bucket and gets the milk beside it.
            let milk = (0..2).any(|slot| h.slot(slot).item_id() == "minecraft:milk_bucket");
            assert_eq!(milk, reached, "milked, {case}");
        }
    }
}

/// Shears from a dispenser take a sheep's wool once, a lamb has none for them, and
/// nothing else in a dispenser shears.
#[test]
fn a_dispenser_shears_a_grown_sheep_once() {
    use crate::entity::components::ItemEntityStack;
    use crate::entity::mob::interaction::interact::shear_dispensed;
    use crate::item::test_support::stack;
    use crate::registry::collision::Aabb;
    let mut h = harness(GameMode::Survival);
    let sheep = h.adult("minecraft:sheep", 3.5, 3.5);
    let feet = h.world().get::<Position>(sheep).unwrap().0;
    let cell = Aabb::new(feet.floor(), feet.floor() + DVec3::ONE);
    let shears = stack("minecraft:shears", 1);
    let wool = |h: &mut Harness| {
        let world = h.world();
        world
            .query::<&ItemEntityStack>()
            .iter(world)
            .filter(|stack| stack.0.item_id().ends_with("_wool"))
            .map(|stack| u32::from(stack.0.count))
            .sum::<u32>()
    };
    let away = Aabb::new(cell.min + DVec3::X * 4.0, cell.max + DVec3::X * 4.0);
    assert!(!shear_dispensed(h.world(), away, &shears));
    let bottle = stack("minecraft:glass_bottle", 1);
    assert!(!shear_dispensed(h.world(), cell, &bottle));
    assert_eq!(wool(&mut h), 0);
    assert!(shear_dispensed(h.world(), cell, &shears));
    let shorn = wool(&mut h);
    assert!((1..=3).contains(&shorn), "{shorn}");
    assert!(!shear_dispensed(h.world(), cell, &shears));
    assert_eq!(wool(&mut h), shorn);
}

/// A dispenser at the border of the ticking chunks shears a mob in the chunk beside that
/// does not tick (`technical/border_shears.json`, six shots at each of four mobs): in
/// `vanilla` each shot gives its items and the mob is sheared once its chunk ticks, else
/// the first shot gives them and is the only one.
#[test]
fn a_mob_that_does_not_tick_is_shorn_again_and_again_as_on_bds() {
    use crate::entity::components::ItemEntityStack;
    use crate::entity::mob::interaction::interact::{shear_dispensed, wake_sheared};
    use crate::item::test_support::stack;
    use crate::protection::{Protection, Tier};
    use crate::registry::collision::Aabb;
    use crate::server::game::types::ServerConfigResource;
    use crate::world::ecs::{ChunkManager, ChunkStateFlags, world_to_chunk_coords};
    const SHOTS: usize = 6;
    let path = format!(
        "{}/../unastar-data/data/measured/technical/border_shears.json",
        env!("CARGO_MANIFEST_DIR"),
    );
    let recorded: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for (scene, mob) in [
        ("sheep 0", "minecraft:sheep"),
        ("mooshroom 0", "minecraft:mooshroom"),
        ("snow golem 0", "minecraft:snow_golem"),
        ("bogged 0", "minecraft:bogged"),
    ] {
        // The ticks in which more lay there than before, until the chunk ticks again.
        let case = &recorded["cases"][scene];
        let own = case
            .get("only")
            .map(|only| only[0].as_array().unwrap().clone());
        let mut rows = case["rows"].as_array().unwrap().clone();
        rows.extend(own.unwrap_or_default());
        let shots = rows
            .iter()
            .filter(|row| row[1] == "items" && (60..140).contains(&row[0].as_u64().unwrap_or(0)));
        assert_eq!(
            shots.count(),
            SHOTS,
            "{scene}: BDS gave something at every shot"
        );
        for tier in Tier::ALL {
            let mut h = harness(GameMode::Survival);
            let mut config = h.world().resource_mut::<ServerConfigResource>();
            config.0.protection = Protection::of_tier(tier);
            let target = h.adult(mob, 3.5, 3.5);
            let feet = h.world().get::<Position>(target).unwrap().0;
            let cell = Aabb::new(feet.floor(), feet.floor() + DVec3::ONE);
            let (x, z) = world_to_chunk_coords(feet.x as i32, feet.z as i32);
            let chunk = h.world().resource::<ChunkManager>().get_by_coords(x, z);
            let ticks = |h: &mut Harness, ticking| {
                let mut flags = ChunkStateFlags::default();
                flags.set_ticking(ticking);
                h.world().entity_mut(chunk.unwrap()).insert(flags);
            };
            let shears = stack("minecraft:shears", 1);
            let lying = |h: &mut Harness| {
                let world = h.world();
                let mut items = world.query::<&ItemEntityStack>();
                items
                    .iter(world)
                    .map(|item| u32::from(item.0.count))
                    .sum::<u32>()
            };
            ticks(&mut h, false);
            let mut gave = 0;
            for shot in 0..SHOTS {
                let before = lying(&mut h);
                // Each in a tick of its own.
                h.world().resource_mut::<TickCounter>().current += 12;
                let sheared = shear_dispensed(h.world(), cell, &shears);
                assert_eq!(sheared, lying(&mut h) > before, "{mob}, shot {shot}");
                gave += usize::from(sheared);
                h.world().run_system_cached(wake_sheared).unwrap();
            }
            let expected = if tier == Tier::Vanilla { SHOTS } else { 1 };
            assert_eq!(gave, expected, "{mob}, {tier:?}");
            ticks(&mut h, true);
            h.world().run_system_cached(wake_sheared).unwrap();
            h.world().resource_mut::<TickCounter>().current += 12;
            let before = lying(&mut h);
            assert!(
                !shear_dispensed(h.world(), cell, &shears),
                "{mob}, {tier:?}"
            );
            assert_eq!(lying(&mut h), before);
        }
    }
}
