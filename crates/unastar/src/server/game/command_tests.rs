//! World and player commands through the real join path and command queue:
//! what each player receives and what reaches later StartGames.

use crate::command::exec::PermissionLevel;
use crate::entity::components::GameMode;
use crate::server::game::join::announce_player;
use crate::server::game::packet_queues::{ChatAction, ChatPacketQueue};
use crate::server::game::types::ServerWorldTemplate;
use crate::server::game::{GameServer, PlayerSpawnData, ServerConfig};
use crate::world::clock;
use crate::world::rules::{Difficulty, GameRules, StartGameWorldState, WorldTime};
use bevy_ecs::prelude::Entity;
use glam::DVec3;
use jolyne::valentine::types::{
    EnumsGameType, EnumsPlayerPermissionLevel, EnumsSharedTypesLegacyDifficulty,
    GameRule as WireGameRule, GameRuleRuleValue, SyncWorldClocksPacketData,
};
use jolyne::valentine::{McpePacket, McpePacketData, StartGamePacket};
use tokio::sync::mpsc;

/// Abilities bits (`UpdateAbilities` layer values).
const MAY_FLY: u32 = 1 << 10;
const INSTANT_BUILD: u32 = 1 << 11;

/// The account of the player named `Op`, the server's operator.
const OP_XUID: &str = "2535400000000001";

fn server(difficulty: Difficulty) -> GameServer {
    GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        operators: vec![OP_XUID.into()],
        difficulty,
        ..ServerConfig::default()
    })
}

struct Joined {
    entity: Entity,
    session: u64,
    rx: mpsc::Receiver<McpePacket>,
}

fn join(server: &mut GameServer, session: u64, name: &str) -> Joined {
    let (outbound_tx, rx) = mpsc::channel(1 << 16);
    let entity = server
        .spawn_player(PlayerSpawnData {
            session_id: session,
            display_name: name.into(),
            xuid: (name == "Op").then(|| OP_XUID.into()),
            uuid: Some(format!("00000000-0000-0000-0000-{session:012}")),
            runtime_id: session as i64,
            position: DVec3::new(0.5, 17.0, 0.5),
            outbound_tx,
            saved_data: None,
            chunk_radius: 2,
        })
        .expect("valid player spawn");
    Joined {
        entity,
        session,
        rx,
    }
}

fn command(server: &mut GameServer, player: &Joined, line: &str) {
    server
        .ecs
        .world_mut()
        .resource_mut::<ChatPacketQueue>()
        .0
        .push((
            player.entity,
            player.session,
            ChatAction::Command(jolyne::valentine::CommandRequestPacket {
                command: line.into(),
                ..Default::default()
            }),
        ));
    server.tick();
}

fn drain(player: &mut Joined) -> Vec<McpePacketData> {
    let mut packets = Vec::new();
    while let Ok(packet) = player.rx.try_recv() {
        packets.push(packet.data);
    }
    packets
}

/// The (key, parameters) of every command output message.
fn outputs(packets: &[McpePacketData]) -> Vec<(String, Vec<String>)> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::CommandOutputPacket(packet) => Some(&packet.output.output_messages),
            _ => None,
        })
        .flatten()
        .map(|m| {
            (
                m.message_id.to_string(),
                m.parameters.iter().map(ToString::to_string).collect(),
            )
        })
        .collect()
}

fn output(key: &str, params: &[&str]) -> (String, Vec<String>) {
    (
        key.to_owned(),
        params.iter().map(|p| p.to_string()).collect(),
    )
}

fn difficulties(packets: &[McpePacketData]) -> Vec<u32> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::SetDifficultyPacket(packet) => Some(packet.difficulty),
            _ => None,
        })
        .collect()
}

fn start_game(server: &GameServer) -> StartGamePacket {
    let mut start = StartGamePacket::default();
    server
        .ecs
        .world()
        .resource::<StartGameWorldState>()
        .apply(&mut start);
    start
}

/// Our StartGame, as a member is told it, and a recorded one in the current layout.
fn ours_and_bds(recorded: &[u8]) -> (StartGamePacket, StartGamePacket) {
    use valentine::bedrock::codec::BedrockCodec;
    let mut input = &recorded[1..];
    let bds = StartGamePacket::decode(&mut input, ()).unwrap();
    assert!(input.is_empty());
    let server = GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        difficulty: Difficulty::Easy,
        // The `tick-distance` of the recording.
        simulation_distance: 4,
        ..ServerConfig::default()
    });
    let template = server.ecs.world().resource::<ServerWorldTemplate>();
    let mut ours = template.0.start_game_template.clone();
    announce_player(&mut ours, None, GameMode::Survival, PermissionLevel::Member);
    (ours, bds)
}

/// Our StartGame is BDS 1.26.71's of a member's join, field by field, but for the fields
/// taken over here: those of the one world and player, and the two that differ on purpose
/// (the row of `StartGamePacket` in `docs/parity/protocol.toml`). A client that dislikes
/// one of them leaves without a word.
#[test]
fn start_game_is_the_one_of_bds() {
    let (mut ours, mut bds) = ours_and_bds(include_bytes!(
        "../../../../bds-extractor/captures/1.26.71/member/join/00016-StartGamePacket.bin"
    ));
    // A client that is told otherwise plays sounds and sends them, which ends its session.
    assert!(ours.network_permissions.server_auth_sound_enabled);

    // Of this world and this player.
    ours.entity_id = bds.entity_id.clone();
    ours.runtime_id = bds.runtime_id.clone();
    ours.position = bds.position.clone();
    ours.rotation = bds.rotation.clone();
    ours.level_id = bds.level_id.clone();
    ours.level_name = bds.level_name.clone();
    ours.level_current_time = bds.level_current_time;
    ours.enchantment_seed = bds.enchantment_seed;
    ours.multiplayer_correlation_id = bds.multiplayer_correlation_id.clone();
    ours.settings.default_spawn_block_position = bds.settings.default_spawn_block_position.clone();
    ours.settings.day_cycle_stop_time = bds.settings.day_cycle_stop_time;
    // Each server's own version: ours is the protocol's, the recorded one a patch of it.
    assert_eq!(&*ours.server_version, jolyne::valentine::GAME_VERSION);
    assert_eq!(&*bds.server_version, "1.26.71");
    ours.server_version = bds.server_version.clone();
    // On purpose: nobody is told the seed, and no checksum is made up.
    assert_eq!(ours.settings.seed, 0);
    assert_eq!(ours.server_block_type_registry_checksum, 0);
    ours.settings.seed = bds.settings.seed;
    ours.server_block_type_registry_checksum = bds.server_block_type_registry_checksum;
    // The rule 1.26.71 has more than our rules, which are still those of 1.26.51. This fails
    // once it is among ours: then the lines go.
    let hidden = |start: &StartGamePacket| {
        let rules = &start.settings.rule_data.rules_list;
        rules
            .iter()
            .position(|rule| &*rule.rule_name == "invisibleArmor")
    };
    assert_eq!(hidden(&ours), None);
    let rule = hidden(&bds).expect("recorded");
    bds.settings.rule_data.rules_list.remove(rule);
    // In a test of their own.
    ours.block_properties.clear();
    bds.block_properties.clear();

    let lines = |packet: &StartGamePacket| -> Vec<String> {
        format!("{packet:#?}").lines().map(str::to_owned).collect()
    };
    let (ours, bds) = (lines(&ours), lines(&bds));
    let different: Vec<_> = ours.iter().zip(&bds).filter(|(a, b)| a != b).collect();
    assert!(different.is_empty(), "ours, BDS: {different:#?}");
    assert_eq!(ours.len(), bds.len(), "ours: {ours:#?}, BDS: {bds:#?}");
}

/// The definitions of the blocks that need one are BDS's, in another order.
#[test]
fn start_game_defines_the_blocks_of_bds() {
    let recorded = include_bytes!(
        "../../../../bds-extractor/captures/1.26.51/member/join/00016-StartGamePacket.bin"
    );
    let (mut ours, mut bds) = ours_and_bds(&bedrock_recordings::upgrade(recorded).unwrap());
    for start in [&mut ours, &mut bds] {
        let blocks = &mut start.block_properties;
        blocks.sort_by_key(|block| block.block_name.to_string());
    }
    assert_eq!(bds.block_properties.len(), 98);
    assert!(ours.block_properties == bds.block_properties);
}

/// A player with a mode of its own is told that, any other to follow the world's, which is
/// the one an operator chose; and its own level, as in every one of 1,377 joins of BDS.
#[test]
fn start_game_names_the_mode_and_the_level_of_the_player() {
    let mut server = server(Difficulty::Easy);
    server.tick();
    let world = server.ecs.world_mut();
    let state = world.resource::<StartGameWorldState>().clone();
    assert_eq!(state.level("Op", Some(OP_XUID)), PermissionLevel::Operator);
    // The name alone gives nothing.
    assert_eq!(state.level("Op", None), PermissionLevel::Member);
    crate::command::exec::set_default_game_mode(world, GameMode::Creative);
    let of_world = state.default_game_mode().expect("an operator chose one");
    let told = |own, level| {
        let mut start = StartGamePacket::default();
        announce_player(&mut start, own, of_world, level);
        let settings = start.settings;
        (
            start.game_type,
            settings.game_type,
            settings.player_permissions,
        )
    };
    assert_eq!(
        told(None, PermissionLevel::Operator),
        (
            EnumsGameType::Default,
            EnumsGameType::Creative,
            EnumsPlayerPermissionLevel::Operator
        )
    );
    assert_eq!(
        told(Some(GameMode::Survival), PermissionLevel::Member),
        (
            EnumsGameType::Survival,
            EnumsGameType::Creative,
            EnumsPlayerPermissionLevel::Member
        )
    );
}

#[test]
fn configured_difficulty_reaches_start_game_and_the_join() {
    let mut server = server(Difficulty::Hard);
    assert_eq!(
        server
            .ecs
            .world()
            .resource::<ServerWorldTemplate>()
            .0
            .start_game_template
            .settings
            .game_difficulty,
        EnumsSharedTypesLegacyDifficulty::Hard
    );
    assert_eq!(
        start_game(&server).settings.game_difficulty,
        EnumsSharedTypesLegacyDifficulty::Hard
    );
    let mut player = join(&mut server, 1, "Op");
    assert_eq!(difficulties(&drain(&mut player)), [3]);
}

#[test]
fn difficulty_command_broadcasts_and_reaches_start_game() {
    let mut server = server(Difficulty::Easy);
    let mut op = join(&mut server, 1, "Op");
    let mut other = join(&mut server, 2, "Other");
    drain(&mut op);
    drain(&mut other);

    command(&mut server, &other, "/difficulty hard");
    assert_eq!(
        *server.ecs.world().resource::<Difficulty>(),
        Difficulty::Easy
    );
    let refused = drain(&mut other);
    assert!(difficulties(&refused).is_empty());
    assert_eq!(
        outputs(&refused),
        [output(
            "commands.generic.error.permissions",
            &["difficulty"]
        )]
    );

    command(&mut server, &op, "/difficulty normal");
    assert_eq!(
        *server.ecs.world().resource::<Difficulty>(),
        Difficulty::Normal
    );
    let to_op = drain(&mut op);
    assert_eq!(difficulties(&to_op), [2]);
    assert_eq!(
        outputs(&to_op),
        [output("commands.difficulty.success", &["NORMAL"])]
    );
    assert_eq!(difficulties(&drain(&mut other)), [2]);
    assert_eq!(
        start_game(&server).settings.game_difficulty,
        EnumsSharedTypesLegacyDifficulty::Normal
    );
}

#[test]
fn gamerule_keepinventory_changes_the_rule_and_broadcasts_it() {
    let mut server = server(Difficulty::Easy);
    let mut op = join(&mut server, 1, "Op");
    let mut other = join(&mut server, 2, "Other");
    drain(&mut op);
    drain(&mut other);

    command(&mut server, &op, "/gamerule keepinventory true");
    assert!(server.ecs.world().resource::<GameRules>().keep_inventory);
    let changed = WireGameRule {
        rule_name: "keepInventory".into(),
        rule_can_be_modified: true,
        rule_value: GameRuleRuleValue::Bool(true),
    };
    for player in [&mut op, &mut other] {
        let announced: Vec<_> = drain(player)
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::GameRulesChangedPacket(packet) => Some(packet.rule_data.rules_list),
                _ => None,
            })
            .collect();
        assert_eq!(announced, [vec![changed.clone()]]);
    }
    let start = start_game(&server);
    assert!(start.settings.rule_data.rules_list.contains(&changed));
    // StartGame carries every BDS rule.
    assert_eq!(start.settings.rule_data.rules_list.len(), 39);

    command(&mut server, &op, "/gamerule KeepInventory");
    assert_eq!(
        outputs(&drain(&mut op)),
        // Enum values come back in the captured enum's spelling.
        [output("keepinventory = true", &[])]
    );
    command(&mut server, &op, "/gamerule keepinventory maybe");
    assert!(server.ecs.world().resource::<GameRules>().keep_inventory);
    assert_eq!(
        outputs(&drain(&mut op)),
        // BDS shows the last ten characters before the token.
        [output(
            "commands.generic.syntax",
            &["inventory ", "maybe", ""]
        )]
    );
}

#[test]
fn time_set_night_moves_the_clock_and_syncs_players() {
    let mut server = server(Difficulty::Easy);
    let mut op = join(&mut server, 1, "Op");
    let mut other = join(&mut server, 2, "Other");
    server.tick();
    drain(&mut op);
    drain(&mut other);

    command(&mut server, &op, "/time set night");
    // Set to 13000 by the command, then this tick's clock advance.
    assert_eq!(server.ecs.world().resource::<WorldTime>().ticks, 13_001);
    assert!(!clock::is_daytime(server.ecs.world()));
    for player in [&mut op, &mut other] {
        let synced: Vec<_> = drain(player)
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::SyncWorldClocksPacket(packet) => match packet.data {
                    SyncWorldClocksPacketData::SyncStateData(state) => {
                        Some(state.clock_data[0].time)
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(synced, [13_001]);
    }
    // A joining player's StartGame carries the clock as the day cycle's
    // stop time and the ticks the level has run as its time (both measured
    // on BDS 1.26.51; see `world::level_data`).
    // (The clock system publishes the tick count before the tick ends.)
    assert_eq!(start_game(&server).settings.day_cycle_stop_time, 13_001);
    assert_eq!(
        start_game(&server).level_current_time + 1,
        server
            .ecs
            .world()
            .resource::<crate::ecs::resources::TickCounter>()
            .current
    );

    command(&mut server, &op, "/time query daytime");
    assert_eq!(
        outputs(&drain(&mut op)),
        [output("commands.time.query.daytime", &["13001"])]
    );
    command(&mut server, &op, "/time add 1000");
    assert_eq!(server.ecs.world().resource::<WorldTime>().ticks, 14_003);
}

#[test]
fn gamemode_creative_switches_mode_with_the_bds_packets() {
    let mut server = server(Difficulty::Easy);
    let mut op = join(&mut server, 1, "Op");
    let mut other = join(&mut server, 2, "Other");
    drain(&mut op);
    drain(&mut other);

    command(&mut server, &op, "/gamemode creative");
    assert_eq!(
        *server.ecs.world().get::<GameMode>(op.entity).unwrap(),
        GameMode::Creative
    );
    assert_eq!(
        *server.ecs.world().get::<GameMode>(other.entity).unwrap(),
        GameMode::Survival
    );
    let to_op = drain(&mut op);
    let to_other = drain(&mut other);
    for packets in [&to_op, &to_other] {
        assert!(packets.iter().any(|packet| matches!(packet,
            McpePacketData::UpdatePlayerGameTypePacket(p)
                if p.player_game_type == EnumsGameType::Creative
                    && p.targetplayer.actor_unique_id == 1)));
        // BDS sends no abilities on a game mode change (`protocol/relay`,
        // `protocol/abilities`): the client follows the game type.
        assert!(
            !packets
                .iter()
                .any(|packet| matches!(packet, McpePacketData::UpdateAbilitiesPacket(_))),
            "{packets:?}"
        );
    }
    assert_eq!(
        outputs(&to_op),
        [output(
            "commands.gamemode.success.self",
            &["%createWorldScreen.gameMode.creative"]
        )]
    );

    command(&mut server, &op, "/gamemode a other");
    assert_eq!(
        *server.ecs.world().get::<GameMode>(other.entity).unwrap(),
        GameMode::Adventure
    );
    assert!(drain(&mut other).iter().any(|packet| matches!(packet,
        McpePacketData::UpdatePlayerGameTypePacket(p)
            if p.player_game_type == EnumsGameType::Adventure && p.targetplayer.actor_unique_id == 2)));
    // The next abilities update (here a console `/deop`) carries the
    // creative bits.
    crate::command::execute(
        server.ecs.world_mut(),
        crate::command::CommandSource::server(),
        "/deop Op",
    );
    let abilities = drain(&mut other)
        .into_iter()
        .find_map(|packet| match packet {
            McpePacketData::UpdateAbilitiesPacket(p) if p.data.target_player_raw_id == 1 => {
                Some(p.data.layers[0].ability_values)
            }
            _ => None,
        })
        .expect("a deop reaches every player");
    assert_eq!(
        abilities & (MAY_FLY | INSTANT_BUILD),
        MAY_FLY | INSTANT_BUILD
    );
}

#[test]
fn kill_command_kills_the_named_player_once() {
    let mut server = server(Difficulty::Easy);
    let mut op = join(&mut server, 1, "Op");
    let other = join(&mut server, 2, "Other");
    drain(&mut op);

    command(&mut server, &op, "/kill other");
    let world = server.ecs.world();
    assert!(
        world
            .get::<crate::entity::player_life::Dead>(other.entity)
            .is_some()
    );
    assert!(
        world
            .get::<crate::entity::player_life::Dead>(op.entity)
            .is_none()
    );
    assert_eq!(
        outputs(&drain(&mut op)),
        [output("commands.kill.successful", &["Other"])]
    );

    command(&mut server, &op, "/kill Other");
    assert_eq!(
        outputs(&drain(&mut op)),
        [output("commands.generic.noTargetMatch", &[])]
    );
    command(&mut server, &op, "/kill @e[type=!player]");
    assert_eq!(
        outputs(&drain(&mut op)),
        [output("commands.generic.noTargetMatch", &[])]
    );
}

/// A `/tp` is enforced on the player's next input: an input the client sent
/// before it saw the teleport is not simulated but corrected to the
/// destination at rest, and the player stays there
/// (`docs/quirks/bds.md`, Entities / player teleport).
#[test]
fn a_teleport_cannot_be_undone_by_the_input_already_on_its_way() {
    use crate::entity::components::Position;
    use crate::server::game::packet_queues::{MovementInput, MovementPacketQueue};
    use jolyne::valentine::PlayerAuthInputPacket;
    use jolyne::valentine::types::{EnumsPlayerAuthInputPacketPayloadInputData, Vec3};

    let mut server = server(Difficulty::Easy);
    let mut op = join(&mut server, 1, "Op");
    command(&mut server, &op, "/tp @s 8.5 16 0.5");
    let destination = server.ecs.world().get::<Position>(op.entity).unwrap().0;
    assert_eq!(destination, DVec3::new(8.5, 17.62, 0.5));
    drain(&mut op);

    // The input already on its way still reports the spawn point.
    server
        .ecs
        .world_mut()
        .resource_mut::<MovementPacketQueue>()
        .0
        .push((
            op.entity,
            MovementInput::AuthInput(Box::new(PlayerAuthInputPacket {
                position: Vec3 {
                    x: 0.5,
                    y: 17.0,
                    z: 0.5,
                },
                input_data: vec![EnumsPlayerAuthInputPacketPayloadInputData::VerticalCollision],
                ..Default::default()
            })),
        ));
    server.tick();
    let corrections: Vec<_> = drain(&mut op)
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::CorrectPlayerMovePredictionPacket(c) => Some(c),
            _ => None,
        })
        .collect();
    assert_eq!(corrections.len(), 1, "{corrections:?}");
    let correction = &corrections[0];
    assert_eq!(
        (correction.pos.x, correction.pos.y, correction.pos.z),
        (8.5, 16.0 + unastar_rules::movement::NETWORK_OFFSET, 0.5)
    );
    assert_eq!(
        (
            correction.pos_delta.x,
            correction.pos_delta.y,
            correction.pos_delta.z
        ),
        (0.0, 0.0, 0.0)
    );
    assert!(correction.on_ground);
    assert_eq!(
        server.ecs.world().get::<Position>(op.entity).unwrap().0,
        destination
    );
}
