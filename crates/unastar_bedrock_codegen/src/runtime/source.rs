//! Select worldgen inputs from the BDS distribution without extracting an archive.

use super::read_limited;
use crate::{Error, Result};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use unastar_packs::packs::{Family, vanilla_pack_version};
use unastar_packs::zip::{Archive, Limits, checked_name};

const MAX_FILES: usize = 32_768;
const MAX_BYTES: usize = 128 << 20;
/// A versioned pack sorts after definitions and the unversioned vanilla pack.
#[derive(Default)]
pub(super) struct Inputs {
    pub layers: BTreeMap<Option<Vec<u32>>, BTreeMap<String, Vec<u8>>>,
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

impl Inputs {
    /// Only open files that can contribute a definition, template or version.
    fn add(&mut self, path: &str, read: impl FnOnce() -> Result<Vec<u8>>) -> Result<()> {
        if path == "version.json" {
            self.metadata = Some(read()?);
            return Ok(());
        }
        let (key, relative) = if let Some(relative) = path.strip_prefix("definitions/") {
            (None, relative)
        } else if let Some((layer, relative)) = path
            .strip_prefix("behavior_packs/")
            .and_then(|s| s.split_once('/'))
        {
            let Some(version) = vanilla_pack_version(layer) else {
                return Ok(());
            };
            (Some(version), relative)
        } else {
            return Ok(());
        };
        let layer = self.layers.entry(key).or_default();
        let template = relative.starts_with("structures/")
            && (relative.ends_with(".nbt") || relative.ends_with(".mcstructure"));
        if !template && family(relative).is_none() {
            return Ok(());
        }
        let bytes = read()?;
        self.bytes += bytes.len();
        if self.bytes > MAX_BYTES {
            return Err(Error::data(path, "worldgen data exceeds size limit"));
        }
        if layer.insert(path.to_owned(), bytes).is_some() {
            return Err(Error::data(path, "duplicate BDS member"));
        }
        Ok(())
    }

    /// Visit a real directory only. No descendant symlinks are followed.
    fn walk(&mut self, root: &Path, prefix: &str) -> Result<()> {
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
                self.walk(root, &relative)?;
            } else if kind.is_file() {
                self.add(&relative, || {
                    let file = File::open(entry.path()).map_err(|e| Error::io(entry.path(), e))?;
                    read_limited(&relative, file)
                })?;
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
        for member in archive.entries() {
            self.add(&member.name, || {
                archive
                    .read(&member.name, super::MAX_ENTRY as usize)?
                    .ok_or_else(|| Error::data(&member.name, "missing archive member"))
            })?;
        }
        Ok(())
    }

    /// Read from a BDS root or from an unopened server distribution.
    pub(super) fn open(path: &Path) -> Result<Self> {
        let mut inputs = Self::default();
        let meta = fs::metadata(path).map_err(|e| Error::io(path, e))?;
        if meta.is_dir() {
            inputs.walk(path, "")?;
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
