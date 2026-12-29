//! Cushions: the actor somebody sits on, and its sixteen items.
//!
//! The pack gives a cushion its box, its seat and its colour (`minecraft:variant`,
//! numbered by the resource pack's render controller, [`COLOURS`]). It has no
//! gravity and no body for others to meet (BDS 1.26.51's summon,
//! `bds-extractor/captures/1.26.51/operator/summons/cushion.bin`).
//!
//! Provisional, no recording shows one used: it is laid on top of the clicked
//! block, turned so that who sits on it looks the way its owner looked; any hit
//! that does damage breaks it into its item, which a creative player's hit, fire,
//! an explosion and `/kill` do not leave; and it plays the sounds the resource pack
//! has for it (`spawn`, `mount`, `dismount`, `death`).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use tracing::warn;
use unastar_data::actor_components::body::ActorDamageCause as Cause;
use unastar_data::actor_identifiers::ActorType;

use crate::entity::components::{GameMode, Position, Rotation};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::combat::Hit;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::persistence::mark_exchanged;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::collides_with_blocks;
use crate::entity::vehicle::place::authored_box;
use crate::entity::{riding, spawn_item_drop};
use crate::registry::collision::{Aabb, block_collision_boxes};
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::server::game::placement::obstructed;
use crate::server::game::world_stack;
use crate::world::rules::GameRules;

/// The native actor this module runs.
pub(crate) const CUSHION: ActorType = ActorType::Cushion;

/// The items by variant: the order of the textures in the vanilla resource pack's
/// `render_controllers/cushion.render_controllers.json`.
const COLOURS: [&str; 16] = [
    "minecraft:black_cushion",
    "minecraft:red_cushion",
    "minecraft:green_cushion",
    "minecraft:brown_cushion",
    "minecraft:blue_cushion",
    "minecraft:purple_cushion",
    "minecraft:cyan_cushion",
    "minecraft:light_gray_cushion",
    "minecraft:gray_cushion",
    "minecraft:pink_cushion",
    "minecraft:lime_cushion",
    "minecraft:yellow_cushion",
    "minecraft:light_blue_cushion",
    "minecraft:magenta_cushion",
    "minecraft:orange_cushion",
    "minecraft:white_cushion",
];

/// Room between a cushion and the blocks around it.
const TOLERANCE: f64 = 1.0e-6;

/// A cushion.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cushion;

/// The flag BDS 1.26.51's summon has beyond the definition's.
pub(crate) fn mark(flags: &mut ActorFlags) {
    flags
        .update(actor_flags::DOES_SERVER_AUTH_ONLY_DISMOUNT, true)
        .expect("catalogue flag index");
}

fn variant_of(item: &str) -> Option<usize> {
    COLOURS.iter().position(|colour| *colour == item)
}

/// Whether `item` is a cushion.
pub(crate) fn places(item: &str) -> bool {
    variant_of(item).is_some()
}

/// `player` lays `item` on top of the block `base`. Whether there is one now.
pub(crate) fn place_on(world: &mut World, player: Entity, item: &str, base: IVec3) -> bool {
    let (Some(variant), Some((width, height)), Some(state)) = (
        variant_of(item),
        authored_box(world, CUSHION.name()),
        world.block_at(base),
    ) else {
        return false;
    };
    let mut boxes = Vec::new();
    block_collision_boxes(state, &mut boxes);
    let Some(top) = boxes.iter().map(|shape| shape.max.y).reduce(f64::max) else {
        return false;
    };
    let feet = base.as_dvec3() + DVec3::new(0.5, top, 0.5);
    let room = Aabb::from_feet(feet, width, height).inflate(DVec3::splat(-TOLERANCE));
    let cell = room.min.floor().as_ivec3();
    if world.block_at(cell).is_none()
        || collides_with_blocks(&*world, room)
        || obstructed(world, &[room])
    {
        return false;
    }
    let view = world
        .get::<Rotation>(player)
        .map_or(0.0, |rotation| rotation.yaw);
    // The seat turns its rider by -90 degrees (`rotate_rider_by`).
    let yaw = (((view + 90.0) / 90.0).round() * 90.0).rem_euclid(360.0);
    let cushion = match spawn_mob(world, CUSHION.name(), feet, yaw, SpawnCause::Spawned) {
        Ok(cushion) => cushion,
        Err(error) => {
            warn!(%error, "a cushion could not be laid");
            return false;
        }
    };
    if let Some(mut data) = world.get_mut::<EntityMetadata>(cushion) {
        data.set_int(ids::VARIANT, variant as i32);
    }
    // It is saved in the same tick as whoever gave the item for it.
    mark_exchanged(world, cushion);
    sound(world, cushion, "spawn");
    true
}

/// `cushion` makes its `event`'s sound, if it is one.
pub(crate) fn sound(world: &World, cushion: Entity, event: &str) {
    if world.get::<Cushion>(cushion).is_some()
        && let Some(feet) = world.get::<Position>(cushion).map(|position| position.0)
    {
        play_level_sound(world, Some(cushion), feet, event, -1);
    }
}

/// `hit` lands on `actor`: `true` for a cushion, which may be gone after it.
pub(crate) fn strike(world: &mut World, actor: Entity, hit: &Hit) -> bool {
    if world.get::<Cushion>(actor).is_none() {
        return false;
    }
    // Nothing takes no damage; not a number compares with nothing.
    if hit.damage.is_nan() || hit.damage <= 0.0 {
        return true;
    }
    let player = hit.attacker.filter(|_| hit.by_player);
    if player.is_some_and(|player| !may(world, player, Ability::Mine)) {
        return true;
    }
    let creative = player
        .and_then(|player| world.get::<GameMode>(player))
        .is_some_and(|mode| *mode == GameMode::Creative);
    // Also when a player lit the TNT.
    let burnt = matches!(
        hit.cause,
        Cause::Override
            | Cause::Void
            | Cause::SelfDestruct
            | Cause::BlockExplosion
            | Cause::EntityExplosion
            | Cause::Fire
            | Cause::FireTick
            | Cause::Lava
    );
    shatter(world, actor, !burnt && !creative);
    true
}

/// Take `cushion` out of the world: who sits on it gets up and, with `item`, its
/// item falls once, unless `doEntityDrops` is off.
pub(crate) fn shatter(world: &mut World, cushion: Entity, item: bool) {
    riding::let_off(world, cushion);
    let Some(feet) = world.get::<Position>(cushion).map(|position| position.0) else {
        return;
    };
    sound(world, cushion, "death");
    let item = item
        && world
            .get_resource::<GameRules>()
            .is_none_or(GameRules::drops_entities);
    let colour = world
        .get::<EntityMetadata>(cushion)
        .and_then(|data| appearance_id(data, ids::VARIANT))
        .and_then(|variant| COLOURS.get(usize::try_from(variant).ok()?));
    let stack = colour
        .filter(|_| item)
        .and_then(|colour| world_stack(world, colour, 1));
    world.despawn(cushion);
    if let Some(stack) = stack {
        spawn_item_drop(world, feet, stack, None);
    }
}

#[cfg(test)]
mod tests {
    use super::COLOURS;

    /// The variants are numbered as the vanilla client draws them.
    #[test]
    fn colours_are_in_the_order_of_the_resource_pack() {
        let path=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../unastar-data/data/vanilla_bp/resource_pack/render_controllers/cushion.render_controllers.json");
        if !path.exists() {
            eprintln!("missing fixture: {}", path.display());
            return;
        }
        let controllers: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let controller = &controllers["render_controllers"]["controller.render.cushion"];
        let textures: Vec<String> = controller["arrays"]["textures"]["Array.skins"]
            .as_array()
            .unwrap()
            .iter()
            .map(|texture| {
                let colour = texture.as_str().unwrap().strip_prefix("Texture.").unwrap();
                format!("minecraft:{colour}_cushion")
            })
            .collect();
        assert_eq!(textures, COLOURS);
    }
}
