//! Fishing against BDS 1.26.51: `testdata/bds-fishing.json` holds seven casts
//! of a client-diff recording (its `source`; `tools/bds-sweep/fishing_fixture.py`
//! cut it): the client's own packets are routed through the server and the
//! hook is compared with what BDS sent, tick by tick.

use jolyne::valentine::types::DataItemEntryPayload;
use jolyne::valentine::{McpePacket, McpePacketData};

use super::*;
use crate::entity::components::ItemEntityStack;
use crate::entity::geometry::look_at;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::xp_orb::XpOrb;
use crate::item::enchant::{durability_damage, with_enchantments};
use crate::item::test_support::{VANILLA, stack};
use crate::server::game::capture_replay::{Replay, SESSION, decode};
use crate::world::ecs::{ChunkData, ChunkManager};
use crate::world::weather::{Weather, WeatherState, set_weather};

#[derive(serde::Deserialize)]
struct Capture {
    casts: Vec<Cast>,
}

#[derive(serde::Deserialize)]
struct Cast {
    name: String,
    look_at: [f64; 3],
    lure: u8,
    /// The client's packets that cast the hook and reeled it in.
    cast: String,
    reel: Option<String>,
    /// What reeling in cost the rod.
    wear: Option<i32>,
    /// Ticks after the hook appeared, and the packet BDS sent.
    packets: Vec<(u64, String)>,
}

impl Cast {
    fn packets(&self) -> Vec<(u64, McpePacketData)> {
        self.packets
            .iter()
            .map(|(tick, hex)| (*tick, decode(hex)))
            .collect()
    }

    /// The ticks BDS sent `event` for the hook.
    fn events(&self, event: EnumsActorEvent) -> Vec<u64> {
        self.packets()
            .iter()
            .filter(|(_, packet)| {
                matches!(packet, McpePacketData::ActorEventPacket(p) if p.event_id == event)
            })
            .map(|(tick, _)| *tick)
            .collect()
    }

    /// `(tick, x, z, angle)` of the approaching fish.
    fn approach(&self) -> Vec<(u64, f64, f64, f64)> {
        self.fish()
            .into_iter()
            .filter_map(|(tick, x, z, angle)| Some((tick, x, z, angle?)))
            .collect()
    }

    /// `(tick, x, z, angle)` of the fish the hook's actor data shows; a splash
    /// has no angle.
    fn fish(&self) -> Vec<(u64, f64, f64, Option<f64>)> {
        self.packets()
            .iter()
            .filter_map(|(tick, packet)| {
                let McpePacketData::SetActorDataPacket(data) = packet else {
                    return None;
                };
                let float = |key: u32| {
                    data.actor_data
                        .data
                        .iter()
                        .find_map(|row| match &row.payload {
                            DataItemEntryPayload::DataItemFloatPayload(f) if row.id == key => {
                                Some(f64::from(f.value))
                            }
                            _ => None,
                        })
                };
                Some((
                    *tick,
                    float(ids::FISHX)?,
                    float(ids::FISHZ)?,
                    float(ids::FISHANGLE),
                ))
            })
            .collect()
    }
}

fn casts() -> Vec<Cast> {
    let capture: Capture = serde_json::from_str(include_str!("../testdata/bds-fishing.json"))
        .expect("the fishing capture");
    assert_eq!(capture.casts.len(), 7);
    capture.casts
}

fn cast_named(name: &str) -> Cast {
    casts()
        .into_iter()
        .find(|cast| cast.name == name)
        .expect(name)
}

/// The recording's place: the player at (0.5, -60, 0.5), water three deep in
/// x -2..=2 and z 3..=8 under a clear sky, held in stone.
struct Pond(Replay);

impl Pond {
    fn new() -> Self {
        let mut replay = Replay::new();
        for x in -3..=3 {
            for z in 2..=9 {
                for y in -64..=-61 {
                    let wet = (-2..=2).contains(&x) && (3..=8).contains(&z) && y > -64;
                    let block = if wet {
                        "minecraft:water"
                    } else {
                        "minecraft:stone"
                    };
                    replay.set(IVec3::new(x, y, z), block);
                }
            }
        }
        // The spawn platform of the test world hangs over the pond: open the
        // sky where the hook floats.
        for y in 0..16 {
            replay.set(IVec3::new(0, y, 3), "minecraft:air");
        }
        let mut pond = Self(replay);
        pond.hold_rod(&[]);
        pond
    }

    fn world(&mut self) -> &mut World {
        self.0.world()
    }

    fn hold_rod(&mut self, enchantments: &[(Enchantment, u8)]) {
        let rod = with_enchantments(&stack(FISHING_ROD, 1), enchantments.iter().copied());
        self.0.put(0, rod);
        self.0.select(0);
    }

    fn look(&mut self, at: [f64; 3]) {
        let player = self.0.player;
        let world = self.world();
        let eye = world.get::<Position>(player).unwrap().0;
        let (yaw, pitch) = look_at(eye, DVec3::from_array(at));
        *world.get_mut::<Rotation>(player).unwrap() = Rotation::with_head_yaw(yaw, pitch, yaw);
    }

    /// Route a recorded use of the rod and run the tick that handles it.
    fn click(&mut self, packet: &str) {
        self.0.route(McpePacket::from(decode(packet)));
        self.0.tick();
    }

    /// Cast as the recording did, up to the end of the hook's first tick.
    fn cast(&mut self, cast: &Cast) -> Entity {
        self.look(cast.look_at);
        self.click(&cast.cast);
        // It is announced and flies from the next tick on.
        self.0.tick();
        self.hook().expect("a hook is out")
    }

    fn hook(&mut self) -> Option<Entity> {
        let player = self.0.player;
        self.world().get::<CastHook>(player).map(|cast| cast.0)
    }

    fn hooks(&mut self) -> usize {
        self.count::<FishingHook>()
    }

    fn state(&mut self, hook: Entity) -> FishingHook {
        *self.world().get::<FishingHook>(hook).expect("the hook")
    }

    fn at(&mut self, actor: Entity) -> DVec3 {
        self.world().get::<Position>(actor).expect("its position").0
    }

    fn velocity(&mut self, actor: Entity) -> DVec3 {
        self.world().get::<Velocity>(actor).expect("its velocity").0
    }

    fn set_phase(&mut self, hook: Entity, phase: BitePhase) {
        self.world()
            .get_mut::<FishingHook>(hook)
            .expect("the hook")
            .bite
            .phase = phase;
    }

    /// Tick until the hook floats.
    fn float(&mut self, hook: Entity) {
        for _ in 0..20 {
            if self.state(hook).state == HookState::Bobbing {
                return;
            }
            self.0.tick();
        }
        panic!("the hook never reached the water");
    }

    fn count<C: Component>(&mut self) -> usize {
        let world = self.world();
        world.query::<&C>().iter(world).count()
    }

    fn rod_damage(&mut self) -> i32 {
        let player = self.0.player;
        let (_, rod) = held(self.world(), player).expect("the rod");
        durability_damage(&rod)
    }

    fn cow(&mut self) -> Entity {
        let at = DVec3::new(0.5, -60.0, -3.5);
        spawn_mob(self.world(), "minecraft:cow", at, 0.0, SpawnCause::Spawned).unwrap()
    }
}

fn close(ours: DVec3, bds: &jolyne::valentine::types::Vec3, within: f64) -> bool {
    let bds = DVec3::new(f64::from(bds.x), f64::from(bds.y), f64::from(bds.z));
    ours.distance(bds) <= within
}

/// Every cast flies where BDS's did, lands where and when it did, and floats
/// at its height until a fish bites.
#[test]
fn hooks_fly_land_and_bob_like_bds() {
    let mut heights = 0;
    for cast in casts() {
        let mut pond = Pond::new();
        let lure = [(Enchantment::Lure, cast.lure)];
        pond.hold_rod(if cast.lure > 0 { &lure } else { &[] });
        let cow = (cast.name == "cow").then(|| pond.cow());
        let bite = cast.events(EnumsActorEvent::FishhookHooktime);
        let end = bite.first().copied().unwrap_or(u64::MAX);
        let hook = pond.cast(&cast);
        let sent = pond.0.drain();
        let mut tick = 0;
        for (due, packet) in cast.packets() {
            if due >= end || matches!(packet, McpePacketData::RemoveActorPacket(_)) {
                break;
            }
            while tick < due {
                if pond.state(hook).state == HookState::Bobbing {
                    // No bite of ours moves the hook.
                    pond.set_phase(hook, BitePhase::Waiting { ticks: 10_000 });
                }
                pond.0.tick();
                tick += 1;
            }
            let context = format!("{} tick {tick}", cast.name);
            match packet {
                McpePacketData::AddActorPacket(bds) => {
                    let ours = sent
                        .iter()
                        .find_map(|packet| match packet {
                            McpePacketData::AddActorPacket(add)
                                if add.actor_type == bds.actor_type =>
                            {
                                Some(add)
                            }
                            _ => None,
                        })
                        .expect("our hook is announced");
                    let vec = |v: &jolyne::valentine::types::Vec3| {
                        DVec3::new(f64::from(v.x), f64::from(v.y), f64::from(v.z))
                    };
                    assert!(close(vec(&ours.position), &bds.position, 1e-3), "{context}");
                    assert!(close(vec(&ours.velocity), &bds.velocity, 1e-3), "{context}");
                }
                McpePacketData::MoveActorDeltaPacket(bds) => {
                    let ours = pond.at(hook);
                    // In the air to a millimetre; in water without BDS's swell.
                    let within = if tick < 2 { 1e-3 } else { 0.025 };
                    for (ours, bds) in [
                        (ours.x, bds.move_data.new_position_x),
                        (ours.y, bds.move_data.new_position_y),
                        (ours.z, bds.move_data.new_position_z),
                    ] {
                        let Some(bds) = bds else { continue };
                        assert!(
                            (ours - f64::from(bds)).abs() <= within,
                            "{context}: {ours} {bds}"
                        );
                        heights += usize::from(tick >= 2);
                    }
                }
                McpePacketData::SetActorMotionPacket(bds) if cow.is_none() => {
                    assert!(close(pond.velocity(hook), &bds.motion, 1e-3), "{context}");
                }
                _ => {}
            }
        }
        if let Some(cow) = cow {
            assert_eq!(pond.state(hook).state, HookState::Hooked(cow));
        }
    }
    assert!(heights > 100, "{heights} heights compared");
}

/// The hook is announced with the flags BDS announces it with (gravity and
/// collision of its `physics`, invisible at first) and its owner, and is the
/// family and size of its definition.
#[test]
fn the_hook_is_announced_like_bds() {
    let cast = cast_named("water 1");
    let flags = |packet: &McpePacketData| {
        let McpePacketData::AddActorPacket(add) = packet else {
            return None;
        };
        let long = |key: u32| {
            add.actor_data
                .data
                .iter()
                .find_map(|row| match &row.payload {
                    DataItemEntryPayload::DataItemInt64Payload(v) if row.id == key => Some(v.value),
                    _ => None,
                })
        };
        (&*add.actor_type == "minecraft:fishing_hook")
            .then(|| (long(ids::RESERVED_0), long(ids::OWNER)))
    };
    let (bds, bds_owner) = flags(&cast.packets()[0].1).expect("BDS announces the hook");
    assert!(bds.is_some() && bds_owner.is_some());
    let mut pond = Pond::new();
    let hook = pond.cast(&cast);
    let (ours, owner) = pond
        .0
        .drain()
        .iter()
        .find_map(flags)
        .expect("we announce it");
    assert_eq!(ours, bds);
    let player = pond.0.player;
    assert_eq!(owner, drop_thrower_id(pond.world(), player));
    for family in ["projectile", "fishing_hook"] {
        assert!(crate::entity::mob::events::is_family(
            pond.world(),
            hook,
            family
        ));
    }
    let metadata = pond.world().get::<EntityMetadata>(hook).unwrap();
    for key in [ids::RESERVED_053, ids::RESERVED_054] {
        assert!(matches!(
            metadata.get(key),
            Some(DataItemEntryPayload::DataItemFloatPayload(size)) if size.value == 0.15
        ));
    }
}

/// The hook that catches on a cow hits it as BDS's did and hangs at 0.8 of its
/// height, named as its target.
#[test]
fn a_hooked_cow_is_hit_and_carries_the_hook() {
    let cast = cast_named("cow");
    let bds = cast
        .packets()
        .into_iter()
        .find_map(|(tick, packet)| match packet {
            McpePacketData::SetActorMotionPacket(p) if tick == 1 => Some(p.motion),
            _ => None,
        })
        .expect("BDS pushed the cow");
    let mut pond = Pond::new();
    let cow = pond.cow();
    let hook = pond.cast(&cast);
    pond.0.drain();
    pond.0.tick();
    assert_eq!(pond.state(hook).state, HookState::Hooked(cow));
    assert!(
        close(pond.velocity(cow), &bds, 0.05),
        "{}",
        pond.velocity(cow)
    );
    let hurt = pond.0.drain().into_iter().any(|packet| {
        matches!(packet, McpePacketData::ActorEventPacket(p) if p.event_id == EnumsActorEvent::Hurt)
    });
    assert!(hurt, "viewers see it hurt");
    // A kill soon after pays the angler, as BDS's did.
    assert!(crate::entity::mob::combat::death::last_hit_by_player(
        pond.world(),
        cow
    ));
    // The unnamed sound of its hit goes on every tick, first where BDS played it.
    let hits = |packets: Vec<McpePacketData>| -> Vec<jolyne::valentine::types::Vec3> {
        packets
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::LevelSoundEventPacket(p) if &*p.sound_event == "undefined" => {
                    Some(p.position)
                }
                _ => None,
            })
            .collect()
    };
    let bds = hits(
        cast.packets()
            .into_iter()
            .map(|(_, packet)| packet)
            .collect(),
    );
    for tick in 0..5 {
        let at = pond.at(hook);
        assert!((at - pond.at(cow) - DVec3::Y * 1.3 * HOOKED_HEIGHT).length() < 1e-6);
        pond.0.tick();
        let ours = hits(pond.0.drain());
        assert_eq!(ours.len(), 1, "tick {tick}");
        assert!(close(at, &ours[0], 1e-3), "tick {tick}: {at}");
        if tick == 0 {
            assert!(close(at, &bds[0], 1e-3), "{at} {:?}", bds[0]);
        }
    }
    let id = drop_thrower_id(pond.world(), cow).unwrap();
    let metadata = pond.world().get::<EntityMetadata>(hook).unwrap();
    assert!(matches!(
        metadata.get(ids::TARGET),
        Some(DataItemEntryPayload::DataItemInt64Payload(target)) if target.value == id
    ));
    // Its flags as BDS sent them: gravity and collision gone.
    let flags = pond.world().get::<ActorFlags>(hook).unwrap();
    assert_eq!(flags.get(actor_flags::HAS_GRAVITY), Ok(false));
    assert_eq!(flags.get(actor_flags::HAS_COLLISION), Ok(false));

    pond.world().despawn(cow);
    pond.0.tick();
    assert_eq!(
        pond.state(hook).state,
        HookState::Flying,
        "it falls once the cow is gone"
    );
}

/// A visitor's hook catches nobody, and one that caught while its owner still
/// might pulls nobody any more.
#[test]
fn a_visitors_line_moves_nobody() {
    use crate::command::exec::PermissionLevel;
    use crate::server::game::client_packets::permissions::set_access;
    let cast = cast_named("cow");
    for demoted_first in [true, false] {
        let mut pond = Pond::new();
        let player = pond.0.player;
        let cow = pond.cow();
        if demoted_first {
            set_access(pond.world(), player, PermissionLevel::Visitor.into());
        }
        let hook = pond.cast(&cast);
        pond.0.tick();
        let hooked = pond.state(hook).state == HookState::Hooked(cow);
        assert_eq!(hooked, !demoted_first);
        set_access(pond.world(), player, PermissionLevel::Visitor.into());
        for _ in 0..4 {
            pond.0.tick();
        }
        let before = pond.velocity(cow);
        pond.click(cast.reel.as_ref().expect("the cow was reeled in"));
        let after = pond.velocity(cow);
        assert!(after.z <= before.z + 0.1, "{before} {after}");
        assert!(pond.hook().is_none());
    }
}

/// Reeling in costs the rod what it cost BDS's (a catch, too early, off the
/// ground, a cow), and the hook is gone.
#[test]
fn reeling_in_wears_the_rod_like_bds() {
    let mut compared = Vec::new();
    for cast in casts() {
        let (Some(reel), Some(wear)) = (&cast.reel, cast.wear) else {
            continue;
        };
        let mut pond = Pond::new();
        let cow = (cast.name == "cow").then(|| pond.cow());
        let hook = pond.cast(&cast);
        for _ in 0..4 {
            pond.0.tick();
        }
        if cast.name.starts_with("water") {
            pond.set_phase(hook, BitePhase::Biting { ticks: 10 });
        }
        let before = cow.map(|cow| pond.velocity(cow));
        pond.click(reel);
        assert_eq!(pond.rod_damage(), wear, "{}", cast.name);
        assert!(pond.hook().is_none() && pond.hooks() == 0, "{}", cast.name);
        if let Some((cow, before)) = cow.zip(before) {
            let after = pond.velocity(cow);
            assert!(
                after.z > before.z + 0.1 && after.y > before.y,
                "{before} {after}"
            );
        }
        compared.push(wear);
    }
    assert_eq!(compared, [1, 1, 1, 0, 2, 3]);
}

/// The three catches of the recording left the hook at the speed ours do.
#[test]
fn catches_fly_like_bds() {
    let mut compared = 0;
    for cast in casts() {
        for (_, packet) in cast.packets() {
            let McpePacketData::AddItemActorPacket(item) = packet else {
                continue;
            };
            assert!(item.is_from_fishing);
            // An item's position on the wire is the middle of its box.
            let hook = DVec3::new(
                f64::from(item.position.x),
                f64::from(item.position.y) - 0.125,
                f64::from(item.position.z),
            );
            let aim = DVec3::new(0.5, -60.0 + CATCH_AIM, 0.5);
            let ours = motion_along(aim - hook, CATCH_LIFT);
            assert!(close(ours, &item.velocity, 1e-4), "{}: {ours}", cast.name);
            compared += 1;
        }
    }
    assert_eq!(compared, 3);
}

/// A catch is marked as one for clients, comes to the player and is picked up;
/// 1 to 6 experience appears where BDS's did.
#[test]
fn a_catch_reaches_the_player_with_experience() {
    let cast = cast_named("water 1");
    let mut pond = Pond::new();
    let hook = pond.cast(&cast);
    pond.float(hook);
    pond.set_phase(hook, BitePhase::Biting { ticks: 10 });
    pond.0.drain();
    let player = pond.0.player;
    let world = pond.world();
    assert_eq!(reel(world, player, hook), WEAR_CATCH);
    remove_hook(world, hook);
    let orbs: Vec<(u32, DVec3)> = world
        .query::<(&XpOrb, &Position)>()
        .iter(world)
        .map(|(orb, position)| (orb.value, position.0))
        .collect();
    let bds: Vec<_> = cast
        .packets()
        .into_iter()
        .filter_map(|(_, packet)| match packet {
            McpePacketData::AddActorPacket(add) if &*add.actor_type == "minecraft:xp_orb" => {
                Some(add.position)
            }
            _ => None,
        })
        .collect();
    assert_eq!(bds.len(), 3, "BDS's catch gave 5 experience in three orbs");
    for (_, at) in &orbs {
        assert!(close(*at, &bds[0], 2e-3), "{at} {:?}", bds[0]);
    }
    let experience: u32 = orbs.iter().map(|(value, _)| value).sum();
    assert!(
        CATCH_EXPERIENCE.contains(&experience),
        "{experience} experience"
    );
    pond.0.tick();
    let caught =
        pond.0.drain().into_iter().any(
            |packet| matches!(packet, McpePacketData::AddItemActorPacket(p) if p.is_from_fishing),
        );
    assert!(caught, "the client is told it is a catch");
    assert_eq!(pond.count::<ItemEntityStack>(), 1);
    // BDS's catches were picked up after seven ticks.
    let mut ticks = 0;
    while pond.count::<ItemEntityStack>() > 0 {
        ticks += 1;
        assert!(ticks <= 15, "the catch never arrived");
        pond.0.tick();
    }
}

/// Reeling in outside a bite catches nothing.
#[test]
fn nothing_is_caught_before_the_bite() {
    let cast = cast_named("reeled early");
    let mut pond = Pond::new();
    let hook = pond.cast(&cast);
    pond.float(hook);
    pond.set_phase(
        hook,
        BitePhase::Approaching {
            ticks: 30,
            angle: 0.0,
        },
    );
    pond.click(cast.reel.as_deref().unwrap());
    assert_eq!(pond.count::<ItemEntityStack>() + pond.count::<XpOrb>(), 0);
}

/// The recorded waits: the fish starts as far away as it has ticks to go,
/// comes 0.1 closer each tick from the direction its angle says, and bites on
/// the next tick. Our cycle does the same from the same start.
#[test]
fn fish_approach_like_bds() {
    let mut waits = Vec::new();
    for cast in casts() {
        let bds = cast.approach();
        let Some(&(first, x, z, angle)) = bds.first() else {
            continue;
        };
        // The wait starts on the second tick in the water, tick 2.
        waits.push(first as i32 - 3);
        for &(tick, x, z, angle) in &bds {
            let far = x.hypot(z);
            assert!((angle.sin() * far - x).abs() < 0.01, "{} {tick}", cast.name);
            assert!((angle.cos() * far - z).abs() < 0.01, "{} {tick}", cast.name);
        }
        let ticks = (x.hypot(z) / APPROACH_STEP).round() as i32;
        let mut ours = BiteCycle {
            lure: cast.lure,
            phase: BitePhase::Approaching {
                ticks: ticks + 1,
                angle,
            },
        };
        let mut rng = StdRng::seed_from_u64(5);
        for &(tick, x, z, _) in &bds {
            let Some(BiteEvent::Approach { offset, .. }) = ours.tick(1, &mut rng) else {
                panic!("{} {tick}: no approach", cast.name);
            };
            assert!(
                (offset.length() - x.hypot(z)).abs() < 1e-3,
                "{} {tick}",
                cast.name
            );
        }
        if let [bite] = cast.events(EnumsActorEvent::FishhookHooktime)[..] {
            assert_eq!(bite, first + bds.len() as u64, "{}", cast.name);
            assert_eq!(ours.tick(1, &mut rng), Some(BiteEvent::Bite));
        }
    }
    assert_eq!(
        waits,
        [80, 20, 20, 20],
        "Lure III never waits less than 20 ticks"
    );
}

/// BDS splashed as often as our chances say (within three standard
/// deviations), 2.5 to 6 blocks from the hook in world coordinates.
#[test]
fn splashes_are_as_likely_as_on_bds() {
    let (mut seen, mut expected, mut variance) = (0.0f32, 0.0f32, 0.0f32);
    for cast in casts() {
        let Some(&(first, ..)) = cast.approach().first() else {
            continue;
        };
        seen += cast.events(EnumsActorEvent::FishhookTease).len() as f32;
        for (tick, x, z, angle) in cast.fish() {
            if angle.is_none() {
                // Every cast into the water floated at (0.5, 3.9325).
                let away = (x - 0.5).hypot(z - 3.9325);
                assert!(
                    SPLASH_DISTANCE.contains(&away),
                    "{} {tick}: {away}",
                    cast.name
                );
            }
        }
        for tick in 3..first {
            let chance = splash_chance((first - 1 - tick) as i32).min(1.0);
            expected += chance;
            variance += chance * (1.0 - chance);
        }
    }
    assert!(seen > 60.0, "{seen}");
    assert!(
        (seen - expected).abs() < 3.0 * variance.sqrt(),
        "{seen} seen, {expected} expected"
    );
}

/// A whole bite through the server: splashes in world coordinates, the fish
/// relative to the hook, the bite, and a new wait once it is missed.
#[test]
fn a_bite_is_shown_and_can_be_missed() {
    let mut pond = Pond::new();
    pond.hold_rod(&[(Enchantment::Lure, 3)]);
    let hook = pond.cast(&cast_named("water 1"));
    pond.float(hook);
    pond.0.drain();
    let mut events = Vec::new();
    let mut bitten = false;
    // At most 300 ticks of waiting, 80 of approach and 40 of biting.
    for _ in 0..430 {
        pond.0.tick();
        for packet in pond.0.drain() {
            if let McpePacketData::ActorEventPacket(event) = packet {
                events.push(event.event_id);
            }
        }
        let at = pond.at(hook);
        let state = pond.state(hook);
        let world = pond.world();
        let metadata = world.get::<EntityMetadata>(hook).unwrap();
        let float = |key| match metadata.get(key) {
            Some(DataItemEntryPayload::DataItemFloatPayload(float)) => f64::from(float.value),
            other => panic!("{key}: {other:?}"),
        };
        let fish = DVec2::new(float(ids::FISHX), float(ids::FISHZ));
        match state.bite.phase {
            BitePhase::Waiting { .. } if events.last() == Some(&EnumsActorEvent::FishhookTease) => {
                let away = fish.distance(DVec2::new(at.x, at.z));
                assert!((2.49..6.01).contains(&away), "{away}");
            }
            BitePhase::Approaching { ticks, .. } if float(ids::FISHANGLE) != 0.0 => {
                assert!(
                    fish.length() < f64::from(ticks) * APPROACH_STEP + 0.01,
                    "{fish}"
                );
            }
            BitePhase::Biting { .. } => bitten = true,
            _ => {}
        }
        if bitten && matches!(state.bite.phase, BitePhase::Waiting { .. }) {
            break;
        }
    }
    assert!(bitten, "{:?}", pond.state(hook));
    let tease = events
        .iter()
        .position(|e| *e == EnumsActorEvent::FishhookTease);
    let swims = events
        .iter()
        .position(|e| *e == EnumsActorEvent::FishhookFishpos);
    let bite = events
        .iter()
        .position(|e| *e == EnumsActorEvent::FishhookHooktime);
    assert!(
        tease.is_some() && tease < swims && swims < bite,
        "{events:?}"
    );
    assert!(
        matches!(pond.state(hook).bite.phase, BitePhase::Waiting { .. }),
        "a missed bite starts over"
    );
}

#[test]
fn lure_shortens_the_wait_to_no_less_than_a_second() {
    let waits = |lure| {
        let mut rng = StdRng::seed_from_u64(3);
        let mut waits: Vec<i32> = (0..500)
            .map(|_| {
                let mut cycle = BiteCycle::new(lure);
                assert_eq!(cycle.tick(1, &mut rng), None);
                match cycle.phase {
                    BitePhase::Waiting { ticks } => ticks,
                    phase => panic!("{phase:?}"),
                }
            })
            .collect();
        waits.sort_unstable();
        (waits[0], waits[499])
    };
    let (shortest, longest) = waits(0);
    assert!(shortest >= 100 && longest <= 600 && longest > 550);
    let (shortest, longest) = waits(3);
    assert_eq!(shortest, MIN_WAIT_TICKS);
    assert!((250..=300).contains(&longest));
    // More than any rod acts with (`ItemStack::enchantment_level`).
    assert_eq!(waits(u8::MAX), (MIN_WAIT_TICKS, MIN_WAIT_TICKS));
}

/// A roof over the water delays the fish and rain hurries it.
#[test]
fn roofs_delay_and_rain_hurries_the_fish() {
    let mut pond = Pond::new();
    let chunk = pond
        .world()
        .resource::<ChunkManager>()
        .get_by_coords(0, 0)
        .unwrap();
    let plains = biome("minecraft:plains");
    let world = pond.world();
    world
        .get_mut::<ChunkData>(chunk)
        .unwrap()
        .inner
        .set_biome(plains);
    let hook = pond.cast(&cast_named("water 1"));
    pond.float(hook);
    let left = |pond: &mut Pond| {
        pond.set_phase(hook, BitePhase::Waiting { ticks: 10_000 });
        for _ in 0..400 {
            pond.0.tick();
        }
        match pond.state(hook).bite.phase {
            BitePhase::Waiting { ticks } => 10_000 - ticks,
            phase => panic!("{phase:?}"),
        }
    };
    assert_eq!(left(&mut pond), 400, "under the open sky");
    set_weather(pond.world(), Weather::lasting(WeatherState::Rain, 12_000));
    for _ in 0..40 {
        pond.0.tick();
    }
    // 400 and a quarter more, within five standard deviations.
    assert!((456..=544).contains(&left(&mut pond)), "in the rain");
    let above = pond.at(hook).floor().as_ivec3().with_y(-50);
    pond.0.set(above, "minecraft:stone");
    // A half less, and no rain under a roof.
    assert!((150..=250).contains(&left(&mut pond)), "under a roof");
}

fn biome(name: &str) -> u32 {
    let bare = name.trim_start_matches("minecraft:");
    unastar_data::biomes::vanilla()
        .iter()
        .find(|row| row.identifier.trim_start_matches("minecraft:") == bare)
        .expect(name)
        .id
}

/// The hook rolls the jungle's table in a jungle, the common one elsewhere.
#[test]
fn a_jungle_has_its_own_catches() {
    for (name, table) in [
        ("minecraft:plains", "gameplay/fishing"),
        ("minecraft:jungle", "gameplay/jungle_fishing"),
    ] {
        let mut pond = Pond::new();
        let world = pond.world();
        let chunk = world
            .resource::<ChunkManager>()
            .get_by_coords(0, 0)
            .unwrap();
        world
            .get_mut::<ChunkData>(chunk)
            .unwrap()
            .inner
            .set_biome(biome(name));
        let hook = pond.cast(&cast_named("water 1"));
        let loot = pond.world().get::<LootConfig>(hook).unwrap();
        assert_eq!(&*loot.table, table);
    }
}

/// Luck of the Sea weighs treasure up and junk down as the table's qualities
/// say: 5 of 100 without, 11 of 97 with level III.
#[test]
fn luck_of_the_sea_brings_treasure() {
    let table = unastar_data::loot::get("gameplay/fishing").unwrap();
    let nautilus = |luck| {
        let context = LootContext {
            luck,
            items: Some(&VANILLA),
            ..LootContext::default()
        };
        let mut rng = StdRng::seed_from_u64(8);
        (0..20_000)
            .filter(|_| {
                let drops = unastar_rules::loot::roll(
                    unastar_data::loot::vanilla(),
                    table,
                    &context,
                    &mut rng,
                )
                .unwrap();
                assert_eq!(drops.len(), 1);
                drops[0].item_id == "minecraft:nautilus_shell"
            })
            .count() as f64
    };
    // A shell is 5 of the 31 parts of a treasure.
    for (luck, treasure) in [(0, 5.0f64 / 100.0), (3, 11.0 / 97.0)] {
        let chance = treasure * 5.0 / 31.0;
        let expected = 20_000.0 * chance;
        let deviation = (expected * (1.0 - chance)).sqrt();
        let seen = nautilus(luck);
        assert!(
            (seen - expected).abs() < 5.0 * deviation,
            "{luck}: {seen}, {expected}"
        );
    }
}

/// The hook goes with its line: another item in hand (as on BDS), death,
/// distance, the player leaving.
#[test]
fn the_hook_is_gone_when_the_line_is() {
    type Change = fn(&mut Pond);
    let changes: [(&str, Change); 5] = [
        ("another slot", |pond| pond.0.select(1)),
        ("another item", |pond| {
            pond.0.put(0, stack("minecraft:stick", 1))
        }),
        ("death", |pond| {
            let player = pond.0.player;
            crate::entity::player_life::kill_player(pond.world(), player);
        }),
        ("distance", |pond| {
            let player = pond.0.player;
            let world = pond.world();
            world.get_mut::<Position>(player).unwrap().0.x += MAX_OWNER_DISTANCE + 1.0;
        }),
        ("leaving", |pond| pond.0.server.despawn_player(SESSION)),
    ];
    for (name, change) in changes {
        let mut pond = Pond::new();
        let hook = pond.cast(&cast_named("slot switch"));
        pond.0.tick();
        assert!(pond.world().get_entity(hook).is_ok(), "{name}");
        change(&mut pond);
        pond.0.tick();
        assert!(pond.world().get_entity(hook).is_err(), "{name}");
        assert_eq!(pond.hooks(), 0, "{name}");
    }
}

/// A client that floods uses gets one cast per tick and never a second hook,
/// and only a rod in the server's hand casts one, whatever the packet says it
/// held.
#[test]
fn a_player_has_one_hook_at_most() {
    let cast = cast_named("water 1");
    let mut pond = Pond::new();
    pond.look(cast.look_at);
    for uses in 1..=33 {
        for _ in 0..uses {
            pond.0.route(McpePacket::from(decode(&cast.cast)));
        }
        pond.0.tick();
        // Reeled in and cast once more, however many uses follow.
        assert_eq!(pond.hooks(), 1, "{uses} uses");
    }
    pond.0.clear();
    pond.0.tick();
    pond.click(&cast.cast);
    assert_eq!(pond.hooks(), 0, "an empty hand casts nothing");
}

/// The look by distance keeps every actor the exact test would hit, at the edge
/// of large and small boxes, and drops the far ones.
#[test]
fn no_actor_in_the_way_is_too_far_to_look_at() {
    let mut rng = StdRng::seed_from_u64(21);
    let mut point = |spread: f64| {
        DVec3::new(
            rng.gen_range(-spread..spread),
            rng.gen_range(-spread..spread),
            rng.gen_range(-spread..spread),
        )
    };
    let (mut met, mut dropped) = (0, 0);
    for round in 0..200_000 {
        let (from, path, position) = (point(4.0), point(3.0), point(8.0));
        let size = point(1.0).abs();
        let scale = if round % 2 == 0 { 1.0 } else { 6.0 };
        let body = (round % 5 != 0).then(|| PhysicsBody::living(size.x * scale, size.y * scale));
        let aabb = body.as_ref().map_or_else(
            || player_box(position),
            |body| Aabb::from_feet(position, body.width, body.height),
        );
        let grown = aabb.inflate(DVec3::splat(PROJECTILE_HIT_INFLATE_MAX));
        let half = path / 2.0;
        let looked_at = may_meet(from + half, half.length(), position, body.as_ref());
        if segment_entry(&grown, from, path).is_some() {
            met += 1;
            assert!(looked_at, "{from} {path} misses {position} {body:?}");
        }
        dropped += usize::from(!looked_at);
    }
    assert!(
        met > 1_000 && dropped > 10_000,
        "{met} met, {dropped} dropped"
    );
}

/// A hook stuck in a block stays for its lifetime, not longer.
#[test]
fn a_hook_on_the_ground_does_not_stay_forever() {
    let mut pond = Pond::new();
    let hook = pond.cast(&cast_named("ground"));
    pond.0.tick();
    assert!(matches!(pond.state(hook).state, HookState::Stuck { .. }));
    pond.world().get_mut::<FishingHook>(hook).unwrap().age += GROUND_LIFETIME - 1;
    pond.0.tick();
    assert_eq!(pond.hooks(), 0);
    assert!(pond.hook().is_none());
}

/// `transient`: a hook that is out is saved with no chunk, whatever else floats
/// beside it is.
#[test]
fn a_hook_is_not_saved() {
    use crate::entity::mob::persistence::snapshot_chunks;
    let mut pond = Pond::new();
    let hook = pond.cast(&cast_named("water 1"));
    pond.float(hook);
    let at = pond.at(hook);
    let world = pond.world();
    let snowball = "minecraft:snowball";
    spawn_mob(world, snowball, at + DVec3::Y, 0.0, SpawnCause::Spawned).unwrap();
    let chunks: Vec<Entity> = {
        let manager = world.resource::<ChunkManager>();
        (-1..=1)
            .flat_map(|x| (-1..=1).map(move |z| (x, z)))
            .filter_map(|(x, z)| manager.get_by_coords(x, z))
            .collect()
    };
    let saved: usize = snapshot_chunks(world, &chunks, false)
        .into_iter()
        .filter_map(|snapshot| snapshot.column)
        .map(|column| column.actors.len())
        .sum();
    assert_eq!(saved, 1, "the snowball alone");
}
