//! What makes a mob live in a village: the trades it offers
//! (`minecraft:economy_trade_table`), its place in the village
//! (`minecraft:dweller`), its day (`minecraft:scheduler`) and the goals of a
//! villager. They run in `mob::trade`, `mob::village` and `mob::ai::villager`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_data_i_ds as ids;
use thiserror::Error;
use unastar_data::actor_components::body::{self, ActorDefinitionTrigger, FilterSubject};
use unastar_rules::filter::Filter;
use unastar_rules::trade::TradeTable;

use super::common::{FilterError, SelfEvent, filter, insert, insert_infallible};
use super::goals::GoalBase;
use super::hostile::controls;
use super::village_life::CompostRules;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;
use crate::entity::mob::persistence::Restoring;
use crate::entity::mob::trade::{self, Trades};
use crate::entity::mob::village::DayPlan;

/// Why one of these bodies cannot be compiled.
#[derive(Debug, Error)]
pub enum VillageError {
    #[error("trade table {0} is not in the embedded trade tables")]
    UnknownTable(String),
    #[error("economy_trade_table {0} is not implemented")]
    Trade(&'static str),
    #[error("scheduled event {0} targets another actor; only self is implemented")]
    OtherTarget(String),
    #[error(transparent)]
    Filter(#[from] FilterError),
}

impl ComponentError for VillageError {}

/// `minecraft:economy_trade_table`: the mob trades (`mob::trade`).
#[derive(Component, Debug, Clone)]
pub struct EconomyTradeConfig {
    /// The table's path in the pack, which a saved trader names.
    pub path: Arc<str>,
    pub table: &'static TradeTable,
    /// The title of the trade screen, a translation key.
    pub display_name: Arc<str>,
    /// The minor and major positive gossip a cure adds, negative.
    pub cured_discount: [i32; 2],
    /// The lowest each of them goes.
    pub max_cured_discount: [i32; 2],
    /// The trades stay with the mob when it transforms.
    pub persist_trades: bool,
}

/// `minecraft:dweller`: the mob belongs to a village.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct DwellerConfig {
    pub role: DwellerRole,
    /// It looks for a bed, a job site and a bell of its own.
    pub can_find_poi: bool,
    /// Its profession; none while it is unskilled.
    pub profession: Option<Arc<str>>,
    /// Ticks between two looks around: this many and up to `interval_spread`
    /// more.
    pub interval: u64,
    pub interval_spread: u64,
    /// What players in a village gain when the mob founds it, the first time.
    pub first_founding_reward: i32,
}

/// `dweller_role`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DwellerRole {
    /// It lives there.
    Inhabitant,
    /// It guards the village: the iron golem one made.
    Defender,
    /// `hostile` (raiders) and `passive` (cats): read, without effect yet.
    Other,
}

/// `minecraft:scheduler`: the first event whose filter passes is what the mob
/// does now.
#[derive(Component, Debug, Clone)]
pub struct SchedulerConfig {
    pub events: Arc<[(Option<Filter>, SelfEvent)]>,
    /// Ticks between the hour and the mob following it.
    pub delay_ticks: (u64, u64),
}

/// `minecraft:behavior.trade_with_player`: the mob stands still for its
/// customer.
#[derive(Component, Debug, Clone)]
pub struct TradeWithPlayerGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    /// What the mob must pass to trade.
    pub filter: Option<Filter>,
    /// The customer may be this far away.
    pub max_distance: f64,
}

/// `minecraft:behavior.look_at_trading_player`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct LookAtTradingPlayerGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
}

/// `minecraft:behavior.sleep`: the mob goes to its bed and lies down.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct SleepGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    /// Ticks before it tries again after it was woken.
    pub cooldown_ticks: u64,
    /// Ticks before it tries again when it does not reach its bed.
    pub timeout_ticks: u64,
}

/// `minecraft:behavior.work` and `minecraft:behavior.work_composter`: the mob
/// goes to its job site and works there.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct WorkGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    /// Ticks it stays at the site.
    pub active_ticks: u32,
    pub cooldown_ticks: u64,
    pub on_arrival: Option<SelfEvent>,
    pub in_rain: bool,
    /// With this many ticks of work left or fewer, rain does not stop it.
    pub rain_tolerance: u32,
}

/// The farmer's [`WorkGoal`], a component of its own as the packs give it one.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct WorkComposterGoal {
    pub work: WorkGoal,
    pub compost: CompostRules,
}

/// `minecraft:behavior.mingle`: the mob goes to its village's bell and chats
/// with others there.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct MingleGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
    pub duration_ticks: u32,
    pub cooldown_ticks: u64,
    pub distance: f64,
}

/// `minecraft:behavior.move_towards_dwelling_restriction`: a mob that strayed
/// from its village walks back.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct DwellingRestrictionGoal {
    pub base: GoalBase,
    pub(crate) controls: GoalControls,
}

fn ticks(seconds: f32) -> u64 {
    (seconds.max(0.0) * TICKS_PER_SECOND) as u64
}

fn base(priority: i32, speed_multiplier: f32) -> GoalBase {
    GoalBase {
        priority,
        speed_multiplier,
    }
}

fn arrival(trigger: &ActorDefinitionTrigger) -> Result<Option<SelfEvent>, VillageError> {
    if trigger.event.is_empty() {
        return Ok(None);
    }
    if trigger.target != FilterSubject::SelfValue {
        return Err(VillageError::OtherTarget(trigger.event.clone()));
    }
    Ok(Some(SelfEvent(Arc::from(trigger.event.as_str()))))
}

/// Register the village and trade component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::EconomyTradeTable| Ok(compile_trades(&b)?),
        |config: &Option<EconomyTradeConfig>, entity| {
            let Some(config) = config else {
                return;
            };
            // Another trade: the offers of the old one are gone.
            if entity
                .get::<Trades>()
                .is_some_and(|trades| trades.path != config.path)
            {
                entity.remove::<Trades>();
            }
            entity.insert(config.clone());
            trade::show_level(entity);
        },
        |entity| {
            entity.remove::<EconomyTradeConfig>();
            if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
                metadata.set_int(ids::MAX_TRADE_TIER, 0);
            }
        },
    )?;
    // The villager's work adds it once in the morning and once in the
    // afternoon: the other parts of its day take it away again.
    builder.register(
        |_: body::TradeResupply| Ok(()),
        |_: &(), entity| {
            if !entity.contains::<Restoring>()
                && let Some(mut trades) = entity.get_mut::<Trades>()
            {
                trades.restock();
            }
        },
        |_| {},
    )?;
    insert_infallible(builder, |b: body::Dweller| DwellerConfig {
        role: match b.dweller_role.as_str() {
            "inhabitant" => DwellerRole::Inhabitant,
            "defender" => DwellerRole::Defender,
            _ => DwellerRole::Other,
        },
        can_find_poi: b.can_find_poi,
        profession: b.preferred_profession.as_deref().map(Arc::from),
        interval: u64::try_from(b.update_interval_base).unwrap_or(0).max(1),
        interval_spread: u64::try_from(b.update_interval_variant).unwrap_or(0),
        first_founding_reward: b.first_founding_reward,
    })?;
    builder.register(
        |b: body::Scheduler| Ok(compile_scheduler(&b)?),
        |config: &SchedulerConfig, entity| {
            // Another day: what the mob followed so far says nothing about it.
            entity.insert(config.clone()).remove::<DayPlan>();
        },
        |entity| {
            entity.remove::<(SchedulerConfig, DayPlan)>();
        },
    )?;
    insert(builder, |b: body::BehaviorTradeWithPlayer| {
        Ok::<_, VillageError>(TradeWithPlayerGoal {
            priority: b.priority,
            // Not `LOOK`: `behavior.look_at_trading_player` runs beside it.
            controls: controls(&b.control_flags, GoalControls::MOVE),
            filter: b.filters.as_ref().map(filter).transpose()?,
            max_distance: f64::from(b.max_distance_from_player),
        })
    })?;
    insert_infallible(builder, |b: body::BehaviorLookAtTradingPlayer| {
        LookAtTradingPlayerGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::LOOK),
        }
    })?;
    insert_infallible(builder, |b: body::BehaviorSleep| SleepGoal {
        base: base(b.priority, b.speed_multiplier),
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        cooldown_ticks: ticks(b.cooldown_time),
        timeout_ticks: ticks(b.timeout_cooldown),
    })?;
    insert(builder, |b: body::BehaviorWork| {
        Ok::<_, VillageError>(WorkGoal {
            base: base(b.priority, b.speed_multiplier),
            controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
            active_ticks: b.active_time.max(0) as u32,
            cooldown_ticks: b.goal_cooldown.max(0) as u64,
            on_arrival: arrival(&b.on_arrival)?,
            in_rain: b.can_work_in_rain,
            rain_tolerance: b.work_in_rain_tolerance.max(0) as u32,
        })
    })?;
    insert(builder, |b: body::BehaviorWorkComposter| {
        Ok::<_, VillageError>(WorkComposterGoal {
            compost: CompostRules::new(&b),
            work: WorkGoal {
                base: base(b.priority, b.speed_multiplier),
                controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
                active_ticks: b.active_time.max(0) as u32,
                cooldown_ticks: b.goal_cooldown.max(0) as u64,
                on_arrival: arrival(&b.on_arrival)?,
                in_rain: b.can_work_in_rain,
                rain_tolerance: b.work_in_rain_tolerance.max(0) as u32,
            },
        })
    })?;
    insert_infallible(builder, |b: body::BehaviorMingle| MingleGoal {
        base: base(b.priority, b.speed_multiplier),
        controls: controls(&b.control_flags, GoalControls::MOVE | GoalControls::LOOK),
        duration_ticks: ticks(b.duration) as u32,
        cooldown_ticks: ticks(b.cooldown_time),
        distance: f64::from(b.mingle_distance),
    })?;
    insert_infallible(
        builder,
        |b: body::BehaviorMoveTowardsDwellingRestriction| DwellingRestrictionGoal {
            base: base(b.priority, b.speed_multiplier),
            controls: controls(&b.control_flags, GoalControls::MOVE),
        },
    )
}

/// `None` for a body without a table: the groups that take the component away
/// give it none.
fn compile_trades(b: &body::EconomyTradeTable) -> Result<Option<EconomyTradeConfig>, VillageError> {
    let Some(path) = &b.table else {
        return Ok(None);
    };
    for (set, feature) in [
        (b.use_legacy_price_formula, "use_legacy_price_formula"),
        (b.convert_trades_economy, "convert_trades_economy"),
        (!b.new_screen, "without new_screen"),
        (!b.show_trade_screen, "without show_trade_screen"),
    ] {
        if set {
            return Err(VillageError::Trade(feature));
        }
    }
    let table =
        unastar_data::trades::get(path).ok_or_else(|| VillageError::UnknownTable(path.clone()))?;
    Ok(Some(EconomyTradeConfig {
        path: Arc::from(path.as_str()),
        table,
        display_name: Arc::from(b.display_name.as_str()),
        cured_discount: b.cured_discount.pair(),
        max_cured_discount: b.max_cured_discount.pair(),
        persist_trades: b.persist_trades,
    }))
}

fn compile_scheduler(b: &body::Scheduler) -> Result<SchedulerConfig, VillageError> {
    let events = b
        .scheduled_events
        .iter()
        .filter_map(|trigger| {
            let event = match arrival(trigger) {
                Ok(event) => event?,
                Err(error) => return Some(Err(error)),
            };
            let filter = trigger.filters.as_ref().map(filter).transpose();
            Some(filter.map(|filter| (filter, event)).map_err(Into::into))
        })
        .collect::<Result<Vec<_>, VillageError>>()?;
    let (least, most) = (ticks(b.min_delay_secs), ticks(b.max_delay_secs));
    Ok(SchedulerConfig {
        events: events.into(),
        delay_ticks: (least, most.max(least)),
    })
}
