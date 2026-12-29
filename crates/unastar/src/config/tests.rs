use super::*;
use crate::world::StorageProvider;
use std::sync::atomic::{AtomicU64, Ordering};

struct ConfigFile(PathBuf);

impl ConfigFile {
    fn new() -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!(
            "unastar-config-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::create_dir(&directory).unwrap();
        Self(directory.join("unastar.toml"))
    }
}

impl Drop for ConfigFile {
    fn drop(&mut self) {
        std::fs::remove_dir_all(self.0.parent().unwrap()).unwrap();
    }
}

#[test]
fn generated_and_shipped_configs_load_with_the_same_safe_defaults() {
    let file = ConfigFile::new();
    let generated = UnastarConfig::load_or_create(&file.0).unwrap();
    let defaults = toml_edit::ser::to_string(&UnastarConfig::default()).unwrap();
    assert_eq!(toml_edit::ser::to_string(&generated).unwrap(), defaults);
    assert!(generated.server.online_mode);
    assert_eq!(generated.server.compression_level, 4);
    assert_eq!(generated.server.compression_threshold, 1);
    assert_eq!(
        generated.server.compression_algorithm,
        CompressionAlgorithm::Snappy
    );

    for sample in [
        include_str!("../../../../unastar.toml"),
        include_str!("../../unastar.toml"),
        "",
    ] {
        std::fs::write(&file.0, sample).unwrap();
        let config = UnastarConfig::load_or_create(&file.0).unwrap();
        assert!(config.server.online_mode);
        assert_eq!(toml_edit::ser::to_string(&config).unwrap(), defaults);
        assert_eq!(
            config.server_config().world,
            generated.server_config().world
        );
    }
}

#[test]
fn compression_level_accepts_zero_and_rejects_ten() {
    let mut config = UnastarConfig::default();
    config.server.compression_level = 0;
    config.server.compression_threshold = 0;
    config.validate().unwrap();
    config.server.compression_level = 10;
    assert!(config.validate().unwrap_err().contains("compression_level"));
}

#[test]
fn explicit_zlib_selects_raw_deflate() {
    use jolyne::proto::batch::BatchCompression;

    for name in ["zlib", "deflate"] {
        let config: UnastarConfig =
            toml_edit::de::from_str(&format!("[server]\ncompression_algorithm = '{name}'"))
                .unwrap();
        assert_eq!(
            BatchCompression::from(config.server.compression_algorithm),
            BatchCompression::Deflate
        );
    }
}

/// Config files written before players got their requested view distance
/// still load: `default_chunk_radius` is accepted (and reported as ignored at
/// startup), and `max_chunk_radius` is what caps the grant.
#[test]
fn legacy_default_chunk_radius_still_loads() {
    let config: UnastarConfig =
        toml_edit::de::from_str("[server]\ndefault_chunk_radius = 4\nmax_chunk_radius = 12\n")
            .unwrap();
    assert_eq!(config.server.default_chunk_radius, Some(4));
    assert_eq!(config.server_config().max_chunk_radius, 12);
}

/// Operators are listed by XUID: a name stops the start and says what to do,
/// instead of giving rights to whoever has it.
#[test]
fn operators_that_are_not_xuids_are_refused() {
    let config = |entry: &str| -> UnastarConfig {
        toml_edit::de::from_str(&format!(
            "{VOID_WORLD}[server]\noperators = [\"2535400000000000\", \"{entry}\"]\n"
        ))
        .unwrap()
    };
    config("2535400000000001").validate().unwrap();
    // Only where logins prove an XUID does the file keep one.
    let mut offline = config("Steve");
    assert!(offline.validate().unwrap_err().contains("keeps its XUID"));
    offline.server.online_mode = false;
    assert!(offline.validate().unwrap_err().contains("until it leaves"));
    for entry in ["Steve", "", "2535400000000001 ", "+2535400000000001"] {
        let error = config(entry).validate().unwrap_err();
        assert!(error.contains(&format!("`{entry}`")), "{error}");
        assert!(error.contains("console"), "{error}");
    }
}

/// The level of newcomers reaches the server; making all of them operators does
/// not load.
#[test]
fn newcomers_are_members_or_visitors() {
    use crate::command::exec::PermissionLevel;
    let config = |level: &str| -> UnastarConfig {
        toml_edit::de::from_str(&format!(
            "{VOID_WORLD}[server]\ndefault_player_permission_level = \"{level}\"\n"
        ))
        .unwrap()
    };
    for (name, level) in [
        ("member", PermissionLevel::Member),
        ("visitor", PermissionLevel::Visitor),
    ] {
        let config = config(name);
        config.validate().unwrap();
        assert_eq!(
            config.server_config().default_player_permission_level,
            level
        );
    }
    let error = config("operator").validate().unwrap_err();
    assert!(error.contains("server.operators"), "{error}");
}

/// Explicit Java selection must never start a different generator.
#[cfg(not(feature = "java-worldgen"))]
#[test]
fn java_world_requires_the_java_worldgen_feature() {
    let file = ConfigFile::new();
    std::fs::write(&file.0, "[world.generator]\nkind = 'java'\n").unwrap();
    let Err(ConfigError::Validation(message)) = UnastarConfig::load_or_create(&file.0) else {
        panic!("Java-style config loaded without java-worldgen");
    };
    for input in [
        "java-worldgen",
        "UNASTAR_JAVA_DATA_DIR",
        "UNASTAR_JAVA_SERVER_JAR",
    ] {
        assert!(message.contains(input), "{message}");
    }
}

/// Settings tests below pick a generator that needs no build-time game files.
const VOID_WORLD: &str =
    "[world.generator]\nkind = 'void_spawn_platform'\nplatform_radius_chunks = 1\n";

#[test]
fn unknown_config_keys_are_rejected_instead_of_silently_ignored() {
    let file = ConfigFile::new();
    for source in [
        "unexpected = true",
        "[server]\nonline_mod = false",
        "[world]\nstorage_providor = 'blaze_db'",
        "[world.storage]\ndata_dir = 'custom-worlds'",
        "[world.storage]\nleveldb_enabled = false",
        "[world.storage]\nsave_on_shutdown = false",
        "[world.bounds]\nmode = 'infinite'\nradius_chunks = 2",
        "[world.bounds]\nmode = 'radius'\nradius_chunks = 2\nraduis_chunks = 3",
        "[world.generator]\nkind = 'void_spawn_platform'\nplatform_radius_chunks = 1\nplatform_radius_chunk = 4",
        "[world.generator]\nkind = 'vanilla'\nseed = 42\nunexpected = true",
        "[world.generator]\nkind = 'super_flat'\nseed = 42",
        "[players]\nsave_on_disconect = false",
        "[gameplay]\nprotecton = 'vanilla'",
        "[autosave]\ninterval = 30",
        "[[spawn_rules]]\nprevious_postion = true",
        "[[spawn_rules]]\nlocation = { x = 1.0, y = 2.0, z = 3.0, yaaw = 90.0 }",
    ] {
        std::fs::write(&file.0, source).unwrap();
        assert!(
            matches!(
                UnastarConfig::load_or_create(&file.0),
                Err(ConfigError::Parse { .. })
            ),
            "accepted unknown config key: {source}",
        );
    }
}

#[test]
fn autosave_settings_load_and_need_a_budget() {
    let file = ConfigFile::new();
    let write = |autosave: &str| {
        std::fs::write(&file.0, format!("{VOID_WORLD}[autosave]\n{autosave}")).unwrap();
    };
    let custom = AutosaveConfig {
        interval_seconds: 0,
        saves_per_tick: 9,
    };
    for (autosave, expected) in [
        ("", AutosaveConfig::default()),
        ("interval_seconds = 0\nsaves_per_tick = 9", custom),
    ] {
        write(autosave);
        let config = UnastarConfig::load_or_create(&file.0).unwrap();
        assert_eq!(config.autosave, expected);
    }
    write("saves_per_tick = 0");
    match UnastarConfig::load_or_create(&file.0) {
        Err(ConfigError::Validation(message)) => {
            assert!(message.contains("autosave.saves_per_tick"), "{message}");
        }
        other => panic!("a budget of nothing loaded: {other:?}"),
    }
}

#[test]
fn storage_settings_reach_runtime_configuration() {
    let file = ConfigFile::new();
    for (provider, expected) in [
        ("level_db", StorageProvider::LevelDb),
        ("blaze_db", StorageProvider::BlazeDb),
    ] {
        std::fs::write(
            &file.0,
            format!(
                "{VOID_WORLD}[world]\nstorage_provider = '{provider}'\nblazedb_cache_chunks = 73\n\
                 [players]\ndata_dir = 'custom-playerdata'\nleveldb_enabled = false\n\
                 save_on_disconnect = false\nsave_previous_position = false\n\
                 take_over_from_bds = false"
            ),
        )
        .unwrap();
        let config = UnastarConfig::load_or_create(&file.0).unwrap();
        let runtime = config.server_config();
        assert_eq!(runtime.world.storage_provider, expected);
        assert_eq!(runtime.world.blazedb_cache_chunks, 73);
        assert_eq!(config.players.data_dir, PathBuf::from("custom-playerdata"));
        assert!(!config.players.leveldb_enabled);
        assert!(!config.players.save_on_disconnect);
        assert!(!config.players.save_previous_position);
        assert!(!config.players.take_over_from_bds);
    }
}

#[test]
fn offline_mode_requires_an_explicit_opt_out() {
    let file = ConfigFile::new();
    std::fs::write(
        &file.0,
        format!("{VOID_WORLD}[server]\nonline_mode = false"),
    )
    .unwrap();
    assert!(
        !UnastarConfig::load_or_create(&file.0)
            .unwrap()
            .server
            .online_mode
    );
}

#[test]
fn difficulty_defaults_to_easy_and_reaches_runtime_configuration() {
    use crate::world::rules::Difficulty;
    let file = ConfigFile::new();
    std::fs::write(&file.0, VOID_WORLD).unwrap();
    let config = UnastarConfig::load_or_create(&file.0).unwrap();
    assert_eq!(config.server_config().difficulty, Difficulty::Easy);

    std::fs::write(
        &file.0,
        format!("{VOID_WORLD}[server]\ndifficulty = 'hard'"),
    )
    .unwrap();
    let config = UnastarConfig::load_or_create(&file.0).unwrap();
    assert_eq!(config.server_config().difficulty, Difficulty::Hard);

    std::fs::write(
        &file.0,
        format!("{VOID_WORLD}[server]\ndifficulty = 'brutal'"),
    )
    .unwrap();
    assert!(matches!(
        UnastarConfig::load_or_create(&file.0),
        Err(ConfigError::Parse { .. })
    ));
}

/// Loads a config with this `[gameplay]` table.
#[allow(clippy::result_large_err)]
fn gameplay(table: &str) -> Result<UnastarConfig, ConfigError> {
    let file = ConfigFile::new();
    std::fs::write(&file.0, format!("{VOID_WORLD}[gameplay]\n{table}")).unwrap();
    UnastarConfig::load_or_create(&file.0)
}

/// `[gameplay]` reaches the runtime as one answer per entry of the register;
/// without the table it is the standard tier, with every glitch closed.
#[test]
fn the_protection_reaches_runtime_configuration() {
    use crate::protection::{Exploit, Protection, Tier};
    let protection = |table: &str| gameplay(table).unwrap().server_config().protection;
    assert_eq!(protection(""), Protection::of_tier(Tier::Standard));
    assert_eq!(protection(""), Protection::default());
    for tier in Tier::ALL {
        assert_eq!(
            protection(&format!("rules = 'bedrock'\nprotection = '{tier}'")),
            Protection::of_tier(tier)
        );
    }
    let mixed = protection("protection = 'vanilla'\nexceptions = ['block:fast_breaking']");
    assert!(!mixed.allows(Exploit::FastBreaking));
    assert!(mixed.allows(Exploit::AirBreaking));
}

/// What cannot be meant stops the start, and says what to write.
#[test]
fn mistakes_in_the_protection_stop_the_start() {
    let mistakes: &[(&str, &[&str])] = &[
        // Unknown names list the nearest ones.
        (
            "exceptions = ['allow:piston_dupe']",
            &["piston_dupe", "\"piston_duplication\"", "protection.md"],
        ),
        (
            "exceptions = ['block:fast_braking']",
            &["\"fast_breaking\""],
        ),
        ("exceptions = ['fast_breaking']", &["allow:", "block:"]),
        ("exceptions = ['java:attack_cooldown']", &["not built yet"]),
        // The limits have no switch.
        (
            "exceptions = ['allow:false_item_requests']",
            &["closed in every tier"],
        ),
        (
            "exceptions = ['allow:relay_flood']",
            &["closed in every tier"],
        ),
        ("exceptions = ['allow:force_op']", &["does not exist"]),
        (
            "exceptions = ['allow:fast_breaking', 'block:fast_breaking']",
            &["both allows and blocks", "fast_breaking"],
        ),
        (
            "block_breaking = 'guarded'\nexceptions = ['allow:air_breaking']",
            &["both allows and blocks", "old name", "remove it"],
        ),
        ("rules = 'java'", &["not built yet", "bedrock"]),
        ("rules = 'bedrok'", &["bedrok", "\"bedrock\""]),
        (
            "protection = 'none'",
            &["vanilla", "standard", "competitive"],
        ),
        ("on_violation = 'ban'", &["correct", "log", "kick"]),
        ("block_breaking = 'lenient'", &["guarded", "bds"]),
    ];
    for (table, hints) in mistakes {
        let error = gameplay(table).expect_err(table).to_string();
        for hint in *hints {
            assert!(error.contains(hint), "{table}: no {hint:?} in: {error}");
        }
    }
}

/// `block_breaking` (decision 0056) still means what it meant, and the notice
/// names what to write instead.
#[test]
fn the_old_block_breaking_key_still_works() {
    use crate::protection::{Protection, Tier};
    for (tier, old, same_as) in [
        ("standard", "guarded", Tier::Standard),
        ("standard", "bds", Tier::Vanilla),
        ("vanilla", "bds", Tier::Vanilla),
        ("vanilla", "guarded", Tier::Standard),
    ] {
        let config = gameplay(&format!("protection = '{tier}'\nblock_breaking = '{old}'")).unwrap();
        let resolved = config.server_config().protection;
        for exploit in [
            crate::protection::Exploit::FastBreaking,
            crate::protection::Exploit::AirBreaking,
        ] {
            assert_eq!(
                resolved.allows(exploit),
                Protection::of_tier(same_as).allows(exploit),
                "{old} in {tier}: {exploit:?}"
            );
        }
        let notices = config.gameplay.notices();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].contains("`gameplay.block_breaking`"));
        let needless = tier == "standard" && old == "guarded" || tier == "vanilla" && old == "bds";
        assert_eq!(notices[0].contains("remove the line"), needless);
        assert_eq!(notices[0].contains(":fast_breaking"), !needless);
    }
}

/// The line at the start names the tier and the exceptions; an exception
/// that changes nothing is pointed out.
#[test]
fn the_start_says_what_is_protected() {
    let quiet = gameplay("").unwrap().gameplay;
    assert_eq!(quiet.notices(), Vec::<String>::new());
    let summary = quiet.summary();
    assert!(summary.contains("standard"), "{summary}");
    assert!(summary.contains("Exceptions: none"), "{summary}");

    let table = "protection = 'competitive'\non_violation = 'kick'\n\
                 exceptions = ['allow:fast_breaking', 'block:air_breaking', 'block:zero_tick_farm']";
    let config = gameplay(table).unwrap().gameplay;
    let summary = config.summary();
    for part in ["bedrock", "competitive", "\"allow:fast_breaking\"", "kick"] {
        assert!(summary.contains(part), "{summary}");
    }
    let notices = config.notices();
    assert_eq!(notices.len(), 4, "{notices:?}");
    assert!(notices[0].contains("competitive") && notices[0].contains("not built"));
    assert!(notices[1].contains("kick") && notices[1].contains("honest"));
    assert!(notices[2].contains("block:air_breaking") && notices[2].contains("already"));
    assert!(notices[3].contains("block:zero_tick_farm") && notices[3].contains("no code"));
}

#[test]
fn strict_world_variants_still_load_valid_options() {
    use crate::world::{WorldBounds, WorldGenerator};
    for bounds in [
        WorldBounds::Infinite,
        WorldBounds::Radius { radius_chunks: 2 },
        WorldBounds::Rect {
            min_x: -1,
            max_x: 2,
            min_z: -3,
            max_z: 4,
        },
    ] {
        for generator in [
            WorldGenerator::SuperFlat,
            WorldGenerator::VoidSpawnPlatform {
                platform_radius_chunks: 2,
            },
            WorldGenerator::Java { seed: 42 },
            WorldGenerator::RuntimeOverworld { seed: 42 },
            WorldGenerator::bedrock(42),
        ] {
            let world = WorldConfig {
                bounds,
                generator,
                ..WorldConfig::default()
            };
            let source = toml_edit::ser::to_string(&world).unwrap();
            let decoded: WorldConfig = toml_edit::de::from_str(&source).unwrap();
            assert_eq!(decoded, world);
        }
    }
}

#[test]
fn bedrock_without_packs_requires_the_build_time_feature() {
    let mut config = UnastarConfig::default();
    assert_eq!(config.world.generator, WorldGenerator::SuperFlat);
    assert!(config.validate().is_ok());
    config.world.generator = crate::world::WorldGenerator::bedrock(12345);
    assert_eq!(
        config.validate_with_bds(None).is_ok(),
        cfg!(feature = "bedrock-worldgen")
    );
}

#[test]
fn default_gamemode_parses_strictly_and_reaches_runtime_configuration() {
    use crate::entity::components::GameMode;
    let file = ConfigFile::new();
    std::fs::write(&file.0, VOID_WORLD).unwrap();
    let config = UnastarConfig::load_or_create(&file.0).unwrap();
    assert_eq!(config.server_config().default_gamemode, GameMode::Survival);

    for (name, mode) in [
        ("survival", GameMode::Survival),
        ("creative", GameMode::Creative),
        ("adventure", GameMode::Adventure),
        ("spectator", GameMode::Spectator),
    ] {
        std::fs::write(
            &file.0,
            format!("{VOID_WORLD}[server]\ndefault_gamemode = '{name}'"),
        )
        .unwrap();
        let config = UnastarConfig::load_or_create(&file.0).unwrap();
        assert_eq!(config.server_config().default_gamemode, mode);
    }

    // A typo used to load as survival without a word.
    for typo in ["creativ", "Creative", "1", ""] {
        std::fs::write(
            &file.0,
            format!("{VOID_WORLD}[server]\ndefault_gamemode = '{typo}'"),
        )
        .unwrap();
        assert!(
            matches!(
                UnastarConfig::load_or_create(&file.0),
                Err(ConfigError::Parse { .. })
            ),
            "accepted default_gamemode = '{typo}'"
        );
    }
}

#[test]
fn empty_rect_world_bounds_are_refused() {
    let file = ConfigFile::new();
    for (bounds, valid) in [
        ("min_x = 0\nmax_x = 0\nmin_z = 0\nmax_z = 0", true),
        ("min_x = -4\nmax_x = 4\nmin_z = 2\nmax_z = 3", true),
        ("min_x = 5\nmax_x = -5\nmin_z = 0\nmax_z = 1", false),
        ("min_x = 0\nmax_x = 1\nmin_z = 1\nmax_z = 0", false),
    ] {
        std::fs::write(
            &file.0,
            format!("{VOID_WORLD}[world.bounds]\nmode = 'rect'\n{bounds}"),
        )
        .unwrap();
        match UnastarConfig::load_or_create(&file.0) {
            Ok(_) => assert!(valid, "accepted empty bounds: {bounds}"),
            Err(ConfigError::Validation(message)) => {
                assert!(!valid, "refused valid bounds {bounds}: {message}");
                assert!(message.contains("world.bounds"), "{message}");
                assert!(!message.contains("  "), "stray spaces: {message:?}");
            }
            Err(other) => panic!("unexpected error for {bounds}: {other}"),
        }
    }
}

#[test]
fn world_bounds_contain_their_inclusive_chunk_ranges() {
    use crate::world::{ChunkPos, WorldBounds};
    let inside = |bounds: WorldBounds, x, z| bounds.contains(ChunkPos::new(x, z));

    assert!(inside(WorldBounds::Infinite, i32::MIN, i32::MAX));

    let radius = WorldBounds::Radius { radius_chunks: 2 };
    assert!(inside(radius, 2, -2));
    assert!(inside(radius, -2, 0));
    assert!(!inside(radius, 3, 0));
    assert!(!inside(radius, 0, -3));
    // `unsigned_abs` keeps i32::MIN out of a huge radius instead of overflowing.
    assert!(!inside(
        WorldBounds::Radius {
            radius_chunks: i32::MAX as u32
        },
        i32::MIN,
        0
    ));

    let rect = WorldBounds::Rect {
        min_x: -1,
        max_x: 2,
        min_z: -3,
        max_z: 4,
    };
    for (x, z) in [(-1, -3), (2, 4), (0, 0)] {
        assert!(inside(rect, x, z), "({x}, {z})");
    }
    for (x, z) in [(-2, 0), (3, 0), (0, -4), (0, 5)] {
        assert!(!inside(rect, x, z), "({x}, {z})");
    }
}

/// The workspace-root sample is a copy of the embedded template, comments included.
#[test]
fn root_sample_is_a_copy_of_the_embedded_template() {
    assert_eq!(
        include_str!("../../../../unastar.toml"),
        DEFAULT_CONFIG_TOML
    );
}

/// A fixed spawn location outside `world.bounds` would put every player in the void.
#[test]
fn fixed_spawn_locations_outside_the_world_bounds_are_refused() {
    let file = ConfigFile::new();
    let bounds = "[world.bounds]\nmode = 'radius'\nradius_chunks = 2\n";
    for (location, valid) in [
        ("{ x = 0.5, y = 17.0, z = 0.5 }", true),
        // Chunk 2 spans blocks 32..=47; chunk -2 spans -32..=-17.
        ("{ x = 47.9, y = 17.0, z = -32.0 }", true),
        ("{ x = 48.0, y = 17.0, z = 0.5 }", false),
        ("{ x = 0.5, y = 17.0, z = -32.5 }", false),
    ] {
        std::fs::write(
            &file.0,
            format!(
                "{VOID_WORLD}{bounds}[[spawn_rules]]\nalways_at_location = true\nlocation = {location}\n"
            ),
        )
        .unwrap();
        match UnastarConfig::load_or_create(&file.0) {
            Ok(_) => assert!(valid, "accepted spawn {location} outside the bounds"),
            Err(ConfigError::Validation(message)) => {
                assert!(!valid, "refused spawn {location}: {message}");
                assert!(message.contains("world.bounds"), "{message}");
            }
            Err(other) => panic!("unexpected error for {location}: {other}"),
        }
    }
}

/// The Nether and the End beside each kind of Overworld, without a word in the
/// config: on, and with the generator and bounds that belong to it.
#[test]
fn the_nether_and_the_end_follow_the_overworld() {
    use crate::dimension::Dimension::{Nether, Overworld, TheEnd};
    use crate::world::WorldGenerator as Generator;
    let void = Generator::VoidSpawnPlatform {
        platform_radius_chunks: 2,
    };
    for (generator, others) in [
        (Generator::Java { seed: 42 }, Generator::Java { seed: 42 }),
        (Generator::bedrock(42), Generator::bedrock(42)),
        #[cfg(feature = "java-data")]
        (Generator::SuperFlat, Generator::Java { seed: 0 }),
        #[cfg(not(feature = "java-data"))]
        (Generator::SuperFlat, Generator::RaisedFlat),
        (void, void),
    ] {
        let world = WorldConfig {
            generator,
            bounds: WorldBounds::Rect {
                min_x: -9,
                max_x: 16,
                min_z: 0,
                max_z: 17,
            },
            ..WorldConfig::default()
        };
        assert_eq!(world.beside(Overworld), Some(world));
        let nether = world.beside(Nether).expect("on by default");
        assert_eq!((nether.dimension, nether.generator), (1, others));
        let eighth = WorldBounds::Rect {
            min_x: -2,
            max_x: 2,
            min_z: 0,
            max_z: 3,
        };
        assert_eq!(nether.bounds, eighth);
        let end = world.beside(TheEnd).expect("on by default");
        assert_eq!((end.dimension, end.generator), (2, others));
        assert_eq!(end.bounds, world.bounds);
    }
    let radius = |radius_chunks| WorldBounds::Radius { radius_chunks };
    assert_eq!(radius(256).shrunk(8), radius(32));
    assert_eq!(radius(257).shrunk(8), radius(33));
}

#[test]
fn the_nether_and_the_end_have_tables_of_their_own() {
    use crate::dimension::Dimension::{Nether, TheEnd};
    let file = ConfigFile::new();
    #[allow(clippy::result_large_err)]
    let load = |tables: &str| {
        std::fs::write(&file.0, format!("{VOID_WORLD}{tables}")).unwrap();
        UnastarConfig::load_or_create(&file.0)
    };
    let world = load(
        "[world.nether]\nenabled = false\n[world.the_end]\n\
         generator = { kind = 'super_flat' }\nbounds = { mode = 'radius', radius_chunks = 3 }",
    )
    .unwrap()
    .server_config()
    .world;
    assert_eq!(world.beside(Nether), None);
    let end = world.beside(TheEnd).unwrap();
    assert_eq!(end.generator, crate::world::WorldGenerator::SuperFlat);
    assert_eq!(end.bounds, WorldBounds::Radius { radius_chunks: 3 });

    for (tables, names) in [
        ("[world]\ndimension = 3", "world.dimension"),
        ("[world]\ndimension = 1\n[world.nether]", "world.nether"),
        (
            "[world.the_end]\nbounds = { mode = 'rect', min_x = 1, max_x = 0, min_z = 0, max_z = 0 }",
            "world.the_end.bounds",
        ),
    ] {
        match load(tables) {
            Err(ConfigError::Validation(message)) => {
                assert!(message.contains(names), "{tables}: {message}");
            }
            other => panic!("{tables}: {other:?}"),
        }
    }
    let bedrock: UnastarConfig = toml_edit::de::from_str(&format!(
        "{VOID_WORLD}[world.nether]\ngenerator = {{ kind = 'bedrock', seed = 1 }}"
    ))
    .unwrap();
    assert_eq!(
        bedrock.validate_with_bds(None).is_ok(),
        cfg!(feature = "bedrock-worldgen")
    );
}

/// The second address is an IPv6 one with a port, or none.
#[test]
fn the_ipv6_address_is_one() {
    let file = ConfigFile::new();
    for (address, valid) in [
        ("[::]:19133", true),
        ("[::1]:0", true),
        ("", true),
        ("0.0.0.0:19133", false),
        ("::1", false),
        ("[::]", false),
        ("localhost:19133", false),
    ] {
        let server = format!("[server]\nbind_address_v6 = '{address}'\n");
        std::fs::write(&file.0, format!("{VOID_WORLD}{server}")).unwrap();
        match UnastarConfig::load_or_create(&file.0) {
            Ok(config) => {
                assert!(valid, "accepted {address}");
                assert_eq!(config.server.bind_address_v6, address);
            }
            Err(ConfigError::Validation(message)) => {
                assert!(!valid && message.contains("bind_address_v6"), "{message}");
            }
            Err(other) => panic!("unexpected error for {address}: {other}"),
        }
    }
}

#[test]
fn runtime_overworld_config_is_overworld_only() {
    let mut config:UnastarConfig=toml_edit::de::from_str(
        "java_data_dir = 'reports'\njava_server_jar = 'server.jar'\n[world.generator]\nkind = 'runtime_overworld'\nseed = -17\n"
    ).unwrap();
    config.validate().unwrap();
    assert_eq!(config.java_data_dir.as_deref(), Some(Path::new("reports")));
    assert_eq!(
        config.java_server_jar.as_deref(),
        Some(Path::new("server.jar"))
    );
    assert_eq!(
        config.world.generator,
        WorldGenerator::RuntimeOverworld { seed: -17 }
    );
    assert_eq!(
        config.world.generator.of_the_others(),
        WorldGenerator::RaisedFlat
    );
    config.world.dimension = 1;
    assert!(config.validate().is_err());
}
