//! Firework rockets and the glides they push (`entity::projectile::firework`
//! and `firework_boost`).

use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    DataItemEntryPayload, EnumsActorEvent, EnumsPlayerAuthInputPacketPayloadInputData as Flag,
    PlayerInputTick, Vec2,
};
use jolyne::valentine::{McpePacket, McpePacketData, PlayerAuthInputPacket};
use unastar_rules::movement::impulse::boosted;
use unastar_rules::movement::{self as sim, Block, Body, Controls, NETWORK_OFFSET, Terrain};
use valentine::bedrock::codec::BedrockCodec;
use zuri_nbt::{NBTTag, tag};

use super::*;
use crate::entity::components::{ArmourInventory, Health, MainInventory, Velocity};
use crate::entity::mob::net::network::record_spawn_state;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::player_life::authority::PlayerMotion;
use crate::entity::projectile::firework::Fireworks;
use crate::item::enchant::with_item_tag;
use crate::item::test_support::stack;
use crate::server::game::GameServer;
use crate::server::game::capture_replay::{FEET, SESSION};
use crate::server::game::item_use::on_block::use_on_block;
use crate::server::game::test_support::tick_until_loaded;

const RECORDED: &str = include_str!("../testdata/bds-rockets.jsonl");
const ITEM: &str = "minecraft:firework_rocket";
const ROCKET: &str = "minecraft:fireworks_rocket";

fn compound(entries: Vec<(&str, NBTTag)>) -> NBTTag {
    NBTTag::Compound(tag::Compound(
        entries
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    ))
}

fn byte(value: u8) -> NBTTag {
    NBTTag::Byte(tag::Byte(value))
}

/// A red star, a large ball when `large`.
fn star(large: bool) -> NBTTag {
    compound(vec![
        ("FireworkColor", NBTTag::ByteArray(tag::ByteArray(vec![1]))),
        ("FireworkFade", NBTTag::ByteArray(tag::ByteArray(vec![]))),
        ("FireworkFlicker", byte(1)),
        ("FireworkTrail", byte(0)),
        ("FireworkType", byte(u8::from(large))),
    ])
}

/// `count` rockets as the crafting grid makes them.
fn rockets(count: u8, flight: u8, stars: Vec<NBTTag>) -> ItemStack {
    let NBTTag::Compound(tag) = compound(vec![(
        "Fireworks",
        compound(vec![
            ("Explosions", NBTTag::List(tag::List(stars))),
            ("Flight", byte(flight)),
        ]),
    )]) else {
        unreachable!()
    };
    with_item_tag(&stack(ITEM, count), tag)
}

/// The item compound in a rocket's actor data.
fn carried(add: &AddActorPacket) -> NBTTag {
    let row = add
        .actor_data
        .data
        .iter()
        .find(|row| row.id == ids::DISPLAY_TILE_RUNTIME_ID)
        .unwrap();
    let DataItemEntryPayload::DataItemCompoundTagPayload(tag) = &row.payload else {
        panic!("{row:?}");
    };
    NBTTag::read(
        &mut &tag.value.0[..],
        crate::world::block_entity::NetworkReader,
    )
    .unwrap()
}

fn held(h: &mut Replay) -> u8 {
    let player = h.player;
    let inventory = h.world().get::<MainInventory>(player).unwrap();
    inventory.0.item(0).unwrap().count
}

fn exploded(packets: &[McpePacketData]) -> bool {
    packets.iter().any(|packet| {
        matches!(packet, McpePacketData::ActorEventPacket(e)
            if e.event_id == EnumsActorEvent::FireworksExplode)
    })
}

/// `/summon fireworks_rocket`: the retained native summon.
#[test]
fn a_summoned_rocket_looks_like_bds() {
    let bytes = include_bytes!(
        "../../../../../../bds-extractor/captures/1.26.51/operator/summons/fireworks_rocket.bin"
    );
    let bds = AddActorPacket::decode(&mut &bytes[1..], ()).unwrap();
    let mut h = server();
    let rocket = spawn_mob(h.world(), ROCKET, FEET, 0.0, SpawnCause::Spawned).unwrap();
    // Before its first move.
    let world = h.world();
    let ours = crate::entity::mob::net::network::add_actor_packet(
        ROCKET,
        world
            .get::<crate::entity::components::RuntimeId>(rocket)
            .unwrap()
            .0,
        vec3(&bds.position),
        world.get::<Velocity>(rocket).unwrap().0,
        world.get::<Rotation>(rocket).unwrap(),
        false,
        world
            .get::<crate::entity::definition::metadata::EntityMetadata>(rocket)
            .unwrap(),
        world
            .get::<crate::entity::definition::properties::ActorProperties>(rocket)
            .unwrap(),
        world
            .get::<crate::entity::definition::attributes::ActorAttributes>(rocket)
            .unwrap(),
    );
    assert_same_actor(&ours, &bds, 1.0e-6, &[]);
    assert_eq!(ours.rotation, bds.rotation);
}

/// The recorded rocket used on a block, given the first velocity BDS drew:
/// the same actor, the same climb tick for tick, its `launch` a tick later
/// where the first move took it, and gone within its lifetime.
#[test]
fn a_rocket_used_on_a_block_flies_like_bds() {
    let records = records(RECORDED);
    let bds = &native(&records, ROCKET)[0];
    let mut climb = vec![vec3(&bds.position)];
    for record in &records {
        if let McpePacketData::MoveActorDeltaPacket(delta) = &record.packet
            && delta.move_data.actor_runtime_id == bds.target_runtime_id
        {
            let mut at = *climb.last().unwrap();
            for (axis, moved) in [
                delta.move_data.new_position_x,
                delta.move_data.new_position_y,
                delta.move_data.new_position_z,
            ]
            .into_iter()
            .enumerate()
            {
                at[axis] = moved.map_or(at[axis], f64::from);
            }
            climb.push(at);
        }
    }
    // Higher up BDS sends every other move only.
    climb.truncate(25);

    let mut h = server();
    let player = h.player;
    h.put(0, rockets(3, 1, Vec::new()));
    assert!(use_on_block(h.world(), player, IVec3::new(0, -61, 2), 1));
    assert_eq!(held(&mut h), 2);
    let rocket = actors(&mut h, ROCKET)[0];
    *h.world().get_mut::<Velocity>(rocket).unwrap() = Velocity(vec3(&bds.velocity));
    record_spawn_state(h.world(), rocket, Some(false));
    let nbt = [ids::DISPLAY_TILE_RUNTIME_ID];
    let mut end = None;
    for tick in 0..40 {
        h.tick();
        let sent = h.drain();
        if tick == 0 {
            let ours = &added(&sent, ROCKET)[0];
            assert_same_actor(ours, bds, 1.0e-6, &nbt);
            assert_eq!(carried(ours), carried(bds));
        }
        if tick == 1 {
            let launch = sounds(&sent)
                .into_iter()
                .find(|(name, ..)| name == "launch");
            let (_, at, id) = launch.expect("the launch sound");
            assert!(at.distance(climb[1]) < 1.0e-3 && id == -1, "{at}");
        }
        if exploded(&sent) {
            end = Some(tick);
            break;
        }
        if let Some(expected) = climb.get(tick + 1) {
            let at = h.world().get::<Position>(rocket).unwrap().0;
            assert!(
                at.distance(*expected) < 1.0e-3,
                "tick {tick}: {at}, BDS {expected}"
            );
        }
    }
    let end = end.expect("it explodes");
    assert!((20..=31).contains(&end), "{end}");
    assert!(h.world().get_entity(rocket).is_err());
}

/// Nothing to collide with, for a player high in the air.
struct Sky;

impl Terrain for Sky {
    fn collisions(&self, _: &sim::Aabb, _: &mut Vec<sim::Aabb>) {}
    fn loaded(&self, _: &sim::Aabb) -> bool {
        true
    }
    fn block(&self, _: [i32; 3]) -> Block {
        Block::AIR
    }
}

fn boost_body(body: &mut Body, controls: &Controls) {
    body.velocity = boosted(body.velocity, controls.yaw, controls.pitch);
}

/// BDS's simulated player in the recorded glide, followed from one of its
/// corrections to the last: the two rockets push exactly the inputs their
/// `MovementEffect`s name, as hard as BDS does.
#[test]
fn a_boosted_glide_follows_bds() {
    let records = records(RECORDED);
    let boosts: Vec<std::ops::RangeInclusive<u64>> = records
        .iter()
        .filter_map(|record| match &record.packet {
            McpePacketData::MovementEffectPacket(effect) => {
                let from = effect.tick.inputtick;
                Some(from + 1..=from + effect.effect_duration as u64)
            }
            _ => None,
        })
        .collect();
    assert_eq!(boosts.len(), 2);
    let pitch = records
        .iter()
        .find_map(|record| match &record.packet {
            McpePacketData::MovePlayerPacket(moved) => Some(moved.rotation.x),
            _ => None,
        })
        .unwrap();
    let corrections: Vec<(u64, DVec3, DVec3)> = records
        .iter()
        .filter_map(|record| match &record.packet {
            McpePacketData::CorrectPlayerMovePredictionPacket(c) => {
                Some((c.tick.inputtick, vec3(&c.pos), vec3(&c.pos_delta)))
            }
            _ => None,
        })
        // From the first glided one.
        .skip_while(|(_, _, velocity)| velocity.z == 0.0)
        .collect();
    assert!(corrections.len() >= 20, "{}", corrections.len());

    let (mut tick, at, velocity) = corrections[0];
    let mut body = Body::at(
        (at - DVec3::Y * f64::from(NETWORK_OFFSET))
            .as_vec3()
            .to_array(),
    );
    body.velocity = velocity.as_vec3().to_array();
    body.gliding = true;
    let controls = Controls {
        pitch,
        ..Controls::default()
    };
    for (until, at, velocity) in &corrections[1..] {
        while tick < *until {
            tick += 1;
            if boosts.iter().any(|boost| boost.contains(&tick)) {
                boost_body(&mut body, &controls);
            }
            sim::step(&mut body, &controls, &Sky);
        }
        let [x, y, z] = body.velocity.map(f64::from);
        let ours = DVec3::new(x, y, z);
        assert!(
            ours.distance(*velocity) < 5.0e-4,
            "tick {tick}: {ours}, BDS {velocity}"
        );
        let [x, y, z] = body.feet.map(f64::from);
        let ours = DVec3::new(x, y + f64::from(NETWORK_OFFSET), z);
        assert!(ours.distance(*at) < 0.02, "tick {tick}: {ours}, BDS {at}");
    }
}

/// A client that glides over the arena, simulating itself as the game does.
struct Glider {
    body: Body,
    tick: u64,
    /// Boosted inputs still to come.
    boost: i32,
    corrections: usize,
}

impl Glider {
    const PITCH: f32 = 20.0;

    /// In the air over the edge of the loaded chunks, an elytra on.
    fn new(h: &mut Replay) -> Self {
        let player = h.player;
        let feet = DVec3::new(0.5, 100.0, -30.5);
        // The columns it flies over: 45 blocks at most.
        let columns = [-31, -16, 0, 15].map(|z| IVec3::new(0, 0, z));
        tick_until_loaded(&mut h.server, &columns, GameServer::tick);
        h.drain();
        look(h, 0.0, Self::PITCH);
        let world = h.world();
        world.get_mut::<Position>(player).unwrap().0 = feet + DVec3::Y * PLAYER_EYE_HEIGHT;
        world
            .get_mut::<PlayerMotion>(player)
            .unwrap()
            .placed(feet + DVec3::Y * PLAYER_EYE_HEIGHT);
        world
            .get_mut::<ArmourInventory>(player)
            .unwrap()
            .set_chestplate(stack("minecraft:elytra", 1))
            .unwrap();
        let mut body = Body::at(feet.as_vec3().to_array());
        body.on_ground = true;
        body.elytra = true;
        Self {
            body,
            tick: 100,
            boost: 0,
            corrections: 0,
        }
    }

    /// Gliding: after a short fall, seven inputs in.
    fn gliding(h: &mut Replay) -> Self {
        let mut glider = Self::new(h);
        for input in 0..7 {
            // The jump key opens the elytra.
            let start = (input == 3).then_some(Flag::Jumping);
            glider.input(h, start.into_iter().collect());
        }
        assert_eq!(glider.corrections, 0, "a plain glide");
        glider
    }

    /// Simulate one input and send it.
    fn send(&mut self, h: &mut Replay, flags: Vec<Flag>) {
        let controls = Controls {
            pitch: Self::PITCH,
            jump: flags.contains(&Flag::Jumping),
            ..Controls::default()
        };
        if self.boost > 0 {
            self.boost -= 1;
            boost_body(&mut self.body, &controls);
        }
        sim::step(&mut self.body, &controls, &Sky);
        self.report(h, self.body.feet, self.body.velocity, flags);
    }

    /// Send an input that claims the feet at `feet` and `velocity`.
    fn report(&mut self, h: &mut Replay, feet: [f32; 3], velocity: [f32; 3], flags: Vec<Flag>) {
        self.tick += 1;
        let wire = |[x, y, z]: [f32; 3]| jolyne::valentine::types::Vec3 { x, y, z };
        h.route(McpePacket::from(PlayerAuthInputPacket {
            position: wire([feet[0], feet[1] + NETWORK_OFFSET, feet[2]]),
            pos_delta: wire(velocity),
            player_rotation: Vec2 {
                x: Self::PITCH,
                y: 0.0,
            },
            input_data: flags,
            client_tick: PlayerInputTick {
                inputtick: self.tick,
            },
            ..Default::default()
        }));
    }

    /// Send one input, let the server tick, and read its answers.
    fn input(&mut self, h: &mut Replay, flags: Vec<Flag>) -> Vec<McpePacketData> {
        self.send(h, flags);
        h.tick();
        self.read(h.drain())
    }

    /// The server's copy of the player is where this client is.
    fn assert_followed(&self, h: &mut Replay) {
        assert_eq!(self.corrections, 0);
        let [x, y, z] = self.body.feet.map(f64::from);
        let (at, client) = (feet(h), DVec3::new(x, y, z));
        assert!(at.distance(client) < 0.02, "{at}, client {client}");
    }

    fn read(&mut self, packets: Vec<McpePacketData>) -> Vec<McpePacketData> {
        for packet in &packets {
            match packet {
                McpePacketData::MovementEffectPacket(effect) => {
                    assert_eq!(effect.target_runtime_id.actor_runtime_id, SESSION);
                    assert_eq!(effect.tick.inputtick, self.tick);
                    self.boost = effect.effect_duration;
                }
                McpePacketData::CorrectPlayerMovePredictionPacket(_) => self.corrections += 1,
                _ => {}
            }
        }
        packets
    }
}

/// Queue the use of a rocket of `flight` in the player's hand.
fn use_rocket(h: &mut Replay, count: u8, flight: u8) {
    let player = h.player;
    h.put(0, rockets(count, flight, Vec::new()));
    h.world()
        .resource_mut::<ItemUseQueue>()
        .0
        .push((player, UseRequest::UseAir));
}

/// A rocket used in a glide: used up, on the player's eyes until it explodes,
/// and the player flies faster without the server pulling it back.
#[test]
fn a_rocket_pushes_a_glide_without_corrections() {
    let mut h = server();
    let player = h.player;
    let mut glider = Glider::gliding(&mut h);
    let plain = glider.body.velocity[2];

    use_rocket(&mut h, 2, 0);
    let sent = glider.input(&mut h, Vec::new());
    assert_eq!(held(&mut h), 1);
    let life = glider.boost;
    assert!((10..=21).contains(&life), "{life}");
    // It is announced a tick after the use, and its life counts from there.
    let sent = glider.input(&mut h, Vec::new());
    let launched = &added(&sent, ROCKET)[0];
    let row = |id| {
        let row = launched.actor_data.data.iter().find(|row| row.id == id);
        row.map(|row| row.payload.clone()).unwrap()
    };
    assert!(matches!(row(ids::CUSTOM_DISPLAY),
        DataItemEntryPayload::DataItemInt64Payload(on) if on.value == SESSION as i64));
    assert!(matches!(row(ids::DISPLAY_OFFSET),
        DataItemEntryPayload::DataItemVec3Payload(way) if way.value.y == 0.0));

    let rocket = actors(&mut h, ROCKET)[0];
    for left in (0..life).rev() {
        let eyes = h.world().get::<Position>(player).unwrap().0;
        assert!(h.world().get::<Position>(rocket).unwrap().0.distance(eyes) < 1.0e-9);
        let sent = glider.input(&mut h, Vec::new());
        assert_eq!(exploded(&sent), left == 0, "{left} ticks left");
    }
    let pushed = glider.body.velocity[2];
    assert!(pushed > plain + 0.5, "{plain} then {pushed}");
    for _ in 0..5 {
        glider.input(&mut h, Vec::new());
    }
    glider.assert_followed(&mut h);
}

/// The boost belongs to inputs, not to ticks: two in one tick are both
/// boosted and a tick without one costs nothing. A knockback in between
/// counts as well.
#[test]
fn a_boost_counts_inputs_and_keeps_a_knockback() {
    let mut h = server();
    let player = h.player;
    let mut glider = Glider::gliding(&mut h);
    use_rocket(&mut h, 1, 0);
    glider.input(&mut h, Vec::new());
    assert!(glider.boost >= 10);
    for _ in 0..3 {
        glider.send(&mut h, Vec::new());
        glider.input(&mut h, Vec::new());
        h.tick();
        let sent = h.drain();
        glider.read(sent);
    }
    crate::entity::player_life::hurt::push_player(h.world(), player, DVec3::new(0.3, 0.4, 0.0));
    let motion = h
        .drain()
        .into_iter()
        .find_map(|packet| match packet {
            McpePacketData::SetActorMotionPacket(motion) => Some(motion.motion),
            _ => None,
        })
        .expect("the push is sent");
    glider.body.velocity = [motion.x, motion.y, motion.z];
    while glider.boost > 0 {
        glider.input(&mut h, Vec::new());
    }
    glider.input(&mut h, Vec::new());
    glider.assert_followed(&mut h);
}

/// A client that uses a rocket every tick and claims to be fast flies as
/// fast as one honest rocket carries it.
#[test]
fn claimed_speed_does_not_ride_a_rocket() {
    let mut h = server();
    let mut glider = Glider::gliding(&mut h);
    let from = feet(&mut h);
    let ticks = 18;
    for _ in 0..ticks {
        use_rocket(&mut h, 1, 3);
        let at = feet(&mut h).as_vec3().to_array();
        glider.report(
            &mut h,
            [at[0], at[1], at[2] + 3.9],
            [0.0, 0.0, 64.0],
            Vec::new(),
        );
        h.tick();
        h.drain();
    }
    let speed = (feet(&mut h) - from).with_y(0.0).length() / f64::from(ticks);
    // Honest: 1.6 blocks a tick at this pitch once it is up to speed.
    assert!((1.0..1.75).contains(&speed), "{speed} blocks a tick");
}

/// On the ground a rocket in the hand does nothing and is kept.
#[test]
fn a_rocket_in_the_hand_needs_a_glide() {
    let mut h = server();
    let sent = use_item(&mut h, rockets(2, 1, Vec::new()));
    assert!(added(&sent, ROCKET).is_empty());
    assert_eq!(held(&mut h), 2);
}

/// Whatever an item's NBT says, a rocket carries what a crafted one can.
#[test]
fn a_forged_rocket_is_cut_to_a_crafted_one() {
    let mut huge = vec![star(true); 5000];
    huge[0] = compound(vec![(
        "FireworkColor",
        NBTTag::ByteArray(tag::ByteArray(vec![3; 100_000])),
    )]);
    let forged = rockets(1, 127, huge);
    let read = Fireworks::of(&forged).unwrap();
    assert_eq!((read.flight, read.stars.len()), (3, 7));
    let backwards = Fireworks::of(&rockets(1, 200, Vec::new())).unwrap();
    assert_eq!(backwards.flight, 0);

    let mut h = server();
    let player = h.player;
    h.put(0, forged);
    assert!(use_on_block(h.world(), player, IVec3::new(0, -61, 2), 1));
    let mut ticks = 0;
    let mut add = None;
    while !actors(&mut h, ROCKET).is_empty() {
        h.tick();
        let sent = h.drain();
        add = add.or_else(|| added(&sent, ROCKET).pop());
        ticks += 1;
        assert!(ticks <= 52, "it flies on");
    }
    let row = add.unwrap().actor_data.data;
    let nbt = row.iter().find(|r| r.id == ids::DISPLAY_TILE_RUNTIME_ID);
    assert!(matches!(&nbt.unwrap().payload,
        DataItemEntryPayload::DataItemCompoundTagPayload(tag) if tag.value.0.len() < 2000));
}

/// A rocket with stars hurts whom it sees when it goes off, one without
/// stars nobody.
#[test]
fn stars_hurt_the_living_they_see() {
    let hurt = |stars: usize| {
        let mut h = server();
        let player = h.player;
        // A roof four blocks up stops the rocket, which sets its stars off.
        for x in -4..=4 {
            for z in -4..=4 {
                h.set(IVec3::new(x, -56, z), "minecraft:stone");
            }
        }
        for y in -60..=-57 {
            for x in -4..=4 {
                h.set(IVec3::new(x, y, -2), "minecraft:stone");
            }
        }
        let cow = |h: &mut Replay, z: f64| {
            let at = DVec3::new(1.5, -60.0, z);
            spawn_mob(h.world(), "minecraft:cow", at, 0.0, SpawnCause::Spawned).unwrap()
        };
        let (seen, hidden) = (cow(&mut h, 0.5), cow(&mut h, -3.5));
        let health = |h: &mut Replay, mob| h.world().get::<Health>(mob).map_or(0.0, |h| h.current);
        let before = (health(&mut h, seen), health(&mut h, hidden));
        h.put(0, rockets(1, 1, vec![star(true); stars]));
        assert!(use_on_block(h.world(), player, IVec3::new(0, -61, 0), 1));
        let mut heard = Vec::new();
        for _ in 0..33 {
            h.tick();
            heard.extend(sounds(&h.drain()).into_iter().map(|(name, ..)| name));
        }
        assert!(actors(&mut h, ROCKET).is_empty());
        for sound in ["large.blast", "twinkle"] {
            let times = heard.iter().filter(|name| *name == sound).count();
            assert_eq!(times, stars, "{sound}");
        }
        assert_eq!(health(&mut h, hidden), before.1, "behind the wall");
        before.0 - health(&mut h, seen)
    };
    assert_eq!(hurt(0), 0.0);
    let (one, three) = (hurt(1), hurt(3));
    assert!(one > 0.0 && three > one, "{one} and {three}");
}
