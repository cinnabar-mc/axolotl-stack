//! `/dialogue`: show a player an NPC's dialogue, or change what the NPC says
//! (`entity::mob::npc`).
//!
//! Measured on BDS 1.26.51 (command capture, `dialogue` segment, a world
//! without NPCs): an actor without the NPC component answers
//! `commands.dialogue.noNpcComponent`, no target at all `noTargetMatch` and
//! then `commands.dialogue.npcNotFound`. The other answers are the game's own
//! texts for the case they name. Provisional: their order when several apply,
//! and that an NPC is in a player's ticking range when the player is sent it.

use std::sync::Arc;

use crate::command::prelude::*;
use crate::entity::mob::npc::Npc;
use crate::entity::mob::npc::dialogue::{OpenedBy, in_ticking_range, keep_scene, put_scene, send};
use crate::entity::mob::npc::scenes::{DialogueScenes, Scene};
use crate::world::scoreboard::PlayerUniqueId;

overloads! {
    pub enum DialogueArgs for "dialogue" {
        0 => Open { open: EnumValue, npc: Target, player: Target, scene: Option<Text> = "sceneName" },
        1 => Change { change: EnumValue, npc: Target, scene: Text = "sceneName", players: Option<Target> },
    }
}

pub fn run(ctx: &mut CommandContext<'_>, args: DialogueArgs) -> CommandResult {
    match args {
        DialogueArgs::Open {
            npc, player, scene, ..
        } => {
            let npc = the_npc(ctx, &npc)?;
            let players = ctx.players(Some(&player))?;
            let scene = match scene {
                Some(tag) => Some(find_scene(ctx.world, &tag)?),
                None => None,
            };
            // Nobody in another dimension is in range.
            let (near, far): (Vec<ActorRef>, Vec<ActorRef>) =
                players.into_iter().partition(|player| {
                    player.dimension() == npc.dimension()
                        && npc.world(ctx.world).is_some_and(|world| {
                            in_ticking_range(world, player.entity(), npc.entity())
                        })
                });
            ctx.at(npc, |world, npc| {
                for player in &near {
                    let scene = scene.clone();
                    send(world, player.entity(), npc, scene, OpenedBy::Command);
                }
            });
            if far.is_empty() {
                return success!("commands.dialogue.success", ctx.names(&near));
            }
            let missed = ctx.names(&far);
            if near.is_empty() {
                return failure!("commands.dialogue.npcNotInRange", missed);
            }
            let mut output =
                CommandOutput::success("commands.dialogue.success", vec![ctx.names(&near)]);
            output.add_failure("commands.dialogue.npcNotInRange", vec![missed]);
            Ok(output)
        }
        DialogueArgs::Change {
            npc,
            scene,
            players,
            ..
        } => {
            let npc = the_npc(ctx, &npc)?;
            let scene = find_scene(ctx.world, &scene)?;
            let Some(players) = players else {
                ctx.at(npc, |world, npc| put_scene(world, npc, &scene));
                return success!("commands.dialogue.changeSuccess");
            };
            let players = ctx.players(Some(&players))?;
            for &player in &players {
                if let Some(player) = ctx.get::<PlayerUniqueId>(player).copied() {
                    ctx.at(npc, |world, npc| keep_scene(world, npc, player, &scene.tag));
                }
            }
            success!(
                "commands.dialogue.changePerPlayerSuccess",
                ctx.names(&players)
            )
        }
    }
}

/// The one NPC `target` names.
fn the_npc(ctx: &mut CommandContext<'_>, target: &Target) -> Result<ActorRef, CommandOutput> {
    let found = ctx.entities(Some(target)).map_err(|mut output| {
        output.add_failure("commands.dialogue.npcNotFound", vec![]);
        output
    })?;
    match found[..] {
        [npc] if ctx.get::<Npc>(npc).is_some() => Ok(npc),
        [_] => failure!("commands.dialogue.noNpcComponent"),
        _ => failure!("commands.dialogue.tooManyNPCs"),
    }
}

fn find_scene(world: &World, tag: &str) -> Result<Arc<Scene>, CommandOutput> {
    match world
        .get_resource::<DialogueScenes>()
        .and_then(|scenes| scenes.get(tag))
    {
        Some(scene) => Ok(Arc::clone(scene)),
        None => failure!("commands.dialogue.invalidScene"),
    }
}

/// Replay of the committed BDS 1.26.51 command capture
/// (`crates/bds-extractor/captures/1.26.51/operator-commands`).
#[cfg(test)]
mod bds_capture {
    use crate::command::exec::evidence::Replay;

    #[test]
    fn dialogue_matches_the_bds_capture() {
        Replay::new().assert_segment("dialogue", &[]);
    }
}
