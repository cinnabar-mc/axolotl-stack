//! Read only reachable Overworld resources. The JAR's are kept in the startup cache, which lies
//! on the operator's disk like the JAR itself.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use unastar_packs::cache::{Cache, Key};
use unastar_packs::zip::{Archive, Builder, Limits};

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
    let mut bytes = Vec::with_capacity(meta.len() as usize + 1);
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

/// The Overworld resources of a verified game JAR. They are the same for every seed.
pub struct Resources {
    members: BTreeMap<String, Vec<u8>>,
    /// The JAR and its game's SHA-256, when these came from the cache and not from the JAR.
    kept: Option<(PathBuf, String)>,
}

impl Resources {
    const KIND: &str = "java-resources";
    /// Raise the number when other members are extracted.
    const MADE_BY: &str = "overworld resources 1";
    const MAX_BYTES: usize = 32 * MIB;

    /// Read them from `cache` when it has those of this very file, and else verify the JAR.
    pub fn read(jar: &Path, cache: Option<&Cache>) -> Result<Self, String> {
        Self::read_as(GAME_SHA256, jar, cache)
    }

    fn read_as(game: &str, jar: &Path, cache: Option<&Cache>) -> Result<Self, String> {
        if let Some(cache) = cache
            && let Some(key) = Self::key(game, jar)
            && let Some(kept) = cache.read(Self::KIND, &key, Self::MAX_BYTES)
        {
            match archive(&kept).and_then(|kept| Self::extract(&kept)) {
                Ok(resources) => {
                    let kept = Some((jar.to_owned(), game.to_owned()));
                    return Ok(Self { kept, ..resources });
                }
                Err(error) => Self::warn_unusable(&error),
            }
        }
        Self::verify(game, jar, cache)
    }

    /// What the kept resources follow from: this program, which extracts them, and the JAR.
    fn key(game: &str, jar: &Path) -> Option<Key> {
        let key = Key::new(Self::MADE_BY).with(game).with_program().ok()?;
        key.with_file(jar).ok()
    }

    /// Read the JAR itself, and hand what it has to `cache`.
    fn verify(game: &str, jar: &Path, cache: Option<&Cache>) -> Result<Self, String> {
        let named = |e: String| format!("{}: {e}", jar.display());
        let before = cache.and_then(|cache| Some((cache, Self::key(game, jar)?)));
        let bytes = game_jar(read(jar, MAX_JAR)?, game).map_err(named)?;
        let resources = archive(&bytes)
            .and_then(|game| Self::extract(&game))
            .map_err(named)?;
        // A JAR replaced while it was read must not be kept as the new one.
        if let Some((cache, before)) = before
            && Self::key(game, jar).is_some_and(|after| after.digest() == before.digest())
            && let Some(packed) = resources.pack()
        {
            cache.keep(Self::KIND, &before, packed);
        }
        Ok(resources)
    }

    /// The JAR's own, if these came from the cache. A checksum tells that a file is whole, not
    /// that it has what the compiler needs, so whoever cannot use kept resources asks for these.
    pub(super) fn reread(
        &self,
        cache: Option<&Cache>,
        error: &str,
    ) -> Option<Result<Self, String>> {
        let (jar, game) = self.kept.as_ref()?;
        Self::warn_unusable(error);
        Some(Self::verify(game, jar, cache))
    }

    fn warn_unusable(error: &str) {
        tracing::warn!(%error, "Cannot use the kept Java resources. Reading the server JAR again");
    }

    /// Take every member that [`Input`] can ask for.
    fn extract(archive: &Archive<'_>) -> Result<Self, String> {
        let mut members = BTreeMap::new();
        for entry in archive.entries() {
            let registry = entry
                .name
                .strip_prefix(WORLDGEN)
                .and_then(|name| name.strip_prefix('/')?.split_once('/'))
                .map(|(registry, _)| registry);
            let limit = match registry {
                Some("density_function" | "noise" | "noise_settings") => MAX_JSON,
                _ if REPORTS.contains(&entry.name.as_str()) => MAX_REPORT,
                _ => continue,
            };
            let bytes = archive
                .read(&entry.name, limit)
                .map_err(|e| e.to_string())?
                .ok_or("missing archive member")?;
            members.insert(entry.name.clone(), bytes);
        }
        Ok(Self {
            members,
            kept: None,
        })
    }

    /// The same members as a small archive, which is read under the rules of the JAR.
    fn pack(&self) -> Option<Vec<u8>> {
        let mut archive = Builder::new(Limits::default());
        for (name, bytes) in &self.members {
            archive.add(name, bytes).ok()?;
        }
        Some(archive.finish())
    }
}

pub(super) struct Input<'a> {
    root: Option<PathBuf>,
    jar: Option<&'a Resources>,
    remaining: usize,
    /// Everything read so far, in the order the compiler asked for it.
    read: Key,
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

/// Compile the selected resources from a data directory, a JAR or both.
pub(super) fn load<T>(
    dir: Option<&Path>,
    jar: Option<&Resources>,
    build: impl FnOnce(&mut Input<'_>) -> Result<T, String>,
) -> Result<T, String> {
    if dir.is_none() && jar.is_none() {
        return Err("runtime_overworld needs java_data_dir or java_server_jar (UNASTAR_JAVA_DATA_DIR / UNASTAR_JAVA_SERVER_JAR)".into());
    }
    let root = dir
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
    build(&mut Input::new(root, jar))
}

impl<'a> Input<'a> {
    fn new(root: Option<PathBuf>, jar: Option<&'a Resources>) -> Self {
        Self {
            root,
            jar,
            remaining: 16 * MIB,
            read: Key::new("overworld inputs 1"),
        }
    }

    /// Tells apart the inputs two worlds were compiled from.
    pub(super) fn digest(&self) -> [u8; 32] {
        self.read.digest()
    }

    fn note(&mut self, name: &str, bytes: &[u8]) {
        self.read = std::mem::take(&mut self.read).with(name).with(bytes);
    }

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
        let found;
        let bytes = if let Some(jar) = self.jar {
            let bytes = jar.members.get(&format!("{WORLDGEN}/{path}"));
            if bytes.is_some_and(|bytes| bytes.len() > limit) {
                return Err(format!("worldgen/{path}: the file is too large"));
            }
            bytes.map(Vec::as_slice)
        } else if let Some(root) = &self.root {
            let base = if root.join("worldgen_data").is_dir() {
                "worldgen_data"
            } else if root.join(WORLDGEN).is_dir() {
                WORLDGEN
            } else {
                ""
            };
            found = file(
                root,
                format!("{base}/{path}").trim_start_matches('/'),
                limit,
            )?;
            found.as_deref()
        } else {
            None
        }
        .ok_or_else(|| format!("missing worldgen/{path}"))?;
        self.remaining -= bytes.len();
        self.note(&path, bytes);
        serde_json::from_slice(bytes).map_err(|e| format!("worldgen/{path}: {e}"))
    }

    /// Vanilla's parameter-list preset names a builder, so points come from a local report.
    pub(super) fn report(&mut self) -> Result<Option<Vec<u8>>, String> {
        for key in REPORTS {
            let found = match &self.root {
                Some(root) => file(root, key, MAX_REPORT)?,
                None => None,
            };
            let found = found.or_else(|| self.jar?.members.get(key).cloned());
            if let Some(bytes) = found {
                self.note(key, &bytes);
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
            let resources = Resources::extract(&archive(&game).unwrap()).unwrap();
            let mut input = Input::new(None, Some(&resources));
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

    /// A game JAR that bundles one density function and much that the Overworld does not need.
    fn bundle(density: f64) -> (String, Vec<u8>) {
        let mut game = Builder::new(Limits::default());
        let settings = serde_json::json!({
            "noise":{"min_y":-64,"height":384,"size_horizontal":1,"size_vertical":2},
            "sea_level":63,"noise_router":{"final_density":"minecraft:example"}
        });
        let noise = serde_json::json!({"type":"minecraft:noise","noise":"minecraft:test","xz_scale":0.5,"y_scale":density});
        for (name, bytes) in [
            ("noise_settings/overworld", settings.to_string()),
            ("density_function/example", noise.to_string()),
            (
                "noise/test",
                r#"{"firstOctave":-2,"amplitudes":[1.0,0.5]}"#.into(),
            ),
            ("biome/plains", "{}".into()),
        ] {
            game.add(&format!("{WORLDGEN}/{name}.json"), bytes.as_bytes())
                .unwrap();
        }
        game.add("net/minecraft/Main.class", &[7; 4096]).unwrap();
        let game = game.finish();
        let hash = format!("{:x}", Sha256::digest(&game));
        (hash, zip("META-INF/versions/test/server-test.jar", &game))
    }

    fn terrain(resources: &Resources) -> ([u8; 32], Vec<u64>) {
        let world = super::super::Overworld::load_from(-7, None, Some(resources), None).unwrap();
        let mut densities = Vec::new();
        for (x, z) in [(0, 0), (-160, 48), (4096, -4096)] {
            world.fill_density(x, z, |_, _, _, values| {
                densities.extend(values.map(f64::to_bits));
            });
        }
        (world.inputs(), densities)
    }

    #[test]
    fn kept_resources_make_the_same_terrain_bit_for_bit() {
        let dir = tempfile::tempdir().unwrap();
        let (hash, bytes) = bundle(1.0);
        let jar = dir.path().join("server.jar");
        std::fs::write(&jar, bytes).unwrap();
        let cache = Cache::new(dir.path().join("cache"));
        let cold = Resources::read_as(&hash, &jar, Some(&cache)).unwrap();
        cache.write().unwrap();
        assert_eq!(cold.members.len(), 3, "only what the Overworld can ask for");

        // Nothing but the cache can still know what was in the JAR.
        let key = Resources::key(&hash, &jar).unwrap();
        let kept = cache
            .read(Resources::KIND, &key, Resources::MAX_BYTES)
            .unwrap();
        let kept = Resources::extract(&archive(&kept).unwrap()).unwrap();
        assert_eq!(kept.members, cold.members);
        let warm = Resources::read_as(&hash, &jar, Some(&cache)).unwrap();
        assert!(warm.kept.is_some() && cold.kept.is_none());
        let none = Resources::read_as(&hash, &jar, None).unwrap();
        assert_eq!(terrain(&warm), terrain(&cold));
        assert_eq!(terrain(&none), terrain(&cold));
    }

    #[test]
    fn a_changed_jar_is_verified_again() {
        let dir = tempfile::tempdir().unwrap();
        let (hash, bytes) = bundle(1.0);
        let jar = dir.path().join("server.jar");
        std::fs::write(&jar, &bytes).unwrap();
        let cache = Cache::new(dir.path().join("cache"));
        let first = Resources::read_as(&hash, &jar, Some(&cache)).unwrap();
        cache.write().unwrap();

        // Another game, then a damaged one of the old length.
        let (other_hash, other) = bundle(2.0);
        std::fs::write(&jar, other).unwrap();
        let refused = Resources::read_as(&hash, &jar, Some(&cache));
        assert!(refused.err().unwrap().contains("SHA-256 mismatch"));
        let second = Resources::read_as(&other_hash, &jar, Some(&cache)).unwrap();
        assert_ne!(terrain(&second), terrain(&first));
        let mut damaged = bytes.clone();
        damaged[100] ^= 1;
        std::fs::write(&jar, damaged).unwrap();
        assert!(Resources::read_as(&hash, &jar, Some(&cache)).is_err());
        std::fs::remove_file(&jar).unwrap();
        let missing = Resources::read_as(&hash, &jar, Some(&cache));
        assert!(missing.err().unwrap().contains("server.jar"));
    }

    #[test]
    fn a_damaged_cache_falls_back_to_the_jar() {
        let dir = tempfile::tempdir().unwrap();
        let (hash, bytes) = bundle(1.0);
        let jar = dir.path().join("server.jar");
        std::fs::write(&jar, bytes).unwrap();
        let folder = dir.path().join("cache");
        let cache = Cache::new(&folder);
        let cold = Resources::read_as(&hash, &jar, Some(&cache)).unwrap();
        cache.write().unwrap();
        let file = folder.join(Resources::KIND);
        let good = std::fs::read(&file).unwrap();
        for damaged in [&good[..good.len() / 2], b"", b"not a cache file"] {
            std::fs::write(&file, damaged).unwrap();
            let read = Resources::read_as(&hash, &jar, Some(&cache)).unwrap();
            assert_eq!(read.members, cold.members);
            cache.write().unwrap();
            assert_eq!(std::fs::read(&file).unwrap(), good, "it is made anew");
        }
    }

    /// Whole files with the right key, but not what the JAR has.
    #[test]
    fn kept_resources_that_do_not_compile_are_read_from_the_jar_again() {
        let dir = tempfile::tempdir().unwrap();
        let (hash, bytes) = bundle(1.0);
        let jar = dir.path().join("server.jar");
        std::fs::write(&jar, bytes).unwrap();
        let folder = dir.path().join("cache");
        let cache = Cache::new(&folder);
        let cold = Resources::read_as(&hash, &jar, Some(&cache)).unwrap();
        cache.write().unwrap();
        let file = folder.join(Resources::KIND);
        let good = std::fs::read(&file).unwrap();
        let settings = format!("{WORLDGEN}/noise_settings/overworld.json");
        let noise = format!("{WORLDGEN}/noise/test.json");
        for bad in [
            Builder::new(Limits::default()).finish(),
            zip(&noise, b"{}"),
            zip(&settings, b"{\"noise\":"),
            zip(&settings, &cold.members[&settings]),
            b"no archive at all".to_vec(),
        ] {
            cache.keep(Resources::KIND, &Resources::key(&hash, &jar).unwrap(), bad);
            cache.write().unwrap();
            assert_ne!(std::fs::read(&file).unwrap(), good);
            let kept = Resources::read_as(&hash, &jar, Some(&cache)).unwrap();
            let world = super::super::Overworld::load_from(-7, None, Some(&kept), Some(&cache));
            assert_eq!(world.unwrap().inputs(), terrain(&cold).0);
            cache.write().unwrap();
            assert_eq!(std::fs::read(&file).unwrap(), good, "it is made anew");
        }
        // An error that is not the cache's stays one, also with kept resources.
        let kept = Resources::read_as(&hash, &jar, Some(&cache)).unwrap();
        let report = dir.path().join("biome_parameters_overworld.json");
        std::fs::write(report, "{").unwrap();
        let world = super::super::Overworld::load_from(1, Some(dir.path()), Some(&kept), None);
        assert!(world.err().unwrap().contains("missing climate axis"));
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
        let error = Resources::extract(&archive(&data).unwrap()).err().unwrap();
        assert!(error.contains("large"), "{error}");
        let member = format!("{WORLDGEN}/noise/test.json");
        let resources = Resources {
            members: BTreeMap::from([(member, vec![b' '; 100])]),
            kept: None,
        };
        let mut input = Input::new(None, Some(&resources));
        input.remaining = 99;
        let error = input.json::<serde_json::Value>("noise", "test");
        assert!(error.unwrap_err().contains("large"));
    }
}
