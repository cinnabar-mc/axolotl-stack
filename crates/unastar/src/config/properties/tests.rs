//! `server.properties` beside `unastar.toml`: what each key sets, who wins,
//! and what is said about the rest.

use super::*;
use crate::config::{CompressionAlgorithm, DEFAULT_CONFIG_TOML, UnastarConfig};
use crate::registry::block::BlockNetworkIds;
use crate::world::WorldGenerator;

/// A generator that needs no build-time game files.
const VOID: &str = "[world.generator]\nkind = 'void_spawn_platform'\nplatform_radius_chunks = 1\n";

struct Files(tempfile::TempDir);

impl Files {
    fn new(properties: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("server.properties"), properties).unwrap();
        Self(directory)
    }

    #[allow(clippy::result_large_err)]
    fn load(&self) -> Result<UnastarConfig, ConfigError> {
        let file = |name| self.0.path().join(name);
        UnastarConfig::load_beside(file("unastar.toml"), file("server.properties"))
    }
}

#[allow(clippy::result_large_err)]
fn load(toml: &str, properties: &str) -> Result<UnastarConfig, ConfigError> {
    let files = Files::new(properties);
    std::fs::write(files.0.path().join("unastar.toml"), toml).unwrap();
    files.load()
}

fn report(toml: &str, properties: &str) -> Report {
    let mut document: DocumentMut = toml.parse().unwrap();
    Properties::parse(Path::new("server.properties"), properties)
        .apply(&mut document)
        .unwrap()
}

#[test]
fn each_key_sets_ours() {
    let config = load(
        VOID,
        "\u{feff}# A comment\r\n\
         server-name = A server = mine \r\n\
         gamemode=creative\r\ndifficulty=hard\r\nmax-players=7\r\nonline-mode=false\r\n\
         allow-list=true\r\nserver-port=19140\r\nview-distance=32\r\ntick-distance=4\r\n\
         player-idle-timeout=30\r\nmax-threads=1\r\nlevel-name=Bedrock level\r\n\
         default-player-permission-level=visitor\r\ntexturepack-required=true\r\n\
         compression-threshold=256\r\ncompression-algorithm=snappy\r\n\
         block-network-ids-are-hashes=false\r\ndisable-client-vibrant-visuals=true\r\n",
    )
    .unwrap();
    let file = &config.server;
    assert_eq!(file.motd, "A server = mine");
    assert!(!file.online_mode && file.require_resource_packs);
    assert!(file.disable_client_vibrant_visuals);
    assert_eq!(file.compression_threshold, 256);
    assert_eq!(file.compression_algorithm, CompressionAlgorithm::Snappy);
    let server = config.server_config();
    assert_eq!(server.bind_address, "0.0.0.0:19140");
    assert_eq!(server.max_players, 7);
    assert!(server.allow_list && !server.online_mode);
    assert_eq!(
        (server.max_chunk_radius, server.simulation_distance),
        (32, 4)
    );
    assert_eq!(server.player_idle_timeout, 30);
    assert_eq!(server.world.generation_threads, 1);
    assert_eq!(server.level_name, "Bedrock level");
    assert_eq!(server.block_network_ids, BlockNetworkIds::Sequential);
    assert_eq!(
        server.default_gamemode,
        crate::entity::components::GameMode::Creative
    );
    assert_eq!(server.difficulty, crate::world::rules::Difficulty::Hard);
    assert_eq!(
        server.default_player_permission_level,
        crate::command::exec::PermissionLevel::Visitor
    );
}

#[test]
fn what_unastar_toml_sets_wins() {
    let toml = format!("{VOID}[server]\nmax_players = 3\nonline_mode = true\n");
    let properties = "max-players=50\nonline-mode=false\ntick-distance=8\n";
    let config = load(&toml, properties).unwrap();
    assert_eq!(config.server.max_players, 3);
    assert!(config.server.online_mode);
    assert_eq!(config.server.tick_distance, 8);
    let overruled = [
        ("max-players", "max_players"),
        ("online-mode", "online_mode"),
    ]
    .map(|(key, ours)| (key.to_owned(), ours.to_owned()));
    assert_eq!(report(&toml, properties).overruled, overruled);
    // The same value is nothing to talk about.
    assert!(report(&toml, "max-players=3").overruled.is_empty());
}

/// A new unastar.toml sets every key, and would leave nothing to
/// `server.properties`.
#[test]
fn a_new_unastar_toml_leaves_out_what_the_properties_set() {
    let text = "max-players=50\nlevel-seed=77\nserver-port=19140\nallow-cheats=true\n";
    let properties = Properties::parse(Path::new("p"), text);
    let new = properties.yield_to(DEFAULT_CONFIG_TOML).unwrap();
    for (line, key) in [
        ("max_players = 20", "max-players"),
        ("seed = 12345", "level-seed"),
        ("bind_address = \"127.0.0.1:19132\"", "server-port"),
    ] {
        let comment = format!("\n# `{key}` in server.properties sets this:\n# {line}\n");
        assert!(new.contains(&comment), "{key}");
    }
    assert!(new.contains("\nmax_chunk_radius = 16\n"));
    let mut document: DocumentMut = new.parse().unwrap();
    let report = properties.apply(&mut document).unwrap();
    assert_eq!(
        report,
        Report {
            seed: Some(LevelSeed::Given(77)),
            ..Report::default()
        }
    );
    let config: UnastarConfig = toml_edit::de::from_document(document).unwrap();
    assert_eq!(config.server.max_players, 50);
    assert_eq!(config.server.bind_address, "0.0.0.0:19140");
    // Without the properties again it is a config all the same.
    let alone: UnastarConfig = toml_edit::de::from_str(&new).unwrap();
    assert_eq!(alone.world.generator, WorldGenerator::Java { seed: 12345 });

    // That is what the first start writes, before it looks at anything else.
    let files = Files::new(text);
    let _ = files.load();
    let written = std::fs::read_to_string(files.0.path().join("unastar.toml")).unwrap();
    assert_eq!(written, new);
}

#[test]
fn seeds_are_numbers_text_or_drawn() {
    let java = "[world.generator]\nkind = 'java'\n";
    for (text, seed) in [
        (
            "-4172144997902289642",
            LevelSeed::Given(-4172144997902289642),
        ),
        ("", LevelSeed::Drawn),
        // Java Edition's hash of these texts.
        ("hello", LevelSeed::Given(99_162_322)),
        ("Glacier", LevelSeed::Given(1_772_835_215)),
    ] {
        let properties = format!("level-seed={text}");
        assert_eq!(report(java, &properties).seed, Some(seed), "{text}");
    }
    let ours = report(&format!("{java}seed = 5"), "level-seed=6");
    assert_eq!(ours.seed, None);
    assert_eq!(ours.overruled[0].1, "world.generator.seed");
}

#[test]
fn the_file_bds_ships_loads_and_says_what_has_no_effect() {
    // Every key there is, with the values of the shipped file that matter.
    let shipped: String = KEYS
        .iter()
        .map(|(key, meaning)| {
            let value = match (*key, meaning) {
                ("server-name", _) => "Dedicated Server",
                ("gamemode", _) => "survival",
                ("difficulty", _) => "easy",
                ("max-players", _) => "10",
                ("server-port", _) => "19132",
                ("transport", _) => "nethernet",
                ("view-distance", _) => "32",
                ("tick-distance", _) => "4",
                ("player-idle-timeout", _) => "30",
                ("max-threads", _) => "8",
                ("level-name", _) => "Bedrock level",
                ("level-seed", _) => "",
                ("default-player-permission-level", _) => "member",
                ("compression-threshold", _) => "1",
                ("compression-algorithm", _) => "zlib",
                (_, Always(only)) => *only,
                _ => "true",
            };
            format!("{key}={value}\n")
        })
        .collect();
    let config = load(VOID, &shipped).unwrap();
    assert_eq!(config.level_seed, Some(LevelSeed::Drawn));
    let report = report(VOID, &shipped);
    assert_eq!(report.unknown, Vec::<String>::new());
    let named = |key: &str| report.without_effect.iter().any(|name| name == key);
    assert!(named("transport") && named("server-portv6"));
    assert!(!named("force-gamemode") && !named("chat-restriction"));
}

#[test]
fn other_keys_are_named_and_long_ones_cut() {
    let long = "x".repeat(5000);
    let report = report(
        "",
        &format!("enable-jsonui={long}\n{long}=1\nmotd=x\nmotd=y"),
    );
    assert_eq!(report.unknown.len(), 3);
    assert!(report.unknown.iter().all(|name| name.len() < 100));
    let names = vec!["a".to_owned(); 5000];
    assert!(list(&names).ends_with("and 4900 more"));
}

/// Everybody an operator: BDS allows it, this server does not.
#[test]
fn newcomers_are_never_operators() {
    let properties = "default-player-permission-level=operator";
    let config = load(VOID, properties).unwrap();
    assert_eq!(
        config.server.default_player_permission_level,
        crate::command::exec::PermissionLevel::Member
    );
    let refused = report(VOID, properties).refused;
    assert_eq!(refused[0].0, "default-player-permission-level");
}

#[test]
fn a_value_a_key_cannot_have_stops_the_start() {
    for line in [
        "online-mode=flase",
        "gamemode=spectator",
        "difficulty=0",
        "max-players=0",
        "server-port=65536",
        "view-distance=4",
        "tick-distance=13",
        "player-idle-timeout=-1",
        "max-threads=many",
        "compression-threshold=65536",
        "level-name=../../etc",
        "level-name=..",
        "level-name=a/b",
        "level-name=",
        "server-name=a;b",
    ] {
        let (key, _) = line.split_once('=').unwrap();
        match load(VOID, line) {
            Err(error @ ConfigError::Property { .. }) => {
                let error = error.to_string();
                assert!(error.contains(key) && error.contains("server.properties"));
            }
            other => panic!("{line}: {other:?}"),
        }
    }
    // The same rules hold for our own keys.
    for key in [
        "level_name = '../x'",
        "level_name = ''",
        "tick_distance = 3",
    ] {
        let error = load(&format!("{VOID}[server]\n{key}"), "").unwrap_err();
        assert!(
            matches!(error, ConfigError::Validation(_)),
            "{key}: {error}"
        );
    }
}

#[test]
fn a_file_that_is_no_text_is_an_error() {
    let files = Files::new("");
    std::fs::write(files.0.path().join("server.properties"), [0xff, 0xfe]).unwrap();
    assert!(matches!(files.load(), Err(ConfigError::Read { .. })));
}
