//! `/kick <name> <reason>`.
//!
//! Measured on BDS 1.26.51: the kicked player gets `Disconnect` with reason
//! `Kicked` and the given reason as its message; a name nobody has answers
//! `commands.generic.noTargetMatch` followed by `commands.kick.not.found
//! [name]`.

use crate::command::prelude::*;
use crate::entity::components::PlayerSession;
use jolyne::valentine::types::{
    DisconnectPacketMessages, DisconnectPacketMessagesUnion, EnumsConnectionDisconnectFailReason,
};
use jolyne::valentine::{DisconnectPacket, McpePacket};

overloads! {
    pub enum KickArgs for "kick" {
        0 => Kick { name: Target, reason: Message },
    }
}

/// A kicked player: gone for everything that follows in the tick (BDS sends
/// it no more command broadcasts), until the network drops its session. Its
/// packets are not read any more, what it had queued does not run, and it has
/// no rights that something scheduled could use.
#[derive(bevy_ecs::prelude::Component, Debug, Clone, Copy)]
pub struct Kicked;

/// Kicks `player`: a `Disconnect` with `reason` and `messages`, and
/// [`Kicked`]. Every kick goes through here. Whether there is such a player.
pub(crate) fn kick_player(
    world: &mut World,
    player: Entity,
    reason: EnumsConnectionDisconnectFailReason,
    messages: DisconnectPacketMessages,
) -> bool {
    let Some(session) = world.get::<PlayerSession>(player) else {
        return false;
    };
    let _ = session.send(McpePacket::from(DisconnectPacket {
        reason,
        messages: DisconnectPacketMessagesUnion::DisconnectPacketMessages(messages),
    }));
    world.entity_mut(player).insert(Kicked);
    true
}

pub fn run(ctx: &mut CommandContext<'_>, args: KickArgs) -> CommandResult {
    let KickArgs::Kick { name, reason } = args;
    let players = match ctx.players(Some(&name)) {
        Ok(players) => players,
        Err(mut output) => {
            if let (Target::Name(name), [first]) = (&name, output.messages.as_slice())
                && first.key == "commands.generic.noTargetMatch"
            {
                output.add_failure("commands.kick.not.found", vec![name.clone()]);
            }
            return Err(output);
        }
    };
    let names = ctx.names(&players);
    let kicks_source = ctx.source.actor().is_some_and(|s| players.contains(&s));
    for &player in &players {
        let (kicked, message) = (
            EnumsConnectionDisconnectFailReason::Kicked,
            DisconnectPacketMessages {
                message: reason.0.as_str().into(),
                filtered_message: "".into(),
            },
        );
        ctx.at(player, |world, player| {
            kick_player(world, player, kicked, message)
        });
    }
    // Measured: a player who kicks itself gets no answer (it is gone).
    if kicks_source {
        return Ok(CommandOutput::default());
    }
    // [INFERENCE] BDS's answer for kicking someone else: the lang's success
    // lines (the capture has one player).
    let output = if reason.trim().is_empty() {
        CommandOutput::success("commands.kick.success", vec![names])
    } else {
        CommandOutput::success(
            "commands.kick.success.reason",
            vec![names, reason.to_string()],
        )
    };
    Ok(output.with_count(players.len()))
}

/// Replays of the committed BDS 1.26.51 command capture
/// (`crates/bds-extractor/captures/1.26.51/operator-commands`).
#[cfg(test)]
mod bds_capture {
    use crate::command::exec::evidence::{Replay, assert_same_packets};

    #[test]
    fn kick_matches_the_bds_capture() {
        let steps = Replay::new().assert_segment("kick", &[]);
        assert_same_packets(&steps, &["DisconnectPacket"], &[]);
    }
}
