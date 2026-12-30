//! The locator bar: where the other players are, for each player's screen.
//!
//! Two packets, replayed against BDS 1.26.51
//! (`testdata/bds-1.26.51-locator-bar.json`, made by
//! `tools/bds-sweep/screen_fixture.py`):
//!
//! - `LocatorBar` gives a player one waypoint per other player. It is added
//!   with every field, under an id that is new for each viewer and each join,
//!   in the colour the player list has; later only what changed is sent, each
//!   field announced by a bit of the update flag; it is removed when the
//!   player leaves.
//! - `PlayerLocation` tells the coordinates of a player whose waypoint the
//!   client does not move itself, and takes them back ("hide") once the player
//!   can no longer be located.
//!
//! The rules:
//!
//! - The dot and its size follow the distance between the eyes, in three
//!   dimensions ([`Dot`]).
//! - A client moves the waypoint of a player it is sent as an actor itself
//!   (`client_position_authority`); the server sends no positions then.
//! - A position is sent again once it lies more than [`RESEND_DEGREES`] beside
//!   the last one sent, as the viewer sees it now. The two packets remember
//!   what they sent separately.
//! - Spectators and dead players stay on the bar, invisible. So do players that
//!   sneak, are invisible or wear a mob head or a carved pumpkin: that they are
//!   hidden is from Mojang's changelog of Bedrock 1.21.90.
//!
//! BDS places a player that never played before only once it has spawned; for
//! about half a second its waypoint stands at y 32769.62 over the spawn point.
//! Here a player has its place when it joins, so its waypoint starts there.
//!
//! Provisional, because no recording settles it: that the players the changelog
//! names are hidden with the same packets as spectators, the exact thresholds between
//! the dots (recorded on either side: 118.9 and 129.8 blocks, 228.7 and 231.3,
//! 304 and 361), that a player in sight but 128 blocks above or
//! below is moved by the server (recorded: 361 blocks above), and that
//! `/gamerule playerwaypoints off` removes the waypoints.

use std::cell::OnceCell;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::{
    ActorUniqueId, DimensionType, EnumsPlayerLocationPacketPayloadType,
    EnumsServerWaypointGroupAction as Action, LocatorBarWaypointPayload, MceColor,
    PlayerLocationPacketLocation, PlayerLocationPacketPayloadCoordinatesLocation,
    PlayerLocationPacketPayloadHiddenLocation, PlayerLocationPacketPayloadHiddenLocationPacketType,
    ServerWaypointPayload, Vec2, Vec3, WaypointGroupWaypointHandle, WorldPosition,
};
use jolyne::valentine::{LocatorBarPacket, McpePacket, PlayerLocationPacket};
use unastar_data::game_rules::GameRuleValue;
use uuid::Uuid;

use super::roster::{PLAYER_COLOURS, RosterEntry};
use crate::entity::components::{
    ArmourInventory, EffectType, Effects, GameMode, Health, Player, PlayerSession, PlayerState,
    Position, RuntimeEntityId,
};
use crate::entity::send_range::{chunk_of, in_range};
use crate::network::outbound::{Outbound, SharedPacket};
use crate::world::ecs::ChunkManager;
use crate::world::rules::GameRules;

/// Bits of a waypoint's update flag: which fields it carries.
mod field {
    pub const POSITION: u32 = 1;
    pub const VISIBLE: u32 = 1 << 1;
    pub const TEXTURE: u32 = 1 << 2;
    pub const ICON_SIZE: u32 = 1 << 3;
    pub const COLOUR: u32 = 1 << 4;
    pub const CLIENT_AUTHORITY: u32 = 1 << 5;
    pub const ALL: u32 = POSITION | VISIBLE | TEXTURE | ICON_SIZE | COLOUR | CLIENT_AUTHORITY;
}

/// How far a position moves, seen from the viewer, before it is sent again.
/// Fitted: 7 recorded updates of a falling player at 134 to 234 blocks each
/// went out on the first input past an angle between 3.945 and 4.118.
const RESEND_DEGREES: f64 = 4.0;

/// `playerWaypoints`: 0 is `off`, 1 `everyone`.
const WAYPOINTS_RULE: &str = "playerWaypoints";

/// The icon of a waypoint, by distance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dot {
    Near,
    Middle,
    Far,
    Farthest,
}

impl Dot {
    fn at(distance: f64) -> Self {
        match distance {
            d if d < 128.0 => Self::Near,
            d if d < 230.0 => Self::Middle,
            d if d < 332.0 => Self::Far,
            _ => Self::Farthest,
        }
    }

    const fn texture(self) -> &'static str {
        match self {
            Self::Near => "textures/ui/locator_bar_dot_0",
            Self::Middle => "textures/ui/locator_bar_dot_1",
            Self::Far => "textures/ui/locator_bar_dot_2",
            Self::Farthest => "textures/ui/locator_bar_dot_3",
        }
    }

    const fn size(self) -> f32 {
        match self {
            Self::Near | Self::Middle => 1.0,
            Self::Far => 0.6,
            Self::Farthest => 0.2,
        }
    }
}

/// A player as the bars of the others need it.
#[derive(Debug)]
struct Located {
    player: Entity,
    unique_id: i64,
    colour: u32,
    eyes: DVec3,
    chunk: (i32, i32),
    dimension: i32,
    visible: bool,
    /// Its `PlayerLocation` this tick, made for the first viewer that is due it.
    location: OnceCell<SharedPacket>,
}

impl Located {
    /// Where it is, or that it is hidden: the same for every viewer.
    fn location(&self) -> Outbound {
        let location = self.location.get_or_init(|| {
            SharedPacket::new(location_packet(
                self.unique_id,
                self.visible.then_some(self.eyes),
            ))
        });
        location.into()
    }
}

/// What a client was last told with `PlayerLocation`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Coordinates {
    Untold,
    Hidden,
    At(DVec3),
}

/// What a client was last told about one other player.
#[derive(Debug, Clone, Copy)]
struct Waypoint {
    handle: Uuid,
    coordinates: Coordinates,
    position: DVec3,
    dimension: i32,
    visible: bool,
    dot: Dot,
    client_moves_it: bool,
}

/// The waypoints on one player's locator bar, in the order the players were last gone
/// through: every tick compares all of them, for every player.
#[derive(Component, Debug, Default)]
pub struct LocatorBar(Vec<(Entity, Waypoint)>);

/// Whether `now` lies more than [`RESEND_DEGREES`] beside `told`, seen from
/// `eyes`. `cosine` is that angle's.
fn moved_beside(eyes: DVec3, told: DVec3, now: DVec3, cosine: f64) -> bool {
    let (told, now) = (told - eyes, now - eyes);
    told.dot(now) < cosine * told.length() * now.length()
}

fn vec3(position: DVec3) -> Vec3 {
    Vec3 {
        x: position.x as f32,
        y: position.y as f32,
        z: position.z as f32,
    }
}

/// `target`'s coordinates; `None` hides them.
fn location_packet(target: i64, position: Option<DVec3>) -> McpePacket {
    let location = match position {
        Some(position) => PlayerLocationPacketLocation::CoordinatesLocation(
            PlayerLocationPacketPayloadCoordinatesLocation {
                packet_type: EnumsPlayerLocationPacketPayloadType::PlayerLocationCoordinates,
                position: vec3(position),
            },
        ),
        None => PlayerLocationPacketLocation::HiddenLocation(
            PlayerLocationPacketPayloadHiddenLocation {
                packet_type:
                    PlayerLocationPacketPayloadHiddenLocationPacketType::PlayerLocationHide,
            },
        ),
    };
    PlayerLocationPacket {
        target_actor_id: ActorUniqueId {
            actor_unique_id: target,
        },
        location,
    }
    .into()
}

impl Waypoint {
    /// The waypoint of `target` as the viewer has it now, with nothing told yet.
    fn new(target: &Located, dot: Dot, client_moves_it: bool) -> Self {
        Self {
            handle: Uuid::new_v4(),
            coordinates: Coordinates::Untold,
            position: target.eyes,
            dimension: target.dimension,
            visible: target.visible,
            dot,
            client_moves_it,
        }
    }

    fn payload(&self, action: Action, fields: u32) -> LocatorBarWaypointPayload {
        let has = |field: u32| fields & field != 0;
        LocatorBarWaypointPayload {
            group_handle: WaypointGroupWaypointHandle { uuid: self.handle },
            server_waypoint_payload: ServerWaypointPayload {
                update_flag: fields,
                is_visible: has(field::VISIBLE).then_some(self.visible),
                world_position: has(field::POSITION).then(|| WorldPosition {
                    position: vec3(self.position),
                    dimension_type: DimensionType {
                        value: self.dimension,
                    },
                }),
                texture_path: has(field::TEXTURE).then(|| self.dot.texture().into()),
                icon_size: has(field::ICON_SIZE).then(|| Vec2 {
                    x: self.dot.size(),
                    y: self.dot.size(),
                }),
                color: None,
                client_position_authority: has(field::CLIENT_AUTHORITY)
                    .then_some(self.client_moves_it),
                actor_unique_id: None,
            },
            action_flag: action,
        }
    }

    fn added(&self, target: &Located) -> LocatorBarWaypointPayload {
        let mut added = self.payload(Action::Add, field::ALL);
        added.server_waypoint_payload.color = Some(MceColor {
            color: target.colour as i32,
        });
        added.server_waypoint_payload.actor_unique_id = Some(ActorUniqueId {
            actor_unique_id: target.unique_id,
        });
        added
    }

    /// The `PlayerLocation` due for `target`, if any.
    fn locate(&mut self, eyes: DVec3, target: &Located, cosine: f64) -> Option<Outbound> {
        if !target.visible {
            let told = matches!(self.coordinates, Coordinates::At(_));
            return told.then(|| {
                self.coordinates = Coordinates::Hidden;
                target.location()
            });
        }
        let due = !self.client_moves_it
            && match self.coordinates {
                Coordinates::Untold | Coordinates::Hidden => true,
                Coordinates::At(told) => moved_beside(eyes, told, target.eyes, cosine),
            };
        due.then(|| {
            self.coordinates = Coordinates::At(target.eyes);
            target.location()
        })
    }

    /// Follow `target`; what changed goes into the returned update.
    /// `handed_over`: who moves the waypoint has just changed.
    fn update(
        &mut self,
        eyes: DVec3,
        target: &Located,
        (dot, handed_over): (Dot, bool),
        cosine: f64,
    ) -> Option<LocatorBarWaypointPayload> {
        let mut fields = if handed_over {
            field::CLIENT_AUTHORITY
        } else {
            0
        };
        if self.visible != target.visible {
            self.visible = target.visible;
            fields |= field::VISIBLE;
        }
        if self.visible
            && !self.client_moves_it
            && moved_beside(eyes, self.position, target.eyes, cosine)
        {
            self.position = target.eyes;
            fields |= field::POSITION;
        }
        if self.dot != dot {
            fields |= field::TEXTURE;
            if self.dot.size().to_bits() != dot.size().to_bits() {
                fields |= field::ICON_SIZE;
            }
            self.dot = dot;
        }
        (fields != 0).then(|| self.payload(Action::Update, fields))
    }
}

/// What a bar becomes once its packets are out.
#[derive(Debug, Default)]
struct Changes {
    /// By their places on the bar.
    known: Vec<(usize, Waypoint)>,
    new: Vec<(Entity, Waypoint)>,
    /// How many stay; the ones behind them are of players that left.
    kept: usize,
}

impl LocatorBar {
    /// The waypoint of `target`, moved to `place` if it is further on. Those before `place`
    /// are of players gone through already.
    fn at(&mut self, place: usize, target: Entity) -> Option<Waypoint> {
        let waypoints = self.0.get_mut(place..)?;
        let found = waypoints.iter().position(|(player, _)| *player == target)?;
        #[cfg(test)]
        tests::LOOKED_AT.set(tests::LOOKED_AT.get() + found + 1);
        waypoints.swap(0, found);
        Some(waypoints[0].1)
    }

    /// What brings the bar of the player at `eyes` up to date with everyone
    /// else: the packets to send, in BDS's order, and what the client then
    /// knows. The waypoints stay as they are until [`Self::told`].
    fn follow(
        &mut self,
        viewer: Entity,
        eyes: DVec3,
        players: &[Located],
        cosine: f64,
    ) -> (Vec<Outbound>, Changes) {
        let mut packets = Vec::new();
        let mut waypoints = Vec::new();
        let mut changes = Changes::default();
        let chunk = chunk_of(eyes);
        let mut place = 0;
        for target in players.iter().filter(|target| target.player != viewer) {
            let dot = Dot::at(eyes.distance(target.eyes));
            let client_moves_it = dot == Dot::Near && in_range(chunk, target.chunk);
            let known = self.at(place, target.player);
            let mut waypoint = known.unwrap_or_else(|| Waypoint::new(target, dot, client_moves_it));
            let handed_over = waypoint.client_moves_it != client_moves_it;
            waypoint.client_moves_it = client_moves_it;
            let location = waypoint.locate(eyes, target, cosine);
            let update = match known {
                Some(_) => waypoint.update(eyes, target, (dot, handed_over), cosine),
                None => Some(waypoint.added(target)),
            };
            if known.is_none() {
                changes.new.push((target.player, waypoint));
            } else {
                if location.is_some() || update.is_some() {
                    changes.known.push((place, waypoint));
                }
                place += 1;
            }
            packets.extend(location);
            waypoints.extend(update);
        }
        // The viewer has no waypoint of its own: with as many waypoints as
        // players, somebody left.
        changes.kept = self.0.len();
        if self.0.len() >= players.len() {
            let gone = self.0[place..].iter();
            let removed = gone.map(|(_, waypoint)| waypoint.payload(Action::Remove, 0));
            waypoints.splice(0..0, removed);
            changes.kept = place;
        }
        if !waypoints.is_empty() {
            packets.push(McpePacket::from(LocatorBarPacket { waypoints }).into());
        }
        (packets, changes)
    }

    /// The client was sent the packets that make `changes`.
    fn told(&mut self, changes: Changes) {
        for (place, waypoint) in changes.known {
            self.0[place].1 = waypoint;
        }
        self.0.truncate(changes.kept);
        self.0.extend(changes.new);
    }
}

/// `player` leaves its world: the waypoints of those who stay go off its bar.
pub(crate) fn leave(world: &mut World, player: Entity) {
    let Ok(mut entity) = world.get_entity_mut(player) else {
        return;
    };
    let Some(LocatorBar(bar)) = entity.take::<LocatorBar>() else {
        return;
    };
    let waypoints: Vec<_> = bar
        .iter()
        .map(|(_, waypoint)| waypoint.payload(Action::Remove, 0))
        .collect();
    if let Some(session) = entity.get::<PlayerSession>()
        && !waypoints.is_empty()
    {
        let _ = session.send(LocatorBarPacket { waypoints }.into());
    }
}

/// The headgear besides mob heads that hides its wearer.
const CARVED_PUMPKIN: &str = "minecraft:carved_pumpkin";

/// Whether wearing `item` on the head keeps a player off the bars: a mob head
/// (an item whose block has a skull type) or a carved pumpkin.
fn hides_wearer(item: &str) -> bool {
    const SKULL_TYPE: &[u8] = b"SkullType";
    item == CARVED_PUMPKIN
        || unastar_data::block_updates::block_actor_default(item).is_some_and(|actor| {
            actor
                .windows(SKULL_TYPE.len())
                .any(|bytes| bytes == SKULL_TYPE)
        })
}

/// What decides whether others can locate a player.
type Hiding = (
    &'static GameMode,
    Option<&'static Health>,
    Option<&'static PlayerState>,
    Option<&'static Effects>,
    Option<&'static ArmourInventory>,
);

type PlayerView = (
    Entity,
    &'static RuntimeEntityId,
    &'static Position,
    Hiding,
    Option<&'static RosterEntry>,
);

/// Spectators, the dead, and whoever sneaks, is invisible or wears a head.
fn hidden(
    (mode, health, state, effects, armour): (
        &GameMode,
        Option<&Health>,
        Option<&PlayerState>,
        Option<&Effects>,
        Option<&ArmourInventory>,
    ),
) -> bool {
    *mode == GameMode::Spectator
        || health.is_some_and(Health::is_dead)
        || state.is_some_and(|state| state.sneaking)
        || effects.is_some_and(|effects| effects.has(EffectType::INVISIBILITY))
        || armour.is_some_and(|armour| hides_wearer(armour.helmet().item_id()))
}

/// System (`NetworkSendSet`, after the players' viewers): keep everybody's
/// locator bar up to date.
pub fn sync_locator_bars(
    mut commands: Commands,
    rules: Res<GameRules>,
    chunks: Res<ChunkManager>,
    players: Query<PlayerView, With<Player>>,
    mut bars: Query<(Entity, &PlayerSession, Option<&mut LocatorBar>), With<Player>>,
) {
    let located: Vec<Located> = players
        .iter()
        .map(|(player, id, position, hiding, entry)| Located {
            player,
            unique_id: id.0,
            colour: entry.map_or(PLAYER_COLOURS[0], RosterEntry::colour),
            eyes: position.0,
            chunk: chunk_of(position.0),
            dimension: chunks.dimension(),
            visible: !hidden(hiding),
            location: OnceCell::new(),
        })
        .collect();
    let off = rules
        .value(WAYPOINTS_RULE)
        .is_some_and(|(_, value)| value == GameRuleValue::Int(0));
    let shown: &[Located] = if off { &[] } else { &located };
    let cosine = RESEND_DEGREES.to_radians().cos();
    for (viewer, session, bar) in &mut bars {
        let Some(mut bar) = bar else {
            // Filled next tick.
            commands.entity(viewer).insert(LocatorBar::default());
            continue;
        };
        let Some(eyes) = located
            .iter()
            .find(|located| located.player == viewer)
            .map(|located| located.eyes)
        else {
            continue;
        };
        let (packets, changes) = bar.follow(viewer, eyes, shown, cosine);
        // What a full queue drops is worked out again next tick.
        if packets.into_iter().all(|packet| session.queue(packet)) {
            bar.told(changes);
        }
    }
}

#[cfg(test)]
mod tests;
