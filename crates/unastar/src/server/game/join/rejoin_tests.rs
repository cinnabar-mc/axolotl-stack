//! What only a player that played before is sent when it joins, against BDS
//! 1.26.51 (`testdata/bds-rejoin.json`).

use bevy_ecs::prelude::Entity;
use jolyne::valentine::types::{
    EnumsFurnaceLayout, EnumsFurnaceLeftTabIndex, EnumsInventoryLeftTabIndex,
    EnumsSetPlayerFurnaceOptionsPacketPayloadFurnaceType as Furnace, FurnaceOptions,
};
use jolyne::valentine::{
    McpePacket, McpePacketData, SetPlayerFurnaceOptionsPacket, SetPlayerInventoryOptionsPacket,
};
use tokio::sync::mpsc;
use valentine::bedrock::codec::BedrockCodec;

use crate::command::{CommandSource, execute};
use crate::server::game::{GameServer, PlayerSpawnData, ServerConfig, player_record};
use crate::storage::PlayerData;

#[derive(serde::Deserialize)]
struct Recording {
    /// Name and hex, in order.
    packets: Vec<(String, String)>,
}

fn recorded() -> Vec<(String, String)> {
    let recording: Recording =
        serde_json::from_str(include_str!("testdata/bds-rejoin.json")).unwrap();
    recording.packets
}

/// A packet's payload in hex, for the kinds the recording has.
fn payload(packet: &McpePacketData) -> Option<(&'static str, String)> {
    fn hex(packet: &impl BedrockCodec) -> String {
        let mut bytes = Vec::new();
        packet.encode(&mut bytes).unwrap();
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }
    Some(match packet {
        McpePacketData::SetSpawnPositionPacket(p) => ("SetSpawnPositionPacket", hex(p)),
        McpePacketData::SetPlayerInventoryOptionsPacket(p) => {
            ("SetPlayerInventoryOptionsPacket", hex(p))
        }
        McpePacketData::SetPlayerFurnaceOptionsPacket(p) => {
            ("SetPlayerFurnaceOptionsPacket", hex(p))
        }
        McpePacketData::TickingAreasLoadStatusPacket(p) => ("TickingAreasLoadStatusPacket", hex(p)),
        _ => return None,
    })
}

struct Joined {
    server: GameServer,
    player: Entity,
    rx: mpsc::Receiver<McpePacket>,
}

fn server() -> GameServer {
    GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    })
}

fn join(mut server: GameServer, saved_data: Option<PlayerData>) -> Joined {
    let (outbound_tx, rx) = mpsc::channel(4096);
    let player = server
        .spawn_player(PlayerSpawnData {
            session_id: 45,
            display_name: "Alice".into(),
            xuid: None,
            uuid: Some(uuid::Uuid::from_u128(45).to_string()),
            runtime_id: 9,
            position: glam::DVec3::new(0.5, 17.0, 0.5),
            outbound_tx,
            saved_data,
            chunk_radius: 0,
        })
        .expect("valid player spawn");
    Joined { server, player, rx }
}

impl Joined {
    fn sent(&mut self) -> Vec<(&'static str, String)> {
        std::iter::from_fn(|| self.rx.try_recv().ok())
            .filter_map(|packet| payload(&packet.data))
            .collect()
    }

    /// The player's record, through the JSON it is stored as.
    fn record(&self) -> PlayerData {
        let (_, record) = player_record(self.server.ecs.world(), self.player).unwrap();
        serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap()
    }

    fn sends(&mut self, packet: impl Into<McpePacket>) {
        let world = self.server.ecs.world_mut();
        GameServer::route_owned_packet(world, self.player, 45, packet.into());
    }
}

/// Whoever played before is told the spawn point it set and how it left its
/// screens, byte for byte as on BDS; a new player neither.
#[test]
fn a_returning_player_gets_its_spawn_point_and_screens_back() {
    let mut first = join(server(), None);
    let sent = first.sent();
    assert_eq!(sent.len(), 1, "a new player has no screens: {sent:?}");

    let output = execute(
        first.server.ecs.world_mut(),
        CommandSource::server(),
        "spawnpoint Alice 8 -60 8",
    );
    assert!(output.is_success(), "{output:?}");
    let mut second = join(server(), Some(first.record()));
    let bds: Vec<(String, String)> = recorded()
        .into_iter()
        .filter(|(name, _)| name != "TickingAreasLoadStatusPacket")
        // The recording has each packet's id in front.
        .map(|(name, hex)| {
            let id = if name == "SetSpawnPositionPacket" {
                2
            } else {
                4
            };
            (name, hex[id..].to_owned())
        })
        .collect();
    let ours: Vec<(String, String)> = second
        .sent()
        .into_iter()
        .map(|(name, hex)| (name.to_owned(), hex))
        .collect();
    assert_eq!(ours, bds);
}

/// A player that comes back has the effects it left with, with the time that was left,
/// and its client is told of them. A Health Boost counts once however often it leaves,
/// and of its Absorption it has what was left.
#[test]
fn a_player_that_comes_back_has_its_effects() {
    use crate::entity::components::{EffectType, Effects, Health};
    use crate::entity::effects::{absorption, set_absorption, take};
    let mut first = join(server(), None);
    let world = first.server.ecs.world_mut();
    for effect in [
        "health_boost 1000 2",
        "absorption 1000 1",
        "speed infinite 1",
    ] {
        let output = execute(
            world,
            CommandSource::server(),
            &format!("effect Alice {effect}"),
        );
        assert!(output.is_success(), "{effect}: {output:?}");
    }
    set_absorption(world, first.player, 5.0);
    world.get_mut::<Health>(first.player).unwrap().current = 13.0;
    let mut record = first.record();
    let left = record.effects.clone();
    assert_eq!(left.len(), 3);
    let mut last = None;
    for round in 0..3 {
        let mut joined = join(server(), Some(record.clone()));
        let told = std::iter::from_fn(|| joined.rx.try_recv().ok())
            .filter(|packet| matches!(packet.data, McpePacketData::MobEffectPacket(_)))
            .count();
        assert_eq!(told, 3, "round {round}");
        record = joined.record();
        assert_eq!(record.effects, left, "round {round}");
        let health = (record.health, record.max_health, record.absorption);
        assert_eq!(health, (13.0, 32.0, 5.0), "round {round}");
        last = Some(joined);
    }
    let mut joined = last.expect("three rounds");
    let (world, player) = (joined.server.ecs.world_mut(), joined.player);
    let speed = world.get::<Effects>(player).unwrap();
    assert!(speed.get(EffectType::SPEED).unwrap().infinite);
    take(world, player, EffectType::HEALTH_BOOST).unwrap();
    take(world, player, EffectType::ABSORPTION).unwrap();
    assert_eq!(world.get::<Health>(player).unwrap().max, 20.0);
    assert_eq!(absorption(world, player), 0.0);
}

/// Who dies with a Health Boost and leaves comes back with its own health; and so does one
/// whom this server saved with the raised maximum before it saved effects.
#[test]
fn a_health_boost_does_not_outlive_its_player() {
    use crate::entity::components::Health;
    let mut first = join(server(), None);
    for command in ["effect Alice health_boost 1000 4", "kill Alice"] {
        let world = first.server.ecs.world_mut();
        let output = execute(world, CommandSource::server(), command);
        assert!(output.is_success(), "{command}: {output:?}");
    }
    first.server.tick();
    let record = first.record();
    assert_eq!((record.health, record.max_health), (20.0, 20.0));
    assert!(record.effects.is_empty());

    let old = PlayerData {
        uuid: uuid::Uuid::from_u128(45).to_string(),
        health: 40.0,
        max_health: 40.0,
        ..PlayerData::default()
    };
    let back = join(server(), Some(old));
    let health = back.server.ecs.world().get::<Health>(back.player).unwrap();
    assert_eq!((health.current, health.max), (20.0, 20.0));
}

/// What the client chose is what it gets back; a choice that does not exist
/// changes nothing, whatever else the packet says.
#[test]
fn screens_come_back_as_the_player_left_them() {
    let mut first = join(server(), None);
    let options = |left_furnace_tab, layout| FurnaceOptions {
        left_furnace_tab,
        filtering: true,
        layout,
    };
    first.sends(SetPlayerFurnaceOptionsPacket {
        furnace_type: Furnace::Smoker,
        furnace_options: options(
            EnumsFurnaceLeftTabIndex::Recipefood,
            EnumsFurnaceLayout::Inventoryonly,
        ),
    });
    for (furnace_type, tab) in [
        (Furnace::Unknown(9), EnumsFurnaceLeftTabIndex::Recipefood),
        (Furnace::None, EnumsFurnaceLeftTabIndex::Recipefood),
        (Furnace::Smoker, EnumsFurnaceLeftTabIndex::Unknown(i32::MAX)),
    ] {
        first.sends(SetPlayerFurnaceOptionsPacket {
            furnace_type,
            furnace_options: options(tab, EnumsFurnaceLayout::Default),
        });
    }
    let mut inventory = SetPlayerInventoryOptionsPacket::default();
    inventory.inventory_options.left_inventory_tab = EnumsInventoryLeftTabIndex::Unknown(-1);
    first.sends(inventory);

    let mut second = join(server(), Some(first.record()));
    let screens: Vec<String> = second
        .sent()
        .into_iter()
        .filter(|(name, _)| *name != "SetSpawnPositionPacket")
        .map(|(_, hex)| hex)
        .collect();
    // The inventory, the furnace and the blast furnace as BDS starts them.
    assert_eq!(screens, ["0a04000000", "01080000", "02080000", "03020102"]);
}

/// A player that joins while an area with `preload` loads is told so, and once
/// more when it is loaded; without such an area it is told nothing.
#[test]
fn a_join_during_a_preload_hears_when_it_is_over() {
    let status = |sent: Vec<(&'static str, String)>| -> Vec<String> {
        sent.into_iter()
            .filter(|(name, _)| *name == "TickingAreasLoadStatusPacket")
            .map(|(_, hex)| hex)
            .collect()
    };
    let bds: Vec<String> = recorded()
        .into_iter()
        .filter(|(name, _)| name == "TickingAreasLoadStatusPacket")
        .map(|(_, hex)| hex[4..].to_owned())
        .collect();
    for (preload, expected) in [("true", bds), ("false", Vec::new())] {
        let mut server = server();
        let output = execute(
            server.ecs.world_mut(),
            CommandSource::server(),
            &format!("tickingarea add circle 800 0 800 1 far {preload}"),
        );
        assert!(output.is_success(), "{output:?}");
        let mut joined = join(server, None);
        let mut told = status(joined.sent());
        let corner = glam::IVec3::new(800, 0, 800);
        crate::server::game::test_support::tick_until_loaded(
            &mut joined.server,
            &[
                corner,
                corner + glam::IVec3::new(16, 0, 0),
                corner - glam::IVec3::new(16, 0, 0),
                corner + glam::IVec3::new(0, 0, 16),
                corner - glam::IVec3::new(0, 0, 16),
            ],
            GameServer::tick,
        );
        joined.server.tick();
        joined.server.tick();
        told.extend(status(joined.sent()));
        assert_eq!(told, expected, "preload {preload}");
    }
}
