//! Items and blocks of a pack in the hands of a player: every click goes through the
//! server's packet entry point.

use glam::IVec3;
use jolyne::valentine::types::{
    BlockPos, EnumsHandSlot, EnumsItemUseInventoryTransactionActionType as Action,
    InventoryTransactionPacketTransaction, ItemUseInventoryTransaction, Vec3,
};
use jolyne::valentine::{InventoryTransactionPacket, McpePacket};
use serde_json::json;

use crate::entity::components::{MainInventory, Velocity};
use crate::entity::mob::MobKind;
use crate::entity::systems::BlockSource;
use crate::registry::addons::Addons;
use crate::registry::addons::tests::{item, like, marble, pack};
use crate::server::game::capture_replay::Replay;
use crate::server::game::types::{BlockRegistryResource, block_network_ids};

fn server() -> Replay {
    // All a pack can say to make its projectile fast.
    let mut bolt = like("minecraft:snowball", "ours:rocket");
    let flight = &mut bolt["minecraft:entity"]["components"]["minecraft:projectile"];
    for name in ["power", "inertia", "liquid_inertia"] {
        flight[name] = json!(1e6);
    }
    flight["gravity"] = json!(-1e6);
    let mut soft = marble(false);
    soft["minecraft:block"]["description"]["identifier"] = "ours:soft".into();
    soft["minecraft:block"]["components"]["minecraft:replaceable"] = json!({});
    let placer = json!({"minecraft:block_placer": {"block": "ours:soft",
        "use_on": ["minecraft:stone", {"name": "ours:marble"}]}});
    let throws = |entity: &str, scale: f32| {
        json!({"minecraft:throwable": {"launch_power_scale": scale},
            "minecraft:projectile": {"projectile_entity": entity}})
    };
    let documents = [
        ("blocks/soft.json", soft),
        ("blocks/marble.json", marble(false)),
        (
            "entities/bolt.json",
            like("minecraft:snowball", "ours:bolt"),
        ),
        ("entities/rocket.json", bolt),
        (
            "items/rocket.json",
            item("ours:rocket_item", throws("ours:rocket", 32.0)),
        ),
        ("items/placer.json", item("ours:placer", placer)),
        (
            "items/ball.json",
            item("ours:ball", throws("ours:bolt", 1.0)),
        ),
        (
            "items/dud.json",
            item("ours:dud", throws("minecraft:cow", 1.0)),
        ),
        (
            "items/fast.json",
            item("ours:fast", throws("ours:bolt", 1e9)),
        ),
    ];
    let mut h = Replay::with_addons(Addons::read(vec![pack("p", &documents)]));
    h.select(0);
    h
}

/// Uses `count` of `name` on the top of `clicked`, or in the air; how many are left.
fn click(h: &mut Replay, name: &str, count: u8, clicked: Option<IVec3>) -> u8 {
    let world = h.world();
    let stack = crate::server::game::items::world_stack(world, name, count).expect(name);
    let stack = stack.into_slot();
    let wire = crate::server::game::inventory::wire_item(&stack, block_network_ids(world)).unwrap();
    h.put(0, stack);
    let at = clicked.unwrap_or_default();
    let packet = InventoryTransactionPacket {
        transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(Box::new(
            ItemUseInventoryTransaction {
                action_type: if clicked.is_some() {
                    Action::Place
                } else {
                    Action::Use
                },
                position: BlockPos {
                    x: at.x,
                    y: at.y,
                    z: at.z,
                },
                face: 1,
                slot: 0,
                hand: EnumsHandSlot::Mainhand,
                item: wire,
                click_position: Vec3 {
                    x: 0.5,
                    y: 1.0,
                    z: 0.5,
                },
                ..Default::default()
            },
        )),
        ..Default::default()
    };
    h.route(McpePacket::from(packet));
    h.tick();
    h.tick();
    let player = h.player;
    let inventory = h.world().get::<MainInventory>(player).unwrap();
    inventory.0.item(0).map_or(0, |stack| stack.count)
}

fn block(h: &mut Replay, pos: IVec3) -> String {
    let state = h.world().block_at(pos).unwrap();
    let blocks = &h.world().resource::<BlockRegistryResource>().0;
    blocks.get_by_runtime_id(state).unwrap().string_id.clone()
}

/// How many of ours fly, and how fast the last one does.
fn bolts(h: &mut Replay) -> (usize, f64) {
    let world = h.world();
    let mut all = world.query::<(&MobKind, &Velocity)>();
    let bolts = all
        .iter(world)
        .filter(|(kind, _)| &*kind.0.identifier == "ours:bolt");
    bolts.fold((0, 0.0), |(count, _), (_, velocity)| {
        (count + 1, velocity.0.length())
    })
}

/// A camera of a pack from the join to the client that uses it.
#[test]
fn a_packs_camera_reaches_a_player_and_its_report_is_answered() {
    use crate::entity::components::PlayerSession;
    use jolyne::valentine::types::EnumsClientCameraAimAssistPacketAction as Report;
    use jolyne::valentine::{ClientCameraAimAssistPacket, McpePacketData};
    let camera = json!({"minecraft:camera_preset": {"identifier": "ours:aiming",
        "inherit_from": "minecraft:follow_orbit",
        "aim_assist": {"angle": [15, 20], "distance": 4}}});
    let spline = json!({"minecraft:camera_custom_splines": {"splines": [{"name": "ours:path",
        "total_time": 3, "control_points": [{"position": [0, 70, 0]}, {"position": [5, 71, 0]}],
        "progress_key_frames": [{"progress": 1, "time": 3}],
        "rotation_key_frames": [{"rotation": [0, 90, 0], "time": 0}]}]}});
    let documents = [
        ("cameras/presets/aiming.json", camera),
        ("cameras/splines/path.json", spline),
    ];
    let mut h = Replay::with_addons(Addons::read(vec![pack("p", &documents)]));

    // What the server sent this player when it joined was read off by the replay: it
    // is sent once more.
    let player = h.player;
    assert!(h.world().get::<PlayerSession>(player).is_some());
    h.drain();
    h.server.send_join_packets(player);
    let (mut presets, mut splines) = (Vec::new(), Vec::new());
    for packet in h.drain() {
        match packet {
            McpePacketData::CameraPresetsPacket(packet) => {
                let names = packet.camera_presets.presets.into_iter();
                presets.extend(names.map(|preset| preset.name.to_string()));
            }
            McpePacketData::CameraSplinePacket(packet) => {
                let names = packet.camera_data_splines.into_iter();
                splines.extend(names.map(|spline| spline.name.to_string()));
            }
            _ => {}
        }
    }
    assert_eq!((presets.len(), &*presets[6]), (7, "ours:aiming"));
    assert_eq!(splines, ["ours:path"]);

    let report = |h: &mut Replay, camera: &str, action, allow| {
        h.route(McpePacket::from(ClientCameraAimAssistPacket {
            camera_preset_id: camera.into(),
            action,
            allowaimassist: allow,
        }));
        h.tick();
        let sent = h.drain().into_iter().filter_map(|packet| match packet {
            McpePacketData::CameraAimAssistPacket(packet) => Some(packet),
            _ => None,
        });
        sent.map(|packet| (packet.distance, packet.view_angle.x))
            .collect::<Vec<_>>()
    };
    let set = Report::Setfromcamerapreset;
    assert_eq!(report(&mut h, "ours:aiming", set, true), [(4.0, 15.0)]);
    assert_eq!(report(&mut h, "ours:nobody", set, false).len(), 1);
    assert!(report(&mut h, "", Report::Clear, false).is_empty());
}

#[test]
fn a_packs_item_places_its_block_on_what_it_names() {
    let mut h = server();
    let floor = IVec3::new(2, -61, 0);
    assert_eq!(click(&mut h, "ours:placer", 2, Some(floor)), 1);
    assert_eq!(block(&mut h, floor + IVec3::Y), "ours:soft");
    let dirt = IVec3::new(2, -61, 1);
    h.set(dirt, "minecraft:dirt");
    assert_eq!(click(&mut h, "ours:placer", 2, Some(dirt)), 2);
    assert_eq!(block(&mut h, dirt + IVec3::Y), "minecraft:air");
}

#[test]
fn a_packs_block_gives_way_when_it_is_replaceable() {
    let mut h = server();
    let floor = IVec3::new(2, -61, 0);
    let place = floor + IVec3::Y;
    for (first, there, above) in [
        ("ours:soft", "minecraft:dirt", "minecraft:air"),
        ("ours:marble", "ours:marble", "minecraft:dirt"),
    ] {
        h.set(place, "minecraft:air");
        h.set(place + IVec3::Y, "minecraft:air");
        assert_eq!(click(&mut h, first, 1, Some(floor)), 0);
        assert_eq!(block(&mut h, place), first);
        assert_eq!(click(&mut h, "minecraft:dirt", 1, Some(place)), 0);
        assert_eq!(block(&mut h, place), there, "over {first}");
        assert_eq!(block(&mut h, place + IVec3::Y), above, "over {first}");
    }
}

/// A pack's item throws the entity it names. What cannot fly is not thrown, and kept.
#[test]
fn a_packs_item_throws_its_projectile() {
    let mut h = server();
    assert_eq!(click(&mut h, "ours:ball", 3, None), 2);
    let (count, speed) = bolts(&mut h);
    assert_eq!(count, 1);
    assert!((1.0..2.0).contains(&speed), "{speed}");
    assert_eq!(click(&mut h, "ours:dud", 3, None), 3);
    let world = h.world();
    let cow = |kind: &MobKind| &*kind.0.identifier == "minecraft:cow";
    assert!(!world.query::<&MobKind>().iter(world).any(cow));
    // One that would fly without a bound is no item at all.
    assert!(crate::server::game::items::world_stack(world, "ours:fast", 1).is_none());
}

/// However a pack multiplies them, no flight is longer than the server looks along in
/// a tick.
#[test]
fn a_packs_projectile_is_no_faster_than_the_server_can_follow() {
    use crate::entity::components::{Position, Rotation};
    use crate::entity::projectile::{MAX_POWER, ProjectileConfig};
    let mut h = server();
    let place = |h: &mut Replay| {
        let world = h.world();
        let mut all = world.query::<(&MobKind, &Position, &ProjectileConfig)>();
        let mut rockets = all
            .iter(world)
            .filter(|(kind, ..)| &*kind.0.identifier == "ours:rocket");
        rockets
            .next()
            .map(|(_, at, config)| (at.0, config.0.clone()))
    };
    // Straight up, where the world is loaded all the way, from above the platform a void
    // world has.
    let player = h.player;
    h.world().get_mut::<Position>(player).unwrap().0.y = 40.0;
    let look = &mut h.world().get_mut::<Rotation>(player).unwrap();
    look.pitch = -90.0;
    assert_eq!(click(&mut h, "ours:rocket_item", 1, None), 0);
    let (mut last, rules) = place(&mut h).expect("it flies");
    assert_eq!((rules.power, rules.inertia), (MAX_POWER, 1.0));
    assert_eq!((rules.liquid_inertia, rules.gravity), (1.0, -MAX_POWER));
    let mut flown = 0;
    for _ in 0..5 {
        h.tick();
        // It leaves the world soon.
        let Some((at, _)) = place(&mut h) else { break };
        assert!(
            at.distance(last) <= MAX_POWER + 1e-6,
            "{}",
            at.distance(last)
        );
        last = at;
        flown += 1;
    }
    assert!(flown > 0);
}

/// An item that takes the place of a vanilla one is held to the same.
#[test]
fn a_replaced_wind_charge_is_thrown_no_faster() {
    let fast = json!({"minecraft:throwable": {"launch_power_scale": 1e9},
        "minecraft:projectile": {"projectile_entity": "minecraft:wind_charge_projectile"}});
    let documents = [(
        "items/wind_charge.json",
        item("minecraft:wind_charge", fast),
    )];
    let mut h = Replay::with_addons(Addons::read(vec![pack("p", &documents)]));
    let charge = crate::server::game::items::world_stack(h.world(), "minecraft:wind_charge", 1);
    let charge = charge.unwrap().into_slot();
    let scale = charge.item().unwrap().components().throwable.as_ref();
    assert!(scale.unwrap().launch_power_scale.unwrap() < 10.0);
}
