//! `server.properties` beside `unastar.toml`: what each key sets, who wins,
//! and what is said about the rest.

use super::*;
use crate::config::{CompressionAlgorithm, DEFAULT_CONFIG_TOML, ServerTransport, UnastarConfig};
use crate::registry::block::BlockNetworkIds;
use crate::server::house_rules::{ChatRestriction, HouseRules};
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
fn only_nethernet_is_accepted() {
    for name in ["raknet", "unknown"] {
        assert!(load(&format!("{VOID}[server]\ntransport = '{name}'"), "").is_err());
        assert!(matches!(
            load(VOID, &format!("transport={name}")),
            Err(ConfigError::Property { .. })
        ));
    }
    for properties in ["", "transport=nethernet"] {
        assert_eq!(
            load(VOID, properties).unwrap().server.transport,
            ServerTransport::NetherNet
        );
    }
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
         block-network-ids-are-hashes=false\r\ndisable-client-vibrant-visuals=true\r\n\
         force-gamemode=true\r\nallow-cheats=false\r\nallow-player-joining=false\r\n\
         chat-restriction=Dropped\r\ndisable-player-interaction=true\r\n\
         disable-persona=true\r\ndisable-custom-skins=true\r\n",
    )
    .unwrap();
    let file = &config.server;
    assert_eq!(file.motd, "A server = mine");
    assert!(!file.online_mode && file.require_resource_packs);
    assert!(file.disable_client_vibrant_visuals);
    assert_eq!(file.compression_threshold, 256);
    assert_eq!(file.compression_algorithm, CompressionAlgorithm::Snappy);
    let server = config.server_config();
    assert_eq!(server.bind_address, "127.0.0.1:19140");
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
    let house = HouseRules {
        force_gamemode: true,
        allow_cheats: false,
        chat_restriction: ChatRestriction::Dropped,
        disable_player_interaction: true,
        disable_custom_skins: true,
        disable_persona: true,
        allow_player_joining: false,
    };
    assert_eq!(server.house, house);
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

/// `server-ip` and `server-port` make one address, in any order. Empty, `server-ip` is
/// every address, as on BDS; without it the server stays this machine's.
#[test]
fn the_address_and_the_port_come_together() {
    let taken = |properties: &str| load(VOID, properties).unwrap().server;
    for (properties, address) in [
        ("server-ip=192.0.2.1\nserver-port=19140", "192.0.2.1:19140"),
        ("server-port=19140\nserver-ip=192.0.2.1", "192.0.2.1:19140"),
        ("server-ip=", "0.0.0.0:19132"),
        ("server-port=19140\nserver-ip=", "0.0.0.0:19140"),
        ("server-ip=2001:db8::1", "[2001:db8::1]:19132"),
        ("server-ip=[2001:db8::1]", "[2001:db8::1]:19132"),
        ("server-port=19140", "127.0.0.1:19140"),
    ] {
        assert_eq!(taken(properties).bind_address, address, "{properties}");
    }
    let ours = "[server]\nbind_address = '192.0.2.1:19140'\n";
    assert!(report(ours, "server-ip=192.0.2.1").overruled.is_empty());
    let other = report(ours, "server-ip=\nserver-port=19140").overruled;
    assert_eq!(other, [("server-ip".to_owned(), "bind_address".to_owned())]);
}

/// Where players come in besides that: BDS's words, and no others.
#[test]
fn udp_ports_and_the_public_address() {
    let taken = |properties: &str| load(VOID, properties).unwrap().server;
    let server = taken("server-udp-ports=21200-21300:19400-19500\nserver-public-ip=[2001:db8::1]");
    let ports = server.udp_ports().unwrap().unwrap();
    assert_eq!(
        (ports.public, ports.local, ports.count),
        (21200, 19400, 101)
    );
    let public = server.public_address().unwrap();
    assert_eq!(public, Some("2001:db8::1".parse().unwrap()));
    let server = taken("server-udp-ports=\nserver-public-ip=");
    assert_eq!(server.udp_ports(), Ok(None));
    assert_eq!(server.public_address(), Ok(None));
    for wrong in [
        "udp_ports = '19400-19500:1'",
        "public_address = 'example.org'",
    ] {
        let toml = format!("{VOID}[server]\n{wrong}\n");
        assert!(load(&toml, "").is_err(), "{wrong}");
    }
}

/// `server-port` is a port: it opens the server to no other machine, and says
/// nothing about an address the owner wrote.
#[test]
fn the_port_does_not_change_the_address() {
    let taken = |toml: &str| {
        let config = load(&format!("{VOID}{toml}"), "server-port=19140").unwrap();
        config.server.bind_address
    };
    assert_eq!(taken(""), "127.0.0.1:19140");
    let ours = "[server]\nbind_address = '192.0.2.1:19140'\n";
    assert_eq!(taken(ours), "192.0.2.1:19140");
    assert!(report(ours, "server-port=19140").overruled.is_empty());
    assert_eq!(report(ours, "server-port=1").overruled[0].1, "bind_address");
    // The same for IPv6, whose address has colons of its own.
    let config = load(VOID, "server-portv6=19141\nenable-lan-visibility=false").unwrap();
    assert_eq!(config.server.bind_address_v6, "[::1]:19141");
    assert_eq!(config.server.bind_address, "127.0.0.1:19132");
    assert!(!config.server.lan_visibility);
    let ours = "[server]\nbind_address_v6 = '[2001:db8::1]:19141'\n";
    assert!(report(ours, "server-portv6=19141").overruled.is_empty());
    let none = report("[server]\nbind_address_v6 = ''\n", "server-portv6=19141");
    assert_eq!(none.overruled[0].1, "bind_address_v6");
}

/// Who gets in is never decided in silence.
#[test]
fn what_opens_the_server_is_warned_of() {
    let files = Files::new("online-mode=false\nallow-list=true\n");
    let path = files.0.path().join("server.properties");
    let config = load(VOID, "online-mode=false").unwrap();
    let warning = config.offline_warning(&path).unwrap();
    assert!(warning.contains("server.properties") && warning.contains("online_mode"));
    assert!(load(VOID, "").unwrap().offline_warning(&path).is_none());
    assert!(report("", "online-mode=false").takes("online-mode"));
    let ours = "[server]\nonline_mode = false\nallow_list = false\nmax_players = 3\n\
                default_player_permission_level = 'member'\nchat_restriction = 'none'\n";
    let report = report(
        ours,
        "online-mode=true\nallow-list=true\nmax-players=4\n\
         default-player-permission-level=visitor\ndifficulty=hard\n\
         chat-restriction=Disabled\n",
    );
    assert!(!report.takes("online-mode"));
    let lines = report.lines();
    let alarming = |text: &str| {
        let mut found = lines.iter().filter(|(_, line)| line.contains(text));
        found
            .next()
            .unwrap_or_else(|| panic!("{text}: {lines:?}"))
            .0
    };
    assert!(alarming("`online-mode` does not count"));
    assert!(alarming("`allow-list` does not count"));
    assert!(alarming("`chat-restriction` does not count"));
    assert!(alarming("`default-player-permission-level` does not count"));
    assert!(!alarming("`max-players` does not count"));
    assert!(!alarming("`difficulty` sets `difficulty` to \"hard\""));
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
            taken: [
                ("max-players", "max_players", "50"),
                ("server-port", "bind_address", "127.0.0.1:19140"),
                ("allow-cheats", "allow_cheats", "true"),
            ]
            .map(|(key, ours, value)| (key.to_owned(), ours.to_owned(), value.to_owned()))
            .to_vec(),
            ..Report::default()
        }
    );
    let config: UnastarConfig = toml_edit::de::from_document(document).unwrap();
    assert_eq!(config.server.max_players, 50);
    assert_eq!(config.server.bind_address, "127.0.0.1:19140");
    // Without the properties again it is a config all the same.
    let alone: UnastarConfig = toml_edit::de::from_str(&new).unwrap();
    assert_eq!(alone.world.generator, WorldGenerator::SuperFlat);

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
    // Every key there is; those the files of BDS 1.26.51 and 1.26.71 set have their values.
    let shipped: String = KEYS
        .iter()
        .map(|(key, meaning)| {
            let value = match (*key, meaning) {
                ("server-name", _) => "Dedicated Server",
                ("gamemode", _) => "survival",
                ("difficulty", _) => "easy",
                ("max-players", _) => "10",
                ("server-port", _) => "19132",
                ("server-portv6", _) => "19133",
                ("server-ip" | "server-udp-ports" | "server-public-ip", _) => "",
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
                ("chat-restriction", _) => "None",
                (
                    "force-gamemode"
                    | "allow-cheats"
                    | "texturepack-required"
                    | "content-log-console-output-enabled"
                    | "disable-player-interaction"
                    | "disable-persona"
                    | "disable-custom-skins",
                    _,
                ) => "false",
                ("client-side-chunk-generation-enabled", _) => "true",
                (_, Always(only)) => *only,
                _ => "true",
            };
            format!("{key}={value}\n")
        })
        .collect();
    let config = load(VOID, &shipped).unwrap();
    assert_eq!(
        config.server.compression_algorithm,
        CompressionAlgorithm::Zlib
    );
    assert_eq!(config.level_seed, Some(LevelSeed::Drawn));
    // It forbids cheats, and nothing else ours do not.
    let house = HouseRules {
        allow_cheats: false,
        ..HouseRules::default()
    };
    assert_eq!(config.server_config().house, house);
    assert!(config.server.online_mode && config.server.allow_list);
    assert!(!config.server.require_resource_packs);
    let report = report(VOID, &shipped);
    assert_eq!(report.unknown, Vec::<String>::new());
    let named = |key: &str| report.without_effect.iter().any(|name| name == key);
    assert_eq!(config.server.transport, ServerTransport::NetherNet);
    assert!(!named("transport") && !named("server-ip") && !named("server-udp-ports"));
    assert!(!named("server-portv6") && !named("enable-lan-visibility"));
    assert!(named("client-side-chunk-generation-enabled"));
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
        "server-ip=example.org",
        "server-ip=192.0.2.1:19132",
        "server-udp-ports=203.0.113.10:19132:32000",
        "server-udp-ports=19140-19132",
        "server-public-ip=192.0.2.1:19132",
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
        "chat-restriction=Quiet",
        "allow-cheats=no",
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
