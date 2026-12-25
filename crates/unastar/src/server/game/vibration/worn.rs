//! Armour heard going on and coming off, on players and armor stands.
//!
//! It is one change of what they wear, by whatever way: a click, an item used, a
//! dispenser, a command. What a player or stand comes with is not heard, nor that
//! a piece wears. Mobs that dress themselves are not either (Minecraft Wiki: an
//! armour slot or an armor stand).

use bevy_ecs::prelude::*;

use super::{GameEvent, by_actor};
use crate::entity::components::ArmourInventory;
use crate::entity::mob::armor_stand::ArmorStand;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::state::Dead;
use crate::item::ItemStack;

/// The kinds of armour an actor was last known to wear, head first.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub(crate) struct Dressed([Option<String>; 4]);

impl Dressed {
    fn of<'a>(pieces: impl Iterator<Item = &'a ItemStack>) -> Self {
        let mut pieces = pieces.map(|piece| {
            let worn = !piece.is_empty();
            worn.then(|| piece.item_id().to_owned())
        });
        Self(std::array::from_fn(|_| pieces.next().flatten()))
    }

    /// What is heard of the change from `before`.
    fn since(&self, before: &Self) -> Vec<GameEvent> {
        let mut heard = Vec::new();
        for (now, before) in self.0.iter().zip(&before.0) {
            if now == before {
                continue;
            }
            // A piece in the place of another is heard going on.
            heard.push(match now {
                Some(_) => GameEvent::Equip,
                None => GameEvent::Unequip,
            });
        }
        heard.sort_by_key(|event| event.frequency());
        heard.dedup();
        heard
    }
}

type Wearer = (
    Entity,
    Option<&'static ArmourInventory>,
    Option<&'static MobEquipment>,
    Option<&'static Dressed>,
    Has<Dead>,
);
type Changing = Or<(
    Changed<ArmourInventory>,
    (With<ArmorStand>, Changed<MobEquipment>),
)>;

/// System (exclusive): what changed in the armour of this tick.
pub(crate) fn emit_worn(
    world: &mut World,
    wearers: &mut QueryState<Wearer, Changing>,
    mut changes: Local<Vec<(Entity, Dressed, Vec<GameEvent>)>>,
) {
    changes.extend(
        wearers
            .iter(world)
            .filter_map(|(actor, armour, equipment, before, dead)| {
                let now = match (armour, equipment) {
                    (Some(armour), _) => Dressed::of(armour.slots().iter()),
                    (None, Some(gear)) => {
                        Dressed::of(GearSlot::ARMOUR.iter().map(|slot| gear.get(*slot)))
                    }
                    (None, None) => return None,
                };
                let heard = match before {
                    // What falls off the dead is their death.
                    Some(before) if !dead => now.since(before),
                    _ => Vec::new(),
                };
                (before != Some(&now)).then_some((actor, now, heard))
            }),
    );
    for (actor, now, heard) in changes.drain(..) {
        world.entity_mut(actor).insert(now);
        for event in heard {
            by_actor(world, actor, event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swap_is_heard_going_on_and_an_empty_slot_coming_off() {
        let wears = |head: Option<&str>, feet: Option<&str>| {
            Dressed([head.map(str::to_owned), None, None, feet.map(str::to_owned)])
        };
        let bare = wears(None, None);
        let iron = wears(Some("minecraft:iron_helmet"), None);
        let gold = wears(Some("minecraft:golden_helmet"), None);
        assert_eq!(iron.since(&bare), [GameEvent::Equip]);
        assert_eq!(gold.since(&iron), [GameEvent::Equip]);
        assert_eq!(bare.since(&gold), [GameEvent::Unequip]);
        assert_eq!(gold.since(&gold), []);
        let boots = wears(None, Some("minecraft:iron_boots"));
        assert_eq!(
            boots.since(&iron),
            [GameEvent::Unequip, GameEvent::Equip],
            "one off, one on"
        );
    }
}
