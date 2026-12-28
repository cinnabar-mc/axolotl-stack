//! Bringing the dragon back with a crystal on each side of the open exit portal.
//!
//! It goes tick by tick as recorded on BDS 1.26.51
//! (`testdata/bds-1.26.51-end-respawn.json`). The portal closes and the crystals
//! point their beams at the place the dragon will appear. After [`PREPARING`] ticks
//! they point at one tower after the other around the ring, [`TOWER_TICKS`] each; at
//! the end of its turn a tower comes back with its crystal. [`SUMMONING`] ticks later
//! they explode, and the dragon is there.
//!
//! A stop does not end it: the record says that it ran, and it starts over if its
//! crystals still stand, as on BDS. It waits while nobody is in the End, and a crystal that
//! is destroyed ends it in any of its steps and opens the portal again (BDS 1.26.71,
//! `testdata/bds-1.26.71-respawn.json`). Provisional: if the End is unloaded meanwhile,
//! it starts over as after a stop; BDS's was kept loaded.

use std::collections::BTreeSet;
use std::ops::Range;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::places::{self, Tower};
use super::{DragonFight, SITE, bring_dragon, build, crown, ready};
use crate::entity::components::Position;
use crate::entity::dragon::{GROWL_SOUND, crystals};
use crate::entity::mob::net::sound::play_level_sound;
use crate::server::game::explosion::{Blast, explode};

const PREPARING: u32 = 100;
const TOWER_TICKS: u32 = 40;
const SUMMONING: u32 = 100;
/// The ticks of the first and the last step in which the dragon is heard.
const HEARD_BEFORE_TOWERS: [Range<u32>; 3] = [0..1, 50..53, 95..PREPARING];
const HEARD_BEFORE_DRAGON: [Range<u32>; 2] = [1..5, 80..SUMMONING];
/// Everything this near the top of a tower goes as it comes back.
const CLEARED: i32 = 10;
/// The powers of the explosions at the tower and of the crystals. Neither breaks
/// blocks here: what the first would is cleared, and Java Edition's second does not.
const TOWER_POWER: f32 = 5.0;
const CRYSTAL_POWER: f32 = 6.0;
const EXPLODE_SOUND: &str = "explode";

/// A dragon on its way back.
#[derive(Debug)]
pub(super) struct Respawn {
    /// Ticks since it began.
    ticks: u32,
    /// The crystals on the portal.
    crystals: Vec<Entity>,
    /// The towers around the ring, as they come back.
    towers: Vec<Tower>,
}

/// What a tick of a respawn is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Preparing(u32),
    /// The tower, and the tick of its turn.
    Tower(usize, u32),
    Summoning(u32),
    /// The tick in which the preparing or the towers give way to the next step.
    Between,
}

impl Step {
    fn at(ticks: u32, towers: usize) -> Self {
        let towers_done = PREPARING + 1 + towers as u32 * TOWER_TICKS;
        if ticks < PREPARING {
            Self::Preparing(ticks)
        } else if ticks == PREPARING || ticks == towers_done {
            Self::Between
        } else if ticks < towers_done {
            let ticks = ticks - PREPARING - 1;
            Self::Tower((ticks / TOWER_TICKS) as usize, ticks % TOWER_TICKS)
        } else {
            Self::Summoning(ticks - towers_done - 1)
        }
    }
}

/// Where a crystal on the portal stands for its side: its box, two blocks wide and
/// high, meets the block two out from the middle and one up.
fn side_of(origin: IVec3, at: DVec3) -> Option<usize> {
    let from = at - origin.as_dvec3();
    let meets = |x: i32, z: i32| {
        let (x, z) = (f64::from(x), f64::from(z));
        from.x > x - 1.0
            && from.x < x + 2.0
            && from.z > z - 1.0
            && from.z < z + 2.0
            && from.y > -1.0
            && from.y < 2.0
    };
    [(2, 0), (-2, 0), (0, 2), (0, -2)]
        .into_iter()
        .position(|(x, z)| meets(x, z))
}

/// Somebody placed a crystal in the End: with one on each side of the open exit
/// portal the dragon comes back. Never while a dragon lives or fades, nor twice at
/// once.
pub fn crystal_placed(world: &mut World) {
    let waiting = world
        .get_resource::<DragonFight>()
        .is_some_and(|fight| fight.settled && fight.saved.killed && fight.respawn.is_none());
    if waiting {
        begin(world);
    }
}

/// A crystal for each side of the exit portal at `origin`, if there are four.
pub(super) fn on_rim(world: &mut World, origin: IVec3) -> Option<Vec<Entity>> {
    let mut sides = BTreeSet::new();
    let crystals: Vec<Entity> = crystals::all(world)
        .into_iter()
        .filter(|(_, at)| side_of(origin, *at).is_some_and(|side| sides.insert(side)))
        .map(|(crystal, _)| crystal)
        .collect();
    (sides.len() == 4).then_some(crystals)
}

/// Start with the crystals that stand on the portal; whether there are enough.
fn begin(world: &mut World) -> bool {
    let fight = world.resource::<DragonFight>();
    let Some(origin) = fight.origin() else {
        return false;
    };
    let seed = fight.seed;
    let Some(crystals) = on_rim(world, origin) else {
        return false;
    };
    build::portal(world, origin, false);
    aim(world, &crystals, Some(places::DRAGON.as_ivec3()));
    let towers = build::towers(world, seed);
    let mut fight = world.resource_mut::<DragonFight>();
    fight.saved.respawning = true;
    fight.respawn = Some(Respawn {
        ticks: 0,
        crystals,
        towers,
    });
    true
}

/// Point the beams of `crystals` at `target`, or put them out.
fn aim(world: &mut World, crystals: &[Entity], target: Option<IVec3>) {
    for &crystal in crystals {
        crystals::aim_beam(world, crystal, target);
    }
}

/// `crystal` is about to be destroyed.
pub(in crate::entity::dragon) fn crystal_lost(world: &mut World, crystal: Entity) {
    let one_of_them = world
        .get_resource::<DragonFight>()
        .and_then(|fight| fight.respawn.as_ref())
        .is_some_and(|respawn| respawn.crystals.contains(&crystal));
    if one_of_them {
        end(world);
    }
}

/// The dragon does not come: the portal opens again.
fn end(world: &mut World) {
    let mut fight = world.resource_mut::<DragonFight>();
    fight.saved.respawning = false;
    let respawn = fight.respawn.take();
    let origin = fight.origin();
    if let Some(respawn) = respawn {
        aim(world, &respawn.crystals, None);
    }
    crystals::unshield(world);
    if let Some(origin) = origin {
        build::portal(world, origin, true);
    }
}

/// A tick of a respawn, if one runs. The dragon is dead.
pub(super) fn tick(world: &mut World) {
    let fight = world.resource::<DragonFight>();
    if !fight.saved.respawning || !ready(world, SITE) {
        return;
    }
    let Some(mut respawn) = world.resource_mut::<DragonFight>().respawn.take() else {
        // It ran when the server stopped.
        if !begin(world) {
            end(world);
        }
        return;
    };
    let whole = respawn
        .crystals
        .iter()
        .all(|&crystal| world.get::<Position>(crystal).is_some());
    if !whole {
        // Unloaded with their chunks: they may be back as other actors.
        return;
    }
    let step = Step::at(respawn.ticks, respawn.towers.len());
    respawn.ticks += 1;
    match step {
        Step::Preparing(tick) => {
            if HEARD_BEFORE_TOWERS
                .iter()
                .any(|heard| heard.contains(&tick))
            {
                growl(world);
            }
        }
        Step::Tower(turn, tick) => {
            let tower = respawn.towers[turn];
            if tick == 0 {
                let place = tower.crystal().floor().as_ivec3();
                aim(world, &respawn.crystals, Some(place));
            } else if tick == TOWER_TICKS - 1 {
                raise(world, tower);
            }
        }
        Step::Between => {}
        Step::Summoning(SUMMONING..) => {
            finish(world, &respawn.crystals);
            return;
        }
        Step::Summoning(tick) => {
            if tick == 0 {
                let target = places::DRAGON.as_ivec3();
                aim(world, &respawn.crystals, Some(target));
            }
            if HEARD_BEFORE_DRAGON
                .iter()
                .any(|heard| heard.contains(&tick))
            {
                growl(world);
            }
        }
    }
    // Unless a crystal went in this very tick.
    let mut fight = world.resource_mut::<DragonFight>();
    if fight.saved.respawning {
        fight.respawn = Some(respawn);
    }
}

fn growl(world: &World) {
    play_level_sound(world, None, places::DRAGON, GROWL_SOUND, -1);
}

/// `tower` comes back with a bang, and a crystal nobody can hurt yet.
fn raise(world: &mut World, tower: Tower) {
    build::clear_around(world, tower, CLEARED);
    // One that stood through the last fight goes with the rest, not off.
    for (crystal, at) in crystals::all(world) {
        if at.distance(tower.crystal()) < 1.0 {
            world.despawn(crystal);
        }
    }
    let top = tower.at(tower.top() + 1).as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    burst(world, top, TOWER_POWER);
    build::raise(world, tower);
    if let Some(crystal) = crown(world, tower) {
        crystals::shield(world, crystal);
        aim(world, &[crystal], Some(places::DRAGON.as_ivec3()));
    }
}

/// The four crystals explode, and the dragon is there.
fn finish(world: &mut World, standing: &[Entity]) {
    let places: Vec<DVec3> = standing
        .iter()
        .filter_map(|&crystal| Some(world.get::<Position>(crystal)?.0))
        .collect();
    for &crystal in standing {
        world.despawn(crystal);
    }
    crystals::unshield(world);
    for at in places {
        burst(world, at, CRYSTAL_POWER);
    }
    world.resource_mut::<DragonFight>().saved.respawning = false;
    bring_dragon(world, None);
}

fn burst(world: &mut World, centre: DVec3, power: f32) {
    let blast = Blast {
        centre,
        damage_centre: centre,
        power,
        source: None,
        breaks_blocks: false,
        causes_fire: false,
        max_resistance: f32::MAX,
        damage_scaling: 1.0,
        knockback_scaling: 1.0,
        drop_chance: 0.0,
        sound: EXPLODE_SOUND.into(),
    };
    explode(world, &blast);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_follow_each_other() {
        for (ticks, step) in [
            (0, Step::Preparing(0)),
            (99, Step::Preparing(99)),
            (100, Step::Between),
            (101, Step::Tower(0, 0)),
            (140, Step::Tower(0, 39)),
            (141, Step::Tower(1, 0)),
            (500, Step::Tower(9, 39)),
            (501, Step::Between),
            (502, Step::Summoning(0)),
            (602, Step::Summoning(100)),
        ] {
            assert_eq!(Step::at(ticks, 10), step);
        }
        assert_eq!(Step::at(102, 0), Step::Summoning(0), "without a tower");
    }

    #[test]
    fn crystals_on_the_rim_count_for_their_side() {
        let origin = IVec3::new(0, 66, 0);
        let side = |x: f64, y: f64, z: f64| side_of(origin, DVec3::new(x, y, z));
        assert_eq!(side(3.5, 67.0, 0.5), Some(0));
        assert_eq!(
            side(3.5, 67.0, 1.5),
            Some(0),
            "beside the middle of its side"
        );
        assert_eq!(side(-2.5, 67.0, 0.5), Some(1));
        assert_eq!(side(0.5, 67.0, 3.5), Some(2));
        assert_eq!(side(0.5, 67.0, -2.5), Some(3));
        assert_eq!(side(2.5, 67.0, 2.5), None, "on a corner");
        assert_eq!(side(0.5, 71.0, 0.5), None, "on the pillar");
        assert_eq!(side(3.5, 69.0, 0.5), None, "higher up");
        assert_eq!(side(5.5, 67.0, 0.5), None, "beside the portal");
    }
}
