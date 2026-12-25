//! Packet-capture mode: records a whole BDS session and writes raw and
//! normalised fixtures.
//!
//! The client joins through `client_diff::recording`, so every packet of the
//! session (login included, both directions) lands in `packets.jsonl` exactly
//! as it crossed the wire. The session has up to three phases:
//!
//! 1. **join**: login, spawn, then every post-spawn definition packet
//!    ([`REQUIRED_AFTER_SPAWN`]) plus a quiet `settle` window;
//! 2. **summon** (`--summon`, needs operator permission): `/summon` of every
//!    summonable identifier from `AvailableActorIdentifiers`, one at a time,
//!    keeping the first matching `AddActor` (or `AddPainting`);
//! 3. **commands** (`--commands FILE`): each scripted [`Step`], one at a
//!    time, with a fixed wait after it so every server packet is attributable
//!    to the step that preceded it. Besides the player's commands a script
//!    can send client actions ([`crate::actions`]), type server-console
//!    commands (`!console …`, forwarded by the harness that owns BDS's stdin,
//!    `tools/bds-sweep/capture.py`) and bring a second player in and out
//!    (`!join NAME`, `!leave NAME`, recorded to `clients/NAME.jsonl` on the
//!    session's clock), or on the same connection (`!split`, `!as`,
//!    [`crate::split`]).
//!
//! Permission levels are compared across sessions (one member join, one
//! operator join): BDS 1.26.51 does not resend `AvailableCommands` when a
//! player is opped at runtime, it only sends `UpdateAbilities`.
//!
//! [`write_outputs`] then derives, from the recording alone:
//! `join-sequence.json` (every server packet up to the end of the join
//! phase, in order), `join/<seq>-<Packet>.{bin,json}` for every non-chunk
//! server packet of the join phase, `commands/<permission>.{bin,json}` for
//! each `AvailableCommands`, `summons/<identifier>.{bin,json}`,
//! `command-outputs.json` (see [`command_outputs`] and [`step_outputs`]),
//! `steps.json` (where each scripted step starts) and `manifest.json`
//! (sizes and SHA-256 of every file). `.bin` files hold the packet header
//! and payload; `.json` is [`crate::debug_json`].

use crate::actions::{self, Actors};
use crate::debug_json;
use crate::input::InputStream;
use crate::split::{self, SubClient};
use anyhow::{Context, Result, bail, ensure};
use client_diff::{
    Record,
    recording::{self, Recorder},
};
use jolyne::stream::client::ClientHandshakeConfig;
use jolyne::{
    ClientConfig, JolyneError,
    proto::raw::RawPacket,
    stream::{BedrockStream, Client, Handshake, Play},
    valentine::{
        CommandOriginDatajson, CommandRequestPacket, EnumsConnectionDisconnectFailReason,
        McpePacket, McpePacketArgs, McpePacketData, McpePacketName,
    },
};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;
use tracing::{info, warn};

/// Server packets that follow `PlayStatus(PlayerSpawn)` and complete the join.
pub const REQUIRED_AFTER_SPAWN: [McpePacketName; 4] = [
    McpePacketName::AvailableActorIdentifiersPacket,
    McpePacketName::CreativeContentPacket,
    McpePacketName::CraftingDataPacket,
    McpePacketName::AvailableCommandsPacket,
];

/// World payload packets: listed in `join-sequence.json` but not written as
/// separate fixtures.
const CHUNK_PACKETS: [&str; 2] = ["LevelChunkPacket", "SubChunkPacket"];

/// Server packets left out of `command-outputs.json`: world payload, chunk
/// publishing and latency probes arrive whatever the command.
const COMMAND_NOISE: [&str; 4] = [
    "LevelChunkPacket",
    "SubChunkPacket",
    "NetworkChunkPublisherUpdatePacket",
    "NetworkStackLatencyPacket",
];

/// Session options for [`run`].
pub struct Options {
    pub addr: SocketAddr,
    pub name: String,
    pub out_dir: PathBuf,
    /// Bounds the login and every wait for an expected packet.
    pub timeout: Duration,
    /// Quiet time after the last required post-spawn packet.
    pub settle: Duration,
    /// Run the summon phase after the join.
    pub summon: bool,
    /// How long to wait for each summoned actor to appear.
    pub summon_wait: Duration,
    /// Script steps to run after the summon phase.
    pub commands: Vec<Step>,
    /// ClientData JSON fields that replace jolyne's defaults in the login
    /// (a custom skin, for example).
    pub client_data: Option<serde_json::Map<String, Value>>,
    /// Claim a chunk blob cache in `ClientCacheStatus`.
    pub blob_cache: bool,
    /// Send a `PlayerAuthInput` stream after the spawn ([`InputStream`]).
    pub input: bool,
    /// Wait after each scripted command.
    pub command_wait: Duration,
    /// The player's UUID; random when `None`.
    pub uuid: Option<uuid::Uuid>,
}

/// `next_seq` of the recorder at each phase boundary.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
pub struct Phases {
    pub join_end: u64,
    pub summon_end: Option<u64>,
    /// The commands phase starts at `summon_end`, or `join_end` without one.
    pub commands_end: Option<u64>,
}

/// One `/summon` and what the server answered.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Summon {
    pub identifier: String,
    pub command: String,
    /// Hex of the first AddActor/AddPainting after the command (header and
    /// payload), if one arrived; resolved to a recorded `seq` by
    /// [`write_outputs`]. The world has mob spawning off and is cleared
    /// between summons, so the first new actor is the summoned one.
    #[serde(skip)]
    pub packet_hex: Option<String>,
    /// The actor type that packet carries; it can differ from the summoned
    /// identifier (`minecraft:villager` spawns `minecraft:villager_v2`).
    pub actor_type: Option<String>,
    /// `seq` of that packet in `packets.jsonl`.
    pub seq: Option<u64>,
    /// Feedback the server sent for the command (CommandOutput message ids
    /// and parameters, or Text messages).
    pub feedback: Vec<String>,
}

/// The ClientData of a login: jolyne's defaults with `overrides` replacing
/// whole fields.
pub fn client_data(
    name: &str,
    uuid: uuid::Uuid,
    overrides: &serde_json::Map<String, Value>,
) -> Result<jolyne::auth::ClientData> {
    let mut data = serde_json::to_value(jolyne::auth::client::default_client_data(name, uuid))?;
    let fields = data
        .as_object_mut()
        .context("client data is not an object")?;
    for (key, value) in overrides {
        ensure!(fields.contains_key(key), "unknown ClientData field {key}");
        fields.insert(key.clone(), value.clone());
    }
    Ok(serde_json::from_value(data)?)
}

/// One line of a `--commands` script.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// A command the capturing player sends, without its leading `/`.
    Player(String),
    /// `!console <command>`: typed on the server console by the harness.
    Console(String),
    /// `!join <name>`: a second client joins under `name` and stays online.
    Join(String),
    /// `!leave <name>`: that client disconnects.
    Leave(String),
    /// `!split N NAME [self | of:NAME] [forged]`: a player logs in as sub-client `N` of
    /// this connection ([`split::Login`]).
    Split(split::Login),
    /// `!split-leave N`: sub-client `N`, or the first player (0), says that it leaves.
    SplitLeave(u8),
    /// `!as N <line>`: a command or an action, sent by sub-client `N`.
    As(u8, Box<Step>),
    /// Any other `!` line: a client action ([`actions::parse_line`]).
    Action(actions::Action),
}

/// Printed to stdout before every step: `@@step@@ <index>`.
pub const STEP_MARKER: &str = "@@step@@";
/// Printed to stdout for a console step: `@@console@@ <command>`.
pub const CONSOLE_MARKER: &str = "@@console@@";

impl Step {
    /// Parses one non-comment script line.
    pub fn parse(line: &str) -> Result<Self> {
        let line = line.trim();
        let Some(directive) = line.strip_prefix('!') else {
            return Ok(Self::Player(
                line.strip_prefix('/').unwrap_or(line).to_owned(),
            ));
        };
        let (name, rest) = directive.split_once(' ').unwrap_or((directive, ""));
        let rest = rest.trim();
        ensure!(
            !matches!(name, "console" | "join" | "leave") || !rest.is_empty(),
            "script directive `{line}` needs an argument"
        );
        Ok(match name {
            "console" => Self::Console(rest.to_owned()),
            "join" => Self::Join(rest.to_owned()),
            "leave" => Self::Leave(rest.to_owned()),
            "split" => Self::Split(split::Login::parse(rest)?),
            "split-leave" => Self::SplitLeave(split::parse_id(rest)?),
            "as" => {
                let (id, sent) = rest.split_once(' ').context("`!as N <line>`")?;
                let sent = Self::parse(sent)?;
                ensure!(
                    matches!(sent, Self::Player(_) | Self::Action(_)),
                    "`{line}`: a sub-client sends commands and actions"
                );
                Self::As(split::parse_id(id)?, Box::new(sent))
            }
            _ => Self::Action(actions::parse_line(line)?),
        })
    }

    /// The step as its script line (`/time set 1000`, `!console list`).
    pub fn line(&self) -> String {
        match self {
            Self::Player(command) => format!("/{command}"),
            Self::Console(command) => format!("!console {command}"),
            Self::Join(name) => format!("!join {name}"),
            Self::Leave(name) => format!("!leave {name}"),
            Self::Split(login) => {
                let account = match &login.account {
                    split::Account::New => String::new(),
                    split::Account::First => " self".to_owned(),
                    split::Account::Of(name) => format!(" of:{name}"),
                };
                let forged = if login.forged { " forged" } else { "" };
                format!("!split {} {}{account}{forged}", login.id, login.name)
            }
            Self::SplitLeave(id) => format!("!split-leave {id}"),
            Self::As(id, sent) => format!("!as {id} {}", sent.line()),
            Self::Action(action) => action.line.clone(),
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::Player(_) => "player",
            Self::Console(_) => "console",
            Self::Join(_) => "join",
            Self::Leave(_) => "leave",
            Self::Split(_) => "split",
            Self::SplitLeave(_) => "split-leave",
            Self::As(..) => "as",
            Self::Action(_) => "action",
        }
    }
}

/// Where one scripted step starts in the main recording.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
pub struct StepStart {
    pub index: usize,
    pub kind: String,
    /// The script line ([`Step::line`]).
    pub line: String,
    /// `next_seq` of the main recorder when the step began.
    pub seq: u64,
    /// Session time when the step began (the clock of every recording).
    pub t_ms: f64,
    /// For a client action, the first packet it sent: its step starts at
    /// that packet's record (an input stream may send packets in between).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packet: Option<String>,
}

/// A second client: online until its stop signal, answering latency probes.
struct OtherClient {
    uuid: uuid::Uuid,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<Result<()>>,
    recorder: Arc<Mutex<Recorder>>,
}

/// Runs a capture session and writes all outputs into `options.out_dir`.
pub async fn run(options: &Options) -> Result<()> {
    std::fs::create_dir_all(&options.out_dir)
        .with_context(|| format!("creating {}", options.out_dir.display()))?;
    let packets_path = options.out_dir.join("packets.jsonl");
    let mut config = ClientHandshakeConfig::random(options.addr, &options.name);
    if let Some(uuid) = options.uuid {
        config.uuid = uuid;
    }
    let uuid = config.uuid;
    let recorder = Arc::new(Mutex::new(Recorder::create(
        &packets_path,
        config.identity_key.clone(),
    )?));
    let transport = recording::connect(options.addr, recorder.clone()).await?;
    let client_config = ClientConfig {
        blob_cache: options.blob_cache,
        ..ClientConfig::default()
    };
    let (mut play, game) = tokio::time::timeout(options.timeout, async {
        let stream =
            BedrockStream::<Handshake, Client, _>::from_transport(transport, client_config).await?;
        match &options.client_data {
            None => stream.join(config).await.map_err(anyhow::Error::from),
            Some(overrides) => {
                let data = client_data(&options.name, config.uuid, overrides)?;
                let (chain, _) = jolyne::auth::client::generate_self_signed_chain(
                    &config.identity_key,
                    &options.name,
                    config.uuid,
                )?;
                let token = jolyne::auth::client::sign_client_data(&config.identity_key, &data)?;
                let login = stream.request_settings().await.map_err(failed)?;
                let secure = login
                    .send_login_with_tokens(&config.identity_key, &chain, &token)
                    .await
                    .map_err(failed)?;
                let packs = secure.await_handshake().await.map_err(failed)?;
                let start = packs.handle_packs().await.map_err(failed)?;
                start.await_start_game().await.map_err(failed)
            }
        }
    })
    .await
    .context("login timed out")?
    .context("login")?;
    info!("Spawned; collecting post-spawn definitions");

    // Kept outside the session so a session the server ends during the
    // commands phase still writes what was recorded up to then.
    let mut phases = Phases::default();
    let mut summons = Vec::new();
    let mut steps: Vec<StepStart> = Vec::new();
    let mut others = BTreeMap::<String, OtherClient>::new();
    let session = async {
        let mut session = Session {
            play: &mut play,
            recorder: &recorder,
            timeout: options.timeout,
            actors: Actors {
                me: (
                    game.start_game.runtime_id.actor_runtime_id,
                    game.start_game.entity_id.actor_unique_id,
                ),
                peer: None,
                actor: None,
                inventory: Vec::new(),
                position: game.start_game.position.clone(),
                name: options.name.clone(),
                blobs: Vec::new(),
            },
            input: options.input.then(|| {
                InputStream::new(
                    game.start_game.runtime_id.actor_runtime_id,
                    game.start_game.position.clone(),
                    game.start_game.rotation.clone(),
                    Instant::now(),
                )
            }),
            subs: BTreeMap::new(),
        };
        let mut identifiers = None;
        let mut seen = Vec::new();
        session
            .pump_until(options.timeout, |name, packet| {
                if let Some(McpePacketData::AvailableActorIdentifiersPacket(ids)) = packet {
                    identifiers = Some(ids.identifier_list.clone());
                }
                if REQUIRED_AFTER_SPAWN.contains(&name) && !seen.contains(&name) {
                    seen.push(name);
                }
                seen.len() == REQUIRED_AFTER_SPAWN.len()
            })
            .await
            .with_context(|| {
                format!(
                    "post-spawn packets missing after {:?}: have {seen:?}",
                    options.timeout
                )
            })?;
        session.pump_for(options.settle).await?;
        phases.join_end = session.next_seq()?;

        if options.summon {
            let identifiers = identifiers.context("AvailableActorIdentifiers was not received")?;
            let list = summonable_identifiers(&debug_json::nbt_json(&identifiers.0)?)?;
            info!("Summoning {} identifiers", list.len());
            // Keep the world quiet: no natural spawns that could be mistaken for
            // a summoned actor, no drops from the clean-up kills.
            for command in [
                "gamemode creative @s",
                "gamerule domobspawning false",
                "gamerule domobloot false",
                "gamerule doentitydrops false",
                "kill @e[type=!player]",
            ] {
                session.command(command).await?;
            }
            session.pump_for(Duration::from_secs(2)).await?;
            for identifier in list {
                let summon = session.summon(&identifier, options.summon_wait).await?;
                match &summon.actor_type {
                    None => warn!("{identifier}: no actor packet ({:?})", summon.feedback),
                    Some(actor) if actor != &identifier => {
                        warn!("{identifier}: first new actor is {actor}")
                    }
                    Some(_) => {}
                }
                summons.push(summon);
                // Slimes and sulfur cubes split when they die (after the
                // death animation): kill twice so no child is mistaken for
                // the next summon.
                session.command("kill @e[type=!player]").await?;
                session.pump_for(Duration::from_millis(1500)).await?;
                session.command("kill @e[type=!player]").await?;
                session.pump_for(Duration::from_millis(300)).await?;
            }
            phases.summon_end = Some(session.next_seq()?);
        }

        if !options.commands.is_empty() {
            info!("Running {} scripted steps", options.commands.len());
            let started = recorder
                .lock()
                .map_err(|_| anyhow::anyhow!("capture lock poisoned"))?
                .started();
            for (index, step) in options.commands.iter().enumerate() {
                steps.push(StepStart {
                    index,
                    kind: step.kind().to_owned(),
                    line: step.line(),
                    seq: session.next_seq()?,
                    t_ms: started.elapsed().as_millis() as f64,
                    packet: None,
                });
                // The harness splits BDS's console output by these markers.
                println!("{STEP_MARKER} {index}");
                info!("{}", step.line());
                let mut wait = options.command_wait;
                match step {
                    Step::Player(command) => session.command(command).await?,
                    Step::Action(action) => {
                        if let actions::ActionKind::Wait(ms) = action.kind {
                            wait = Duration::from_millis(ms);
                        } else {
                            let packets = action.kind.packets(&session.actors)?;
                            let names = actions::sent_names(&packets);
                            if let Some(step) = steps.last_mut() {
                                step.packet = names.first().map(|name| format!("{name:?}"));
                            }
                            for packet in packets {
                                session.play.send_packet(packet).await?;
                            }
                        }
                    }
                    Step::Split(login) => {
                        let account = match &login.account {
                            split::Account::New => uuid::Uuid::new_v4(),
                            split::Account::First => uuid,
                            split::Account::Of(name) => {
                                let named = |sub: &&SubClient| sub.actors.name == *name;
                                let beside = session.subs.values().find(named);
                                let elsewhere = others.get(name).map(|client| client.uuid);
                                beside
                                    .map(|sub| sub.uuid)
                                    .or(elsewhere)
                                    .with_context(|| format!("{name} is not online"))?
                            }
                        };
                        let packet = login.packet(account, options.addr)?;
                        if let Some(step) = steps.last_mut() {
                            step.packet = Some("SubClientLoginPacket".into());
                        }
                        // A login under the first player's number is answered to it.
                        if login.id != 0 {
                            let sub = SubClient::new(login, account);
                            session.subs.insert(login.id, sub);
                        }
                        session.play.send_packet(packet).await?;
                    }
                    Step::SplitLeave(id) => {
                        session.subs.remove(id);
                        let leaves = McpePacket::from(jolyne::valentine::DisconnectPacket {
                            reason: EnumsConnectionDisconnectFailReason::Disconnected,
                            ..Default::default()
                        });
                        session.play.send_packet(split::from(*id, leaves)).await?;
                    }
                    Step::As(id, sent) => {
                        // Also one that never logged in: then as the first player would.
                        let actors = session
                            .subs
                            .get(id)
                            .map_or(&session.actors, |sub| &sub.actors);
                        let packets = match &**sent {
                            Step::Player(command) => vec![command_request(command)],
                            Step::Action(action) => action.kind.packets(actors)?,
                            _ => bail!("`{}` is not sent by a sub-client", sent.line()),
                        };
                        if let Some(step) = steps.last_mut() {
                            let names = actions::sent_names(&packets);
                            step.packet = names.first().map(|name| format!("{name:?}"));
                        }
                        for packet in packets {
                            session.play.send_packet(split::from(*id, packet)).await?;
                        }
                    }
                    Step::Console(command) => println!("{CONSOLE_MARKER} {command}"),
                    Step::Join(name) => {
                        ensure!(
                            !others.contains_key(name) && name != &options.name,
                            "{name} is already online"
                        );
                        let mut joining = tokio::spawn(join_other(
                            options.addr,
                            name.clone(),
                            options.timeout,
                            options
                                .out_dir
                                .join("clients")
                                .join(format!("{name}.jsonl")),
                            started,
                        ));
                        // Keep the main session read while the other one logs in.
                        let client = loop {
                            tokio::select! {
                                joined = &mut joining => break joined??,
                                packet = session.recv() => { packet?; }
                            }
                        };
                        others.insert(name.clone(), client);
                        wait += JOIN_SETTLE;
                    }
                    Step::Leave(name) => {
                        let client = others
                            .remove(name)
                            .with_context(|| format!("!leave {name}: not online"))?;
                        leave_other(name, client).await?;
                    }
                }
                match session.pump_for(wait).await {
                    Ok(()) => {}
                    // A script may end by kicking its own player: the
                    // recording up to the disconnect is complete.
                    Err(error) if error.downcast_ref::<ServerDisconnected>().is_some() => {
                        warn!("{error}; script stops after {}", step.line());
                        break;
                    }
                    Err(error) => return Err(error),
                }
            }
            phases.commands_end = Some(session.next_seq()?);
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;

    let disconnect = tokio::time::timeout(
        Duration::from_secs(2),
        play.disconnect(EnumsConnectionDisconnectFailReason::Disconnected, ""),
    )
    .await;
    recorder
        .lock()
        .map_err(|_| anyhow::anyhow!("capture lock poisoned"))?
        .flush()?;
    if let Err(error) = &session {
        // A failure during the commands phase (a packet the server refuses,
        // for example) keeps the steps recorded so far.
        let commands_started = phases.join_end > 0
            && (!options.summon || phases.summon_end.is_some())
            && !options.commands.is_empty();
        if !commands_started {
            return session;
        }
        warn!("session ended early: {error:#}");
        phases.commands_end = Some(
            recorder
                .lock()
                .map_err(|_| anyhow::anyhow!("capture lock poisoned"))?
                .next_seq(),
        );
    }
    for (name, client) in std::mem::take(&mut others) {
        leave_other(&name, client).await?;
    }
    if let Err(error) = disconnect
        .context("disconnect timed out")
        .and_then(|r| r.context("disconnect"))
    {
        warn!("{error:#}");
    }

    if !steps.is_empty() {
        let mut text = serde_json::to_vec_pretty(&steps)?;
        text.push(b'\n');
        std::fs::write(options.out_dir.join("steps.json"), text)?;
    }
    let records = read_records(&packets_path)?;
    let manifest = write_outputs(&options.out_dir, &records, phases, &summons, &steps)?;
    for step in steps.iter().filter(|s| s.kind == "join") {
        let name = step.line.trim_start_matches("!join ").trim();
        write_client_outputs(&options.out_dir.join("clients"), name, &steps)?;
    }
    info!(
        "Wrote {} files to {} ({} summons captured)",
        manifest["files"].as_array().map_or(0, Vec::len),
        options.out_dir.display(),
        manifest["summons"].as_array().map_or(0, |list| list
            .iter()
            .filter(|s| !s["seq"].is_null())
            .count())
    );
    session
}

/// A failed join step as an error (its transport is dropped).
fn failed<T: jolyne::stream::transport::Transport>(
    failed: jolyne::stream::Failed<T>,
) -> anyhow::Error {
    failed.into_parts().0.into()
}

/// The server closed the session (a `/kick` of the capturing player ends a
/// command script this way).
#[derive(Debug)]
struct ServerDisconnected(String);

impl std::fmt::Display for ServerDisconnected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "server disconnected: {}", self.0)
    }
}

impl std::error::Error for ServerDisconnected {}

/// Derives every output of a capture directory again from its
/// `packets.jsonl`, for a session that stopped before writing them. The
/// phases come from the recording: the join ends at the first
/// `CommandRequest` and the commands at the last record.
pub fn rewrite(dir: &Path) -> Result<()> {
    let records = read_records(&dir.join("packets.jsonl"))?;
    let first_command = records
        .iter()
        .find(|r| r.dir == "c2s" && r.name == "CommandRequestPacket")
        .map(|r| r.seq);
    let end = records.last().map_or(0, |r| r.seq + 1);
    let phases = Phases {
        join_end: first_command.unwrap_or(end),
        summon_end: None,
        commands_end: first_command.map(|_| end),
    };
    let steps_path = dir.join("steps.json");
    let steps: Vec<StepStart> = if steps_path.exists() {
        serde_json::from_slice(&std::fs::read(&steps_path)?)
            .with_context(|| format!("reading {}", steps_path.display()))?
    } else {
        Vec::new()
    };
    let phases = match steps.first() {
        Some(first) => Phases {
            join_end: first.seq,
            summon_end: None,
            commands_end: Some(end),
        },
        None => phases,
    };
    let manifest = write_outputs(dir, &records, phases, &[], &steps)?;
    info!(
        "Rewrote {} files in {}",
        manifest["files"].as_array().map_or(0, Vec::len),
        dir.display()
    );
    Ok(())
}

/// Extra time after `!join` for the new player to finish spawning.
const JOIN_SETTLE: Duration = Duration::from_secs(2);

/// Logs a second client in under `name`, recording its packets to `path` on
/// the session clock, and keeps it online (answering latency probes) until
/// [`leave_other`].
async fn join_other(
    addr: SocketAddr,
    name: String,
    timeout: Duration,
    path: PathBuf,
    started: std::time::Instant,
) -> Result<OtherClient> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let config = ClientHandshakeConfig::random(addr, &name);
    let uuid = config.uuid;
    let recorder = Arc::new(Mutex::new(
        Recorder::create(&path, config.identity_key.clone())?.with_start(started),
    ));
    let transport = recording::connect(addr, recorder.clone()).await?;
    let (mut play, _game) = tokio::time::timeout(timeout, async {
        let stream = BedrockStream::<Handshake, Client, _>::from_transport(
            transport,
            ClientConfig::default(),
        )
        .await?;
        stream.join(config).await
    })
    .await
    .with_context(|| format!("{name}: login timed out"))?
    .with_context(|| format!("{name}: login"))?;
    info!("{name} joined");
    let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stopped => break,
                packet = play.recv_packet_raw() => {
                    let packet = match packet {
                        Ok(packet) => packet,
                        // Kicked or transferred: the recording is complete.
                        Err(JolyneError::Disconnected(_)) => return Ok(()),
                        Err(error) => return Err(error.into()),
                    };
                    if packet.is(McpePacketName::NetworkStackLatencyPacket)
                        && let McpePacketData::NetworkStackLatencyPacket(mut latency) =
                            packet.decode()?.data
                        && latency.is_from_server
                    {
                        latency.is_from_server = false;
                        play.send_packet(McpePacket::from(latency)).await?;
                    }
                }
            }
        }
        tokio::time::timeout(
            Duration::from_secs(2),
            play.disconnect(EnumsConnectionDisconnectFailReason::Disconnected, ""),
        )
        .await
        .context("disconnect timed out")??;
        Ok(())
    });
    Ok(OtherClient {
        uuid,
        stop,
        task,
        recorder,
    })
}

/// Disconnects a second client (if the server has not already) and flushes
/// its recording.
async fn leave_other(name: &str, client: OtherClient) -> Result<()> {
    let _ = client.stop.send(());
    match tokio::time::timeout(Duration::from_secs(5), client.task).await {
        Ok(joined) => joined?.with_context(|| format!("{name}: session"))?,
        Err(_) => warn!("{name}: did not disconnect in time"),
    }
    client
        .recorder
        .lock()
        .map_err(|_| anyhow::anyhow!("capture lock poisoned"))?
        .flush()?;
    info!("{name} left");
    Ok(())
}

struct Session<'a, T: jolyne::stream::transport::Transport> {
    play: &'a mut BedrockStream<Play, Client, T>,
    recorder: &'a Mutex<Recorder>,
    timeout: Duration,
    actors: Actors,
    /// The `PlayerAuthInput` stream, when `--input` is on.
    input: Option<InputStream>,
    /// The other players on this connection (`!split`).
    subs: BTreeMap<u8, SubClient>,
}

/// `command` as a player's client asks for it.
fn command_request(command: &str) -> McpePacket {
    McpePacket::from(CommandRequestPacket {
        command: format!("/{command}").into(),
        origin: CommandOriginDatajson {
            type_: "player".into(),
            ..Default::default()
        },
        is_internal: false,
        version: "latest".into(),
    })
}

impl<T: jolyne::stream::transport::Transport> Session<'_, T> {
    fn next_seq(&self) -> Result<u64> {
        Ok(self
            .recorder
            .lock()
            .map_err(|_| anyhow::anyhow!("capture lock poisoned"))?
            .next_seq())
    }

    /// The input stream that is due next, and whose it is.
    fn next_input(&mut self) -> Option<(u8, &mut InputStream)> {
        let subs = self.subs.values_mut();
        let subs = subs.filter_map(|sub| Some((sub.id, sub.input.as_mut()?)));
        let first = self.input.as_mut().map(|input| (0, input));
        first
            .into_iter()
            .chain(subs)
            .min_by_key(|(_, input)| input.due())
    }

    /// Receives one packet, answering server latency probes like a client
    /// and sending the input streams' packets as they fall due.
    async fn recv(&mut self) -> Result<RawPacket> {
        let received = loop {
            let Some(due) = self.next_input().map(|(_, input)| input.due()) else {
                break self.play.recv_packet_raw().await;
            };
            tokio::select! {
                received = self.play.recv_packet_raw() => break received,
                () = tokio::time::sleep_until(due) => {
                    if let Some((id, input)) = self.next_input() {
                        let packet = split::from(id, input.next_packet());
                        self.play.send_packet(packet).await?;
                    }
                }
            }
        };
        let packet = match received {
            Ok(packet) => packet,
            Err(JolyneError::Disconnected(disconnect)) => {
                return Err(ServerDisconnected(format!("{:?}", disconnect.packet.body())).into());
            }
            Err(error) => return Err(error.into()),
        };
        let target = split::target(&packet);
        if target != 0 {
            if let Some(sub) = self.subs.get_mut(&target) {
                for answer in sub.answer(&packet)? {
                    self.play.send_packet(answer).await?;
                }
            }
            return Ok(packet);
        }
        if packet.is(McpePacketName::NetworkStackLatencyPacket)
            && let McpePacketData::NetworkStackLatencyPacket(mut latency) =
                packet.clone().decode()?.data
            && latency.is_from_server
        {
            latency.is_from_server = false;
            self.play.send_packet(McpePacket::from(latency)).await?;
        }
        if packet.is(McpePacketName::MovePlayerPacket)
            || packet.is(McpePacketName::CorrectPlayerMovePredictionPacket)
            || packet.is(McpePacketName::InventoryContentPacket)
            || packet.is(McpePacketName::InventorySlotPacket)
            || packet.is(McpePacketName::LevelChunkPacket)
        {
            let data = packet.clone().decode()?.data;
            self.actors.follow(&data);
            if let Some(input) = &mut self.input {
                input.follow(&data);
            }
        }
        if packet.is(McpePacketName::AddPlayerPacket)
            && let McpePacketData::AddPlayerPacket(player) = packet.clone().decode()?.data
        {
            self.actors.peer = Some((
                player.target_runtime_id.actor_runtime_id,
                player.abilities_data.target_player_raw_id,
            ));
        }
        if packet.is(McpePacketName::AddActorPacket)
            && let McpePacketData::AddActorPacket(actor) = packet.clone().decode()?.data
        {
            self.actors.actor = Some((
                actor.target_runtime_id.actor_runtime_id,
                actor.target_actor_id.actor_unique_id,
            ));
        }
        Ok(packet)
    }

    /// Pumps packets until `done` returns true; `done` sees every packet's
    /// name and, for packets it may need, the decoded body.
    async fn pump_until(
        &mut self,
        limit: Duration,
        mut done: impl FnMut(McpePacketName, Option<&McpePacketData>) -> bool,
    ) -> Result<()> {
        let deadline = Instant::now() + limit;
        loop {
            let packet = tokio::time::timeout_at(deadline, self.recv())
                .await
                .context("timed out")??;
            let Some(name) = packet.name() else { continue };
            let decoded = if name == McpePacketName::AvailableActorIdentifiersPacket {
                Some(packet.decode()?.data)
            } else {
                None
            };
            if done(name, decoded.as_ref()) {
                return Ok(());
            }
        }
    }

    async fn pump_for(&mut self, duration: Duration) -> Result<()> {
        let deadline = Instant::now() + duration;
        while let Ok(packet) = tokio::time::timeout_at(deadline, self.recv()).await {
            packet?;
        }
        Ok(())
    }

    async fn command(&mut self, command: &str) -> Result<()> {
        self.play.send_packet(command_request(command)).await?;
        Ok(())
    }

    async fn summon(&mut self, identifier: &str, wait: Duration) -> Result<Summon> {
        let command = format!("summon {identifier} ~2 ~ ~2");
        self.command(&command).await?;
        let mut summon = Summon {
            identifier: identifier.to_owned(),
            command,
            packet_hex: None,
            actor_type: None,
            seq: None,
            feedback: Vec::new(),
        };
        let deadline = Instant::now() + wait.min(self.timeout);
        while let Ok(packet) = tokio::time::timeout_at(deadline, self.recv()).await {
            let packet = packet?;
            match packet.name() {
                Some(
                    McpePacketName::AddActorPacket
                    | McpePacketName::AddPaintingPacket
                    | McpePacketName::CommandOutputPacket
                    | McpePacketName::TextPacket,
                ) => {}
                _ => continue,
            }
            let hex = hex::encode(strip_length(packet.inner_frame())?);
            match packet.decode()?.data {
                McpePacketData::AddActorPacket(actor) if summon.packet_hex.is_none() => {
                    summon.packet_hex = Some(hex);
                    summon.actor_type = Some(actor.actor_type.to_string());
                }
                McpePacketData::AddPaintingPacket(_) if summon.packet_hex.is_none() => {
                    summon.packet_hex = Some(hex);
                    summon.actor_type = Some("minecraft:painting".into());
                }
                McpePacketData::CommandOutputPacket(output) => {
                    for message in output.output.output_messages {
                        let parameters: Vec<&str> =
                            message.parameters.iter().map(|p| &**p).collect();
                        summon.feedback.push(format!(
                            "{} {}",
                            &*message.message_id,
                            parameters.join(" ")
                        ));
                    }
                    if output.output.success_count == 0 {
                        break;
                    }
                }
                McpePacketData::TextPacket(text) => {
                    summon.feedback.push(format!("{:?}", text.body));
                }
                _ => {}
            }
            if summon.packet_hex.is_some() && !summon.feedback.is_empty() {
                break;
            }
        }
        Ok(summon)
    }
}

/// The header and payload of a batched inner frame (drops the length prefix,
/// matching the `hex` of recorded packets).
fn strip_length(frame: &[u8]) -> Result<&[u8]> {
    let prefix = frame
        .iter()
        .take(5)
        .position(|byte| byte & 0x80 == 0)
        .context("invalid packet length prefix")?;
    Ok(&frame[prefix + 1..])
}

/// Identifiers marked `summonable` in an `AvailableActorIdentifiers` NBT
/// tree, sorted, without the player.
pub fn summonable_identifiers(tree: &Value) -> Result<Vec<String>> {
    let list = tree["idlist"]
        .as_array()
        .context("AvailableActorIdentifiers has no idlist")?;
    let mut identifiers: Vec<String> = list
        .iter()
        .filter(|entry| entry["summonable"].as_i64() == Some(1))
        .filter_map(|entry| entry["id"].as_str())
        .filter(|id| *id != "minecraft:player")
        .map(str::to_owned)
        .collect();
    identifiers.sort();
    identifiers.dedup();
    Ok(identifiers)
}

/// Reads a capture JSONL written by the recorder.
pub fn read_records(path: &Path) -> Result<Vec<Record>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
        .map(|(index, line)| {
            serde_json::from_str(line).with_context(|| format!("{}:{}", path.display(), index + 1))
        })
        .collect()
}

/// Decodes one recorded packet (header and payload, no length prefix).
pub fn decode_record(bytes: &[u8]) -> Result<McpePacketData> {
    let mut framed = Vec::with_capacity(bytes.len() + 5);
    let mut length = u32::try_from(bytes.len())?;
    while length >= 0x80 {
        framed.push(length as u8 | 0x80);
        length >>= 7;
    }
    framed.push(length as u8);
    framed.extend_from_slice(bytes);
    let (_, data) = McpePacketData::decode_inner_bytes(&mut framed.into(), McpePacketArgs)
        .map_err(|error| anyhow::anyhow!("decode: {error:?}"))?;
    Ok(data)
}

/// Every record of a recorded `packets.jsonl` whose packet name is in
/// `only` (all of them when it is empty), decoded, as one JSON line each:
/// `{seq, t_ms, dir, name, packet}`.
pub fn decode_capture(path: &Path, only: &[String]) -> Result<Vec<String>> {
    read_records(path)?
        .iter()
        .filter(|record| only.is_empty() || only.contains(&record.name))
        .map(|record| {
            let bytes = hex::decode(&record.hex)?;
            let data = decode_record(&bytes)
                .with_context(|| format!("packet seq {} ({})", record.seq, record.name))?;
            let line = json!({
                "seq": record.seq,
                "t_ms": record.t_ms,
                "dir": record.dir,
                "name": record.name,
                "packet": packet_json(&data)?,
            });
            Ok(serde_json::to_string(&line)?)
        })
        .collect()
}

/// The normalised JSON of a decoded packet, without the outer
/// `McpePacketData` variant.
pub fn packet_json(data: &McpePacketData) -> Result<Value> {
    let value = debug_json::to_json(&format!("{data:?}"))?;
    match value {
        Value::Object(mut map) if map.len() == 1 => {
            Ok(map.values_mut().next().map(Value::take).unwrap_or_default())
        }
        other => Ok(other),
    }
}

struct Outputs<'a> {
    dir: &'a Path,
    files: Vec<Value>,
}

impl Outputs<'_> {
    fn write(&mut self, relative: &str, bytes: &[u8], meta: Value) -> Result<()> {
        let path = self.dir.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
        let mut entry = json!({
            "path": relative,
            "bytes": bytes.len(),
            "sha256": hex::encode(Sha256::digest(bytes)),
        });
        if let (Value::Object(entry), Value::Object(meta)) = (&mut entry, meta) {
            entry.extend(meta);
        }
        self.files.push(entry);
        Ok(())
    }

    /// Writes `<stem>.bin` and `<stem>.json` for one recorded packet.
    fn packet(&mut self, stem: &str, record: &Record) -> Result<()> {
        let bytes = hex::decode(&record.hex)?;
        let data = decode_record(&bytes)
            .with_context(|| format!("packet seq {} ({})", record.seq, record.name))?;
        let meta = json!({"seq": record.seq, "t_ms": record.t_ms, "packet": record.name});
        self.write(&format!("{stem}.bin"), &bytes, meta.clone())?;
        let mut json = serde_json::to_vec_pretty(&packet_json(&data)?)?;
        json.push(b'\n');
        self.write(&format!("{stem}.json"), &json, meta)
    }
}

/// Writes every derived file for a recorded session and returns the manifest
/// (also written as `manifest.json`).
pub fn write_outputs(
    dir: &Path,
    records: &[Record],
    phases: Phases,
    summons: &[Summon],
    steps: &[StepStart],
) -> Result<Value> {
    let mut outputs = Outputs {
        dir,
        files: Vec::new(),
    };
    let server: Vec<&Record> = records.iter().filter(|r| r.dir == "s2c").collect();
    ensure!(!server.is_empty(), "the capture has no server packets");

    let join: Vec<&Record> = server
        .iter()
        .copied()
        .filter(|r| r.seq < phases.join_end)
        .collect();
    let sequence: Vec<Value> = join
        .iter()
        .map(|r| json!({"seq": r.seq, "t_ms": r.t_ms, "id": r.id, "packet": r.name, "bytes": r.hex.len() / 2}))
        .collect();
    let mut text = serde_json::to_vec_pretty(&sequence)?;
    text.push(b'\n');
    outputs.write("join-sequence.json", &text, json!({}))?;
    for record in &join {
        if CHUNK_PACKETS.contains(&record.name.as_str()) {
            continue;
        }
        outputs.packet(&format!("join/{:05}-{}", record.seq, record.name), record)?;
    }

    // AvailableCommands, named by the permission level of the abilities update
    // the server sent before it.
    let mut permission = String::from("unknown");
    let mut commands = BTreeMap::<String, usize>::new();
    for record in &server {
        match record.name.as_str() {
            "UpdateAbilitiesPacket" => {
                if let McpePacketData::UpdateAbilitiesPacket(abilities) =
                    decode_record(&hex::decode(&record.hex)?)?
                {
                    permission = format!("{:?}", abilities.data.player_permissions).to_lowercase();
                }
            }
            "AvailableCommandsPacket" => {
                let count = commands.entry(permission.clone()).or_default();
                *count += 1;
                let stem = if *count == 1 {
                    format!("commands/{permission}")
                } else {
                    format!("commands/{permission}-{count}")
                };
                outputs.packet(&stem, record)?;
            }
            _ => {}
        }
    }

    let mut resolved = Vec::with_capacity(summons.len());
    for summon in summons {
        let mut summon = summon.clone();
        if let Some(hex) = &summon.packet_hex {
            let record = server
                .iter()
                .find(|r| r.seq >= phases.join_end && &r.hex == hex)
                .with_context(|| {
                    format!(
                        "summon {} packet is not in the recording",
                        summon.identifier
                    )
                })?;
            summon.seq = Some(record.seq);
            let name = summon
                .identifier
                .trim_start_matches("minecraft:")
                .replace(':', "_");
            outputs.packet(&format!("summons/{name}"), record)?;
        }
        resolved.push(summon);
    }

    let start_game = server
        .iter()
        .find(|r| r.name == "StartGamePacket")
        .map(|r| decode_record(&hex::decode(&r.hex)?))
        .transpose()?;
    let (server_version, player) = match &start_game {
        Some(McpePacketData::StartGamePacket(start)) => (
            Some(start.server_version.to_string()),
            Some(start.runtime_id.actor_runtime_id),
        ),
        _ => (None, None),
    };

    let mut commands = Vec::new();
    if let Some(end) = phases.commands_end {
        let start = phases.summon_end.unwrap_or(phases.join_end);
        commands = if steps.is_empty() {
            command_outputs(records, start..end, player)?
        } else {
            step_outputs(records, steps, end, player)?
        };
        let mut text = serde_json::to_vec_pretty(&commands)?;
        text.push(b'\n');
        outputs.write("command-outputs.json", &text, json!({}))?;
    }
    let commands: Vec<Value> = commands
        .iter()
        .map(|c| {
            json!({
                "command": c.command,
                "kind": c.kind,
                "request_seq": c.request_seq,
                "packets": c.packets.iter().map(|p| p["packet"].clone()).collect::<Vec<_>>(),
            })
        })
        .collect();
    let manifest = json!({
        "format": 1,
        "protocol_version": valentine::bedrock::version::v1_26_51::PROTOCOL_VERSION,
        "server_version": server_version,
        "captured_at": crate::output::chrono_lite_now(),
        "packets": {
            "total": records.len(),
            "s2c": server.len(),
            "c2s": records.len() - server.len(),
        },
        "phases": phases,
        "summons": resolved,
        "commands": commands,
        "files": outputs.files,
    });
    let mut text = serde_json::to_vec_pretty(&manifest)?;
    text.push(b'\n');
    std::fs::write(dir.join("manifest.json"), text)?;
    Ok(manifest)
}

/// One scripted command and every server packet recorded after its
/// `CommandRequest` and before the next one.
#[derive(Debug, Serialize)]
pub struct CommandOutputs {
    pub command: String,
    /// The step kind: `player` (a `CommandRequest`), `console`, `join` or
    /// `leave` ([`Step`]).
    pub kind: String,
    /// The `CommandRequest`'s seq; for other steps, where the step began.
    pub request_seq: u64,
    pub t_ms: f64,
    /// `{seq, t_ms, packet, data}`, `data` being [`packet_json`].
    pub packets: Vec<Value>,
    /// Server packets left out, by name: [`COMMAND_NOISE`] and movement of
    /// actors other than the player.
    pub excluded: BTreeMap<String, usize>,
}

/// Groups the records in `range` (the commands phase) by the client's
/// `CommandRequest` packets and by the first packet of each scripted action
/// (`actions`: its recorded `seq` and script line).
pub fn command_outputs(
    records: &[Record],
    range: Range<u64>,
    player: Option<u64>,
) -> Result<Vec<CommandOutputs>> {
    let mut commands: Vec<CommandOutputs> = Vec::new();
    for record in records.iter().filter(|r| range.contains(&r.seq)) {
        if record.dir != "s2c" {
            if record.name == "CommandRequestPacket" {
                let McpePacketData::CommandRequestPacket(request) =
                    decode_record(&hex::decode(&record.hex)?)?
                else {
                    bail!("packet seq {} is not a CommandRequest", record.seq);
                };
                commands.push(CommandOutputs {
                    command: request.command.to_string(),
                    kind: "player".into(),
                    request_seq: record.seq,
                    t_ms: record.t_ms,
                    packets: Vec::new(),
                    excluded: BTreeMap::new(),
                });
            }
            continue;
        }
        let Some(current) = commands.last_mut() else {
            continue;
        };
        attribute(current, record, player)?;
    }
    Ok(commands)
}

/// Groups the server packets of the commands phase by script step: each
/// step owns the packets from its start to the next step's (the last one to
/// `end`). Player steps are named by their `CommandRequest`, other steps by
/// their script line.
pub fn step_outputs(
    records: &[Record],
    steps: &[StepStart],
    end: u64,
    player: Option<u64>,
) -> Result<Vec<CommandOutputs>> {
    let mut outputs = Vec::with_capacity(steps.len());
    for (index, step) in steps.iter().enumerate() {
        let until = steps.get(index + 1).map_or(end, |next| next.seq);
        let mut output = CommandOutputs {
            command: step.line.clone(),
            kind: step.kind.clone(),
            request_seq: step.seq,
            t_ms: step.t_ms,
            packets: Vec::new(),
            excluded: BTreeMap::new(),
        };
        let mut action_sent = false;
        for record in records
            .iter()
            .filter(|r| (step.seq..until).contains(&r.seq))
        {
            if record.dir != "s2c" {
                if step.kind == "player" && record.name == "CommandRequestPacket" {
                    let McpePacketData::CommandRequestPacket(request) =
                        decode_record(&hex::decode(&record.hex)?)?
                    else {
                        bail!("packet seq {} is not a CommandRequest", record.seq);
                    };
                    output.command = request.command.to_string();
                    output.request_seq = record.seq;
                    output.t_ms = record.t_ms;
                }
                // A client action starts at the first packet it sent.
                if !action_sent && step.packet.as_deref() == Some(record.name.as_str()) {
                    action_sent = true;
                    output.request_seq = record.seq;
                    output.t_ms = record.t_ms;
                }
                continue;
            }
            attribute(&mut output, record, player)?;
        }
        outputs.push(output);
    }
    Ok(outputs)
}

/// Writes `clients/NAME-outputs.json` for a second client's recording
/// (`clients/NAME.jsonl`): its server packets grouped by the script step
/// running when they arrived (the recordings share the session clock), as
/// `[{step, packets}]` for the steps it received anything in.
pub fn write_client_outputs(dir: &Path, name: &str, steps: &[StepStart]) -> Result<()> {
    let records = read_records(&dir.join(format!("{name}.jsonl")))?;
    let ids = records
        .iter()
        .filter(|r| r.dir == "s2c" && r.name == "StartGamePacket")
        .find_map(|r| match decode_record(&hex::decode(&r.hex).ok()?).ok()? {
            McpePacketData::StartGamePacket(start) => Some((
                start.runtime_id.actor_runtime_id,
                start.entity_id.actor_unique_id,
            )),
            _ => None,
        });
    let runtime_id = ids.map(|(runtime, _)| runtime);
    let mut outputs = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let until = steps.get(index + 1).map_or(f64::INFINITY, |next| next.t_ms);
        let mut output = CommandOutputs {
            command: step.line.clone(),
            kind: step.kind.clone(),
            request_seq: step.seq,
            t_ms: step.t_ms,
            packets: Vec::new(),
            excluded: BTreeMap::new(),
        };
        for record in records
            .iter()
            .filter(|r| r.dir == "s2c" && r.t_ms >= step.t_ms && r.t_ms < until)
        {
            attribute(&mut output, record, runtime_id)?;
        }
        if !output.packets.is_empty() {
            outputs.push(json!({"step": index, "packets": output.packets}));
        }
    }
    let mut text = serde_json::to_vec_pretty(&json!({
        "name": name,
        "runtime_id": runtime_id,
        "unique_id": ids.map(|(_, unique)| unique),
        "steps": outputs,
    }))?;
    text.push(b'\n');
    std::fs::write(dir.join(format!("{name}-outputs.json")), text)?;
    Ok(())
}

/// Adds one server record to a step's packets, or counts it as excluded.
fn attribute(output: &mut CommandOutputs, record: &Record, player: Option<u64>) -> Result<()> {
    let data = if COMMAND_NOISE.contains(&record.name.as_str()) {
        None
    } else {
        let data = decode_record(&hex::decode(&record.hex)?)
            .with_context(|| format!("packet seq {} ({})", record.seq, record.name))?;
        (!moves_other_actor(&data, player)).then_some(data)
    };
    match data {
        Some(data) => output.packets.push(json!({
            "seq": record.seq,
            "t_ms": record.t_ms,
            "packet": record.name,
            "data": packet_json(&data)?,
        })),
        None => *output.excluded.entry(record.name.clone()).or_default() += 1,
    }
    Ok(())
}

/// Movement of an actor other than the player (mob wandering, not command
/// feedback).
fn moves_other_actor(data: &McpePacketData, player: Option<u64>) -> bool {
    let actor = match data {
        McpePacketData::MoveActorDeltaPacket(packet) => &packet.move_data.actor_runtime_id,
        McpePacketData::MoveActorAbsolutePacket(packet) => &packet.move_data.actor_runtime_id,
        McpePacketData::SetActorMotionPacket(packet) => &packet.target_runtime_id,
        _ => return false,
    };
    Some(actor.actor_runtime_id) != player
}

#[cfg(test)]
mod tests {
    use super::*;
    use jolyne::valentine::bedrock::codec::{BedrockCodec, Nbt};
    use jolyne::valentine::{
        ActorRuntimeId, AddActorPacket, AvailableActorIdentifiersPacket, CommandOutputPacket,
        EnumsPlayerPermissionLevel, GameRulesChangedPacket, MoveActorDeltaData,
        MoveActorDeltaPacket, NetworkChunkPublisherUpdatePacket, SerializedAbilitiesData,
        UpdateAbilitiesPacket,
    };

    fn record(seq: u64, dir: &str, packet: impl Into<McpePacket>) -> Record {
        let packet: McpePacket = packet.into();
        let raw = RawPacket::from_packet(&packet).unwrap();
        let name = format!("{:?}", raw.name().unwrap());
        Record {
            seq,
            t_ms: seq as f64,
            dir: dir.into(),
            id: u32::from(raw.id()),
            name,
            hex: hex::encode(strip_length(raw.inner_frame()).unwrap()),
        }
    }

    fn abilities(permission: EnumsPlayerPermissionLevel) -> UpdateAbilitiesPacket {
        UpdateAbilitiesPacket {
            data: SerializedAbilitiesData {
                player_permissions: permission,
                ..Default::default()
            },
        }
    }

    #[test]
    fn outputs_split_phases_label_commands_and_hash_files() {
        let dir =
            std::env::temp_dir().join(format!("bds-extractor-capture-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let commands = jolyne::valentine::AvailableCommandsPacket::default();
        let actor = AddActorPacket {
            actor_type: "minecraft:cow".into(),
            ..Default::default()
        };
        let records = vec![
            record(0, "s2c", GameRulesChangedPacket::default()),
            record(1, "c2s", GameRulesChangedPacket::default()),
            record(2, "s2c", abilities(EnumsPlayerPermissionLevel::Member)),
            record(3, "s2c", commands.clone()),
            // A later abilities update relabels the next AvailableCommands.
            record(4, "s2c", abilities(EnumsPlayerPermissionLevel::Operator)),
            record(5, "s2c", commands),
            // Summon phase.
            record(6, "s2c", actor.clone()),
        ];
        let phases = Phases {
            join_end: 4,
            summon_end: Some(7),
            commands_end: None,
        };
        let summons = [Summon {
            identifier: "minecraft:cow".into(),
            command: "summon minecraft:cow ~2 ~ ~2".into(),
            packet_hex: Some(records[6].hex.clone()),
            actor_type: Some("minecraft:cow".into()),
            seq: None,
            feedback: vec![],
        }];
        let manifest = write_outputs(&dir, &records, phases, &summons, &[]).unwrap();

        let sequence: Vec<Value> =
            serde_json::from_slice(&std::fs::read(dir.join("join-sequence.json")).unwrap())
                .unwrap();
        let seqs: Vec<u64> = sequence
            .iter()
            .map(|r| r["seq"].as_u64().unwrap())
            .collect();
        assert_eq!(seqs, [0, 2, 3], "join phase only, server packets only");
        assert!(dir.join("join/00000-GameRulesChangedPacket.bin").exists());
        assert!(dir.join("commands/member.bin").exists());
        assert!(dir.join("commands/operator.json").exists());

        let bin = std::fs::read(dir.join("summons/cow.bin")).unwrap();
        let McpePacketData::AddActorPacket(decoded) = decode_record(&bin).unwrap() else {
            panic!("summon fixture is not AddActor");
        };
        assert_eq!(*decoded, actor);
        let json: Value =
            serde_json::from_slice(&std::fs::read(dir.join("summons/cow.json")).unwrap()).unwrap();
        assert_eq!(json["actor_type"], "minecraft:cow");

        let files = manifest["files"].as_array().unwrap();
        let entry = files
            .iter()
            .find(|f| f["path"] == "summons/cow.bin")
            .unwrap();
        assert_eq!(entry["sha256"], hex::encode(Sha256::digest(&bin)));
        assert_eq!(entry["seq"], 6);
        assert_eq!(manifest["packets"]["c2s"], 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn command_outputs_attribute_packets_to_the_preceding_request() {
        let request = |command: &str| CommandRequestPacket {
            command: command.into(),
            ..Default::default()
        };
        let movement = |actor: u64| MoveActorDeltaPacket {
            move_data: MoveActorDeltaData {
                actor_runtime_id: ActorRuntimeId {
                    actor_runtime_id: actor,
                },
                ..Default::default()
            },
        };
        let records = vec![
            record(0, "c2s", request("/before")),
            record(1, "c2s", request("/list")),
            record(2, "s2c", CommandOutputPacket::default()),
            record(3, "s2c", NetworkChunkPublisherUpdatePacket::default()),
            record(4, "s2c", movement(7)),
            record(5, "s2c", movement(1)),
            record(6, "c2s", request("/time query daytime")),
            record(7, "s2c", CommandOutputPacket::default()),
            record(8, "c2s", request("/after")),
        ];
        let outputs = command_outputs(&records, 1..8, Some(1)).unwrap();
        let commands: Vec<&str> = outputs.iter().map(|c| c.command.as_str()).collect();
        assert_eq!(commands, ["/list", "/time query daytime"]);
        let packets: Vec<&Value> = outputs[0].packets.iter().map(|p| &p["packet"]).collect();
        assert_eq!(packets, ["CommandOutputPacket", "MoveActorDeltaPacket"]);
        assert_eq!(
            outputs[0].packets[1]["seq"], 5,
            "the player's movement is kept"
        );
        assert_eq!(
            outputs[0].excluded,
            BTreeMap::from([
                ("MoveActorDeltaPacket".to_owned(), 1),
                ("NetworkChunkPublisherUpdatePacket".to_owned(), 1),
            ])
        );
        assert_eq!(outputs[1].packets.len(), 1);
    }

    #[test]
    fn script_lines_parse_into_steps() {
        assert_eq!(
            Step::parse("/time set 1000").unwrap(),
            Step::Player("time set 1000".into())
        );
        assert_eq!(Step::parse("list").unwrap(), Step::Player("list".into()));
        assert_eq!(
            Step::parse("!console allowlist list").unwrap(),
            Step::Console("allowlist list".into())
        );
        assert_eq!(
            Step::parse("!join Alice").unwrap(),
            Step::Join("Alice".into())
        );
        assert_eq!(
            Step::parse("!leave Alice").unwrap(),
            Step::Leave("Alice".into())
        );
        assert!(Step::parse("!join").is_err());
        assert!(Step::parse("!nosuch x").is_err());
        assert_eq!(Step::Console("list".into()).line(), "!console list");
        assert_eq!(Step::Player("list".into()).line(), "/list");
    }

    #[test]
    fn step_outputs_attribute_packets_to_every_kind_of_step() {
        let request = |command: &str| CommandRequestPacket {
            command: command.into(),
            ..Default::default()
        };
        let records = vec![
            record(0, "c2s", request("/list")),
            record(1, "s2c", CommandOutputPacket::default()),
            // A console step sends nothing; the server's answer is its own.
            record(2, "s2c", GameRulesChangedPacket::default()),
            record(3, "c2s", request("/time query daytime")),
            record(4, "s2c", CommandOutputPacket::default()),
        ];
        let step = |index: usize, kind: &str, line: &str, seq: u64| StepStart {
            index,
            kind: kind.into(),
            line: line.into(),
            seq,
            t_ms: seq as f64,
            packet: None,
        };
        let steps = [
            step(0, "player", "/list", 0),
            step(1, "console", "!console difficulty hard", 2),
            step(2, "player", "/time query daytime", 3),
        ];
        let outputs = step_outputs(&records, &steps, 5, Some(1)).unwrap();
        let commands: Vec<(&str, &str, u64)> = outputs
            .iter()
            .map(|o| (o.command.as_str(), o.kind.as_str(), o.request_seq))
            .collect();
        assert_eq!(
            commands,
            [
                ("/list", "player", 0),
                ("!console difficulty hard", "console", 2),
                ("/time query daytime", "player", 3),
            ]
        );
        let names: Vec<usize> = outputs.iter().map(|o| o.packets.len()).collect();
        assert_eq!(names, [1, 1, 1]);
        assert_eq!(outputs[1].packets[0]["packet"], "GameRulesChangedPacket");
    }

    #[test]
    fn script_lines_parse_into_every_kind_of_step() {
        assert_eq!(Step::parse("/list").unwrap(), Step::Player("list".into()));
        assert_eq!(
            Step::parse("!console list").unwrap(),
            Step::Console("list".into())
        );
        assert!(Step::parse("!join").is_err());
        let Step::Action(action) = Step::parse("!packs-ready").unwrap() else {
            panic!("not an action");
        };
        assert_eq!(action.line, "!packs-ready");
        assert!(Step::parse("!nope").is_err());
        for line in [
            "!split 1 Second",
            "!split 2 Third of:Second forged",
            "!split 0 BDSExtractor self",
            "!split-leave 1",
            "!as 1 /list",
            "!as 3 !chat hello there",
        ] {
            assert_eq!(Step::parse(line).unwrap().line(), line);
        }
        for bad in ["!split 1", "!split-leave 4", "!as 1", "!as 1 !join Alice"] {
            assert!(Step::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_action_step_starts_at_its_first_packet() {
        let records = vec![
            record(
                0,
                "c2s",
                jolyne::valentine::PlayerAuthInputPacket::default(),
            ),
            record(
                1,
                "c2s",
                jolyne::valentine::ResourcePacksReadyForValidationPacket {},
            ),
            record(2, "s2c", CommandOutputPacket::default()),
        ];
        let steps = [StepStart {
            index: 0,
            kind: "action".into(),
            line: "!packs-ready".into(),
            seq: 0,
            t_ms: 0.0,
            packet: Some("ResourcePacksReadyForValidationPacket".into()),
        }];
        let outputs = step_outputs(&records, &steps, 3, Some(1)).unwrap();
        assert_eq!(outputs[0].request_seq, 1);
        assert_eq!(outputs[0].packets.len(), 1);
    }

    #[test]
    fn summonable_identifiers_skip_player_and_unsummonable() {
        let tree = json!({"idlist": [
            {"id": "minecraft:zombie", "summonable": 1},
            {"id": "minecraft:player", "summonable": 1},
            {"id": "minecraft:cow", "summonable": 1},
            {"id": "minecraft:fishing_hook", "summonable": 0},
        ]});
        assert_eq!(
            summonable_identifiers(&tree).unwrap(),
            ["minecraft:cow", "minecraft:zombie"]
        );
    }

    #[test]
    fn identifier_nbt_round_trips_through_record_decoding() {
        // Compound "" { idlist: [ { id: "minecraft:cow", summonable: 1b } ] }.
        let mut nbt = vec![0x0a, 0x00, 0x09, 0x06];
        nbt.extend(b"idlist");
        // List element type compound, length 1 (zigzag varint 0x02).
        nbt.extend([0x0a, 0x02, 0x08, 0x02, b'i', b'd', 0x0d]);
        nbt.extend(b"minecraft:cow");
        nbt.extend([0x01, 0x0a]);
        nbt.extend(b"summonable");
        nbt.extend([0x01, 0x00, 0x00]);
        let packet = AvailableActorIdentifiersPacket {
            identifier_list: Nbt(nbt.clone().into()),
        };
        let mut encoded = Vec::new();
        packet.encode(&mut encoded).unwrap();
        let record = record(0, "s2c", packet);
        let McpePacketData::AvailableActorIdentifiersPacket(decoded) =
            decode_record(&hex::decode(&record.hex).unwrap()).unwrap()
        else {
            panic!("wrong packet");
        };
        let tree = debug_json::nbt_json(&decoded.identifier_list.0).unwrap();
        assert_eq!(summonable_identifiers(&tree).unwrap(), ["minecraft:cow"]);
    }
}
