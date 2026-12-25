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
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use valentine::bedrock::codec::BedrockSized;

use crate::dimension::{ActorRef, OnlinePlayers};
use crate::ecs::resources::TickCounter;
use crate::entity::components::PlayerSession;
use crate::network::SessionId;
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
pub struct WaitingSkin(Box<SerializedSkinRef>);

/// A skin of the player is being checked.
#[derive(Component)]
#[component(storage = "SparseSet")]
pub struct CheckingSkin;

/// The tick from which a player may change its skin again.
#[derive(Component, Debug, Clone, Copy)]
pub struct NextSkinChange(u64);

/// A skin to check for a player.
pub struct SkinJob {
    player: SessionId,
    skin: Box<SerializedSkinRef>,
}

/// What a check found.
pub struct CheckedSkin {
    player: SessionId,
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
/// the server. At most one skin per player online is in it.
#[derive(Resource, Default)]
pub struct SkinChecks {
    thread: Option<(UnboundedSender<SkinJob>, UnboundedReceiver<CheckedSkin>)>,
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
        let handed_over = jobs.send(job).is_ok();
        if !handed_over {
            // The thread is gone; the next change starts another.
            self.thread = None;
        }
        handed_over
    }

    /// The next checked skin.
    fn next(&mut self) -> Option<CheckedSkin> {
        self.thread.as_mut()?.1.try_recv().ok()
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
        };
        (checks, waiting, done)
    }
}

/// Who is still to be sent whose skin, in the order it became due. A pair is
/// in it once: what is sent is the skin the player has by then, so a player
/// that changes again while others wait costs them nothing more. Neither does
/// a change of dimension: the sessions stay.
#[derive(Resource, Default)]
pub struct SkinDeliveries {
    /// `(receiver, player)`.
    due: VecDeque<(SessionId, SessionId)>,
    waiting: HashSet<(SessionId, SessionId)>,
    /// Bytes sent over [`SKIN_BYTES_PER_TICK`] in the ticks before.
    over: u64,
}

impl SkinDeliveries {
    /// `receiver` is due `player`'s skin.
    fn owe(&mut self, receiver: SessionId, player: SessionId) {
        if self.waiting.insert((receiver, player)) {
            self.due.push_back((receiver, player));
        }
    }

    /// Sends what this tick has room for. A receiver whose connection is full
    /// keeps its place among the ones still waiting.
    fn deliver(&mut self, world: &World) {
        let online = world.resource::<OnlinePlayers>();
        let actor = |session| online.get(session)?.get(world);
        let mut sent = std::mem::take(&mut self.over);
        for _ in 0..self.due.len() {
            if sent >= SKIN_BYTES_PER_TICK {
                break;
            }
            let Some(pair) = self.due.pop_front() else {
                break;
            };
            let (receiver, player) = pair;
            let (receiver, player) = (actor(receiver), actor(player));
            let (Some(session), Some(entry)) = (
                receiver.as_ref().and_then(EntityRef::get::<PlayerSession>),
                player.as_ref().and_then(EntityRef::get::<RosterEntry>),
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
    let Some(player) = session_of(world, player) else {
        return;
    };
    let online = online_sessions(world);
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

/// The session of a player of the current dimension.
fn session_of(world: &World, player: Entity) -> Option<SessionId> {
    Some(world.get::<PlayerSession>(player)?.session_id)
}

/// Everyone online, and whether its skin is a large one.
fn online_sessions(world: &World) -> Vec<(SessionId, bool)> {
    online(world)
        .into_iter()
        .filter_map(|other| {
            let session = session_of(other.world, other.player)?;
            Some((session, other.entry.has_large_skin()))
        })
        .collect()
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
    world
        .entity_mut(player)
        .insert(WaitingSkin(Box::new(packet.serialized_skin)));
}

/// The players whose waiting skin may be next.
type Waiting = (With<WaitingSkin>, Without<CheckingSkin>);

/// System (exclusive, `NetworkSendSet`): keep the checked skins, send the ones
/// that are due and hand over the waiting ones whose turn has come. Checks and
/// deliveries are the server's: the home dimension does them for all, the
/// waiting skins are those of the dimension's players.
pub fn change_skins(
    world: &mut World,
    waiting: &mut QueryState<(Entity, Option<&NextSkinChange>), Waiting>,
) {
    let home = crate::dimension::is_home(world);
    let mut checks = std::mem::take(&mut *world.get_resource_or_init::<SkinChecks>());
    while home && let Some(CheckedSkin { player, skin }) = checks.next() {
        // The player may have left meanwhile.
        let actor = world.resource::<OnlinePlayers>().get(player);
        let _ = actor.and_then(|actor| {
            actor.within(world, |world, entity| {
                world.entity_mut(entity).remove::<CheckingSkin>();
                match skin {
                    Ok(skin) => keep(world, entity, *skin),
                    Err(refusal) => tracing::debug!(player, %refusal, "Refused a PlayerSkin"),
                }
            })
        });
    }
    let now = world.resource::<TickCounter>().current;
    let due: Vec<Entity> = waiting
        .iter(world)
        .filter(|(_, next)| next.is_none_or(|next| next.0 <= now))
        .map(|(player, _)| player)
        .collect();
    for player in due {
        let Some(session) = session_of(world, player) else {
            continue;
        };
        let mut entity = world.entity_mut(player);
        let Some(WaitingSkin(skin)) = entity.take::<WaitingSkin>() else {
            continue;
        };
        let next = NextSkinChange(now + turn(skin.encoded_size() as u64));
        if checks.submit(SkinJob {
            player: session,
            skin,
        }) {
            // A refused skin takes the turn too: checking it is the cost.
            entity.insert((CheckingSkin, next));
        }
    }
    world.insert_resource(checks);
    if !home {
        return;
    }
    let mut deliveries = std::mem::take(&mut *world.get_resource_or_init::<SkinDeliveries>());
    deliveries.deliver(world);
    world.insert_resource(deliveries);
}

/// Keeps `skin` for later joiners; everyone else online is due it.
fn keep(world: &mut World, player: Entity, skin: SerializedSkinRef) {
    let Some(session) = session_of(world, player) else {
        return;
    };
    let Some(mut entry) = world.get_mut::<RosterEntry>(player) else {
        return;
    };
    entry.0.serialized_skin = skin;
    let others = online_sessions(world);
    let mut deliveries = world.get_resource_or_init::<SkinDeliveries>();
    for (other, _) in others {
        if other != session {
            deliveries.owe(other, session);
        }
    }
}
