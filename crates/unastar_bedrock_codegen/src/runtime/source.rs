//! Select worldgen inputs from the BDS distribution without extracting an archive.

use super::{MAX_ENTRY, read_limited};
use crate::{Error, Result};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use unastar_packs::cache::Key;
use unastar_packs::packs::{Family, in_order, vanilla_pack_version};
use unastar_packs::zip::{Archive, Limits, checked_name};

const MAX_FILES: usize = 32_768;
const MAX_BYTES: usize = 128 << 20;
/// A versioned pack sorts after definitions and the unversioned vanilla pack.
type Layer = Option<Vec<u32>>;

#[derive(Default)]
pub(super) struct Inputs {
    pub layers: BTreeMap<Layer, BTreeMap<String, Vec<u8>>>,
    pub metadata: Option<Vec<u8>>,
    count: usize,
    bytes: usize,
}

/// Return the family and the path relative to its root, including nested archives.
pub(super) fn family(path: &str) -> Option<(Family, &str)> {
    let archive = path.strip_prefix("__brarchive/");
    let path = archive.unwrap_or(path);
    let extension = if archive.is_some() {
        ".brarchive"
    } else {
        ".json"
    };
    if !path.ends_with(extension) {
        return None;
    }
    Family::WORLDGEN.into_iter().find_map(|family| {
        if family == Family::SpawnRules {
            return None;
        }
        let rest = path.strip_prefix(family.path())?;
        if archive.is_some() && rest == extension {
            Some((family, ""))
        } else {
            rest.strip_prefix('/').map(|tail| (family, tail))
        }
    })
}

/// Read one loose file of about `size` bytes within the entry limit.
fn read_file(name: &str, path: &Path, size: u64) -> Result<Vec<u8>> {
    let file = File::open(path).map_err(|e| Error::io(path, e))?;
    read_limited(name, file, size)
}

impl Inputs {
    /// Charge a file that can contribute a definition or template, and name its layer.
    fn select(&mut self, path: &str, size: u64) -> Result<Option<Layer>> {
        let (key, relative) = if let Some(relative) = path.strip_prefix("definitions/") {
            (None, relative)
        } else if let Some((layer, relative)) = path
            .strip_prefix("behavior_packs/")
            .and_then(|s| s.split_once('/'))
        {
            let Some(version) = vanilla_pack_version(layer) else {
                return Ok(None);
            };
            (Some(version), relative)
        } else {
            return Ok(None);
        };
        self.layers.entry(key.clone()).or_default();
        let template = relative.starts_with("structures/")
            && (relative.ends_with(".nbt") || relative.ends_with(".mcstructure"));
        if !template && family(relative).is_none() {
            return Ok(None);
        }
        // Reading refuses a larger entry by itself.
        self.bytes += size.min(MAX_ENTRY) as usize;
        if self.bytes > MAX_BYTES {
            return Err(Error::data(path, "worldgen data exceeds size limit"));
        }
        Ok(Some(key))
    }

    /// Read the selected files at once.
    fn fill<S: Sync>(
        &mut self,
        members: Vec<(Layer, String, S)>,
        read: impl Fn(&str, &S) -> Result<Vec<u8>> + Sync + Send,
    ) -> Result<()> {
        let contents = in_order(&members, |(_, name, source)| read(name, source))?;
        for ((layer, name, _), bytes) in members.into_iter().zip(contents) {
            let layer = self.layers.entry(layer).or_default();
            if layer.insert(name.clone(), bytes).is_some() {
                return Err(Error::data(name, "duplicate BDS member"));
            }
        }
        Ok(())
    }

    /// Visit a real directory only. No descendant symlinks are followed.
    fn walk(
        &mut self,
        root: &Path,
        prefix: &str,
        found: &mut Vec<(Layer, String, (PathBuf, u64))>,
    ) -> Result<()> {
        let dir = root.join(prefix);
        for entry in fs::read_dir(&dir).map_err(|e| Error::io(&dir, e))? {
            let entry = entry.map_err(|e| Error::io(&dir, e))?;
            let name = entry.file_name();
            let name = name
                .to_str()
                .ok_or_else(|| Error::data(prefix, "invalid filename"))?;
            if prefix.is_empty()
                && !matches!(name, "version.json" | "definitions" | "behavior_packs")
                || prefix == "behavior_packs" && vanilla_pack_version(name).is_none()
            {
                continue;
            }
            let relative = if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}/{name}")
            };
            checked_name(&relative).map_err(|e| Error::data(&relative, e))?;
            self.count += 1;
            if self.count > MAX_FILES || relative.matches('/').count() > 48 {
                return Err(Error::data(
                    relative,
                    "BDS directory exceeds traversal limit",
                ));
            }
            let kind = entry.file_type().map_err(|e| Error::io(entry.path(), e))?;
            if kind.is_dir() {
                self.walk(root, &relative, found)?;
            } else if kind.is_file() {
                let size = entry.metadata().map_err(|e| Error::io(entry.path(), e))?;
                let size = size.len();
                if relative == "version.json" {
                    self.metadata = Some(read_file(&relative, &entry.path(), size)?);
                } else if let Some(layer) = self.select(&relative, size)? {
                    found.push((layer, relative, (entry.path(), size)));
                }
            } else {
                return Err(Error::data(
                    relative,
                    "expected a regular BDS file or directory",
                ));
            }
        }
        Ok(())
    }

    /// Inspect all names, then inflate selected members with independent read bounds.
    fn archive(&mut self, path: &Path) -> Result<()> {
        let file = File::open(path).map_err(|e| Error::io(path, e))?;
        let limits = Limits {
            files: MAX_FILES,
            ..Limits::default()
        };
        let mut bytes = Vec::new();
        file.take(limits.packed + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| Error::io(path, e))?;
        let archive = Archive::open(&path.display().to_string(), &bytes, &limits)?;
        let read = |name: &str| {
            archive
                .read(name, MAX_ENTRY as usize)?
                .ok_or_else(|| Error::data(name, "missing archive member"))
        };
        let mut found = Vec::new();
        for member in archive.entries() {
            if member.name == "version.json" {
                self.metadata = Some(read(&member.name)?);
            } else if let Some(layer) = self.select(&member.name, member.size.into())? {
                found.push((layer, member.name.clone(), ()));
            }
        }
        self.fill(found, |name, ()| read(name))
    }

    /// Tells apart the files of two installs, wherever they lie.
    pub(super) fn digest(&self) -> [u8; 32] {
        let files: Vec<_> = self.layers.values().flatten().collect();
        let hashes = files
            .par_iter()
            .map(|(_, bytes)| Key::default().with(bytes).digest());
        let hashes: Vec<_> = hashes.collect();
        let mut key =
            Key::new("BDS worldgen files").with(self.metadata.as_deref().unwrap_or_default());
        for ((name, _), hash) in files.into_iter().zip(hashes) {
            key = key.with(name).with(hash);
        }
        key.digest()
    }

    /// Read from a BDS root or from an unopened server distribution.
    pub(super) fn open(path: &Path) -> Result<Self> {
        let mut inputs = Self::default();
        let meta = fs::metadata(path).map_err(|e| Error::io(path, e))?;
        if meta.is_dir() {
            let mut found = Vec::new();
            inputs.walk(path, "", &mut found)?;
            inputs.fill(found, |name, (path, size)| read_file(name, path, *size))?;
        } else if meta.is_file() {
            inputs.archive(path)?;
        } else {
            return Err(Error::data(
                path.display().to_string(),
                "expected a BDS directory or ZIP",
            ));
        }
        Ok(inputs)
    }
}
