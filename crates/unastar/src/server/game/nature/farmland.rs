//! Farmland and dirt paths that turn back to dirt: under a solid block, and
//! farmland under who falls on it.
//!
//! BDS 1.26.51 (`block_updates/support.json`): both are dirt at the first change
//! beside them once a stone lies on them. That a fall tramples farmland, and
//! whose, is Java Edition's rule, not measured on BDS; that a player also needs
//! the right to build there is ours. Dirt is a sixteenth higher than farmland, so
//! whoever stands on it when it turns is lifted ([`lift`]).

use bevy_ecs::prelude::{Entity, With, Without, World};
use glam::{DVec3, IVec3};
use rand::Rng;

use crate::entity::EntityRandom;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{GameMode, PhysicsBody, Player, Position};
use crate::entity::mob::constants::{PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
use crate::entity::mob::state::Dead;
use crate::entity::riding::Riding;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::move_aabb;
use crate::registry::block::{BlockEntry, BlockId};
use crate::registry::collision::Aabb;
use crate::server::game::blocks::set_block;
use crate::server::game::client_packets::permissions::{Ability, may};
use crate::server::game::item_use::{TeleportCause, teleport};
use crate::world::rules::GameRules;

/// A fall of this many blocks never tramples; each block more adds its share to
/// the chance.
const SAFE_FALL: f64 = 0.5;
/// Bodies of no more than this volume are too light.
const LIGHT: f64 = 0.512;
/// The top of farmland in its block.
const TOP: f64 = 15.0 / 16.0;
/// How far below that top feet still stand on it.
const TOLERANCE: f64 = 1.0e-3;

fn dirt(blocks: &impl BlockSource) -> Option<u32> {
    blocks
        .registry()
        .get(BlockId::DIRT.0)
        .map(|dirt| dirt.default_state_id)
}

/// The blocks BDS was seen turning a path to dirt with that are not solid all
/// over; a pressure plate, a door, a turtle egg and a lantern leave it.
fn covers_path(above: &BlockEntry) -> bool {
    let id = above.string_id.as_str();
    matches!(
        above.block_id(),
        BlockId::STANDING_BANNER | BlockId::CAKE | BlockId::DRIED_GHAST | BlockId::SNIFFER_EGG
    ) || id.ends_with("standing_sign")
}

/// The dirt that the farmland or path `entry` at `pos` becomes at a change
/// beside it, if a solid block lies on it.
pub(crate) fn covered(blocks: &impl BlockSource, pos: IVec3, entry: &BlockEntry) -> Option<u32> {
    if !matches!(entry.block_id(), BlockId::FARMLAND | BlockId::GRASS_PATH) {
        return None;
    }
    let above = blocks.block_at(pos + IVec3::Y)?;
    blocks
        .registry()
        .get_by_runtime_id(above)
        .is_some_and(|above| {
            // A path goes under a sign, a cake or an egg too, farmland does not
            // (`measured/block_surroundings.json`).
            above.data.blocks_motion
                && (above.data.solid
                    || entry.block_id() == BlockId::GRASS_PATH && covers_path(above))
        })
        .then(|| dirt(blocks))
        .flatten()
}

/// `actor` landed with its feet at `feet` after falling `fallen` blocks.
pub(crate) fn land(world: &mut World, actor: Entity, feet: DVec3, fallen: f64) {
    if fallen <= SAFE_FALL || !feet.is_finite() {
        return;
    }
    let pos = (feet - DVec3::Y * 0.01).floor().as_ivec3();
    let farmland = world
        .block_at(pos)
        .is_some_and(|state| world.registry().is(state, BlockId::FARMLAND));
    if !farmland || !tramples(world, actor, pos) {
        return;
    }
    let roll = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .r#gen::<f64>();
    if roll < fallen - SAFE_FALL
        && let Some(dirt) = dirt(&*world)
    {
        set_block(world, pos, dirt, false);
        crate::server::game::vibration::at_block(
            world,
            pos,
            crate::server::game::vibration::GameEvent::BlockChange,
            Some(actor),
        );
        lift(world, pos);
    }
}

/// The farmland at `pos` became a full block: who stands on it goes up with its
/// top, as far as there is room. A rider goes with its mount.
pub(crate) fn lift(world: &mut World, pos: IVec3) {
    let min = pos.as_dvec3();
    let stands = |body: &Aabb| {
        (min.y + TOP - TOLERANCE..min.y + 1.0).contains(&body.min.y)
            && body.min.x < min.x + 1.0
            && body.max.x > min.x
            && body.min.z < min.z + 1.0
            && body.max.z > min.z
    };
    let mut bodies = world.query_filtered::<(Entity, &Position, &PhysicsBody), Without<Player>>();
    let bodies = bodies.iter(world).filter(|(_, _, body)| body.collides);
    let actors = bodies.map(|(actor, at, body)| {
        let body = Aabb::from_feet(at.0, body.width, body.height);
        (actor, body, false)
    });
    let mut standing: Vec<_> = actors.filter(|(_, body, _)| stands(body)).collect();
    let mut players = world
        .query_filtered::<(Entity, &Position), (With<Player>, Without<Dead>, Without<Riding>)>();
    let players = players.iter(world).map(|(player, eyes)| {
        let feet = eyes.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
        let body = Aabb::from_feet(feet, PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT);
        (player, body, true)
    });
    standing.extend(players.filter(|(_, body, _)| stands(body)));
    for (actor, body, is_player) in standing {
        // The new block itself holds nobody back: they are in it already.
        let up = DVec3::Y * (min.y + 1.0 - body.min.y);
        let feet = body.feet() + move_aabb(&*world, body, up, 0.0, false).moved;
        if is_player {
            // Its client may see the block rise around it: told where it stands.
            teleport(world, actor, feet, TeleportCause::Dismount);
        } else if let Some(mut position) = world.get_mut::<Position>(actor) {
            position.0 = feet;
        }
    }
}

/// Whether `actor` tramples the farmland at `pos`: a player, in creative too,
/// where it may build.
fn tramples(world: &World, actor: Entity, pos: IVec3) -> bool {
    if world.get::<Player>(actor).is_some() {
        return world.get::<Dead>(actor).is_none()
            && world
                .get::<GameMode>(actor)
                .is_none_or(|mode| *mode != GameMode::Spectator)
            && may(world, actor, Ability::Build)
            && super::zones::may_change(world, actor, pos);
    }
    world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.mob_griefing)
        && world
            .get::<PhysicsBody>(actor)
            .is_some_and(|body| body.width * body.width * body.height > LIGHT)
}
