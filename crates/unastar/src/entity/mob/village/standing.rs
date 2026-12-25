//! What a village thinks of each player, and who attacked it.
//!
//! A standing runs from -30 to 10 and starts at 0. Hurting and killing
//! villagers and the village's golems lowers it, villagers that reach a new
//! tier by the player's trades raise it, and so does each villager that joins its first
//! village, for every player that has a standing there. A bad one gets better by one
//! every 12,000 ticks and a good one worse by one every 120,000. At -15 and
//! below the village's golems attack the player on sight
//! (`behavior.defend_village_target`). Golems also turn on whoever hurt a
//! villager in the last [`AGGRESSOR_TICKS`].
//!
//! The villagers carry the standings in their saved records (`super::record`), beside
//! those BDS keeps of a village (`super::saved`),
//! as a village lasts only while one of them is loaded. Two that come back
//! with different memories agree on the one that changed more often.
//!
//! That 10 is the most, what a newcomer brings and how standings fade is seen in
//! patched copies of a world that BDS 1.26.51 played on (`tools/bds-sweep/village_world.py`:
//! a village with eleven players from -30 to 30): one saved higher than 10 stays there
//! until it changes, and is 10 at most then.
//!
//! What a blow at a villager and its death cost, that -30 is the least, and that
//! who only stands by as a village is founded has no standing is BDS 1.26.51's
//! (`measured/technical/village_standings.json`). A golem somebody summoned or built
//! is no member of the village: its death costs nothing there either.
//!
//! Provisional: the other values are those of the Minecraft Wiki and its archives,
//! which do not agree whether they are Bedrock's; the published components
//! (`dweller`, `behavior.defend_village_target`) only say that standings
//! exist. How long an aggressor is remembered is Java Edition 1.13's.

use bevy_ecs::prelude::*;
use uuid::Uuid;

use super::is_child;
use super::settlement::{Member, Role, VillageId, Villages};
use crate::ecs::resources::TickCounter;
use crate::entity::components::PlayerUuid;
use crate::entity::mob::combat::Hit;
use crate::world::scoreboard::PlayerUniqueId;

/// The worst and the best a village thinks of a player.
const WORST: i32 = -30;
const BEST: i32 = 10;
/// The highest a record has: BDS keeps one that is over the best until it changes.
const HIGHEST_SAVED: i32 = 30;
/// Ticks after which a bad and a good standing fade by one.
const FADES: [u64; 2] = [12_000, 120_000];
/// How often it is looked whether they are due. Provisional: BDS 1.26.51 moved them on
/// some 25 ticks after it had loaded the village, to a multiple of this.
const FADE_LOOK_TICKS: u64 = 30;
/// At this standing and below, golems attack.
pub const HOSTILE: i32 = -15;
/// How long golems hunt who hurt a villager.
const AGGRESSOR_TICKS: u64 = 300;
/// The most of them a village remembers at a time.
const MAX_AGGRESSORS: usize = 16;
/// The most players a village has an opinion of: a bound on what each of its
/// villagers saves.
pub const MAX_STANDINGS: usize = 32;

const HURT_VILLAGER: i32 = -1;
const HURT_CHILD: i32 = -3;
/// Of whatever age. The deadly blow counts as this alone.
const KILLED_VILLAGER: i32 = -2;
const KILLED_GOLEM: i32 = -10;
/// What a player gains when a villager reaches its second, third, fourth and
/// fifth tier by their trades. The first is BDS 1.26.51's
/// (`measured/technical/village_native.json`), the others are not measured.
const NEW_TIER: [i32; 4] = [1, 3, 4, 4];

/// A player as a record names it: by the UUID this server knows players by, by the
/// unique id BDS does, or by both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Who {
    pub uuid: Option<Uuid>,
    pub id: Option<i64>,
}

impl Who {
    pub fn by_id(id: i64) -> Self {
        Self {
            uuid: None,
            id: Some(id),
        }
    }

    /// The player `entity`; `None` when it is none.
    pub fn of(world: &World, entity: Entity) -> Option<Self> {
        Some(Self {
            uuid: Some(world.get::<PlayerUuid>(entity)?.0),
            id: world.get::<PlayerUniqueId>(entity).map(|id| id.0),
        })
    }

    fn is(self, other: Self) -> bool {
        (self.uuid.is_some() && self.uuid == other.uuid)
            || (self.id.is_some() && self.id == other.id)
    }

    /// Both names, if either has them.
    fn with(self, other: Self) -> Self {
        Self {
            uuid: self.uuid.or(other.uuid),
            id: self.id.or(other.id),
        }
    }
}

impl From<Uuid> for Who {
    fn from(uuid: Uuid) -> Self {
        Self {
            uuid: Some(uuid),
            id: None,
        }
    }
}

/// One player's standing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Standing {
    pub who: Who,
    pub value: i32,
    /// How often it changed: of two memories the one that saw more is right.
    pub changes: u32,
}

impl Standing {
    /// One read from a record.
    pub fn remembered(who: Who, value: i32, changes: u32) -> Self {
        Self {
            who,
            value: value.clamp(WORST, HIGHEST_SAVED),
            changes,
        }
    }
}

/// The standings of players in a village.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standings(Vec<Standing>);

impl Standings {
    pub fn of(&self, player: impl Into<Who>) -> i32 {
        self.known(player.into())
            .map_or(0, |standing| standing.value)
    }

    /// The standing of `player` that saw the most: the records of BDS and ours may
    /// each have one, under one name each, until the player is met.
    fn known(&self, player: Who) -> Option<Standing> {
        let own = self.0.iter().filter(|standing| standing.who.is(player));
        own.max_by_key(|standing| standing.changes).copied()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Standing> {
        self.0.iter()
    }

    /// Whether the village's golems attack anyone for a bad standing.
    pub fn any_hostile(&self) -> bool {
        self.0.iter().any(|standing| standing.value <= HOSTILE)
    }

    pub fn change(&mut self, player: impl Into<Who>, by: i32) {
        let player = player.into();
        let old = self.known(player);
        let (value, changes) = old.map_or((0, 0), |old| (old.value, old.changes));
        let who = self.0.iter().map(|standing| standing.who);
        let who = who.filter(|who| who.is(player)).fold(player, Who::with);
        self.0.retain(|standing| !standing.who.is(who));
        self.learn(Standing {
            who,
            value: value.saturating_add(by).clamp(WORST, BEST),
            changes: changes.saturating_add(1),
        });
    }

    /// A villager joined its first village here: everybody it has an opinion of gains
    /// `reward`.
    pub fn welcome(&mut self, reward: i32) {
        for player in self
            .0
            .iter()
            .map(|standing| standing.who)
            .collect::<Vec<_>>()
        {
            self.change(player, reward);
        }
    }

    /// Bad standings get better by one, or good ones worse.
    fn fade(&mut self, bad: bool) {
        for standing in &mut self.0 {
            let by = match (bad, standing.value) {
                (true, ..0) => 1,
                (false, 1..) => -1,
                _ => continue,
            };
            standing.value = (standing.value + by).min(BEST);
            standing.changes = standing.changes.saturating_add(1);
        }
    }

    /// Take over `memory` unless this village knows the player better.
    pub fn learn(&mut self, memory: Standing) {
        let known = self.0.iter_mut().find(|s| s.who.is(memory.who));
        match known {
            Some(known) => {
                let who = known.who.with(memory.who);
                if known.changes < memory.changes {
                    *known = memory;
                }
                known.who = who;
            }
            None => {
                if self.0.len() == MAX_STANDINGS {
                    // The player it cares least about.
                    let least = self.0.iter().enumerate();
                    let least = least.min_by_key(|(_, standing)| standing.value.abs());
                    if let Some((index, _)) = least {
                        self.0.swap_remove(index);
                    }
                }
                self.0.push(memory);
            }
        }
    }
}

/// When the standings of a village fade next: the bad ones and the good ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fades(pub [u64; 2]);

/// Let the standings of `village` fade if they are due at `now`; a village without
/// `fades` begins to count.
pub fn fade(standings: &mut Standings, fades: &mut Option<Fades>, now: u64) {
    if !now.is_multiple_of(FADE_LOOK_TICKS) {
        return;
    }
    let due = fades.get_or_insert(Fades(FADES.map(|period| now + period)));
    for (index, bad) in [true, false].into_iter().enumerate() {
        if due.0[index] <= now {
            standings.fade(bad);
            due.0[index] = now + FADES[index];
        }
    }
}

/// Who hurt a villager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Aggressor {
    pub entity: Entity,
    pub until: u64,
}

/// `target` took `hit`; `killed` when it died of it. Its village hears of it.
pub fn after_hit(world: &mut World, target: Entity, hit: &Hit, killed: bool) {
    let (Some(member), Some(attacker)) = (world.get::<Member>(target).copied(), hit.attacker)
    else {
        return;
    };
    if attacker == target {
        return;
    }
    let until = world.resource::<TickCounter>().current + AGGRESSOR_TICKS;
    let child = is_child(world, target);
    let player = Who::of(world, attacker);
    let Some(mut villages) = world.get_resource_mut::<Villages>() else {
        return;
    };
    let Some(village) = villages.get_mut(member.village) else {
        return;
    };
    if member.role == Role::Villager {
        let mut known = village.aggressors.iter_mut();
        match known.find(|known| known.entity == attacker) {
            Some(known) => known.until = until,
            None => {
                if village.aggressors.len() == MAX_AGGRESSORS {
                    village.aggressors.remove(0);
                }
                village.aggressors.push(Aggressor {
                    entity: attacker,
                    until,
                });
            }
        }
    }
    let change = match (member.role, child, killed) {
        (Role::Villager, false, false) => HURT_VILLAGER,
        (Role::Villager, _, true) => KILLED_VILLAGER,
        (Role::Villager, true, false) => HURT_CHILD,
        (Role::Defender, _, true) => KILLED_GOLEM,
        (Role::Defender, _, false) | (Role::Cat, ..) => return,
    };
    if let Some(player) = player {
        village.standings.change(player, change);
    }
}

/// `player`'s trades brought `mob` the experience for tier `tier`.
pub fn taught(world: &mut World, player: Entity, mob: Entity, tier: usize) {
    let reward = tier.checked_sub(1).and_then(|index| NEW_TIER.get(index));
    if let Some(reward) = reward
        && let Some(member) = world.get::<Member>(mob).copied()
    {
        reward_player(world, member.village, player, *reward);
    }
}

fn reward_player(world: &mut World, village: VillageId, player: Entity, reward: i32) {
    let Some(player) = Who::of(world, player) else {
        return;
    };
    if let Some(mut villages) = world.get_resource_mut::<Villages>()
        && let Some(village) = villages.get_mut(village)
    {
        village.standings.change(player, reward);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(number: u128) -> Uuid {
        Uuid::from_u128(number)
    }

    #[test]
    fn standings_stay_in_range_and_the_better_informed_memory_wins() {
        let mut village = Standings::default();
        for _ in 0..50 {
            village.change(player(1), HURT_CHILD);
        }
        assert_eq!(village.of(player(1)), WORST);
        assert!(village.any_hostile());
        let memory = |value, changes| Standing {
            who: player(1).into(),
            value,
            changes,
        };
        village.learn(memory(9, 50));
        assert_eq!(village.of(player(1)), WORST, "as old as its own");
        village.learn(memory(9, 51));
        assert_eq!(village.of(player(1)), 9);
        assert!(!village.any_hostile());

        // BDS knows the player by another name, and a player has both.
        village.learn(Standing::remembered(Who::by_id(-7), -20, 1));
        assert!(village.any_hostile(), "nobody knows yet that they are one");
        let met = Who {
            uuid: Some(player(1)),
            id: Some(-7),
        };
        assert_eq!(village.of(met), 9);
        village.change(met, 1);
        assert_eq!(village.iter().count(), 1);
        assert_eq!(village.of(Who::by_id(-7)), 10);
    }

    /// The eleven players put into the saved village of a world, as BDS 1.26.51 saved
    /// them again: with no time due nothing changed, with the good time due the good
    /// ones did, and with the bad time due and a child born there too the bad ones and
    /// then everybody.
    #[test]
    fn standings_fade_as_on_bds() {
        const SAVED: [i32; 11] = [-30, -20, -15, -10, -5, -1, 1, 5, 10, 20, 30];
        let played = |due: [u64; 2], child: bool| {
            let mut village = Standings::default();
            for (id, value) in (0..).zip(SAVED) {
                village.learn(Standing::remembered(Who::by_id(id), value, 1));
            }
            let mut fades = Some(Fades(due));
            for now in 27_815..28_130 {
                fade(&mut village, &mut fades, now);
            }
            if child {
                village.welcome(5);
            }
            let values: Vec<i32> = village.iter().map(|standing| standing.value).collect();
            (values, fades.unwrap().0)
        };
        let later = [39_815, 147_815];
        assert_eq!(played(later, false), (SAVED.to_vec(), later));
        assert_eq!(
            played([39_815, 27_805], false),
            (
                vec![-30, -20, -15, -10, -5, -1, 0, 4, 9, 10, 10],
                [39_815, 147_840]
            )
        );
        assert_eq!(
            played([27_805, 147_815], true),
            (
                vec![-24, -14, -9, -4, 1, 5, 6, 10, 10, 10, 10],
                [39_840, 147_815]
            )
        );
    }

    #[test]
    fn a_village_forgets_whom_it_cares_least_about() {
        let mut village = Standings::default();
        village.change(player(0), KILLED_GOLEM);
        for number in 1..=200 {
            village.change(player(number), HURT_VILLAGER);
        }
        assert_eq!(village.iter().count(), MAX_STANDINGS);
        assert_eq!(village.of(player(0)), KILLED_GOLEM);
    }
}
