//! What each player was sent of the maps it sees.
//!
//! A [`View`] sends whole columns of pixels: first all of them, then those that
//! changed. It keeps only how far it got, so a map wall costs a player little,
//! and what a slow connection could not take is sent again later.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use bevy_ecs::prelude::Component;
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

/// Maps a player is kept up to date about; beyond them, one that was sent in
/// full is no longer.
const MAX_VIEWS: usize = 256;
/// Ticks before a player can have a map sent in full again.
const RESEND_TICKS: u64 = 100;
/// Requests a player may make at once: a room full of framed maps.
const REQUEST_BURST: u64 = 128;
/// Ticks that give a player a request back.
const REQUEST_TICKS: u64 = 1;
/// Ticks between two maps a player starts.
const START_TICKS: u64 = 5;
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
        type_: EnumsMapItemTrackedActorType::Blockentity,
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
    /// of pixels the player may still be sent in this tick.
    pub fn show(
        &mut self,
        session: &PlayerSession,
        (id, map): (i64, &MapData),
        markers: &Arc<[Marker]>,
        left: &mut usize,
    ) {
        loop {
            let before = self.clone();
            let strip = self.next_strip(map, *left);
            let marked = self.markers != *markers;
            if self.announced && !marked && strip.is_none() {
                return;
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
                return;
            }
            self.announced = true;
            self.markers = markers.clone();
            *left -= strip.map_or(0, |strip| strip.len());
        }
    }
}

/// The maps a player is kept up to date about.
#[derive(Component, Debug, Default)]
pub struct MapViews {
    pub views: BTreeMap<i64, View>,
    /// The tick by which every request made so far is paid for.
    paid: u64,
    /// When the player last started a map.
    started: Option<u64>,
}

impl MapViews {
    /// Whether the player may ask for a map in tick `now`.
    pub fn may_ask(&mut self, now: u64) -> bool {
        let paid = self.paid.max(now) + REQUEST_TICKS;
        let allowed = paid <= now + REQUEST_BURST * REQUEST_TICKS;
        if allowed {
            self.paid = paid;
        }
        allowed
    }

    /// Whether the player may start a map in tick `now`.
    pub fn may_start(&mut self, now: u64) -> bool {
        let allowed = self
            .started
            .is_none_or(|last| now.wrapping_sub(last) >= START_TICKS);
        if allowed {
            self.started = Some(now);
        }
        allowed
    }

    /// The player sees map `id`, on an item that shows `players` or not.
    pub fn see(&mut self, id: i64, players: bool, now: u64) {
        if let Some(view) = self.views.get_mut(&id) {
            view.players |= players;
            return;
        }
        if self.views.len() >= MAX_VIEWS {
            let done = |(id, view): (&i64, &View)| (view.next == 0 && view.sent > 0).then_some(*id);
            let Some(done) = self.views.iter().find_map(done) else {
                return;
            };
            self.views.remove(&done);
        }
        self.views.insert(id, View::new(players, now));
    }

    /// The client asks for map `id`, which it sees: send all of it, unless that
    /// began just now.
    pub fn ask(&mut self, id: i64, players: bool, now: u64) {
        match self.views.get_mut(&id) {
            Some(view) if now.wrapping_sub(view.since) >= RESEND_TICKS => {
                *view = View {
                    pen: view.pen,
                    ..View::new(players, now)
                };
            }
            _ => self.see(id, players, now),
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
        assert_eq!(asked(&mut views, 50), REQUEST_BURST as usize);
        assert_eq!(asked(&mut views, 53), 3);
        assert!(views.may_start(50));
        assert!(!views.may_start(50 + START_TICKS - 1));
        assert!(views.may_start(50 + START_TICKS));
    }

    #[test]
    fn a_player_sees_a_limited_number_of_maps() {
        let mut views = MapViews::default();
        for id in 1..=1000 {
            views.see(id, false, 0);
        }
        assert_eq!(views.views.len(), MAX_VIEWS);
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
