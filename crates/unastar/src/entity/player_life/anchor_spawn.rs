//! Respawn points that a respawn anchor set, as BDS 1.26.51 does them
//! (`docs/research/dimensions-bds-1.26.51.md`, Q9 and Q10):
//!
//! - a click on a charged anchor where anchors work
//!   (`DimensionRules::anchors`) makes the block the player's feet are in its
//!   point, in that dimension, in place of any bed's, with a sound and a grey
//!   message ([`set`]); another click on the same anchor does nothing;
//! - a respawn there takes one charge, with `respawn_anchor.deplete` in the
//!   middle of the anchor ([`deplete`]);
//! - an anchor that is gone or empty loses the point for good, before the
//!   player is sent anywhere ([`look_after`]): `SetSpawnPosition` with nothing
//!   in it, and `tile.respawn_anchor.notValid` once the player is back
//!   ([`tell_lost`]).
//!
//! The point itself is the player's [`PlayerSpawnPoint`], whose `bed` is the
//! anchor's block; [`AnchorSpawn`] says so and names the dimension, which is
//! where the player comes back wherever it died
//! (`dimension::travel::respawn_dimension`).
//!
//! Ours, not measured: an anchor whose column cannot be read counts as gone;
//! of two players the first gets the last charge; and one that leaves the
//! server dead pays its charge as it leaves ([`leaves`]). When the anchor is
//! not in memory then, it is saved at the world spawn and keeps its point.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::SetSpawnPositionPacket;
use jolyne::valentine::types::{DimensionType, EnumsSpawnPositionType};

use super::Dead;
use super::respawn::{
    PlayerSpawnPoint, feet_block, point_blocks, spawn_position_packet, standing_in,
};
use super::sleep::{send, text_object};
use crate::dimension::{Dimension, within};
use crate::entity::components::Position;
use crate::entity::mob::net::sound::play_level_sound;
use crate::server::game::respawn_anchor::{charge_at, spend_charge};
use crate::world::ecs::{ColumnRequest, request_column, world_to_chunk_coords};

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

/// The dead player has paid its anchor for the respawn to come.
#[derive(Component, Debug)]
pub struct AnchorPaid;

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
    if AnchorSpawn::of(world, player) == Some(spawn) {
        return;
    }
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
    let text = serde_json::json!({
        "rawtext": [{ "text": "\u{a7}7" }, { "translate": "tile.respawn_anchor.respawnSet" }]
    });
    send(world, player, text_object(text));
    play_level_sound(world, None, centre(anchor), SET_SOUND, -1);
}

/// What is known of the anchor that set a point.
enum Anchor {
    Loading,
    Holds,
    Gone,
}

/// The anchor at `anchor` of the current dimension, which set `point`. Asks
/// for the columns of both.
fn state(world: &mut World, point: &PlayerSpawnPoint, anchor: IVec3) -> Anchor {
    let columns = point_blocks(point)
        .into_iter()
        .map(|block| request_column(world, world_to_chunk_coords(block.x, block.z)))
        .fold(ColumnRequest::Loaded, Ord::max);
    match columns {
        ColumnRequest::Loading => Anchor::Loading,
        ColumnRequest::Loaded if charge_at(world, anchor).is_some_and(|left| left > 0) => {
            Anchor::Holds
        }
        ColumnRequest::Loaded | ColumnRequest::Failed => Anchor::Gone,
    }
}

/// Looks at the anchors the dead among `players` want to come back at, in
/// whichever dimension they are, and takes the points of those that are gone.
/// Returns the players whose anchor is not in memory yet.
pub(super) fn look_after(world: &mut World, players: &[Entity]) -> Vec<Entity> {
    let anchored: Vec<(Entity, PlayerSpawnPoint, AnchorSpawn)> = players
        .iter()
        .filter(|player| {
            world.get::<Dead>(**player).is_some() && world.get::<AnchorPaid>(**player).is_none()
        })
        .filter_map(|&player| {
            let point = *world.get::<PlayerSpawnPoint>(player)?;
            Some((player, point, AnchorSpawn::of(world, player)?))
        })
        .collect();
    let mut loading = Vec::new();
    for dimension in Dimension::ALL {
        let there: Vec<_> = anchored
            .iter()
            .filter(|(.., spawn)| spawn.dimension == dimension)
            .collect();
        if there.is_empty() {
            continue;
        }
        let states = within(world, dimension, |world| {
            let states = there
                .iter()
                .map(|(_, point, spawn)| state(world, point, spawn.anchor));
            states.collect::<Vec<_>>()
        });
        for ((player, ..), state) in there.into_iter().zip(states.unwrap_or_default()) {
            match state {
                Anchor::Loading => loading.push(*player),
                Anchor::Holds => {}
                Anchor::Gone => lose(world, *player),
            }
        }
    }
    loading
}

/// Whether the anchor `player` came back to in this dimension is spent by now
/// (someone else took the last charge); the point is gone then.
pub(super) fn spent(world: &mut World, player: Entity) -> bool {
    let anchor = AnchorSpawn::here(world, player);
    let Some(anchor) = anchor.filter(|_| world.get::<AnchorPaid>(player).is_none()) else {
        return false;
    };
    let spent = charge_at(world, anchor).is_none_or(|left| left <= 0);
    if spent {
        lose(world, player);
    }
    spent
}

/// `player`'s point is gone with its anchor.
fn lose(world: &mut World, player: Entity) {
    let mut entity = world.entity_mut(player);
    entity.remove::<(PlayerSpawnPoint, AnchorSpawn)>();
    entity.insert(AnchorLost);
    let nowhere = IVec3::splat(i32::MIN);
    let packet = SetSpawnPositionPacket {
        dimensiontype: DimensionType { value: NOWHERE },
        ..spawn_position_packet(EnumsSpawnPositionType::Playerrespawn, nowhere, None)
    };
    send(world, player, packet);
}

/// `players` leave the server. A dead one is saved where it comes back, and
/// that is at its anchor only if it has paid for it ([`saves_elsewhere`]): it
/// pays now if the anchor is in memory, or loses the point with an anchor that
/// is gone. Everybody at once at a server stop, before the chunks are written.
/// A second call changes nothing.
pub(crate) fn leaves(world: &mut World, players: &[Entity]) {
    look_after(world, players);
    for &player in players {
        if world.get::<Dead>(player).is_none() || world.get::<AnchorPaid>(player).is_some() {
            continue;
        }
        let Some(spawn) = AnchorSpawn::of(world, player) else {
            continue;
        };
        if within(world, spawn.dimension, |world| pay(world, spawn.anchor)) == Some(true) {
            world.entity_mut(player).insert(AnchorPaid);
        }
    }
}

/// Whether a record of the dead `player` must not put it at its anchor, which
/// it has not paid: it is saved at the world spawn then and keeps the point for
/// its next death. So it is for every record, an autosave's too, that nobody
/// comes back for nothing.
pub(super) fn saves_elsewhere(world: &World, player: Entity) -> bool {
    AnchorSpawn::of(world, player).is_some() && world.get::<AnchorPaid>(player).is_none()
}

/// Takes a charge from the anchor at `anchor`; whether it had one.
fn pay(world: &mut World, anchor: IVec3) -> bool {
    let paid = charge_at(world, anchor).is_some_and(|left| left > 0);
    if paid {
        // BDS sounds it before the block changes (`testdata/bds-deaths.jsonl`).
        play_level_sound(world, None, centre(anchor), DEPLETE_SOUND, -1);
        spend_charge(world, anchor);
    }
    paid
}

/// `player` comes back at its anchor, which has one charge less for it.
pub(super) fn deplete(world: &mut World, player: Entity) {
    if world.entity_mut(player).take::<AnchorPaid>().is_some() {
        return;
    }
    if let Some(anchor) = AnchorSpawn::here(world, player) {
        pay(world, anchor);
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
