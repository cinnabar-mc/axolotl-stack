//! Which players an actor is sent to (BDS 1.26.51).
//!
//! A player sees an actor (gets its `AddActor`, `AddItemActor` or
//! `AddPlayer`, then its updates) while the chunk it stands in is within
//! [`SEND_RANGE_CHUNKS_SQ`] of the actor's chunk: `Δx² + Δz² ≤ 17` in chunk
//! offsets, so (4, 0) and (4, 1) are in and (5, 0) and (3, 3) are out. The
//! range is the same for players, mobs, armor stands, items, experience orbs,
//! arrows and minecarts, and does not change with the view distance or the
//! simulation distance (measured at 6 / 4, 10 / 10 and 16 / 12). It has no
//! hysteresis: an actor is added in the tick the viewer's chunk comes into
//! range and removed one tick after it leaves (see [`ViewerChanges`]).
//! `docs/quirks/bds.md`, "Entities / actor send range".
//!
//! [`everywhere`] names the actors without a range.

use bevy_ecs::entity::EntityHashMap;
use bevy_ecs::prelude::*;
use glam::DVec3;
use unastar_data::actor_identifiers::ActorType;

use crate::entity::components::ActorViewers;

/// Largest squared chunk offset (`Δx² + Δz²`) at which an actor is sent.
pub const SEND_RANGE_CHUNKS_SQ: u64 = 17;

/// Whether an actor of `class` is sent to every player of its dimension. BDS
/// 1.26.51 sent an ender dragon nine chunks away, as its boss bar needs
/// (`mob/testdata/bds-1.26.51-boss-bar.json`: 124 blocks). An end crystal, which it
/// saves as `IsGlobal` like the dragon, went at (4, 2) chunks as any actor does.
/// That the dragon has no range at all is provisional.
pub fn everywhere(class: ActorType) -> bool {
    matches!(class, ActorType::EnderDragon)
}

/// The chunk (x, z) a position is in.
pub fn chunk_of(position: DVec3) -> (i32, i32) {
    (
        (position.x.floor() as i32) >> 4,
        (position.z.floor() as i32) >> 4,
    )
}

/// Whether a viewer standing in chunk `viewer` sees an actor in chunk
/// `actor`.
pub fn in_range(viewer: (i32, i32), actor: (i32, i32)) -> bool {
    let square = |a: i32, b: i32| u64::from(a.abs_diff(b)).pow(2);
    square(viewer.0, actor.0).saturating_add(square(viewer.1, actor.1)) <= SEND_RANGE_CHUNKS_SQ
}

/// The players that may view actors this tick, with the chunk each stands
/// in.
#[derive(Debug, Default)]
pub struct Candidates {
    players: Vec<(Entity, (i32, i32))>,
    /// Where each player is in `players`.
    places: EntityHashMap<usize>,
}

/// Some of the [`Candidates`]: one bit for each, by its place among them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Chosen(Vec<u64>);

impl Chosen {
    fn insert(&mut self, place: usize) {
        let word = place / 64;
        if self.0.len() <= word {
            self.0.resize(word + 1, 0);
        }
        self.0[word] |= 1 << (place % 64);
    }

    fn contains(&self, place: usize) -> bool {
        self.0
            .get(place / 64)
            .is_some_and(|word| word & (1 << (place % 64)) != 0)
    }

    /// The places, in order.
    fn places(&self) -> impl Iterator<Item = usize> {
        self.0.iter().enumerate().flat_map(|(index, word)| {
            let mut left = *word;
            std::iter::from_fn(move || {
                let bit = (left != 0).then(|| left.trailing_zeros() as usize)?;
                left &= left - 1;
                Some(index * 64 + bit)
            })
        })
    }
}

impl FromIterator<usize> for Chosen {
    fn from_iter<I: IntoIterator<Item = usize>>(places: I) -> Self {
        let mut chosen = Self::default();
        for place in places {
            chosen.insert(place);
        }
        chosen
    }
}

impl Candidates {
    pub fn new(players: impl IntoIterator<Item = (Entity, DVec3)>) -> Self {
        let players: Vec<_> = players
            .into_iter()
            .map(|(entity, position)| (entity, chunk_of(position)))
            .collect();
        let places = players.iter().enumerate();
        let places = places
            .map(|(place, (entity, _))| (*entity, place))
            .collect();
        Self { players, places }
    }

    /// The candidates in range of an actor at `position`, except `itself`
    /// (a player is not its own viewer).
    pub fn in_range_of(&self, position: DVec3, itself: Option<Entity>) -> Chosen {
        let actor = chunk_of(position);
        self.players
            .iter()
            .enumerate()
            .filter(|(_, (entity, chunk))| in_range(*chunk, actor) && Some(*entity) != itself)
            .map(|(place, _)| place)
            .collect()
    }

    /// Every candidate ([`everywhere`]).
    pub fn all(&self) -> Chosen {
        (0..self.players.len()).collect()
    }

    /// The players `chosen`, in the order of the candidates.
    fn players<'c>(&'c self, chosen: &'c Chosen) -> impl Iterator<Item = Entity> + 'c {
        chosen.places().map(|place| self.players[place].0)
    }

    fn place(&self, player: Entity) -> Option<usize> {
        self.places.get(&player).copied()
    }
}

/// Who gains and who loses an actor this tick.
#[derive(Debug, Default)]
pub struct ViewerChanges {
    /// In range, not yet a viewer: send the spawn packet.
    pub fresh: Vec<Entity>,
    /// A second tick out of range: send `RemoveActor`.
    pub gone: Vec<Entity>,
    /// No longer a player at all (it left the game): forgotten, no packet.
    pub left: Vec<Entity>,
}

impl ViewerChanges {
    /// The viewers this actor no longer has, gone or left.
    pub fn lost(&self) -> impl Iterator<Item = &Entity> {
        self.gone.iter().chain(&self.left)
    }
}

impl ViewerChanges {
    /// Compare `viewers` with the `desired` ones. A viewer out of range is
    /// kept for one tick (it is removed if it is still out of range in the
    /// next one); a viewer that is no longer a candidate at all (it left the
    /// game) is dropped at once without a packet. Updates `viewers`'
    /// out-of-range list and removes the gone viewers from it.
    pub fn update(viewers: &mut ActorViewers, desired: &Chosen, candidates: &Candidates) -> Self {
        let mut changes = Self::default();
        let ActorViewers {
            viewers, leaving, ..
        } = viewers;
        // Most ticks change nothing.
        if candidates.players(desired).eq(viewers.iter().copied()) {
            leaving.clear();
            return changes;
        }
        let left_before: Chosen = leaving
            .drain(..)
            .filter_map(|viewer| candidates.place(viewer))
            .collect();
        let mut known = Chosen::default();
        viewers.retain(|&viewer| {
            let Some(place) = candidates.place(viewer) else {
                changes.left.push(viewer);
                return false;
            };
            if desired.contains(place) {
                known.insert(place);
                return true;
            }
            if left_before.contains(place) {
                changes.gone.push(viewer);
                return false;
            }
            leaving.push(viewer);
            true
        });
        changes.fresh = desired
            .places()
            .filter(|&place| !known.contains(place))
            .map(|place| candidates.players[place].0)
            .collect();
        changes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The switches of the send-range sweeps: the observer walked away
    /// from markers in chunk (0, 0) along +x, along the diagonal and along -x.
    #[test]
    fn the_range_is_a_seventeen_square_chunk_circle() {
        for offset in [(4, 0), (4, 1), (-4, 1), (2, 3), (3, 2), (1, 4), (0, -4)] {
            assert!(in_range(offset, (0, 0)), "{offset:?} is in range");
        }
        for offset in [(5, 0), (5, 1), (-5, 0), (3, 3), (3, 4), (7, 0)] {
            assert!(!in_range(offset, (0, 0)), "{offset:?} is out of range");
        }
        // Chunks of negative coordinates: x -48.5 is chunk -4, -47.5 chunk -3.
        assert_eq!(chunk_of(DVec3::new(-48.5, -60.0, 8.5)), (-4, 0));
        assert_eq!(chunk_of(DVec3::new(-47.5, -60.0, 8.5)), (-3, 0));
    }

    /// The square of the offset does not fit 32 bits from 46,341 chunks on, and is
    /// 0 again in them at 65,536.
    #[test]
    fn far_actors_are_out_of_range() {
        for far in [46_341, 50_000, 65_536, 1 << 27, i32::MAX] {
            for offset in [(far, 0), (0, far), (-far, 0), (far, -far)] {
                assert!(!in_range(offset, (0, 0)), "{offset:?} is out of range");
                assert!(!in_range((0, 0), offset), "{offset:?} is out of range");
            }
        }
        assert!(!in_range((i32::MAX, 0), (i32::MIN, 0)));
        let world = World::new().spawn_empty().id();
        let candidates = Candidates::new([(world, DVec3::new(46_341.0 * 16.0, 64.0, 0.0))]);
        assert_eq!(candidates.in_range_of(DVec3::ZERO, None), Chosen::default());
    }

    #[test]
    fn viewers_leave_one_tick_after_they_go_out_of_range() {
        let mut world = World::new();
        let viewer = world.spawn_empty().id();
        let candidates = Candidates::new([(viewer, DVec3::new(80.5, 0.0, 8.5))]);
        let mut viewers = ActorViewers::default();
        let (seen, unseen) = (candidates.all(), Chosen::default());
        let first = ViewerChanges::update(&mut viewers, &seen, &candidates);
        assert_eq!(first.fresh, vec![viewer]);
        viewers.viewers.push(viewer);
        let out = ViewerChanges::update(&mut viewers, &unseen, &candidates);
        assert!(out.gone.is_empty(), "kept for the tick it left");
        let later = ViewerChanges::update(&mut viewers, &unseen, &candidates);
        assert_eq!(later.gone, vec![viewer]);
        assert!(viewers.viewers.is_empty());
        // Back in range before the second tick: nothing is sent.
        viewers.viewers.push(viewer);
        let _ = ViewerChanges::update(&mut viewers, &unseen, &candidates);
        let back = ViewerChanges::update(&mut viewers, &seen, &candidates);
        assert!(back.gone.is_empty() && back.fresh.is_empty());
        assert!(viewers.leaving.is_empty());
    }

    /// [`ViewerChanges::update`] in plain list searches.
    fn by_search(
        viewers: &mut ActorViewers,
        desired: &[Entity],
        players: &[Entity],
    ) -> ViewerChanges {
        let mut changes = ViewerChanges::default();
        let left_before = std::mem::take(&mut viewers.leaving);
        for viewer in std::mem::take(&mut viewers.viewers) {
            if desired.contains(&viewer) {
                viewers.viewers.push(viewer);
            } else if !players.contains(&viewer) {
                changes.left.push(viewer);
            } else if left_before.contains(&viewer) {
                changes.gone.push(viewer);
            } else {
                viewers.leaving.push(viewer);
                viewers.viewers.push(viewer);
            }
        }
        let fresh = desired.iter().copied();
        changes.fresh = fresh
            .filter(|viewer| !viewers.viewers.contains(viewer))
            .collect();
        changes
    }

    /// Crowds of players walk, leave and come back, and some are not told of the
    /// actor: every tick has the changes of [`by_search`], in the same order.
    #[test]
    fn crowds_change_as_by_list_search() {
        use rand::{Rng, SeedableRng, seq::SliceRandom};
        let mut random = rand::rngs::StdRng::seed_from_u64(17);
        let mut world = World::new();
        let (mut fresh, mut gone, mut left, mut calm) = (0, 0, 0, 0);
        for crowd in [1, 2, 5, 63, 64, 65, 200] {
            let players: Vec<Entity> = (0..crowd).map(|_| world.spawn_empty().id()).collect();
            let mut online: Vec<(Entity, DVec3)> = Vec::new();
            let (mut viewers, mut searched) = (ActorViewers::default(), ActorViewers::default());
            for tick in 0..400 {
                // Every other stretch of ticks nobody moves.
                if tick / 20 % 2 == 0 {
                    let mut place = || DVec3::new(random.gen_range(-130.0..130.0), 64.0, 8.0);
                    for player in &players {
                        let at = online.iter().position(|(known, _)| known == player);
                        match (at, place().x.abs()) {
                            (Some(at), ..4.0) => _ = online.remove(at),
                            (Some(at), 100.0..) => online[at].1 = place(),
                            (None, 60.0..) => online.push((*player, place())),
                            _ => {}
                        }
                    }
                    if tick % 7 == 0 {
                        online.shuffle(&mut random);
                    }
                }
                let candidates = Candidates::new(online.iter().copied());
                let itself = online.first().map(|(player, _)| *player);
                let desired = match tick % 50 {
                    49 => candidates.all(),
                    _ => candidates.in_range_of(DVec3::ZERO, itself),
                };
                let listed: Vec<Entity> = candidates.players(&desired).collect();
                let present: Vec<Entity> = online.iter().map(|(player, _)| *player).collect();
                let expected = by_search(&mut searched, &listed, &present);
                let changes = ViewerChanges::update(&mut viewers, &desired, &candidates);
                assert_eq!(changes.fresh, expected.fresh);
                assert_eq!(changes.gone, expected.gone);
                assert_eq!(changes.left, expected.left);
                assert_eq!(viewers.leaving, searched.leaving);
                fresh += changes.fresh.len();
                gone += changes.gone.len();
                left += changes.left.len();
                calm += usize::from(listed == viewers.viewers);
                for viewer in changes.fresh {
                    if random.gen_bool(0.9) {
                        viewers.viewers.push(viewer);
                        searched.viewers.push(viewer);
                    }
                }
                assert_eq!(viewers.viewers, searched.viewers);
            }
        }
        assert!(fresh > 100 && gone > 100 && left > 100 && calm > 100);
    }
}
