//! `minecraft:transformation`: the mob turns into another actor (run by
//! [`crate::entity::mob::life::transformation`]).
//!
//! A transformation runs when it names its target, optionally with a spawn
//! event (`minecraft:drowned<minecraft:as_adult>`), a delay with what blocks
//! nearby take off it ([`Assist`]), sounds, `preserve_equipment`,
//! `drop_inventory` and `drop_equipment` (what the mob carries, or wears and
//! holds, falls where it stood) and `keep_level` (its trades). Measured on
//! BDS 1.26.51:
//! the mooshroom's cow replaces the sheared mooshroom on the next mob tick
//! at its feet and facing, spawned with `minecraft:entity_transformed`,
//! and none of its effects carry over; a zombie (or husk) under water
//! turns into a drowned (a zombie) the delay after it gained the
//! component, with the item in its hand (`sweep.py drowned --items
//! convert`). The new mob's event sees the old one as `other`: the zoglin and
//! the zombie pigman stay babies that way. A transformation with added
//! groups or `keep_owner` is accepted without behaviour (see
//! [`super::ACCEPTED_WITHOUT_BEHAVIOUR`]).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{self, TransformationDelay};
use unastar_data::actor_identifiers::ActorType;

use super::common::{UnknownBlock, block_entry};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::{ActorReference, ActorReferenceError};

/// Why a `minecraft:transformation` body cannot be compiled.
#[derive(Debug, Error)]
pub enum TransformationError {
    #[error("transformation into: {0}")]
    Into(#[from] ActorReferenceError),
    #[error("transformation delay: {0}")]
    Block(#[from] UnknownBlock),
}

impl ComponentError for TransformationError {}
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// The zombified piglin's old identifier: the vanilla pig transforms into it,
/// and no vanilla definition has it any more.
const OLD_ZOMBIE_PIGMAN: &str = "minecraft:pig_zombie";

/// A transformation that runs: the mob becomes `into` `delay_ticks` after
/// it gained the transformation.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct TransformationConfig {
    /// The actor the mob becomes, and the event it spawns with.
    pub into: ActorReference,
    pub delay_ticks: u32,
    /// The level sound played where the mob transforms.
    pub sound: Option<Arc<str>>,
    /// The new mob takes the old one's equipment.
    pub preserve_equipment: bool,
    /// The old mob's inventory drops.
    pub drop_inventory: bool,
    /// What the old mob wears and holds drops.
    pub drop_equipment: bool,
    /// The new mob takes the old one's trades and trade level.
    pub keep_level: bool,
    /// Up to this many more ticks, drawn when it starts.
    pub delay_spread: (u32, u32),
    /// Blocks nearby that shorten the delay.
    pub assist: Option<Assist>,
    /// The level sound played when the delay starts.
    pub begin_sound: Option<Arc<str>>,
}

/// Blocks around a transforming mob that speed it up (beds and iron bars
/// around a zombie villager being cured).
#[derive(Debug, Clone, PartialEq)]
pub struct Assist {
    /// Chance per tick that the blocks are looked at.
    pub chance: f32,
    /// Chance that a block found takes a tick off.
    pub block_chance: f32,
    pub radius: i32,
    /// The most blocks that count at a time.
    pub most: usize,
    /// First and last runtime id of each block.
    pub blocks: Arc<[(u32, u32)]>,
}

/// The tick a running transformation is due.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransformationDue(pub u64);

/// Register the transformation kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::Transformation| Ok(compile(&b)?),
        |value: &Option<TransformationConfig>, entity| {
            if let Some(config) = value {
                entity.insert(config.clone()).remove::<TransformationDue>();
            }
        },
        |entity| {
            entity.remove::<(TransformationConfig, TransformationDue)>();
        },
    )
}

/// The largest box a transforming mob looks for assisting blocks in.
const MAX_ASSIST_RADIUS: i32 = 8;
/// The blocks that count when a definition names no `block_max`: the published
/// default is 0, and the zombie villager, the one definition with
/// `block_types`, leaves it out (Java Edition counts 14).
const DEFAULT_ASSIST_BLOCKS: usize = 14;

fn ticks(seconds: f32) -> u32 {
    (seconds.max(0.0) * TICKS_PER_SECOND).round() as u32
}

/// The delay in ticks, how many more are drawn, and what shortens it.
type Delay = (u32, (u32, u32), Option<Assist>);

fn delay(delay: &Option<TransformationDelay>) -> Result<Delay, UnknownBlock> {
    let detail = match delay {
        None => return Ok((0, (0, 0), None)),
        Some(TransformationDelay::Seconds(seconds)) => return Ok((ticks(*seconds), (0, 0), None)),
        Some(TransformationDelay::Detailed(detail)) => detail,
    };
    let least = ticks(detail.range_min);
    let spread = (least, ticks(detail.range_max).max(least));
    let blocks = detail
        .block_types
        .iter()
        .map(|name| block_entry(name).map(|entry| (entry.min_state_id, entry.max_state_id)))
        .collect::<Result<Vec<_>, _>>()?;
    let assist = (!blocks.is_empty()).then(|| Assist {
        chance: detail.block_assist_chance,
        block_chance: detail.block_chance,
        radius: detail.block_radius.clamp(0, MAX_ASSIST_RADIUS),
        most: usize::try_from(detail.block_max)
            .ok()
            .filter(|&most| most > 0)
            .unwrap_or(DEFAULT_ASSIST_BLOCKS),
        blocks: blocks.into(),
    });
    Ok((ticks(detail.value), spread, assist))
}

/// The transformation that runs, or `None` for one accepted without
/// behaviour; a malformed target fails.
fn compile(b: &body::Transformation) -> Result<Option<TransformationConfig>, TransformationError> {
    let mut into = b.into.parse::<ActorReference>()?;
    if &*into.identifier == OLD_ZOMBIE_PIGMAN {
        into.identifier = Arc::from(ActorType::ZombiePigman.name());
    }
    if b.add.is_some() || b.keep_owner {
        return Ok(None);
    }
    let (delay_ticks, delay_spread, assist) = delay(&b.delay)?;
    Ok(Some(TransformationConfig {
        into,
        delay_ticks,
        delay_spread,
        assist,
        begin_sound: b
            .begin_transform_sound
            .first()
            .map(|sound| Arc::from(sound.as_str())),
        drop_equipment: b.drop_equipment,
        keep_level: b.keep_level,
        sound: b
            .transformation_sound
            .first()
            .map(|sound| Arc::from(sound.as_str())),
        preserve_equipment: b.preserve_equipment,
        drop_inventory: b.drop_inventory,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(json: serde_json::Value) -> body::Transformation {
        serde_json::from_value(json).expect("transformation body")
    }

    #[test]
    fn a_transformation_with_a_target_delay_sound_and_kept_equipment_runs() {
        assert_eq!(
            compile(&body(serde_json::json!({"into": "minecraft:cow"}))).unwrap(),
            Some(TransformationConfig {
                into: "minecraft:cow".parse().unwrap(),
                delay_ticks: 0,
                sound: None,
                preserve_equipment: false,
                drop_inventory: false,
                drop_equipment: false,
                keep_level: false,
                delay_spread: (0, 0),
                assist: None,
                begin_sound: None,
            })
        );
        assert_eq!(
            compile(&body(serde_json::json!({
                "into": "minecraft:drowned<minecraft:as_adult>",
                "delay": {"value": 15},
                "preserve_equipment": true,
                "transformation_sound": "convert_to_drowned"
            })))
            .unwrap(),
            Some(TransformationConfig {
                into: "minecraft:drowned<minecraft:as_adult>".parse().unwrap(),
                delay_ticks: 300,
                sound: Some(Arc::from("convert_to_drowned")),
                preserve_equipment: true,
                drop_inventory: false,
                drop_equipment: false,
                keep_level: false,
                delay_spread: (0, 0),
                assist: None,
                begin_sound: None,
            })
        );
        for extra in [
            serde_json::json!({"into": "minecraft:witch", "keep_owner": true}),
            serde_json::json!({"into": "minecraft:villager_v2", "add": {"component_groups": ["x"]}}),
        ] {
            assert_eq!(compile(&body(extra.clone())).unwrap(), None, "{extra}");
        }
        assert!(compile(&body(serde_json::json!({"into": "minecraft:zombie<"}))).is_err());
    }

    /// The cure takes 180 to 300 seconds, less with beds and iron bars around.
    #[test]
    fn the_cure_of_a_zombie_villager_draws_its_delay_and_knows_its_blocks() {
        let definition =
            unastar_data::actor_definitions::get("minecraft:zombie_villager_v2").unwrap();
        let cure = &definition.component_groups["to_villager"]["minecraft:transformation"];
        let cure = compile(&body(cure.clone())).unwrap().unwrap();
        assert_eq!((cure.delay_ticks, cure.delay_spread), (2000, (1600, 4000)));
        assert!(cure.keep_level && cure.drop_equipment);
        let assist = cure.assist.unwrap();
        assert_eq!((assist.radius, assist.most), (4, 14));
        let bars = block_entry("minecraft:iron_bars").unwrap().default_state_id;
        assert!(
            assist
                .blocks
                .iter()
                .any(|&(first, last)| (first..=last).contains(&bars))
        );
        let unknown = serde_json::json!({"into": "minecraft:villager_v2",
            "delay": {"value": 1, "block_types": ["minecraft:no_such_block"]}});
        assert!(compile(&body(unknown)).is_err());
    }
}
