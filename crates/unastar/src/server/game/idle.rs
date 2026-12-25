//! Kicks players who do nothing for `server.player_idle_timeout` minutes
//! (BDS's `player-idle-timeout`).
//!
//! Provisional: what BDS counts as doing something is not measured. Here it is
//! turning, moving by the player's own keys, jumping, and starting or ending a
//! sneak; being pushed or carried is not.

use std::time::Duration;

use bevy_ecs::prelude::*;
use jolyne::valentine::types::{DisconnectPacketMessages, EnumsConnectionDisconnectFailReason};
use tracing::info;

use super::types::ServerConfigResource;
use crate::command::exec::{Kicked, kick_player};
use crate::ecs::resources::{RealTime, TickCounter};
use crate::entity::components::{Player, PlayerInput, PlayerName, Rotation};

/// Ticks between two looks at the players.
const EVERY: u64 = 20;
/// The client's `disconnectionScreen.body.idleTooLong` text.
const MESSAGE: &str = "You have been idle for too long.";

/// When a player last did something, and what it held then.
#[derive(Component, Debug, Clone, Copy)]
pub struct LastActive {
    at: Duration,
    /// Yaw and pitch, as bits.
    turned: [u32; 2],
    sneaking: bool,
}

type Players = QueryState<
    (
        Entity,
        &'static PlayerInput,
        &'static Rotation,
        Option<&'static mut LastActive>,
    ),
    (With<Player>, Without<Kicked>),
>;

/// Exclusive system, once a second; without a timeout it does nothing.
pub fn kick_idle_players(world: &mut World, players: &mut Players) {
    let minutes = world
        .resource::<ServerConfigResource>()
        .0
        .player_idle_timeout;
    if minutes == 0
        || !world
            .resource::<TickCounter>()
            .current
            .is_multiple_of(EVERY)
    {
        return;
    }
    let now = world.resource::<RealTime>().now();
    let timeout = Duration::from_secs(u64::from(minutes) * 60);
    let (mut new, mut idle) = (Vec::new(), Vec::new());
    for (player, input, rotation, last) in players.iter_mut(world) {
        let active = LastActive {
            at: now,
            turned: [rotation.yaw.to_bits(), rotation.pitch.to_bits()],
            sneaking: input.sneaking,
        };
        let walks = input.move_x.abs() > 0.0 || input.move_z.abs() > 0.0 || input.jumping;
        match last {
            None => new.push((player, active)),
            Some(mut last)
                if walks || last.turned != active.turned || last.sneaking != active.sneaking =>
            {
                *last = active;
            }
            Some(last) if now.saturating_sub(last.at) >= timeout => idle.push(player),
            Some(_) => {}
        }
    }
    for (player, active) in new {
        world.entity_mut(player).insert(active);
    }
    for player in idle {
        let name = world.get::<PlayerName>(player).map(|name| name.0.as_str());
        info!(player = name, minutes, "Kicked for doing nothing");
        kick_player(
            world,
            player,
            EnumsConnectionDisconnectFailReason::Kickedforidle,
            DisconnectPacketMessages {
                message: MESSAGE.into(),
                filtered_message: "".into(),
            },
        );
    }
}
