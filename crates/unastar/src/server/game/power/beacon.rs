//! Beacons: a pyramid of metal and gem blocks under open sky gives the players
//! around it the power somebody chose and paid for.
//!
//! - Every [`INTERVAL`] ticks a beacon looks up and down. Its beam goes out
//!   through every block that lets some light through, and bedrock; under one
//!   that lets none it does nothing. Its level is the number of full layers,
//!   3, 5, 7 and 9 blocks wide, of [`BASE`] blocks below it.
//! - With a level and a chosen power, every player in a square of 11 blocks and
//!   10 more for each level to each side of the beacon's corner, from as far
//!   below up to the top of the world, gets the power for 9 seconds and 2 more
//!   for each level.
//! - The window's one slot takes one [`PAYMENTS`] item. The client's request
//!   names the primary and the secondary power (`0` for none) and destroys the
//!   item; [`Choice::new`] says which choices a level allows. At level 4 the
//!   secondary power is regeneration, or the primary one again, which makes it
//!   level II; another one is paid for like these and never given.
//! - The choice is in the block actor (`primary`, `secondary`), so it is saved
//!   with the chunk.
//!
//! Measured on BDS 1.26.51 (`docs/research/technical-bds-1.26.51.md`): the powers a
//! payment is taken for, how long they last, the reach to the four sides and
//! what cuts the beam. How far below a beacon reaches is public reference
//! (Minecraft Wiki "Beacon").

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::IVec3;
use jolyne::valentine::EnumsItemStackNetResult as Status;
use zuri_nbt::{NBTTag, tag};

use super::{PowerBlocks, Sounds, players, sound_at};
use crate::entity::components::{ActiveEffect, EffectType};
use crate::entity::effects;
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::server::game::block_actors;
use crate::world::ecs::{ChunkData, world_to_local_coords};
use crate::world::light::MAX_LIGHT;

/// Ticks between two looks.
pub(super) const INTERVAL: u64 = 80;
pub(super) const SOUNDS: Sounds = Sounds {
    starts: "beacon.activate",
    works: "beacon.ambient",
    ends: "beacon.deactivate",
};
const CHOSEN_SOUND: &str = "beacon.power";

/// What a layer is made of, in any mix.
const BASE: [BlockId; 5] = [
    BlockId::IRON_BLOCK,
    BlockId::GOLD_BLOCK,
    BlockId::DIAMOND_BLOCK,
    BlockId::EMERALD_BLOCK,
    BlockId::NETHERITE_BLOCK,
];
/// The items a power is paid with, one each.
const PAYMENTS: [&str; 5] = [
    "minecraft:iron_ingot",
    "minecraft:gold_ingot",
    "minecraft:diamond",
    "minecraft:emerald",
    "minecraft:netherite_ingot",
];
const MAX_LEVEL: u8 = 4;
/// The primary powers and the level each needs.
const POWERS: [(EffectType, u8); 6] = [
    (EffectType::SPEED, 1),
    (EffectType::HASTE, 1),
    (EffectType::RESISTANCE, 2),
    (EffectType::JUMP_BOOST, 2),
    (EffectType::STRENGTH, 3),
    (EffectType::REGENERATION, 4),
];
/// The secondary power beside the primary one again.
const SECONDARY: EffectType = EffectType::REGENERATION;
/// Reach from the corner of lowest x and z: these blocks, and these for each
/// level.
const REACH: (i32, i32) = (11, 10);
/// Ticks a power lasts: these, and these for each level.
const LASTS: (u32, u32) = (180, 40);

pub(crate) const ID: &str = "Beacon";
const PRIMARY_KEY: &str = "primary";
const SECONDARY_KEY: &str = "secondary";

/// Whether a beacon takes `item` as payment.
pub(crate) fn takes(item: &str) -> bool {
    PAYMENTS.contains(&item)
}

/// The powers of a beacon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    primary: EffectType,
    secondary: Option<EffectType>,
}

impl Choice {
    /// What a request that names the effects `primary` and `secondary` chooses
    /// at a beacon of `level`.
    pub(crate) fn new(level: u8, primary: i32, secondary: i32) -> Result<Self, Status> {
        let (primary, needs) = POWERS
            .into_iter()
            .find(|(power, _)| i32::from(power.0) == primary)
            .ok_or(Status::Unknownprimaryeffect)?;
        if level < needs {
            return Err(Status::Primaryeffectunavailable);
        }
        let secondary = match secondary {
            0 => None,
            _ if level < MAX_LEVEL => return Err(Status::Secondaryeffectunavailable),
            named => {
                let (power, _) = POWERS
                    .into_iter()
                    .find(|(power, _)| i32::from(power.0) == named)
                    .ok_or(Status::Secondaryeffectoutofrange)?;
                // BDS takes the payment for any other, and gives nothing.
                [primary, SECONDARY].contains(&power).then_some(power)
            }
        };
        Ok(Self { primary, secondary })
    }

    /// The powers the actor at `pos` keeps that a beacon of `level` still
    /// gives: a pyramid that lost layers loses the power that needs them.
    fn kept(world: &World, pos: IVec3, level: u8) -> Option<Self> {
        let actor = block_actors::read(world, pos)?;
        let number = |key| match actor.0.get(key) {
            Some(NBTTag::Int(number)) => number.0,
            _ => 0,
        };
        let primary = number(PRIMARY_KEY);
        let secondary = if level < MAX_LEVEL {
            0
        } else {
            number(SECONDARY_KEY)
        };
        Self::new(level, primary, secondary).ok()
    }

    /// The effects it gives and their amplifiers.
    fn effects(self) -> impl Iterator<Item = (EffectType, u8)> {
        let twice = self.secondary == Some(self.primary);
        let beside = self.secondary.filter(|_| !twice);
        [
            Some((self.primary, u8::from(twice))),
            beside.map(|it| (it, 0)),
        ]
        .into_iter()
        .flatten()
    }
}

/// The actor of a beacon at `pos`.
pub(crate) fn actor(pos: IVec3, choice: Option<Choice>) -> tag::Compound {
    let number =
        |power: Option<EffectType>| block_actors::int(power.map_or(0, |power| i32::from(power.0)));
    let mut fields: HashMap<String, NBTTag> = block_actors::header(ID, pos);
    fields.insert("isMovable".into(), block_actors::byte(1));
    fields.insert(PRIMARY_KEY.into(), number(choice.map(|it| it.primary)));
    fields.insert(
        SECONDARY_KEY.into(),
        number(choice.and_then(|it| it.secondary)),
    );
    tag::Compound(fields)
}

/// The full layers under the beacon at `pos`, 0 to 4; 0 where no beacon is.
pub(crate) fn level(world: &World, pos: IVec3) -> u8 {
    let is = |at, blocks: &[BlockId]| {
        world
            .block_at(at)
            .and_then(|state| world.registry().block_id(state))
            .is_some_and(|block| blocks.contains(&block))
    };
    if !is(pos, &[BlockId::BEACON]) {
        return 0;
    }
    let full = |layer: i32| {
        (-layer..=layer)
            .all(|x| (-layer..=layer).all(|z| is(pos + IVec3::new(x, -layer, z), &BASE)))
    };
    (1..=MAX_LEVEL)
        .take_while(|&layer| full(i32::from(layer)))
        .last()
        .unwrap_or(0)
}

/// Whether the beam of the beacon at `pos` reaches the sky.
fn shines(world: &World, pos: IVec3) -> bool {
    let Some(chunk) = block_actors::chunk_entity(world, pos)
        .and_then(|chunk| world.get::<ChunkData>(chunk))
        .map(|chunk| &chunk.inner)
    else {
        return false;
    };
    let (x, _, z) = world_to_local_coords(pos.x, pos.y, pos.z);
    // The height is that of the first cell nothing stands in or above.
    (pos.y + 1..i32::from(chunk.height_map().at(x, z))).all(|y| {
        let state = chunk.get_block(x, y as i16, z);
        unastar_data::light::of(state).dampening < MAX_LIGHT
            || world.registry().is(state, BlockId::BEDROCK)
    })
}

/// The beacon at `pos` looks around and gives its powers; whether it works.
pub(super) fn look(world: &mut World, pos: IVec3) -> bool {
    if !shines(world, pos) {
        return false;
    }
    let level = level(world, pos);
    if level == 0 {
        return false;
    }
    let Some(choice) = Choice::kept(world, pos, level) else {
        return true;
    };
    let reach = REACH.0 + REACH.1 * i32::from(level);
    let lasts = LASTS.0 + LASTS.1 * u32::from(level);
    let (low, high) = (
        (pos - IVec3::splat(reach)).as_dvec3(),
        (pos + IVec3::splat(reach)).as_dvec3(),
    );
    for (player, feet) in players(world) {
        let across = |at: f64, low: f64, high: f64| (low..=high).contains(&at);
        if !across(feet.x, low.x, high.x) || !across(feet.z, low.z, high.z) || feet.y < low.y {
            continue;
        }
        for (effect, amplifier) in choice.effects() {
            let power = ActiveEffect {
                ambient: true,
                ..ActiveEffect::new(amplifier, lasts)
            };
            effects::give(world, player, effect, power);
        }
    }
    true
}

/// Somebody paid for `choice` at the beacon at `pos`: it keeps it, shows it to
/// who sees it and gives it from the next tick on.
pub(crate) fn chosen(world: &mut World, pos: IVec3, choice: Choice) {
    if level(world, pos) == 0 {
        return;
    }
    if let Some(stored) = block_actors::write(world, pos, actor(pos, Some(choice))) {
        block_actors::broadcast(world, pos, &block_actors::data_packet(pos, &stored), None);
    }
    sound_at(world, pos, CHOSEN_SOUND);
    world.resource_mut::<PowerBlocks>().wake(pos);
}
