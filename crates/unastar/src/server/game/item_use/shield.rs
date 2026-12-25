//! Shields, measured on BDS 1.26.51 (`tools/bds-sweep/scripts/items-6-shield.txt`;
//! `item_use/testdata/bds-shield.jsonl`, replayed by `shield_totem_tests.rs`).
//!
//! A player blocks while it sneaks holding a shield in the off hand or the
//! selected hotbar slot, unless the shield is cooling down. A hit right after
//! the sixth input of the sneak landed and one after the eighth was blocked;
//! the seventh was not captured and blocks here ([`RAISE_INPUTS`]). The shield
//! blocks an `entity_attack` or `projectile` hit from an attacker in front of
//! the player (on the side it faces: where the hit comes from, else the
//! attacker); hits from behind land, and so does fire. The other causes were
//! not measured and land here. A blocked hit deals nothing (no hurt event),
//! shows the two blocked-by-shield flags for one update
//! ([`actor_data::blocked_with_shield`]) and plays `item.shield.block` at the
//! player's eyes. The shield wears by 1 plus the hit's whole points before
//! difficulty scaling: in the off hand 1 → 2, 4 → 5, 12 → 13, in the selected
//! slot 4 → 5.
//!
//! Not measured: Unbreaking on a shield and a shield breaking, which follow
//! the other items ([`durability`]), and whether an attack's own effect or
//! an arrow's potion reaches a player that blocked it (it does here).
//!
//! A blocked hit from an attacker holding an axe also disables the shield:
//! `PlayerStartItemCooldown` `minecraft:shield` for 100 ticks and the
//! `break` sound 0.745 above the player's feet; the hits after it land. These
//! values and the 14 wear of a vindicator's 13 come from the vindicator part
//! of the script, whose packets are not committed.

use bevy_ecs::prelude::*;
use glam::DVec3;
use unastar_data::actor_components::body::ActorDamageCause;

use crate::entity::components::{
    HeldSlot, MainInventory, OffhandSlot, PlayerState, Position, Rotation,
};
use crate::entity::mob::combat::Hit;
use crate::entity::mob::constants::SHIELD_ITEM;
use crate::entity::player_life::actor_data;
use crate::item::ItemStack;
use crate::item::cooldown::{self, Cooldown};
use crate::server::game::durability;

/// The shield's cooldown category.
const SHIELD_CATEGORY: &str = "minecraft:shield";
/// Ticks an axe disables a shield for (not in the committed capture).
pub const DISABLED_TICKS: u32 = 100;
/// The input of a sneak the shield blocks from. BDS let a hit after the sixth
/// land and blocked one after the eighth; the seventh was not captured.
pub const RAISE_INPUTS: u32 = 7;
/// Height of the disabling `break` sound above the feet (not in the
/// committed capture).
const BREAK_SOUND_HEIGHT: f64 = 0.745;

/// How long the player has been sneaking, or not any more.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SneakTicks {
    /// Consecutive server ticks it has been sneaking (one per input), this
    /// tick's input included.
    sneaking: u32,
    /// The same since its last sneak ended, up to 255.
    ended: u8,
}

impl SneakTicks {
    /// Sneaking for `ticks`.
    pub fn sneaking(ticks: u32) -> Self {
        Self {
            sneaking: ticks,
            ended: 0,
        }
    }
}

/// Whether BDS shows `TRANSITION_BLOCKING` on a player who sneaks, or sneaked
/// last, with a shield: in the first two inputs of the sneak and in the second one
/// after it (replayed by `shield_totem_tests.rs`). Without a shield the
/// flag stays from the first sneak on.
pub fn shows_transition(world: &World, player: Entity, sneaking: bool) -> bool {
    let ticks = world.get::<SneakTicks>(player).copied().unwrap_or_default();
    if sneaking {
        ticks.sneaking <= 2
    } else {
        ticks.ended == 2
    }
}

/// System: count each player's sneaking ticks after its input applied and
/// before anything in the tick can hit it.
pub fn count_sneak_ticks(
    mut commands: Commands,
    mut players: Query<(Entity, &PlayerState, Option<&mut SneakTicks>)>,
) {
    for (player, state, ticks) in &mut players {
        match (state.sneaking, ticks) {
            (true, Some(mut ticks)) => {
                *ticks = SneakTicks::sneaking(ticks.sneaking.saturating_add(1));
            }
            (true, None) => {
                commands.entity(player).insert(SneakTicks::sneaking(1));
            }
            (false, Some(mut ticks)) if ticks.ended < u8::MAX => {
                *ticks = SneakTicks {
                    sneaking: 0,
                    ended: ticks.ended + 1,
                };
            }
            _ => {}
        }
    }
}

/// Where a blocking shield is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShieldHand {
    Offhand,
    Main,
}

fn is_shield(stack: &ItemStack) -> bool {
    !stack.is_empty() && stack.item_id() == SHIELD_ITEM
}

/// Whether `player` holds a shield it could block with.
pub fn holds_shield(world: &World, player: Entity) -> bool {
    shield_hand(world, player).is_some()
}

fn shield_hand(world: &World, player: Entity) -> Option<ShieldHand> {
    if world
        .get::<OffhandSlot>(player)
        .is_some_and(|offhand| is_shield(&offhand.0))
    {
        return Some(ShieldHand::Offhand);
    }
    let slot = usize::from(world.get::<HeldSlot>(player)?.0);
    world
        .get::<MainInventory>(player)?
        .0
        .item(slot)
        .is_some_and(is_shield)
        .then_some(ShieldHand::Main)
}

/// Whether `player` is raising a usable shield.
pub fn blocking(world: &World, player: Entity) -> bool {
    world
        .get::<SneakTicks>(player)
        .is_some_and(|ticks| ticks.sneaking >= RAISE_INPUTS)
        && shield_hand(world, player).is_some()
        && !cooldown::cooling(world, player, SHIELD_CATEGORY)
}

/// Whether `from` is on the side `player` faces (horizontally).
fn in_front(world: &World, player: Entity, from: DVec3) -> bool {
    let (Some(at), Some(rotation)) = (
        world.get::<Position>(player).map(|p| p.0),
        world.get::<Rotation>(player),
    ) else {
        return false;
    };
    let yaw = f64::from(rotation.yaw).to_radians();
    // Yaw 0 looks south (+z), -90 east (+x).
    let facing = DVec3::new(-yaw.sin(), 0.0, yaw.cos());
    let towards = DVec3::new(from.x - at.x, 0.0, from.z - at.z);
    facing.dot(towards) > 0.0
}

/// The wear a blocked hit of `damage` (before difficulty scaling) costs the
/// shield.
pub fn block_wear(damage: f32) -> i32 {
    1 + damage.max(0.0).floor() as i32
}

/// Whether `player`'s shield stops `hit`.
pub fn stops(world: &World, player: Entity, hit: &Hit) -> bool {
    matches!(
        hit.cause,
        // A mace's smash is an attack too; its own cause is not measured.
        ActorDamageCause::EntityAttack
            | ActorDamageCause::Projectile
            | ActorDamageCause::MaceSmash
    ) && blocking(world, player)
        // Where the hit comes from: a projectile's impact, the attacker.
        && hit
            .knockback_from
            .or_else(|| world.get::<Position>(hit.attacker?).map(|p| p.0))
            .is_some_and(|from| in_front(world, player, from))
}

/// Block `hit` with `player`'s shield if it can: the shield wears, the
/// block sound plays, an attacker's axe disables the shield. Returns
/// whether the hit was blocked (then it deals nothing).
pub fn block(world: &mut World, player: Entity, hit: &Hit) -> bool {
    if !stops(world, player, hit) {
        return false;
    }
    let (Some(eyes), Some(hand)) = (
        world.get::<Position>(player).map(|p| p.0),
        shield_hand(world, player),
    ) else {
        return false;
    };
    let points = block_wear(hit.damage);
    match hand {
        ShieldHand::Offhand => wear_offhand(world, player, points),
        ShieldHand::Main => {
            durability::wear_held(world, player, points);
        }
    }
    actor_data::blocked_with_shield(world, player);
    crate::entity::mob::net::sound::play_level_sound(
        world,
        Some(player),
        eyes,
        "item.shield.block",
        -1,
    );
    if hit.cause == ActorDamageCause::EntityAttack
        && hit
            .attacker
            .is_some_and(|attacker| attacker_holds_axe(world, attacker))
    {
        cooldown::start(
            world,
            player,
            &Cooldown {
                category: SHIELD_CATEGORY.to_owned(),
                ticks: DISABLED_TICKS,
                attack: false,
            },
        );
        let feet = eyes - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
        crate::entity::mob::net::sound::play_level_sound(
            world,
            Some(player),
            feet + DVec3::Y * BREAK_SOUND_HEIGHT,
            "break",
            -1,
        );
    }
    true
}

fn attacker_holds_axe(world: &World, attacker: Entity) -> bool {
    crate::entity::mob::events::held_item(world, attacker)
        .or_else(|| crate::entity::mob::gear::mainhand(world, attacker))
        .and_then(ItemStack::item)
        .is_some_and(|entry| entry.has_tag("minecraft:is_axe"))
}

fn wear_offhand(world: &mut World, player: Entity, points: i32) {
    let Some(shield) = world.get::<OffhandSlot>(player).map(|o| o.0.clone()) else {
        return;
    };
    let Some(worn) = durability::wear(
        &shield,
        points,
        &mut world
            .get_resource_or_init::<crate::entity::EntityRandom>()
            .0,
    ) else {
        return;
    };
    let broke = worn.is_empty();
    if let Some(mut offhand) = world.get_mut::<OffhandSlot>(player) {
        offhand.0 = worn;
    }
    crate::server::game::inventory::send_offhand(world, player);
    if broke {
        durability::item_broke(world, player);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::mob::components::KnockbackPower;
    use crate::entity::mob::gear::{GearSlot, MobEquipment};
    use crate::item::enchant::{durability_damage, with_durability_damage};
    use crate::item::test_support::stack;
    use crate::server::game::capture_replay::{FEET, Replay};
    use jolyne::valentine::McpePacketData;

    fn axe_hit(attacker: Entity) -> Hit {
        Hit {
            damage: 13.0,
            cause: ActorDamageCause::EntityAttack,
            attacker: Some(attacker),
            by_player: false,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        }
    }

    /// The vindicator part of `scripts/items-6-shield.txt`, whose packets are
    /// not committed: its iron-axe hit on a blocking shield was blocked, wore
    /// it by 14 and disabled it for 100 ticks; its next hits landed.
    #[test]
    fn an_axe_disables_a_blocking_shield() {
        let mut h = Replay::new();
        let player = h.player;
        h.world().get_mut::<OffhandSlot>(player).unwrap().0 = stack(SHIELD_ITEM, 1);
        h.world()
            .entity_mut(player)
            .insert(SneakTicks::sneaking(RAISE_INPUTS));
        let mut equipment = MobEquipment::default();
        equipment.set(GearSlot::Mainhand, stack("minecraft:iron_axe", 1), false);
        // Two blocks east, in front of the player (facing east).
        let front = h
            .world()
            .spawn((Position(FEET + DVec3::new(2.0, 0.0, 0.0)), equipment))
            .id();
        assert!(block(h.world(), player, &axe_hit(front)));
        let offhand = h.world().get::<OffhandSlot>(player).unwrap().0.clone();
        assert_eq!(durability_damage(&offhand), 14);
        assert!(cooldown::cooling(h.world(), player, SHIELD_CATEGORY));
        assert!(!blocking(h.world(), player));
        assert!(!block(h.world(), player, &axe_hit(front)));
    }

    #[test]
    fn hits_from_behind_are_not_blocked() {
        let mut h = Replay::new();
        let player = h.player;
        h.world().get_mut::<OffhandSlot>(player).unwrap().0 = stack(SHIELD_ITEM, 1);
        h.world()
            .entity_mut(player)
            .insert(SneakTicks::sneaking(RAISE_INPUTS));
        let behind = h
            .world()
            .spawn(Position(FEET + DVec3::new(-2.0, 0.0, 0.0)))
            .id();
        assert!(!block(h.world(), player, &axe_hit(behind)));
        h.world()
            .entity_mut(player)
            .insert(SneakTicks::sneaking(RAISE_INPUTS - 1));
        let front = h
            .world()
            .spawn(Position(FEET + DVec3::new(2.0, 0.0, 0.0)))
            .id();
        assert!(!block(h.world(), player, &axe_hit(front)));
    }

    /// A shield worn past its durability by a blocked hit is gone from its
    /// hand with the item break sound, like any other item.
    #[test]
    fn a_breaking_shield_makes_the_break_sound() {
        let shield = stack(SHIELD_ITEM, 1);
        let spent =
            with_durability_damage(&shield, durability::max_durability(shield.item().unwrap()));
        for offhand in [true, false] {
            let mut h = Replay::new();
            let player = h.player;
            if offhand {
                h.world().get_mut::<OffhandSlot>(player).unwrap().0 = spent.clone();
            } else {
                h.put(0, spent.clone());
                h.select(0);
            }
            h.world()
                .entity_mut(player)
                .insert(SneakTicks::sneaking(RAISE_INPUTS));
            let front = h
                .world()
                .spawn(Position(FEET + DVec3::new(2.0, 0.0, 0.0)))
                .id();
            h.drain();
            assert!(block(h.world(), player, &axe_hit(front)));
            assert_eq!(shield_hand(h.world(), player), None, "offhand: {offhand}");
            let breaks = h
                .drain()
                .iter()
                .filter(|packet| {
                    matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                        if sound.sound_event == "break")
                })
                .count();
            assert_eq!(breaks, 1, "offhand: {offhand}");
        }
    }

    #[test]
    fn a_blocked_hit_wears_one_more_than_its_whole_points() {
        assert_eq!(block_wear(1.0), 2);
        assert_eq!(block_wear(4.0), 5);
        assert_eq!(block_wear(12.0), 13);
        assert_eq!(block_wear(13.0), 14);
        assert_eq!(block_wear(2.5), 3);
    }
}
