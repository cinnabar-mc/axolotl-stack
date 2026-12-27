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

/// A thread that ends before whoever holds this does: a start that fails leaves nothing running.
#[derive(Default)]
pub(crate) struct Helper(Option<JoinHandle<()>>);

impl Helper {
    /// Does nothing when there can be no thread; every helper only works ahead.
    pub(crate) fn start(name: &str, work: impl FnOnce() + Send + 'static) -> Self {
        Self(Builder::new().name(name.into()).spawn(work).ok())
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        if let Some(thread) = self.0.take() {
            // Its panic was printed, and whoever needs the result meets the cause again.
            let _ = thread.join();
        }
    }
}

static PACKS: Reads<Unbound> = Reads::new();
static RESOURCES: Reads<Resources> = Reads::new();

/// Inputs of one kind by path, each read on a thread of its own.
struct Reads<T>(Mutex<Vec<(PathBuf, Read<T>)>>);

type Read<T> = JoinHandle<Result<T, String>>;

impl<T: Send + 'static> Reads<T> {
    const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    /// Starts to read `path`, unless another server of this process does. The path comes back to
    /// whoever has to [`Self::forget`] it.
    fn start(
        &self,
        path: &Path,
        read: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
    ) -> Option<PathBuf> {
        let mut reads = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if reads.iter().any(|(started, _)| started == path) {
            return None;
        }
        let input = path.to_owned();
        let thread = Builder::new().name("read-ahead".into());
        // Without a thread the input is read when it is asked for.
        let thread = thread.spawn(move || read(&input)).ok()?;
        reads.push((path.to_owned(), thread));
        Some(path.to_owned())
    }

    fn remove(&self, path: &Path) -> Option<Read<T>> {
        let mut reads = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let place = reads.iter().position(|(started, _)| started == path)?;
        Some(reads.swap_remove(place).1)
    }

    /// Waits for the read of `path`, if one was started. Whoever asks again reads it anew, so a
    /// broken input can be repaired and tried again.
    fn take(&self, path: &Path) -> Option<Result<T, String>> {
        let read = self.remove(path)?.join();
        Some(read.unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
    }

    /// Waits for a read nobody took, and drops what it read.
    fn forget(&self, path: &Path) {
        if let Some(thread) = self.remove(path) {
            let _ = thread.join();
        }
    }
}

/// While this lives, what was read ahead waits for the generators. No thread outlives it.
pub(crate) struct ReadAhead {
    packs: Option<PathBuf>,
    jar: Option<PathBuf>,
    _tables: Helper,
}

impl ReadAhead {
    /// Starts reading what the configured generator asks for.
    pub(crate) fn start(config: &UnastarConfig, cache: Option<&Arc<Cache>>) -> Self {
        // Every server needs these, and they follow from no input. They must not ask for the
        // base data, which is not installed yet.
        let tables = Helper::start("tables", || {
            BlockRegistry::vanilla();
            unastar_data::commands::vanilla();
        });
        let generator = config.world.generator;
        let source = generator.runtime_source();
        let packs = source.and_then(|source| PACKS.start(&PathBuf::from(source), read_packs));
        let java = source.is_some() || matches!(generator, WorldGenerator::RuntimeOverworld { .. });
        let inputs = resolve_inputs(
            config.java_data_dir.as_deref(),
            config.java_server_jar.as_deref(),
        );
        let jar = inputs.1.filter(|_| java && config.world.dimension == 0);
        let cache = cache.cloned();
        let jar = jar.and_then(|jar| {
            RESOURCES.start(&jar, move |jar| Resources::read(jar, cache.as_deref()))
        });
        Self {
            packs,
            jar,
            _tables: tables,
        }
    }
}

impl Drop for ReadAhead {
    fn drop(&mut self) {
        if let Some(path) = &self.packs {
            PACKS.forget(path);
        }
        if let Some(path) = &self.jar {
            RESOURCES.forget(path);
        }
    }
}

/// The packs of the BDS install at `path`.
pub(super) fn packs(path: &Path) -> Result<Unbound, String> {
    PACKS.take(path).unwrap_or_else(|| read_packs(path))
}

/// The Overworld resources of a Java server JAR.
pub(super) fn resources(jar: &Path, cache: Option<&Cache>) -> Result<Resources, String> {
    RESOURCES
        .take(jar)
        .unwrap_or_else(|| Resources::read(jar, cache))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_is_handed_over_once_with_its_error() {
        static READS: Reads<u32> = Reads::new();
        let (good, bad) = (Path::new("good"), Path::new("bad"));
        assert!(READS.start(good, |_| Ok(1)).is_some());
        assert!(READS.start(good, |_| Ok(2)).is_none(), "not its to forget");
        READS.start(bad, |path| Err(path.display().to_string()));
        assert_eq!(READS.take(good), Some(Ok(1)));
        assert_eq!(READS.take(bad), Some(Err("bad".into())));
        assert_eq!(READS.take(good), None);
        READS.start(good, |_| Ok(3));
        READS.forget(good);
        assert_eq!(READS.take(good), None);
    }

    /// A start that fails is often tried again, and must not add its threads to the next one's.
    #[test]
    fn no_thread_outlives_whoever_started_it() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::mpsc::channel;

        static READS: Reads<u32> = Reads::new();
        let ended = [(); 2].map(|()| Arc::new(AtomicBool::new(false)));
        let (go, wait) = channel::<()>();
        let (go_read, wait_read) = channel::<()>();
        let [helped, read] = ended.clone();
        let helper = Helper::start("helper", move || {
            wait.recv().unwrap();
            helped.store(true, Ordering::SeqCst);
        });
        let path = Path::new("input");
        READS.start(path, move |_| {
            wait_read.recv().unwrap();
            read.store(true, Ordering::SeqCst);
            Ok(0)
        });
        // They are still at work when they are dropped.
        let later = std::thread::spawn(move || {
            go.send(()).unwrap();
            go_read.send(()).unwrap();
        });
        drop(helper);
        assert!(ended[0].load(Ordering::SeqCst));
        READS.forget(path);
        assert!(ended[1].load(Ordering::SeqCst));
        later.join().unwrap();
        // Nor does a panic in one reach whoever drops it.
        drop(Helper::start("helper", || panic!("expected in this test")));
    }
}
