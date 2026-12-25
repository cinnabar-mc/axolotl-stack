//! What only the ravager has: `minecraft:behavior.knockback_roar` (run by
//! `mob::ai::roar`), `minecraft:ravager_blocked` (`mob::combat::roar`),
//! `minecraft:break_blocks` (`mob::life::trample`) and the actor flag of
//! `minecraft:is_stunned`. Its `behavior.delayed_attack` is a melee goal
//! (`super::hostile`).

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;
use thiserror::Error;
use unastar_data::actor_components::body::{self, EventTrigger};
use unastar_rules::filter::Filter;

use super::blocks::NamedBlocks;
use super::common::{
    FilterError, SelfEvent, SelfEventError, UnknownBlock, filter, insert, self_event,
};
use super::hostile::controls;
use crate::entity::definition::flags::register_flag;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;

/// Old block names that meant several of today's blocks.
const OLD_GROUPS: [(&str, &[&str]); 6] = [
    (
        "leaves",
        &[
            "oak_leaves",
            "spruce_leaves",
            "birch_leaves",
            "jungle_leaves",
        ],
    ),
    ("leaves2", &["acacia_leaves", "dark_oak_leaves"]),
    (
        "sapling",
        &[
            "oak_sapling",
            "spruce_sapling",
            "birch_sapling",
            "jungle_sapling",
            "acacia_sapling",
            "dark_oak_sapling",
        ],
    ),
    ("tallgrass", &["short_grass", "fern"]),
    (
        "double_plant",
        &[
            "sunflower",
            "lilac",
            "tall_grass",
            "large_fern",
            "rose_bush",
            "peony",
        ],
    ),
    (
        "red_flower",
        &[
            "poppy",
            "blue_orchid",
            "allium",
            "azure_bluet",
            "red_tulip",
            "orange_tulip",
            "white_tulip",
            "pink_tulip",
            "oxeye_daisy",
            "cornflower",
            "lily_of_the_valley",
        ],
    ),
];

/// Why a component of the ravager cannot be compiled.
#[derive(Debug, Error)]
pub enum RavagerError {
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error(transparent)]
    Block(#[from] UnknownBlock),
}

impl ComponentError for RavagerError {}

/// `minecraft:behavior.knockback_roar`: the mob roars, which hurts and throws
/// back who is around it.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct KnockbackRoarGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// Ticks from the start to the blow, to the end, and from there to the next.
    pub blow_ticks: u64,
    pub duration_ticks: u64,
    pub cooldown_ticks: u64,
    pub damage: f32,
    /// Blocks around the mob's box.
    pub range: f64,
    pub horizontal: f64,
    pub vertical: f64,
    pub height_cap: f64,
    /// Whom it hurts and whom it throws back; everybody without a filter.
    pub hurts: Option<Filter>,
    pub throws: Option<Filter>,
    pub on_end: Option<SelfEvent>,
}

/// `minecraft:ravager_blocked`: a shield stopped the mob's hit.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct BlockedConfig {
    /// How hard the one behind the shield is pushed back.
    pub strength: f64,
    /// Weighted reactions; `None` is none.
    pub reactions: Vec<(u32, Option<SelfEvent>)>,
}

/// `minecraft:break_blocks`: what the mob breaks as it walks.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct TramplesConfig(pub NamedBlocks);

fn ticks(seconds: f32) -> u64 {
    (seconds.max(0.0) * TICKS_PER_SECOND) as u64
}

fn event(trigger: body::ActorDefinitionTrigger) -> Result<Option<SelfEvent>, SelfEventError> {
    (!trigger.event.is_empty())
        .then(|| self_event(&EventTrigger::Trigger(trigger)))
        .transpose()
}

/// The blocks `names` means, old names included.
fn named(names: &[String]) -> Result<NamedBlocks, UnknownBlock> {
    let names: Vec<String> = names
        .iter()
        .flat_map(|name| {
            let group = OLD_GROUPS.iter().find(|(old, _)| old == name);
            group.map_or_else(
                || vec![name.clone()],
                |(_, today)| today.iter().map(|name| (*name).to_owned()).collect(),
            )
        })
        .collect();
    NamedBlocks::resolve(&names)
}

pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    register_flag::<body::IsStunned, { actor_flags::STUNNED }>(builder)?;
    insert(builder, |b: body::BehaviorKnockbackRoar| {
        Ok::<_, RavagerError>(KnockbackRoarGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            blow_ticks: ticks(b.attack_time),
            duration_ticks: ticks(b.duration),
            cooldown_ticks: ticks(b.cooldown_time),
            damage: b.knockback_damage as f32,
            range: f64::from(b.knockback_range.max(0)),
            horizontal: f64::from(b.knockback_horizontal_strength),
            vertical: f64::from(b.knockback_vertical_strength),
            height_cap: f64::from(b.knockback_height_cap),
            hurts: b.damage_filters.as_ref().map(filter).transpose()?,
            throws: b.knockback_filters.as_ref().map(filter).transpose()?,
            on_end: event(b.on_roar_end)?,
        })
    })?;
    insert(builder, |b: body::RavagerBlocked| {
        let reactions = b
            .reaction_choices
            .into_iter()
            .map(|choice| {
                let reaction = choice.value.map(event).transpose()?.flatten();
                Ok((choice.weight, reaction))
            })
            .collect::<Result<_, SelfEventError>>()?;
        Ok::<_, RavagerError>(BlockedConfig {
            strength: f64::from(b.knockback_strength),
            reactions,
        })
    })?;
    insert(builder, |b: body::BreakBlocks| {
        Ok::<_, RavagerError>(TramplesConfig(named(&b.breakable_blocks)?))
    })
}
