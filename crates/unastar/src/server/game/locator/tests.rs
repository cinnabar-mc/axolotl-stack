//! The locator bar against BDS 1.26.51: every packet a player got about
//! another one that moved apart, became a spectator, died, rose, left and fell
//! (`testdata/bds-1.26.51-locator-bar.json`).

use crate::network::outbound;
use bevy_ecs::prelude::*;
use jolyne::auth::ClientData;
use jolyne::valentine::McpePacketData;
use serde::Deserialize;
use valentine::bedrock::codec::BedrockCodec;

use super::*;
use crate::server::game::test_support::drops_world;
use crate::server::game::world_stack;
use crate::world::WorldConfig;

#[derive(Deserialize)]
struct Fixture {
    scenes: Vec<Scene>,
}

#[derive(Deserialize)]
struct Scene {
    name: String,
    steps: Vec<Step>,
    /// A player moving input by input, after the steps.
    path: Option<Path>,
    /// What the path brought.
    #[serde(default)]
    packets: Vec<String>,
}

#[derive(Deserialize)]
struct Step {
    viewer: [f64; 3],
    /// `None`: the other player has left.
    target: Option<[f64; 3]>,
    state: State,
    /// `None`: not recorded.
    packets: Option<Vec<String>>,
}

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
enum State {
    Alive,
    Spectator,
    Dead,
}

#[derive(Deserialize)]
struct Path {
    of: Mover,
    still: [f64; 3],
    points: Vec<[f64; 3]>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Mover {
    Viewer,
    Target,
}

/// A packet of either kind; anything else is not for the locator bar.
#[derive(Debug, Clone, PartialEq)]
enum Told {
    Location(PlayerLocationPacket),
    Bar(LocatorBarPacket),
}

impl Told {
    fn read(hex: &str) -> Self {
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
            .collect();
        // Both packet ids take two bytes.
        let mut payload = &bytes[2..];
        let told = match bytes[..2] {
            [0xc6, 0x02] => Self::Location(BedrockCodec::decode(&mut payload, ()).unwrap()),
            [0xd5, 0x02] => Self::Bar(BedrockCodec::decode(&mut payload, ()).unwrap()),
            _ => panic!("another packet: {hex}"),
        };
        assert!(payload.is_empty(), "{hex}");
        told
    }

    /// The same packet with what differs from run to run made equal: the
    /// waypoint ids count up as they appear, the player has unique id 2, and
    /// the world is dimension 0 (the falls were recorded in the Nether).
    fn normal(mut self, handles: &mut Vec<Uuid>) -> Self {
        match &mut self {
            Self::Location(packet) => packet.target_actor_id.actor_unique_id = TARGET_ID,
            Self::Bar(packet) => {
                for waypoint in &mut packet.waypoints {
                    let uuid = &mut waypoint.group_handle.uuid;
                    let index = handles.iter().position(|handle| handle == uuid);
                    let index = index.unwrap_or_else(|| {
                        handles.push(*uuid);
                        handles.len() - 1
                    });
                    *uuid = Uuid::from_u128(index as u128);
                    let payload = &mut waypoint.server_waypoint_payload;
                    if let Some(position) = &mut payload.world_position {
                        position.dimension_type.value = 0;
                    }
                    if let Some(id) = &mut payload.actor_unique_id {
                        id.actor_unique_id = TARGET_ID;
                    }
                }
            }
        }
        self
    }
}

const TARGET_ID: i64 = 2;

struct Stage {
    world: World,
    schedule: Schedule,
    viewer: Entity,
    target: Option<Entity>,
    rx: outbound::Receiver,
    ours: Vec<Uuid>,
    native: Vec<Uuid>,
}

impl Stage {
    fn new() -> Self {
        let mut world = World::new();
        world.insert_resource(GameRules::default());
        world.insert_resource(ChunkManager::new(WorldConfig::void_spawn_platform(1)));
        let (tx, rx) = outbound::channel(256);
        let viewer = world
            .spawn((
                Player,
                PlayerSession::new(1, "viewer".into(), None, None, tx),
                RuntimeEntityId(1),
                Position(DVec3::ZERO),
                GameMode::Survival,
                Health::default(),
            ))
            .id();
        let mut schedule = Schedule::default();
        schedule.add_systems(sync_locator_bars);
        let mut stage = Self {
            world,
            schedule,
            viewer,
            target: None,
            rx,
            ours: Vec::new(),
            native: Vec::new(),
        };
        // The first run gives the viewer its bar.
        assert!(stage.tick().is_empty());
        stage
    }

    fn tick(&mut self) -> Vec<Told> {
        self.schedule.run(&mut self.world);
        let mut told = Vec::new();
        while let Ok(packet) = self.rx.try_recv() {
            told.push(match packet.data {
                McpePacketData::PlayerLocationPacket(packet) => Told::Location(packet),
                McpePacketData::LocatorBarPacket(packet) => Told::Bar(packet),
                other => panic!("unexpected packet {other:?}"),
            });
        }
        told
    }

    fn place(&mut self, viewer: [f64; 3], target: Option<[f64; 3]>, state: State) {
        let viewer_entity = self.viewer;
        self.world
            .entity_mut(viewer_entity)
            .insert(Position(viewer.into()));
        let Some(eyes) = target else {
            if let Some(target) = self.target.take() {
                self.world.despawn(target);
            }
            return;
        };
        let target = match self.target {
            Some(target) => target,
            None => {
                let entry = RosterEntry::new(
                    Uuid::from_u128(2),
                    TARGET_ID,
                    "target",
                    None,
                    &ClientData::default(),
                    PLAYER_COLOURS[1],
                );
                let target = self
                    .world
                    .spawn((Player, RuntimeEntityId(TARGET_ID), entry))
                    .id();
                self.target = Some(target);
                target
            }
        };
        let mut health = Health::default();
        if state == State::Dead {
            health.current = 0.0;
        }
        let mode = if state == State::Spectator {
            GameMode::Spectator
        } else {
            GameMode::Survival
        };
        self.world
            .entity_mut(target)
            .insert((Position(eyes.into()), health, mode));
    }

    fn assert_told(&mut self, ours: Vec<Told>, native: &[String], what: &str) {
        let ours: Vec<Told> = ours
            .into_iter()
            .map(|told| told.normal(&mut self.ours))
            .collect();
        let native: Vec<Told> = native
            .iter()
            .map(|hex| Told::read(hex).normal(&mut self.native))
            .collect();
        assert_eq!(ours, native, "{what}");
    }
}

fn scenes() -> Vec<Scene> {
    let fixture: Fixture =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-locator-bar.json")).unwrap();
    fixture.scenes
}

#[test]
fn other_players_show_on_the_locator_bar_like_bds() {
    let scenes = scenes();
    assert_eq!(scenes.len(), 7);
    for scene in scenes {
        let mut stage = Stage::new();
        for (index, step) in scene.steps.iter().enumerate() {
            stage.place(step.viewer, step.target, step.state);
            let told = stage.tick();
            if let Some(native) = &step.packets {
                stage.assert_told(told, native, &format!("{}, step {index}", scene.name));
            }
            assert!(stage.tick().is_empty(), "{}: nothing changed", scene.name);
        }
        if let Some(path) = &scene.path {
            let mut told = Vec::new();
            for &point in &path.points {
                let (viewer, target) = match path.of {
                    Mover::Viewer => (point, path.still),
                    Mover::Target => (path.still, point),
                };
                stage.place(viewer, Some(target), State::Alive);
                told.extend(stage.tick());
            }
            stage.assert_told(told, &scene.packets, &scene.name);
        }
    }
}

/// With `/gamerule playerwaypoints off` nobody is on a bar, and turning the
/// rule on again puts everybody back.
#[test]
fn the_waypoint_rule_takes_everybody_off_the_bar() {
    let mut stage = Stage::new();
    stage.place([0.0, 65.0, 0.0], Some([40.0, 65.0, 0.0]), State::Alive);
    let actions = |told: Vec<Told>| -> Vec<Action> {
        told.into_iter()
            .flat_map(|told| match told {
                Told::Bar(packet) => packet.waypoints,
                Told::Location(_) => Vec::new(),
            })
            .map(|waypoint| waypoint.action_flag)
            .collect()
    };
    assert_eq!(actions(stage.tick()), [Action::Add]);
    let set = |stage: &mut Stage, value: i32| {
        stage
            .world
            .resource_mut::<GameRules>()
            .set_value(WAYPOINTS_RULE, GameRuleValue::Int(value))
            .unwrap();
        actions(stage.tick())
    };
    assert_eq!(set(&mut stage, 0), [Action::Remove]);
    assert!(set(&mut stage, 0).is_empty());
    assert_eq!(set(&mut stage, 1), [Action::Add]);
}

/// Everybody sees everybody else, never themselves, and hears nothing while
/// all stand still.
#[test]
fn a_bar_has_everybody_but_its_player() {
    let mut stage = Stage::new();
    for index in 0..20 {
        stage.world.spawn((
            Player,
            RuntimeEntityId(10 + index),
            Position(DVec3::new(index as f64 * 30.0, 65.0, 0.0)),
            GameMode::Survival,
        ));
    }
    let told = stage.tick();
    let [.., Told::Bar(bar)] = &told[..] else {
        panic!("one bar expected: {told:?}");
    };
    let mut ids: Vec<i64> = bar
        .waypoints
        .iter()
        .map(|waypoint| {
            let id = waypoint.server_waypoint_payload.actor_unique_id.as_ref();
            id.unwrap().actor_unique_id
        })
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, (10..30).collect::<Vec<_>>());
    assert!(stage.tick().is_empty());
}

/// The bar shows a player beside the viewer as visible or not.
fn visible(stage: &mut Stage) -> Vec<bool> {
    stage
        .tick()
        .into_iter()
        .flat_map(|told| match told {
            Told::Bar(packet) => packet.waypoints,
            Told::Location(_) => Vec::new(),
        })
        .filter_map(|waypoint| waypoint.server_waypoint_payload.is_visible)
        .collect()
}

/// Mojang's changelog of Bedrock 1.21.90: crouching, invisible and head- or
/// pumpkin-wearing players are hidden. An ordinary helmet hides nobody.
#[test]
fn sneaking_invisible_and_masked_players_are_hidden() {
    let mut stage = Stage::new();
    stage.place([0.0, 65.0, 0.0], Some([40.0, 65.0, 0.0]), State::Alive);
    assert_eq!(visible(&mut stage), [true]);
    let target = stage.target.unwrap();

    let sneaking = |sneaking| PlayerState {
        sneaking,
        ..PlayerState::default()
    };
    stage.world.entity_mut(target).insert(sneaking(true));
    assert_eq!(visible(&mut stage), [false], "sneaking");
    stage.world.entity_mut(target).insert(sneaking(false));
    assert_eq!(visible(&mut stage), [true]);

    let mut effects = Effects::default();
    effects.add(EffectType::INVISIBILITY, 0, 100);
    stage.world.entity_mut(target).insert(effects);
    assert_eq!(visible(&mut stage), [false], "invisible");
    stage.world.entity_mut(target).insert(Effects::default());
    assert_eq!(visible(&mut stage), [true]);

    let items = drops_world(1);
    for (item, hides) in [
        ("minecraft:carved_pumpkin", true),
        ("minecraft:creeper_head", true),
        ("minecraft:dragon_head", true),
        ("minecraft:piglin_head", true),
        ("minecraft:player_head", true),
        ("minecraft:skeleton_skull", true),
        ("minecraft:wither_skeleton_skull", true),
        ("minecraft:zombie_head", true),
        ("minecraft:iron_helmet", false),
    ] {
        let mut armour = ArmourInventory::default();
        armour
            .set_helmet(world_stack(&items, item, 1).unwrap())
            .unwrap();
        stage.world.entity_mut(target).insert(armour);
        let expected: &[bool] = if hides { &[false] } else { &[] };
        assert_eq!(visible(&mut stage), expected, "{item} put on");
        stage
            .world
            .entity_mut(target)
            .insert(ArmourInventory::default());
        let expected: &[bool] = if hides { &[true] } else { &[] };
        assert_eq!(visible(&mut stage), expected, "{item} taken off");
    }
    // Only a carved pumpkin goes on a head.
    let pumpkin = world_stack(&items, "minecraft:pumpkin", 1).unwrap();
    assert!(ArmourInventory::default().set_helmet(pumpkin).is_err());
}

/// A waypoint a full queue dropped is added once there is room.
#[test]
fn a_dropped_waypoint_is_sent_again() {
    let mut stage = Stage::new();
    let session = stage.world.get::<PlayerSession>(stage.viewer).unwrap();
    while session.send(location_packet(9, None)) {}
    stage.place([0.0, 65.0, 0.0], Some([40.0, 65.0, 0.0]), State::Alive);
    assert!(visible(&mut stage).is_empty(), "no room");
    assert_eq!(visible(&mut stage), [true]);
    assert!(stage.tick().is_empty());
}
