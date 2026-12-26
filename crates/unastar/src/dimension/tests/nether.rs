//! What the Nether and the End do otherwise, each in a world the test builds.
//! BDS 1.26.51's answers are the tables of
//! `docs/research/dimensions-bds-1.26.51.md`, by the question each test names.

use jolyne::valentine::types::{
    ActorRuntimeId, BlockPos, EnumsActorEvent, EnumsPlayerRespawnState,
    InventoryTransactionPacketTransaction, ItemUseInventoryTransaction, Vec3,
};
use jolyne::valentine::{InventoryTransactionPacket, RespawnPacket};

use super::*;
use crate::entity::components::{HeldSlot, MainInventory};
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::fire::Burning;
use crate::entity::player_life::respawn::PlayerSpawnPoint;
use crate::entity::player_life::sleep::Sleeping;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::item_use::held;
use crate::server::game::types::{ItemRegistryResource, block_network_ids};
use crate::server::game::{
    command_set_container_slot, commit_block_event, item_descriptor, world_stack,
};
use crate::world::ecs::ChunkData;
use crate::world::weather::sky;

/// On the platform, in reach of the player.
const CELL: IVec3 = IVec3::new(7, 16, 8);
const TOP: u8 = 1;
const SESSION: u64 = 1;

/// One player on the platform of one dimension.
struct Arena {
    server: GameServer,
    player: Joined,
    dimension: Dimension,
}

impl Arena {
    fn new(dimension: Dimension) -> Self {
        let mut server = server();
        let player = join(&mut server, SESSION, dimension);
        Self {
            server,
            player,
            dimension,
        }
    }

    fn world<R>(&mut self, f: impl FnOnce(&mut World) -> R) -> R {
        within(self.server.ecs.world_mut(), self.dimension, f).expect("the server runs it")
    }

    fn run(&mut self, line: &str) {
        succeed(&mut self.server, self.dimension, line);
    }

    /// `/setblock` at `pos`.
    fn set(&mut self, pos: IVec3, block: &str) {
        self.run(&format!("setblock {} {} {} {block}", pos.x, pos.y, pos.z));
    }

    /// Air at `pos`, whatever is there.
    fn clear(&mut self, pos: IVec3) {
        self.world(|world| set_block(world, pos, *blocks::AIR, false));
    }

    /// A tick, and what plugins let happen after it.
    fn tick(&mut self) {
        crate::server::game::test_support::end_turns(&mut self.server);
        self.server.tick();
        self.world(|world| {
            let events = world.resource_mut::<EventBuffer>().drain();
            for event in events {
                if matches!(
                    event,
                    ServerEvent::BlockBreak { .. } | ServerEvent::BlockPlace { .. }
                ) {
                    commit_block_event(world, &event);
                }
            }
        });
    }

    fn ticks(&mut self, count: usize) {
        for _ in 0..count {
            self.tick();
        }
    }

    fn hold(&mut self, item: &str) {
        let player = self.player.actor.entity();
        self.world(|world| {
            let stack = world_stack(world, item, 1).expect(item).into_slot();
            let mut inventory = world.get_mut::<MainInventory>(player).unwrap();
            inventory.0.set_item(0, stack).unwrap();
            *world.get_mut::<HeldSlot>(player).unwrap() = HeldSlot(0);
        });
    }

    fn held(&mut self) -> String {
        let player = self.player.actor.entity();
        self.world(|world| held(world, player).map_or(String::new(), |(_, s)| s.item_id().into()))
    }

    /// The player clicks the top of the block at `pos` with what it holds, which
    /// the click names.
    fn click(&mut self, pos: IVec3) {
        let player = self.player.actor.entity();
        let packet = self.world(|world| {
            let eyes = world.get::<Position>(player).unwrap().0.as_vec3();
            let items = &world.resource::<ItemRegistryResource>().0;
            let item = held(world, player).map_or_else(Default::default, |(_, stack)| {
                item_descriptor(&stack, items, block_network_ids(world)).unwrap()
            });
            InventoryTransactionPacket {
                transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(
                    Box::new(ItemUseInventoryTransaction {
                        position: BlockPos {
                            x: pos.x,
                            y: pos.y,
                            z: pos.z,
                        },
                        face: TOP,
                        slot: 0,
                        item,
                        from_position: vec3(eyes),
                        click_position: vec3(glam::Vec3::splat(0.5)),
                        ..Default::default()
                    }),
                ),
                ..Default::default()
            }
        });
        self.server.route_packets(vec![(SESSION, inbound(packet))]);
        self.tick();
    }

    fn name(&mut self, pos: IVec3) -> String {
        let state = self.world(|world| world.block_at(pos)).expect("loaded");
        let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
        entry.string_id.trim_start_matches("minecraft:").to_owned()
    }

    fn value(&mut self, pos: IVec3, property: &str) -> Option<StateValue> {
        let state = self.world(|world| world.block_at(pos))?;
        let entry = BlockRegistry::vanilla().get_by_runtime_id(state)?;
        entry.state_value(state, property)
    }

    fn has<C: Component>(&mut self) -> bool {
        let player = self.player.actor.entity();
        self.world(|world| world.get::<C>(player).is_some())
    }
}

fn vec3(at: glam::Vec3) -> Vec3 {
    Vec3 {
        x: at.x,
        y: at.y,
        z: at.z,
    }
}

fn is_sound(packet: &McpePacketData, name: &str, at: IVec3) -> bool {
    let centre = vec3(at.as_vec3() + 0.5);
    matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
        if &*sound.sound_event == name && sound.position == centre)
}

fn is_event(packet: &McpePacketData, id: i32) -> bool {
    matches!(packet, McpePacketData::LevelEventPacket(event) if event.event_id == id)
}

/// Where in `packets` the first is that `is` what it is asked about.
#[track_caller]
fn place(packets: &[McpePacketData], is: impl Fn(&McpePacketData) -> bool) -> usize {
    packets.iter().position(is).expect("it was sent")
}

/// Q8, with a player's buckets. Lava stays lava, and a block that would hold
/// the water stays dry too.
#[test]
fn a_buckets_water_is_gone_in_the_nether_alone() {
    for dimension in Dimension::ALL {
        let mut arena = Arena::new(dimension);
        let ground = CELL - IVec3::Y;
        arena.hold("minecraft:lava_bucket");
        arena.click(ground);
        assert_eq!(arena.name(CELL), "lava", "{dimension}");
        arena.clear(CELL);

        let dry = dimension == Nether;
        for (block, clicked) in [("air", ground), ("oak_fence", CELL)] {
            let case = format!("into {block} in {dimension}");
            if block != "air" {
                arena.set(CELL, block);
            }
            arena.hold("minecraft:water_bucket");
            arena.player.drain();
            arena.click(clicked);
            let layer = arena.world(|world| world.second_layer_at(CELL));
            let wet = arena.name(CELL) == "water" || layer != Some(*blocks::AIR);
            assert_eq!(wet, !dry, "{case}");
            assert_eq!(arena.held(), "minecraft:bucket", "{case}");
            let packets = arena.player.drain();
            let fizzed = packets.iter().filter(|p| is_sound(p, "fizz", CELL));
            assert_eq!(fizzed.count(), usize::from(dry), "{case}");
            arena.clear(CELL);
        }
    }
}

/// Q8: water a command sets stays in the Nether, and flows once it is woken.
#[test]
fn water_set_by_a_command_stays_and_flows_everywhere() {
    for dimension in Dimension::ALL {
        let mut arena = Arena::new(dimension);
        arena.set(CELL, "water");
        arena.ticks(20);
        assert_eq!(arena.name(CELL), "water", "{dimension}");
        assert_eq!(arena.name(CELL + IVec3::X), "air", "{dimension}");
        arena.set(CELL + IVec3::Y, "stone");
        arena.ticks(7);
        assert_eq!(arena.name(CELL), "water", "{dimension}");
        assert_eq!(arena.name(CELL + IVec3::X), "water", "{dimension}");
    }
}

/// Q8: a dispenser's water and fish buckets.
#[test]
fn a_dispensers_water_is_gone_in_the_nether_and_its_fish_is_not() {
    let front = CELL + IVec3::X;
    for dimension in Dimension::ALL {
        let mut arena = Arena::new(dimension);
        let dry = dimension == Nether;
        for (bucket, fish) in [("water_bucket", 0), ("cod_bucket", 1)] {
            let case = format!("{bucket} in {dimension}");
            arena.set(CELL, "dispenser [\"facing_direction\"=5]");
            arena.world(|world| {
                let stack = world_stack(world, &format!("minecraft:{bucket}"), 1).unwrap();
                let stack = stack.into_slot();
                assert!(command_set_container_slot(world, CELL, 0, stack));
            });
            arena.player.drain();
            arena.set(CELL - IVec3::Z, "redstone_block");
            let mut left = String::new();
            for _ in 0..20 {
                arena.tick();
                let slots = arena.world(|world| command_container_slots(world, CELL));
                left = slots.unwrap()[0].item_id().to_owned();
                if left == "minecraft:bucket" {
                    break;
                }
            }
            assert_eq!(left, "minecraft:bucket", "{case}");
            assert_eq!(arena.name(front) == "air", dry, "{case}");
            let cods = arena.world(|world| {
                let mut mobs = world.query::<&MobKind>();
                let cod = |kind: &&MobKind| &*kind.0.identifier == "minecraft:cod";
                mobs.iter(world).filter(cod).count()
            });
            assert_eq!(cods, fish, "{case}");

            // The smoke, the fizz, the click.
            let packets = arena.player.drain();
            let click = place(&packets, |packet| {
                matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                    if &*sound.sound_event == "block.click")
            });
            let smoke = place(&packets, |packet| is_event(packet, 2000));
            assert!(smoke < click, "{case}");
            let fizz = packets.iter().position(|p| is_sound(p, "fizz", front));
            assert_eq!(fizz.is_some(), dry, "{case}");
            assert!(
                fizz.is_none_or(|fizz| smoke < fizz && fizz < click),
                "{case}"
            );
            for pos in [CELL - IVec3::Z, front, CELL] {
                arena.clear(pos);
            }
        }
    }
}

/// Q8: ice melts and breaks to water, in the Nether to nothing.
#[test]
fn ice_leaves_no_water_in_the_nether() {
    for dimension in Dimension::ALL {
        let mut arena = Arena::new(dimension);
        let left = if dimension == Nether { "air" } else { "water" };
        arena.set(CELL, "ice");
        arena.set(CELL, "air destroy");
        assert_eq!(arena.name(CELL), left, "broken, {dimension}");
        // Nothing under it to hold its water.
        let high = CELL + IVec3::Y * 4;
        arena.set(high, "ice");
        arena.set(high, "air destroy");
        assert_eq!(arena.name(high), "air", "in the air, {dimension}");

        arena.clear(CELL);
        arena.set(CELL, "ice");
        arena.set(CELL + IVec3::X, "glowstone");
        arena.run("gamerule randomtickspeed 2048");
        tick_until(&mut arena.server, "the ice melts", |server| {
            let ice = within(server.ecs.world_mut(), dimension, |world| {
                world.block_at(CELL)
            });
            ice.flatten() != Some(crate::registry::block::BlockId::ICE.0)
        });
        assert_eq!(arena.name(CELL), left, "melted, {dimension}");
    }
}

/// A survival player's break leaves water as a command's does, but for silk
/// touch and in creative mode. Not measured on BDS.
#[test]
fn ice_a_player_breaks_leaves_its_water() {
    use crate::entity::components::GameMode;
    use crate::item::enchant::with_enchantments;
    use unastar_rules::ids::Enchantment;

    let broken = |dimension, mode: GameMode, silk: bool| {
        let mut arena = Arena::new(dimension);
        arena.set(CELL, "ice");
        arena.hold("minecraft:diamond_pickaxe");
        let player = arena.player.actor.entity();
        arena.world(|world| {
            *world.get_mut::<GameMode>(player).unwrap() = mode;
            if silk {
                let mut inventory = world.get_mut::<MainInventory>(player).unwrap();
                let pick = inventory.0.slots()[0].clone();
                let pick = with_enchantments(&pick, [(Enchantment::SilkTouch, 1)]);
                inventory.0.set_item(0, pick).unwrap();
            }
            let event = ServerEvent::BlockBreak {
                entity: player,
                player_id: String::new(),
                position: CELL.into(),
                block_id: world.block_at(CELL).unwrap(),
            };
            commit_block_event(world, &event);
        });
        arena.name(CELL)
    };
    assert_eq!(broken(Overworld, GameMode::Survival, false), "water");
    assert_eq!(broken(Overworld, GameMode::Survival, true), "air");
    assert_eq!(broken(Overworld, GameMode::Creative, false), "air");
    assert_eq!(broken(Nether, GameMode::Survival, false), "air");
}

/// Q8: a wet sponge dries the moment it is set, by a command or by hand, and no
/// client hears of the wet one.
#[test]
fn a_wet_sponge_dries_in_the_nether() {
    for dimension in Dimension::ALL {
        let mut arena = Arena::new(dimension);
        let (dry, left) = match dimension {
            Nether => (1, "sponge"),
            _ => (0, "wet_sponge"),
        };
        arena.player.drain();
        arena.set(CELL, "wet_sponge");
        assert_eq!(arena.name(CELL), left, "{dimension}");
        // Changes go out with the tick.
        arena.tick();
        let dried = |packet: &McpePacketData| is_event(packet, 3501);
        let packets = arena.player.drain();
        let events = packets.iter().filter(|packet| dried(packet)).count();
        assert_eq!(events, dry, "{dimension}");
        let shown = packets.iter().filter(|packet| {
            matches!(packet, McpePacketData::UpdateBlockPacket(update)
                if update.block_position.x == CELL.x && update.block_position.z == CELL.z)
        });
        assert_eq!(shown.count(), 1, "{dimension}");

        arena.set(CELL, "air");
        arena.hold("minecraft:wet_sponge");
        arena.click(CELL - IVec3::Y);
        assert_eq!(arena.name(CELL), left, "by hand, {dimension}");
        assert_eq!(arena.player.count(dried), dry, "by hand, {dimension}");
    }
}

/// Q14: ticks a step and blocks far of lava on a floor, in worlds of the
/// server and not only of the replayed sweep.
#[test]
fn lava_runs_as_fast_and_as_far_as_its_dimension_says() {
    for (dimension, delay, reach) in [(Overworld, 30, 3), (Nether, 10, 7), (TheEnd, 30, 3)] {
        let mut arena = Arena::new(dimension);
        // Eastwards it stays in one chunk.
        let source = IVec3::new(20, 16, 8);
        let run = arena.server.in_dimension(dimension, |server| {
            tick_until_loaded(server, &[source], GameServer::tick);
        });
        run.expect("the server runs it");
        arena.set(source, "lava");
        arena.set(source + IVec3::Y, "stone");
        let mut came = Vec::new();
        for tick in 1..=delay * (reach + 2) {
            arena.tick();
            let next = source + IVec3::X * (came.len() as i32 + 1);
            if arena.name(next) == "lava" {
                came.push(tick);
            }
        }
        let steps: Vec<i32> = (1..=reach).map(|step| step * delay).collect();
        assert_eq!(came, steps, "{dimension}");
    }
}

/// Q14: fire on stone goes out in the Overworld and burns on in the End.
#[test]
fn fire_on_stone_burns_on_in_the_end() {
    let mut server = server();
    let _here = join(&mut server, 1, Overworld);
    let _there = join(&mut server, 2, TheEnd);
    let burning = |server: &mut GameServer, dimension| {
        let state = within(server.ecs.world_mut(), dimension, |world| {
            world.block_at(CELL)
        });
        state.flatten() != Some(*blocks::AIR)
    };
    for dimension in [Overworld, TheEnd] {
        succeed(&mut server, dimension, "setblock 7 16 8 fire");
    }
    let mut ticks = 0;
    tick_until(&mut server, "the Overworld's fire goes out", |server| {
        ticks += 1;
        !burning(server, Overworld)
    });
    for _ in 0..ticks {
        server.tick();
        assert!(burning(&mut server, TheEnd));
    }
}

/// Q11: no daylight burns the undead where there is no sky, not even beside a
/// light; and the one weather rains on the Overworld alone.
#[test]
fn without_a_sky_nothing_burns_by_day_and_no_rain_falls() {
    for dimension in Dimension::ALL {
        let mut arena = Arena::new(dimension);
        arena.run("gamemode creative @a");
        arena.run("difficulty easy");
        arena.run("time set noon");
        arena.set(CELL + IVec3::X, "glowstone");
        let zombie = arena.world(|world| {
            let at = CELL.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
            spawn_mob(world, "minecraft:zombie", at, 0.0, SpawnCause::Spawned).unwrap()
        });
        let mut burned = false;
        for _ in 0..60 {
            arena.tick();
            burned |= arena.world(|world| world.get::<Burning>(zombie).is_some());
        }
        let sky = dimension == Overworld;
        assert_eq!(burned, sky, "{dimension}");

        // The same biome everywhere: it is the dimension that has no rain.
        arena.world(|world| {
            let chunk = world.resource::<ChunkManager>().get_by_coords(0, 0);
            let mut chunk = world.get_mut::<ChunkData>(chunk.unwrap()).unwrap();
            let plains = unastar_data::biomes::get("minecraft:plains").unwrap();
            chunk.inner.set_biome(plains.id);
        });
        arena.run("weather rain");
        arena.ticks(100);
        let high = CELL + IVec3::Y * 20;
        let climate = arena.world(|world| sky::climate_at(world, high));
        let rains = arena.world(|world| sky::falling_on(world, high));
        assert_eq!(climate.is_some(), sky, "{dimension}");
        let open = arena.world(|world| sky::open_to_sky(world, high));
        assert_eq!(open, sky, "{dimension}");
        assert_eq!(rains, climate, "{dimension}");
    }
}

fn is_text(packet: &McpePacketData, key: &str) -> bool {
    matches!(packet, McpePacketData::TextPacket(text)
        if format!("{:?}", text.body).contains(key))
}

/// Q9: nobody sleeps outside the Overworld. The bed blows up, both halves gone,
/// kills the player beside it with a text of its own and sets no spawn point.
/// With the rule off nothing happens.
#[test]
fn beds_blow_up_outside_the_overworld() {
    // Three blocks away is too far for a sleeper.
    let (foot, head) = (CELL - IVec3::X, CELL);
    let clicked = |dimension, explodes: bool| {
        let mut arena = Arena::new(dimension);
        arena.run("time set midnight");
        arena.run(&format!("gamerule respawnblocksexplode {explodes}"));
        arena.set(foot, "bed [\"direction\"=3,\"head_piece_bit\"=false]");
        arena.set(head, "bed [\"direction\"=3,\"head_piece_bit\"=true]");
        arena.player.drain();
        arena.click(foot);
        let died = health(&arena.server, arena.player.actor) == Some(0.0);
        let by_bed = |packet: &McpePacketData| is_text(packet, "death.attack.explosion.by.bed");
        assert_eq!(arena.player.count(by_bed) > 0, died, "{dimension}");
        let beds = [foot, head].map(|half| arena.name(half) == "bed");
        assert_eq!(beds[0], beds[1], "{dimension}: half a bed");
        let asleep = arena.has::<Sleeping>();
        assert_eq!(asleep, arena.has::<PlayerSpawnPoint>(), "{dimension}");
        (beds[0], died, asleep)
    };
    for explodes in [true, false] {
        assert_eq!(clicked(Overworld, explodes), (true, false, true));
        for dimension in [Nether, TheEnd] {
            assert_eq!(clicked(dimension, explodes), (!explodes, explodes, false));
        }
    }
}

/// Outside the Overworld a bed that blows up shows its other half's particles first
/// (Q9), and a straw bed is gone without a blast.
#[test]
fn a_straw_bed_ends_without_a_blast_outside_the_overworld() {
    let (foot, head) = (CELL - IVec3::X, CELL);
    for (straw, dimension) in [(true, Nether), (true, TheEnd), (false, Nether)] {
        let mut arena = Arena::new(dimension);
        let (block, facing) = if straw {
            ("straw_bed", r#""minecraft:cardinal_direction"="east""#)
        } else {
            ("bed", r#""direction"=3"#)
        };
        arena.set(
            foot,
            &format!("{block} [{facing},\"head_piece_bit\"=false]"),
        );
        arena.set(head, &format!("{block} [{facing},\"head_piece_bit\"=true]"));
        arena.player.drain();
        arena.click(foot);
        assert_ne!(arena.name(foot), block, "{dimension}");
        assert_ne!(arena.name(head), block, "{dimension}");
        let died = health(&arena.server, arena.player.actor) == Some(0.0);
        assert_eq!(died, !straw, "{dimension}");
        let particles = |event: &McpePacketData| matches!(event, McpePacketData::LevelEventPacket(event) if event.event_id == 2021);
        assert_eq!(arena.player.count(particles), usize::from(!straw));
        assert!(!arena.has::<PlayerSpawnPoint>() && !arena.has::<Sleeping>());
    }
}

/// A click on a charged anchor explodes but in the Nether (Q9).
#[test]
fn an_anchor_explodes_outside_the_nether() {
    for dimension in Dimension::ALL {
        let mut arena = Arena::new(dimension);
        arena.set(CELL, "respawn_anchor [\"respawn_anchor_charge\"=1]");
        arena.click(CELL);
        let works = dimension == Nether;
        assert_eq!(arena.name(CELL) == "respawn_anchor", works, "{dimension}");
        assert_eq!(arena.has::<PlayerSpawnPoint>(), works, "{dimension}");
    }
}

/// Q10: an anchor's charge brings its player back where it clicked it. What an
/// empty one does is in `dimension/travel/tests.rs`.
#[test]
fn an_anchor_brings_a_player_back_for_a_charge() {
    let mut arena = Arena::new(Nether);
    let player = arena.player.actor.entity();
    let point = HOME.floor().as_ivec3();
    let charge = |arena: &mut Arena| arena.value(CELL, "respawn_anchor_charge");
    arena.set(CELL, "respawn_anchor [\"respawn_anchor_charge\"=1]");
    let set = |packets: &[McpePacketData]| -> Vec<([i32; 3], i32, [i32; 3])> {
        let pos = |at: &BlockPos| [at.x, at.y, at.z];
        packets
            .iter()
            .filter_map(|packet| match packet {
                McpePacketData::SetSpawnPositionPacket(set) => Some((
                    pos(&set.block_position),
                    set.dimensiontype.value,
                    pos(&set.spawn_block_pos),
                )),
                _ => None,
            })
            .collect()
    };
    arena.player.drain();
    let heard = |packets: &[McpePacketData]| {
        let told = |packet: &&McpePacketData| is_text(packet, "tile.respawn_anchor.respawnSet");
        let sound = |packet: &&McpePacketData| is_sound(packet, "respawn_anchor.set_spawn", CELL);
        let count = |is: &dyn Fn(&&McpePacketData) -> bool| packets.iter().filter(is).count();
        (count(&told), count(&sound))
    };
    arena.click(CELL);
    let packets = arena.player.drain();
    assert_eq!(set(&packets), [(point.to_array(), 1, CELL.to_array())]);
    assert_eq!(heard(&packets), (1, 1));
    // Another click on the same anchor says nothing.
    arena.click(CELL);
    let packets = arena.player.drain();
    assert!(set(&packets).is_empty());
    assert_eq!(heard(&packets), (0, 0));
    assert_eq!(
        charge(&mut arena),
        Some(StateValue::Int(1)),
        "a click is free"
    );

    // Dies somewhere else, and its client asks to come back.
    let die = |arena: &mut Arena| -> Vec<McpePacketData> {
        arena.world(|world| {
            world.get_mut::<Position>(player).unwrap().0 += DVec3::new(-3.0, 0.0, -3.0);
            assert!(kill_player(world, player));
        });
        arena.tick();
        arena.player.drain();
        let ready = RespawnPacket {
            position: vec3(glam::Vec3::ZERO),
            state: EnumsPlayerRespawnState::ClientReadyToSpawn,
            player_runtime_id: ActorRuntimeId {
                actor_runtime_id: SESSION,
            },
        };
        arena.server.route_packets(vec![(SESSION, inbound(ready))]);
        arena.tick();
        arena.player.drain()
    };
    let alive = |packet: &McpePacketData| {
        matches!(packet, McpePacketData::ActorEventPacket(event)
            if event.event_id == EnumsActorEvent::SpawnAlive)
    };
    let ready = |packet: &McpePacketData| {
        matches!(packet, McpePacketData::RespawnPacket(respawn)
            if respawn.state == EnumsPlayerRespawnState::ReadyToSpawn)
    };

    let packets = die(&mut arena);
    let feet = arena.world(|world| world.get::<Position>(player).unwrap().0)
        - DVec3::Y * PLAYER_EYE_HEIGHT;
    assert!(feet.distance(HOME) < 0.01, "back at {feet}");
    assert_eq!(charge(&mut arena), Some(StateValue::Int(0)));
    // Ready to spawn, the sound, the anchor, the living player.
    let order = [
        place(&packets, ready),
        place(&packets, |p| is_sound(p, "respawn_anchor.deplete", CELL)),
        place(&packets, |p| {
            matches!(p, McpePacketData::UpdateBlockPacket(update)
                if update.block_position.x == CELL.x && update.block_position.z == CELL.z)
        }),
        place(&packets, alive),
    ];
    assert!(order.is_sorted(), "{order:?}");
    assert!(set(&packets).is_empty());
}
