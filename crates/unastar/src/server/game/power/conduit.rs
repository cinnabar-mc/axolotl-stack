//! Conduits: a heart of the sea in water, inside rings of prismarine, gives
//! conduit power to the players around it that are wet.
//!
//! - It works with water in all the 27 cells around and in it, and at least
//!   [`LEAST_FRAME`] of the 42 cells of the three rings two blocks away made of
//!   [`FRAME`] blocks.
//! - Every 7 of those give 16 blocks of reach. A player in reach that is in
//!   water or rain gets conduit power for 13 seconds every other second, which
//!   the breath and the mining rules read.
//! - With all 42 it hurts one monster in water or rain within
//!   [`ATTACK_REACH`] blocks by [`ATTACK_DAMAGE`] at each look, the same until
//!   that is dead or gone. A look without one draws the next by chance and
//!   leaves it alone until the look after.
//! - Viewers get the block actor when it starts or stops (`Active`).
//!
//! Measured on BDS 1.26.51 (`unastar-data/data/measured/technical/conduits.json`).
//! From public reference (Minecraft Wiki "Conduit"): how far it attacks and that
//! rain is enough for a monster.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::seq::SliceRandom;
use unastar_data::actor_components::body::ActorDamageCause;
use zuri_nbt::{NBTTag, tag};

use super::{Sounds, centre, players, sound_at};
use crate::entity::EntityRandom;
use crate::entity::components::{ActiveEffect, EffectType, Position};
use crate::entity::effects;
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::hurt_mob;
use crate::entity::mob::environment::environment_hit;
use crate::entity::mob::events::{MobFacts, is_family};
use crate::entity::mob::state::Dead;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::cell_liquid;
use crate::registry::block::{BlockId, LiquidKind};
use crate::server::game::block_actors;

/// Ticks between two looks.
pub(super) const INTERVAL: u64 = 40;
pub(super) const SOUNDS: Sounds = Sounds {
    starts: "conduit.activate",
    works: "conduit.ambient",
    ends: "conduit.deactivate",
};
const ATTACK_SOUND: &str = "conduit.attack";

/// What the rings are made of, in any mix.
const FRAME: [BlockId; 4] = [
    BlockId::PRISMARINE,
    BlockId::PRISMARINE_BRICKS,
    BlockId::DARK_PRISMARINE,
    BlockId::SEA_LANTERN,
];
/// The fewest ring blocks it works with, and all of them.
const LEAST_FRAME: usize = 16;
const WHOLE_FRAME: usize = 42;
/// This many ring blocks reach this many blocks.
const REACH: (usize, usize) = (7, 16);
/// Ticks the power lasts.
const LASTS: u32 = 260;
const ATTACK_REACH: f64 = 8.0;
const ATTACK_DAMAGE: f32 = 4.0;

const ID: &str = "Conduit";
const ACTIVE_KEY: &str = "Active";

/// The cells of the three rings around a conduit.
fn rings() -> impl Iterator<Item = IVec3> {
    let along = || -2..=2;
    along()
        .flat_map(move |x| along().flat_map(move |y| along().map(move |z| IVec3::new(x, y, z))))
        .filter(|cell| {
            let far = cell.abs();
            far.max_element() == 2 && far.min_element() == 0
        })
}

/// How many ring blocks the conduit at `pos` works with; `None` when it does
/// not work.
pub(super) fn frame(world: &World, pos: IVec3) -> Option<usize> {
    let wet = |cell| cell_liquid(world, cell).is_some_and(|it| it.kind == LiquidKind::Water);
    let near = || -1..=1;
    let drowned = near().all(|x| near().all(|y| near().all(|z| wet(pos + IVec3::new(x, y, z)))));
    if !drowned {
        return None;
    }
    let frame = rings()
        .filter(|&cell| {
            world
                .block_at(pos + cell)
                .and_then(|state| world.registry().block_id(state))
                .is_some_and(|block| FRAME.contains(&block))
        })
        .count();
    (frame >= LEAST_FRAME).then_some(frame)
}

/// The conduit at `pos` looks around, gives its power and hurts its `prey`;
/// whether it works.
pub(super) fn look(world: &mut World, pos: IVec3, prey: &mut Option<Entity>) -> bool {
    let frame = frame(world, pos);
    show(world, pos, frame.is_some());
    let Some(frame) = frame else {
        *prey = None;
        return false;
    };
    let middle = centre(pos);
    for (player, feet) in players(world) {
        if !reaches(frame, middle, feet) || !wet(world, player) {
            continue;
        }
        let power = ActiveEffect {
            ambient: true,
            ..ActiveEffect::new(0, LASTS)
        };
        effects::give(world, player, EffectType::CONDUIT_POWER, power);
    }
    if frame < WHOLE_FRAME {
        *prey = None;
        return true;
    }
    let near = monsters(world, middle);
    if let Some(monster) = prey.filter(|monster| near.contains(monster)) {
        sound_at(world, pos, ATTACK_SOUND);
        let hit = environment_hit(ATTACK_DAMAGE, ActorDamageCause::Magic);
        hurt_mob(world, monster, hit);
    } else {
        let random = &mut world.get_resource_or_init::<EntityRandom>().0;
        *prey = near.choose(random).copied();
    }
    true
}

/// Whether a conduit with `frame` ring blocks and its middle at `middle`
/// reaches a player with its feet at `feet`.
fn reaches(frame: usize, middle: DVec3, feet: DVec3) -> bool {
    let reach = (frame / REACH.0 * REACH.1) as f64;
    feet.distance_squared(middle) <= reach * reach
}

/// Whether `actor` is in water or rain.
fn wet(world: &World, actor: Entity) -> bool {
    let facts = MobFacts {
        world,
        entity: actor,
        other: None,
    };
    facts.wet(actor).unwrap_or(false)
}

/// The living monsters in water or rain within reach of `middle`.
fn monsters(world: &mut World, middle: DVec3) -> Vec<Entity> {
    let mut mobs = world.query_filtered::<(Entity, &Position), (With<MobKind>, Without<Dead>)>();
    let near: Vec<Entity> = mobs
        .iter(world)
        .filter(|(_, at)| at.0.distance_squared(middle) <= ATTACK_REACH * ATTACK_REACH)
        .map(|(mob, _)| mob)
        .collect();
    near.into_iter()
        .filter(|&mob| is_family(world, mob, "monster") && wet(world, mob))
        .collect()
}

/// Keep in the block actor whether the conduit works, and show a change to who
/// sees it.
fn show(world: &mut World, pos: IVec3, works: bool) {
    let mut actor = block_actors::read(world, pos).unwrap_or_else(|| actor(pos));
    let shown = matches!(actor.0.get(ACTIVE_KEY), Some(NBTTag::Byte(byte)) if byte.0 != 0);
    if shown == works {
        return;
    }
    let active = block_actors::byte(u8::from(works));
    actor.0.insert(ACTIVE_KEY.into(), active);
    if let Some(stored) = block_actors::write(world, pos, actor) {
        block_actors::broadcast(world, pos, &block_actors::data_packet(pos, &stored), None);
    }
}

/// The actor of a conduit at `pos` that does not work.
pub(crate) fn actor(pos: IVec3) -> tag::Compound {
    let mut fields = block_actors::header(ID, pos);
    fields.insert("isMovable".into(), block_actors::byte(1));
    fields.insert(ACTIVE_KEY.into(), block_actors::byte(0));
    fields.insert("Target".into(), block_actors::long(-1));
    tag::Compound(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far the four frames reach: a wet player at each distance from the
    /// conduit's corner, along x.
    #[test]
    fn a_conduit_reaches_as_far_as_on_bds() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../unastar-data/data/measured/technical/conduits.json"
        ))
        .unwrap();
        for frame in [16, 21, 28, 42] {
            let case = &fixture["cases"][&format!("{frame}, how far")];
            let mut rows: Vec<_> = case["rows"].as_array().unwrap().iter().collect();
            rows.extend(case["only"][0].as_array().into_iter().flatten());
            rows.sort_by_key(|row| row[0].as_u64());
            let mut has = false;
            let mut compared = 0;
            for row in rows {
                match row[1].as_str().unwrap() {
                    "event" => has = false,
                    "BDSWatch has" => has = row[2] != "none",
                    // Noted once it stood there for some looks, in water. The
                    // conduit is five blocks up in its scene.
                    "stands" => {
                        let at = |axis: usize| row[2][axis].as_f64().unwrap();
                        let feet = DVec3::new(at(1), at(2) - 5.0, 0.5);
                        let ours = reaches(frame, DVec3::splat(0.5), feet);
                        assert_eq!(ours, has, "{frame} blocks: {feet}");
                        compared += 1;
                    }
                    _ => {}
                }
            }
            assert_eq!(compared, 5, "{frame}");
        }
    }
}
