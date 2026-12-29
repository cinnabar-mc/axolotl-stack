//! Player attributes on the wire (`UpdateAttributesPacket`).
//!
//! The ranges are the ones BDS 1.26.51 sends at join (capture
//! `20261025T172246Z/member/join/00046-UpdateAttributesPacket`): hunger
//! 0..20 default 20, saturation 0..20 default 5, exhaustion 0..20 default 0,
//! absorption 0..16 default 0, health 0..max default max, movement 0..f32
//! max default 0.1. After join only the attributes whose value changed are
//! sent, one packet per player per tick, from [`sync_player_attributes`], to
//! the player and the players that see it (BDS 1.26.51 sends a player's
//! health, exhaustion and movement to its viewers too; movement capture).
//! A sprinting player's movement is 0.13 with BDS's sprint modifier. Experience
//! is sent by the experience code itself (`entity::xp_orb`).
//! The modifiers effects put on health and movement
//! (`entity::effects::EffectModifiers`) go with them, as BDS 1.26.51 sends
//! them: health boost raises the maximum with a `HealthBoost` modifier while
//! the defaults stay 20, speed and slowness modify the 0.1 movement (one
//! entry per modifier added or removed). `/speed`, which is ours, adds one of its own.

use std::cmp::Reverse;

use bevy_ecs::prelude::*;
use jolyne::valentine::UpdateAttributesPacket;
use jolyne::valentine::types::{ActorRuntimeId, AttributeData};

use crate::command::exec::speed::PlayerSpeed;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    ActorViewers, Experience, Health, Hunger, Player, PlayerInput, PlayerSession, PlayerState,
    RuntimeEntityId,
};
use crate::entity::definition::attributes::WireModifier;
use crate::entity::effects::EffectModifiers;
use crate::entity::mob::environment::exposure::Freezing;
use crate::entity::player_life::authority::PlayerMotion;
use crate::network::outbound::SharedPacket;
use crate::server::game::packet_apply::PlayerPackets;

/// Maximum food level.
pub const MAX_FOOD: f32 = 20.0;
/// Maximum saturation (and the attribute range BDS sends).
pub const MAX_SATURATION: f32 = 20.0;
/// Default saturation of a new player.
pub const DEFAULT_SATURATION: f32 = 5.0;
/// Upper end of the exhaustion attribute.
pub const MAX_EXHAUSTION: f32 = 20.0;
/// Upper end of the absorption attribute.
pub const MAX_ABSORPTION: f32 = 16.0;
/// `minecraft:movement` of a player that is not sprinting (BDS 1.26.51 join).
pub const WALK_SPEED: f32 = 0.1;
/// The sprint modifier BDS lists on a sprinting player's movement:
/// +30 % of the total (operation and operand 2), not saved.
const SPRINT_MODIFIER: WireModifier = WireModifier {
    id: "d208fc00-42aa-4aad-9276-d5446530de43",
    name: "Sprinting speed boost",
    amount: 0.3,
    operation: 2,
    operand: 2,
    serializable: false,
};

/// The modifier soul speed `level` puts on the movement of a player on soul ground:
/// an addition, under the sprint's name (BDS 1.26.51, `movement-gear-attributes`).
fn soul_modifier(level: u8) -> Option<WireModifier> {
    (level > 0).then(|| WireModifier {
        id: "87f46a96-686f-4796-b035-22e16ee9e038",
        name: "Sprinting speed boost",
        amount: unastar_rules::movement::soul_speed(level),
        operation: 0,
        operand: 2,
        serializable: false,
    })
}

fn attr(name: &str, current: f32, max: f32, default: f32) -> AttributeData {
    AttributeData {
        min_value: 0.0,
        max_value: max,
        current_value: current,
        default_min_value: 0.0,
        default_max_value: max,
        default_value: default,
        name: name.into(),
        modifiers: vec![],
    }
}

pub fn health(health: &Health) -> AttributeData {
    attr("minecraft:health", health.current, health.max, health.max)
}

/// Health under effect modifiers: health boost raises the maximum; the
/// defaults stay the unboosted maximum.
pub fn boosted_health(health: &Health, effects: &EffectModifiers) -> AttributeData {
    let base = health.max - effects.health_boost;
    AttributeData {
        default_max_value: base,
        default_value: base,
        modifiers: wire_modifiers(&effects.health_modifiers()),
        ..attr("minecraft:health", health.current, health.max, base)
    }
}

/// The modifiers on a player's movement: soul speed's of level `soul` on soul
/// ground, speed and slowness (effect id order), then, sprinting, BDS's sprint
/// modifier. [INFERENCE] the sprint modifier's place after the effects' is not
/// measured.
fn movement_modifiers(effects: &EffectModifiers, soul: u8, sprinting: bool) -> Vec<WireModifier> {
    let sprint = sprinting.then_some(SPRINT_MODIFIER);
    soul_modifier(soul)
        .into_iter()
        .chain(effects.movement.iter().cloned())
        .chain(sprint)
        .collect()
}

/// `minecraft:movement` of a player: 0.1 under its movement modifiers (BDS
/// 1.26.51: 0.13 sprinting, 0.1 walking, 0.1615 on soul ground in soul speed III).
pub fn movement(effects: &EffectModifiers, soul: u8, sprinting: bool) -> AttributeData {
    let modifiers = movement_modifiers(effects, soul, sprinting);
    let current = EffectModifiers {
        movement: modifiers.clone(),
        health_boost: 0.0,
    }
    .movement(WALK_SPEED);
    AttributeData {
        modifiers: wire_modifiers(&modifiers),
        ..attr("minecraft:movement", current, f32::MAX, WALK_SPEED)
    }
}

fn wire_modifiers(modifiers: &[WireModifier]) -> Vec<jolyne::valentine::types::AttributeModifier> {
    modifiers.iter().map(WireModifier::to_wire).collect()
}

pub fn absorption(amount: f32) -> AttributeData {
    attr("minecraft:absorption", amount, MAX_ABSORPTION, 0.0)
}

pub fn food(hunger: &Hunger) -> AttributeData {
    attr(
        "minecraft:player.hunger",
        hunger.food_level as f32,
        MAX_FOOD,
        MAX_FOOD,
    )
}

pub fn saturation(hunger: &Hunger) -> AttributeData {
    attr(
        "minecraft:player.saturation",
        hunger.saturation,
        MAX_SATURATION,
        DEFAULT_SATURATION,
    )
}

pub fn exhaustion(hunger: &Hunger) -> AttributeData {
    attr(
        "minecraft:player.exhaustion",
        hunger.exhaustion,
        MAX_EXHAUSTION,
        0.0,
    )
}

/// Everything BDS 1.26.51 tells a player of its own attributes when it resends
/// them, in its order (`protocol/book-held`, the use of a book). The six at the
/// default values are what no effect or item here changes.
pub fn every_attribute(world: &World, player: Entity) -> Vec<AttributeData> {
    let health = world.get::<Health>(player).cloned().unwrap_or_default();
    let hunger = world.get::<Hunger>(player).cloned().unwrap_or_default();
    let xp = world.get::<Experience>(player).cloned().unwrap_or_default();
    let effects = world
        .get::<EffectModifiers>(player)
        .cloned()
        .unwrap_or_default()
        .with_cold(world.get::<Freezing>(player).copied())
        .with_speed(world.get::<PlayerSpeed>(player));
    let sprinting = world
        .get::<PlayerState>(player)
        .is_some_and(|state| state.sprinting);
    let soul = world
        .get::<PlayerMotion>(player)
        .map_or(0, |motion| motion.body.soul);
    let absorbs = world.get::<Absorption>(player).map_or(0.0, |a| a.0);
    let [level, progress] = crate::entity::xp_orb::experience_attributes(&xp);
    let luck = AttributeData {
        min_value: -1024.0,
        default_min_value: -1024.0,
        ..attr("minecraft:luck", 0.0, 1024.0, 0.0)
    };
    vec![
        food(&hunger),
        saturation(&hunger),
        exhaustion(&hunger),
        level,
        progress,
        boosted_health(&health, &effects),
        movement(&effects, soul, sprinting),
        attr("minecraft:underwater_movement", 0.02, f32::MAX, 0.02),
        attr("minecraft:lava_movement", 0.02, f32::MAX, 0.02),
        absorption(absorbs),
        luck,
        attr("minecraft:friction_modifier", 1.0, 256.0, 1.0),
        attr("minecraft:bounciness", 0.0, 1.0, 0.0),
        attr("minecraft:air_drag_modifier", 1.0, 256.0, 1.0),
    ]
}

/// Extra health from the absorption effect, drained before health.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq)]
pub struct Absorption(pub f32);

/// The attribute values a player's client last received.
#[derive(Component, Debug, Clone, Default, PartialEq)]
pub struct SentAttributes {
    health: Option<(f32, f32)>,
    absorption: Option<f32>,
    food: Option<i32>,
    saturation: Option<f32>,
    exhaustion: Option<f32>,
    /// The effect modifiers last sent (none at join).
    modifiers: EffectModifiers,
    /// The movement attribute: sprinting or not, and the level of soul speed in it.
    movement: Option<bool>,
    soul: u8,
    /// The input whose walk over soul ground was last looked at.
    walked: i64,
    /// Whether it swam, and the server tick in which it last stopped.
    swam: bool,
    swim_ended: Option<u64>,
}

impl SentAttributes {
    /// The state after join sent `health`, `hunger`, `absorption` and the
    /// walking movement speed.
    pub fn sent(health: &Health, hunger: &Hunger, absorption: f32) -> Self {
        Self {
            health: Some((health.current, health.max)),
            absorption: Some(absorption),
            food: Some(hunger.food_level),
            saturation: Some(hunger.saturation),
            exhaustion: Some(hunger.exhaustion),
            modifiers: EffectModifiers::default(),
            movement: Some(false),
            ..Self::default()
        }
    }

    /// After a respawn: the respawn sequence already sent `hunger`, and the
    /// restored health is always sent again (even when it equals the last
    /// value sent, as it does when death and respawn fall in one tick).
    pub fn respawned(&mut self, hunger: &Hunger) {
        self.food = Some(hunger.food_level);
        self.saturation = Some(hunger.saturation);
        self.exhaustion = Some(hunger.exhaustion);
        self.health = None;
    }

    /// The client lost its movement: it is sent again.
    pub fn forget_movement(&mut self) {
        self.movement = None;
    }

    /// Notes whether the player swims in the server tick `now`; the attributes are
    /// looked at twice in a tick. Returns whether a swim ended in the tick before:
    /// a sprint that ends now has its movement twice in BDS 1.26.51's update
    /// (`swim` and `swim_exhaustion` of the movement capture).
    fn swims(&mut self, swimming: bool, now: u64) -> bool {
        if self.swam && !swimming {
            self.swim_ended = Some(now);
        }
        self.swam = swimming;
        self.swim_ended.is_some_and(|ended| ended + 1 == now)
    }

    /// The attributes that differ from what was sent, in BDS's order
    /// (movement first); records them as sent.
    pub fn diff(
        &mut self,
        health: &Health,
        hunger: &Hunger,
        absorb: f32,
        effects: &EffectModifiers,
        (soul, renewed): (u8, bool),
        sprinting: bool,
    ) -> Vec<AttributeData> {
        let mut out = Vec::new();
        // Every input that moves over soul ground takes the modifier off and puts it
        // on again, and BDS sends a row for either.
        let renewed = renewed && soul > 0 && soul == self.soul;
        if self.movement != Some(sprinting)
            || self.modifiers.movement != effects.movement
            || self.soul != soul
            || renewed
        {
            let entries = crate::entity::effects::modifier_changes(
                &movement_modifiers(&self.modifiers, self.soul, self.movement == Some(true)),
                &movement_modifiers(effects, soul, sprinting),
            ) + 2 * usize::from(renewed);
            for _ in 0..entries.max(1) {
                out.push(movement(effects, soul, sprinting));
            }
            self.movement = Some(sprinting);
            self.soul = soul;
        }
        if self.health != Some((health.current, health.max))
            || self.modifiers.health_boost != effects.health_boost
        {
            self.health = Some((health.current, health.max));
            out.push(boosted_health(health, effects));
        }
        self.modifiers = effects.clone();
        if self.absorption != Some(absorb) {
            self.absorption = Some(absorb);
            out.push(absorption(absorb));
        }
        if self.food != Some(hunger.food_level) {
            self.food = Some(hunger.food_level);
            out.push(food(hunger));
        }
        if self.saturation != Some(hunger.saturation) {
            self.saturation = Some(hunger.saturation);
            out.push(saturation(hunger));
        }
        if self.exhaustion != Some(hunger.exhaustion) {
            self.exhaustion = Some(hunger.exhaustion);
            out.push(exhaustion(hunger));
        }
        out
    }
}

/// System: send each player and the players that see it (its
/// `ActorViewers`, as `player_life::player_viewers`) the attributes that
/// changed since the last send. The packet carries the player's last input
/// tick, so the client applies it in order with its own prediction.
#[allow(clippy::type_complexity)]
pub fn sync_player_attributes(
    mut players: Query<(
        Entity,
        Option<&PlayerPackets>,
        &RuntimeEntityId,
        &PlayerSession,
        &PlayerInput,
        &Health,
        &Hunger,
        Option<&Absorption>,
        (
            Option<&EffectModifiers>,
            Option<&Freezing>,
            Option<&PlayerMotion>,
            Option<&PlayerSpeed>,
        ),
        Option<&PlayerState>,
        Option<&ActorViewers>,
        &mut SentAttributes,
    )>,
    others: Query<&PlayerSession, With<Player>>,
    ticks: Res<TickCounter>,
    mut order: Local<Vec<(Option<Reverse<u64>>, Entity)>>,
) {
    let none = EffectModifiers::default();
    // The latest joiner's first, as everything the players did (BDS 1.26.51: in 39 of 40
    // races in which two hit each other).
    order.clear();
    order.extend(
        players
            .iter()
            .map(|(player, packets, ..)| (packets.map(PlayerPackets::turn), player)),
    );
    order.sort_unstable();
    for &(_, player) in order.iter() {
        let Ok((
            _,
            _,
            runtime_id,
            session,
            input,
            health,
            hunger,
            absorb,
            (effects, cold, motion, speed),
            state,
            shown_to,
            mut sent,
        )) = players.get_mut(player)
        else {
            continue;
        };
        let effects = effects.unwrap_or(&none);
        let altered = (cold.is_some() || speed.is_some())
            .then(|| effects.clone().with_cold(cold.copied()).with_speed(speed));
        let sprinting = state.is_some_and(|state| state.sprinting);
        // Once for each input, not again in a tick without one.
        let walks = std::mem::replace(&mut sent.walked, input.tick) != input.tick;
        let soul = motion.map_or((0, false), |motion| {
            (motion.body.soul, walks && motion.body.soul_renewed)
        });
        let stopped = sent.movement == Some(true) && !sprinting;
        let after_swim = sent.swims(state.is_some_and(|state| state.swimming), ticks.current);
        let mut changed = sent.diff(
            health,
            hunger,
            absorb.map_or(0.0, |a| a.0),
            altered.as_ref().unwrap_or(effects),
            soul,
            sprinting,
        );
        if changed.is_empty() {
            continue;
        }
        if stopped && after_swim {
            // The movement comes first.
            changed.insert(0, changed[0].clone());
        }
        let packet = SharedPacket::new(UpdateAttributesPacket {
            target_runtime_id: ActorRuntimeId {
                actor_runtime_id: runtime_id.0 as u64,
            },
            attribute_list: changed,
            tick: input.wire_tick(),
        });
        let _ = session.share(&packet);
        for viewer in shown_to.into_iter().flat_map(|viewers| &viewers.viewers) {
            if let Ok(session) = others.get(*viewer) {
                let _ = session.share(&packet);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_match_the_bds_join_capture() {
        let hunger = Hunger::default();
        let s = saturation(&hunger);
        assert_eq!((s.max_value, s.default_value), (20.0, 5.0));
        let e = exhaustion(&hunger);
        assert_eq!(
            (e.max_value, e.default_max_value, e.default_value),
            (20.0, 20.0, 0.0)
        );
        let a = absorption(0.0);
        assert_eq!((a.max_value, a.default_value), (16.0, 0.0));
        let f = food(&hunger);
        assert_eq!(
            (f.current_value, f.max_value, f.default_value),
            (20.0, 20.0, 20.0)
        );
    }

    /// Neither soul speed in the attribute, nor soul ground walked over.
    const NO_SOUL: (u8, bool) = (0, false);

    /// Soul speed's modifier comes first, adds before the others multiply, and has a
    /// row for being put on and one for being taken off: two for each input that
    /// goes on over soul ground (BDS 1.26.51, `ss_soil_walk_3`,
    /// `ss_soil_sprint_3` and `ss_soil_onto_stone_3`).
    #[test]
    fn soul_speed_is_listed_as_bds_sends_it() {
        let (health, hunger) = (Health::new(20.0), Hunger::default());
        let mut sent = SentAttributes::sent(&health, &hunger, 0.0);
        let none = EffectModifiers::default();
        let mut rows = |soul, sprinting| -> Vec<(f32, Vec<(f32, i32)>)> {
            sent.diff(&health, &hunger, 0.0, &none, soul, sprinting)
                .into_iter()
                .map(|row| {
                    let modifiers = row.modifiers.iter().map(|m| (m.amount, m.operation));
                    (row.current_value, modifiers.collect())
                })
                .collect()
        };
        let (soul, sprint) = ((0.061_499_998, 0), (0.3, 2));
        assert_eq!(rows((3, true), false), [(0.1615, vec![soul])]);
        assert_eq!(
            rows((3, true), false),
            [(0.1615, vec![soul]), (0.1615, vec![soul])]
        );
        // In the air, or standing.
        assert!(rows((3, false), false).is_empty());
        assert_eq!(
            rows((3, false), true),
            [(0.209_95, vec![soul, sprint])],
            "the sprint alone"
        );
        assert_eq!(rows((3, false), false), [(0.1615, vec![soul])]);
        assert_eq!(rows((0, false), false), [(0.1, Vec::new())]);
    }

    #[test]
    fn diff_sends_only_changed_attributes_once() {
        let health = Health::new(20.0);
        let mut hunger = Hunger::default();
        let mut sent = SentAttributes::sent(&health, &hunger, 0.0);
        let none = EffectModifiers::default();
        assert!(
            sent.diff(&health, &hunger, 0.0, &none, NO_SOUL, false)
                .is_empty()
        );
        hunger.food_level = 17;
        hunger.exhaustion = 0.5;
        let names: Vec<_> = sent
            .diff(&health, &hunger, 0.0, &none, NO_SOUL, false)
            .into_iter()
            .map(|a| a.name.to_string())
            .collect();
        assert_eq!(
            names,
            ["minecraft:player.hunger", "minecraft:player.exhaustion"]
        );
        assert!(
            sent.diff(&health, &hunger, 0.0, &none, NO_SOUL, false)
                .is_empty()
        );
    }

    /// The server's copy of a player walks as fast as the attribute its client is told,
    /// also under a slowness that leaves no speed.
    #[test]
    fn the_copy_walks_at_the_attribute() {
        use crate::entity::effects::{
            MOVEMENT_SLOWDOWN_MODIFIER, MOVEMENT_SPEED_MODIFIER, SLOWNESS_PER_LEVEL,
            SPEED_PER_LEVEL,
        };
        let modifier = |(name, id): (&'static str, &'static str), amount| WireModifier {
            id,
            name,
            amount,
            operation: 2,
            operand: 2,
            serializable: false,
        };
        for speed in [0u8, 1, 2, 5] {
            for slowness in [0u8, 1, 2, 6, 7, 8, 100, u8::MAX] {
                let effects = EffectModifiers {
                    movement: vec![
                        modifier(MOVEMENT_SPEED_MODIFIER, SPEED_PER_LEVEL * f32::from(speed)),
                        modifier(
                            MOVEMENT_SLOWDOWN_MODIFIER,
                            SLOWNESS_PER_LEVEL * f32::from(slowness),
                        ),
                    ],
                    health_boost: 0.0,
                };
                let told = movement(&effects, 0, false).current_value;
                let walks = unastar_rules::movement::walk_speed(0, 0.0, speed, slowness);
                assert!(
                    (told - walks).abs() < 1.0e-6 && walks >= 0.0,
                    "speed {speed}, slowness {slowness}: told {told}, walks {walks}"
                );
            }
        }
    }

    #[test]
    fn effect_modifiers_are_listed_as_bds_sends_them() {
        use crate::entity::effects::{
            MOVEMENT_SLOWDOWN_MODIFIER, MOVEMENT_SPEED_MODIFIER, SLOWNESS_PER_LEVEL,
            SPEED_PER_LEVEL,
        };
        let modifier = |(name, id): (&'static str, &'static str), amount| WireModifier {
            id,
            name,
            amount,
            operation: 2,
            operand: 2,
            serializable: false,
        };
        // BDS 1.26.51 (movement differential, slowness_sprint): 0.091,
        // MovementSlowdown -0.3 then the sprint's 0.3.
        let slowness = EffectModifiers {
            movement: vec![modifier(
                MOVEMENT_SLOWDOWN_MODIFIER,
                SLOWNESS_PER_LEVEL * 2.0,
            )],
            health_boost: 0.0,
        };
        let slowed = movement(&slowness, 0, true);
        assert_eq!(slowed.current_value, 0.091);
        let names: Vec<_> = slowed
            .modifiers
            .iter()
            .map(|m| (&*m.name, m.amount))
            .collect();
        assert_eq!(
            names,
            [("MovementSlowdown", -0.3), ("Sprinting speed boost", 0.3)]
        );
        // Speed II walking: 0.14.
        let speed = EffectModifiers {
            movement: vec![modifier(MOVEMENT_SPEED_MODIFIER, SPEED_PER_LEVEL * 2.0)],
            health_boost: 0.0,
        };
        let fast = movement(&speed, 0, false);
        assert_eq!(fast.current_value, 0.14);
        assert_eq!(fast.modifiers[0].id, MOVEMENT_SPEED_MODIFIER.1);
        assert!(
            movement(&EffectModifiers::default(), 0, false)
                .modifiers
                .is_empty()
        );
    }
}
