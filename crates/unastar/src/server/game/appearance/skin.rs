//! Changing a skin during play (`PlayerSkin`).
//!
//! The skin a client sends passes the same check as a login's
//! ([`roster::checked`](crate::server::game::roster::checked)), which also
//! writes it the way BDS 1.26.51 forwards a login's skin. It is then kept in
//! the player's list entry for later joiners and sent to every other player,
//! whose player lists hold the old one.
//!
//! What a change can cost (decision 0096):
//!
//! - **The game loop** only looks at the size. One thread checks one skin at
//!   a time for the whole server ([`SkinChecks`]).
//! - **The checking thread:** a player gets one skin checked every
//!   [`SKIN_CHANGE_TICKS`], a refused one too. The newest skin sent meanwhile
//!   waits for its turn; older ones are forgotten.
//! - **The others' connections:** a shown skin goes to everyone online, so
//!   the next one waits until it is paid off at [`SKIN_BYTES_PER_TICK`].
//!
//! No capture has a `PlayerSkin`: who gets it, the two names in it (sent
//! empty here) and BDS's limits are not measured.

use bevy_ecs::prelude::*;
use jolyne::valentine::types::SerializedSkinRef;
use jolyne::valentine::{McpePacket, PlayerSkinPacket};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use valentine::bedrock::codec::BedrockSized;

use crate::ecs::resources::TickCounter;
use crate::entity::components::PlayerSession;
use crate::server::game::roster::{MAX_SKIN_BYTES, RosterEntry, SkinRefusal, checked, online};

/// Ticks between two skin changes of a player (ten seconds).
pub const SKIN_CHANGE_TICKS: u64 = 200;
/// Skin bytes the server sends to players per tick, over all changes (20 MiB
/// a second). A 64 KiB skin shown to 100 players takes seven ticks.
pub const SKIN_BYTES_PER_TICK: u64 = 1024 * 1024;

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
/// the server. At most one skin per player online is in it.
#[derive(Resource, Default)]
pub struct SkinChecks {
    thread: Option<(UnboundedSender<SkinJob>, UnboundedReceiver<CheckedSkin>)>,
    /// Bytes of shown skins the connections are still paying off.
    owed: u64,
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

    /// The next checked skin, once the ones before it are paid off.
    fn next(&mut self) -> Option<CheckedSkin> {
        if self.owed > 0 {
            return None;
        }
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
            owed: 0,
        };
        (checks, waiting, done)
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
    world
        .entity_mut(player)
        .insert(WaitingSkin(Box::new(packet.serialized_skin)));
}

/// The players whose waiting skin may be next.
type Waiting = (With<WaitingSkin>, Without<CheckingSkin>);

/// System (exclusive, `NetworkSendSet`): show the checked skins and hand over
/// the waiting ones whose turn has come.
pub fn change_skins(
    world: &mut World,
    waiting: &mut QueryState<(Entity, Option<&NextSkinChange>), Waiting>,
) {
    let mut checks = std::mem::take(&mut *world.get_resource_or_init::<SkinChecks>());
    checks.owed = checks.owed.saturating_sub(SKIN_BYTES_PER_TICK);
    while let Some(CheckedSkin { player, skin }) = checks.next() {
        // The player may have left meanwhile.
        let Ok(mut entity) = world.get_entity_mut(player) else {
            continue;
        };
        entity.remove::<CheckingSkin>();
        match skin {
            Ok(skin) => checks.owed += show(world, player, *skin),
            Err(refusal) => tracing::debug!(?player, %refusal, "Refused a PlayerSkin"),
        }
    }
    let now = world.resource::<TickCounter>().current;
    let due: Vec<Entity> = waiting
        .iter(world)
        .filter(|(_, next)| next.is_none_or(|next| next.0 <= now))
        .map(|(player, _)| player)
        .collect();
    for player in due {
        let mut entity = world.entity_mut(player);
        let Some(WaitingSkin(skin)) = entity.take::<WaitingSkin>() else {
            continue;
        };
        if checks.submit(SkinJob { player, skin }) {
            // A refused skin takes the turn too: checking it is the cost.
            entity.insert((CheckingSkin, NextSkinChange(now + SKIN_CHANGE_TICKS)));
        }
    }
    world.insert_resource(checks);
}

/// Keeps `skin` for later joiners and sends it to everyone else online;
/// returns the bytes that takes.
fn show(world: &mut World, player: Entity, skin: SerializedSkinRef) -> u64 {
    let Some(mut entry) = world.get_mut::<RosterEntry>(player) else {
        return 0;
    };
    entry.0.serialized_skin = skin.clone();
    let size = skin.encoded_size() as u64;
    let packet = McpePacket::from(PlayerSkinPacket {
        uuid: entry.uuid(),
        serialized_skin: skin,
        localized_new_skin_name: "".into(),
        localized_old_skin_name: "".into(),
    });
    let mut sent = 0;
    for (other, _) in online(world) {
        if other != player
            && let Some(session) = world.get::<PlayerSession>(other)
            && session.send(packet.clone())
        {
            sent += size;
        }
    }
    sent
}
