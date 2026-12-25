//! Respawn points that a respawn anchor set, as BDS 1.26.51 does them
//! (`docs/research/dimensions-bds-1.26.51.md`, Q10):
//!
//! - a click on a charged anchor where anchors work
//!   (`DimensionRules::anchors`) makes the block the player's feet are in its
//!   point, in that dimension, in place of any bed's ([`set`]);
//! - a respawn there takes one charge, with `respawn_anchor.deplete` in the
//!   middle of the anchor ([`deplete`]);
//! - an anchor that is gone or empty loses the point for good ([`check`]):
//!   `SetSpawnPosition` with nothing in it, and
//!   `tile.respawn_anchor.notValid` once the player is back ([`tell_lost`]).
//!
//! The point itself is the player's [`PlayerSpawnPoint`], whose `bed` is the
//! anchor's block; [`AnchorSpawn`] says so and names the dimension. The saved
//! player has no room for that yet, so an anchor's point is lost with the
//! session.
//!
//! Provisional: the message and the sound of a point that is new. No click on
//! an anchor in the Nether is captured but for its `SetSpawnPosition`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{DimensionType, EnumsSpawnPositionType};
use jolyne::valentine::{McpePacket, SetSpawnPositionPacket};

use super::respawn::{PlayerSpawnPoint, feet_block, spawn_position_packet, standing_in};
use super::sleep::{send, text_object};
use crate::dimension::Dimension;
use crate::entity::components::Position;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::systems::BlockSource;
use crate::server::game::respawn_anchor::{charge_at, spend_charge};

const SET_SOUND: &str = "respawn_anchor.set_spawn";
const DEPLETE_SOUND: &str = "respawn_anchor.deplete";
/// The dimension of a spawn point that is none.
const NOWHERE: i32 = 3;

/// The player's respawn point is a respawn anchor's.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnchorSpawn {
    pub anchor: IVec3,
    /// Where the anchor is, and the player comes back.
    pub dimension: Dimension,
}

impl AnchorSpawn {
    /// The anchor of `player`'s respawn point, unless something else has set
    /// the point since.
    pub fn of(world: &World, player: Entity) -> Option<Self> {
        let spawn = *world.get::<Self>(player)?;
        let point = world.get::<PlayerSpawnPoint>(player)?;
        (point.bed == Some(spawn.anchor)).then_some(spawn)
    }

    /// [`Self::of`], if the anchor is in the dimension `world` is.
    fn here(world: &World, player: Entity) -> Option<IVec3> {
        Self::of(world, player)
            .filter(|spawn| spawn.dimension == Dimension::of(world))
            .map(|spawn| spawn.anchor)
    }
}

/// The player's point is lost, and it has not been told yet.
#[derive(Component, Debug)]
pub struct AnchorLost;

fn centre(pos: IVec3) -> DVec3 {
    pos.as_dvec3() + DVec3::splat(0.5)
}

/// The charged anchor at `anchor` becomes `player`'s respawn point.
pub(crate) fn set(world: &mut World, player: Entity, anchor: IVec3) {
    let Some(position) = world.get::<Position>(player).map(|position| position.0) else {
        return;
    };
    let spawn = AnchorSpawn {
        anchor,
        dimension: Dimension::of(world),
    };
    let new = AnchorSpawn::of(world, player) != Some(spawn);
    let block = feet_block(position);
    let point = PlayerSpawnPoint {
        position: standing_in(block),
        bed: Some(anchor),
    };
    world.entity_mut(player).insert((point, spawn));
    let packet = SetSpawnPositionPacket {
        dimensiontype: DimensionType {
            value: spawn.dimension.wire(),
        },
        ..spawn_position_packet(EnumsSpawnPositionType::Playerrespawn, block, Some(anchor))
    };
    send(world, player, packet);
    if new {
        play_level_sound(world, None, centre(anchor), SET_SOUND, -1);
        let text = serde_json::json!({
            "rawtext": [{ "text": "\u{a7}7" }, { "translate": "tile.respawn_anchor.respawnSet" }]
        });
        send(world, player, text_object(text));
    }
}

/// Before `player` respawns: whether its point is an anchor's of this
/// dimension. One that is gone or empty takes the point with it. The anchor's
/// column has to be in memory (`respawn::apply_respawn_requests` waits for
/// it): an anchor that cannot be looked at counts as there.
pub(super) fn check(world: &mut World, player: Entity) -> bool {
    let Some(anchor) = AnchorSpawn::here(world, player) else {
        return false;
    };
    if world.block_at(anchor).is_none() || charge_at(world, anchor).is_some_and(|left| left > 0) {
        return true;
    }
    let mut entity = world.entity_mut(player);
    entity.remove::<(PlayerSpawnPoint, AnchorSpawn)>();
    entity.insert(AnchorLost);
    let nowhere = IVec3::splat(i32::MIN);
    let packet = SetSpawnPositionPacket {
        dimensiontype: DimensionType { value: NOWHERE },
        ..spawn_position_packet(EnumsSpawnPositionType::Playerrespawn, nowhere, None)
    };
    send(world, player, packet);
    true
}

/// `player` comes back at its anchor, which has one charge less for it.
pub(super) fn deplete(world: &mut World, player: Entity) {
    let Some(anchor) = AnchorSpawn::here(world, player) else {
        return;
    };
    if spend_charge(world, anchor) {
        play_level_sound(world, None, centre(anchor), DEPLETE_SOUND, -1);
    }
}

/// `player` is back: tell it that its anchor was not there.
pub(super) fn tell_lost(world: &mut World, player: Entity) {
    if world.entity_mut(player).take::<AnchorLost>().is_some() {
        let text = serde_json::json!({
            "rawtext": [{ "translate": "tile.respawn_anchor.notValid" }]
        });
        send(world, player, text_object(text));
    }
}
