//! Sleeping in beds and the night skip, as BDS 1.26.51 does them (the
//! scripted captures `tools/bds-sweep/scripts/sleeping*.txt`, distilled
//! into `testdata/bds-1.26.51-sleeping.json` by
//! `tools/bds-sweep/sleeping_fixture.py`).
//!
//! **A click on a bed** (either half, any held item, [`used`]) runs these
//! checks in order; each refusal is a grey `tile.bed.*` message to the
//! clicking player ([`bed_message`]):
//! 1. a player lies in the bed: `occupied`. A villager in it gets up instead
//!    (`mob::village::bed`; provisional). A bed marked (its head's `occupied_bit`)
//!    so with nobody in it (its sleeper was lost with a server that did not
//!    shut down) is freed by the click and answers like any other; what BDS
//!    says to such a bed is not measured;
//! 2. the player's feet are 3 blocks or more from the bottom centre of both
//!    halves on some axis ([`in_reach`]): `tooFar`;
//! 3. the bed becomes the player's respawn point, whatever follows: the
//!    point is the block the player's feet are in, the bed's head is kept
//!    with it ([`PlayerSpawnPoint`]); `SetSpawnPosition` names both, and
//!    `respawnSet` follows when the bed differs from the point's last one;
//! 4. it is day: the sky, darkened by the time of day, rain and lightning
//!    ([`clock::sky_darken`]), is darkened by less than 4:
//!    `noSleep`. In clear weather that is 12542 to 23459 for a sleeper;
//!    rain and lightning at full level make noon dark enough;
//! 5. a monster (the `monster` family, a dying one too) has a box in the
//!    head's block grown by 8, 5 and 8 ([`MONSTER_REACH`]): `notSafe`.
//!
//! Outside the Overworld (`DimensionRules::beds`) none of that is asked: the
//! bed blows up ([`explode`]).
//!
//! A block on top of the bed does not stop a sleeper, and creative players
//! sleep too.
//!
//! **A straw bed** (`minecraft:straw_bed`, [`Bed::straw`]) is slept in once: it sets
//! no respawn point, and when its sleeper gets up, however that comes, it is gone and
//! drops nothing. Outside the Overworld a click ends it the same way, without a
//! blast. Not measured (Minecraft Wiki, "Straw Bed").
//!
//! **Falling asleep** ([`lie_down`]): the sleeping-players event to every
//! player ([`send_sleeping_players`]); the player's actor data (key 26 bit
//! 1, key 28 the head, key 92 `SLEEPING`, key 133 its eye position before)
//! to it and its viewers; the player held at the head's centre, 0.90625
//! above its floor ([`SLEEP_EYE_HEIGHT`], a correction to its client and
//! `MovePlayer` relays to the others); then the head's `occupied_bit` (the
//! bed's actor data resent) and, at the end of the tick, the 0.2 × 0.2 box.
//! A sleeper's inputs do not move it (`server::game::movement`): it lies
//! down no longer sprinting, sneaking, swimming or gliding, and only its
//! input tick and rotation follow its client.
//!
//! **Waking** ([`wake`]): `Animate` wake-up to the sleeper alone, the
//! sleeping-players event unless the night is over, the actor data back
//! (keys 26 and 92), the player stood up ([`stand_up`]), the head's
//! `occupied_bit` cleared and, at the end of the tick, the standing box.
//! A sleeper wakes when it asks to (`PlayerAction` StopSleeping), when its
//! bed's head is gone, when it is day again (`/time set`), when it takes
//! damage (before the hurt event), when it is teleported (the teleport
//! places it), and when it dies or leaves (the event is sent for every death
//! and leave: they no longer count). A teleport's and a leave's wake are not
//! compared with BDS. A sleeper is saved standing up, and a server that
//! stops wakes everyone first ([`wake_all`]), so no bed is saved taken. The
//! server puts a waking player 0.1 above its spot's floor and its movement
//! authority corrects the client from there, as BDS's does.
//!
//! **The night skip** ([`tick_sleepers`]): when as many players sleep as
//! `playersSleepingPercentage` asks for (of the living players that can use
//! a bed, at least one; [`counts`], [`sleepers_needed`]) have each slept
//! [`SLEEP_TICKS`] ticks, every sleeper wakes and, with `doDaylightCycle`
//! on, the clock jumps to the next sunrise (a multiple of 24000), broadcast
//! at once. With `doWeatherCycle` off rain and thunder go on (measured); with
//! it on they end with the night (`world::weather::cycle::night_passed`).
//!
//! **Respawning** at a bed's point: the player comes back in the middle of
//! the point's block; when the bed's head is gone the point is dropped, the
//! player gets `tile.bed.notValid` and respawns at the world spawn
//! ([`check_spawn_bed`], once the bed's column is in memory:
//! `respawn::apply_respawn_requests`).
//!
//! The respawn screen's packets are [`super::respawn`]'s, for a bed's point
//! as for any other. When the bed is gone it searches at the dead point's block
//! once more first, as BDS does.
//!
//! Not modelled here: phantoms' rest timer (`mobs.patrols_and_phantoms`).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    ActorRuntimeId, EnumsAnimatePacketPayloadAction, EnumsRewindType, EnumsSpawnPositionType,
    EnumsTextPacketType, PlayerInputTick, TextPacketBody, TextPacketPayloadMessageOnly, Vec2, Vec3,
};
use jolyne::valentine::{AnimatePacket, CorrectPlayerMovePredictionPacket, McpePacket, TextPacket};

use super::Dead;
use super::actor_data::{self, Keys, PlayerActorData};
use super::anchor_spawn::AnchorSpawn;
use super::authority::PlayerMotion;
use super::motion::PlayerMoves;
use super::respawn::{PlayerSpawnPoint, feet_block, spawn_position_packet, standing_in};
use crate::dimension::{self, BedRule};
use crate::ecs::events::ServerEvent;
use crate::ecs::resources::TickCounter;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    GameMode, PhysicsBody, Player, PlayerSession, PlayerState, Position, RuntimeEntityId,
    input_tick_of,
};
use crate::entity::definition::families::{ActorFamilies, FamilyId};
use crate::entity::item_drop::PLAYER_REPORTED_EYE_HEIGHT;
use crate::entity::mob::constants::{
    LEVEL_EVENT_PARTICLES_DESTROY_BLOCK, LEVEL_EVENT_PARTICLES_DESTROY_BLOCK_NO_SOUND,
};
use crate::entity::mob::net::sound::level_event;
use crate::entity::mob::{MobKind, MobRegistry};
use crate::entity::systems::BlockSource;
use crate::registry::block::StateValue;
use crate::registry::collision::Aabb;
use crate::server::game::MovementEvents;
use crate::server::game::block_update::world_changed;
use crate::server::game::blocks::write_block;
use crate::server::game::nature::zones;
use crate::server::game::placement::{Horizontal, placed_boxes};
use crate::server::game::respawn_anchor::anchor_blast;
use crate::server::game::roster::{OnlineRoster, SleepingPlayers};
use crate::server::game::types::{BlockRegistryResource, block_network_ids};
use crate::world::clock;
use crate::world::rules::{GameRules, StartGameWorldState, WorldTime};

#[cfg(test)]
mod tests;

/// Ticks every sleeper must have slept before the night passes (BDS
/// 1.26.51: the morning came 100 ticks after the last sleeper lay down).
pub const SLEEP_TICKS: u64 = 100;
/// A sleeper's eye height above its bed head's floor.
pub const SLEEP_EYE_HEIGHT: f64 = 0.90625;
/// A bed is in reach while the player's feet are less than this far from
/// the bottom centre of either half on every axis (BDS 1.26.51: 2.5 in
/// reach, 3.0 not, also on a diagonal of 2.5 by 2.0; 2 above in reach,
/// 3 not).
pub const REACH: f64 = 3.0;
/// How far around the bed's head block monsters keep a player awake
/// (x, y, z). BDS 1.26.51: a zombie 7 east and 5 above the head kept the
/// player awake, one 11 east or west, 11 south or 6 above did not; 8, 5, 8
/// (Java Edition's box) fits every case.
pub const MONSTER_REACH: DVec3 = DVec3::new(8.0, 5.0, 8.0);
/// How far above its spot's floor a waking player stands.
const WAKE_RISE: f64 = 0.1;

/// The bed's block states (`minecraft:bed`).
const DIRECTION: &str = "direction";
const HEAD_PIECE: &str = "head_piece_bit";
const OCCUPIED: &str = "occupied_bit";

/// A player asleep in the bed whose head is at `head` since tick `since`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sleeping {
    pub head: IVec3,
    pub since: u64,
}

/// Sleepers to wake at this tick's [`tick_sleepers`], from code that cannot
/// wake them at once: `PlayerAction` StopSleeping ([`WakeCause::Woken`]),
/// plugin teleports ([`WakeCause::Moved`]).
#[derive(Resource, Debug, Default)]
pub struct WakeQueue(pub Vec<(Entity, WakeCause)>);

/// What beds look up, resolved once when the registries load
/// ([`install`]): the bed block's registry id and the `monster` family.
#[derive(Resource, Clone)]
pub struct SleepIds {
    bed: u32,
    straw_bed: u32,
    monster: FamilyId,
}

/// What a dimension's world needs for its sleepers.
pub fn install_dimension(world: &mut World) {
    // Read through `&World` before anyone has slept or died.
    world.register_component::<Sleeping>();
    world.register_component::<Dead>();
    world.init_resource::<WakeQueue>();
}

/// Resolve [`SleepIds`] from the block registry and the mob registry's
/// families. Vanilla data has both; a missing one is an error naming it.
pub fn install(world: &mut World) -> Result<(), &'static str> {
    let block = |name: &str| {
        let registry = world.get_resource::<BlockRegistryResource>()?;
        let state = registry.0.default_state_id_by_name(name)?;
        Some(registry.0.get_by_runtime_id(state)?.id)
    };
    let bed = block("minecraft:bed").ok_or("the block registry has no minecraft:bed")?;
    let straw_bed =
        block("minecraft:straw_bed").ok_or("the block registry has no minecraft:straw_bed")?;
    let monster = world
        .get_resource::<MobRegistry>()
        .and_then(|registry| registry.families().resolve("monster"))
        .ok_or("the mob families have no monster")?;
    world.insert_resource(SleepIds {
        bed,
        straw_bed,
        monster,
    });
    Ok(())
}

/// The bed block's registry id (`None` before [`install`]).
fn bed_block(world: &World) -> Option<u32> {
    world.get_resource::<SleepIds>().map(|ids| ids.bed)
}

/// A bed, as found from either half.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bed {
    head: IVec3,
    head_state: u32,
    /// From the foot towards the head.
    direction: Horizontal,
    occupied: bool,
    straw: bool,
}

impl Bed {
    fn foot(self) -> IVec3 {
        self.head - self.direction.step()
    }
}

/// The bed with a half at `pos` (its head when `pos` is the foot), if both
/// halves are there.
fn bed_at(world: &World, bed_block: u32, pos: IVec3) -> Option<Bed> {
    let registry = &world.get_resource::<BlockRegistryResource>()?.0;
    let state = world.block_at(pos)?;
    let entry = registry.get_by_runtime_id(state)?;
    if entry.id != bed_block {
        return None;
    }
    let int = |state: u32, name: &str| match entry.state_value(state, name) {
        Some(StateValue::Int(value)) => Some(value),
        Some(StateValue::Byte(value)) => Some(i32::from(value)),
        _ => None,
    };
    // A straw bed names its direction (BDS 1.26.51, `bds-placements.json`).
    let named = match entry.state_value(state, "minecraft:cardinal_direction") {
        Some(StateValue::Str(name)) => [
            Horizontal::South,
            Horizontal::West,
            Horizontal::North,
            Horizontal::East,
        ]
        .into_iter()
        .find(|direction| direction.cardinal() == name),
        _ => None,
    };
    let direction = match named {
        Some(direction) => direction,
        None => Horizontal::from_legacy(int(state, DIRECTION)?),
    };
    let head = if int(state, HEAD_PIECE)? != 0 {
        pos
    } else {
        pos + direction.step()
    };
    let head_state = world.block_at(head)?;
    let head_entry = registry.get_by_runtime_id(head_state)?;
    if head_entry.id != bed_block || int(head_state, HEAD_PIECE)? == 0 {
        return None;
    }
    Some(Bed {
        head,
        head_state,
        direction,
        occupied: int(head_state, OCCUPIED)? != 0,
        straw: named.is_some(),
    })
}

/// The bed of either kind with a half at `pos`.
fn any_bed_at(world: &World, pos: IVec3) -> Option<Bed> {
    let ids = world.get_resource::<SleepIds>()?;
    bed_at(world, ids.bed, pos).or_else(|| bed_at(world, ids.straw_bed, pos))
}

/// Whether what a sleeper lies in at `head` is still there; one in a chunk that is not
/// loaded is.
fn still_lies(world: &World, head: IVec3) -> bool {
    world.block_at(head).is_none() || any_bed_at(world, head).is_some_and(|bed| bed.head == head)
}

/// Both halves of `bed` go, and neither drops.
fn take_away(world: &mut World, bed: Bed) {
    let halves = [bed.head, bed.foot()];
    let air = *crate::world::chunk::blocks::AIR;
    // Both are gone before anything hears of it.
    crate::server::game::blocks::together::together(world, |world| {
        for half in halves {
            write_block(world, half, air, false);
        }
        for half in halves {
            world_changed(world, half, false);
        }
    });
}

/// A straw bed that was slept in falls to pieces.
fn use_up(world: &mut World, bed: Bed) {
    let data = block_network_ids(world).to_wire(bed.head_state) as i32;
    let middle = bed.head.as_dvec3() + DVec3::splat(0.5);
    take_away(world, bed);
    level_event(world, middle, LEVEL_EVENT_PARTICLES_DESTROY_BLOCK, data);
}

/// Whether the block at `head` is still a bed's head (`None` while its
/// chunk is not loaded).
fn is_bed_head(world: &World, head: IVec3) -> Option<bool> {
    let bed = bed_block(world)?;
    world.block_at(head)?;
    Some(bed_at(world, bed, head).is_some_and(|found| found.head == head))
}

/// The grey `tile.bed.<key>` line BDS sends about a bed.
pub fn bed_message(key: &str) -> TextPacket {
    text_object(serde_json::json!({
        "rawtext": [{ "text": "\u{a7}7" }, { "translate": format!("tile.bed.{key}") }]
    }))
}

pub(crate) fn text_object(rawtext: serde_json::Value) -> TextPacket {
    TextPacket {
        localize: false,
        body: TextPacketBody::MessageOnly(TextPacketPayloadMessageOnly {
            message_type: EnumsTextPacketType::Textobject,
            message: format!("{rawtext}\n").into(),
        }),
        senders_xuid: "".into(),
        platform_id: "".into(),
        filtered_message: None,
    }
}

pub(super) fn send(world: &World, player: Entity, packet: impl Into<McpePacket>) {
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(packet.into());
    }
}

/// Whether a player with its feet at `feet` reaches `bed` (see [`REACH`]).
fn in_reach(feet: DVec3, bed: Bed) -> bool {
    [bed.head, bed.foot()].into_iter().any(|half| {
        let centre = half.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
        let delta = (feet - centre).abs();
        delta.x < REACH && delta.y < REACH && delta.z < REACH
    })
}

/// Whether a monster keeps a sleeper of the bed with its head at `head`
/// awake (see [`MONSTER_REACH`]).
fn monster_near(world: &mut World, head: IVec3) -> bool {
    let Some(monster) = world
        .get_resource::<SleepIds>()
        .map(|ids| ids.monster.clone())
    else {
        return false;
    };
    let area = Aabb::new(
        head.as_dvec3() - MONSTER_REACH,
        head.as_dvec3() + DVec3::ONE + MONSTER_REACH,
    );
    let mut mobs =
        world.query_filtered::<(&Position, &PhysicsBody, &ActorFamilies), With<MobKind>>();
    mobs.iter(world).any(|(position, body, families)| {
        families.contains(&monster).unwrap_or(false)
            && Aabb::from_feet(position.0, body.width, body.height).intersects(&area)
    })
}

/// Whether a player counts for the night skip: it is alive, and sleeps or
/// has a game mode whose clicks reach a bed (all but spectator).
///
/// [INFERENCE] BDS 1.26.51 was measured with survival and creative players
/// only. A spectator cannot use a bed, so counting it would keep the night
/// from ever passing at 100 percent.
fn counts(mode: Option<&GameMode>, dead: bool, sleeping: bool) -> bool {
    !dead && (sleeping || mode.is_none_or(GameMode::uses_blocks))
}

/// Every player in the world but `leaving` (a player on its way out),
/// whether it [`counts`] and whether it sleeps.
fn players(world: &World, leaving: Option<Entity>) -> Vec<(Entity, bool, bool)> {
    let Some(mut players) = world
        .try_query_filtered::<(Entity, Option<&GameMode>, Has<Dead>, Has<Sleeping>), With<Player>>(
        )
    else {
        return Vec::new();
    };
    players
        .iter(world)
        .filter(|(entity, ..)| Some(*entity) != leaving)
        .map(|(entity, mode, dead, sleeping)| (entity, counts(mode, dead, sleeping), sleeping))
        .collect()
}

/// How many of `players` must sleep for the night to pass with
/// `playersSleepingPercentage` at `percentage`: at least one, and
/// [INFERENCE] rounded up (BDS was measured with one and two players only,
/// where every percentage used gives a whole number).
pub fn sleepers_needed(players: usize, percentage: i32) -> usize {
    let percentage = usize::try_from(percentage.max(0)).unwrap_or(0);
    (players * percentage).div_ceil(100).max(1)
}

/// The players in the world as the sleeping-players event numbers them. The
/// event also counts players whose join has not spawned them yet, so the
/// number online comes from the [`OnlineRoster`]. The connection tasks read
/// the last tick's from [`StartGameWorldState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tally {
    /// Players that do not count for the night skip ([`counts`]).
    uncounted: usize,
    /// Players asleep.
    sleeping: usize,
}

impl Tally {
    /// The players of every dimension. Only those in the Overworld count
    /// (BDS 1.26.51 with one player there and one in the Nether:
    /// `docs/research/dimensions-bds-1.26.51.md`, Q15).
    fn of(world: &World, leaving: Option<Entity>) -> Self {
        let home = crate::dimension::home(world);
        crate::dimension::worlds(world)
            .enumerate()
            // `leaving` is a player of the current world, the first one.
            .flat_map(|(index, world)| {
                let at_home = crate::dimension::Dimension::of(world) == home;
                players(world, leaving.filter(|_| index == 0))
                    .into_iter()
                    .map(move |(player, counts, sleeping)| (player, counts && at_home, sleeping))
            })
            .fold(Self::default(), |tally, (_, counts, sleeping)| Self {
                uncounted: tally.uncounted + usize::from(!counts),
                sleeping: tally.sleeping + usize::from(sleeping),
            })
    }

    /// The event's counts with `online` players and
    /// `playersSleepingPercentage` at `percentage`.
    pub fn counts(self, online: usize, percentage: i32) -> SleepingPlayers {
        let needed = sleepers_needed(online.saturating_sub(self.uncounted), percentage);
        SleepingPlayers {
            needed: i32::try_from(needed).unwrap_or(i32::MAX),
            sleeping: i32::try_from(self.sleeping).unwrap_or(i32::MAX),
        }
    }
}

/// The sleeping-players event as it stands, `leaving` left out (its place
/// in the roster given back): the sleepers needed and the sleepers there are.
pub fn sleeping_players_event(
    world: &World,
    leaving: Option<Entity>,
) -> jolyne::valentine::LevelEventGenericPacket {
    let online = world.resource::<OnlineRoster>().len();
    let percentage = world.resource::<GameRules>().players_sleeping_percentage;
    Tally::of(world, leaving).counts(online, percentage).into()
}

/// The sleeping-players event to every player.
pub fn send_sleeping_players(world: &mut World) {
    let packet = McpePacket::from(sleeping_players_event(world, None));
    crate::dimension::broadcast(world, &packet);
}

/// A player clicked `pos`: `None` when it is not a bed, else `Some(false)`
/// (the click needs no block corrections).
pub fn used(world: &mut World, player: Entity, pos: IVec3) -> Option<bool> {
    let mut bed = any_bed_at(world, pos)?;
    if world.get::<Sleeping>(player).is_some() || world.get::<Dead>(player).is_some() {
        return Some(false);
    }
    if dimension::rules(world).beds == BedRule::Explode {
        if bed.straw {
            use_up(world, bed);
        } else {
            explode(world, bed, pos);
        }
        return Some(false);
    }
    if crate::entity::mob::village::bed::wake_who_lies(world, bed.head) {
        bed = any_bed_at(world, pos)?;
    }
    if bed.occupied {
        let mut sleepers = world.query::<&Sleeping>();
        if sleepers
            .iter(world)
            .any(|sleeping| sleeping.head == bed.head)
        {
            send(world, player, bed_message("occupied"));
            return Some(false);
        }
        set_occupied(world, bed.head, bed.head_state, false);
        bed = any_bed_at(world, pos)?;
    }
    let position = world.get::<Position>(player)?.0;
    // A bed beyond a border block would be a way over it: ours, not measured.
    if !in_reach(position - DVec3::Y * PLAYER_EYE_HEIGHT, bed)
        || zones::walled_off(world, player, position, bed.head.as_dvec3())
    {
        send(world, player, bed_message("tooFar"));
        // No violation: a client may click a bed 3 to 5 blocks away.
        return Some(false);
    }
    if !bed.straw {
        set_spawn(world, player, feet_block(position), bed.head);
    }
    if clock::is_daytime(world) {
        send(world, player, bed_message("noSleep"));
        return Some(false);
    }
    if monster_near(world, bed.head) {
        send(world, player, bed_message("notSafe"));
        return Some(false);
    }
    lie_down(world, player, bed);
    Some(false)
}

/// Nobody sleeps in `bed` here. Clicked at `pos` it goes and blows up there
/// like a respawn anchor, or does nothing while `respawnBlocksExplode` is off
/// (BDS 1.26.51, `docs/research/dimensions-bds-1.26.51.md`, Q9). BDS first sends
/// `LevelEvent` 2021 at the half not clicked; that it stands in the middle of it and
/// carries its block is not measured, but so it is for the door a zombie breaks.
fn explode(world: &mut World, bed: Bed, pos: IVec3) {
    if !world.resource::<GameRules>().respawn_blocks_explode {
        return;
    }
    let other = if pos == bed.head {
        bed.foot()
    } else {
        bed.head
    };
    if let Some(state) = world.block_at(other) {
        let data = block_network_ids(world).to_wire(state) as i32;
        let middle = other.as_dvec3() + DVec3::splat(0.5);
        level_event(
            world,
            middle,
            LEVEL_EVENT_PARTICLES_DESTROY_BLOCK_NO_SOUND,
            data,
        );
    }
    // The explosion comes after both halves are gone.
    take_away(world, bed);
    crate::server::game::explosion::explode(world, &anchor_blast(pos));
}

/// The bed with its head at `head` sets `player`'s respawn point at
/// `block`.
fn set_spawn(world: &mut World, player: Entity, block: IVec3, head: IVec3) {
    let new_bed = world
        .get::<PlayerSpawnPoint>(player)
        .is_none_or(|point| point.bed != Some(head));
    world
        .entity_mut(player)
        .insert(PlayerSpawnPoint {
            position: standing_in(block),
            bed: Some(head),
        })
        .remove::<AnchorSpawn>();
    send(
        world,
        player,
        spawn_position_packet(EnumsSpawnPositionType::Playerrespawn, block, Some(head)),
    );
    if new_bed {
        send(world, player, bed_message("respawnSet"));
    }
}

/// The eye position of a sleeper in the bed with its head at `head`.
pub fn sleeping_eye(head: IVec3) -> DVec3 {
    head.as_dvec3() + DVec3::new(0.5, SLEEP_EYE_HEIGHT, 0.5)
}

/// `player` falls asleep in `bed` (see the module docs).
fn lie_down(world: &mut World, player: Entity, bed: Bed) {
    crate::entity::riding::dismount(world, player, crate::entity::riding::Leave::Moved);
    let Some(entered) = world.get::<Position>(player).map(|position| position.0) else {
        return;
    };
    let now = world.resource::<TickCounter>().current;
    let eye = sleeping_eye(bed.head);
    {
        let mut sleeper = world.entity_mut(player);
        sleeper.insert(Sleeping {
            head: bed.head,
            since: now,
        });
        if let Some(mut data) = sleeper.get_mut::<PlayerActorData>() {
            // Key 133 holds the position as the wire carries it (1.62001
            // above the feet).
            data.lay_down(
                bed.head,
                entered - DVec3::Y * (PLAYER_EYE_HEIGHT - PLAYER_REPORTED_EYE_HEIGHT),
            );
        }
        if let Some(mut position) = sleeper.get_mut::<Position>() {
            position.0 = eye;
        }
        if let Some(mut motion) = sleeper.get_mut::<PlayerMotion>() {
            motion.placed(eye);
        }
        // Its inputs change nothing until it wakes, so what it was doing
        // ends here: a stop sent from the bed would be lost.
        if let Some(mut moves) = sleeper.get_mut::<PlayerMoves>() {
            *moves = PlayerMoves::default();
        }
    }
    stop_moving(world, player);
    send_sleeping_players(world);
    actor_data::send_changes(world, player, Keys::AllButBox);
    send(world, player, sleeping_correction(world, player, eye));
    set_occupied(world, bed.head, bed.head_state, true);
}

/// `player` no longer sprints, sneaks, swims or glides; plugins hear of the
/// sprint and the sneak that ended.
pub(crate) fn stop_moving(world: &mut World, player: Entity) {
    let Some(before) = world.get_mut::<PlayerState>(player).map(|mut state| {
        let before = *state;
        *state = PlayerState {
            flying: before.flying,
            ..PlayerState::default()
        };
        before
    }) else {
        return;
    };
    let Some(mut events) = world.get_resource_mut::<MovementEvents>() else {
        return;
    };
    if before.sprinting {
        events.0.push(ServerEvent::PlayerToggleSprint {
            entity: player,
            is_sprinting: false,
        });
    }
    if before.sneaking {
        events.0.push(ServerEvent::PlayerToggleSneak {
            entity: player,
            is_sneaking: false,
        });
    }
}

/// The correction putting a sleeper's client in its bed: at `eye`, at rest
/// on the ground (BDS 1.26.51 sleeping captures).
fn sleeping_correction(
    world: &World,
    player: Entity,
    eye: DVec3,
) -> CorrectPlayerMovePredictionPacket {
    let PlayerInputTick { inputtick } = input_tick_of(world, player);
    CorrectPlayerMovePredictionPacket {
        prediction_type: EnumsRewindType::Player,
        pos: Vec3 {
            x: eye.x as f32,
            y: eye.y as f32,
            z: eye.z as f32,
        },
        pos_delta: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        rotation: Vec2 { x: 0.0, y: 0.0 },
        vehicle_angular_velocity: None,
        on_ground: true,
        tick: PlayerInputTick { inputtick },
    }
}

/// Set or clear the bed head's `occupied_bit` (no block updates) and resend
/// the bed's actor data, as BDS does.
fn set_occupied(world: &mut World, head: IVec3, state: u32, occupied: bool) {
    let Some(next) = world
        .get_resource::<BlockRegistryResource>()
        .and_then(|registry| {
            registry.0.get_by_runtime_id(state)?.with_state_value(
                state,
                OCCUPIED,
                StateValue::Byte(u8::from(occupied)),
            )
        })
    else {
        return;
    };
    if next == state {
        return;
    }
    crate::server::game::blocks::write_block(world, head, next, false);
    crate::server::game::block_actors::resend(world, head);
}

/// Whether a player sleeps in the bed with its head at `head`.
fn player_sleeps_at(world: &mut World, head: IVec3) -> bool {
    world
        .query::<&Sleeping>()
        .iter(world)
        .any(|sleeping| sleeping.head == head)
}

/// The bed with its head at `head`, if it is one.
fn bed_with_head(world: &World, head: IVec3) -> Option<Bed> {
    bed_at(world, bed_block(world)?, head).filter(|bed| bed.head == head)
}

/// The yaw along the bed with its head at `head` towards its head, for a mob that
/// lies down in it; `None` when there is no bed or a player sleeps in it. The
/// bed is not marked as taken: BDS 1.26.51's never was under a villager.
pub(crate) fn free_bed(world: &mut World, head: IVec3) -> Option<f32> {
    let bed = bed_with_head(world, head)?;
    if player_sleeps_at(world, head) {
        return None;
    }
    Some(match bed.direction {
        Horizontal::South => 0.0,
        Horizontal::West => 90.0,
        Horizontal::North => 180.0,
        Horizontal::East => -90.0,
    })
}

/// Whether the bed with its head at `head` is there. One in a chunk that is not
/// loaded counts as there.
pub(crate) fn bed_stands(world: &World, head: IVec3) -> bool {
    world.block_at(head).is_none() || bed_with_head(world, head).is_some()
}

/// The foot of the bed with its head at `head`.
pub(crate) fn bed_foot(world: &World, head: IVec3) -> Option<IVec3> {
    bed_with_head(world, head).map(Bed::foot)
}

/// The block beside the bed with its head at `head` that who lay in it stands up
/// at, as a player does.
pub(crate) fn beside_bed(world: &World, head: IVec3) -> Option<IVec3> {
    let bed = bed_with_head(world, head)?;
    Some(stand_up(world, head, bed.direction, head.as_dvec3(), false))
}

/// The spots a sleeper may stand up at, in the order they are tried, as
/// `(side, up, back)` from the head: `side` blocks towards the side the
/// sleeper came from, `back` blocks towards the foot. The order is the one
/// of PR #71's bed work (commit 55804ec5), re-checked on BDS 1.26.51 for
/// its first three spots: the head's side, then the foot's, then the block
/// beside the one behind the foot (`sleeping-4.txt`).
const STAND_UP: [(i32, i32, i32); 12] = [
    (1, 0, 0),
    (1, 0, 1),
    (1, 0, 2),
    (0, 0, 2),
    (-1, 0, 2),
    (-1, 0, 1),
    (-1, 0, 0),
    (-1, 0, -1),
    (0, 0, -1),
    (1, 0, -1),
    (0, 1, 0),
    (0, 1, 1),
];

/// Where a sleeper of the bed with its head at `head`, lying along
/// `direction`, who lay down from `entered` stands up: the first of
/// [`STAND_UP`] with a collision box below and none in it or above it;
/// the head's block when there is none. The side is the clockwise side of
/// the bed's direction, or the other one when the sleeper came from there
/// (BDS 1.26.51: from the west of an east-facing bed or from in line with
/// it the south side, from the north of it the north side; a bed lying
/// south, from the west its west side, from the east its east side). Unless it `crosses`
/// border blocks, none on or beyond one.
fn stand_up(
    world: &World,
    head: IVec3,
    direction: Horizontal,
    entered: DVec3,
    crosses: bool,
) -> IVec3 {
    let right = direction.clockwise();
    let centre = head.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    let side = if (entered - centre).dot(right.step().as_dvec3()) < 0.0 {
        right.opposite()
    } else {
        right
    };
    let Some(registry) = world.get_resource::<BlockRegistryResource>() else {
        return head;
    };
    let solid = |pos: IVec3| {
        world
            .block_at(pos)
            .map(|state| !placed_boxes(&registry.0, pos, state).is_empty())
    };
    STAND_UP
        .into_iter()
        .map(|(across, up, back)| {
            head + side.step() * across + IVec3::Y * up - direction.step() * back
        })
        .find(|&spot| {
            solid(spot - IVec3::Y) == Some(true)
                && solid(spot) == Some(false)
                && solid(spot + IVec3::Y) == Some(false)
                && (crosses || !zones::border_between(world, (head.x, head.z), (spot.x, spot.z)))
        })
        .unwrap_or(head)
}

/// Why a sleeper wakes; it decides the event and whether it stands up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeCause {
    /// `PlayerAction` StopSleeping, its bed gone, the day come, damage:
    /// the event, then it stands up.
    Woken,
    /// The night is over: it stands up, no event.
    Morning,
    /// A teleport moves it: the event, and the teleport places it.
    Moved,
    /// It died or is leaving the game: no event (the caller sends one), and
    /// it stays where it lay.
    Gone,
}

/// Wake `player` if it sleeps (see the module docs).
pub fn wake(world: &mut World, player: Entity, cause: WakeCause) {
    let Some(sleeping) = world
        .get_entity_mut(player)
        .ok()
        .and_then(|mut sleeper| sleeper.take::<Sleeping>())
    else {
        return;
    };
    if let Some(runtime_id) = world.get::<RuntimeEntityId>(player) {
        send(
            world,
            player,
            AnimatePacket {
                action: EnumsAnimatePacketPayloadAction::Wakeup,
                target_actor_runtime_id: ActorRuntimeId {
                    actor_runtime_id: runtime_id.0 as u64,
                },
                data: 0.0,
                swing_source: None,
            },
        );
    }
    if matches!(cause, WakeCause::Woken | WakeCause::Moved) {
        send_sleeping_players(world);
    }
    actor_data::send_changes(world, player, Keys::AllButBox);
    let bed = any_bed_at(world, sleeping.head);
    let bed = bed.filter(|bed| bed.head == sleeping.head);
    if matches!(cause, WakeCause::Woken | WakeCause::Morning) {
        let eye = standing_eye(world, player, sleeping.head);
        if let Some(mut position) = world.get_mut::<Position>(player) {
            position.0 = eye;
        }
        // The movement authority corrects the client from there on its
        // next input, as BDS's does.
        if let Some(mut motion) = world.get_mut::<PlayerMotion>(player) {
            motion.placed(eye);
        }
    }
    match bed {
        Some(bed) if bed.straw => use_up(world, bed),
        Some(bed) => set_occupied(world, bed.head, bed.head_state, false),
        None => {}
    }
    if matches!(cause, WakeCause::Woken | WakeCause::Morning) {
        crate::entity::mob::ai::pet_night::owner_woke(world, player);
    }
}

/// Wake every sleeper, standing up beside its bed: the server stops, and a
/// bed saved with its sleeper would stay taken.
pub fn wake_all(world: &mut World) {
    let mut sleepers = world.query_filtered::<Entity, With<Sleeping>>();
    let sleepers: Vec<Entity> = sleepers.iter(world).collect();
    for player in sleepers {
        wake(world, player, WakeCause::Woken);
    }
}

/// The eye position `player`, asleep in the bed with its head at `head`,
/// stands up at: 0.1 above the floor of its stand-up spot, the head's block
/// when the bed is gone.
fn standing_eye(world: &World, player: Entity, head: IVec3) -> DVec3 {
    let entered = world
        .get::<PlayerActorData>(player)
        .map_or(DVec3::ZERO, |data| {
            DVec3::from_array(data.entered_bed.map(f64::from))
        });
    let bed = any_bed_at(world, head).filter(|bed| bed.head == head);
    let spot = bed.map_or(head, |bed| {
        let crosses = zones::crosses_borders(world, player);
        stand_up(world, bed.head, bed.direction, entered, crosses)
    });
    spot.as_dvec3() + DVec3::new(0.5, WAKE_RISE + PLAYER_EYE_HEIGHT, 0.5)
}

/// Where a player is saved: a sleeper standing up beside its bed, not
/// inside it.
pub fn saved_eye(world: &World, player: Entity) -> Option<DVec3> {
    let sleeping = world.get::<Sleeping>(player)?;
    Some(standing_eye(world, player, sleeping.head))
}

/// System (exclusive, after the clock and this tick's block changes):
/// players leaving their bed, sleepers whose bed is gone, the day come
/// (BDS 1.26.51: `/time set 1000` woke a sleeper in that tick), and the
/// night skip, which only sleepers at home bring; then the counts the next
/// joins announce.
pub fn tick_sleepers(world: &mut World) {
    wake_sleepers(world);
    if crate::dimension::is_home(world) {
        pass_the_night(world);
    }
    let sleepers = Tally::of(world, None);
    world
        .resource::<StartGameWorldState>()
        .set_sleepers(sleepers);
}

/// Wake the sleepers whose wake is queued, whose bed is gone or whose night
/// is over by the clock.
fn wake_sleepers(world: &mut World) {
    let queued = std::mem::take(&mut world.get_resource_or_init::<WakeQueue>().0);
    for (player, cause) in queued {
        if cause == WakeCause::Moved {
            // A plugin's teleport ends a ride too.
            use crate::entity::riding::{Leave, dismount};
            dismount(world, player, Leave::Moved);
        }
        wake(world, player, cause);
    }
    let mut sleepers = world.query::<(Entity, &Sleeping)>();
    let sleepers: Vec<(Entity, Sleeping)> = sleepers
        .iter(world)
        .map(|(entity, sleeping)| (entity, *sleeping))
        .collect();
    let day = !sleepers.is_empty() && clock::is_daytime(world);
    for &(player, sleeping) in &sleepers {
        if day || !still_lies(world, sleeping.head) {
            wake(world, player, WakeCause::Woken);
        }
    }
}

/// The night skip.
fn pass_the_night(world: &mut World) {
    let players = players(world, None);
    let counted = players.iter().filter(|(_, counts, _)| *counts).count();
    let asleep: Vec<Entity> = players
        .iter()
        .filter(|(_, _, sleeping)| *sleeping)
        .map(|(entity, ..)| *entity)
        .collect();
    if asleep.is_empty() {
        return;
    }
    let percentage = world.resource::<GameRules>().players_sleeping_percentage;
    let now = world.resource::<TickCounter>().current;
    // As many sleepers as needed must each have slept long enough (BDS
    // 1.26.51: with one of two needed, the morning came 100 ticks after the
    // first sleeper although the second lay down 50 ticks later; with both
    // needed, 100 ticks after the second).
    let rested = asleep
        .iter()
        .filter(|player| {
            world
                .get::<Sleeping>(**player)
                .is_some_and(|sleeping| now.saturating_sub(sleeping.since) >= SLEEP_TICKS)
        })
        .count();
    if rested < sleepers_needed(counted, percentage) {
        return;
    }
    for player in asleep {
        wake(world, player, WakeCause::Morning);
    }
    if world.resource::<GameRules>().do_daylight_cycle {
        let ticks = world.resource::<WorldTime>().ticks;
        let morning = (ticks.div_euclid(WorldTime::DAY_TICKS) + 1) * WorldTime::DAY_TICKS;
        clock::jump_to(world, morning.min(WorldTime::MAX));
    }
    crate::world::weather::cycle::night_passed(world);
}

/// `player` died: it wakes if asleep, and every player gets the
/// sleeping-players event (BDS 1.26.51 sends it at every death).
pub fn player_died(world: &mut World, player: Entity) {
    wake(world, player, WakeCause::Gone);
    send_sleeping_players(world);
}

/// Whether a bed set `player`'s respawn point and is gone from where it stood. One
/// that cannot be looked at counts as there. `world` is the dimension of the point.
pub(super) fn lost_its_bed(world: &World, player: Entity) -> bool {
    AnchorSpawn::of(world, player).is_none()
        && world
            .get::<PlayerSpawnPoint>(player)
            .and_then(|point| point.bed)
            .is_some_and(|head| is_bed_head(world, head) == Some(false))
}

/// Before `player` respawns: drop a respawn point whose bed is gone and
/// tell the player (`tile.bed.notValid`, without the grey prefix). The bed's
/// column has to be in memory (`respawn::apply_respawn_requests` waits for
/// it): a bed that cannot be looked at counts as there.
///
/// An anchor's point is looked after in [`super::anchor_spawn`].
pub fn check_spawn_bed(world: &mut World, player: Entity) {
    if !lost_its_bed(world, player) {
        return;
    }
    world.entity_mut(player).remove::<PlayerSpawnPoint>();
    send(
        world,
        player,
        text_object(serde_json::json!({ "rawtext": [{ "translate": "tile.bed.notValid" }] })),
    );
}
