//! Movement domain system.
//!
//! Processes PlayerAuthInput and PlayerAction packets, updating position,
//! rotation, input state, the sneak and flight flags and the fall the player
//! life systems resolve. The position is the server's own copy of the
//! player: each input is simulated and the position the client reports is
//! judged against it, as BDS 1.26.51 does (`player_life::authority`, which
//! answers with `CorrectPlayerMovePrediction`); inputs the simulation does
//! not cover are trusted within [`MAX_AUTH_INPUT_MOVE_DELTA_PER_TICK`].
//! An input past what the player's time allows ([`InputPace`]) is not played: it
//! turns the player, and what it starts or stops counts, but it moves nobody, ends
//! or begins no fall, advances no break and is not relayed; a client that says it
//! is elsewhere is corrected.
//! A client's flight toggles count only in a game mode that can fly. A
//! player that rides stays on its seat (`entity::riding`): neither its position
//! nor its movement toggles are read here; what it says of a vehicle is judged
//! by `entity::vehicle::steer`.
//! Each input's move (the copy's) and the sprint, swim and glide toggles it
//! asks for go to [`PlayerMoves`], which `player_life::motion::settle_moves`
//! applies right after (acceptance, `MOVING`, food exhaustion). Forwards
//! block actions from AuthInput to the block packet queue. (`PlayerAction`
//! respawn is routed to `player_life::respawn` instead.)

use bevy_ecs::prelude::*;
use bevy_ecs::query::QueryData;
use bevy_ecs::system::SystemParam;
use glam::DVec3;
use tracing::trace;

/// Farthest one trusted `PlayerAuthInput` may move a player from its
/// server-tracked position (from the server's copy, for a player that has
/// one: [`MAX_TRUSTED_MOVE`]).
const MAX_AUTH_INPUT_MOVE_DELTA_PER_TICK: f64 = MAX_TRUSTED_MOVE as f64;

use super::packet_queues::{
    BlockAction, BlockPacketQueue, MovementEvents, MovementInput, MovementPacketQueue,
};
use crate::command::Operator;
use crate::ecs::events::ServerEvent;
use crate::ecs::resources::RealTime;
use crate::entity::components::transform::{Position, Rotation};
use crate::entity::components::{
    ArmourInventory, Effects, GameMode, PlayerInput, PlayerSession, PlayerState,
};
use crate::entity::mob::environment::exposure::Freezing;
use crate::entity::player_life::authority::{
    Elytra, Judgement, LoadedBlocks, MAX_TRUSTED_MOVE, MotionTable, Outcome, PlayerMotion,
    Situation, Trust, WorldTerrain, movement_effects_of, movement_gear_of,
};
use crate::entity::player_life::environment::{FallStep, PlayerFall};
use crate::entity::player_life::motion::{Move, PlayerMoves, Toggles};
use crate::entity::player_life::pvp::{InputStart, Swing};
use crate::entity::riding::Riding;
use crate::entity::solid::{self, Solids};
use crate::entity::vehicle::steer::{SteerReport, SteerReports};
use crate::protection::settling::{Moment, Nearby};
use crate::protection::{Exploit, Guard};
use crate::server::game::client_packets::permissions::{Ability, GivenAccess, access};
use crate::server::game::elytra::worn_elytra;
use crate::server::game::types::BlockRegistryResource;
use crate::world::ChunkManager;
use crate::world::ecs::ChunkData;
use jolyne::valentine::types::{EnumsPlayerActionType, EnumsPlayerAuthInputPacketPayloadInputData};
use jolyne::valentine::{CorrectPlayerMovePredictionPacket, McpePacket};
use unastar_rules::movement::pace::{Pace, TICK};
use unastar_rules::movement::{Among, Solid, pitch_in_range, yaw_in_range};

/// The movement inputs a player may still send ([`Pace`]). Apart from its
/// [`PlayerMotion`], which starts anew when it gets off a mount.
#[derive(Component, Debug, Default)]
pub struct InputPace(Pace);

/// The players' [`InputPace`], and the time that went by.
#[derive(SystemParam)]
pub struct Pacing<'w, 's> {
    paces: Query<'w, 's, &'static mut InputPace>,
    time: Option<Res<'w, RealTime>>,
}

impl Pacing<'_, '_> {
    /// A server tick went by: the time since the last one, also for a player that
    /// came from another dimension, whose own ticks do not count.
    fn tick(&mut self) {
        let passed = self.time.as_ref().map_or(TICK, |time| time.passed());
        for mut pace in &mut self.paces {
            pace.0.tick(passed);
        }
    }
}

/// What the simulation reads about a player besides its movement.
#[derive(QueryData)]
pub(crate) struct Condition {
    mode: &'static GameMode,
    effects: Option<&'static Effects>,
    /// The cold of powder snow slows it.
    freezing: Option<&'static Freezing>,
    /// An elytra, movement enchantments, leather boots.
    armour: Option<&'static ArmourInventory>,
    given: Option<&'static GivenAccess>,
    operator: Has<Operator>,
}

/// The player state the movement packets write.
type MovingPlayers<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Position,
        &'static mut Rotation,
        &'static mut PlayerState,
        &'static mut PlayerInput,
        Option<&'static mut PlayerFall>,
        Option<&'static mut PlayerMoves>,
        Option<&'static mut PlayerMotion>,
        Option<Condition>,
    ),
>;

/// The world the movement simulation reads, when the server has one.
pub(crate) struct MovementWorld<'a, 'w, 's> {
    chunks: Option<&'a ChunkManager>,
    chunk_data: &'a Query<'w, 's, &'static ChunkData>,
    registry: Option<&'a BlockRegistryResource>,
    table: Option<&'a MotionTable>,
    /// Players that ride: their mount moves them, whatever they report.
    riders: &'a Query<'w, 's, (), With<Riding>>,
    /// The actors and moving pistons players stand on and run into.
    solids: &'a [Solid],
    /// Clients say where they are ([`Exploit::FalsePosition`] is open).
    trusted: bool,
}

impl<'a, 'w, 's> MovementWorld<'a, 'w, 's> {
    /// The blocks and the motion table, when the server has a world.
    fn terrain_parts(&self) -> Option<(LoadedBlocks<'a, 'w, 's>, &'a MotionTable)> {
        Some((
            LoadedBlocks {
                manager: self.chunks?,
                chunks: self.chunk_data,
                registry: &self.registry?.0,
            },
            self.table?,
        ))
    }
}

/// Who rides, and where what a rider's input says about its mount goes. One
/// parameter, as a system can have sixteen.
#[derive(SystemParam)]
pub struct RidingInputs<'w, 's> {
    riders: Query<'w, 's, (), With<Riding>>,
    steering: Option<ResMut<'w, SteerReports>>,
    drivers: Option<ResMut<'w, crate::entity::mob::mounts::steer::DriverInputs>>,
}

/// ECS system: drain movement packet queue and apply state changes.
///
/// Runs in `PacketApplySet`. Writes the movement components (Position, Rotation,
/// PlayerState, PlayerInput, PlayerFall, PlayerMoves, PlayerMotion), reads the loaded
/// chunks the movement simulation collides with, and sends each correction through
/// the player's session.
#[allow(clippy::too_many_arguments)]
pub fn apply_movement(
    mut queue: ResMut<MovementPacketQueue>,
    mut block_queue: ResMut<BlockPacketQueue>,
    mut events: ResMut<MovementEvents>,
    mut item_use: Option<ResMut<super::item_use::ItemUseQueue>>,
    mut players: MovingPlayers,
    mut relayed: Option<ResMut<crate::server::player_view::RelayedMoves>>,
    chunks: Option<Res<ChunkManager>>,
    chunk_data: Query<&'static ChunkData>,
    registry: Option<Res<BlockRegistryResource>>,
    table: Option<Res<MotionTable>>,
    sessions: Query<&PlayerSession>,
    mut starts: Query<&mut InputStart>,
    tick: Option<Res<crate::ecs::resources::TickCounter>>,
    sleepers: Query<(), With<crate::entity::player_life::sleep::Sleeping>>,
    (mut riding, mut pacing, solids): (RidingInputs, Pacing, Solids),
    mut guard: Guard,
) {
    let now = tick.map_or(0, |tick| tick.current);
    let _span = tracing::info_span!("apply_movement", count = queue.0.len()).entered();
    let solids = if queue.0.is_empty() {
        Vec::new()
    } else {
        solids.all()
    };
    let world = MovementWorld {
        solids: &solids,
        chunks: chunks.as_deref(),
        chunk_data: &chunk_data,
        registry: registry.as_deref(),
        table: table.as_deref(),
        riders: &riding.riders,
        trusted: guard.allows(Exploit::FalsePosition),
    };
    pacing.tick();
    // The copy glides only while the player does: the server may have refused the
    // glide since, or ended it with its elytra.
    for (_, _, state, .., motion, _) in &mut players {
        if let Some(mut motion) = motion.filter(|motion| motion.body.gliding)
            && !state.gliding
        {
            motion.end_glide();
        }
    }
    for (entity, mut input) in queue.0.drain(..) {
        if let MovementInput::AuthInput(pk) = &mut input {
            bring_angles_into_range(pk);
        }
        match input {
            MovementInput::AuthInput(pk) if sleepers.contains(entity) => {
                // A sleeper stays in its bed (`player_life::sleep`): its
                // inputs only turn it, and its viewers see it there. The
                // tick still follows them, for the packets about it, and a
                // flight ends (the other states ended when it lay down).
                if !auth_input_is_finite(&pk) {
                    continue;
                }
                if let Ok((position, mut rotation, mut state, mut latest, ..)) =
                    players.get_mut(entity)
                {
                    latest.tick = pk.client_tick.inputtick as i64;
                    if pk
                        .input_data
                        .contains(&EnumsPlayerAuthInputPacketPayloadInputData::Stopflying)
                    {
                        state.flying = false;
                    }
                    let (pitch, yaw) = (rotation.pitch, rotation.yaw);
                    rotation.pitch = pk.player_rotation.x;
                    rotation.yaw = pk.player_rotation.y;
                    rotation.head_yaw = pk.player_head_rotation;
                    if let Some(relayed) = relayed.as_mut() {
                        relayed.0.push(crate::server::player_view::RelayedMove {
                            player: entity,
                            position: position.0,
                            pitch,
                            yaw,
                            head_yaw: rotation.head_yaw,
                            tick: pk.client_tick.inputtick,
                        });
                    }
                }
            }
            MovementInput::AuthInput(pk) => {
                // The rotation before this input: what the relayed move
                // carries as the player's pitch and yaw.
                let before = players
                    .get(entity)
                    .ok()
                    .map(|(_, rotation, ..)| (rotation.pitch, rotation.yaw));
                // Combat: the attacker's state an attack of this tick sees
                // (`player_life::pvp`).
                if let (Ok(mut start), Ok((position, _, state, input, fall, ..))) =
                    (starts.get_mut(entity), players.get(entity))
                    && start.tick != now
                {
                    *start = InputStart {
                        tick: now,
                        swing: Swing {
                            eye: position.0,
                            on_ground: input.on_ground,
                            falling: fall.is_some_and(|fall| fall.fall.distance > 0.0),
                            sprinting: state.sprinting,
                            fall_distance: fall.map_or(0.0, |fall| fall.fall.distance),
                        },
                    };
                }
                let in_time = pacing
                    .paces
                    .get_mut(entity)
                    .map_or(true, |mut pace| pace.0.take());
                let counted = guard.counts();
                if counted && let Some(moment) = moment_of(entity, &players, &world) {
                    let round_trip = sessions.get(entity).ok().and_then(|s| s.round_trip());
                    guard.before_input(entity, moment, round_trip);
                }
                // A rejected input is rejected whole, block actions included.
                let Some(correction) =
                    process_auth_input(entity, &pk, in_time, &mut players, &mut events, &world)
                else {
                    guard.report_false_position(entity);
                    continue;
                };
                if counted && let Ok((position, ..)) = players.get(entity) {
                    guard.after_input(entity, position.0);
                }
                // One that is not played is corrected for coming too soon, as an
                // honest client's are after a long lag.
                if in_time && correction.is_some() {
                    guard.report_false_position(entity);
                }
                if let Some(correction) = correction
                    && let Ok(session) = sessions.get(entity)
                {
                    tracing::debug!(
                        entity = ?entity,
                        tick = correction.tick.inputtick,
                        position = ?correction.pos,
                        "Sent CorrectPlayerMovePrediction"
                    );
                    let _ = session.send(McpePacket::from(correction));
                }
                // What it says of the vehicle or mount it rides, to be judged
                // there: a mount goes no faster for more inputs either.
                if in_time && riding.riders.contains(entity) {
                    if let Some(steering) = riding.steering.as_mut() {
                        steering.push(entity, SteerReport::of(&pk));
                    }
                    if let Some(drivers) = riding.drivers.as_mut() {
                        drivers.0.push((
                            entity,
                            crate::entity::mob::mounts::steer::DriverInput::of(&pk),
                        ));
                    }
                }
                // Every played input is relayed to the player's viewers.
                if in_time
                    && let (Some(relayed), Some((pitch, yaw)), Ok((position, rotation, ..))) =
                        (relayed.as_mut(), before, players.get(entity))
                {
                    relayed.0.push(crate::server::player_view::RelayedMove {
                        player: entity,
                        position: position.0,
                        pitch,
                        yaw,
                        head_yaw: rotation.head_yaw,
                        tick: pk.client_tick.inputtick,
                    });
                }

                // A missed swing plays its sound; a jab packed into the
                // input is the same as one sent on its own.
                if let Some(queue) = item_use.as_mut() {
                    queue
                        .0
                        .extend(item_requests(&pk).map(|request| (entity, request)));
                }

                // Every played input goes to the block system, with or
                // without block actions: a break advances once per input.
                let actions = pk.player_block_actions.unwrap_or_default();
                if in_time {
                    block_queue
                        .0
                        .push((entity, BlockAction::AuthInputActions(actions)));
                } else {
                    block_queue
                        .0
                        .push((entity, BlockAction::HeldInputActions(actions)));
                }
            }
            MovementInput::PlayerAction(pk) => {
                process_player_action(entity, &pk, &mut players, &mut events);
            }
        }
    }
}

/// The item-use requests an accepted input carries: the `MissedSwing` flag
/// and an item use `UseAsAttack` packed into the input
/// (`PerformItemInteraction`), which BDS 1.26.51 answers like the
/// standalone transaction (spear capture).
fn item_requests(
    pk: &jolyne::valentine::PlayerAuthInputPacket,
) -> impl Iterator<Item = super::item_use::UseRequest> {
    use super::item_use::UseRequest;
    use jolyne::valentine::types::EnumsItemUseInventoryTransactionActionType as ItemUse;
    let swing = pk
        .input_data
        .contains(&EnumsPlayerAuthInputPacketPayloadInputData::Missedswing)
        .then_some(UseRequest::MissedSwing);
    let jab = pk
        .input_data
        .contains(&EnumsPlayerAuthInputPacketPayloadInputData::Performiteminteraction)
        .then_some(pk.item_use_transaction.as_ref())
        .flatten()
        .filter(|packed| packed.item_use_transaction.action_type == ItemUse::Useasattack)
        .map(|_| UseRequest::AttackAir);
    jab.into_iter().chain(swing)
}

/// Process a PlayerAuthInput packet: position, rotation, input flags, the
/// sneak and flight toggles; the move and the other toggles go to
/// [`PlayerMoves`]. Of one that is not `in_time` ([`InputPace`]) only the
/// rotation and the toggles count, which a client sends once and goes by.
/// Returns the correction to send, if any, or `None` for an input rejected whole.
fn process_auth_input(
    entity: Entity,
    pk: &jolyne::valentine::PlayerAuthInputPacket,
    in_time: bool,
    players: &mut MovingPlayers,
    events: &mut ResMut<MovementEvents>,
    world: &MovementWorld<'_, '_, '_>,
) -> Option<Option<CorrectPlayerMovePredictionPacket>> {
    let Ok((mut pos, mut rot, mut state, mut input, fall, moves, mut motion, condition)) =
        players.get_mut(entity)
    else {
        return None;
    };

    // NaN compares false with everything, so a non-finite value would slip past the delta
    // check below and poison the stored position, rotation or input for good.
    if !auth_input_is_finite(pk) {
        tracing::warn!(
            entity = ?entity,
            position = ?pk.position,
            rotation = ?pk.player_rotation,
            head_yaw = pk.player_head_rotation,
            move_vector = ?pk.move_vector,
            "Rejected non-finite PlayerAuthInput"
        );
        return None;
    }

    // The flight this input asks for, in a game mode that can fly (applied
    // once the input is accepted): a flying player's input is trusted.
    let input_data = &pk.input_data;
    let has = |flag| input_data.contains(&flag);
    use EnumsPlayerAuthInputPacketPayloadInputData as Flag;
    let may_fly = condition
        .as_ref()
        .is_some_and(|condition| condition.mode.allows_flight());
    let riding = world.riders.contains(entity);
    let flying =
        may_fly && !riding && (state.flying || has(Flag::Startflying)) && !has(Flag::Stopflying);

    let old_pos = pos.0;
    let situation = condition
        .as_ref()
        .map_or_else(Situation::default, |condition| {
            let mut situation = situation_of(condition, flying || world.trusted);
            if flying {
                // It closes an elytra, and none opens before it ends (BDS 1.26.51,
                // `fly_*` of `corpus-elytra.json`).
                situation.elytra = Elytra::None;
            }
            situation
        });
    if let (Some(motion), Some(condition)) = (&mut motion, &condition) {
        let crosses = crosses_borders(condition);
        if motion.crosses_borders != crosses {
            motion.crosses_borders = crosses;
        }
    }
    let outcome = if riding {
        crate::entity::riding::seats::seated(old_pos)
    } else {
        judge_position(entity, pk, in_time, old_pos, motion, &situation, world)?
    };
    let new_pos = outcome.position;
    pos.0 = new_pos;
    state.flying = flying;

    // Update rotation
    rot.pitch = pk.player_rotation.x;
    rot.yaw = pk.player_rotation.y;
    rot.head_yaw = pk.player_head_rotation;

    input.tick = pk.client_tick.inputtick as i64;

    // The sneak toggles apply here; sprint, swim and glide are settled with
    // the world at hand (`player_life::motion`).
    let mut toggle_sneak = None;
    if has(Flag::Startsneaking) {
        state.sneaking = true;
        toggle_sneak = Some(true);
    }
    if has(Flag::Stopsneaking) {
        state.sneaking = false;
        toggle_sneak = Some(false);
    }
    let sneak_event = toggle_sneak.map(|is_sneaking| ServerEvent::PlayerToggleSneak {
        entity,
        is_sneaking,
    });
    let toggles = if riding {
        Toggles::default()
    } else {
        Toggles {
            start_sprint: has(Flag::Startsprinting),
            stop_sprint: has(Flag::Stopsprinting),
            start_swim: has(Flag::Startswimming),
            stop_swim: has(Flag::Stopswimming),
            start_glide: has(Flag::Startgliding),
            stop_glide: has(Flag::Stopgliding),
        }
    };
    if !in_time {
        // Nothing else: no move, so no landing, no fall that begins anew, no jump,
        // no exhaustion and no end of `MOVING` or of a push.
        if let Some(mut moves) = moves {
            moves.ask(toggles);
        }
        events.0.extend(sneak_event);
        return Some(outcome.correction);
    }

    // Update input
    let was_jumping = input.jumping;
    input.move_x = pk.move_vector.x;
    input.move_z = pk.move_vector.y;
    input.jumping = input_data.contains(&EnumsPlayerAuthInputPacketPayloadInputData::Jumping)
        || input_data.contains(&EnumsPlayerAuthInputPacketPayloadInputData::Startjumping);
    let jumped = input.jumping && !was_jumping;
    input.sneaking = input_data.contains(&EnumsPlayerAuthInputPacketPayloadInputData::Sneaking);
    input.sprinting = input_data.contains(&EnumsPlayerAuthInputPacketPayloadInputData::Sprinting);
    // Kept by a knockback (`player_life::hurt`): the copy's, never what the
    // client says, which the push would hand back to the copy as its own.
    input.velocity = outcome.velocity;
    // The ground contact after the move: the copy's.
    input.on_ground = outcome.on_ground;

    if let Some(mut fall) = fall {
        fall.after_move(FallStep {
            dy: new_pos.y - old_pos.y,
            on_ground: input.on_ground,
            flying: state.flying,
            glide: outcome.glide,
            late_push: outcome.late_push,
        });
        // A slow-falling body counts no fall, as a mob's does not (BDS
        // 1.26.51: a cow slow falling 20 blocks lands unhurt).
        if situation.effects.slow_falling {
            *fall = PlayerFall::default();
        }
        if fall.fall.landed.is_some() {
            fall.landed_from = Some(old_pos - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT);
        }
    }
    if let Some(mut moves) = moves {
        // Only a copy that moves glides: one that rides, or is not there, tells nothing.
        if outcome.judgement != Judgement::Trusted(Trust::Unsimulated) {
            moves.glided(input.tick, state.gliding, outcome.glide.is_some());
        }
        moves.record(
            Move {
                delta: new_pos - old_pos,
                jumped: outcome.jumped,
                on_ground: input.on_ground,
            },
            pk.move_vector.y > 0.0,
            toggles,
        );
    }

    // Emit events
    if old_pos.distance_squared(new_pos) > 1e-3 {
        events.0.push(ServerEvent::PlayerMove {
            entity,
            from: (old_pos.x, old_pos.y, old_pos.z),
            to: (new_pos.x, new_pos.y, new_pos.z),
        });
    }
    if jumped {
        events.0.push(ServerEvent::PlayerJump { entity });
    }
    events.0.extend(sneak_event);
    Some(outcome.correction)
}

/// The player as its next input finds it, for [`Guard::before_input`].
fn moment_of(
    entity: Entity,
    players: &MovingPlayers,
    world: &MovementWorld<'_, '_, '_>,
) -> Option<Moment> {
    let (position, _, _, _, _, _, motion, condition) = players.get(entity).ok()?;
    Some(Moment {
        eye: position.0,
        pushed: motion.is_some_and(|motion| motion.just_pushed() || motion.authority.resting()),
        riding: world.riders.contains(entity),
        // Not the cold, which changes with every tick and only a little.
        effects: movement_effects_of(condition.and_then(|condition| condition.effects), None),
        blocks: world
            .terrain_parts()
            .map_or_else(Nearby::none, |(blocks, _)| {
                Nearby::around(&blocks, position.0)
            }),
    })
}

/// The input's outcome: the server's copy judges it, or, for a player
/// without one (no world to simulate in), the reported position is taken
/// within [`MAX_AUTH_INPUT_MOVE_DELTA_PER_TICK`] of `old_pos`. One that is not
/// `in_time` leaves the copy where it is. `None` rejects the input whole.
fn judge_position(
    entity: Entity,
    pk: &jolyne::valentine::PlayerAuthInputPacket,
    in_time: bool,
    old_pos: DVec3,
    motion: Option<Mut<PlayerMotion>>,
    situation: &Situation,
    world: &MovementWorld<'_, '_, '_>,
) -> Option<Outcome> {
    let reported = DVec3::new(
        f64::from(pk.position.x),
        f64::from(pk.position.y),
        f64::from(pk.position.z),
    );
    let outcome = match (motion, world.terrain_parts()) {
        (Some(mut motion), _) if !in_time => Some(motion.hold(pk)),
        (None, _) if !in_time => Some(Outcome {
            position: old_pos,
            ..Outcome::reported(pk)
        }),
        (Some(mut motion), Some((blocks, table))) => {
            let terrain = WorldTerrain {
                blocks: &blocks,
                table,
            };
            let near = solid::near(world.solids, old_pos);
            let among = Among {
                terrain: &terrain,
                solids: &near,
            };
            motion.input(pk, &among, situation)
        }
        _ => (old_pos.distance(reported) <= MAX_AUTH_INPUT_MOVE_DELTA_PER_TICK)
            .then(|| Outcome::reported(pk)),
    };
    if outcome.is_none() {
        tracing::warn!(
            entity = ?entity,
            from = ?old_pos,
            to = ?reported,
            "Rejected implausible PlayerAuthInput movement delta"
        );
    }
    outcome
}

/// What the movement authority reads about a player besides its movement;
/// `flying` is the flight the input asks for, in a game mode that can fly, or a
/// world that trusts its clients like flying ones.
fn situation_of(condition: &ConditionItem<'_, '_>, flying: bool) -> Situation {
    Situation {
        flight: flying || *condition.mode == GameMode::Spectator,
        elytra: condition.armour.map_or(Elytra::None, worn_elytra),
        effects: movement_effects_of(condition.effects, condition.freezing),
        gear: movement_gear_of(condition.armour),
    }
}

/// Whether border blocks let a player through: an operator in creative mode, as BDS
/// does, and a spectator, whom no block stops.
fn crosses_borders(condition: &ConditionItem<'_, '_>) -> bool {
    match condition.mode {
        GameMode::Spectator => true,
        GameMode::Creative => {
            access(condition.given, condition.operator).has(Ability::OperatorCommands)
        }
        _ => false,
    }
}

/// Turn a pitch and yaws no head can have into ones it can ([`pitch_in_range`],
/// [`yaw_in_range`]), before anything reads them: the server's copy, a riptide's
/// launch, and the player's [`Rotation`], by which it throws, shoots, clicks and
/// steers, and which its viewers are told. What is no number stays none.
fn bring_angles_into_range(pk: &mut jolyne::valentine::PlayerAuthInputPacket) {
    pk.player_rotation.x = pitch_in_range(pk.player_rotation.x);
    pk.player_rotation.y = yaw_in_range(pk.player_rotation.y);
    pk.player_head_rotation = yaw_in_range(pk.player_head_rotation);
}

/// Whether every value the server takes from a `PlayerAuthInput` (position, rotation,
/// head yaw, move vector and the velocity a trusted input reports) is finite.
fn auth_input_is_finite(pk: &jolyne::valentine::PlayerAuthInputPacket) -> bool {
    [
        pk.position.x,
        pk.position.y,
        pk.position.z,
        pk.pos_delta.x,
        pk.pos_delta.y,
        pk.pos_delta.z,
        pk.player_rotation.x,
        pk.player_rotation.y,
        pk.player_head_rotation,
        pk.move_vector.x,
        pk.move_vector.y,
        pk.pos_delta.x,
        pk.pos_delta.y,
        pk.pos_delta.z,
    ]
    .iter()
    .all(|value| value.is_finite())
}

/// Process a PlayerAction packet: sprint/sneak state, StartBreak event.
fn process_player_action(
    entity: Entity,
    pk: &jolyne::valentine::PlayerActionPacket,
    players: &mut MovingPlayers,
    events: &mut ResMut<MovementEvents>,
) {
    trace!(action = ?pk.action, "PlayerAction received");

    match pk.action {
        EnumsPlayerActionType::Startjump => {
            trace!("Player jumped");
        }
        EnumsPlayerActionType::Startdestroyblock => {
            events.0.push(ServerEvent::PlayerStartBreak {
                entity,
                position: (
                    pk.block_position.x,
                    pk.block_position.y,
                    pk.block_position.z,
                ),
                face: pk.face as u8,
            });
        }
        EnumsPlayerActionType::Startsneaking => {
            if let Ok((_, _, mut state, ..)) = players.get_mut(entity) {
                state.sneaking = true;
            }
        }
        EnumsPlayerActionType::Stopsneaking => {
            if let Ok((_, _, mut state, ..)) = players.get_mut(entity) {
                state.sneaking = false;
            }
        }
        EnumsPlayerActionType::Changedimensionack => {
            trace!("Player acknowledged dimension change");
        }
        EnumsPlayerActionType::Handledteleport => {
            trace!("Player handled teleport");
        }
        _ => {
            trace!(action = ?pk.action, "Unhandled player action");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_ecs::system::RunSystemOnce;
    use jolyne::valentine::PlayerAuthInputPacket;
    use jolyne::valentine::types::{Vec2, Vec3};

    const START: DVec3 = DVec3::new(0.5, 70.0, 0.5);

    /// A world with one player at [`START`] and the resources `apply_movement` reads.
    fn movement_world() -> (World, Entity) {
        let mut world = World::new();
        world.init_resource::<MovementPacketQueue>();
        world.init_resource::<BlockPacketQueue>();
        world.init_resource::<MovementEvents>();
        let player = world
            .spawn((
                Position(START),
                Rotation::new(10.0, 20.0),
                PlayerState::default(),
                PlayerInput::default(),
            ))
            .id();
        (world, player)
    }

    fn auth_input(position: [f32; 3], rotation: [f32; 2], head_yaw: f32) -> MovementInput {
        MovementInput::AuthInput(Box::new(PlayerAuthInputPacket {
            position: Vec3 {
                x: position[0],
                y: position[1],
                z: position[2],
            },
            player_rotation: Vec2 {
                x: rotation[0],
                y: rotation[1],
            },
            player_head_rotation: head_yaw,
            // Every input carries one block action, forwarded only if the input is accepted.
            player_block_actions: Some(vec![jolyne::valentine::PlayerBlockActionData {
                player_action_type: EnumsPlayerActionType::Startdestroyblock,
                ..Default::default()
            }]),
            ..Default::default()
        }))
    }

    fn forwarded_block_actions(world: &mut World) -> usize {
        world.resource_mut::<BlockPacketQueue>().0.drain(..).count()
    }

    /// Apply one input and return the player's position and (pitch, yaw, head yaw) after.
    fn apply(world: &mut World, player: Entity, input: MovementInput) -> (DVec3, [f32; 3]) {
        world
            .resource_mut::<MovementPacketQueue>()
            .0
            .push((player, input));
        world.run_system_once(apply_movement).unwrap();
        let rotation = *world.get::<Rotation>(player).unwrap();
        (
            world.get::<Position>(player).unwrap().0,
            [rotation.pitch, rotation.yaw, rotation.head_yaw],
        )
    }

    #[test]
    fn moves_within_the_delta_are_accepted_and_larger_ones_rejected() {
        let (mut world, player) = movement_world();
        // 63 blocks along x is inside the 64-block limit.
        let (pos, rotation) = apply(
            &mut world,
            player,
            auth_input([63.5, 70.0, 0.5], [5.0, 90.0], 95.0),
        );
        assert_eq!(pos, DVec3::new(63.5, 70.0, 0.5));
        assert_eq!(rotation, [5.0, 90.0, 95.0]);
        assert_eq!(world.resource::<MovementEvents>().0.len(), 1);
        assert_eq!(forwarded_block_actions(&mut world), 1);

        // 100 blocks from the tracked position is rejected whole: no move, no rotation.
        world.resource_mut::<MovementEvents>().0.clear();
        let (pos, rotation) = apply(
            &mut world,
            player,
            auth_input([163.5, 70.0, 0.5], [0.0, 0.0], 0.0),
        );
        assert_eq!(pos, DVec3::new(63.5, 70.0, 0.5));
        assert_eq!(rotation, [5.0, 90.0, 95.0]);
        assert!(world.resource::<MovementEvents>().0.is_empty());
        assert_eq!(
            forwarded_block_actions(&mut world),
            0,
            "rejected inputs act on no block"
        );
    }

    /// What a client sends as its pitch and yaws is any number; the player looks a way
    /// a head can. A yaw within a turn stays as sent, a head's too, as BDS passes them
    /// on, and a pitch keeps its sine, as BDS steers a swimmer by it.
    #[test]
    fn angles_no_head_can_have_are_brought_into_range() {
        let (mut world, player) = movement_world();
        for (sent, looks) in [
            ([-90.0, 360.0, -210.0], [-90.0, 360.0, -210.0]),
            ([120.0, 0.0, 0.0], [60.0, 0.0, 0.0]),
            ([-120.0, 0.0, 0.0], [-60.0, 0.0, 0.0]),
            ([-320.0, 1000.0, 5000.0], [40.0, -80.0, -40.0]),
        ] {
            let [pitch, yaw, head_yaw] = sent;
            let input = auth_input([0.5, 70.0, 0.5], [pitch, yaw], head_yaw);
            let (_, rotation) = apply(&mut world, player, input);
            assert_eq!(rotation, looks, "{sent:?}");
        }
        let huge = auth_input([0.5, 70.0, 0.5], [f32::MIN, f32::MAX], 1.0e9);
        let (_, [pitch, yaw, head_yaw]) = apply(&mut world, player, huge);
        assert!(pitch.abs() <= 90.0 && yaw.abs() <= 180.0 && head_yaw.abs() <= 180.0);
    }

    #[test]
    fn non_finite_positions_and_rotations_are_rejected() {
        let (mut world, player) = movement_world();
        let inputs = [
            auth_input([f32::NAN, 70.0, 0.5], [0.0, 0.0], 0.0),
            auth_input([0.5, f32::INFINITY, 0.5], [0.0, 0.0], 0.0),
            auth_input([0.5, 70.0, f32::NEG_INFINITY], [0.0, 0.0], 0.0),
            auth_input([0.5, 71.0, 0.5], [f32::NAN, 0.0], 0.0),
            auth_input([0.5, 71.0, 0.5], [0.0, f32::INFINITY], 0.0),
            auth_input([0.5, 71.0, 0.5], [0.0, 0.0], f32::NAN),
        ];
        for input in inputs {
            let (pos, rotation) = apply(&mut world, player, input);
            assert_eq!(pos, START);
            assert_eq!(rotation, [20.0, 10.0, 10.0]);
            assert_eq!(
                forwarded_block_actions(&mut world),
                0,
                "rejected inputs act on no block"
            );
        }
        let mut moving = PlayerAuthInputPacket {
            position: Vec3 {
                x: 0.5,
                y: 71.0,
                z: 0.5,
            },
            ..Default::default()
        };
        moving.move_vector.x = f32::NAN;
        let mut falling = moving.clone();
        falling.move_vector.x = 0.0;
        falling.pos_delta.y = f32::NAN;
        for input in [moving, falling] {
            let (pos, _) = apply(
                &mut world,
                player,
                MovementInput::AuthInput(Box::new(input)),
            );
            assert_eq!(pos, START);
        }
        assert!(world.resource::<MovementEvents>().0.is_empty());
    }
}
