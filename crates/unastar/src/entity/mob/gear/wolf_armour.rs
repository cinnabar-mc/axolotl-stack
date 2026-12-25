//! Wolf armour (`minecraft:wolf_armor`): it takes the harm in the wolf's place,
//! and wears by it.
//!
//! The wolf's `minecraft:interact` rows put it on, take it off and repair it
//! (`mob::interaction::interact`); like anything a mob wears on its body it is
//! saved with the wolf and drops when it dies ([`super::body`]).
//!
//! Provisional, as the Minecraft Wiki has it for Bedrock Edition: it takes all of
//! a hit for one point of wear each, also of one it breaks by; drowning, cold,
//! suffocation, magic, thorns, withering, the void and what kills outright go past
//! it; it cracks, heard, with 60, 44 and 20 points left.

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

/// Whether harm by `cause` goes past the armour.
fn passes(cause: Cause) -> bool {
    matches!(
        cause,
        Cause::Drowning
            | Cause::Freezing
            | Cause::Suffocation
            | Cause::Magic
            | Cause::Thorns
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
    let mut sounds = vec!["hurt.reduced"];
    if let Some(worn) = worn {
        if worn.is_empty() {
            world.entity_mut(wolf).remove::<BodyGear>();
            sounds.push("armor.break_wolf");
        } else {
            let after = points_left(&worn);
            if CRACKS.iter().any(|&crack| after <= crack && crack < before) {
                sounds.push("armor.crack_wolf");
            }
            world.entity_mut(wolf).insert(BodyGear(worn));
        }
    }
    if let Some(centre) = body_centre(world, wolf) {
        for sound in sounds {
            play_level_sound(world, Some(wolf), centre, sound, -1);
        }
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
