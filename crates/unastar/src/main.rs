//! Unastar Server Main Entry Point
//!
//! Runs a 20 TPS tick loop with async network handling.
//! Uses ECS for entity/player state management.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use tracing::info;
use tracing_subscriber::EnvFilter;
use unastar::config::{BenchOptions, ServerTransport, UnastarConfig};
use unastar::server::UnastarServer;
use unastar::server::tick_log::TickSummary;

/*
#[global_allocator]
static GLOBAL: tracy_client::ProfiledAllocator<std::alloc::System> =
    tracy_client::ProfiledAllocator::new(std::alloc::System, 100);
*/

/*
#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;
*/

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // First: a wrong option is wrong whatever else is asked for.
    let (bench, summary) = bench_options(std::env::args_os().skip(1))?;
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--capabilities")
    {
        println!("{}", capabilities());
        return Ok(());
    }
    if let Some(log) = summary {
        let summary = TickSummary::read(&log)?;
        println!("{}", serde_json::to_string_pretty(&summary)?);
        return Ok(());
    }
    run_server(bench)
}

/// The `--bench-out` and `--bench-seed` of a server, or the tick log `--bench-summary` asks
/// about instead of one. A benchmark option that makes no sense stops the start: the run
/// would not measure what it was meant to. Other arguments do nothing.
fn bench_options(
    mut args: impl Iterator<Item = OsString>,
) -> Result<(BenchOptions, Option<PathBuf>), String> {
    let mut bench = BenchOptions::default();
    let mut summary = None;
    while let Some(arg) = args.next() {
        let name = arg.to_string_lossy();
        if !name.starts_with("--bench") {
            continue;
        }
        // The next option is no value: a file of such a name is `./--name`.
        let value = args
            .next()
            .filter(|value| !value.is_empty() && !value.to_string_lossy().starts_with('-'));
        let value = || value.ok_or_else(|| format!("{name} needs a value"));
        let before = match &*name {
            "--bench-out" => bench.out.replace(value()?.into()).is_some(),
            "--bench-summary" => summary.replace(value()?.into()).is_some(),
            "--bench-seed" => {
                let value = value()?;
                let seed = value.to_str().and_then(|seed| seed.parse().ok());
                let expected = || format!("{name} must be 0 to {}, not {value:?}", u64::MAX);
                bench.seed.replace(seed.ok_or_else(expected)?).is_some()
            }
            _ => return Err(format!("there is no option {name}")),
        };
        if before {
            return Err(format!("{name} is given twice"));
        }
    }
    if summary.is_some() && bench != BenchOptions::default() {
        return Err(
            "--bench-summary starts no server: leave out --bench-out and --bench-seed".into(),
        );
    }
    Ok((bench, summary))
}

/// Report the configuration choices compiled into this binary.
fn capabilities() -> serde_json::Value {
    let generators = [
        "super_flat",
        "void_spawn_platform",
        "runtime_overworld",
        #[cfg(feature = "java-worldgen")]
        "java",
        "bedrock",
    ];
    serde_json::json!({
        "runtime_data": true,
        "protocol": jolyne::PROTOCOL_VERSION,
        "game_version": jolyne::GAME_VERSION,
        "generators": generators,
        "transports": [ServerTransport::RakNet, ServerTransport::NetherNet],
    })
}

/// Start the async runtime only for a serving process.
#[tokio::main]
async fn run_server(bench: BenchOptions) -> Result<(), Box<dyn std::error::Error>> {
    // let _profiler = dhat::Profiler::new_heap();

    // Initialize tracing
    let env_filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(env_filter).init();

    info!("Unastar Server starting...");

    // Load config (creates `unastar.toml` on first run).
    let config_path = std::env::var("UNASTAR_CONFIG").unwrap_or_else(|_| "unastar.toml".into());
    let mut app_config = UnastarConfig::load_or_create(&config_path)?;
    app_config.bench = bench;

    // Create and run server
    let mut server = UnastarServer::new(Arc::new(app_config)).await?;
    server.run().await
}

#[test]
fn benchmark_options_are_read_or_refused() {
    let read = |args: &[&str]| bench_options(args.iter().map(OsString::from));
    let bench = |out: Option<&str>, seed| BenchOptions {
        out: out.map(PathBuf::from),
        seed,
    };
    for (args, options) in [
        (&[][..], (bench(None, None), None)),
        (&["--other", "x"], (bench(None, None), None)),
        (&["--bench-seed", "0"], (bench(None, Some(0)), None)),
        (
            &["--bench-seed", "7", "--bench-out", "a.jsonl"],
            (bench(Some("a.jsonl"), Some(7)), None),
        ),
        (
            &["--bench-out", "./--bench-seed"],
            (bench(Some("./--bench-seed"), None), None),
        ),
        (
            &["--bench-summary", "a.jsonl"],
            (bench(None, None), Some("a.jsonl".into())),
        ),
    ] {
        assert_eq!(read(args), Ok(options), "{args:?}");
    }
    for (args, complaint) in [
        (&["--bench-out"][..], "--bench-out needs a value"),
        (&["--bench-out", ""], "--bench-out needs a value"),
        (
            &["--bench-out", "--bench-seed", "7"],
            "--bench-out needs a value",
        ),
        (
            &["--bench-summary", "--bench-out", "a"],
            "--bench-summary needs a value",
        ),
        (
            &["--bench-out", "--capabilities"],
            "--bench-out needs a value",
        ),
        (&["--bench-seed", "-1"], "--bench-seed needs a value"),
        (&["--bench-seed", "seven"], "--bench-seed must be"),
        (
            &["--bench-seed", "18446744073709551616"],
            "--bench-seed must be",
        ),
        (
            &["--bench-out", "a", "--bench-out", "b"],
            "--bench-out is given twice",
        ),
        (&["--bench-out=a"], "no option --bench-out=a"),
        (
            &["--bench-summary", "a", "--bench-seed", "7"],
            "starts no server",
        ),
        (
            &["--bench-out", "b", "--bench-summary", "a"],
            "starts no server",
        ),
    ] {
        let refused = read(args).unwrap_err();
        assert!(refused.contains(complaint), "{args:?}: {refused}");
    }
}

#[test]
fn advertised_generators_match_config_validation() {
    use unastar::world::WorldGenerator;

    let dir = tempfile::tempdir().unwrap();
    let biomes = dir.path().join("definitions/biomes");
    std::fs::create_dir_all(&biomes).unwrap();
    std::fs::write(
        biomes.join("plains.json"),
        serde_json::json!({"minecraft:biome":{
            "description":{"identifier":"minecraft:plains"},
            "components":{"minecraft:tags":{"tags":["overworld"]},
                          "minecraft:climate":{"temperature":0.5,"downfall":0.5}}
        }})
        .to_string(),
    )
    .unwrap();
    let source = dir.path().to_owned().into();
    let mut config = UnastarConfig::default();
    let mut supported = Vec::new();
    for generator in [
        WorldGenerator::SuperFlat,
        WorldGenerator::VoidSpawnPlatform {
            platform_radius_chunks: 1,
        },
        WorldGenerator::RuntimeOverworld { seed: 0 },
        WorldGenerator::Java { seed: 0 },
        WorldGenerator::bedrock(0),
    ] {
        config.world.generator = generator;
        if config.validate_with_bds(Some(source)).is_ok() {
            supported.push(serde_json::to_value(generator).unwrap()["kind"].clone());
        }
    }
    assert_eq!(capabilities()["runtime_data"], true);
    assert_eq!(capabilities()["generators"], serde_json::json!(supported));
}
