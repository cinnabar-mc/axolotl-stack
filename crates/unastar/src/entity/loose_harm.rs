//! What ends dropped items and experience orbs before their time: fire, lava,
//! cacti, explosions and lightning.
//!
//! Both have [`HEALTH`] points, which nothing gives back, and no hurt timer.
//! The item registry says which items fire and lava spare (netherite) and which
//! explosions do (the nether star). BDS 1.26.51 kept netherite in lava for the
//! whole 100 ticks it was watched
//! (`entity/systems/testdata/bds-1.26.51-motion.json`); how fast anything else
//! goes is not measured, so the damage is Java Edition's.
//!
//! A shulker box or bundle that ends this way spills what it holds, which the
//! same fire then burns.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use zuri_nbt::NBTTag;

use crate::entity::components::{DroppedItem, ItemEntityStack, PhysicsBody, Position};
use crate::entity::item_drop::spawn_item_drop;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::player_life::constants::{BURNING_BLOCKS, CACTUS_DAMAGE};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::living_liquid;
use crate::entity::xp_orb::XpOrb;
use crate::item::ItemStack;
use crate::item::bundle;
use crate::item::enchant::item_tag;
use crate::registry::block::{BlockId, LiquidKind};
use crate::registry::collision::Aabb;
use crate::registry::item::ItemEntry;
use crate::server::game::types::{BlockRegistryResource, ItemRegistryResource};
use crate::world::chunk::blocks::AIR;

/// The health of an orb (its pack definition) and of an item (every item BDS
/// saved).
const HEALTH: f32 = 5.0;
/// What lava deals in a tick.
const LAVA_DAMAGE: f32 = 4.0;
/// How far inside its box an actor must be in a block to be in it.
const TOUCH: f64 = 0.001;
/// The most stacks a shulker box holds: a list with more is no vanilla box.
const BOX_SLOTS: usize = 27;

/// What hurts an item or orb.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Harm {
    Fire,
    Lava,
    Blast,
    Other,
}

/// The damage an item or orb has taken.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[component(storage = "SparseSet")]
pub struct LooseWear(f32);

/// The stacks that ended, without what they held, for the count of all items.
#[cfg(test)]
#[derive(Resource, Default)]
pub(crate) struct Destroyed(pub(crate) Vec<ItemStack>);

/// The dropped items and orbs.
pub(crate) type Loose = Or<(With<DroppedItem>, With<XpOrb>)>;

fn resists(item: &ItemEntry, harm: Harm) -> bool {
    match harm {
        Harm::Fire | Harm::Lava => {
            item.data().fire_resistant || item.components().fire_resistant == Some(true)
        }
        Harm::Blast => !item.data().explodable,
        Harm::Other => false,
    }
}

/// Hurt the item or orb `actor`; whether that was its end.
pub(crate) fn hurt(world: &mut World, actor: Entity, damage: f32, harm: Harm) -> bool {
    let spared = world
        .get::<ItemEntityStack>(actor)
        .and_then(|stack| stack.0.item())
        .is_some_and(|item| resists(item, harm));
    if damage <= 0.0 || spared || world.get_entity(actor).is_err() {
        return false;
    }
    let worn = world.get::<LooseWear>(actor).map_or(0.0, |worn| worn.0) + damage;
    if worn < HEALTH {
        world.entity_mut(actor).insert(LooseWear(worn));
        return false;
    }
    let held = world
        .get::<ItemEntityStack>(actor)
        .map(|stack| held_by(world, &stack.0))
        .unwrap_or_default();
    #[cfg(test)]
    if let Some(stack) = world.get::<ItemEntityStack>(actor).cloned()
        && let Some(mut destroyed) = world.get_resource_mut::<Destroyed>()
    {
        destroyed.0.push(stack.0);
    }
    let at = world.get::<Position>(actor).map(|position| position.0);
    world.despawn(actor);
    if let Some(at) = at {
        for stack in held {
            spawn_item_drop(world, at, stack, None);
        }
    }
    true
}

/// What the shulker box or bundle `stack` holds.
fn held_by(world: &World, stack: &ItemStack) -> Vec<ItemStack> {
    let (Some(items), Some(blocks)) = (
        world.get_resource::<ItemRegistryResource>(),
        world.get_resource::<BlockRegistryResource>(),
    ) else {
        return Vec::new();
    };
    if bundle::is_bundle(stack) {
        let mut held = bundle::contents(stack, &items.0, &blocks.0).unwrap_or_default();
        held.retain(|stack| !stack.is_empty());
        return held;
    }
    if !crate::block_entity::is_shulker_box(stack.item_id()) {
        return Vec::new();
    }
    let tag = item_tag(stack);
    let Some(NBTTag::List(list)) = tag.as_ref().and_then(|tag| tag.0.get("Items")) else {
        return Vec::new();
    };
    list.0
        .iter()
        .take(BOX_SLOTS)
        .filter_map(|entry| match entry {
            NBTTag::Compound(entry) => {
                crate::block_entity::item_from_nbt(entry, &items.0, &blocks.0)
            }
            _ => None,
        })
        .collect()
}

/// What the blocks around a body with box `aabb` deal it this tick.
fn touched(world: &World, aabb: Aabb) -> Option<(f32, Harm)> {
    let min = (aabb.min + DVec3::splat(TOUCH)).floor().as_ivec3();
    let max = (aabb.max - DVec3::splat(TOUCH)).floor().as_ivec3();
    let (mut fire, mut cactus, mut anything) = (0.0_f32, false, false);
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                let state = world.block_at(IVec3::new(x, y, z));
                let Some(state) = state.filter(|state| *state != *AIR) else {
                    continue;
                };
                anything = true;
                let Some(entry) = world.registry().get_by_runtime_id(state) else {
                    continue;
                };
                cactus |= entry.block_id() == BlockId::CACTUS;
                let burns = BURNING_BLOCKS
                    .iter()
                    .find(|(name, _)| *name == entry.string_id);
                fire = fire.max(burns.map_or(0.0, |(_, damage)| *damage));
            }
        }
    }
    // Most lie in air.
    if !anything {
        return None;
    }
    if living_liquid(world, aabb) == Some(LiquidKind::Lava) {
        Some((LAVA_DAMAGE, Harm::Lava))
    } else if fire > 0.0 {
        Some((fire, Harm::Fire))
    } else {
        cactus.then_some((CACTUS_DAMAGE, Harm::Other))
    }
}

/// System (exclusive, after they moved): fire, lava and cacti hurt the items and
/// orbs in them. What lava ends is heard to.
#[allow(clippy::type_complexity)]
pub(crate) fn wear_loose(
    world: &mut World,
    loose: &mut QueryState<(Entity, &Position, &PhysicsBody), Loose>,
    mut due: Local<Vec<(Entity, DVec3, f32, Harm)>>,
) {
    due.extend(loose.iter(world).filter_map(|(actor, position, body)| {
        let aabb = Aabb::from_feet(position.0, body.width, body.height);
        touched(world, aabb).map(|(damage, harm)| (actor, position.0, damage, harm))
    }));
    for (actor, at, damage, harm) in due.drain(..) {
        if hurt(world, actor, damage, harm) && harm == Harm::Lava {
            play_level_sound(world, None, at, "fizz", -1);
        }
    }
}

/// The items and orbs with their feet in the box from `low` to `high`.
pub(crate) fn within(world: &mut World, low: DVec3, high: DVec3) -> Vec<Entity> {
    let mut loose = world.query_filtered::<(Entity, &Position), Loose>();
    loose
        .iter(world)
        .filter(|(_, feet)| feet.0.cmpge(low).all() && feet.0.cmple(high).all())
        .map(|(actor, _)| actor)
        .collect()
}
