//! The commands BDS runs without advertising them ([`crate::command::hidden`]), which only
//! its console may use.
//!
//! Measured on BDS 1.26.51 (`tools/bds-sweep/hidden_commands.py`,
//! `testdata/bds-hidden-commands.json`), on the console:
//!
//! - `codebuilder_actorinfo inventory <targets>` looks its targets up (none:
//!   `commands.generic.noTargetMatch`) and prints nothing else. Public pages say it gives an
//!   inventory as the answer's data to a Code Builder connection. BDS opens no such
//!   connection (`/wsserver` does nothing, a request of that origin is refused), so nobody
//!   gets that data from it, and nobody does from us;
//! - `querytarget <victim>` prints where the targets are, players at their eyes, vehicles
//!   where clients are told they are, with their ids, as JSON;
//! - `listd` is `/list` and a line of JSON about every player, account ids included;
//! - `gettopsolidblock <position>` wants an actor as its context, else
//!   `commands.generic.invalidcontext`. It says whether it found one, not where. What it
//!   looks for, going down from the block under the position, is a solid block with air on
//!   it; glass, ice, leaves and cactus are not solid to it;
//! - `clearrealmevents` prints nothing and counts no success: `/execute` says it failed;
//! - `agent` wants a player as its context, else `commands.generic.player.notFound`. For
//!   one it makes and moves an agent, an actor we do not have.

use crate::command::prelude::*;
use crate::dimension;
use crate::entity::components::physics::PhysicsBody;
use crate::entity::components::transform::Rotation;
use crate::entity::components::{Player, PlayerSession, PlayerUuid};
use crate::entity::item_drop::PLAYER_REPORTED_EYE_HEIGHT;
use crate::entity::mob::constants::{MATERIAL_ICE, MATERIAL_LEAVES};
use crate::server::game::roster::{RosterEntry, float_text};
use crate::server::game::types::BlockRegistryResource;
use crate::world::chunk::blocks::AIR;
use bevy_ecs::prelude::With;
use serde_json::json;
use std::fmt::Write;

/// The most targets `/querytarget` describes, about 250 bytes each. The limit is ours.
const MAX_TARGETS: usize = 512;

/// Whether a command that answers nothing and counts no success failed: ours that show a
/// text to others do the same and did not.
pub(super) fn fails_silently(command: &str) -> bool {
    command == "clearrealmevents"
}

overloads! {
    pub enum ActorInfoArgs for "codebuilder_actorinfo" {
        0 => Inventory { action: EnumValue, targets: Target },
    }
}

pub fn run_actorinfo(ctx: &mut CommandContext<'_>, args: ActorInfoArgs) -> CommandResult {
    let ActorInfoArgs::Inventory { targets, .. } = args;
    ctx.entities(Some(&targets))?;
    Ok(CommandOutput::default().with_count(1))
}

overloads! {
    pub enum QueryTargetArgs for "querytarget" {
        0 => Query { victim: Target },
    }
}

pub fn run_querytarget(ctx: &mut CommandContext<'_>, args: QueryTargetArgs) -> CommandResult {
    let QueryTargetArgs::Query { victim } = args;
    let targets = ctx.entities(Some(&victim))?;
    if targets.len() > MAX_TARGETS {
        return failure!("commands.generic.tooManyTargets");
    }
    let described: Vec<String> = targets
        .iter()
        .filter_map(|&target| describe(ctx, target))
        .collect();
    success!(
        "commands.querytarget.success",
        format!("[\n{}\n]\n", described.join(",\n"))
    )
}

fn describe(ctx: &CommandContext<'_>, target: ActorRef) -> Option<String> {
    let id = super::visuals::runtime_id(ctx.world, target)?;
    let (above, unique) = if ctx.get::<Player>(target).is_some() {
        let uuid = ctx.get::<PlayerUuid>(target)?.0;
        (PLAYER_REPORTED_EYE_HEIGHT, uuid.to_string())
    } else {
        let above = ctx
            .get::<PhysicsBody>(target)
            .map_or(0.0, |body| body.network_y_offset);
        (above, id.to_string())
    };
    let at = ctx.feet(target)? + DVec3::Y * above;
    let yaw = ctx.get::<Rotation>(target).map_or(0.0, |turn| turn.yaw);
    let number = |value: f32| float_text(f64::from(value));
    let mut text = String::with_capacity(256);
    write!(
        text,
        "   {{\n      \"dimension\" : {},\n      \"id\" : {id},\n      \"position\" : {{\n         \
         \"x\" : {},\n         \"y\" : {},\n         \"z\" : {}\n      }},\n      \
         \"uniqueId\" : \"{unique}\",\n      \"yRot\" : {}\n   }}",
        target.dimension().wire(),
        number(at.x as f32),
        number(at.y as f32),
        number(at.z as f32),
        number(yaw),
    )
    .expect("writing to a string");
    Some(text)
}

overloads! {
    pub enum ListDetailsArgs for "listd" {
        0 => List {},
    }
}

/// `/list`, then the details. What we do not keep of a client (its connection's, device
/// session's and random numbers) is empty or 0, as BDS leaves what it does not know.
pub fn run_listd(ctx: &mut CommandContext<'_>, _args: ListDetailsArgs) -> CommandResult {
    let mut output = super::chat::run_list(ctx, super::chat::ListArgs::List {})?;
    let mut players = Vec::new();
    dimension::each_world(ctx.world, |world| {
        let mut online = world.query_filtered::<(
            Entity,
            &PlayerSession,
            &PlayerUuid,
            Option<&RosterEntry>,
        ), With<Player>>();
        for (player, session, uuid, entry) in online.iter(world) {
            let id = super::visuals::runtime_id(world, player).unwrap_or(-1);
            let colour = entry.map_or(0, RosterEntry::colour);
            players.push(json!({
                "activeSessionId": "",
                "clientId": "",
                "color": format!("{colour:08x}"),
                "deviceSessionId": "",
                "globalMultiplayerCorrelationId": "",
                "id": id,
                "name": session.display_name,
                "pfid": "",
                "randomId": 0,
                "split-screen-player": false,
                "uuid": uuid.0.to_string(),
                "xuid": session.xuid.as_deref().unwrap_or_default(),
            }));
        }
    });
    players.sort_by_cached_key(|player| player["name"].to_string().to_ascii_lowercase());
    let details = json!({ "command": "listd", "result": players });
    // The text `%s`: BDS prints it as it is.
    output.add_message(
        "commands.players.list.names",
        vec![format!("###* {details}\n *###")],
    );
    Ok(output)
}

overloads! {
    pub enum TopSolidBlockArgs for "gettopsolidblock" {
        0 => At { position: CommandPosition },
    }
}

pub fn run_gettopsolidblock(
    ctx: &mut CommandContext<'_>,
    args: TopSolidBlockArgs,
) -> CommandResult {
    let TopSolidBlockArgs::At { position } = args;
    if ctx.source.actor().is_none() {
        return failure!("commands.generic.invalidcontext");
    }
    let at = ctx.position(Some(position)).floor().as_ivec3();
    let heights = dimension::build_range(ctx.world);
    // Everything above the world is air.
    let start = at.y.clamp(heights.start, heights.end);
    let mut above_is_air = start == heights.end || is_air(ctx, at.with_y(start));
    for y in (heights.start..start).rev() {
        let pos = at.with_y(y);
        if above_is_air && is_solid(ctx, pos) {
            return Ok(CommandOutput::default().with_count(1));
        }
        above_is_air = is_air(ctx, pos);
    }
    failure!("commands.gettopsolidblock.notfound")
}

fn is_air(ctx: &CommandContext<'_>, pos: IVec3) -> bool {
    ctx.block_at(pos) == Some(*AIR)
}

/// Materials that stop an actor and are not solid to `/gettopsolidblock`: leaves, glass,
/// ice, cactus. TNT's and the copper grates' were not asked about.
const NOT_SOLID: [u8; 4] = [MATERIAL_LEAVES, 11, MATERIAL_ICE, 15];

fn is_solid(ctx: &CommandContext<'_>, pos: IVec3) -> bool {
    let blocks = &ctx.world.resource::<BlockRegistryResource>().0;
    let block = ctx
        .block_at(pos)
        .and_then(|state| blocks.get_by_runtime_id(state));
    block.is_some_and(|block| block.data.blocks_motion && !NOT_SOLID.contains(&block.data.material))
}

overloads! {
    pub enum ClearRealmEventsArgs for "clearrealmevents" {
        0 => Clear {},
    }
}

/// There are no Realm Events to clear, here as on a dedicated server.
pub fn run_clearrealmevents(
    _ctx: &mut CommandContext<'_>,
    _args: ClearRealmEventsArgs,
) -> CommandResult {
    Ok(CommandOutput::default())
}

pub fn run_agent(ctx: &mut CommandContext<'_>, _args: &crate::command::Args) -> CommandResult {
    let player = ctx.source.actor();
    if player.is_none_or(|player| ctx.get::<Player>(player).is_none()) {
        return failure!("commands.generic.player.notFound");
    }
    Err(CommandOutput::not_implemented("agent"))
}

#[cfg(test)]
mod tests;
