//! Wolf armour (`minecraft:wolf_armor`): it takes the harm in the wolf's place,
//! and wears by it.
//!
//! The wolf's `minecraft:interact` rows put it on, take it off and repair it
//! (`mob::interaction::interact`); like anything a mob wears on its body it is
//! saved with the wolf and drops when it dies ([`super::body`]).
//!
//! Measured on BDS 1.26.71 with a hit of 2.5 by each of 34 causes: it takes all
//! of a hit for one point of wear each, rounded up; drowning, cold, magic,
//! withering, starving, the void and what kills outright go past it. Thorns,
//! pistons, maces, temperature and harm of no cause go past it too, but its 11
//! points of armour weaken them (1.525 of 2.5). It cracks, heard, with 60, 44 and
//! 20 points left; the resource pack's `hurt.reduced` is not sent. Suffocation
//! could not be told apart: the script harm of that cause never lands.

use bevy_ecs::prelude::*;
use unastar_data::actor_components::body::ActorDamageCause as Cause;

use super::body::BodyGear;
use crate::entity::EntityRandom;
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::item::ItemStack;
use crate::item::enchant::{durability_damage, with_durability_damage};
use crate::server::game::durability::{max_durability, wear};

pub const WOLF_ARMOUR: &str = "minecraft:wolf_armor";
/// The points left at which it cracks.
const CRACKS: [i32; 3] = [60, 44, 20];

/// Whether harm by `cause` goes past the armour. That its armour points weaken
/// some of these is left out.
fn passes(cause: Cause) -> bool {
    matches!(
        cause,
        Cause::Drowning
            | Cause::Freezing
            | Cause::Suffocation
            | Cause::Magic
            | Cause::Thorns
            | Cause::Piston
            | Cause::MaceSmash
            | Cause::Temperature
            | Cause::None
            | Cause::Wither
            | Cause::Void
            | Cause::Starve
            | Cause::Override
            | Cause::SelfDestruct
    )
}

fn points_left(stack: &ItemStack) -> i32 {
    stack.item().map_or(0, max_durability) - durability_damage(stack)
}

/// The armour of `wolf`, if it wears one, takes the `damage` a hit of `cause`
/// would do it. Whether it did.
pub(in crate::entity::mob) fn takes(
    world: &mut World,
    wolf: Entity,
    damage: f32,
    cause: Cause,
) -> bool {
    if damage <= 0.0 || passes(cause) {
        return false;
    }
    let Some(BodyGear(armour)) = world
        .get::<BodyGear>(wolf)
        .filter(|gear| gear.0.item_id() == WOLF_ARMOUR)
        .cloned()
    else {
        return false;
    };
    let points = damage.ceil() as i32;
    let before = points_left(&armour);
    let worn = wear(&armour, points, &mut world.resource_mut::<EntityRandom>().0);
    let mut sound = None;
    if let Some(worn) = worn {
        if worn.is_empty() {
            world.entity_mut(wolf).remove::<BodyGear>();
            sound = Some("armor.break_wolf");
        } else {
            let after = points_left(&worn);
            if CRACKS.iter().any(|&crack| after <= crack && crack < before) {
                sound = Some("armor.crack_wolf");
            }
            world.entity_mut(wolf).insert(BodyGear(worn));
        }
    }
    // The sound names no actor.
    if let (Some(sound), Some(centre)) = (sound, body_centre(world, wolf)) {
        play_level_sound(world, None, centre, sound, -1);
    }
    true
}

/// Mend what `mob` wears on its body by `points` (`repair_entity_item`).
pub(in crate::entity::mob) fn mend(world: &mut World, mob: Entity, points: i32) {
    if let Some(mut gear) = world.get_mut::<BodyGear>(mob) {
        let left = (durability_damage(&gear.0) - points.max(0)).max(0);
        gear.0 = with_durability_damage(&gear.0, left);
    }
}
