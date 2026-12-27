//! Reads the local inputs of a world's generators while the server still loads its registries.
//!
//! Which generators a world has is settled later, from its record. An input it turns out not to
//! need is dropped, and one nobody read ahead is read when it is asked for, so this changes when
//! an input is read but never what a world gets.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::{Builder, JoinHandle};

use unastar_bedrock_codegen::runtime::Unbound;
use unastar_noise::runtime::{Resources, resolve_inputs};
use unastar_packs::cache::Cache;

use super::bedrock::runtime::read_packs;
use crate::config::UnastarConfig;
use crate::registry::BlockRegistry;
use crate::world::WorldGenerator;

static PACKS: Reads<Unbound> = Reads::new();
static RESOURCES: Reads<Resources> = Reads::new();

/// Inputs of one kind by path, each read on a thread of its own.
struct Reads<T>(Mutex<Vec<(PathBuf, Read<T>)>>);

type Read<T> = JoinHandle<Result<T, String>>;

impl<T: Send + 'static> Reads<T> {
    const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    fn start(&self, path: &Path, read: impl FnOnce(&Path) -> Result<T, String> + Send + 'static) {
        let mut reads = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if reads.iter().any(|(started, _)| started == path) {
            return;
        }
        let input = path.to_owned();
        let thread = Builder::new().name("read-ahead".into());
        // Without a thread the input is read when it is asked for.
        if let Ok(thread) = thread.spawn(move || read(&input)) {
            reads.push((path.to_owned(), thread));
        }
    }

    /// Waits for the read of `path`, if one was started. Whoever asks again reads it anew, so a
    /// broken input can be repaired and tried again.
    fn take(&self, path: &Path) -> Option<Result<T, String>> {
        let mut reads = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let place = reads.iter().position(|(started, _)| started == path)?;
        let (_, thread) = reads.swap_remove(place);
        drop(reads);
        let read = thread.join();
        Some(read.unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
    }

    fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// While this lives, what was read ahead waits for the generators.
pub(crate) struct ReadAhead(());

impl ReadAhead {
    /// Starts reading what the configured generator asks for.
    pub(crate) fn start(config: &UnastarConfig, cache: Option<&Arc<Cache>>) -> Self {
        // Every server needs these, and they follow from no input. They must not ask for the
        // base data, which is not installed yet.
        let _ = Builder::new().name("tables".into()).spawn(|| {
            BlockRegistry::vanilla();
            unastar_data::commands::vanilla();
        });
        let generator = config.world.generator;
        let packs = generator.runtime_source();
        if let Some(source) = packs {
            PACKS.start(&PathBuf::from(source), read_packs);
        }
        let java = packs.is_some() || matches!(generator, WorldGenerator::RuntimeOverworld { .. });
        let inputs = resolve_inputs(
            config.java_data_dir.as_deref(),
            config.java_server_jar.as_deref(),
        );
        if let (true, 0, (_, Some(jar))) = (java, config.world.dimension, inputs) {
            let cache = cache.cloned();
            RESOURCES.start(&jar, move |jar| Resources::read(jar, cache.as_deref()));
        }
        Self(())
    }
}

impl Drop for ReadAhead {
    fn drop(&mut self) {
        PACKS.clear();
        RESOURCES.clear();
    }
}

/// The packs of the BDS install at `path`.
pub(super) fn packs(path: &Path) -> Result<Unbound, String> {
    PACKS.take(path).unwrap_or_else(|| read_packs(path))
}

/// The Overworld resources of a Java server JAR.
pub(super) fn resources(jar: &Path) -> Result<Resources, String> {
    RESOURCES
        .take(jar)
        .unwrap_or_else(|| Resources::read(jar, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_is_handed_over_once_with_its_error() {
        static READS: Reads<u32> = Reads::new();
        let (good, bad) = (Path::new("good"), Path::new("bad"));
        READS.start(good, |_| Ok(1));
        READS.start(good, |_| Ok(2));
        READS.start(bad, |path| Err(path.display().to_string()));
        assert_eq!(READS.take(good), Some(Ok(1)));
        assert_eq!(READS.take(bad), Some(Err("bad".into())));
        assert_eq!(READS.take(good), None);
        READS.start(good, |_| Ok(3));
        READS.clear();
        assert_eq!(READS.take(good), None);
    }
}
