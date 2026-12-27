//! Filter tests about what an actor holds and wears, and about where it is
//! turned and powered (`super::events::MobFacts` and [`super::facts`] answer
//! the rest).

use bevy_ecs::prelude::*;
use unastar_rules::filter::{BuiltinTest, Fact, FilterTest, Subject};
use unastar_rules::ids::Enchantment;

use super::components::ItemMatcher;
use super::gear::body::BodyGear;
use super::gear::{GearSlot, domain_slots, worn};
use crate::entity::components::{Position, Rotation};
use crate::item::enchant::durability_damage;

/// The tests [`fact`] answers.
pub(super) fn supports(test: BuiltinTest, subject: Subject) -> bool {
    match test {
        // Asked of the mob and of the player that uses it.
        BuiltinTest::HasEquipmentTag => {
            matches!(subject, Subject::Self_ | Subject::Other | Subject::Player)
        }
        BuiltinTest::ActorHasItemWithEnchantmentInSlot => {
            matches!(subject, Subject::Self_ | Subject::Other)
        }
        BuiltinTest::HasDamagedEquipment => {
            matches!(subject, Subject::Self_ | Subject::Other)
        }
        BuiltinTest::HasSameEquipmentInSlotAs => subject == Subject::Other,
        BuiltinTest::YRotation | BuiltinTest::RedstoneStrengthAtPosition => {
            subject == Subject::Self_
        }
        _ => false,
    }
}

/// The answer to `test`, asked by `mob` about `entity`.
pub(super) fn fact(world: &World, mob: Entity, entity: Entity, test: &FilterTest) -> Option<Fact> {
    Some(match test.builtin()? {
        BuiltinTest::HasEquipmentTag => {
            let tag = test.value.as_str()?;
            let domain = test.domain_str()?;
            if domain == "inventory" {
                let carried = super::mounts::storage::carries_tagged(world, entity, tag);
                return Some(Fact::Matches(carried));
            }
            Fact::Matches(
                domain_slots(domain)?
                    .iter()
                    .filter_map(|slot| worn(world, entity, *slot)?.item())
                    .any(|item| item.has_tag(tag)),
            )
        }
        BuiltinTest::HasDamagedEquipment => {
            let want = ItemMatcher::parse(test.value.as_str()?).ok()?;
            let domain = test.domain_str().unwrap_or("any");
            let on_body = world
                .get::<BodyGear>(entity)
                .filter(|_| matches!(domain, "armor" | "any"))
                .map(|gear| &gear.0);
            Fact::Matches(
                domain_slots(domain)?
                    .iter()
                    .filter_map(|slot| worn(world, entity, *slot))
                    .chain(on_body)
                    .any(|item| {
                        want.matches(item.item_id(), item.damage) && durability_damage(item) > 0
                    }),
            )
        }
        BuiltinTest::HasSameEquipmentInSlotAs => {
            let same = |slot: &GearSlot| {
                let (theirs, own) = (worn(world, entity, *slot), worn(world, mob, *slot));
                theirs.map(|stack| (stack.item_id(), stack.damage))
                    == own.map(|stack| (stack.item_id(), stack.damage))
            };
            Fact::Bool(domain_slots(test.domain_str()?)?.iter().all(same))
        }
        BuiltinTest::ActorHasItemWithEnchantmentInSlot => {
            // The packs only ask it for Frost Walker in slot 7, about whom a sulfur
            // cube of magma burns. Boots are not in that slot: BDS 1.26.71's cube
            // burnt a player whose boots had it. Nobody knows what is.
            let _: Enchantment = test.value.as_str()?.parse().ok()?;
            test.domain.as_ref()?.as_i64()?;
            Fact::Matches(false)
        }
        BuiltinTest::YRotation => {
            let yaw = world.get::<Rotation>(entity)?.yaw;
            Fact::Number(f64::from(super::ai::wrap_degrees(yaw)))
        }
        BuiltinTest::RedstoneStrengthAtPosition => {
            let pos = world.get::<Position>(entity)?.0.floor().as_ivec3();
            Fact::Number(f64::from(crate::server::game::redstone::strength_at(
                world, pos,
            )))
        }
        _ => return None,
    })
}
