//! Row generators, one per domain.

pub mod blocks;
pub mod commands;
pub mod entities;
pub mod items;
pub mod protocol;
pub mod systems;
pub mod worldgen;

use std::path::Path;

use crate::catalog::{Domain, DomainRows};

/// Local sources also supply a fresh snapshot to compare or write.
pub struct Generated {
    pub domains: Vec<DomainRows>,
    pub snapshots: [(worldgen::Source, Option<String>); 2],
}

pub fn generate(root: &Path) -> anyhow::Result<Generated> {
    let samples = std::env::var_os("UNASTAR_DATA_DIR")
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.join("crates/unastar-data/data/vanilla_bp"));
    anyhow::ensure!(
        samples.join("behavior_pack/entities").is_dir(),
        "missing bedrock-samples at {} (initialize vanilla_bp or set UNASTAR_DATA_DIR)",
        samples.display()
    );
    unastar_data::runtime::install(Some(&samples)).map_err(anyhow::Error::msg)?;
    let (mut worldgen_rows, java) = worldgen::JAVA.rows(root, worldgen::java_rows)?;
    let (bedrock_rows, bedrock) =
        worldgen::BEDROCK.rows(root, |dir| worldgen::bedrock_rows_from_install(root, dir))?;
    worldgen_rows.extend(bedrock_rows);
    let domains = vec![
        DomainRows::new(Domain::Entities, entities::rows())?,
        DomainRows::new(Domain::Blocks, blocks::rows())?,
        DomainRows::new(Domain::Items, items::rows()?)?,
        DomainRows::new(Domain::Commands, commands::rows(root)?)?,
        DomainRows::new(Domain::Protocol, protocol::rows(root)?)?,
        DomainRows::new(Domain::Worldgen, worldgen_rows)?,
        DomainRows::new(Domain::Systems, systems::rows())?,
    ];
    Ok(Generated {
        domains,
        snapshots: [(worldgen::JAVA, java), (worldgen::BEDROCK, bedrock)],
    })
}
