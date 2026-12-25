//! `on_hit` effects of thrown potions: `thrown_potion_effect` and
//! `douse_fire` (splash potions). The experience bottle's `grant_xp` is in
//! [`super::hit`].
//!
//! Measured on BDS 1.26.51 (captures of `tools/bds-sweep/scripts/throwables.txt`
//! and `throwables-2.txt`, replayed by `item_use/throw_tests.rs`):
//! - Every bottle breaks with `LevelEvent` 2002 at the hit point, its data the
//!   potion's colour ([`splash_colour`]); the experience bottle and water use
//!   the water colour.
//! - An experience bottle drops 3 to 10 experience, split into orbs at the
//!   hit point.
//! - A splash potion makes five item-crack particles of the splash potion
//!   item and gives its effects to the players around the hit point
//!   ([`splash_factor`]); instant effects act at once without a
//!   `MobEffect`. The mobs around it get them too (a witch swept on BDS
//!   1.26.51 lost health to its own poison), by the players' rule: how the
//!   effect falls off for a mob is not measured.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::ProjectilePotion;
use super::flight::Target;
use crate::entity::components::{EffectType, Health, Mob, PhysicsBody, Player, Position};
use crate::entity::mob::constants::{
    ICONCRACK_ITEM_SHIFT, ICONCRACK_PARTICLE, POTION_SPLASH_LEVEL_EVENT,
    PROJECTILE_PARTICLE_LEVEL_EVENT, SPLASH_POTION_ICONCRACKS,
};
use crate::entity::mob::net::sound::level_event;
use crate::entity::mob::state::Dead;
use crate::registry::collision::Aabb;
use crate::server::game::client_packets::permissions::{Ability, may_affect, may_hurt};
use crate::server::game::item_use::food::potion_effects;
use crate::server::game::nature::zones::may_change_afar;
use crate::server::game::types::ItemRegistryResource;

/// The splash colour (ARGB as the level event's data) of each potion data
/// value 0-46, as BDS 1.26.51 sent them (throwables-2 capture). Water and
/// the effectless potions use the water colour, the first entry.
const SPLASH_COLOURS: [i32; 47] = include!("splash_colours.in");

/// The splash colour of potion `data`.
pub fn splash_colour(data: i16) -> i32 {
    usize::try_from(data)
        .ok()
        .and_then(|index| SPLASH_COLOURS.get(index))
        .copied()
        .unwrap_or(SPLASH_COLOURS[0])
}

/// Whether `thrower` may give `actor` a potion with `effects`: one that harms is an
/// attack.
pub(super) fn may_give(
    world: &World,
    thrower: Entity,
    actor: Entity,
    effects: &[(EffectType, u8, u32)],
) -> bool {
    let harms = effects.iter().any(|(effect, ..)| {
        matches!(
            *effect,
            EffectType::INSTANT_DAMAGE
                | EffectType::POISON
                | EffectType::SLOWNESS
                | EffectType::WEAKNESS
                | EffectType::WITHER
        )
    });
    if harms {
        may_hurt(world, thrower, actor)
    } else {
        may_affect(world, thrower, actor)
    }
}

/// How much of a splash potion reaches a player whose box is `distance`
/// blocks from the hit point: `1 - distance / 4`, none from 4 blocks. BDS
/// 1.26.51 (throwables-2 capture) gave a second player whose box was 0.7,
/// 1.7, 2.7 and 3.6 blocks from the splash 743, 518, 293 and 90 of poison's
/// 900 ticks (the duration times the factor, rounded up), and nothing at
/// 4.2.
pub fn splash_factor(distance: f64) -> Option<f64> {
    (distance < 4.0).then(|| 1.0 - distance / 4.0)
}

/// The distance from `point` to the nearest point of `aabb` (0 inside).
fn distance_to_box(point: DVec3, aabb: &Aabb) -> f64 {
    point.clamp(aabb.min, aabb.max).distance(point)
}

/// `thrown_potion_effect`: the splash, the item-crack particles and the
/// potion's effects on the players and living mobs around `at` (an actor hit
/// directly gets all of it).
pub(super) fn splash(
    world: &mut World,
    projectile: Entity,
    owner: Option<Entity>,
    at: DVec3,
    target: Target,
) {
    let potion = world
        .get::<ProjectilePotion>(projectile)
        .map_or(0, |potion| potion.0);
    level_event(world, at, POTION_SPLASH_LEVEL_EVENT, splash_colour(potion));
    let item = world
        .get_resource::<ItemRegistryResource>()
        .and_then(|items| items.0.get_by_name("minecraft:splash_potion"))
        .map_or(0, |item| item.network_id());
    for _ in 0..SPLASH_POTION_ICONCRACKS {
        level_event(
            world,
            at,
            PROJECTILE_PARTICLE_LEVEL_EVENT,
            ICONCRACK_PARTICLE | (item << ICONCRACK_ITEM_SHIFT),
        );
    }
    let effects = potion_effects(potion);
    if effects.is_empty() {
        return;
    }
    // Players first, then mobs.
    let mut splashed: Vec<(Entity, f64)> = Vec::new();
    let mut query = world.query_filtered::<(Entity, &Position), With<Player>>();
    for (player, eye) in query.iter(world) {
        let aabb = crate::server::game::player_box(eye.0);
        let factor = if target == Target::Actor(player) {
            Some(1.0)
        } else {
            splash_factor(distance_to_box(at, &aabb))
        };
        if let Some(factor) = factor {
            splashed.push((player, factor));
        }
    }
    let mut mobs =
        world.query_filtered::<(Entity, &Position, &PhysicsBody), (With<Mob>, With<Health>, Without<Dead>)>();
    for (mob, feet, body) in mobs.iter(world) {
        let aabb = Aabb::from_feet(feet.0, body.width, body.height);
        let factor = if target == Target::Actor(mob) {
            Some(1.0)
        } else {
            splash_factor(distance_to_box(at, &aabb))
        };
        splashed.extend(factor.map(|factor| (mob, factor)));
    }
    // Nobody else gets anything from a thrower who may not touch them.
    splashed.retain(|(actor, _)| owner.is_none_or(|owner| may_give(world, owner, *actor, effects)));
    for (actor, factor) in splashed {
        for &(effect, amplifier, duration) in effects {
            if matches!(
                effect,
                EffectType::INSTANT_HEALTH | EffectType::INSTANT_DAMAGE
            ) {
                crate::server::game::effects::apply_instant(
                    world, actor, effect, amplifier, factor,
                );
                continue;
            }
            let ticks = (factor * f64::from(duration)).ceil() as u32;
            if ticks > 20 {
                // An item's effect first counts down on the next effect step
                // (`effects::give_from_item`), so the client hears the full
                // duration (BDS sent the full 900 ticks of a poison splash).
                crate::server::game::effects::add_effect(world, actor, effect, amplifier, ticks);
            }
        }
    }
}

/// `douse_fire`: a water potion puts out the fire or campfire in the block it broke in
/// and in the four blocks beside it, and wets the mobs that dry out around it
/// (`mob::life::drying`). The fire stays where the
/// thrower may not build.
pub(super) fn douse_fire(world: &mut World, projectile: Entity, at: DVec3) {
    let potion = world
        .get::<ProjectilePotion>(projectile)
        .map_or(0, |potion| potion.0);
    if potion != 0 {
        return;
    }
    crate::entity::mob::life::drying::splash_water(world, at);
    let doer = super::doer(world, projectile);
    let centre = at.floor().as_ivec3();
    for offset in [IVec3::ZERO, IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
        let cell = centre + offset;
        if may_change_afar(world, doer, Ability::Build, cell) {
            crate::server::game::blocks::extinguish_fire(world, cell);
            crate::server::game::item_use::on_block::put_out(world, cell);
        }
    }
}
