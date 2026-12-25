//! Changing a skin during play (`PlayerSkin`).
//!
//! The skin a client sends passes the same check as a login's
//! ([`roster::checked`](crate::server::game::roster::checked)), which also
//! writes it the way BDS 1.26.51 forwards a login's skin. It is then kept in
//! the player's list entry for later joiners, and every other player, whose
//! player list holds the old one, is due it ([`SkinDeliveries`]).
//!
//! What a change can cost (decision 0096):
//!
//! - **The game loop** only looks at the size. One thread checks one skin at
//!   a time for the whole server ([`SkinChecks`]).
//! - **The checking thread:** a player gets one skin checked a turn
//!   ([`turn`]), a refused one too. The newest skin sent meanwhile waits for
//!   its turn; older ones are forgotten.
//! - **Memory:** the thread has one skin at a time. What waits for it waits on
//!   its player ([`WaitingSkin`]), so there is one per player online and it is
//!   gone when the player is, before its place is given to another connection.
//! - **The others' connections:** a skin is copied for each receiver, so they
//!   get theirs one after the other, [`SKIN_BYTES_PER_TICK`] for the whole
//!   server. A large skin of a joining or online player comes this way too
//!   instead of in the player list ([`owe_large_skins`]).
//!
//! No capture has a `PlayerSkin`: who gets it, the two names in it (sent
//! empty here) and BDS's limits are not measured.

use std::collections::{HashSet, VecDeque};

use bevy_ecs::prelude::*;
use jolyne::valentine::types::SerializedSkinRef;
use jolyne::valentine::{McpePacket, PlayerSkinPacket};
use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use valentine::bedrock::codec::BedrockSized;

use crate::ecs::resources::TickCounter;
use crate::entity::components::PlayerSession;
use crate::server::game::roster::{MAX_SKIN_BYTES, RosterEntry, SkinRefusal, checked, online};

/// Ticks between two skin changes of a player (ten seconds), for every
/// [`SKIN_TURN_BYTES`] of the skin.
pub const SKIN_CHANGE_TICKS: u64 = 200;
/// What a player may have sent to each other one in [`SKIN_CHANGE_TICKS`]: 52
/// kbit/s if it never stops.
const SKIN_TURN_BYTES: u64 = 64 * 1024;
/// Skin bytes the server copies and sends per tick, over all players (20 MiB a
/// second); one skin may go over it. A 64 KiB skin shown to 100 players takes
/// seven ticks.
pub const SKIN_BYTES_PER_TICK: u64 = 1024 * 1024;

/// The ticks until a player that sent a skin of `size` bytes may change it
/// again.
fn turn(size: u64) -> u64 {
    SKIN_CHANGE_TICKS * size.div_ceil(SKIN_TURN_BYTES).max(1)
}

/// The newest skin a player asked for, not checked yet.
#[derive(Component)]
#[component(storage = "SparseSet")]
pub struct WaitingSkin {
    skin: Box<SerializedSkinRef>,
    /// The tick the player began to wait. A newer skin takes over its place.
    since: u64,
}

/// The tick from which a player may change its skin again.
#[derive(Component, Debug, Clone, Copy)]
pub struct NextSkinChange(u64);

/// A skin to check for a player.
pub struct SkinJob {
    player: Entity,
    skin: Box<SerializedSkinRef>,
}

/// What a check found.
pub struct CheckedSkin {
    player: Entity,
    skin: Result<Box<SerializedSkinRef>, SkinRefusal>,
}

impl SkinJob {
    pub fn check(self) -> CheckedSkin {
        CheckedSkin {
            player: self.player,
            skin: checked(*self.skin).map(Box::new),
        }
    }
}

/// The thread that checks skins, started with the first one and ended with
/// the server. It is given a skin only when it has none.
#[derive(Resource, Default)]
pub struct SkinChecks {
    thread: Option<(UnboundedSender<SkinJob>, UnboundedReceiver<CheckedSkin>)>,
    /// It has a skin, or its answer has not been taken.
    busy: bool,
}

impl SkinChecks {
    fn start() -> Option<(UnboundedSender<SkinJob>, UnboundedReceiver<CheckedSkin>)> {
        let (jobs, mut waiting) = unbounded_channel::<SkinJob>();
        let (done, results) = unbounded_channel();
        std::thread::Builder::new()
            .name("skin-check".into())
            .spawn(move || {
                while let Some(job) = waiting.blocking_recv() {
                    if done.send(job.check()).is_err() {
                        return;
                    }
                }
            })
            .inspect_err(|error| tracing::warn!(%error, "No thread to check skins on"))
            .ok()?;
        Some((jobs, results))
    }

    /// Whether the job was handed over.
    fn submit(&mut self, job: SkinJob) -> bool {
        if self.thread.is_none() {
            self.thread = Self::start();
        }
        let Some((jobs, _)) = &self.thread else {
            return false;
        };
        self.busy = jobs.send(job).is_ok();
        if !self.busy {
            // The thread is gone; the next change starts another.
            self.thread = None;
        }
        self.busy
    }

    /// The answer about the skin the thread has, once it is there.
    fn answer(&mut self) -> Option<CheckedSkin> {
        let answer = self.thread.as_mut()?.1.try_recv();
        match answer {
            Ok(checked) => {
                self.busy = false;
                Some(checked)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                // It ended over that skin; the next change starts another.
                *self = Self::default();
                None
            }
        }
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Checks nobody runs, with the jobs and the way to answer them.
    #[cfg(test)]
    pub fn by_hand() -> (
        Self,
        UnboundedReceiver<SkinJob>,
        UnboundedSender<CheckedSkin>,
    ) {
        let (jobs, waiting) = unbounded_channel();
        let (done, results) = unbounded_channel();
        let checks = Self {
            thread: Some((jobs, results)),
            busy: false,
        };
        (checks, waiting, done)
    }
}

/// Who is still to be sent whose skin, in the order it became due. A pair is
/// in it once: what is sent is the skin the player has by then, so a player
/// that changes again while others wait costs them nothing more.
#[derive(Resource, Default)]
pub struct SkinDeliveries {
    /// `(receiver, player)`.
    due: VecDeque<(Entity, Entity)>,
    waiting: HashSet<(Entity, Entity)>,
    /// Bytes sent over [`SKIN_BYTES_PER_TICK`] in the ticks before.
    over: u64,
}

impl SkinDeliveries {
    /// `receiver` is due `player`'s skin.
    fn owe(&mut self, receiver: Entity, player: Entity) {
        if self.waiting.insert((receiver, player)) {
            self.due.push_back((receiver, player));
        }
    }

    /// Sends what this tick has room for. A receiver whose connection is full
    /// keeps its place among the ones still waiting.
    fn deliver(&mut self, world: &World) {
        let mut sent = std::mem::take(&mut self.over);
        for _ in 0..self.due.len() {
            if sent >= SKIN_BYTES_PER_TICK {
                break;
            }
            let Some(pair) = self.due.pop_front() else {
                break;
            };
            let (receiver, player) = pair;
            let (Some(session), Some(entry)) = (
                world.get::<PlayerSession>(receiver),
                world.get::<RosterEntry>(player),
            ) else {
                // One of them left.
                self.waiting.remove(&pair);
                continue;
            };
            // Looked at before the skin is copied for nothing.
            if session.outbound_tx.capacity() == 0 || !session.send(skin_packet(entry)) {
                self.due.push_back(pair);
                continue;
            }
            self.waiting.remove(&pair);
            sent += entry.0.serialized_skin.encoded_size() as u64;
        }
        self.over = sent.saturating_sub(SKIN_BYTES_PER_TICK);
    }
}

fn skin_packet(entry: &RosterEntry) -> McpePacket {
    McpePacket::from(PlayerSkinPacket {
        uuid: entry.uuid(),
        serialized_skin: entry.0.serialized_skin.clone(),
        localized_new_skin_name: "".into(),
        localized_old_skin_name: "".into(),
    })
}

/// After `player` joined: it and the others are due the large skins their
/// player lists left out ([`RosterEntry::has_large_skin`]).
pub fn owe_large_skins(world: &mut World, player: Entity) {
    let large = |(other, entry): (Entity, &RosterEntry)| (other, entry.has_large_skin());
    let online: Vec<(Entity, bool)> = online(world).into_iter().map(large).collect();
    let own = online.contains(&(player, true));
    let mut deliveries = world.get_resource_or_init::<SkinDeliveries>();
    for (other, large) in online {
        if other == player {
            continue;
        }
        if large {
            deliveries.owe(player, other);
        }
        if own {
            deliveries.owe(other, player);
        }
    }
}

/// A client asks for another skin. Only its size is looked at here.
pub fn change_requested(world: &mut World, player: Entity, packet: PlayerSkinPacket) {
    if world.get::<RosterEntry>(player).map(RosterEntry::uuid) != Some(packet.uuid) {
        tracing::debug!(?player, "Ignoring PlayerSkin for another player");
        return;
    }
    if packet.serialized_skin.encoded_size() > MAX_SKIN_BYTES {
        tracing::debug!(?player, "Ignoring an oversized PlayerSkin");
        return;
    }
    let now = world.resource::<TickCounter>().current;
    let mut player = world.entity_mut(player);
    let since = player
        .get::<WaitingSkin>()
        .map_or(now, |waiting| waiting.since);
    player.insert(WaitingSkin {
        skin: Box::new(packet.serialized_skin),
        since,
    });
}

/// System (exclusive, `NetworkSendSet`): keep the checked skin, send the ones
/// that are due and hand over the next one whose turn has come.
pub fn change_skins(
    world: &mut World,
    waiting: &mut QueryState<(Entity, &WaitingSkin, Option<&NextSkinChange>)>,
) {
    let mut checks = std::mem::take(&mut *world.get_resource_or_init::<SkinChecks>());
    if let Some(CheckedSkin { player, skin }) = checks.answer() {
        match skin {
            // Nothing when the player has left meanwhile.
            Ok(skin) => keep(world, player, *skin),
            Err(refusal) => tracing::debug!(?player, %refusal, "Refused a PlayerSkin"),
        }
    }
    if !checks.is_busy() {
        hand_over_next(world, waiting, &mut checks);
    }
    world.insert_resource(checks);
    let mut deliveries = std::mem::take(&mut *world.get_resource_or_init::<SkinDeliveries>());
    deliveries.deliver(world);
    world.insert_resource(deliveries);
}

/// Hands over the skin whose player has been due the longest, so everyone
/// waits for at most one check of each other player. One skin a tick is
/// enough: sending one of 64 KiB to 16 others takes a tick as well.
fn hand_over_next(
    world: &mut World,
    waiting: &mut QueryState<(Entity, &WaitingSkin, Option<&NextSkinChange>)>,
    checks: &mut SkinChecks,
) {
    let now = world.resource::<TickCounter>().current;
    let longest = waiting
        .iter(world)
        .map(|(player, waiting, next)| (next.map_or(0, |next| next.0).max(waiting.since), player))
        .filter(|(due, _)| *due <= now)
        .min();
    let Some((_, player)) = longest else {
        return;
    };
    let mut entity = world.entity_mut(player);
    let Some(WaitingSkin { skin, .. }) = entity.take::<WaitingSkin>() else {
        return;
    };
    let next = NextSkinChange(now + turn(skin.encoded_size() as u64));
    if checks.submit(SkinJob { player, skin }) {
        // A refused skin takes the turn too: checking it is the cost.
        entity.insert(next);
    }
}

/// Keeps `skin` for later joiners; everyone else online is due it.
fn keep(world: &mut World, player: Entity, skin: SerializedSkinRef) {
    let Some(mut entry) = world.get_mut::<RosterEntry>(player) else {
        return;
    };
    entry.0.serialized_skin = skin;
    let others: Vec<Entity> = online(world)
        .into_iter()
        .map(|(other, _)| other)
        .filter(|other| *other != player)
        .collect();
    let mut deliveries = world.get_resource_or_init::<SkinDeliveries>();
    for other in others {
        deliveries.owe(other, player);
    }
}
