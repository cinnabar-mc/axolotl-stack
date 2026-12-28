//! Unastar Server Main Entry Point
//!
//! Runs a 20 TPS tick loop with async network handling.
//! Uses ECS for entity/player state management.

use std::sync::Arc;
use tracing::info;
use tracing_subscriber::EnvFilter;
use unastar::config::{ServerTransport, UnastarConfig};
use unastar::server::UnastarServer;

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
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--capabilities")
    {
        println!("{}", capabilities());
        return Ok(());
    }
    run_server()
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
async fn run_server() -> Result<(), Box<dyn std::error::Error>> {
    // let _profiler = dhat::Profiler::new_heap();

    // Initialize tracing
    let env_filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(env_filter).init();

    info!("Unastar Server starting...");

    // Load config (creates `unastar.toml` on first run).
    let config_path = std::env::var("UNASTAR_CONFIG").unwrap_or_else(|_| "unastar.toml".into());
    let app_config = Arc::new(UnastarConfig::load_or_create(&config_path)?);

    // Create and run server
    let mut server = UnastarServer::new(app_config).await?;
    server.run().await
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
