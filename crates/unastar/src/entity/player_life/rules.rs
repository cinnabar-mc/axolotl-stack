//! The player's behaviour-pack facts the life systems use, compiled once from
//! the `minecraft:player` definition, vanilla or of a pack ([`of_pack`]): its collision box, its
//! `minecraft:hurt_on_condition` rows (lava), its `minecraft:breathable` air
//! supply, its `minecraft:attack` and `minecraft:insomnia`, its
//! `minecraft:experience_reward` death payout and the shoulders its
//! `minecraft:rideable` lets parrots sit on.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::{ComponentBody, body, decode};
use unastar_data::actor_definitions::ActorDefinition;
use unastar_data::actor_identifiers::ActorType;
use unastar_rules::filter::{BuiltinTest, Filter, Subject};
use unastar_rules::molang::{BuiltinQuery, Expr};

use crate::entity::mob::components::hurt_on_condition::{
    self, HurtCondition, HurtOnConditionError,
};
use crate::entity::mob::components::loot::{self, RewardError};
use crate::entity::mob::components::riding::{self, RideableConfig, RidingError};
use crate::server::game::hunger::ExhaustionValues;
use crate::world::rules::WorldTime;

/// Why the player definition cannot drive the life systems.
#[derive(Debug, Error)]
pub enum PlayerRulesError {
    #[error("the vanilla pack has no {0} definition")]
    MissingDefinition(&'static str),
    #[error("player definition lacks {0}")]
    MissingComponent(&'static str),
    #[error("player {component}: {message}")]
    Decode {
        component: &'static str,
        message: String,
    },
    #[error(transparent)]
    HurtOnCondition(#[from] HurtOnConditionError),
    #[error(transparent)]
    Reward(#[from] RewardError),
    #[error(transparent)]
    Riding(#[from] RidingError),
    #[error("player filter test {test} on {subject} is not implemented")]
    UnsupportedFilterTest { test: String, subject: &'static str },
    #[error("player experience reward uses unsupported query.{0}")]
    UnsupportedQuery(Arc<str>),
    #[error("player minecraft:breathable: {0}")]
    UnsupportedBreathable(&'static str),
    #[error(
        "player minecraft:attack: damage is not a number from 0 to {}",
        MOST_DAMAGE
    )]
    UnsupportedAttack,
    #[error("player minecraft:health is not a number from 1 to {}", MOST_HEALTH)]
    UnsupportedHealth,
    #[error("player minecraft:loot names no table")]
    UnsupportedLoot,
}

/// Compiled player facts (a resource inserted by `player_life::install`).
#[derive(Resource, Debug, Clone)]
pub struct PlayerRules {
    /// The health of a player without effects.
    pub health: f32,
    /// What a dead player leaves beside what it carried; `None` in vanilla.
    pub loot: Option<Arc<str>>,
    /// Collision box width and height in blocks.
    pub width: f64,
    pub height: f64,
    /// `minecraft:hurt_on_condition` rows, checked every tick.
    pub hurt_conditions: Arc<[HurtCondition]>,
    /// `minecraft:breathable`: the air supply (`breath`).
    pub breath: BreathRules,
    /// `minecraft:experience_reward` `on_death`: the experience a dying
    /// player drops.
    pub experience_on_death: Option<Arc<Expr>>,
    /// `minecraft:attack`: what a bare hand deals.
    pub attack: f32,
    /// `minecraft:insomnia`: the ticks awake from which phantoms come; `None`
    /// without the component.
    pub insomnia: Option<u32>,
    /// `minecraft:rideable`, which every player carries as a component.
    pub shoulders: RideableConfig,
}

/// The player's air supply in ticks, from its `minecraft:breathable`. The
/// vanilla values reproduce the BDS 1.26.51 breath capture
/// (`testdata/bds-1.26.51-breath.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BreathRules {
    /// The full supply: `total_supply` seconds (15, so 300 ticks).
    pub max_air: i16,
    /// Air regained per tick while breathing: the full supply over
    /// `inhale_time` seconds (3.75, so 4 a tick).
    pub inhale_per_tick: i16,
    /// Out of air, the supply keeps falling below zero; when it would reach
    /// `suffocate_time` seconds (−1, so −20 ticks) a drowning hit lands and
    /// it is 0 again.
    pub drown_at: i16,
}

impl BreathRules {
    fn compile(breathable: &body::Breathable) -> Result<Self, PlayerRulesError> {
        let unsupported = PlayerRulesError::UnsupportedBreathable;
        // Only holding breath under water is implemented: the player must
        // breathe air and lava but not water, with no listed blocks. Solids
        // never stop a player's breath: BDS makes it crawl instead.
        if !breathable.breathes_air || !breathable.breathes_lava || breathable.breathes_water {
            return Err(unsupported(
                "only an air breather that drowns in water is implemented",
            ));
        }
        if breathable.breathe_blocks.is_some() || breathable.non_breathe_blocks.is_some() {
            return Err(unsupported(
                "breathe_blocks and non_breathe_blocks are not implemented",
            ));
        }
        let ticks = |seconds: f32| -> Result<i16, PlayerRulesError> {
            let ticks = seconds * 20.0;
            if ticks.fract() != 0.0 || ticks.abs() > f32::from(i16::MAX) {
                return Err(unsupported("times must be whole ticks"));
            }
            Ok(ticks as i16)
        };
        let max_air = ticks(breathable.total_supply as f32)?;
        let inhale_ticks = ticks(breathable.inhale_time)?;
        let drown_at = ticks(breathable.suffocate_time as f32)?;
        if max_air <= 0 || inhale_ticks <= 0 || max_air % inhale_ticks != 0 {
            return Err(unsupported(
                "inhale_time must refill total_supply by whole ticks",
            ));
        }
        if drown_at >= 0 {
            return Err(unsupported("suffocate_time must be negative"));
        }
        Ok(Self {
            max_air,
            inhale_per_tick: max_air / inhale_ticks,
            drown_at,
        })
    }
}

const ATTACK: &str = "minecraft:attack";
const HEALTH: &str = "minecraft:health";
const LOOT: &str = "minecraft:loot";
const INSOMNIA: &str = "minecraft:insomnia";
/// A player's health in vanilla, whose definition does not name it.
pub const HEALTH_OF_VANILLA: f32 = 20.0;
/// The most a player has (ours).
const MOST_HEALTH: f64 = 1024.0;
/// The most a bare hand deals (ours), as an item's `minecraft:damage`.
const MOST_DAMAGE: f64 = 32_767.0;

/// The components of a player definition this server follows.
const FOLLOWED: [&str; 9] = [
    ATTACK,
    "minecraft:breathable",
    "minecraft:exhaustion_values",
    "minecraft:experience_reward",
    HEALTH,
    "minecraft:hurt_on_condition",
    INSOMNIA,
    LOOT,
    "minecraft:rideable",
];

/// The player definition of a pack as this server plays it: the vanilla one with
/// the pack's [`FOLLOWED`] components, and what else the pack changes, which has no
/// effect. An error when what is followed cannot be.
pub(crate) fn of_pack(pack: &ActorDefinition) -> Result<(ActorDefinition, Vec<String>), String> {
    let name = ActorType::Player.name();
    let vanilla = unastar_data::actor_definitions::get(name)
        .ok_or(PlayerRulesError::MissingDefinition(name))
        .map_err(|error| error.to_string())?;
    let mut played = ActorDefinition::clone(vanilla);
    for name in FOLLOWED {
        match pack.components.get(name) {
            Some(body) => played.components.insert(name.to_owned(), body.clone()),
            None => played.components.remove(name),
        };
    }
    PlayerRules::compile(&played).map_err(|error| error.to_string())?;
    ExhaustionValues::of(&played)?;
    let names = pack.components.keys().chain(vanilla.components.keys());
    let mut ignored: Vec<String> = names
        .filter(|name| pack.components.get(*name) != played.components.get(*name))
        .cloned()
        .collect();
    ignored.sort_unstable();
    ignored.dedup();
    if pack.component_groups != vanilla.component_groups {
        ignored.push("component_groups".into());
    }
    if pack.events != vanilla.events {
        ignored.push("events".into());
    }
    if pack.description.properties != vanilla.description.properties {
        ignored.push("properties".into());
    }
    Ok((played, ignored))
}

impl PlayerRules {
    /// What a player's bare hand deals in `world`.
    pub fn hand(world: &World) -> f32 {
        world.get_resource::<Self>().map_or_else(
            || unastar_data::melee::attack_damage(None),
            |rules| rules.attack,
        )
    }

    /// Compile the vanilla player definition.
    pub fn vanilla() -> Result<Self, PlayerRulesError> {
        let name = ActorType::Player.name();
        let definition = unastar_data::actor_definitions::get(name)
            .ok_or(PlayerRulesError::MissingDefinition(name))?;
        Self::compile(definition)
    }

    pub fn compile(definition: &ActorDefinition) -> Result<Self, PlayerRulesError> {
        let collision: body::CollisionBox = component(definition)?;
        let hurt = hurt_on_condition::compile(component(definition)?)?;
        for condition in hurt.conditions.iter() {
            check_filter(&condition.filter)?;
        }
        let breath = BreathRules::compile(&component(definition)?)?;
        let reward = loot::compile_experience_reward(component(definition)?)?;
        if let Some(expr) = &reward.on_death {
            check_queries(expr)?;
        }
        let attack = definition
            .components
            .get(ATTACK)
            .ok_or(PlayerRulesError::MissingComponent(ATTACK))?;
        let attack = attack.get("damage").and_then(|damage| damage.as_f64());
        let attack = attack.filter(|damage| (0.0..=MOST_DAMAGE).contains(damage));
        // The most it says is what the player has when it is whole.
        let health = definition.components.get(HEALTH).map(|health| {
            let number = |name: &str| health.get(name).and_then(|number| number.as_f64());
            number("max")
                .or_else(|| number("value"))
                .filter(|health| (1.0..=MOST_HEALTH).contains(health))
                .ok_or(PlayerRulesError::UnsupportedHealth)
        });
        let loot = definition.components.get(LOOT).map(|loot| {
            let table = loot.get("table").and_then(|table| table.as_str());
            table.ok_or(PlayerRulesError::UnsupportedLoot)
        });
        let loot = loot.transpose()?.map(|table| {
            let table = table.strip_prefix("loot_tables/").unwrap_or(table);
            table.trim_end_matches(".json")
        });
        let insomnia = definition.components.contains_key(INSOMNIA);
        let insomnia = insomnia
            .then(|| component::<body::Insomnia>(definition))
            .transpose()?
            .map(|insomnia| {
                let days = insomnia.days_until_insomnia.max(0.0);
                (days * WorldTime::DAY_TICKS as f32) as u32
            });
        Ok(Self {
            attack: attack.ok_or(PlayerRulesError::UnsupportedAttack)? as f32,
            health: health
                .transpose()?
                .map_or(HEALTH_OF_VANILLA, |health| health as f32),
            loot: loot.filter(|table| *table != "empty").map(Arc::from),
            insomnia,
            width: f64::from(collision.width.max(0.0)),
            height: f64::from(collision.height.max(0.0)),
            hurt_conditions: hurt.conditions,
            breath,
            experience_on_death: reward.on_death,
            shoulders: riding::compile_rideable(component(definition)?)?,
        })
    }
}

fn component<B: ComponentBody>(definition: &ActorDefinition) -> Result<B, PlayerRulesError> {
    let name = B::COMPONENT.name();
    let body = definition
        .components
        .get(name)
        .ok_or(PlayerRulesError::MissingComponent(name))?;
    decode::<B>(body).map_err(|message| PlayerRulesError::Decode {
        component: name,
        message,
    })
}

/// Filter tests the player facts answer (see `environment::PlayerFacts`).
fn check_filter(filter: &Filter) -> Result<(), PlayerRulesError> {
    let mut failure = None;
    filter.for_each_test(&mut |test| {
        let supported = matches!(
            (test.builtin(), test.subject),
            (
                Some(BuiltinTest::InLava | BuiltinTest::InWater),
                Subject::Self_
            )
        );
        if !supported && failure.is_none() {
            failure = Some(PlayerRulesError::UnsupportedFilterTest {
                test: test.name.clone(),
                subject: test.subject.name(),
            });
        }
    });
    failure.map_or(Ok(()), Err)
}

/// Molang queries the player experience context answers
/// (`death::PlayerMolang`).
fn check_queries(expr: &Expr) -> Result<(), PlayerRulesError> {
    let mut failure = None;
    expr.walk(&mut |node| {
        if let Expr::Query(query, _) = node
            && query.id.and_then(BuiltinQuery::from_id) != Some(BuiltinQuery::PlayerLevel)
            && failure.is_none()
        {
            failure = Some(PlayerRulesError::UnsupportedQuery(query.name.clone()));
        }
    });
    failure.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vanilla_player_definition_compiles() {
        let rules = PlayerRules::vanilla().expect("vanilla player rules");
        assert_eq!(
            (rules.width, rules.height),
            (0.6_f32 as f64, 1.8_f32 as f64)
        );
        assert_eq!(rules.hurt_conditions.len(), 1);
        assert_eq!(rules.hurt_conditions[0].damage_per_tick, 4);
        assert_eq!(
            rules.breath,
            BreathRules {
                max_air: 300,
                inhale_per_tick: 4,
                drown_at: -20,
            }
        );
        assert!(rules.experience_on_death.is_some());
        assert_eq!(rules.attack, unastar_data::melee::attack_damage(None));
        assert_eq!(rules.insomnia, Some(72_000));
        assert_eq!((rules.health, &rules.loot), (HEALTH_OF_VANILLA, &None));
        // One parrot sits on the left shoulder, a second on the right one.
        let shoulders = &rules.shoulders;
        assert_eq!((shoulders.seat_count, shoulders.pulls_in), (2, true));
        let side = |index, riders| shoulders.seat(index, riders).unwrap().position.x;
        assert!(side(0, 1) > 0.0 && side(0, 2) > 0.0 && side(1, 2) < 0.0);
        // The air written outside the compiled rules (actor data, saved
        // player records) is the definition's.
        assert_eq!(
            crate::entity::player_life::actor_data::FULL_AIR,
            rules.breath.max_air
        );
        assert_eq!(crate::storage::default_air(), rules.breath.max_air);
        assert_eq!(crate::storage::LOWEST_AIR, rules.breath.drown_at + 1);
    }

    /// What the server says and does of a player outside these rules, held
    /// against the definition: its bare hand, its speed, its name and its actor
    /// flags.
    #[test]
    fn what_the_server_says_of_a_player_is_the_definitions() {
        use crate::entity::player_life::actor_data;
        use jolyne::valentine::actor_flags;

        let definition = unastar_data::actor_definitions::get(ActorType::Player.name()).unwrap();
        let field = |component: &str, field: &str| {
            let body = definition.components.get(component);
            body.unwrap_or_else(|| panic!("{component}"))[field].clone()
        };
        let number = |component, name| field(component, name).as_f64().unwrap() as f32;
        assert_eq!(
            unastar_data::melee::attack_damage(None),
            number("minecraft:attack", "damage")
        );
        assert_eq!(
            crate::server::game::attributes::WALK_SPEED,
            number("minecraft:movement", "value")
        );
        assert_eq!(
            field("minecraft:nameable", "always_show"),
            serde_json::json!(true)
        );
        assert_eq!(
            field("minecraft:nameable", "allow_name_tag_renaming"),
            serde_json::json!(false)
        );
        // One flag for each component without a rule of its own.
        let words = actor_data::first_flags();
        for (component, flag) in [
            ("minecraft:can_climb", actor_flags::CANCLIMB),
            (
                "minecraft:is_hidden_when_invisible",
                actor_flags::HIDDEN_WHEN_INVISIBLE,
            ),
            ("minecraft:physics", actor_flags::PUSH_TOWARDS_CLOSEST_SPACE),
            ("minecraft:physics", actor_flags::HAS_GRAVITY),
            ("minecraft:physics", actor_flags::HAS_COLLISION),
        ] {
            assert!(definition.components.contains_key(component), "{component}");
            let word = words[flag as usize / 64];
            assert_ne!(word & (1 << (flag % 64)), 0, "{component}: flag {flag}");
        }
    }
}
