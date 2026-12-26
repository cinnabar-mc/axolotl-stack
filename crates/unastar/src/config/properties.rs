//! BDS's `server.properties`, for an owner who comes from BDS.
//!
//! The file is read when it lies in the working directory. Each of its keys
//! sets the key of `unastar.toml` with the same meaning ([`KEYS`]), unless
//! `unastar.toml` sets that itself: ours wins. A `unastar.toml` that is
//! written on the first start leaves out what `server.properties` says
//! ([`Properties::yield_to`]). What is taken and whatever has no effect here is
//! named in the log, once per start.
//!
//! The keys and their values are those of the files BDS 1.26.51 and 1.26.71 ship.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};

use tokio_nethernet::UdpPorts;
use toml_edit::{DocumentMut, Item, Value};
use tracing::{info, warn};

use super::{ConfigError, ServerConfigFile};
use crate::world::ecs::generation_worker::generation_threads;

/// The most `server.properties` may be. The one BDS ships has 13 KB.
const MAX_BYTES: u64 = 1024 * 1024;
/// The names a list in the log has at most, and the bytes of each.
const MAX_NAMED: usize = 100;
const MAX_NAME_BYTES: usize = 80;

/// What a value of `server.properties` means.
enum Taken {
    /// This, in `unastar.toml`.
    Value(Value),
    /// What `unastar.toml` has by default.
    Default,
    /// Something this server does not do, and why.
    Refused(&'static str),
}

/// Reads a value, or says what it may be.
type Read = fn(&str) -> Result<Taken, &'static str>;

/// What a key of `server.properties` means here.
enum Meaning {
    /// The key `.1` of the table `.0` of `unastar.toml`.
    Sets(&'static str, &'static str, Read),
    /// The port of `.0` of the table `server`, an address.
    Port(&'static str),
    /// The address of `.0` of the table `server`, without its port.
    Host(&'static str),
    /// The seed of a new world.
    Seed,
    /// The server always does what this value says; another one has no effect.
    Always(&'static str),
    /// Nothing.
    Nothing,
}

use Meaning::{Always, Host, Nothing, Port, Seed, Sets};

/// Who may come in, and with which rights: losing one of these is not told in
/// passing.
const GUARDS: [&str; 6] = [
    "online-mode",
    "allow-list",
    "allow-player-joining",
    "allow-cheats",
    "chat-restriction",
    "default-player-permission-level",
];

/// Every key of the `server.properties` of BDS 1.26.51, in its order, then those that came
/// with 1.26.71. That one has no `transport` and no `server-portv6` any more.
const KEYS: &[(&str, Meaning)] = &[
    ("server-name", Sets("server", "motd", text)),
    ("gamemode", Sets("server", "default_gamemode", game_mode)),
    ("force-gamemode", Sets("server", "force_gamemode", boolean)),
    ("difficulty", Sets("server", "difficulty", difficulty)),
    ("allow-cheats", Sets("server", "allow_cheats", boolean)),
    ("max-players", Sets("server", "max_players", max_players)),
    ("online-mode", Sets("server", "online_mode", boolean)),
    ("allow-list", Sets("server", "allow_list", boolean)),
    ("server-port", Port("bind_address")),
    ("server-portv6", Port("bind_address_v6")),
    ("server-ip", Host("bind_address")),
    ("server-udp-ports", Sets("server", "udp_ports", udp_ports)),
    ("transport", Sets("server", "transport", transport)),
    (
        "enable-lan-visibility",
        Sets("server", "lan_visibility", boolean),
    ),
    (
        "view-distance",
        Sets("server", "max_chunk_radius", view_distance),
    ),
    (
        "tick-distance",
        Sets("server", "tick_distance", tick_distance),
    ),
    (
        "player-idle-timeout",
        Sets("server", "player_idle_timeout", minutes),
    ),
    (
        "allow-player-joining",
        Sets("server", "allow_player_joining", boolean),
    ),
    (
        "max-threads",
        Sets("world", "generation_threads", max_threads),
    ),
    ("level-name", Sets("server", "level_name", level_name)),
    ("level-seed", Seed),
    (
        "default-player-permission-level",
        Sets("server", "default_player_permission_level", permission),
    ),
    (
        "texturepack-required",
        Sets("server", "require_resource_packs", boolean),
    ),
    ("content-log-file-enabled", Always("false")),
    ("content-log-console-output-enabled", Always("true")),
    ("content-log-level", Nothing),
    (
        "compression-threshold",
        Sets("server", "compression_threshold", threshold),
    ),
    (
        "compression-algorithm",
        Sets("server", "compression_algorithm", algorithm),
    ),
    ("server-authoritative-movement-strict", Always("false")),
    ("server-authoritative-dismount-strict", Always("false")),
    (
        "server-authoritative-entity-interactions-strict",
        Always("false"),
    ),
    ("player-position-acceptance-threshold", Nothing),
    ("player-movement-action-direction-threshold", Nothing),
    (
        "server-authoritative-block-breaking-pick-range-scalar",
        Nothing,
    ),
    (
        "chat-restriction",
        Sets("server", "chat_restriction", chat_restriction),
    ),
    (
        "disable-player-interaction",
        Sets("server", "disable_player_interaction", boolean),
    ),
    // A client would make the terrain of BDS around ours.
    ("client-side-chunk-generation-enabled", Always("false")),
    (
        "block-network-ids-are-hashes",
        Sets("server", "block_network_ids", network_ids),
    ),
    (
        "disable-persona",
        Sets("server", "disable_persona", boolean),
    ),
    (
        "disable-custom-skins",
        Sets("server", "disable_custom_skins", boolean),
    ),
    ("server-build-radius-ratio", Nothing),
    ("allow-outbound-script-debugging", Always("false")),
    ("allow-inbound-script-debugging", Always("false")),
    ("force-inbound-debug-port", Nothing),
    ("script-debugger-listen-address", Nothing),
    ("script-debugger-auto-attach", Always("disabled")),
    ("script-debugger-auto-attach-connect-address", Nothing),
    ("script-debugger-auto-attach-timeout", Nothing),
    ("script-debugger-passcode", Nothing),
    ("script-watchdog-enable", Nothing),
    ("script-watchdog-enable-exception-handling", Nothing),
    ("script-watchdog-enable-shutdown", Nothing),
    ("script-watchdog-hang-exception", Nothing),
    ("script-watchdog-hang-threshold", Nothing),
    ("script-watchdog-spike-threshold", Nothing),
    ("script-watchdog-slow-threshold", Nothing),
    ("script-watchdog-memory-warning", Nothing),
    ("script-watchdog-memory-limit", Nothing),
    ("diagnostics-capture-auto-start", Always("false")),
    ("diagnostics-capture-max-files", Nothing),
    ("diagnostics-capture-max-file-size", Nothing),
    (
        "disable-client-vibrant-visuals",
        Sets("server", "disable_client_vibrant_visuals", boolean),
    ),
    ("sentry-rate-limit-window", Nothing),
    ("sentry-max-events-per-window", Nothing),
    ("enable-profiler", Nothing),
    ("enable-editor-network-metrics", Nothing),
    ("convert-world-to-editor-project", Always("false")),
    (
        "server-public-ip",
        Sets("server", "public_address", public_address),
    ),
    ("persistent-ticking-area-max-count", Always("10")),
    ("persistent-ticking-area-max-chunks", Always("100")),
    ("transient-ticking-area-max-chunks", Nothing),
    ("server-performance-warning-threshold-ms", Nothing),
    ("server-performance-warning-cooldown-minutes", Nothing),
    (
        "server-authoritative-entity-attack-range-validation",
        Always("disabled"),
    ),
    (
        "server-authoritative-entity-attack-request-validation",
        Always("disabled"),
    ),
    (
        "server-authoritative-entity-attack-range-tolerance",
        Nothing,
    ),
];

fn value(value: impl Into<Value>) -> Result<Taken, &'static str> {
    Ok(Taken::Value(value.into()))
}

/// One of `names`, written `.1` in `unastar.toml`.
fn one_of(
    text: &str,
    names: &[(&str, &str)],
    expected: &'static str,
) -> Result<Taken, &'static str> {
    let ours = names.iter().find(|(name, _)| *name == text);
    ours.map_or(Err(expected), |(_, ours)| value(*ours))
}

/// A whole number from `least` to `most`.
fn number(text: &str, least: i64, most: i64, expected: &'static str) -> Result<i64, &'static str> {
    let number = text.parse::<i64>().map_err(|_| expected)?;
    (least..=most)
        .contains(&number)
        .then_some(number)
        .ok_or(expected)
}

fn text(text: &str) -> Result<Taken, &'static str> {
    // It is one field of many between semicolons in the server list.
    if text.contains(';') {
        return Err("a text without a semicolon");
    }
    value(text)
}

fn boolean(text: &str) -> Result<Taken, &'static str> {
    match text {
        "true" => value(true),
        "false" => value(false),
        _ => Err("\"true\" or \"false\""),
    }
}

fn transport(text: &str) -> Result<Taken, &'static str> {
    let names = ["raknet", "nethernet"].map(|name| (name, name));
    one_of(text, &names, "\"raknet\" or \"nethernet\"")
}

fn game_mode(text: &str) -> Result<Taken, &'static str> {
    let names = ["survival", "creative", "adventure"].map(|name| (name, name));
    one_of(text, &names, "\"survival\", \"creative\" or \"adventure\"")
}

fn difficulty(text: &str) -> Result<Taken, &'static str> {
    let names = ["peaceful", "easy", "normal", "hard"].map(|name| (name, name));
    one_of(
        text,
        &names,
        "\"peaceful\", \"easy\", \"normal\" or \"hard\"",
    )
}

fn max_players(text: &str) -> Result<Taken, &'static str> {
    value(number(text, 1, u32::MAX.into(), "a positive whole number")?)
}

/// The address of `ours` by default. A `server.properties` that says nothing about it does
/// not open the server to other machines, as BDS would.
fn default_address(ours: &str) -> String {
    let defaults = ServerConfigFile::default();
    match ours {
        "bind_address_v6" => defaults.bind_address_v6,
        _ => defaults.bind_address,
    }
}

/// The host and the port of an address.
fn parts(address: &str) -> (&str, &str) {
    address.rsplit_once(':').unwrap_or((address, ""))
}

/// `address` with what `meaning`, a port or a host, takes from `text`.
fn with(meaning: &Meaning, address: &str, text: &str) -> Result<String, &'static str> {
    let (host, port) = parts(address);
    if let Host(_) = meaning {
        // Empty is every address, and the IPv4 one takes IPv6 players as well.
        let ip = match text {
            "" => Ipv4Addr::UNSPECIFIED.into(),
            text => super::raw_ip(text).map_err(|_| "an address without a port, or empty")?,
        };
        let port = port.parse().unwrap_or_default();
        return Ok(SocketAddr::new(ip, port).to_string());
    }
    let port = number(text, 1, u16::MAX.into(), "a whole number from 1 to 65535")?;
    Ok(format!("{host}:{port}"))
}

/// Whether two addresses have the same port, or the same host.
fn agree(meaning: &Meaning, ours: &str, theirs: &str) -> bool {
    let of = |address| match meaning {
        Host(_) => parts(address).0.to_owned(),
        _ => parts(address).1.to_owned(),
    };
    of(ours) == of(theirs)
}

fn udp_ports(text: &str) -> Result<Taken, &'static str> {
    if text.is_empty() {
        return Ok(Taken::Default);
    }
    text.parse::<UdpPorts>()?;
    value(text)
}

fn public_address(text: &str) -> Result<Taken, &'static str> {
    if text.is_empty() {
        return Ok(Taken::Default);
    }
    super::raw_ip(text)?;
    value(text)
}

fn view_distance(text: &str) -> Result<Taken, &'static str> {
    value(number(text, 5, i32::MAX.into(), "a whole number from 5")?)
}

fn tick_distance(text: &str) -> Result<Taken, &'static str> {
    value(number(text, 4, 12, "a whole number from 4 to 12")?)
}

fn minutes(text: &str) -> Result<Taken, &'static str> {
    value(number(text, 0, u32::MAX.into(), "a whole number from 0")?)
}

/// The most threads the server may use. Only those that make terrain are ours
/// to count; they take no more than they would without the setting.
fn max_threads(text: &str) -> Result<Taken, &'static str> {
    match number(text, 0, i64::MAX, "a whole number from 0")? {
        0 => Ok(Taken::Default),
        most => value(most.min(generation_threads(0) as i64)),
    }
}

fn level_name(text: &str) -> Result<Taken, &'static str> {
    super::check_level_name(text)?;
    value(text)
}

fn permission(text: &str) -> Result<Taken, &'static str> {
    if text == "operator" {
        return Ok(Taken::Refused(
            "everybody who joins would be an operator; they join as members",
        ));
    }
    let names = ["visitor", "member"].map(|name| (name, name));
    one_of(text, &names, "\"visitor\" or \"member\"")
}

fn threshold(text: &str) -> Result<Taken, &'static str> {
    value(number(
        text,
        0,
        u16::MAX.into(),
        "a whole number from 0 to 65535",
    )?)
}

fn algorithm(text: &str) -> Result<Taken, &'static str> {
    let names = ["zlib", "snappy"].map(|name| (name, name));
    one_of(text, &names, "\"zlib\" or \"snappy\"")
}

fn chat_restriction(text: &str) -> Result<Taken, &'static str> {
    let names = [
        ("None", "none"),
        ("Dropped", "dropped"),
        ("Disabled", "disabled"),
    ];
    one_of(text, &names, "\"None\", \"Dropped\" or \"Disabled\"")
}

fn network_ids(text: &str) -> Result<Taken, &'static str> {
    let names = [("true", "hashed"), ("false", "sequential")];
    one_of(text, &names, "\"true\" or \"false\"")
}

/// The seed `level-seed` gives a new world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelSeed {
    Given(i64),
    /// An empty one: every new world draws its own.
    Drawn,
}

impl LevelSeed {
    /// A number is itself. Which number BDS makes of a text is not measured:
    /// this is what Java Edition does (its hash of the UTF-16 text).
    fn read(text: &str) -> Self {
        if text.is_empty() {
            return Self::Drawn;
        }
        Self::Given(text.parse().unwrap_or_else(|_| {
            let hash = |hash: i32, unit: u16| hash.wrapping_mul(31).wrapping_add(i32::from(unit));
            text.encode_utf16().fold(0i32, hash).into()
        }))
    }
}

/// What `server.properties` says.
#[derive(Debug)]
pub(super) struct Properties {
    path: PathBuf,
    /// Each key once, with its last value.
    entries: Vec<(String, String)>,
}

/// What became of it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Report {
    /// What `unastar.toml` did not say: the key there and here, and its value.
    pub taken: Vec<(String, String, String)>,
    pub seed: Option<LevelSeed>,
    /// `unastar.toml` says something else: the key there and here.
    pub overruled: Vec<(String, String)>,
    /// Keys whose value changes nothing.
    pub without_effect: Vec<String>,
    /// Keys BDS does not have.
    pub unknown: Vec<String>,
    pub refused: Vec<(String, &'static str)>,
}

impl Properties {
    /// The file at `path`, `None` when there is none.
    #[allow(clippy::result_large_err)]
    pub(super) fn read(path: &Path) -> Result<Option<Self>, ConfigError> {
        use std::io::{Error, ErrorKind, Read as _};
        let read = std::fs::File::open(path).and_then(|file| {
            let mut contents = Vec::new();
            file.take(MAX_BYTES + 1).read_to_end(&mut contents)?;
            if contents.len() as u64 > MAX_BYTES {
                return Err(Error::new(ErrorKind::InvalidData, "larger than 1 MiB"));
            }
            String::from_utf8(contents).map_err(|error| Error::new(ErrorKind::InvalidData, error))
        });
        match read {
            Ok(contents) => Ok(Some(Self::parse(path, &contents))),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(source) => Err(ConfigError::Read {
                path: path.to_path_buf(),
                source,
            }),
        }
    }

    fn parse(path: &Path, contents: &str) -> Self {
        let mut entries: Vec<(String, String)> = Vec::new();
        let contents = contents.strip_prefix('\u{feff}').unwrap_or(contents);
        for line in contents.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once('=').unwrap_or((line, ""));
            let (key, value) = (key.trim().to_owned(), value.trim().to_owned());
            entries.push((key, value));
        }
        // The last line of a key counts.
        let mut seen = std::collections::HashSet::new();
        entries.reverse();
        entries.retain(|(key, _)| seen.insert(key.clone()));
        entries.reverse();
        Self {
            path: path.to_path_buf(),
            entries,
        }
    }

    /// Each entry and what its key means, `None` for one BDS does not have.
    fn meanings(&self) -> impl Iterator<Item = (&str, &str, Option<&'static Meaning>)> {
        self.entries.iter().map(|(key, value)| {
            let known = KEYS.iter().find(|(name, _)| name == key);
            (&**key, &**value, known.map(|(_, meaning)| meaning))
        })
    }

    #[allow(clippy::result_large_err)]
    fn take<T>(
        &self,
        key: &str,
        value: &str,
        read: impl FnOnce(&str) -> Result<T, &'static str>,
    ) -> Result<T, ConfigError> {
        read(value).map_err(|expected| ConfigError::Property {
            path: self.path.clone(),
            key: key.to_owned(),
            value: named(value),
            expected,
        })
    }

    /// Sets in `config` what it does not set itself.
    #[allow(clippy::result_large_err)]
    pub(super) fn apply(&self, config: &mut DocumentMut) -> Result<Report, ConfigError> {
        let mut report = Report::default();
        // `server-ip` and `server-port` make one address together.
        let mut made = Vec::new();
        for (key, value, meaning) in self.meanings() {
            match meaning {
                Some(meaning @ (Port(ours) | Host(ours))) => {
                    let server = config.entry("server").or_insert(toml_edit::table());
                    let Some(server) = server.as_table_like_mut() else {
                        continue;
                    };
                    let set = server.get(ours).and_then(Item::as_str);
                    let owner = server.contains_key(ours) && !made.contains(ours);
                    let before = set.map_or_else(|| default_address(ours), str::to_owned);
                    let address = self.take(key, value, |text| with(meaning, &before, text))?;
                    if !owner {
                        made.push(*ours);
                    }
                    let ours = (*ours).to_owned();
                    if !owner {
                        server.insert(&ours, Item::Value(address.clone().into()));
                        report.taken.push((key.to_owned(), ours, address));
                    } else if !agree(meaning, &before, &address) {
                        report.overruled.push((key.to_owned(), ours));
                    }
                }
                Some(Sets(table, ours, read)) => match self.take(key, value, *read)? {
                    Taken::Value(value) => {
                        let table = config.entry(table).or_insert(toml_edit::table());
                        // Something else than a table is refused when the config is read.
                        let Some(table) = table.as_table_like_mut() else {
                            continue;
                        };
                        match table.get(ours) {
                            None => {
                                let shown = named(&value.to_string());
                                table.insert(ours, Item::Value(value));
                                let ours = (*ours).to_owned();
                                report.taken.push((key.to_owned(), ours, shown));
                            }
                            Some(set) if !same(set, &value) => {
                                report.overruled.push((key.to_owned(), (*ours).to_owned()));
                            }
                            Some(_) => {}
                        }
                    }
                    Taken::Default => {}
                    Taken::Refused(why) => report.refused.push((key.to_owned(), why)),
                },
                Some(Seed) => {
                    let set = config
                        .get("world")
                        .and_then(|world| world.get("generator"))
                        .and_then(|generator| generator.get("seed"));
                    let seed = LevelSeed::read(value);
                    match set {
                        None => report.seed = Some(seed),
                        Some(set) if set.as_integer().map(LevelSeed::Given) != Some(seed) => {
                            let ours = "world.generator.seed".to_owned();
                            report.overruled.push((key.to_owned(), ours));
                        }
                        Some(_) => {}
                    }
                }
                Some(Always(only)) if value.is_empty() || value.eq_ignore_ascii_case(only) => {}
                Some(Always(_) | Nothing) => report.without_effect.push(named(key)),
                None => report.unknown.push(named(key)),
            }
        }
        Ok(report)
    }

    /// `template`, a new `unastar.toml`, with what these properties set turned
    /// into comments, so that they count.
    #[allow(clippy::result_large_err)]
    pub(super) fn yield_to(&self, template: &str) -> Result<String, ConfigError> {
        let mut yielding = Vec::new();
        for (key, value, meaning) in self.meanings() {
            match meaning {
                Some(Sets(table, ours, read)) => {
                    if let Taken::Value(_) = self.take(key, value, *read)? {
                        yielding.push((*table, *ours, key));
                    }
                }
                Some(meaning @ (Port(ours) | Host(ours))) => {
                    self.take(key, value, |text| {
                        with(meaning, &default_address(ours), text)
                    })?;
                    yielding.push(("server", *ours, key));
                }
                Some(Seed) => yielding.push(("world.generator", "seed", key)),
                Some(Always(_) | Nothing) | None => {}
            }
        }
        let mut table = "";
        let mut config = String::with_capacity(template.len() + 1024);
        for line in template.lines() {
            if let Some(name) = line.strip_prefix('[') {
                table = name.trim_end_matches(']');
            }
            let ours = line.split_once('=').map_or("", |(ours, _)| ours.trim());
            let by = yielding
                .iter()
                .find(|(of, name, _)| *of == table && *name == ours);
            if let Some((_, _, key)) = by {
                config.push_str(&format!("# `{key}` in server.properties sets this:\n# "));
            }
            config.push_str(line);
            config.push('\n');
        }
        Ok(config)
    }
}

/// Whether `unastar.toml` says the same.
fn same(set: &Item, value: &Value) -> bool {
    match value {
        Value::String(text) => set.as_str() == Some(text.value().as_str()),
        Value::Integer(number) => set.as_integer() == Some(*number.value()),
        Value::Boolean(truth) => set.as_bool() == Some(*truth.value()),
        _ => false,
    }
}

/// `text` as the log and an error show it: not for ever.
fn named(text: &str) -> String {
    match text.char_indices().nth(MAX_NAME_BYTES) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_owned(),
    }
}

fn list(names: &[String]) -> String {
    let shown = names[..names.len().min(MAX_NAMED)].join(", ");
    match names.len().saturating_sub(MAX_NAMED) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

impl Report {
    /// Says it.
    pub(super) fn log(&self) {
        info!("Read server.properties; what unastar.toml sets itself counts instead");
        for (alarming, line) in self.lines() {
            if alarming {
                warn!("server.properties: {line}");
            } else {
                info!("server.properties: {line}");
            }
        }
    }

    /// What there is to say, and whether the owner has to look at it.
    fn lines(&self) -> Vec<(bool, String)> {
        let mut lines = Vec::new();
        for (key, ours, value) in &self.taken {
            lines.push((false, format!("`{key}` sets `{ours}` to {value}")));
        }
        for (key, ours) in &self.overruled {
            let line = format!("`{key}` does not count, unastar.toml sets `{ours}`");
            lines.push((GUARDS.contains(&key.as_str()), line));
        }
        for (key, why) in &self.refused {
            lines.push((true, format!("`{key}` is not followed: {why}")));
        }
        if !self.without_effect.is_empty() {
            let keys = list(&self.without_effect);
            let line = format!("these settings have no effect on this server: {keys}");
            lines.push((true, line));
        }
        if !self.unknown.is_empty() {
            let line = format!("BDS 1.26.51 has no such settings: {}", list(&self.unknown));
            lines.push((true, line));
        }
        lines
    }

    /// Whether `key` of `server.properties` counts.
    pub(super) fn takes(&self, key: &str) -> bool {
        self.taken.iter().any(|(taken, ..)| taken == key)
    }
}

#[cfg(test)]
mod tests;
