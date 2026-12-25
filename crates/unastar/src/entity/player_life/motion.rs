//! What a player's movement changes beyond its position, as BDS 1.26.51 does
//! it for a moving client (`testdata/bds-1.26.51-movement.json`):
//!
//! - its sprint and glide, which are those of the server's copy of it
//!   (`super::authority`), whatever it says it starts or stops: a sprint starts only
//!   while moving forward without sneaking and goes on until then, a glide only in the
//!   air with an elytra in the chest slot and out of water; and the swim its inputs ask
//!   for, only in water. A swimmer that lets go stops swimming at once and sprinting a
//!   tick later. A toggle that asks for something else is refused, which
//!   is answered with the unchanged flag words and key 139, which also
//!   travel with the swim's and the late sprint's stop. Accepted changes
//!   reach the player and its viewers at once ([`super::actor_data`]);
//! - the `MOVING` flag: on while the player's last input moved it more than
//!   √0.001 blocks (`|Δ|² > 0.001`), checked on every tick with an input.
//!   A knockback counts as the move of the next input: BDS moves its copy
//!   of the player with the push at once, a tick before the client reports
//!   it (`push` phase: `MOVING` on with the input after the hit, whose own
//!   move was nothing);
//! - the food exhaustion of each move: 0.01 per block in water (any
//!   direction, swimming or not), a jump's 0.05 (0.2 sprinting) instead of
//!   the distance on the tick it jumps, the sprint's 0.1 per horizontal
//!   block on the ground, nothing in the air or walking
//!   (`minecraft:exhaustion_values`);
//! - [`InWater`], which the swim and the exhaustion read here and the recipe
//!   unlocks (`crate::crafting::unlocks`) at the end of the tick.
//!
//! The movement system (`server::game::movement`) records each accepted
//! input in [`PlayerMoves`]; [`settle_moves`] applies them with the world at
//! hand, right after it.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::actor_data::{self, Keys};
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    ArmourInventory, GameMode, Hunger, PlayerInput, PlayerState, Position,
};
use crate::entity::riding::Riding;
use crate::entity::systems::{BlockSource, LayeredBlocks};
use crate::registry::block::LiquidKind;
use crate::server::game::elytra::can_glide_with;
use crate::server::game::hunger::ExhaustionValues;

/// The squared distance one input must move the player for `MOVING`.
pub const MOVING_DISTANCE_SQ: f64 = 0.001;

/// One accepted input's move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Move {
    /// The position change (the eyes, as reported).
    pub delta: DVec3,
    /// The input started a jump (`StartJumping`).
    pub jumped: bool,
    /// The move ended against the ground (`VerticalCollision`).
    pub on_ground: bool,
}

/// The toggles one tick's inputs asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Toggles {
    pub start_sprint: bool,
    pub stop_sprint: bool,
    pub start_swim: bool,
    pub stop_swim: bool,
    pub start_glide: bool,
    pub stop_glide: bool,
}

/// A player's moves since the last tick, and the movement state BDS keeps
/// for it.
#[derive(Component, Debug, Clone, PartialEq, Default)]
pub struct PlayerMoves {
    pub moves: Vec<Move>,
    pub toggles: Toggles,
    /// The player's last input moved it ([`MOVING_DISTANCE_SQ`]).
    pub moving: bool,
    /// The move vector of the last input points forward.
    pub forward: bool,
    /// Each time the server's copy opened or closed its elytra since the last tick:
    /// the tick of the input, and whether it glides from then on.
    glides: Vec<(i64, bool)>,
    /// A swimmer let go: its sprint ends on the next tick.
    sprint_ends: bool,
    /// A knockback sent since the last input: the next input moves at
    /// least this much.
    push: Option<DVec3>,
}

impl PlayerMoves {
    /// The server pushed the player by `velocity` (a knockback).
    pub fn push(&mut self, velocity: DVec3) {
        self.push = Some(velocity);
    }

    /// Record one accepted input.
    pub fn record(&mut self, step: Move, forward: bool, toggles: Toggles) {
        self.moves.push(step);
        self.forward = forward;
        self.ask(toggles);
    }

    /// The input of client tick `tick` left the server's copy `gliding`; the player did
    /// `before` this server tick's inputs.
    pub fn glided(&mut self, tick: i64, before: bool, gliding: bool) {
        let before = self.glides.last().map_or(before, |(_, glides)| *glides);
        if gliding != before {
            self.glides.push((tick, gliding));
        }
    }

    /// Record what an input asks for beside its move: with the next one that is
    /// played, if it is not itself (`server::game::movement`).
    pub fn ask(&mut self, toggles: Toggles) {
        let t = &mut self.toggles;
        t.start_sprint |= toggles.start_sprint;
        t.stop_sprint |= toggles.stop_sprint;
        t.start_swim |= toggles.start_swim;
        t.stop_swim |= toggles.stop_swim;
        // The last word of a tick counts, as for the server's copy.
        if toggles.start_glide || toggles.stop_glide {
            t.start_glide = !toggles.stop_glide;
            t.stop_glide = toggles.stop_glide;
        }
    }
}

/// Whether the player's last input left it in water. Written only when that
/// changes, so change detection finds the players that got in or out.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InWater(pub bool);

/// Whether water (still, flowing or a waterlogged block's) is in any block
/// `player`'s box (0.6 × 1.8, from its feet) touches.
fn in_water(world: &World, feet: DVec3) -> bool {
    const INSET: f64 = 1.0e-3;
    let min = (feet + DVec3::new(-0.3 + INSET, INSET, -0.3 + INSET))
        .floor()
        .as_ivec3();
    let max = (feet + DVec3::new(0.3 - INSET, 1.8 - INSET, 0.3 - INSET))
        .floor()
        .as_ivec3();
    let registry = world.registry();
    let water = |id: Option<u32>| {
        id.and_then(|id| registry.liquid_state(id))
            .is_some_and(|liquid| liquid.kind == LiquidKind::Water)
    };
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                let pos = IVec3::new(x, y, z);
                // A waterlogged block's water is in the second layer.
                if water(world.block_at(pos)) || water(world.second_layer_at(pos)) {
                    return true;
                }
            }
        }
    }
    false
}

/// Whether `player` wears an elytra it can start a glide with.
fn may_glide(world: &World, player: Entity) -> bool {
    world
        .get::<ArmourInventory>(player)
        .is_some_and(|armour| can_glide_with(armour.chestplate()))
}

/// The exhaustion of one move.
fn exhaustion(step: &Move, sprinting: bool, in_water: bool, values: &ExhaustionValues) -> f32 {
    if in_water {
        return step.delta.length() as f32 * values.swim;
    }
    if step.jumped {
        return if sprinting {
            values.sprint_jump
        } else {
            values.jump
        };
    }
    if !step.on_ground {
        return 0.0;
    }
    let horizontal = step.delta.x.hypot(step.delta.z) as f32;
    horizontal
        * if sprinting {
            values.sprint
        } else {
            values.walk
        }
}

/// The outcome of one tick's toggles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Outcome {
    /// The movement state changed: send it at once.
    changed: bool,
    /// A toggle was refused: resend the flag words with key 139.
    refused: bool,
}

/// Apply one tick's inputs to `state` (see the module documentation), after which the
/// server's copy of the player `glides` and `sprints` or does not.
fn toggle(
    state: &mut PlayerState,
    moves: &mut PlayerMoves,
    in_water: bool,
    glides: bool,
    sprints: bool,
) -> Outcome {
    let mut out = Outcome::default();
    let t = std::mem::take(&mut moves.toggles);
    let late = std::mem::take(&mut moves.sprint_ends);
    let left_swim = t.stop_swim && state.swimming;
    if left_swim {
        state.swimming = false;
        out.changed = true;
    }
    out.refused |= if sprints {
        t.stop_sprint && state.sprinting
    } else {
        t.start_sprint && !state.sprinting
    };
    if left_swim && state.sprinting && !sprints && !late {
        // The swim ends now and the sprint on the next tick.
        moves.sprint_ends = true;
        out.refused = true;
    } else if state.sprinting != sprints {
        state.sprinting = sprints;
        out.changed = true;
        out.refused |= late;
    }
    if t.start_swim && !state.swimming {
        if in_water && state.sprinting {
            state.swimming = true;
            out.changed = true;
        } else {
            out.refused = true;
        }
    }
    out.refused |= t.start_glide && !state.gliding && !glides;
    out.changed |= state.gliding != glides;
    state.gliding = glides;
    out
}

/// Whether a player in `state` sprints after its moves, as it asks: one without a
/// copy (no world to simulate in), or that rides.
fn sprints_as_asked(state: &PlayerState, moves: &PlayerMoves) -> bool {
    let (asked, can) = (moves.toggles, moves.forward && !state.sneaking);
    let sprinting = state.sprinting && !moves.sprint_ends;
    let sprints = sprinting || (asked.start_sprint && can);
    sprints && (can || !asked.stop_sprint)
}

/// Whether `state` glides after `asked`, for a player without a copy (no world to
/// simulate in).
fn glides_as_asked(state: &PlayerState, asked: Toggles, can_start: bool) -> bool {
    !asked.stop_glide && (state.gliding || (asked.start_glide && can_start))
}

/// Tell of each opening and closing of `player`'s elytra this tick with the input that
/// did it, though several inputs came: BDS 1.26.51 does (`corpus-elytra.json`). What the
/// tick's last input did goes with everything else it changed ([`toggle`]).
fn show_glides(world: &mut World, player: Entity, glides: &[(i64, bool)]) {
    let Some(last) = world.get::<PlayerInput>(player).map(|input| input.tick) else {
        return;
    };
    let stamp = |world: &mut World, tick| {
        if let Some(mut input) = world.get_mut::<PlayerInput>(player) {
            input.tick = tick;
        }
    };
    for &(tick, gliding) in glides.iter().filter(|(tick, _)| *tick != last) {
        if let Some(mut state) = world.get_mut::<PlayerState>(player) {
            state.gliding = gliding;
        }
        stamp(world, tick);
        actor_data::send_changes(world, player, Keys::All);
        stamp(world, last);
    }
}

/// System (exclusive, right after the movement system): settle every
/// player's moves of this tick.
pub fn settle_moves(
    world: &mut World,
    players: &mut QueryState<(Entity, &PlayerMoves)>,
    mut due: Local<Vec<Entity>>,
) {
    due.extend(
        players
            .iter(world)
            .filter(|(_, moves)| !moves.moves.is_empty() || moves.sprint_ends)
            .map(|(player, _)| player),
    );
    if due.is_empty() {
        return;
    }
    let values = *world.get_resource_or_init::<ExhaustionValues>();
    for player in due.drain(..) {
        let Some(eyes) = world.get::<Position>(player).map(|p| p.0) else {
            continue;
        };
        let feet = eyes - DVec3::Y * PLAYER_EYE_HEIGHT;
        let water = in_water(world, feet);
        if let Some(mut known) = world.get_mut::<InWater>(player) {
            known.set_if_neq(InWater(water));
        }
        let Some(mut moves) = world.get_mut::<PlayerMoves>(player).map(|m| m.clone()) else {
            continue;
        };
        show_glides(world, player, &std::mem::take(&mut moves.glides));
        let steps = std::mem::take(&mut moves.moves);
        let on_ground = steps.last().is_some_and(|step| step.on_ground);
        if let Some(last) = steps.last() {
            let pushed = moves
                .push
                .take()
                .is_some_and(|push| push.length_squared() > MOVING_DISTANCE_SQ);
            moves.moving = pushed || last.delta.length_squared() > MOVING_DISTANCE_SQ;
        }
        let Some(mut state) = world.get::<PlayerState>(player).copied() else {
            continue;
        };
        let was_sprinting = state.sprinting;
        let copy = world.get::<super::authority::PlayerMotion>(player);
        let glides = copy.map(|motion| motion.body.gliding).unwrap_or_else(|| {
            let can_start = !on_ground && !water && may_glide(world, player);
            glides_as_asked(&state, moves.toggles, can_start)
        });
        let sprints = copy
            .filter(|_| world.get::<Riding>(player).is_none())
            .map_or_else(
                || sprints_as_asked(&state, &moves),
                |motion| motion.body.sprinting,
            );
        let outcome = toggle(&mut state, &mut moves, water, glides, sprints);
        let sprinting = state.sprinting;
        if sprinting != was_sprinting
            && let Some(mut events) =
                world.get_resource_mut::<crate::server::game::MovementEvents>()
        {
            events
                .0
                .push(crate::ecs::events::ServerEvent::PlayerToggleSprint {
                    entity: player,
                    is_sprinting: sprinting,
                });
        }
        *world.get_mut::<PlayerState>(player).expect("read above") = state;
        *world.get_mut::<PlayerMoves>(player).expect("read above") = moves;
        let survival = world
            .get::<GameMode>(player)
            .is_some_and(|mode| !matches!(mode, GameMode::Creative | GameMode::Spectator));
        if survival {
            let amount: f32 = steps
                .iter()
                .map(|step| exhaustion(step, sprinting, water, &values))
                .sum();
            if amount > 0.0
                && let Some(mut hunger) = world.get_mut::<Hunger>(player)
            {
                hunger.exhaust(amount);
            }
        }
        if outcome.refused {
            actor_data::resync(world, player);
        }
        if outcome.changed {
            actor_data::send_changes(world, player, Keys::All);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> PlayerState {
        PlayerState::default()
    }

    fn moving_forward() -> PlayerMoves {
        PlayerMoves {
            forward: true,
            ..Default::default()
        }
    }

    /// [`toggle`] for a player without a copy.
    fn settle(
        state: &mut PlayerState,
        moves: &mut PlayerMoves,
        in_water: bool,
        glides: bool,
    ) -> Outcome {
        let sprints = sprints_as_asked(state, moves);
        toggle(state, moves, in_water, glides, sprints)
    }

    /// A player sprints when its copy does, whether or not it says that it starts, and
    /// no longer.
    #[test]
    fn a_player_sprints_as_its_copy_does() {
        let mut s = state();
        let mut moves = moving_forward();
        let out = toggle(&mut s, &mut moves, false, false, true);
        assert!(out.changed && !out.refused && s.sprinting);
        let out = toggle(&mut s, &mut moves, false, false, false);
        assert!(out.changed && !out.refused && !s.sprinting);
        moves.toggles.start_sprint = true;
        let out = toggle(&mut s, &mut moves, false, false, false);
        assert!(out.refused && !out.changed && !s.sprinting);
    }

    #[test]
    fn a_sprint_starts_only_moving_forward_and_stops_only_after() {
        let mut s = state();
        let mut still = PlayerMoves::default();
        still.toggles.start_sprint = true;
        let out = settle(&mut s, &mut still, false, false);
        assert!(out.refused && !s.sprinting);

        let mut forward = moving_forward();
        forward.toggles.start_sprint = true;
        let out = settle(&mut s, &mut forward, false, false);
        assert!(out.changed && s.sprinting);

        // Letting go of the sprint key while still running: refused.
        forward.toggles.stop_sprint = true;
        let out = settle(&mut s, &mut forward, false, false);
        assert!(out.refused && s.sprinting);

        forward.forward = false;
        forward.toggles.stop_sprint = true;
        let out = settle(&mut s, &mut forward, false, false);
        assert!(out.changed && !out.refused && !s.sprinting);
    }

    #[test]
    fn a_swimmer_letting_go_stops_swimming_then_sprinting() {
        let mut s = PlayerState {
            sprinting: true,
            swimming: true,
            ..state()
        };
        let mut moves = PlayerMoves::default();
        moves.toggles.stop_sprint = true;
        moves.toggles.stop_swim = true;
        let out = settle(&mut s, &mut moves, true, false);
        assert!(out.changed && out.refused && !s.swimming && s.sprinting);
        let out = settle(&mut s, &mut moves, true, false);
        assert!(out.changed && out.refused && !s.sprinting);
        let out = settle(&mut s, &mut moves, true, false);
        assert_eq!(out, Outcome::default());
    }

    /// A client that starts and stops a glide in one tick does what it said last,
    /// as its copy does: neither glides without the other.
    #[test]
    fn the_last_glide_toggle_of_a_tick_counts() {
        let start = Toggles {
            start_glide: true,
            ..Default::default()
        };
        let stop = Toggles {
            stop_glide: true,
            ..Default::default()
        };
        let both = Toggles {
            start_glide: true,
            ..stop
        };
        for (gliding, asked, glides) in [
            (false, vec![start, stop], false),
            (false, vec![both], false),
            (true, vec![stop, start], true),
            (true, vec![start, stop], false),
        ] {
            let mut s = PlayerState { gliding, ..state() };
            let mut moves = moving_forward();
            for toggles in asked.clone() {
                moves.ask(toggles);
            }
            let now = glides_as_asked(&s, moves.toggles, true);
            settle(&mut s, &mut moves, false, now);
            assert_eq!(s.gliding, glides, "{gliding}, {asked:?}");
        }
    }

    #[test]
    fn swims_and_glides_need_water_and_air() {
        let mut s = state();
        let mut moves = moving_forward();
        moves.toggles.start_swim = true;
        assert!(settle(&mut s, &mut moves, false, false).refused);
        moves.toggles.start_sprint = true;
        moves.toggles.start_swim = true;
        let out = settle(&mut s, &mut moves, true, false);
        assert!(out.changed && s.swimming && s.sprinting);

        // It glides as its copy does, asked or not.
        let mut s = state();
        moves.toggles.start_glide = true;
        assert!(settle(&mut s, &mut moves, false, false).refused);
        moves.toggles.start_glide = true;
        let out = settle(&mut s, &mut moves, false, true);
        assert!(out.changed && !out.refused && s.gliding);
        moves.toggles.start_glide = true;
        assert_eq!(settle(&mut s, &mut moves, false, true), Outcome::default());
        let out = settle(&mut s, &mut moves, false, false);
        assert!(out.changed && !out.refused && !s.gliding);
        // Without a copy, as it asks: only where one can start.
        let start = Toggles {
            start_glide: true,
            ..Default::default()
        };
        assert!(!glides_as_asked(&s, start, false));
        assert!(glides_as_asked(&s, start, true));
    }

    #[test]
    fn exhaustion_follows_the_move() {
        let values = ExhaustionValues::vanilla();
        let ground = Move {
            delta: DVec3::new(0.3, 0.0, 0.4),
            jumped: false,
            on_ground: true,
        };
        assert_eq!(exhaustion(&ground, false, false, &values), 0.0);
        assert!((exhaustion(&ground, true, false, &values) - 0.05).abs() < 1e-6);
        let air = Move {
            on_ground: false,
            ..ground
        };
        assert_eq!(exhaustion(&air, true, false, &values), 0.0);
        let jump = Move {
            jumped: true,
            on_ground: false,
            ..ground
        };
        assert_eq!(exhaustion(&jump, false, false, &values), values.jump);
        assert_eq!(exhaustion(&jump, true, false, &values), values.sprint_jump);
        let sink = Move {
            delta: DVec3::new(0.0, -0.025, 0.0),
            jumped: false,
            on_ground: false,
        };
        assert!((exhaustion(&sink, false, true, &values) - 0.00025).abs() < 1e-8);
    }
}
