//! The player roster as BDS 1.26.51 announces it.
//!
//! Measured with `tools/bds-sweep/capture.py --pair` (fixtures under
//! `crates/bds-extractor/captures/1.26.51/roster/`):
//!
//! - A joining player gets the sleeping-player `LevelEventGeneric`, a
//!   `PlayerList` holding only itself and the world clock state before
//!   `StartGame` (in its batch), and later in the join a `PlayerList`
//!   holding every online player, itself included. A player counts as online
//!   from that moment: [`OnlineRoster`] reserves its place and colour in the
//!   connection task, before the game loop has spawned it.
//! - Every player already online gets, in this order, the sleeping-player
//!   event with the new count, a `PlayerList` adding the newcomer and an
//!   `UpdateAdventureSettings` (the same settings the join sends), all before
//!   the newcomer's `AddPlayer`.
//! - When a player leaves, everyone else gets the sleeping-player event with
//!   the new count and a `PlayerList` removing it.
//! - A player's colour is the entry of [`PLAYER_COLOURS`] the fewest online
//!   players hold, the earliest one on a tie; it is kept until the player
//!   leaves. Up to 13 players that is the first free colour; the 14th player
//!   starts over at the first.
//!
//! The order of a full `PlayerList` is not stable in BDS (two joins with the
//! same players online listed them differently); unastar lists players in
//! join order.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use bevy_ecs::prelude::{Component, Entity, Resource, World};
use bytes::{BufMut, Bytes, BytesMut};
use jolyne::auth::ClientData;
use jolyne::valentine::types::{
    ActorUniqueId, AdventureSettings, EnumsBuildPlatform, EnumsPlayerListPacketType, MceColor,
    PlayerListPacketEntriesItem, PlayerListPacketPayloadAddEntry,
    PlayerListPacketPayloadAddEntryAction, PlayerListPacketPayloadRemoveEntry,
};
use jolyne::valentine::{
    LevelEventGenericPacket, McpePacket, PlayerListPacket, UpdateAdventureSettingsPacket,
};
use parking_lot::Mutex;
use uuid::Uuid;
use valentine::bedrock::codec::{BedrockCodec, BedrockSized, NbtCompoundBody};

use crate::dimension::ActorRef;
use crate::storage::PlayerData;

/// Player colours (ARGB) in the order BDS 1.26.51 hands them out (21 players
/// online at once in the `twenty-one-players` roster fixture).
pub const PLAYER_COLOURS: [u32; 13] = [
    0xFFED_EDED,
    0xFF54_FFFF,
    0xFFFF_A900,
    0xFFBD_EC9F,
    0xFFFD_FDAE,
    0xFFFF_54FF,
    0xFFA9_A9A9,
    0xFFA6_C3FF,
    0xFF54_FF54,
    0xFFE6_7B78,
    0xFF81_A5FF,
    0xFFFF_FF54,
    0xFF19_BD9F,
];

/// The largest skin a join's player lists carry, in bytes on the wire: twice
/// a 128 by 128 one. With 100 players online that is 12.5 MiB in one tick.
const MAX_LISTED_SKIN_BYTES: usize = 128 * 1024;

/// `LevelEventGeneric` id of the sleeping-player count.
pub const LEVEL_EVENT_SLEEPING_PLAYERS: i32 = 9801;

/// A player's `PlayerList` entry, built once at join from its login.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct RosterEntry(pub Box<PlayerListPacketPayloadAddEntry>);

impl RosterEntry {
    /// The entry of a player from its identity and login client data. It
    /// checks and writes the skin, which can take a tenth of a second: the
    /// connection task builds it, never the game loop.
    pub fn new(
        uuid: Uuid,
        unique_id: i64,
        name: &str,
        xuid: Option<&str>,
        client: &ClientData,
        colour: u32,
    ) -> Self {
        Self(Box::new(PlayerListPacketPayloadAddEntry {
            action: PlayerListPacketPayloadAddEntryAction::Add,
            uuid,
            actor_unique_id: ActorUniqueId {
                actor_unique_id: unique_id,
            },
            player_name: name.into(),
            xblxuid: xuid.unwrap_or_default().into(),
            // Not the client's to claim, and nothing here knows it.
            play_fab_id: "".into(),
            platform_online_id: client.platform_online_id.as_str().into(),
            build_platform: build_platform(client.device_os),
            serialized_skin: login_skin(client),
            is_teacher: false,
            is_host: false,
            is_sub_client: false,
            player_color: MceColor {
                color: colour as i32,
            },
        }))
    }

    pub fn uuid(&self) -> Uuid {
        self.0.uuid
    }

    pub fn unique_id(&self) -> i64 {
        self.0.actor_unique_id.actor_unique_id
    }

    /// Whether the skin is too large to be copied into the player lists of a
    /// join, which are built in one tick.
    pub fn has_large_skin(&self) -> bool {
        self.0.serialized_skin.encoded_size() > MAX_LISTED_SKIN_BYTES
    }

    /// The entry as a joining player and the ones online are sent it: with a
    /// plain skin instead of a large one, which follows in a `PlayerSkin`
    /// (`appearance::skin::owe_large_skins`).
    fn listed(&self) -> Box<PlayerListPacketPayloadAddEntry> {
        if !self.has_large_skin() {
            return self.0.clone();
        }
        let entry = &*self.0;
        Box::new(PlayerListPacketPayloadAddEntry {
            action: PlayerListPacketPayloadAddEntryAction::Add,
            uuid: entry.uuid,
            actor_unique_id: entry.actor_unique_id.clone(),
            player_name: entry.player_name.clone(),
            xblxuid: entry.xblxuid.clone(),
            play_fab_id: entry.play_fab_id.clone(),
            platform_online_id: entry.platform_online_id.clone(),
            build_platform: entry.build_platform,
            serialized_skin: plain(),
            is_teacher: entry.is_teacher,
            is_host: entry.is_host,
            is_sub_client: entry.is_sub_client,
            player_color: entry.player_color.clone(),
        })
    }

    pub fn colour(&self) -> u32 {
        self.0.player_color.color as u32
    }
}

/// The colour a joining player gets while the online players hold `taken`:
/// the least-held colour, the earliest in [`PLAYER_COLOURS`] on a tie.
pub fn free_colour(taken: impl IntoIterator<Item = u32>) -> u32 {
    let taken: Vec<u32> = taken.into_iter().collect();
    PLAYER_COLOURS
        .into_iter()
        .min_by_key(|colour| taken.iter().filter(|held| *held == colour).count())
        .expect("the palette is not empty")
}

/// Who counts as online, shared by the connection tasks and the game loop:
/// each session's colour, from the moment its join reaches `StartGame` until
/// the player leaves. BDS counts a joining player (and has given it a colour)
/// before `StartGame`, so the place is reserved there, off the game thread.
///
/// It also knows which session plays with which account ([`Self::lease`]).
#[derive(Resource, Debug, Clone, Default)]
pub struct OnlineRoster(Arc<Mutex<Accounts>>);

#[derive(Debug, Default)]
struct Accounts {
    colours: BTreeMap<u64, u32>,
    /// The session each account is joining, playing or leaving with.
    accounts: HashMap<Uuid, u64>,
    /// What accounts left with that no save has written yet
    /// ([`OnlineRoster::leave_behind`]).
    left: HashMap<Uuid, Arc<PlayerData>>,
}

impl OnlineRoster {
    /// Reserves `session`'s place: the [`free_colour`] among everyone online
    /// and the number online, `session` included. Dropping the reservation
    /// before [`Reservation::keep`] gives the place back (a join that failed
    /// before the game loop took it over).
    pub fn reserve(&self, session: u64) -> Reservation {
        let (colour, online) = self.join(session);
        Reservation {
            roster: self.clone(),
            session,
            colour,
            online,
            kept: false,
        }
    }

    /// `session`'s colour and the number online, reserving its place when it
    /// has none yet.
    pub fn join(&self, session: u64) -> (u32, usize) {
        let colours = &mut self.0.lock().colours;
        let colour = match colours.get(&session) {
            Some(colour) => *colour,
            None => {
                let colour = free_colour(colours.values().copied());
                colours.insert(session, colour);
                colour
            }
        };
        (colour, colours.len())
    }

    /// Gives `session`'s place, colour and account back (it left); returns how
    /// many stay online. What a leaving player has is left behind
    /// ([`Self::leave_behind`]) or saved before this: its account may join
    /// again from here on.
    pub fn leave(&self, session: u64) -> usize {
        let mut online = self.0.lock();
        online.accounts.retain(|_, holder| *holder != session);
        online.colours.remove(&session);
        online.colours.len()
    }

    /// Leases `account` to `session`, or `None` while another session has it.
    ///
    /// A join takes the lease before it reads the player's record, and the
    /// game loop gives it back ([`Self::leave`]) once the leaving player's
    /// record is where the next join finds it ([`AccountLease::left_behind`]).
    /// So an account is in the world once, and no record is
    /// read that a session still playing or being saved is about to replace:
    /// either would double everything the player carries. Dropping the lease
    /// before [`AccountLease::keep`] gives the account back.
    pub fn lease(&self, session: u64, account: Uuid) -> Option<AccountLease> {
        match self.0.lock().accounts.entry(account) {
            Entry::Occupied(_) => return None,
            Entry::Vacant(free) => {
                free.insert(session);
            }
        }
        Some(AccountLease {
            roster: self.clone(),
            session,
            account,
            kept: false,
        })
    }

    /// `account` left with `record`, which waits here until an autosave pass
    /// has written it together with the chunks it gave to and took from.
    pub fn leave_behind(&self, account: Uuid, record: PlayerData) {
        self.0.lock().left.insert(account, Arc::new(record));
    }

    /// `account` plays again: what it left with is in the world, and storage
    /// gets it from there.
    pub fn take_up(&self, account: Uuid) {
        self.0.lock().left.remove(&account);
    }

    /// Everything that accounts left behind.
    pub fn left_behind(&self) -> Vec<(Uuid, Arc<PlayerData>)> {
        let online = self.0.lock();
        let left = online.left.iter();
        left.map(|(account, record)| (*account, record.clone()))
            .collect()
    }

    /// How many accounts left something behind.
    pub fn left_behind_count(&self) -> usize {
        self.0.lock().left.len()
    }

    /// Storage has `record` now. What `account` left with since stays.
    pub fn written(&self, account: Uuid, record: &Arc<PlayerData>) {
        let left = &mut self.0.lock().left;
        if left
            .get(&account)
            .is_some_and(|waiting| Arc::ptr_eq(waiting, record))
        {
            left.remove(&account);
        }
    }

    /// How many players are online, joining ones included.
    pub fn len(&self) -> usize {
        self.0.lock().colours.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A place in the [`OnlineRoster`] held by a join in progress.
#[derive(Debug)]
pub struct Reservation {
    roster: OnlineRoster,
    session: u64,
    colour: u32,
    online: usize,
    kept: bool,
}

impl Reservation {
    pub fn colour(&self) -> u32 {
        self.colour
    }

    /// How many were online when the place was reserved, this one included.
    pub fn online(&self) -> usize {
        self.online
    }

    /// The game loop has the player now; its leave gives the place back.
    pub fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if !self.kept {
            self.roster.leave(self.session);
        }
    }
}

/// An account held by a join in progress ([`OnlineRoster::lease`]).
#[derive(Debug)]
pub struct AccountLease {
    roster: OnlineRoster,
    session: u64,
    account: Uuid,
    kept: bool,
}

impl AccountLease {
    /// What the account left with, while storage does not have it yet: newer
    /// than its stored record.
    pub fn left_behind(&self) -> Option<Arc<PlayerData>> {
        self.roster.0.lock().left.get(&self.account).cloned()
    }

    /// The game loop has the player now; its leave gives the account back.
    pub fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for AccountLease {
    fn drop(&mut self) {
        if self.kept {
            return;
        }
        let accounts = &mut self.roster.0.lock().accounts;
        if accounts.get(&self.account) == Some(&self.session) {
            accounts.remove(&self.account);
        }
    }
}

/// The packets BDS 1.26.51 sends a joining player before `StartGame`, in its
/// order (member join fixtures `00011`-`00013`): the sleeping-player count
/// (`StartGameWorldState::sleeping_players`, the joining player included),
/// the player's own `PlayerList` entry and the world clock state.
pub fn before_start_game(
    sleepers: SleepingPlayers,
    own: &RosterEntry,
    time: crate::world::rules::WorldTime,
) -> Vec<McpePacket> {
    vec![
        McpePacket::from(LevelEventGenericPacket::from(sleepers)),
        McpePacket::from(add_packet([own])),
        McpePacket::from(crate::world::clock::clock_state_packet(time)),
    ]
}

/// A player online, in whatever dimension.
#[derive(Clone, Copy)]
pub struct Online<'w> {
    /// The world the player is in. If that is not the current one, it holds
    /// the player's components but no server-wide resource.
    pub world: &'w World,
    pub player: Entity,
    pub entry: &'w RosterEntry,
}

impl Online<'_> {
    pub fn actor(&self) -> ActorRef {
        ActorRef::of(self.world, self.player)
    }
}

/// Every online player with its entry, in join order (unique ids are
/// handed out in session order).
pub fn online(world: &World) -> Vec<Online<'_>> {
    let mut online = Vec::new();
    for world in crate::dimension::worlds(world) {
        if let Some(mut query) = world.try_query::<(Entity, &RosterEntry)>() {
            online.extend(query.iter(world).map(|(player, entry)| Online {
                world,
                player,
                entry,
            }));
        }
    }
    online.sort_by_key(|online| (online.entry.unique_id(), online.player));
    online
}

/// A `PlayerList` adding `entries`, in the given order.
pub fn add_packet<'a>(entries: impl IntoIterator<Item = &'a RosterEntry>) -> PlayerListPacket {
    PlayerListPacket {
        entries: entries
            .into_iter()
            .map(|entry| PlayerListPacketEntriesItem::AddEntry(entry.0.clone()))
            .collect(),
    }
}

/// The `PlayerList` of a join adding `entries`, in the given order, without
/// the large skins of anyone but `own` ([`RosterEntry::listed`]): its client
/// would show itself plain.
pub fn join_list<'a>(
    entries: impl IntoIterator<Item = &'a RosterEntry>,
    own: Option<Uuid>,
) -> PlayerListPacket {
    let listed = |entry: &RosterEntry| {
        if Some(entry.uuid()) == own {
            entry.0.clone()
        } else {
            entry.listed()
        }
    };
    PlayerListPacket {
        entries: entries
            .into_iter()
            .map(|entry| PlayerListPacketEntriesItem::AddEntry(listed(entry)))
            .collect(),
    }
}

/// A `PlayerList` removing the player `uuid`.
pub fn remove_packet(uuid: Uuid) -> PlayerListPacket {
    PlayerListPacket {
        entries: vec![PlayerListPacketEntriesItem::RemoveEntry(
            PlayerListPacketPayloadRemoveEntry {
                action: EnumsPlayerListPacketType::Remove,
                uuid,
            },
        )],
    }
}

/// The counts a sleeping-players event carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SleepingPlayers {
    /// `overworldPlayerCount`: the sleepers needed.
    pub needed: i32,
    /// `sleepingPlayerCount`.
    pub sleeping: i32,
}

/// A `LevelEventGeneric` that is not a well-formed sleeping-players event.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not a sleeping-players event: {0}")]
pub struct NotSleepingPlayers(&'static str);

/// Tests read the counts back from the events the server sent.
#[cfg(test)]
impl TryFrom<&LevelEventGenericPacket> for SleepingPlayers {
    type Error = NotSleepingPlayers;

    /// Reads the int tags the event is written with.
    fn try_from(event: &LevelEventGenericPacket) -> Result<Self, Self::Error> {
        use bytes::Buf;
        if event.event_id != LEVEL_EVENT_SLEEPING_PLAYERS {
            return Err(NotSleepingPlayers("another event id"));
        }
        let mut body = event.__ctd__.0.clone();
        let (mut needed, mut sleeping) = (None, None);
        loop {
            if !body.has_remaining() {
                return Err(NotSleepingPlayers("no end tag"));
            }
            match body.get_u8() {
                0 => break,
                3 => {}
                _ => return Err(NotSleepingPlayers("a tag that is not an int")),
            }
            let len = valentine::bedrock::codec::VarUInt::decode(&mut body, ())
                .map_err(|_| NotSleepingPlayers("a bad name length"))?
                .0 as usize;
            if body.remaining() < len {
                return Err(NotSleepingPlayers("a cut name"));
            }
            let name = body.split_to(len);
            let value = valentine::bedrock::codec::ZigZag32::decode(&mut body, ())
                .map_err(|_| NotSleepingPlayers("a bad value"))?
                .0;
            match &name[..] {
                b"overworldPlayerCount" => needed = Some(value),
                b"sleepingPlayerCount" => sleeping = Some(value),
                _ => {}
            }
        }
        match (needed, sleeping) {
            (Some(needed), Some(sleeping)) => Ok(Self { needed, sleeping }),
            _ => Err(NotSleepingPlayers("a count is missing")),
        }
    }
}

/// The sleeping-player event with these counts.
#[cfg(test)]
pub fn sleeping_players(needed: i32, sleeping: i32) -> LevelEventGenericPacket {
    SleepingPlayers { needed, sleeping }.into()
}

/// The sleeping-player event: how many players must sleep for the night to
/// pass (`player_life::sleep::sleepers_needed`) and how many sleep.
/// `ableToSleep` is 1 in every BDS capture, day or night.
impl From<SleepingPlayers> for LevelEventGenericPacket {
    fn from(SleepingPlayers { needed, sleeping }: SleepingPlayers) -> Self {
        let mut body = BytesMut::new();
        // Network NBT compound body: int tags in name order, then TAG_End.
        for (name, value) in [
            ("ableToSleep", 1),
            ("overworldPlayerCount", needed),
            ("sleepingPlayerCount", sleeping),
        ] {
            body.put_u8(3);
            valentine::bedrock::codec::VarUInt(name.len() as u32)
                .encode(&mut body)
                .expect("writing to a buffer cannot fail");
            body.put_slice(name.as_bytes());
            valentine::bedrock::codec::ZigZag32(value)
                .encode(&mut body)
                .expect("writing to a buffer cannot fail");
        }
        body.put_u8(0);
        LevelEventGenericPacket {
            event_id: LEVEL_EVENT_SLEEPING_PLAYERS,
            __ctd__: NbtCompoundBody(Bytes::from(body)),
        }
    }
}

/// The adventure settings BDS sends with every join, to the joining player
/// and to everyone already online. Name tags are off although the
/// `showTags` game rule is on, and changing `pvp` or `showTags` does not
/// resend them (docs/quirks/bds.md).
pub fn adventure_settings() -> UpdateAdventureSettingsPacket {
    UpdateAdventureSettingsPacket {
        adventure_settings: AdventureSettings {
            no_pv_m: false,
            no_mv_p: false,
            immutable_world: false,
            show_name_tags: false,
            auto_jump: true,
        },
    }
}

/// The build platform for a login's `DeviceOS`: both use the same numbers.
pub fn build_platform(device_os: i32) -> EnumsBuildPlatform {
    EnumsBuildPlatform::decode(&mut &device_os.to_le_bytes()[..], ())
        .expect("every i32 decodes to a build platform")
}

mod skin;
pub(crate) use skin::float_text;
pub use skin::{MAX_SKIN_BYTES, SkinRefusal, checked, login_skin, plain, written_geometry};

#[cfg(test)]
mod probe_tests;
#[cfg(test)]
mod tests;
