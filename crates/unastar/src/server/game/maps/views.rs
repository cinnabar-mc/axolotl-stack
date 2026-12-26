//! What each player was sent of the maps it sees.
//!
//! A [`View`] sends whole columns of pixels: first all of them, then those that
//! changed. It keeps only how far it got, so a map wall costs a player little,
//! and what a slow connection could not take is sent again later.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;

use bevy_ecs::prelude::{Component, Resource};
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    ActorUniqueId, BlockPos, EnumsMapDecorationType as Icon, EnumsMapItemTrackedActorType,
    MapDecoration, MapItemTrackedActorUniqueId, MceColor,
};
use jolyne::valentine::{ClientboundMapItemDataPacket, McpePacket};

use super::data::{Destination, MapData, SIDE};
use super::record::DESTINATION_ROTATION;
use crate::entity::components::PlayerSession;
use crate::server::game::block_actors::block_pos;

/// Maps a player is kept up to date about; beyond them, one it does not see now
/// or was sent in full is forgotten.
const MAX_VIEWS: usize = 256;
/// Ticks before a player can have a map sent in full again.
const RESEND_TICKS: u64 = 100;
/// Map requests of a player: a room full of framed maps at once, then one a tick.
const REQUESTS: Rate = Rate {
    burst: 128,
    ticks: 1,
};
/// New maps of a player, whatever makes them: each is a record that stays.
const NEW_MAPS: Rate = Rate {
    burst: 8,
    ticks: 20,
};
/// How far off the map a player still has a mark at its edge, in pixels.
const OFF_MAP: f64 = 320.0;

/// The colours of marks, ARGB: a treasure's cross is red.
const WHITE: i32 = -1;
const RED: i32 = 0xffff_0000_u32 as i32;

/// A mark on a map, and what it stands for.
#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    icon: Icon,
    /// Sixteenths of a turn.
    rotation: u8,
    /// Half pixels from the middle, x and z.
    at: [i8; 2],
    subject: MapItemTrackedActorUniqueId,
}

impl Marker {
    /// A player looking along `yaw`: an arrow, or a dot at the edge when it is
    /// off the map; `None` far away.
    pub fn player(map: &MapData, unique_id: i64, at: DVec3, yaw: f32) -> Option<Self> {
        let [x, z] = map.offset(at.x, at.z);
        let edge = (SIDE / 2 - 1) as f64;
        let within = |reach: f64| x.abs() <= reach && z.abs() <= reach;
        let (icon, rotation) = if within(edge) {
            (Icon::Markerwhite, sixteenths(yaw))
        } else if within(OFF_MAP) {
            (Icon::Squarewhite, 0)
        } else {
            return None;
        };
        Some(Self {
            icon,
            rotation,
            at: [half_pixels(x), half_pixels(z)],
            subject: MapItemTrackedActorUniqueId {
                type_: EnumsMapItemTrackedActorType::Entity,
                entity_id: Some(unique(unique_id)),
                block_position: None,
            },
        })
    }

    /// What an explorer map leads to.
    pub fn destination(map: &MapData, destination: &Destination) -> Self {
        let [x, z] = destination.block;
        let at = map.offset(f64::from(x), f64::from(z)).map(half_pixels);
        Self {
            icon: destination.icon,
            rotation: DESTINATION_ROTATION as u8,
            at,
            subject: on_block(IVec3::new(x, 0, z)),
        }
    }

    /// A frame the map hangs in; `None` when it hangs off the map.
    pub fn frame(map: &MapData, pos: IVec3, rotation: u8) -> Option<Self> {
        let [x, z] = map.offset(f64::from(pos.x), f64::from(pos.z));
        let edge = (SIDE / 2 - 1) as f64;
        (x.abs() <= edge && z.abs() <= edge).then(|| Self {
            icon: Icon::Markergreen,
            rotation,
            at: [half_pixels(x), half_pixels(z)],
            subject: on_block(pos),
        })
    }

    fn decoration(&self) -> MapDecoration {
        MapDecoration {
            image_type: self.icon,
            rotation: self.rotation,
            x: self.at[0] as u8,
            y: self.at[1] as u8,
            label: Default::default(),
            color: MceColor {
                color: match self.icon {
                    Icon::Xwhite => RED,
                    _ => WHITE,
                },
            },
        }
    }
}

fn on_block(pos: IVec3) -> MapItemTrackedActorUniqueId {
    MapItemTrackedActorUniqueId {
        type_: EnumsMapItemTrackedActorType::BlockEntity,
        entity_id: None,
        block_position: Some(block_pos(pos)),
    }
}

fn sixteenths(yaw: f32) -> u8 {
    let round = if yaw < 0.0 { -8.0 } else { 8.0 };
    (((yaw + round) * 16.0 / 360.0) as i32 & 15) as u8
}

/// A place on a map as its marks give it: half pixels from the middle.
pub(super) fn half_pixels(offset: f64) -> i8 {
    // The cast clamps to the ends of the map.
    (offset * 2.0 + 0.5) as i8
}

fn unique(id: i64) -> ActorUniqueId {
    ActorUniqueId {
        actor_unique_id: id,
    }
}

/// Something a player may do `burst` times at once, and once more every `ticks`.
#[derive(Debug, Clone, Copy)]
struct Rate {
    burst: u32,
    ticks: u64,
}

/// What a player used up of a [`Rate`]: the tick by which all of it is back.
#[derive(Debug, Clone, Copy, Default)]
struct Used(u64);

impl Used {
    fn left(self, rate: Rate, now: u64) -> u32 {
        let used = self.0.saturating_sub(now).div_ceil(rate.ticks);
        rate.burst
            .saturating_sub(u32::try_from(used).unwrap_or(u32::MAX))
    }

    /// Whether the player may once more, which uses it up.
    fn take(&mut self, rate: Rate, now: u64) -> bool {
        let allowed = self.left(rate, now) > 0;
        if allowed {
            self.0 = self.0.max(now) + rate.ticks;
        }
        allowed
    }
}

/// How much of one map a player has.
#[derive(Debug, Clone)]
pub struct View {
    /// Every change up to this revision was sent.
    sent: u64,
    /// The revision the columns up to `next` are sent in.
    target: u64,
    next: usize,
    announced: bool,
    markers: Arc<[Marker]>,
    /// When it was first sent, or sent again in full.
    since: u64,
    /// Whether the player sees it now. One it does not see keeps what it was
    /// sent and goes on from there.
    pub visible: bool,
    /// Whether an item the player sees it on shows players.
    pub players: bool,
    /// The column its holder draws next.
    pub pen: i32,
}

impl View {
    fn new(players: bool, since: u64) -> Self {
        Self {
            sent: 0,
            target: 0,
            next: 0,
            announced: false,
            markers: Arc::default(),
            since,
            visible: true,
            players,
            pen: 0,
        }
    }

    /// The next run of columns the player does not have as they are, at most
    /// `most`.
    fn next_strip(&mut self, map: &MapData, most: usize) -> Option<Range<usize>> {
        if self.next == 0 {
            self.target = map.revision();
        }
        if most == 0 || (self.next == 0 && self.sent == self.target) {
            return None;
        }
        let sent = self.sent;
        let changed = |x: &usize| map.changed_since(*x, sent);
        let start = (self.next..SIDE).find(changed).unwrap_or(SIDE);
        let width = (start..SIDE).take(most).take_while(changed).count();
        self.next = start + width;
        if self.next == SIDE {
            (self.sent, self.next) = (self.target, 0);
        }
        (width > 0).then_some(start..start + width)
    }

    /// Send what is new of `map`, called `id`, as long as `left` lasts: columns
    /// of pixels the player may still be sent in this tick. Whether the player
    /// then has all of it.
    pub fn show(
        &mut self,
        session: &PlayerSession,
        (id, map): (i64, &MapData),
        markers: &Arc<[Marker]>,
        left: &mut usize,
    ) -> bool {
        loop {
            let before = self.clone();
            let strip = self.next_strip(map, *left);
            let marked = self.markers != *markers;
            if self.announced && !marked && strip.is_none() {
                return self.next == 0 && self.sent == map.revision();
            }
            let mut packet = ClientboundMapItemDataPacket {
                map_id: unique(id),
                dimension: map.dimension as u8,
                is_locked: map.locked,
                map_origin: BlockPos {
                    x: map.center[0],
                    y: 0,
                    z: map.center[1],
                },
                scale: Some(map.scale as i8),
                ..Default::default()
            };
            if !self.announced {
                packet.creation_map_i_ds = Some(vec![unique(id)]);
            }
            if marked {
                packet.tracked_actor_i_ds =
                    Some(markers.iter().map(|mark| mark.subject.clone()).collect());
                packet.decorations = Some(markers.iter().map(Marker::decoration).collect());
            }
            if let Some(strip) = &strip {
                packet.width = Some(strip.len() as i32);
                packet.height = Some(SIDE as i32);
                packet.start_x = Some(strip.start as i32);
                packet.start_y = Some(0);
                packet.pixels = Some(
                    map.pixels()
                        .chunks_exact(SIDE)
                        .flat_map(|row| &row[strip.clone()])
                        .copied()
                        .collect(),
                );
            }
            if !session.send(McpePacket::from(packet)) {
                *self = before;
                return false;
            }
            self.announced = true;
            self.markers = markers.clone();
            *left -= strip.map_or(0, |strip| strip.len());
        }
    }
}

/// What accounts used up of [`NEW_MAPS`]. Kept apart from the player, so that
/// leaving and joining again gives nothing back.
#[derive(Resource, Debug, Default)]
pub struct NewMaps(HashMap<uuid::Uuid, Used>);

impl NewMaps {
    /// Maps `account` may start in tick `now`.
    pub fn left(&self, account: uuid::Uuid, now: u64) -> u32 {
        let used = self.0.get(&account).copied().unwrap_or_default();
        used.left(NEW_MAPS, now)
    }

    /// Whether `account` may start a map in tick `now`, which uses that up.
    pub fn take(&mut self, account: uuid::Uuid, now: u64) -> bool {
        // Who has everything back needs no entry.
        self.0.retain(|_, used| used.0 > now);
        self.0.entry(account).or_default().take(NEW_MAPS, now)
    }
}

/// The maps a player is kept up to date about.
#[derive(Component, Debug, Default)]
pub struct MapViews {
    pub views: BTreeMap<i64, View>,
    requests: Used,
}

impl MapViews {
    /// Whether the player may ask for a map in tick `now`.
    pub fn may_ask(&mut self, now: u64) -> bool {
        self.requests.take(REQUESTS, now)
    }

    /// The player sees map `id`, on an item that shows `players` or not. Whether
    /// that is news: there may be something to send. A player who sees too many
    /// maps at once is not kept up to date about further ones.
    pub fn see(&mut self, id: i64, players: bool, now: u64) -> bool {
        if let Some(view) = self.views.get_mut(&id) {
            let news = !view.visible || (players && !view.players);
            view.visible = true;
            view.players |= players;
            return news;
        }
        if self.views.len() >= MAX_VIEWS {
            let hidden = self.views.iter().find(|(_, view)| !view.visible);
            let done = |(_, view): &(&i64, &View)| view.next == 0 && view.sent > 0;
            let Some(spare) = hidden
                .or_else(|| self.views.iter().find(done))
                .map(|(id, _)| *id)
            else {
                return false;
            };
            self.views.remove(&spare);
        }
        self.views.insert(id, View::new(players, now));
        true
    }

    /// The client asks for map `id`, which it sees: send all of it, unless that
    /// began just now.
    pub fn ask(&mut self, id: i64, players: bool, now: u64) {
        self.see(id, players, now);
        if let Some(view) = self.views.get_mut(&id)
            && now.wrapping_sub(view.since) >= RESEND_TICKS
        {
            *view = View {
                pen: view.pen,
                ..View::new(players, now)
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_sends_everything_once_and_then_what_changed() {
        let mut map = MapData::around(0, 0, 0, 0);
        let mut view = View::new(false, 0);
        assert_eq!(view.next_strip(&map, 100), Some(0..100));
        // Changed behind the view and ahead of it.
        map.draw(10, &[Some(1); SIDE]);
        map.draw(120, &[Some(1); SIDE]);
        assert_eq!(view.next_strip(&map, 100), Some(100..128));
        let mut later = Vec::new();
        while let Some(strip) = view.next_strip(&map, 100) {
            later.push(strip);
        }
        assert_eq!(later, [10..11, 120..121]);
        assert_eq!(view.next_strip(&map, 100), None);
        assert_eq!(view.next_strip(&map, 0), None);
    }

    #[test]
    fn requests_and_new_maps_have_a_rate() {
        let mut views = MapViews::default();
        let asked = |views: &mut MapViews, now| (0..1000).filter(|_| views.may_ask(now)).count();
        assert_eq!(asked(&mut views, 50), REQUESTS.burst as usize);
        assert_eq!(asked(&mut views, 53), 3);
        let mut new = NewMaps::default();
        let [one, other] = [1, 2].map(uuid::Uuid::from_u128);
        for left in (0..NEW_MAPS.burst).rev() {
            assert!(new.take(one, 50));
            assert_eq!(new.left(one, 50), left);
        }
        assert!(!new.take(one, 50 + NEW_MAPS.ticks - 1));
        assert!(new.take(one, 50 + NEW_MAPS.ticks));
        assert!(!new.take(one, 50 + NEW_MAPS.ticks));
        assert!(new.take(other, 1000));
        assert_eq!(new.0.len(), 1, "the first has everything back");
    }

    #[test]
    fn a_player_sees_a_limited_number_of_maps() {
        let mut views = MapViews::default();
        for id in 1..=1000 {
            views.see(id, false, 0);
        }
        assert_eq!(views.views.len(), MAX_VIEWS);
        // Those out of sight make room.
        views.views.get_mut(&7).unwrap().visible = false;
        assert!(views.see(2000, false, 0));
        assert!(!views.views.contains_key(&7) && views.views.contains_key(&2000));
    }

    #[test]
    fn players_turn_into_dots_at_the_edge_and_vanish_beyond() {
        let map = MapData::around(0, 0, 0, 0);
        let mark = |x: f64, yaw| Marker::player(&map, 5, DVec3::new(x, 70.0, -8.0), yaw);
        let inside = mark(10.0, 90.0).unwrap();
        assert_eq!(
            (inside.icon, inside.rotation, inside.at),
            (Icon::Markerwhite, 4, [20, -15])
        );
        assert_eq!(mark(10.0, -90.0).unwrap().rotation, 12);
        let outside = mark(200.0, 90.0).unwrap();
        assert_eq!(
            (outside.icon, outside.rotation, outside.at[0]),
            (Icon::Squarewhite, 0, 127)
        );
        assert_eq!(mark(400.0, 0.0), None);
    }
}
