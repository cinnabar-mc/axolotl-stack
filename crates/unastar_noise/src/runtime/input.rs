//! Read only reachable Overworld resources. No archive member is written to disk.

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use unastar_packs::zip::{Archive, Limits};

const MIB: usize = 1024 * 1024;
const MAX_JAR: usize = 128 * MIB;
const MAX_JSON: usize = 2 * MIB;
const MAX_REPORT: usize = 16 * MIB;
const WORLDGEN: &str = "data/minecraft/worldgen";
const REPORTS: [&str; 3] = [
    "java_data/biome_parameters_overworld.json",
    "reports/biome_parameters/minecraft/overworld.json",
    "biome_parameters_overworld.json",
];
// The game JAR inside the pinned Java 1.21.11 distribution.
const GAME_SHA256: &str = "ec47239a8de246335e1d54f6ac319bd35641778eb4b6a6da06372840d02fcebc";

/// Reject links leaving the configured root, including intermediate directory links.
fn file(root: &Path, name: &str, limit: usize) -> Result<Option<Vec<u8>>, String> {
    let path = root.join(name);
    let resolved = match path.canonicalize() {
        Ok(path) => path,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if !resolved.starts_with(root) {
        return Err(format!("{} leaves the data directory", path.display()));
    }
    read(&resolved, limit).map(Some)
}

/// Bound the actual read even if a file grows after the metadata check.
fn read(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let error = |e| format!("{}: {e}", path.display());
    let meta = path.metadata().map_err(error)?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(format!(
            "{}: expected a regular file of at most {limit} bytes",
            path.display()
        ));
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(error)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() > limit {
        return Err(format!("{} exceeds {limit} bytes", path.display()));
    }
    Ok(bytes)
}

/// Open either a game JAR or one level of the distribution's bundler.
fn game_jar(bytes: Vec<u8>, expected: &str) -> Result<Vec<u8>, String> {
    let outer = archive(&bytes)?;
    let mut games = outer
        .entries()
        .iter()
        .filter(|e| e.name.starts_with("META-INF/versions/") && e.name.ends_with(".jar"));
    let inner = match (games.next(), games.next()) {
        (None, _) => bytes,
        (Some(entry), None) => outer
            .read(&entry.name, MAX_JAR)
            .map_err(|e| e.to_string())?
            .ok_or("missing game JAR")?,
        _ => return Err("ambiguous server.jar: multiple game JARs".into()),
    };
    if format!("{:x}", Sha256::digest(&inner)) != expected {
        return Err("server.jar: expected the Java 1.21.11 game JAR (SHA-256 mismatch)".into());
    }
    Ok(inner)
}

/// Check central directory, entry names and aggregate sizes before inflation.
fn archive(bytes: &[u8]) -> Result<Archive<'_>, String> {
    Archive::open(
        "server.jar",
        bytes,
        &Limits {
            packed: MAX_JAR as u64,
            unpacked: (512 * MIB) as u64,
            ..Limits::default()
        },
    )
    .map_err(|e| e.to_string())
}

pub(super) struct Input<'a> {
    root: Option<PathBuf>,
    jar: Option<Archive<'a>>,
    remaining: usize,
}

/// Explicit paths take precedence over environment configuration.
pub fn resolve_inputs(
    dir: Option<&Path>,
    jar: Option<&Path>,
) -> (Option<PathBuf>, Option<PathBuf>) {
    if dir.is_some() || jar.is_some() {
        return (dir.map(Path::to_owned), jar.map(Path::to_owned));
    }
    let env = |key| {
        std::env::var_os(key)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    (env("UNASTAR_JAVA_DATA_DIR"), env("UNASTAR_JAVA_SERVER_JAR"))
}

/// Keep the archive alive only while compiling the selected resources.
pub(super) fn load<T>(
    dir: Option<&Path>,
    jar: Option<&Path>,
    build: impl FnOnce(&mut Input<'_>) -> Result<T, String>,
) -> Result<T, String> {
    let (root, server) = resolve_inputs(dir, jar);
    if root.is_none() && server.is_none() {
        return Err("runtime_overworld needs java_data_dir or java_server_jar (UNASTAR_JAVA_DATA_DIR / UNASTAR_JAVA_SERVER_JAR)".into());
    }
    let root = root
        .map(|path| {
            if !path.is_dir() {
                return Err(format!(
                    "{}: expected a Java data directory",
                    path.display()
                ));
            }
            path.canonicalize()
                .map_err(|e| format!("{}: {e}", path.display()))
        })
        .transpose()?;
    let game = server
        .map(|path| {
            game_jar(read(&path, MAX_JAR)?, GAME_SHA256)
                .map_err(|e| format!("{}: {e}", path.display()))
        })
        .transpose()?;
    let jar = game.as_deref().map(archive).transpose()?;
    build(&mut Input {
        root,
        jar,
        remaining: 16 * MIB,
    })
}

impl Input<'_> {
    /// The JAR is authoritative when both sources are configured.
    pub(super) fn json<T: DeserializeOwned>(
        &mut self,
        registry: &str,
        key: &str,
    ) -> Result<T, String> {
        let name = key.strip_prefix("minecraft:").unwrap_or(key);
        if name.len() > 256
            || name.split('/').any(|s| matches!(s, "" | "." | ".."))
            || !name
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_./-".contains(&c))
        {
            return Err(format!("invalid {registry} key {key:?}"));
        }
        let path = format!("{registry}/{name}.json");
        let limit = self.remaining.min(MAX_JSON);
        let bytes = if let Some(jar) = &self.jar {
            jar.read(&format!("{WORLDGEN}/{path}"), limit)
                .map_err(|e| e.to_string())?
        } else if let Some(root) = &self.root {
            let base = if root.join("worldgen_data").is_dir() {
                "worldgen_data"
            } else if root.join(WORLDGEN).is_dir() {
                WORLDGEN
            } else {
                ""
            };
            file(
                root,
                format!("{base}/{path}").trim_start_matches('/'),
                limit,
            )?
        } else {
            None
        }
        .ok_or_else(|| format!("missing worldgen/{path}"))?;
        self.remaining -= bytes.len();
        serde_json::from_slice(&bytes).map_err(|e| format!("worldgen/{path}: {e}"))
    }

    /// Vanilla's parameter-list preset names a builder, so points come from a local report.
    pub(super) fn report(&self) -> Result<Option<Vec<u8>>, String> {
        for key in REPORTS {
            if let Some(root) = &self.root
                && let Some(bytes) = file(root, key, MAX_REPORT)?
            {
                return Ok(Some(bytes));
            }
            if let Some(jar) = &self.jar
                && let Some(bytes) = jar.read(key, MAX_REPORT).map_err(|e| e.to_string())?
            {
                return Ok(Some(bytes));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unastar_packs::zip::Builder;

    /// A ZIP with a single compressed member.
    fn zip(name: &str, data: &[u8]) -> Vec<u8> {
        let mut zip = Builder::new(Limits::default());
        zip.add(name, data).unwrap();
        zip.finish()
    }

    #[test]
    fn direct_and_bundled_jars_verify_the_game_payload() {
        let mut writer = Builder::new(Limits::default());
        for (key, value) in [
            (
                "noise/test",
                serde_json::json!({"firstOctave":-2,"amplitudes":[1.0]}),
            ),
            (
                "density_function/example",
                serde_json::json!({"type":"minecraft:noise","noise":"minecraft:test","xz_scale":0.5,"y_scale":1.0}),
            ),
            (
                "noise_settings/overworld",
                serde_json::json!({
                    "noise":{"min_y":-64,"height":384,"size_horizontal":1,"size_vertical":2},
                    "sea_level":63,"noise_router":{"final_density":"minecraft:example"}
                }),
            ),
        ] {
            writer
                .add(
                    &format!("{WORLDGEN}/{key}.json"),
                    value.to_string().as_bytes(),
                )
                .unwrap();
        }
        let inner = writer.finish();
        let hash = format!("{:x}", Sha256::digest(&inner));
        let bundle = zip("META-INF/versions/test/server-test.jar", &inner);
        for bytes in [inner.clone(), bundle] {
            assert!(game_jar(bytes.clone(), GAME_SHA256).is_err());
            let game = game_jar(bytes, &hash).unwrap();
            let mut input = Input {
                root: None,
                jar: Some(archive(&game).unwrap()),
                remaining: MAX_JSON,
            };
            let world = super::super::Overworld::compile(2, &mut input).unwrap();
            let mut rng = crate::PositionalRandomFactory::new(2)
                .from_hash(crate::random_hash::hash_of("minecraft:test"));
            let noise = crate::NativeDoublePerlinNoise::new_java(&mut rng, &[1.0], -2);
            let ys = [-21, 0, 5, 35];
            assert_eq!(
                world.density4(8, ys, 2).map(f64::to_bits),
                ys.map(|y| noise.sample_java(4., f64::from(y), 1.).to_bits())
            );
        }
    }

    #[test]
    fn bad_archive_names_truncation_and_expansion_are_rejected() {
        let mut bytes = zip("abc/test", b"test");
        for i in 0..bytes.len() - 4 {
            if &bytes[i..i + 4] == b"abc/" {
                bytes[i..i + 4].copy_from_slice(b"../a");
            }
        }
        assert!(archive(&bytes).is_err());
        assert!(archive(&[1, 2, 3]).is_err());
        let data = zip(
            "data/minecraft/worldgen/noise/test.json",
            &vec![0; MAX_JSON + 1],
        );
        let mut input = Input {
            root: None,
            jar: Some(archive(&data).unwrap()),
            remaining: MAX_JSON,
        };
        assert!(
            input
                .json::<serde_json::Value>("noise", "test")
                .unwrap_err()
                .contains("large")
        );
    }
}
