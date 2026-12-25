//! The packs in a server's folders and the ones its world uses, in the layout
//! of BDS 1.26.51.
//!
//! ```text
//! resource_packs/<pack>/manifest.json          a pack in a folder
//! resource_packs/<pack>.mcpack                 or packed (.mcpack, .zip)
//! development_resource_packs/...               the same
//! worlds/<world>/resource_packs/...            the same, only for this world
//! worlds/<world>/world_resource_packs.json     what the world uses, topmost first
//! ```
//!
//! Behaviour packs lie in folders of the same kind. A pack that cannot be read
//! costs only itself: [`scan`] returns the error beside the packs it did read.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::{Error, Result};
use crate::json;
use crate::manifest::{MAX_MANIFEST_BYTES, Manifest, PackId, Version};
use crate::zip::{Archive, Builder, Limits, checked_name};

/// The most entries of a folder of packs that are looked at. BDS ships about
/// 70 resource packs.
const MAX_INSTALLED: usize = 4096;
/// The most a world's list of packs may be, in bytes and packs.
const MAX_LIST_BYTES: usize = 1024 * 1024;
const MANIFEST: &str = "manifest.json";
/// The most one document of a behaviour pack may be, and all that are read of
/// a pack together, in bytes.
const MAX_DOCUMENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_DOCUMENTS_BYTES: usize = 128 * 1024 * 1024;

/// A JSON file of a pack: its name in the pack, and its bytes.
pub type PackDocument = (String, Vec<u8>);

/// A pack that lies in one of the folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub path: PathBuf,
    pub manifest: Manifest,
    packed: bool,
}

/// Reads a file of at most `most` bytes.
fn read_bounded(path: &Path, most: u64) -> Result<Vec<u8>> {
    let mut contents = Vec::new();
    let file = File::open(path).map_err(|source| Error::io(path, source))?;
    file.take(most.saturating_add(1))
        .read_to_end(&mut contents)
        .map_err(|source| Error::io(path, source))?;
    if contents.len() as u64 > most {
        return Err(Error::data(
            path.display().to_string(),
            format!("larger than {most} bytes"),
        ));
    }
    Ok(contents)
}

/// The packs in `folder`, by file name, and what is wrong with the others. A
/// folder that does not exist has none.
pub fn scan(folder: &Path, limits: &Limits) -> (Vec<Installed>, Vec<Error>) {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Default::default(),
        Err(source) => return (Vec::new(), vec![Error::io(folder, source)]),
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .take(MAX_INSTALLED + 1)
        .map(|entry| entry.path())
        .collect();
    let mut problems = Vec::new();
    if paths.len() > MAX_INSTALLED {
        paths.truncate(MAX_INSTALLED);
        problems.push(Error::data(
            folder.display().to_string(),
            format!("only {MAX_INSTALLED} of its entries were looked at"),
        ));
    }
    paths.sort();
    let mut packs = Vec::new();
    for path in paths {
        match Installed::open(path, limits) {
            Ok(Some(pack)) => packs.push(pack),
            Ok(None) => {}
            Err(problem) => problems.push(problem),
        }
    }
    (packs, problems)
}

impl Installed {
    /// The pack at `path`; `None` for a file that is no pack, such as a
    /// read-me.
    fn open(path: PathBuf, limits: &Limits) -> Result<Option<Self>> {
        let packed = !path.is_dir();
        let manifest = if packed {
            let extension = path.extension().unwrap_or_default();
            if !["mcpack", "zip"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
            {
                return Ok(None);
            }
            let bytes = read_bounded(&path, limits.packed)?;
            let origin = path.display().to_string();
            Archive::open(&origin, &bytes, limits)?
                .read(MANIFEST, MAX_MANIFEST_BYTES)?
                .ok_or_else(|| Error::data(origin, "has no manifest.json at its top"))?
        } else {
            read_bounded(&path.join(MANIFEST), MAX_MANIFEST_BYTES as u64)?
        };
        let origin = path.join(MANIFEST).display().to_string();
        Ok(Some(Self {
            manifest: Manifest::parse(&origin, &manifest)?,
            path,
            packed,
        }))
    }

    /// The pack as one archive: the file as it is, or its folder packed.
    ///
    /// Files and folders whose name starts with a dot stay out of it: they are
    /// an editor's or a version control's. A link inside a pack is an error,
    /// because it could send a file of the server to every client.
    pub fn archive(&self, limits: &Limits) -> Result<Vec<u8>> {
        if self.packed {
            let bytes = read_bounded(&self.path, limits.packed)?;
            Archive::open(&self.path.display().to_string(), &bytes, limits)?;
            return Ok(bytes);
        }
        let mut builder = Builder::new(*limits);
        for (name, path) in files(&self.path, limits)? {
            let contents = read_bounded(&path, limits.unpacked)?;
            builder
                .add(&name, &contents)
                .map_err(|reason| Error::data(path.display().to_string(), reason))?;
        }
        Ok(builder.finish())
    }
}

impl Installed {
    /// The JSON files in the `folders` of the pack, by name, and what is wrong
    /// with the others.
    pub fn documents(
        &self,
        folders: &[&str],
        limits: &Limits,
    ) -> Result<(Vec<PackDocument>, Vec<Error>)> {
        let wanted = |name: &str| {
            name.ends_with(".json")
                && name
                    .split_once('/')
                    .is_some_and(|(folder, _)| folders.contains(&folder))
        };
        let mut documents: Vec<PackDocument> = Vec::new();
        let mut problems = Vec::new();
        let mut total = 0;
        let mut keep = |name: String, read: Result<Vec<u8>>| -> Result<()> {
            match read {
                Ok(contents) => {
                    total += contents.len();
                    if total > MAX_DOCUMENTS_BYTES {
                        let origin = self.path.display().to_string();
                        return Err(Error::data(origin, "its documents are too large together"));
                    }
                    documents.push((name, contents));
                }
                Err(problem) => problems.push(problem),
            }
            Ok(())
        };
        if self.packed {
            let bytes = read_bounded(&self.path, limits.packed)?;
            let archive = Archive::open(&self.path.display().to_string(), &bytes, limits)?;
            for entry in archive.entries().iter().filter(|entry| wanted(&entry.name)) {
                let read = archive.read(&entry.name, MAX_DOCUMENT_BYTES);
                keep(entry.name.clone(), read.map(Option::unwrap_or_default))?;
            }
        } else {
            for (name, path) in files(&self.path, limits)? {
                if wanted(&name) {
                    let read = read_bounded(&path, MAX_DOCUMENT_BYTES as u64);
                    keep(name, read)?;
                }
            }
        }
        documents.sort();
        Ok((documents, problems))
    }
}

/// Every file below `root`: its name in the pack and its path, by name.
fn files(root: &Path, limits: &Limits) -> Result<Vec<(String, PathBuf)>> {
    let mut found = Vec::new();
    let mut folders = vec![(String::new(), root.to_path_buf())];
    let mut seen = 0usize;
    while let Some((prefix, folder)) = folders.pop() {
        let entries = std::fs::read_dir(&folder).map_err(|source| Error::io(&folder, source))?;
        for entry in entries {
            let entry = entry.map_err(|source| Error::io(&folder, source))?;
            let path = entry.path();
            let refuse = |reason: &str| Error::data(path.display().to_string(), reason);
            seen += 1;
            if seen > limits.files {
                return Err(refuse("the pack has too many files"));
            }
            let name = entry.file_name();
            let name = name.to_str().ok_or_else(|| refuse("a name is not UTF-8"))?;
            if name.starts_with('.') {
                continue;
            }
            let name = checked_name(&format!("{prefix}{name}")).map_err(refuse)?;
            // Of the entry itself, not of what a link leads to.
            let kind = entry
                .file_type()
                .map_err(|source| Error::io(&path, source))?;
            if kind.is_dir() {
                folders.push((format!("{name}/"), path));
            } else if kind.is_file() {
                found.push((name, path));
            } else {
                return Err(refuse("a pack may have no links in it"));
            }
        }
    }
    found.sort();
    Ok(found)
}

/// One line of a world's list of packs.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Used {
    pub pack_id: PackId,
    pub version: Version,
    /// The folder of the subpack the world chose.
    #[serde(default)]
    pub subpack: Option<String>,
}

/// The packs a world uses (`world_resource_packs.json`,
/// `world_behavior_packs.json`), topmost first. Without the file: none.
pub fn used(list: &Path) -> Result<Vec<Used>> {
    let bytes = match read_bounded(list, MAX_LIST_BYTES as u64) {
        Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Vec::new());
        }
        read => read?,
    };
    let origin = list.display().to_string();
    serde_json::from_value(json::parse(&origin, &bytes)?)
        .map_err(|error| Error::data(origin, error.to_string()))
}

/// The installed pack `used` names. Of several, the first counts.
pub fn find<'a>(used: &Used, installed: &'a [Installed]) -> Result<&'a Installed, String> {
    let same_id = || {
        installed
            .iter()
            .filter(|pack| pack.manifest.id == used.pack_id)
    };
    if let Some(pack) = same_id().find(|pack| pack.manifest.version == used.version) {
        return Ok(pack);
    }
    let (id, version) = (&used.pack_id, &used.version);
    Err(match same_id().next() {
        Some(other) => format!(
            "the world uses pack {id} in version {version}, but {} is version {}",
            other.path.display(),
            other.manifest.version
        ),
        None => format!("the world uses pack {id} in version {version}, which is not installed"),
    })
}
