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
//!   [`ATTACK_REACH`] blocks by [`ATTACK_DAMAGE`] at each look.
//! - Viewers get the block actor when it starts or stops (`Active`).
//!
//! None of it is measured on BDS: the numbers are public reference (Minecraft
//! Wiki "Conduit"). That it takes the nearest monster is ours; Java Edition
//! draws one and keeps it.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use unastar_data::actor_components::body::ActorDamageCause;
use zuri_nbt::{NBTTag, tag};

use super::{Sounds, centre, players, sound_at};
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

/// The conduit at `pos` looks around, gives its power and hurts a monster;
/// whether it works.
pub(super) fn look(world: &mut World, pos: IVec3) -> bool {
    let frame = frame(world, pos);
    show(world, pos, frame.is_some());
    let Some(frame) = frame else {
        return false;
    };
    let reach = (frame / REACH.0 * REACH.1) as f64;
    let middle = centre(pos);
    for (player, feet) in players(world) {
        if feet.distance_squared(middle) > reach * reach || !wet(world, player) {
            continue;
        }
        let power = ActiveEffect {
            ambient: true,
            ..ActiveEffect::new(0, LASTS)
        };
        effects::give(world, player, EffectType::CONDUIT_POWER, power);
    }
    if frame == WHOLE_FRAME
        && let Some(monster) = nearest_monster(world, middle)
    {
        sound_at(world, pos, ATTACK_SOUND);
        let hit = environment_hit(ATTACK_DAMAGE, ActorDamageCause::Magic);
        hurt_mob(world, monster, hit);
    }
    true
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

fn nearest_monster(world: &mut World, middle: DVec3) -> Option<Entity> {
    let mut mobs = world.query_filtered::<(Entity, &Position), (With<MobKind>, Without<Dead>)>();
    let mut near: Vec<(f64, Entity)> = mobs
        .iter(world)
        .map(|(mob, position)| (position.0.distance_squared(middle), mob))
        .filter(|(distance, _)| *distance <= ATTACK_REACH * ATTACK_REACH)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.into_iter()
        .map(|(_, mob)| mob)
        .find(|&mob| is_family(world, mob, "monster") && wet(world, mob))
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
