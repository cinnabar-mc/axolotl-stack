//! Raids on villages (decision 0131).
//!
//! A raid begins where a player's Raid Omen runs out inside a village
//! ([`omen`]). A village has at most one. It gathers for 30 seconds, then sends
//! wave after wave of raiders ([`WAVES`]): three on easy, five on normal, seven
//! on hard. Each comes 15 seconds after the last raider of the one before fell.
//!
//! The raiders are ordinary mobs: `minecraft:spawn_for_raid` gives them what
//! makes them raid (`behavior.move_to_village`, more loot, doors they break).
//! Here is only who belongs to which raid ([`Raider`]) and how it goes:
//!
//! - The village wins with the last raider of the last wave. Every player who
//!   killed one is a Hero of the Village.
//! - It loses when it has no villager left or is no village any more; the
//!   raiders celebrate (`minecraft:start_celebrating`).
//! - After 48,000 ticks, or when a wave finds no place, the raid is over without
//!   either (`minecraft:raid_expired`).
//!
//! Players around the village see its bar. Nothing of a raid is saved: after a
//! restart its raiders are there and belong to nothing.
//!
//! Provisional, no raid of BDS is captured: the waves, times, distances and
//! ends are the Minecraft Wiki's for Bedrock; the level and length of Hero of
//! the Village are Java Edition's lowest; what the bar says is made of the
//! vanilla texts.

pub mod omen;

use std::collections::{BTreeMap, HashSet};

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::EnumsBossEventUpdateType;
use rand::Rng;
use tracing::warn;
use uuid::Uuid;

use super::boss::bar::send_raid_bar;
use super::combat::Hit;
use super::components::SelfEvent;
use super::events::fire_named;
use super::net::sound::play_level_sound;
use super::state::Dead;
use super::village::census::highest_floor;
use super::village::settlement::{Bounds, VillageId, Villages};
use super::{ActorReference, SpawnCause, spawn_mob_as};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    ActiveEffect, EffectType, Health, Player, PlayerSession, PlayerUuid, Position,
};
use crate::entity::systems::physics::{collides_with_blocks, living_liquid};
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT, riding};
use crate::registry::collision::Aabb;
use crate::world::rules::Difficulty;

const FOR_RAID: &str = "minecraft:spawn_for_raid";
const WITH_PILLAGER: &str = "minecraft:spawn_for_raid_with_pillager_rider";
const WITH_EVOKER: &str = "minecraft:spawn_for_raid_with_evoker_rider";
const PILLAGER: &str = "minecraft:pillager";
const VINDICATOR: &str = "minecraft:vindicator";
const WITCH: &str = "minecraft:witch";
const EVOKER: &str = "minecraft:evocation_illager";
const RAVAGER: &str = "minecraft:ravager";

/// Who comes in each wave: the mob, the event it spawns with, and how many.
const WAVES: [&[(&str, &str, u32)]; 7] = [
    &[(PILLAGER, FOR_RAID, 4)],
    &[(PILLAGER, FOR_RAID, 3), (VINDICATOR, FOR_RAID, 2)],
    &[(PILLAGER, FOR_RAID, 3), (RAVAGER, FOR_RAID, 1)],
    &[(PILLAGER, FOR_RAID, 3), (WITCH, FOR_RAID, 3)],
    &[
        (VINDICATOR, FOR_RAID, 4),
        (EVOKER, FOR_RAID, 1),
        (RAVAGER, FOR_RAID, 1),
        (RAVAGER, WITH_PILLAGER, 1),
    ],
    &[
        (PILLAGER, FOR_RAID, 5),
        (VINDICATOR, FOR_RAID, 2),
        (EVOKER, FOR_RAID, 1),
    ],
    &[
        (VINDICATOR, FOR_RAID, 6),
        (WITCH, FOR_RAID, 1),
        (EVOKER, FOR_RAID, 2),
        (RAVAGER, WITH_PILLAGER, 1),
        (RAVAGER, WITH_EVOKER, 1),
    ],
];
/// Ticks until the first wave and from one to the next.
pub const GATHERING_TICKS: u32 = 600;
pub const PAUSE_TICKS: u32 = 300;
/// The longest a raid lasts, and how long its end is shown.
const LONGEST_TICKS: u64 = 48_000;
const END_TICKS: u32 = 200;
/// Where a wave comes: this far from the middle of the village, sideways and up
/// or down, on one of so many random columns, and the room it needs.
const WAVE_REACH: (i32, i32) = (64, 16);
const COLUMNS: usize = 20;
const ROOM: DVec3 = DVec3::new(2.0, 2.4, 2.0);
/// A wave without a place tries again after this many ticks, so many times.
const RETRY_TICKS: u32 = 20;
const TRIES: u32 = 5;
/// How far from the middle of the village the bar is seen.
const BAR_REACH: IVec3 = IVec3::new(64, 44, 64);
/// The most raids at a time and heroes of one: limits of ours.
const MOST_RAIDS: usize = 64;
const MOST_HEROES: usize = 64;
/// Hero of the Village: 40 minutes of its first level.
const HERO_TICKS: u32 = 48_000;
const HORN: &str = "raid.horn";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RaidId(u32);

/// The mob is part of a raid (the `is_raider` filter).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Raider(pub RaidId);

/// How a raid ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Victory,
    Defeat,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The next wave comes in `left` of `of` ticks.
    Gathering {
        left: u32,
        of: u32,
    },
    Fighting,
    Over {
        end: End,
        left: u32,
    },
}

/// The bar as its viewers were last told.
#[derive(Debug, Default)]
struct Bar {
    name: String,
    share: f32,
    viewers: HashSet<Entity>,
}

#[derive(Debug)]
pub struct Raid {
    village: VillageId,
    /// The village's, while it lasts.
    bounds: Bounds,
    /// The waves there are, and those that came.
    pub waves: usize,
    pub wave: usize,
    pub phase: Phase,
    began: u64,
    tries: u32,
    raiders: Vec<Entity>,
    /// The health the wave came with.
    strength: f32,
    /// Players who killed a raider.
    heroes: Vec<Uuid>,
    bar: Bar,
}

/// The raids of this world.
#[derive(Resource, Debug, Default)]
pub struct Raids {
    raids: BTreeMap<RaidId, Raid>,
    next: u32,
}

impl Raids {
    /// The raid on `village`.
    pub fn on(&self, village: VillageId) -> Option<&Raid> {
        self.raids.values().find(|raid| raid.village == village)
    }

    #[cfg(test)]
    pub(crate) fn on_mut(&mut self, village: VillageId) -> Option<&mut Raid> {
        self.raids.values_mut().find(|raid| raid.village == village)
    }
}

impl Raid {
    pub fn raiders(&self) -> &[Entity] {
        &self.raiders
    }
}

/// Begin a raid on the village `feet` is in, unless it has one. Whether it did.
pub fn begin(world: &mut World, feet: IVec3) -> bool {
    let waves = match world.resource::<Difficulty>() {
        Difficulty::Peaceful => return false,
        Difficulty::Easy => 3,
        Difficulty::Normal => 5,
        Difficulty::Hard => WAVES.len(),
    };
    let villages = world.resource::<Villages>();
    let Some(village) = villages.at(feet) else {
        return false;
    };
    let Some(bounds) = villages.get(village).map(|village| village.bounds()) else {
        return false;
    };
    let began = world.resource::<TickCounter>().current;
    let mut raids = world.get_resource_or_init::<Raids>();
    if raids.on(village).is_some() || raids.raids.len() >= MOST_RAIDS {
        return false;
    }
    let id = RaidId(raids.next);
    raids.next = raids.next.wrapping_add(1);
    let raid = Raid {
        village,
        bounds,
        waves,
        wave: 0,
        phase: Phase::Gathering {
            left: GATHERING_TICKS,
            of: GATHERING_TICKS,
        },
        began,
        tries: 0,
        raiders: Vec::new(),
        strength: 0.0,
        heroes: Vec::new(),
        bar: Bar::default(),
    };
    raids.raids.insert(id, raid);
    true
}

/// `target` took `hit`; `killed` when it died of it. A player who kills a raider
/// is a hero if the village wins.
pub fn after_hit(world: &mut World, target: Entity, hit: &Hit, killed: bool) {
    let (true, Some(raider)) = (killed, world.get::<Raider>(target).copied()) else {
        return;
    };
    let killer = hit
        .attacker
        .and_then(|attacker| world.get::<PlayerUuid>(attacker))
        .map(|uuid| uuid.0);
    if let Some(killer) = killer
        && let Some(mut raids) = world.get_resource_mut::<Raids>()
        && let Some(raid) = raids.raids.get_mut(&raider.0)
        && !raid.heroes.contains(&killer)
        && raid.heroes.len() < MOST_HEROES
    {
        raid.heroes.push(killer);
    }
}

/// System (exclusive, `EntityLogicSet`): every raid goes on by a tick.
pub fn tick_raids(world: &mut World) {
    if world
        .get_resource::<Raids>()
        .is_none_or(|raids| raids.raids.is_empty())
    {
        return;
    }
    world.resource_scope(|world, mut raids: Mut<Raids>| {
        raids.raids.retain(|id, raid| {
            let goes_on = raid.step(world, *id);
            raid.show(world, goes_on);
            goes_on
        });
    });
}

impl Raid {
    /// One tick; `false` once it is over and its end was shown.
    fn step(&mut self, world: &mut World, id: RaidId) -> bool {
        if let Phase::Over { left, .. } = &mut self.phase {
            *left = left.saturating_sub(1);
            return *left > 0;
        }
        let village = world.resource::<Villages>().get(self.village);
        let lives = village.is_some_and(|village| !village.villagers().is_empty());
        if let Some(village) = village {
            self.bounds = village.bounds();
        }
        if !lives {
            self.end(world, End::Defeat);
            return true;
        }
        let now = world.resource::<TickCounter>().current;
        let peaceful = *world.resource::<Difficulty>() == Difficulty::Peaceful;
        if peaceful || now.saturating_sub(self.began) > LONGEST_TICKS {
            self.end(world, End::Expired);
            return true;
        }
        match self.phase {
            Phase::Gathering { left, of } if left > 0 => {
                self.phase = Phase::Gathering { left: left - 1, of };
            }
            Phase::Gathering { of, .. } => {
                if let Some(feet) = wave_place(world, self.bounds.centre()) {
                    self.tries = 0;
                    self.send_wave(world, id, feet);
                } else if self.tries < TRIES {
                    let left = RETRY_TICKS;
                    self.phase = Phase::Gathering { left, of };
                    self.tries += 1;
                } else {
                    self.end(world, End::Expired);
                }
            }
            Phase::Fighting => {
                self.muster(world, id);
                let cleared = self.raiders.is_empty();
                if cleared && self.wave < self.waves {
                    self.phase = Phase::Gathering {
                        left: PAUSE_TICKS,
                        of: PAUSE_TICKS,
                    };
                } else if cleared {
                    self.end(world, End::Victory);
                }
            }
            Phase::Over { .. } => {}
        }
        true
    }

    /// The next wave stands at `feet`.
    fn send_wave(&mut self, world: &mut World, id: RaidId, feet: DVec3) {
        for (identifier, event, count) in WAVES[self.wave] {
            let reference = ActorReference {
                identifier: (*identifier).into(),
                event: Some((*event).into()),
            };
            for _ in 0..*count {
                match spawn_mob_as(world, &reference, feet, 0.0, SpawnCause::Spawned) {
                    Ok(raider) => {
                        world.entity_mut(raider).insert(Raider(id));
                        self.raiders.push(raider);
                    }
                    Err(error) => warn!(%identifier, %error, "a raider did not come"),
                }
            }
        }
        self.wave += 1;
        self.phase = Phase::Fighting;
        self.strength = self.health(world);
        play_level_sound(world, self.raiders.first().copied(), feet, HORN, -1);
    }

    /// Who is still there: the living raiders and those who came riding on one.
    fn muster(&mut self, world: &mut World, id: RaidId) {
        self.raiders.retain(|&raider| {
            world.get::<Raider>(raider).is_some() && world.get::<Dead>(raider).is_none()
        });
        let riders: Vec<Entity> = self
            .raiders
            .iter()
            .flat_map(|&raider| riding::riders_of(world, raider))
            .copied()
            .filter(|&rider| {
                world.get::<Player>(rider).is_none() && world.get::<Raider>(rider).is_none()
            })
            .collect();
        for rider in riders {
            world.entity_mut(rider).insert(Raider(id));
            self.raiders.push(rider);
            self.strength += health_of(world, rider);
        }
    }

    fn health(&self, world: &World) -> f32 {
        let healths = self.raiders.iter();
        healths.map(|&raider| health_of(world, raider)).sum()
    }

    fn end(&mut self, world: &mut World, end: End) {
        self.phase = Phase::Over {
            end,
            left: END_TICKS,
        };
        let event = match end {
            End::Defeat => "minecraft:start_celebrating",
            End::Victory | End::Expired => "minecraft:raid_expired",
        };
        for raider in std::mem::take(&mut self.raiders) {
            if world.get::<Raider>(raider).is_some() {
                world.entity_mut(raider).remove::<Raider>();
                fire_named(world, raider, &SelfEvent(event.into()), None, "raid");
            }
        }
        if end == End::Victory {
            self.thank(world);
        }
    }

    fn thank(&self, world: &mut World) {
        let Some(hero) = EffectType::from_name("village_hero") else {
            return;
        };
        let mut players = world.query_filtered::<(Entity, &PlayerUuid), With<Player>>();
        let heroes: Vec<Entity> = players
            .iter(world)
            .filter(|(_, uuid)| self.heroes.contains(&uuid.0))
            .map(|(player, _)| player)
            .collect();
        for player in heroes {
            let effect = ActiveEffect::new(0, HERO_TICKS);
            crate::entity::effects::give(world, player, hero, effect);
        }
    }

    /// What the bar says and how full it is.
    fn bar(&self, world: &World) -> (String, f32) {
        const NAME: &str = "%raid.name";
        match self.phase {
            Phase::Gathering { left, of } => {
                // A step a second and a half of the longest wait is smooth enough.
                let steps = 20.0;
                let full = 1.0 - left as f32 / of.max(1) as f32;
                (NAME.into(), (full * steps).floor() / steps)
            }
            Phase::Fighting => {
                let share = self.health(world) / self.strength.max(f32::MIN_POSITIVE);
                let name = match self.raiders.len() {
                    few @ 1..=2 => format!("{NAME} - %raid.progress {few}"),
                    _ => NAME.into(),
                };
                (name, share.clamp(0.0, 1.0))
            }
            Phase::Over { end, .. } => match end {
                End::Victory => (format!("{NAME} - %raid.victory"), 0.0),
                End::Defeat => (format!("{NAME} - %raid.defeat"), 0.0),
                End::Expired => ("%raid.expiry".into(), 0.0),
            },
        }
    }

    /// Tell the players around the village what changed; when the raid does not
    /// go on, that the bar is gone.
    fn show(&mut self, world: &mut World, goes_on: bool) {
        let centre = self.bounds.centre();
        let mut players =
            world.query_filtered::<(Entity, &Position), (With<Player>, With<PlayerSession>)>();
        let viewers: HashSet<Entity> = players
            .iter(world)
            .filter(|(_, eyes)| {
                let feet = eyes.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
                let block = feet.floor().as_ivec3();
                (block - centre).abs().cmple(BAR_REACH).all() || self.bounds.contains(block)
            })
            .filter(|_| goes_on)
            .map(|(player, _)| player)
            .collect();
        let (name, share) = self.bar(world);
        for &viewer in viewers.difference(&self.bar.viewers) {
            send_raid_bar(world, viewer, EnumsBossEventUpdateType::Add, &name, share);
        }
        for &viewer in viewers.intersection(&self.bar.viewers) {
            if name != self.bar.name {
                let event = EnumsBossEventUpdateType::UpdateName;
                send_raid_bar(world, viewer, event, &name, share);
            }
            if share.to_bits() != self.bar.share.to_bits() {
                let event = EnumsBossEventUpdateType::UpdatePercent;
                send_raid_bar(world, viewer, event, &name, share);
            }
        }
        for &viewer in self.bar.viewers.difference(&viewers) {
            send_raid_bar(
                world,
                viewer,
                EnumsBossEventUpdateType::Remove,
                &name,
                share,
            );
        }
        self.bar = Bar {
            name,
            share,
            viewers,
        };
    }
}

fn health_of(world: &World, raider: Entity) -> f32 {
    world
        .get::<Health>(raider)
        .map_or(0.0, |health| health.current)
}

/// Where a wave can stand around `centre`: on the highest whole block of a
/// random column, in the dry and with room for a ravager.
fn wave_place(world: &mut World, centre: IVec3) -> Option<DVec3> {
    let (sideways, up) = WAVE_REACH;
    (0..COLUMNS).find_map(|_| {
        let random = &mut world.resource_mut::<EntityRandom>().0;
        let top = centre
            + IVec3::new(
                random.gen_range(-sideways..=sideways),
                up,
                random.gen_range(-sideways..=sideways),
            );
        let ground = highest_floor(world, top, 2 * up + 1)?;
        let feet = ground.as_dvec3() + DVec3::new(0.5, 1.0, 0.5);
        let half = ROOM.with_y(0.0) / 2.0;
        let room = Aabb::new(feet - half, feet + half + DVec3::Y * ROOM.y);
        let free = !collides_with_blocks(&*world, room) && living_liquid(&*world, room).is_none();
        free.then_some(feet)
    })
}
