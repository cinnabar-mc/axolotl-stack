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

use std::collections::HashMap;
use std::collections::hash_map::Entry;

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
    #[cfg(test)]
    tests::COMPARED.set(tests::COMPARED.get() + 1);
    let square = |a: i32, b: i32| u64::from(a.abs_diff(b)).pow(2);
    square(viewer.0, actor.0).saturating_add(square(viewer.1, actor.1)) <= SEND_RANGE_CHUNKS_SQ
}

/// How far along one axis the range reaches, in chunks.
const REACH: i32 = SEND_RANGE_CHUNKS_SQ.isqrt() as i32;

/// The chunks whose actors a player in `chunk` sees.
fn seen_from((x, z): (i32, i32)) -> impl Iterator<Item = (i32, i32)> {
    let around = (-REACH..=REACH).flat_map(|dx| (-REACH..=REACH).map(move |dz| (dx, dz)));
    around
        .filter(|&offset| in_range(offset, (0, 0)))
        .map(move |(dx, dz)| (x + dx, z + dz))
}

/// The players that may view actors, by the chunks they see actors in. A system keeps it
/// from tick to tick, so only who came, left or changed chunk costs anything.
#[derive(Debug, Default)]
pub struct Candidates {
    /// Who has each place. A player keeps its own as long as it is here.
    players: Vec<Option<Candidate>>,
    /// Where each player is in `players`.
    places: EntityHashMap<usize>,
    /// Who sees the actors in a chunk; none for a chunk nobody sees.
    seeing: HashMap<(i32, i32), Places>,
    everybody: Places,
    /// Counts the updates.
    round: u64,
}

#[derive(Debug, Clone, Copy)]
struct Candidate {
    player: Entity,
    chunk: (i32, i32),
    /// The last update that named it.
    round: u64,
}

/// Some of the [`Candidates`]: one bit for each, by its place among them.
#[derive(Debug, Default, Clone)]
struct Places(Vec<u64>);

impl Places {
    fn insert(&mut self, place: usize) {
        let word = place / 64;
        if self.0.len() <= word {
            self.0.resize(word + 1, 0);
        }
        self.0[word] |= 1 << (place % 64);
    }

    fn remove(&mut self, place: usize) {
        if let Some(word) = self.0.get_mut(place / 64) {
            *word &= !(1 << (place % 64));
        }
    }

    fn contains(&self, place: usize) -> bool {
        Chosen::from(self).contains(place)
    }

    fn is_empty(&self) -> bool {
        self.0.iter().all(|word| *word == 0)
    }
}

/// The players an actor is sent to.
#[derive(Debug, Default, Clone, Copy)]
pub struct Chosen<'c> {
    words: &'c [u64],
    /// The actor's own place, if it is a player.
    itself: Option<usize>,
}

impl<'c> From<&'c Places> for Chosen<'c> {
    fn from(places: &'c Places) -> Self {
        Self {
            words: &places.0,
            itself: None,
        }
    }
}

impl<'c> Chosen<'c> {
    /// Whether anybody is among them.
    pub fn any(self) -> bool {
        self.places().next().is_some()
    }

    fn contains(self, place: usize) -> bool {
        self.itself != Some(place)
            && self
                .words
                .get(place / 64)
                .is_some_and(|word| word & (1 << (place % 64)) != 0)
    }

    /// The places, in order.
    fn places(self) -> impl Iterator<Item = usize> + 'c {
        let places = self.words.iter().enumerate().flat_map(|(index, word)| {
            let mut left = *word;
            std::iter::from_fn(move || {
                let bit = (left != 0).then(|| left.trailing_zeros() as usize)?;
                left &= left - 1;
                Some(index * 64 + bit)
            })
        });
        places.filter(move |place| self.itself != Some(*place))
    }
}

impl Candidates {
    pub fn new(players: impl IntoIterator<Item = (Entity, DVec3)>) -> Self {
        let mut candidates = Self::default();
        candidates.update(players);
        candidates
    }

    /// `players` are those there are now, each once.
    pub fn update(&mut self, players: impl IntoIterator<Item = (Entity, DVec3)>) {
        self.round += 1;
        let mut here = 0;
        for (player, position) in players {
            here += 1;
            let now = Candidate {
                player,
                chunk: chunk_of(position),
                round: self.round,
            };
            let place = match self.places.get(&player) {
                Some(&place) => {
                    let before = self.players[place].replace(now);
                    if before.is_some_and(|before| before.chunk == now.chunk) {
                        continue;
                    }
                    self.stop_seeing(place, before);
                    place
                }
                None => {
                    // As many players as places: none is free.
                    if self.places.len() == self.players.len() {
                        self.players.push(None);
                    }
                    let free = self.players.iter().position(Option::is_none);
                    let place = free.expect("one was free or made");
                    self.players[place] = Some(now);
                    self.places.insert(player, place);
                    self.everybody.insert(place);
                    place
                }
            };
            for chunk in seen_from(now.chunk) {
                self.seeing.entry(chunk).or_default().insert(place);
            }
        }
        if here == self.places.len() {
            return;
        }
        for place in 0..self.players.len() {
            let gone = self.players[place].take_if(|candidate| candidate.round != self.round);
            if let Some(Candidate { player, .. }) = gone {
                self.places.remove(&player);
                self.everybody.remove(place);
                self.stop_seeing(place, gone);
            }
        }
    }

    /// The one at `place` is no longer where it was `before`.
    fn stop_seeing(&mut self, place: usize, before: Option<Candidate>) {
        for chunk in before
            .into_iter()
            .flat_map(|before| seen_from(before.chunk))
        {
            if let Entry::Occupied(mut seeing) = self.seeing.entry(chunk) {
                seeing.get_mut().remove(place);
                if seeing.get().is_empty() {
                    seeing.remove();
                }
            }
        }
    }

    /// The candidates in range of an actor at `position`, except `itself`
    /// (a player is not its own viewer).
    pub fn in_range_of(&self, position: DVec3, itself: Option<Entity>) -> Chosen<'_> {
        let seeing = self.seeing.get(&chunk_of(position));
        Chosen {
            itself: itself.and_then(|player| self.place(player)),
            ..seeing.map_or_else(Chosen::default, Chosen::from)
        }
    }

    /// Every candidate ([`everywhere`]).
    pub fn all(&self) -> Chosen<'_> {
        Chosen::from(&self.everybody)
    }

    /// The players `chosen`, in the order of their places.
    fn players<'c>(&'c self, chosen: Chosen<'c>) -> impl Iterator<Item = Entity> + 'c {
        chosen.places().filter_map(|place| self.player(place))
    }

    fn player(&self, place: usize) -> Option<Entity> {
        self.players[place].map(|candidate| candidate.player)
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
    /// out-of-range list and removes the gone viewers from it. The viewers that
    /// stay may change their order.
    pub fn update(
        viewers: &mut ActorViewers,
        desired: Chosen<'_>,
        candidates: &Candidates,
    ) -> Self {
        let mut changes = Self::default();
        let ActorViewers {
            viewers, leaving, ..
        } = viewers;
        // Most ticks change nothing.
        if candidates.players(desired).eq(viewers.iter().copied()) {
            leaving.clear();
            return changes;
        }
        let mut left_before = Places::default();
        for place in leaving.drain(..).filter_map(|gone| candidates.place(gone)) {
            left_before.insert(place);
        }
        let mut known = Places::default();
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
            .filter_map(|place| candidates.player(place))
            .collect();
        // In the order of their places, so the next tick finds them unchanged at a glance.
        viewers.sort_unstable_by_key(|viewer| candidates.place(*viewer));
        changes
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    thread_local! {
        /// How often [`in_range`] compared a player with an actor or a chunk.
        pub(super) static COMPARED: Cell<usize> = const { Cell::new(0) };
    }

    /// Finding viewers compares nobody with anybody, however many players there are, and
    /// one of them changing chunk costs the chunks around it.
    #[test]
    fn finding_viewers_looks_at_no_player() {
        let mut world = World::new();
        // The chunks a circle is picked from, for the one left and the one entered.
        let around = 2 * (2 * REACH as usize + 1).pow(2);
        for crowd in [10, 1_000] {
            let mut players: Vec<(Entity, DVec3)> = (0..crowd)
                .map(|index| {
                    // Ten of them near the actors.
                    let far = if index < 10 { 0.0 } else { 10_000.0 };
                    (world.spawn_empty().id(), DVec3::new(far, 64.0, 0.0))
                })
                .collect();
            let mut candidates = Candidates::new(players.iter().copied());
            COMPARED.set(0);
            candidates.update(players.iter().map(|&(player, at)| (player, at + DVec3::X)));
            for actor in 0..1_000 {
                let at = DVec3::new(f64::from(actor % 32), 64.0, 0.0);
                assert_eq!(candidates.in_range_of(at, None).places().count(), 10);
            }
            assert_eq!(COMPARED.get(), 0, "{crowd} players");
            players[0].1.x += 16.0;
            candidates.update(players.iter().copied());
            assert_eq!(COMPARED.get(), around, "{crowd} players");
        }
    }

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
        assert_eq!(
            candidates.in_range_of(DVec3::ZERO, None).places().count(),
            0
        );
    }

    #[test]
    fn viewers_leave_one_tick_after_they_go_out_of_range() {
        let mut world = World::new();
        let viewer = world.spawn_empty().id();
        let candidates = Candidates::new([(viewer, DVec3::new(80.5, 0.0, 8.5))]);
        let mut viewers = ActorViewers::default();
        let (seen, unseen) = (candidates.all(), Chosen::default());
        let first = ViewerChanges::update(&mut viewers, seen, &candidates);
        assert_eq!(first.fresh, vec![viewer]);
        viewers.viewers.push(viewer);
        let out = ViewerChanges::update(&mut viewers, unseen, &candidates);
        assert!(out.gone.is_empty(), "kept for the tick it left");
        let later = ViewerChanges::update(&mut viewers, unseen, &candidates);
        assert_eq!(later.gone, vec![viewer]);
        assert!(viewers.viewers.is_empty());
        // Back in range before the second tick: nothing is sent.
        viewers.viewers.push(viewer);
        let _ = ViewerChanges::update(&mut viewers, unseen, &candidates);
        let back = ViewerChanges::update(&mut viewers, seen, &candidates);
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

    fn sorted(viewers: &[Entity]) -> Vec<Entity> {
        let mut viewers = viewers.to_vec();
        viewers.sort_unstable();
        viewers
    }

    /// Crowds of players walk, leave and come back, and some are not told of the
    /// actor: every tick has the changes of [`by_search`], and the players in range of
    /// any chunk are those a look at every player finds.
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
            let mut candidates = Candidates::default();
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
                candidates.update(online.iter().copied());
                for x in -10..10 {
                    let at = DVec3::new(f64::from(x) * 16.0, 0.0, 0.0);
                    let near = online
                        .iter()
                        .filter(|(_, eye)| in_range(chunk_of(*eye), chunk_of(at)));
                    let near: Vec<Entity> = near.map(|(player, _)| *player).collect();
                    let found: Vec<Entity> = candidates
                        .players(candidates.in_range_of(at, None))
                        .collect();
                    assert_eq!(sorted(&found), sorted(&near));
                }
                let itself = online.first().map(|(player, _)| *player);
                let desired = match tick % 50 {
                    49 => candidates.all(),
                    _ => candidates.in_range_of(DVec3::ZERO, itself),
                };
                let listed: Vec<Entity> = candidates.players(desired).collect();
                assert!(tick % 50 == 49 || !itself.is_some_and(|itself| listed.contains(&itself)));
                let present: Vec<Entity> = online.iter().map(|(player, _)| *player).collect();
                let expected = by_search(&mut searched, &listed, &present);
                let changes = ViewerChanges::update(&mut viewers, desired, &candidates);
                assert_eq!(changes.fresh, expected.fresh);
                assert_eq!(sorted(&changes.gone), sorted(&expected.gone));
                assert_eq!(sorted(&changes.left), sorted(&expected.left));
                assert_eq!(sorted(&viewers.leaving), sorted(&searched.leaving));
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
                assert_eq!(sorted(&viewers.viewers), sorted(&searched.viewers));
            }
            candidates.update([]);
            assert!(
                candidates.seeing.is_empty(),
                "nobody is left, and nothing of them"
            );
        }
        assert!(fresh > 100 && gone > 100 && left > 100 && calm > 100);
    }
}
