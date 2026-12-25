//! The packs a world lists, from the folders BDS 1.26.51 keeps packs in
//! (`unastar_packs::installed`, `docs/guides/packs.md`): the resource packs the
//! server offers to everybody who joins ([`Offer`]), and the behaviour packs it
//! lays over its own data ([`behaviour`], `crate::registry::addons`).
//!
//! They are read once, when the server starts. A pack that cannot be offered
//! is named in the log and left out; the others and the server go on.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use jolyne::proto::packs::{ResourcePack, ServerPacks};
use tracing::{info, warn};
use unastar_packs::installed::{self, Installed, Used};
use unastar_packs::zip::Limits;

use crate::command::exec::{ActivePack, ActivePacks};
use crate::config::ServerConfigFile;
use crate::registry::addons::{self, Addons};

/// The most packs a world offers, and the bytes of all of them together. A
/// client of ours takes 256 packs and 1 GiB.
const MAX_PACKS: usize = 64;
const MAX_TOTAL_BYTES: usize = 512 * 1024 * 1024;
/// How long a client may take for the packs, besides the transfer.
const PATIENCE: Duration = Duration::from_secs(300);
/// How many times slower than the chunks are sent a client may take them.
const SLOWEST: u32 = 6;

/// The game's version: a pack for a newer one is left out.
const GAME: [u32; 3] = [1, 26, 51];

/// The packs of a `kind` ("resource" or "behavior") that `world` lists,
/// topmost first, all that are installed, and what is wrong.
fn listed(root: &Path, world: &Path, kind: &str) -> (Vec<Used>, Vec<Installed>, Vec<String>) {
    let list = world.join(format!("world_{kind}_packs.json"));
    let used = match installed::used(&list) {
        Ok(used) => used,
        Err(error) => return (Vec::new(), Vec::new(), vec![error.to_string()]),
    };
    let (mut packs, mut left_out) = (Vec::new(), Vec::new());
    if used.is_empty() {
        return (used, packs, left_out);
    }
    // Of a pack that is there twice, the one nearest to the world counts.
    for folder in [
        world.join(format!("{kind}_packs")),
        root.join(format!("development_{kind}_packs")),
        root.join(format!("{kind}_packs")),
    ] {
        let (found, problems) = installed::scan(&folder, &Limits::default());
        packs.extend(found);
        left_out.extend(problems.iter().map(ToString::to_string));
    }
    (used, packs, left_out)
}

/// The installed pack `used` names, if it has a module of `module` and is for
/// this game.
fn usable<'a>(used: &Used, packs: &'a [Installed], module: &str) -> Result<&'a Installed, String> {
    let found = installed::find(used, packs)?;
    let refuse = |reason: String| format!("{}: {reason}", found.path.display());
    if !found.manifest.has_module(module) {
        return Err(refuse(format!("has no module of type {module:?}")));
    }
    if let Some(version) = &found.manifest.min_engine_version
        && version.numbers() > GAME
    {
        return Err(refuse(format!("is for game version {version} and later")));
    }
    Ok(found)
}

/// The data of the behaviour packs `world` lists, and what was left out.
pub(super) fn behaviour(root: &Path, world: &Path) -> (Addons, Vec<String>) {
    let (used, installed, mut left_out) = listed(root, world, "behavior");
    let mut packs: Vec<addons::Pack> = Vec::new();
    for used in &used {
        let read = usable(used, &installed, "data").and_then(|found| {
            let path = found.path.display().to_string();
            if packs.iter().any(|pack| pack.path == path) {
                return Err(format!("{path}: the world lists this pack twice"));
            }
            if packs.len() == MAX_PACKS {
                return Err(format!("{path}: more than {MAX_PACKS} packs"));
            }
            let (documents, problems) = found
                .documents(&addons::FOLDERS, &Limits::default())
                .map_err(|error| error.to_string())?;
            if found.manifest.has_module("script") {
                warn!("{path}: scripts are not supported, the rest of the pack is used");
            }
            info!(%path, documents = documents.len(), "Behaviour pack");
            Ok((addons::Pack { path, documents }, problems))
        });
        match read {
            Ok((pack, problems)) => {
                packs.push(pack);
                left_out.extend(problems.iter().map(ToString::to_string));
            }
            Err(reason) => left_out.push(reason),
        }
    }
    (Addons::read(packs), left_out)
}

/// What the world offers, topmost first.
#[derive(Default)]
pub(super) struct Offer {
    pub packs: Vec<Arc<ResourcePack>>,
    pub active: ActivePacks,
}

impl Offer {
    /// Reads the packs `world` lists, from its own folder and those of the
    /// server at `root`. What was left out is in the second part, one line each.
    pub(super) fn read(root: &Path, world: &Path) -> (Self, Vec<String>) {
        let mut offer = Self::default();
        let (used, packs, mut left_out) = listed(root, world, "resource");
        for used in &used {
            if let Err(reason) = offer.add(used, &packs, &Limits::default()) {
                left_out.push(reason);
            }
        }
        (offer, left_out)
    }

    fn add(&mut self, used: &Used, packs: &[Installed], limits: &Limits) -> Result<(), String> {
        let found = usable(used, packs, "resources")?;
        let manifest = &found.manifest;
        let refuse = |reason: &str| format!("{}: {reason}", found.path.display());
        let uuid = uuid::Uuid::parse_str(manifest.id.as_str())
            .map_err(|error| refuse(&error.to_string()))?;
        if self.packs.iter().any(|pack| pack.uuid == uuid) {
            return Err(refuse("the world lists this pack twice"));
        }
        if self.packs.len() == MAX_PACKS {
            return Err(refuse(&format!("more than {MAX_PACKS} packs")));
        }
        let sub_pack = used.subpack.clone().unwrap_or_default();
        if !sub_pack.is_empty() && !manifest.subpacks.contains(&sub_pack) {
            return Err(refuse(&format!("has no subpack {sub_pack:?}")));
        }
        let archive = found.archive(limits).map_err(|error| error.to_string())?;
        if self.bytes() + archive.len() > MAX_TOTAL_BYTES {
            return Err(refuse("the packs of the world are too large together"));
        }
        let mut pack = ResourcePack::new(uuid, manifest.version.as_str(), archive.into())
            .map_err(|error| refuse(&error.to_string()))?;
        pack.sub_pack_name = sub_pack;
        pack.is_addon = manifest.is_addon;
        pack.ray_tracing = manifest.ray_traced;
        info!(
            path = %found.path.display(),
            version = %manifest.version,
            bytes = pack.content().len(),
            "Resource pack"
        );
        self.packs.push(Arc::new(pack));
        self.active.client.push(ActivePack {
            name: manifest.name.clone(),
            uuid: manifest.id.to_string(),
            version: manifest.version.to_string(),
        });
        Ok(())
    }

    fn bytes(&self) -> usize {
        self.packs.iter().map(|pack| pack.content().len()).sum()
    }
}

/// Says in the log what is not offered, and why.
pub(super) fn log_left_out(left_out: &[String]) {
    for reason in left_out {
        warn!("Pack left out: {reason}");
    }
}

/// The offer as the listener makes it, and how long a client may take for it.
pub(super) fn listener_packs(
    packs: Vec<Arc<ResourcePack>>,
    config: &ServerConfigFile,
) -> (ServerPacks, Duration) {
    let packs = ServerPacks {
        packs,
        required: config.require_resource_packs,
        force_disable_vibrant_visuals: config.disable_client_vibrant_visuals,
        ..ServerPacks::default()
    };
    // Six times what the chunks need at the pace they are sent at, 5 Mbit/s: a
    // client that takes 1 Mbit/s has them in time.
    let size = packs.chunk_size.max(1) as usize;
    let chunks: usize = packs
        .packs
        .iter()
        .map(|pack| pack.content().len().div_ceil(size))
        .sum();
    let transfer = packs.chunk_interval * SLOWEST * u32::try_from(chunks).unwrap_or(u32::MAX);
    (packs, PATIENCE + transfer)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use unastar_packs::zip::{Archive, Builder};

    use super::*;

    const IDS: [&str; 3] = [
        "11111111-1111-4111-8111-111111111111",
        "22222222-2222-4222-8222-222222222222",
        "33333333-3333-4333-8333-333333333333",
    ];

    /// A server's folder with a world.
    struct Server {
        _directory: tempfile::TempDir,
        root: PathBuf,
        world: PathBuf,
    }

    fn manifest(id: &str, version: &str, module: &str) -> String {
        format!(
            r#"{{"format_version": 2,
                "header": {{"uuid": "{id}", "name": "Pack {version}", "version": {version}}},
                "modules": [{{"type": "{module}"}}],
                "subpacks": [{{"folder_name": "low"}}]}}"#
        )
    }

    impl Server {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let root = directory.path().to_path_buf();
            let world = root.join("worlds").join("w");
            fs::create_dir_all(&world).unwrap();
            Self {
                _directory: directory,
                root,
                world,
            }
        }

        fn write(&self, path: &str, contents: impl AsRef<[u8]>) {
            let path = self.root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }

        fn uses(&self, list: &str) {
            self.write("worlds/w/world_resource_packs.json", list);
        }

        fn read(&self) -> (Offer, Vec<String>) {
            Offer::read(&self.root, &self.world)
        }
    }

    fn packed(manifest: &str) -> Vec<u8> {
        let mut builder = Builder::default();
        builder.add("manifest.json", manifest.as_bytes()).unwrap();
        builder.finish()
    }

    fn ids(offer: &Offer) -> Vec<String> {
        offer.packs.iter().map(|p| p.uuid.to_string()).collect()
    }

    #[test]
    fn folders_and_archives_are_offered_in_the_worlds_order() {
        let server = Server::new();
        let manifests = IDS.map(|id| manifest(id, "[1, 0, 0]", "resources"));
        server.write("resource_packs/a/manifest.json", &manifests[0]);
        server.write("resource_packs/a/textures/b.png", [5u8; 900]);
        server.write("resource_packs/a/.git/config", "secret");
        server.write("resource_packs/b.mcpack", packed(&manifests[1]));
        server.write("resource_packs/read-me.txt", "no pack");
        server.write("development_resource_packs/c.zip", packed(&manifests[2]));
        assert!(server.read().0.packs.is_empty(), "no list, no packs");

        server.uses(&format!(
            r#"[{{"pack_id": "{}", "version": [1, 0, 0], "subpack": "low"}},
                {{"pack_id": "{}", "version": "1.0.0"}},
                {{"pack_id": "{}", "version": [1, 0, 0]}}]"#,
            IDS[2], IDS[0], IDS[1]
        ));
        let (offer, left_out) = server.read();
        assert_eq!(left_out, Vec::<String>::new());
        assert_eq!(ids(&offer), [IDS[2], IDS[0], IDS[1]]);
        assert_eq!(offer.packs[0].sub_pack_name, "low");
        assert_eq!(offer.active.client.len(), 3);
        // The folder became an archive a client can open, without what is hidden.
        let archive = Archive::open("a", offer.packs[1].content(), &Limits::default()).unwrap();
        let names: Vec<&str> = archive.entries().iter().map(|e| &*e.name).collect();
        assert_eq!(names, ["manifest.json", "textures/b.png"]);
        let texture = archive.read("textures/b.png", 900).unwrap().unwrap();
        assert_eq!(texture, [5u8; 900]);
        // The same bytes at every start: its hash is the same.
        assert_eq!(server.read().0.packs[1].sha256(), offer.packs[1].sha256());
    }

    #[test]
    fn what_cannot_be_read_is_named_and_the_rest_is_offered() {
        let server = Server::new();
        let good = manifest(IDS[0], "[1, 0, 0]", "resources");
        server.write("resource_packs/good/manifest.json", &good);
        server.write("resource_packs/broken/manifest.json", "{ nope");
        server.write("resource_packs/broken.mcpack", "not an archive");
        server.write("resource_packs/empty/textures/a.png", "");
        let behaviour = manifest(IDS[1], "[1, 0, 0]", "data");
        server.write("resource_packs/data/manifest.json", behaviour);
        let newer = manifest(IDS[2], "[2, 0, 0]", "resources");
        server.write("resource_packs/newer/manifest.json", newer);
        let missing = "44444444-4444-4444-8444-444444444444";
        let used: Vec<String> = [IDS[0], IDS[1], IDS[2], missing, IDS[0]]
            .iter()
            .map(|id| format!(r#"{{"pack_id": "{id}", "version": [1, 0, 0]}}"#))
            .collect();
        server.uses(&format!("[{}]", used.join(",")));

        let (offer, left_out) = server.read();
        assert_eq!(ids(&offer), [IDS[0]]);
        for (name, reason) in [
            ("broken", "invalid JSON"),
            ("broken.mcpack", "not a zip archive"),
            ("empty", "manifest.json"),
            ("data", "no module"),
            ("newer", "is version 2.0.0"),
            (missing, "not installed"),
            ("good", "twice"),
        ] {
            assert!(
                left_out
                    .iter()
                    .any(|line| line.contains(name) && line.contains(reason)),
                "{name}: {left_out:?}"
            );
        }
        assert_eq!(left_out.len(), 7, "{left_out:?}");

        server.uses("[{}]");
        let (offer, left_out) = server.read();
        assert!(offer.packs.is_empty());
        assert!(left_out[0].contains("world_resource_packs.json"));
    }

    #[test]
    fn behaviour_packs_are_read_in_the_worlds_order() {
        let server = Server::new();
        let trade = |cost: u32| {
            format!(
                r#"{{"tiers": [{{"trades": [{{"wants": [{{"item": "minecraft:emerald", "quantity": {cost}}}],
                    "gives": [{{"item": "minecraft:apple"}}]}}]}}]}}"#
            )
        };
        server.write(
            "behavior_packs/a/manifest.json",
            manifest(IDS[0], "[1, 0, 0]", "data"),
        );
        server.write("behavior_packs/a/trading/x.json", trade(1));
        server.write("behavior_packs/a/scripts/main.js", "no JSON");
        server.write("behavior_packs/a/entities/broken.json", "{");
        let newer = manifest(IDS[1], "[1, 0, 0]", "data").replacen(
            "\"uuid\"",
            "\"min_engine_version\": [1, 27, 0], \"uuid\"",
            1,
        );
        server.write("behavior_packs/newer/manifest.json", newer);
        let mut other = Builder::default();
        let third = manifest(IDS[2], "[1, 0, 0]", "data");
        other.add("manifest.json", third.as_bytes()).unwrap();
        other.add("trading/x.json", trade(2).as_bytes()).unwrap();
        server.write("development_behavior_packs/b.mcpack", other.finish());
        let used: Vec<String> = [IDS[2], IDS[1], IDS[0]]
            .iter()
            .map(|id| format!(r#"{{"pack_id": "{id}", "version": [1, 0, 0]}}"#))
            .collect();
        server.write(
            "worlds/w/world_behavior_packs.json",
            format!("[{}]", used.join(",")),
        );
        let (mut addons, left_out) = behaviour(&server.root, &server.world);
        assert_eq!(left_out.len(), 1, "{left_out:?}");
        assert!(left_out[0].contains("newer") && left_out[0].contains("1.27.0"));
        assert_eq!(addons.problems().len(), 1, "{:?}", addons.problems());
        assert!(addons.problems()[0].contains("broken.json"));
        // The first of the list is on top.
        let expected = serde_json::from_str(&trade(2)).unwrap();
        let expected = unastar_rules::trade::decode_table("trading/x.json", &expected).unwrap();
        assert_eq!(addons.tables().trades["trading/x.json"], expected);
    }

    /// A pack somebody unpacked with a link in it does not send the file the
    /// link leads to.
    #[cfg(unix)]
    #[test]
    fn a_link_in_a_pack_leaves_the_pack_out() {
        let server = Server::new();
        let good = manifest(IDS[0], "[1, 0, 0]", "resources");
        server.write("resource_packs/a/manifest.json", good);
        server.write("permissions.json", "secret");
        std::os::unix::fs::symlink(
            server.root.join("permissions.json"),
            server.root.join("resource_packs/a/texture.json"),
        )
        .unwrap();
        server.uses(&format!(
            r#"[{{"pack_id": "{}", "version": [1, 0, 0]}}]"#,
            IDS[0]
        ));
        let (offer, left_out) = server.read();
        assert!(offer.packs.is_empty());
        assert!(left_out[0].contains("links"), "{left_out:?}");
    }

    #[test]
    fn the_worlds_own_copy_of_a_pack_counts() {
        let server = Server::new();
        let of = |module| manifest(IDS[0], "[1, 0, 0]", module);
        server.write("resource_packs/a/manifest.json", of("resources"));
        server.write("resource_packs/a/extra.json", "{}");
        server.write("worlds/w/resource_packs/a/manifest.json", of("resources"));
        server.uses(&format!(
            r#"[{{"pack_id": "{}", "version": [1, 0, 0]}}]"#,
            IDS[0]
        ));
        let (offer, _) = server.read();
        let archive = Archive::open("a", offer.packs[0].content(), &Limits::default()).unwrap();
        assert_eq!(archive.entries().len(), 1);
    }

    #[test]
    fn large_packs_get_the_time_their_chunks_need() {
        let config = ServerConfigFile {
            require_resource_packs: true,
            disable_client_vibrant_visuals: true,
            ..ServerConfigFile::default()
        };
        let (none, patience) = listener_packs(Vec::new(), &config);
        assert!(none.required && none.force_disable_vibrant_visuals);
        assert_eq!(patience, PATIENCE);
        let large = vec![1u8; 10 * none.chunk_size as usize + 1];
        let pack = ResourcePack::new(uuid::Uuid::nil(), "1.0.0", large.into()).unwrap();
        let (packs, patience) = listener_packs(vec![Arc::new(pack)], &config);
        assert_eq!(patience, PATIENCE + packs.chunk_interval * 66);
    }
}
