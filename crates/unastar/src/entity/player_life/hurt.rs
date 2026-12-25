//! Hurting players: [`hurt_player`] and the rules it applies, in native
//! order.
//!
//! 1. A dead player, or one whose game mode is immune (creative and
//!    spectator; void and override damage still hurt them), takes nothing.
//!    Neither does a cause its game rule turns off (`fall_damage`,
//!    `fire_damage`, `drowning_damage`, `freeze_damage`; read every hit, so
//!    `/gamerule` acts at once: BDS 1.26.51 refuses `/damage` of each of
//!    those causes while its rule is off).
//! 2. Damage from a non-player attacker scales with the difficulty:
//!    peaceful none, easy `min(damage / 2 + 1, damage)`, normal as is, hard
//!    × 1.5 (provisional: Minecraft Wiki "Difficulty", which gives the
//!    zombie's 2.5 / 3 / 4.5). A hit scaled to nothing is ignored.
//! 3. Armour: the summed defence and toughness of the worn pieces reduce
//!    the damage of the causes armour stops, then the protection
//!    enchantments (`mob::combat::enchant_armour`, one rule with mobs);
//!    then Resistance (`entity::effects`, 20 % a level) for every cause.
//! 4. The hurt timer, shared with mobs (`mob::combat::HurtTimer`): for
//!    [`HURT_TICKS`] after a hit a new one only deals what exceeds the
//!    damage that started the timer, both after step 3, and nothing when it
//!    does not exceed it; a hit that exceeds it restarts the timer (override
//!    and self-destruct damage ignore the timer). A player's melee hit is
//!    counted at the tick its packet arrived in (BDS 1.26.51 PvP sweep).
//! 5. Effects (`entity::effects`): fire resistance ignores fire, fire tick,
//!    lava and magma (BDS 1.26.51 refuses `/damage` with them), checked
//!    first; absorption takes what it can of what step 4 leaves before
//!    health.
//!
//! A hit that leaves the player alive, a hit that exceeds the hurt window
//! included, knocks it back when the hit has a source position: half the
//! player's velocity kept, scaled by its armour's knockback resistance, one
//! `SetActorMotion` per push to the player and its viewers; then
//! `ActorEvent` hurt, its data the damage cause's ID, to the player and its
//! viewers. A killing hit sends neither: the death event is all the
//! clients see of it (BDS 1.26.51: the drowning death of
//! `testdata/bds-1.26.51-breath.json` and the slime kill of
//! `testdata/bds-1.26.51-player-data.json`). Before the push `SetLastHurtBy`
//! names the type of the attacker, if there is one; a player's melee hit sends
//! its particles last. A killing hit sends both too ([`super::pvp`]).
//! The health change reaches the client through
//! `server::game::attributes::sync_player_attributes`; at zero health the player dies
//! (`death`).
//!
//! [`HURT_TICKS`]: crate::entity::mob::constants::HURT_TICKS

use glam::{DVec2, DVec3};
use jolyne::valentine::types::{
    ActorRuntimeId, EnumsActorEvent, EnumsActorType, EnumsAnimatePacketPayloadAction, Vec3,
};
use jolyne::valentine::{
    ActorEventPacket, AnimatePacket, McpePacket, SetActorMotionPacket, SetLastHurtByPacket,
};
use rand::Rng;
use unastar_data::actor_components::body::ActorDamageCause;

use bevy_ecs::prelude::*;

use super::death::{self, DeathCause};
use super::{Dead, send_to_player_and_viewers};
use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{
    ArmourInventory, GameMode, Health, Player, PlayerInput, Position, RuntimeEntityId,
};
use crate::entity::mob::MobKind;
use crate::entity::mob::attributes::KnockbackResistance;
use crate::entity::mob::combat::{Hit, HurtTimer, enchant_armour, knockback_velocity};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::constants::{HURT_TICKS, LIVING_GRAVITY, LIVING_VERTICAL_DRAG};
use crate::entity::mob::state::LastHurt;
use crate::entity::wire_type::wire_type;
use crate::server::game::vibration::{GameEvent, by_actor};
use crate::world::rules::{Difficulty, GameRules};

/// Apply `hit` to `player`; returns the health actually removed (0 when the
/// hit was ignored, and when absorption took all of it).
pub fn hurt_player(world: &mut World, player: Entity, hit: &Hit) -> f32 {
    apply_player_hit(world, player, hit, PlayerHit::default()).health
}

/// What a hit did to a player.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Taken {
    /// The health removed.
    pub health: f32,
    /// The damage left after armour, protection, Resistance and the hurt
    /// window, before absorption took its share. Above 0 the hit hurt, also
    /// when absorption took all of it and no health went: what follows a hit
    /// that hurt goes by this.
    pub damage: f32,
}

/// [`hurt_player`] for a landing after falling `fall_distance` blocks (the
/// death message tells short falls from long ones).
pub(super) fn apply_hit(
    world: &mut World,
    player: Entity,
    hit: &Hit,
    fall_distance: Option<f64>,
) -> f32 {
    apply_player_hit(
        world,
        player,
        hit,
        PlayerHit {
            fall_distance,
            ..PlayerHit::default()
        },
    )
    .health
}

/// [`hurt_player`] for a player hurt by its own act (the TNT it lit): a hit
/// that is taken lifts it instead of knocking it back (BDS 1.26.51
/// `data/measured/explosions/tnt_lit.json`: (0, 0.4, 0)).
pub(crate) fn hurt_player_by_own_act(world: &mut World, player: Entity, hit: &Hit) -> f32 {
    apply_player_hit(
        world,
        player,
        hit,
        PlayerHit {
            lift_only: true,
            ..PlayerHit::default()
        },
    )
    .health
}

/// What a hit carries beyond [`Hit`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PlayerHit {
    /// A second push after the native one (a player's sprint or Knockback
    /// enchantment, `super::pvp`).
    pub extra_knockback: Option<KnockbackPower>,
    /// The player's own act: the hit's knockback only lifts it.
    pub lift_only: bool,
    /// A player's critical hit.
    pub critical: bool,
    /// A player's hit with a weapon whose enchantment adds damage.
    pub enchanted: bool,
    /// The fall a landing ends (death messages).
    pub fall_distance: Option<f64>,
    /// The explosion of a bed or a respawn anchor (death messages).
    pub by_bed: bool,
    /// A player's melee hit: the victim and its viewers get
    /// `SetLastHurtBy` (player) before the push.
    pub by_player_hit: bool,
    /// The tick the hurt window counts this hit at (the tick its packet
    /// arrived in); the current tick when `None`.
    pub at_tick: Option<u64>,
    /// The Breach level the armour faces.
    pub breach: u8,
    /// The hit goes through a raised shield (a Piercing arrow).
    pub ignores_shield: bool,
    /// Nothing worn, no effect and no absorption takes a share ([`Hit::kill`]).
    pub whole: bool,
}

/// Whether `player` would block `hit` with its shield
/// (`item_use::shield`), so that it deals nothing.
pub fn shield_blocks(world: &World, player: Entity, hit: &Hit) -> bool {
    incoming_damage(world, player, hit).is_some()
        && crate::server::game::item_use::shield::stops(world, player, hit)
}

/// The damage of `hit` scaled for the difficulty, before the player's
/// shield, armour and hurt window; `None` for a hit `player` ignores (dead,
/// in a mode without damage, ruled out by a game rule, immune).
fn incoming_damage(world: &World, player: Entity, hit: &Hit) -> Option<f32> {
    if hit.damage < 0.0
        || world.get::<Player>(player).is_none()
        || world.get::<Dead>(player).is_some()
        || crate::dimension::travel::exchange::protected(world, player)
    {
        return None;
    }
    if world.get::<Health>(player).is_none_or(Health::is_dead) {
        return None;
    }
    let mode = world.get::<GameMode>(player).copied().unwrap_or_default();
    if !mode.allows_damage()
        && !matches!(
            hit.cause,
            ActorDamageCause::Void | ActorDamageCause::Override
        )
    {
        return None;
    }
    if !allowed_by_rules(world.resource::<GameRules>(), hit.cause) {
        return None;
    }
    if crate::entity::mob::constants::FIRE_IMMUNE_CAUSES.contains(&hit.cause)
        && world
            .get::<crate::entity::components::Effects>(player)
            .is_some_and(|effects| {
                effects.has(crate::entity::components::EffectType::FIRE_RESISTANCE)
            })
    {
        return None;
    }
    if hit.attacker.is_some() && !hit.by_player {
        // Peaceful spares the player what a mob deals. A hit that deals nothing
        // to begin with still lands: a creeper in water knocks back.
        let scaled = scale_for_difficulty(*world.resource::<Difficulty>(), hit.damage);
        (scaled > 0.0 || hit.damage <= 0.0).then_some(scaled)
    } else {
        Some(hit.damage)
    }
}

/// [`hurt_player`] with the extras of `extras`.
pub(crate) fn apply_player_hit(
    world: &mut World,
    player: Entity,
    hit: &Hit,
    extras: PlayerHit,
) -> Taken {
    let (fall_distance, by_bed) = (extras.fall_distance, extras.by_bed);
    let Some(damage) = incoming_damage(world, player, hit) else {
        return Taken::default();
    };
    // A raised shield blocks a hit that would hurt whole
    // (`item_use::shield`); its wear counts the hit before scaling.
    if !extras.ignores_shield && crate::server::game::item_use::shield::block(world, player, hit) {
        return Taken::default();
    }

    let ignores_timer = matches!(
        hit.cause,
        ActorDamageCause::Override | ActorDamageCause::SelfDestruct
    );
    // Armour wears from the hit before armour reduces it.
    let unreduced = damage;
    // Armour, Protection and Resistance reduce the hit first; the hurt
    // window then compares and subtracts what is left (BDS 1.26.51 PvP
    // sweep: against four diamond pieces 4 leaves 0.96 and 7 leaves 1.89,
    // and the 7 two ticks after the 4 deals 0.93).
    let damage = if extras.whole {
        damage
    } else {
        let damage = enchant_armour::reduced(world, player, damage, hit.cause, extras.breach);
        // Resistance: BDS 1.26.51 PvP sweep, a diamond sword's 8 -> 6.4, 4.8,
        // 3.2, 1.6, 0 at levels I to V.
        crate::entity::effects::resisted(world, player, damage)
    };
    let now = world.resource::<TickCounter>().current;
    let at = extras.at_tick.unwrap_or(now);
    // A hit that exceeds the window restarts it (BDS 1.26.51 PvP sweep: 4,
    // then 7 two ticks later, then 8 nine ticks after the 7 deals 1).
    let dealt = match world.get::<HurtTimer>(player).copied() {
        Some(timer) if at < timer.until_tick && !ignores_timer => {
            if damage <= timer.last_damage {
                return Taken::default();
            }
            damage - timer.last_damage
        }
        _ => damage,
    };
    let to_health = if extras.whole {
        dealt
    } else {
        crate::entity::effects::absorbed(world, player, dealt)
    };
    // Damage wakes a sleeper before the hurt event (BDS 1.26.51:
    // `sleeping-5.txt`).
    super::sleep::wake(world, player, super::sleep::WakeCause::Woken);
    let until_tick = at + u64::from(HURT_TICKS);

    let (applied, mut dead) = {
        let mut entity = world.entity_mut(player);
        entity.insert((
            HurtTimer {
                until_tick,
                last_damage: damage,
            },
            LastHurt {
                tick: now,
                cause: hit.cause,
                attacker: hit.attacker,
                by_player: hit.by_player,
            },
        ));
        let mut health = entity.get_mut::<Health>().expect("health checked above");
        let before = health.current;
        health.damage(to_health);
        (before - health.current, health.is_dead())
    };
    crate::entity::mob::life::pets::after_hit(world, player, hit);
    if dealt > 0.0 {
        by_actor(world, player, GameEvent::EntityDamage);
    }
    // A held totem of undying saves the player (`item_use::totem`).
    if dead && crate::server::game::item_use::totem::revive(world, player, hit.cause) {
        dead = false;
    }
    // A hit inside the hurt window that exceeds it knocks back and shows
    // the hurt like a full one (BDS 1.26.51 PvP sweep: 4 then 7 two ticks
    // later pushes twice and sends two hurt events; a burst of rising hits
    // pushes once per hit).
    // A player's hit tells the victim and its viewers who hurt it, a
    // killing one too (BDS 1.26.51 PvP sweep); that a mob's hit and a shot do
    // is in Mojang's protocol docs.
    if let Some(last_hurt_by) = hurt_by(world, player, hit, &extras) {
        send_to_player_and_viewers(
            world,
            player,
            &McpePacket::from(SetLastHurtByPacket { last_hurt_by }),
        );
    }
    if !dead {
        if extras.lift_only {
            lift_player(world, player);
        } else if let Some(from) = hit.knockback_from {
            let pushes = [Some(hit.knockback_power), extras.extra_knockback];
            knock_back(world, player, from, pushes.iter().flatten().copied());
        }
        send_hurt_event(world, player, hit.cause);
    }
    // A killing hit shows its particles too.
    if let Some(runtime_id) = world.get::<RuntimeEntityId>(player).map(|id| id.0 as u64) {
        for packet in hit_particles(runtime_id, extras.enchanted, extras.critical) {
            send_to_player_and_viewers(world, player, &packet);
        }
    }
    // A hit that hurt wears the worn armour and costs the player food.
    if dealt > 0.0 {
        crate::server::game::durability::wear_armour(world, player, unreduced, hit.cause);
        if crate::server::game::durability::armour_wears_from(hit.cause) {
            crate::server::game::hunger::exhaust_player(world, player, |values| values.damage);
        }
        crate::entity::effects::parting::hurt(world, player);
    }
    if dead {
        death::die(
            world,
            player,
            DeathCause {
                cause: hit.cause,
                attacker: hit.attacker,
                fall_distance,
                by_bed,
            },
        );
    } else if dealt > 0.0 {
        enchant_armour::thorns(world, player, hit);
    }
    Taken {
        health: applied,
        damage: dealt,
    }
}

/// The type of the actor that `hit` comes from, other than `player` itself.
fn hurt_by(world: &World, player: Entity, hit: &Hit, extras: &PlayerHit) -> Option<EnumsActorType> {
    if extras.by_player_hit {
        return Some(EnumsActorType::Player);
    }
    let attacker = hit.attacker.filter(|attacker| *attacker != player)?;
    if world.get::<Player>(attacker).is_some() {
        return Some(EnumsActorType::Player);
    }
    wire_type(&world.get::<MobKind>(attacker)?.0.identifier)
}

/// The particles of a player's melee hit on the actor `runtime_id`: a weapon
/// whose enchantment adds damage, then a critical hit (BDS 1.26.51: Sharpness
/// V and a crit send both, in that order).
pub(crate) fn hit_particles(
    runtime_id: u64,
    enchanted: bool,
    critical: bool,
) -> impl Iterator<Item = McpePacket> {
    [
        (
            enchanted,
            EnumsAnimatePacketPayloadAction::Magiccriticalhit,
            15.0,
        ),
        (critical, EnumsAnimatePacketPayloadAction::Criticalhit, 55.0),
    ]
    .into_iter()
    .filter(|(shown, ..)| *shown)
    .map(move |(_, action, data)| {
        McpePacket::from(AnimatePacket {
            action,
            target_actor_runtime_id: ActorRuntimeId {
                actor_runtime_id: runtime_id,
            },
            data,
            swing_source: None,
        })
    })
}

/// Whether the game rules let `cause` hurt players.
fn allowed_by_rules(rules: &GameRules, cause: ActorDamageCause) -> bool {
    match cause {
        ActorDamageCause::Fall => rules.fall_damage,
        ActorDamageCause::Fire
        | ActorDamageCause::FireTick
        | ActorDamageCause::Lava
        | ActorDamageCause::Magma
        | ActorDamageCause::Campfire
        | ActorDamageCause::SoulCampfire => rules.fire_damage,
        ActorDamageCause::Drowning => rules.drowning_damage,
        ActorDamageCause::Freezing => rules.freeze_damage,
        _ => true,
    }
}

/// Mob damage under `difficulty`.
pub fn scale_for_difficulty(difficulty: Difficulty, damage: f32) -> f32 {
    match difficulty {
        Difficulty::Peaceful => 0.0,
        Difficulty::Easy => (damage / 2.0 + 1.0).min(damage),
        Difficulty::Normal => damage,
        Difficulty::Hard => damage * 1.5,
    }
}

/// Summed knockback resistance of the pieces `player` wears (netherite: 0.1
/// each), as the one knockback resistance mobs have too.
pub(crate) fn worn_knockback_resistance(world: &World, player: Entity) -> KnockbackResistance {
    let base = world.get::<ArmourInventory>(player).map_or(0.0, |armour| {
        armour
            .slots()
            .iter()
            .filter(|stack| !stack.is_empty())
            .filter_map(|stack| unastar_data::armour::armour_values(stack.item_id()))
            .map(|values| values.knockback_resistance)
            .sum()
    });
    KnockbackResistance {
        base,
        spawn_bonus: None,
    }
}

/// Send `ActorEvent(event)` about `player` to it and its viewers.
pub(super) fn send_player_event(world: &World, player: Entity, event: EnumsActorEvent) {
    send_player_event_with_data(world, player, event, 0, None);
}

fn send_player_event_with_data(
    world: &World,
    player: Entity,
    event: EnumsActorEvent,
    data: i32,
    at: Option<Vec3>,
) {
    let Some(runtime_id) = world.get::<RuntimeEntityId>(player) else {
        return;
    };
    let packet = McpePacket::from(ActorEventPacket {
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id.0 as u64,
        },
        event_id: event,
        data,
        fire_at_position: at,
    });
    send_to_player_and_viewers(world, player, &packet);
}

/// The hurt event: its data is the cause's ID; a fall's also carries the
/// player's position where it landed (BDS 1.26.51, every fall hurt of
/// `testdata/bds-1.26.51-movement.json`; the other causes carry none).
fn send_hurt_event(world: &World, player: Entity, cause: ActorDamageCause) {
    let at = (cause == ActorDamageCause::Fall)
        .then(|| world.get::<Position>(player))
        .flatten()
        .map(|position| Vec3 {
            x: position.0.x as f32,
            y: position.0.y as f32,
            z: position.0.z as f32,
        });
    send_player_event_with_data(
        world,
        player,
        EnumsActorEvent::Hurt,
        crate::entity::effects::hurt_event_data(cause),
        at,
    );
}

/// Push `player` away from `from` (horizontally) with each of `pushes` in
/// turn, the native knockback ([`knockback_velocity`]) scaled by the
/// knockback resistance of its armour. The push keeps half the player's velocity: the one its last
/// input reported, which is what BDS simulates for it (at rest 0.0784
/// down, so a netherite-clad victim leaves at 0.6 x 0.48 - 0.0392), or an
/// earlier push of this tick. It goes to the player and its viewers as
/// `SetActorMotion`, counts as the player's next move (`super::motion`) and
/// is the velocity of the server's copy from the next input on
/// (`super::authority`).
/// The velocity kept and the velocity given are bounded by
/// [`bounded_knockback`].
fn knock_back(
    world: &mut World,
    player: Entity,
    from: DVec3,
    pushes: impl Iterator<Item = KnockbackPower>,
) {
    let Some(position) = world.get::<Position>(player).map(|p| p.0) else {
        return;
    };
    let mut away = DVec2::new(position.x - from.x, position.z - from.z);
    if away.length_squared() < 1.0e-8 {
        let angle = world
            .get_resource_or_init::<EntityRandom>()
            .0
            .gen_range(0.0..std::f64::consts::TAU);
        away = DVec2::from_angle(angle);
    }
    let resistance = worn_knockback_resistance(world, player);
    let mut velocity = bounded_knockback(
        world
            .get::<PlayerInput>(player)
            .map_or(DVec3::ZERO, |input| input.velocity),
    );
    let mut count = 0;
    for power in pushes {
        // A resistance of 1 or more stops the push altogether, as for mobs.
        let Some(power) = resistance.resist(power) else {
            continue;
        };
        velocity = bounded_knockback(knockback_velocity(velocity, away.normalize(), power));
        count += 1;
    }
    set_pushed_velocity(world, player, velocity, count);
}

/// Push `player` away from `from` with `power`, without hurting it.
pub(crate) fn knock_player(world: &mut World, player: Entity, from: DVec3, power: KnockbackPower) {
    knock_back(world, player, from, std::iter::once(power));
}

/// Add `push` to `player`'s velocity, as an explosion pushes it after its
/// hurt (`server::game::explosion`): one `SetActorMotion` with the new
/// velocity.
///
/// What it adds to is the velocity of the server's copy, never the one a client
/// claims: a push the server gives must not carry a made-up one along.
pub(crate) fn push_player(world: &mut World, player: Entity, push: DVec3) {
    let own = match world.get::<super::authority::PlayerMotion>(player) {
        Some(motion) => {
            let velocity = motion.push.unwrap_or(motion.body.velocity);
            DVec3::from_array(velocity.map(f64::from))
        }
        // No world to simulate in.
        None => world
            .get::<PlayerInput>(player)
            .map_or(DVec3::ZERO, |input| input.velocity),
    };
    let velocity = bounded_knockback(own + push);
    set_pushed_velocity(world, player, velocity, 1);
}

/// The hurt knockback of a player hurt by its own act: the lift only, no
/// sideways push ([`hurt_player_by_own_act`]).
fn lift_player(world: &mut World, player: Entity) {
    let Some(power) = worn_knockback_resistance(world, player).resist(KnockbackPower::DEFAULT)
    else {
        return;
    };
    let velocity = bounded_knockback(knockback_velocity(
        world
            .get::<PlayerInput>(player)
            .map_or(DVec3::ZERO, |input| input.velocity),
        DVec2::ZERO,
        power,
    ));
    set_pushed_velocity(world, player, velocity, 1);
}

/// Throw `player` upwards at `speed` blocks a tick (a mace's Wind Burst),
/// less its armour's knockback resistance; its sideways velocity stays.
pub(crate) fn launch_player(world: &mut World, player: Entity, speed: f64) {
    let share = 1.0 - f64::from(worn_knockback_resistance(world, player).value());
    if share <= 0.0 {
        return;
    }
    let mut velocity = world
        .get::<PlayerInput>(player)
        .map_or(DVec3::ZERO, |input| input.velocity);
    velocity.y = speed * share;
    set_pushed_velocity(world, player, bounded_knockback(velocity), 1);
}

/// Make `velocity` the player's velocity and send it `count` times.
fn set_pushed_velocity(world: &mut World, player: Entity, velocity: DVec3, count: usize) {
    if let Some(mut input) = world.get_mut::<PlayerInput>(player) {
        input.velocity = velocity;
    }
    if let Some(mut moves) = world.get_mut::<super::motion::PlayerMoves>(player) {
        moves.push(velocity);
    }
    if let Some(mut motion) = world.get_mut::<super::authority::PlayerMotion>(player) {
        motion.pushed(velocity);
    }
    let Some(runtime_id) = world.get::<RuntimeEntityId>(player) else {
        return;
    };
    let packet = McpePacket::from(SetActorMotionPacket {
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id.0 as u64,
        },
        motion: Vec3 {
            x: velocity.x as f32,
            y: velocity.y as f32,
            z: velocity.z as f32,
        },
        tick: crate::entity::components::input_tick_of(world, player),
    });
    // One `SetActorMotion` per push, each with the velocity after all of
    // them (BDS 1.26.51 PvP sweep: a sprint hit sends (0.6, 0.32) twice).
    for _ in 0..count {
        send_to_player_and_viewers(world, player, &packet);
    }
}

/// The largest speed on any axis a knockback keeps or gives: a living body's
/// terminal fall speed (0.08 x 0.98 / 0.02 = 3.92 blocks a tick). This is
/// a server bound, not a BDS measurement: the velocity a knockback keeps is
/// the client's reported `pos_delta`, so a crafted one (or pushes stacked in
/// one tick) must not launch the player. Every push of the BDS 1.26.51 PvP
/// sweep stays far below it.
const MAX_KNOCKBACK_SPEED: f64 =
    LIVING_GRAVITY * LIVING_VERTICAL_DRAG / (1.0 - LIVING_VERTICAL_DRAG);

/// `velocity` clamped on each axis to [`MAX_KNOCKBACK_SPEED`].
fn bounded_knockback(velocity: DVec3) -> DVec3 {
    velocity.clamp(
        DVec3::splat(-MAX_KNOCKBACK_SPEED),
        DVec3::splat(MAX_KNOCKBACK_SPEED),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crafted_velocity_cannot_launch_a_knocked_back_player() {
        let mut world = World::new();
        let player = world
            .spawn((
                Position(DVec3::ZERO),
                PlayerInput {
                    velocity: DVec3::new(64.0, 64.0, -64.0),
                    ..Default::default()
                },
            ))
            .id();
        let pushes = std::iter::repeat_n(KnockbackPower::DEFAULT, 8);
        knock_back(&mut world, player, DVec3::new(-1.0, 0.0, 0.0), pushes);
        let velocity = world.get::<PlayerInput>(player).unwrap().velocity;
        assert!(
            velocity.abs().max_element() <= MAX_KNOCKBACK_SPEED,
            "{velocity}"
        );
        assert!((MAX_KNOCKBACK_SPEED - 3.92).abs() < 1e-9);
    }

    #[test]
    fn difficulty_scales_mob_damage() {
        assert_eq!(scale_for_difficulty(Difficulty::Peaceful, 3.0), 0.0);
        assert_eq!(scale_for_difficulty(Difficulty::Easy, 3.0), 2.5);
        assert_eq!(scale_for_difficulty(Difficulty::Easy, 1.0), 1.0);
        assert_eq!(scale_for_difficulty(Difficulty::Normal, 3.0), 3.0);
        assert_eq!(scale_for_difficulty(Difficulty::Hard, 3.0), 4.5);
    }
}
