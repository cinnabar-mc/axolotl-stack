//! What a village thinks of each player, and who attacked it.
//!
//! A standing runs from -30 to 30 and starts at 0. Hurting and killing
//! villagers and the village's golems lowers it, villagers that reach a new
//! tier by the player's trades raise it. It does not fade. At -15 and
//! below the village's golems attack the player on sight
//! (`behavior.defend_village_target`). Golems also turn on whoever hurt a
//! villager in the last [`AGGRESSOR_TICKS`].
//!
//! The villagers carry the standings in their saved records (`super::record`), beside
//! those BDS keeps of a village (`super::saved`),
//! as a village lasts only while one of them is loaded. Two that come back
//! with different memories agree on the one that changed more often.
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

/// How well and how badly a village can think of a player.
const LIMIT: i32 = 30;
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
/// fifth tier by their trades.
const NEW_TIER: [i32; 4] = [2, 3, 4, 4];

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
            value: value.clamp(-LIMIT, LIMIT),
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
            value: value.saturating_add(by).clamp(-LIMIT, LIMIT),
            changes: changes.saturating_add(1),
        });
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
        assert_eq!(village.of(player(1)), -LIMIT);
        assert!(village.any_hostile());
        let memory = |value, changes| Standing {
            who: player(1).into(),
            value,
            changes,
        };
        village.learn(memory(9, 50));
        assert_eq!(village.of(player(1)), -LIMIT, "as old as its own");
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
