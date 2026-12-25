//! The push a firework rocket gives a gliding player.
//!
//! Measured on BDS 1.26.51 (`item_use/testdata/bds-rockets.jsonl`: two
//! rockets used in one glide, with 114 ticks of corrections BDS sent its
//! simulated player): the player's client gets `MovementEffect` `GlideBoost`
//! with the rocket's lifetime in ticks and its latest input tick, and as many
//! of its next inputs are boosted. In a boosted input the velocity goes
//! halfway to 1.5 times the look and gains a tenth of the look, after the
//! glide's steering and before its drag. Played back from one correction,
//! that rule meets the 19 later ones within 0.0001 blocks a tick.
//!
//! The server's copy of the player ([`PlayerMotion`]) takes the boost as an
//! [`Impulse`] before each of those inputs. It counts them itself and starts from
//! its own velocity: nothing the client reports makes a rocket faster. The rule
//! is `unastar_rules::movement::impulse::boosted`.

use bevy_ecs::prelude::*;
use jolyne::valentine::types::{ActorRuntimeId, EnumsMovementEffectType};
use jolyne::valentine::{McpePacket, MovementEffectPacket};
use unastar_rules::movement::impulse::Impulse;

use crate::entity::components::{PlayerSession, RuntimeEntityId, input_tick_of};
use crate::entity::player_life::authority::PlayerMotion;

/// Boost `player`'s glide for its next `ticks` inputs and tell its client. A
/// second rocket starts the count over; it does not push twice as hard.
pub(super) fn start(world: &mut World, player: Entity, ticks: u64) {
    if let (Some(session), Some(runtime_id)) = (
        world.get::<PlayerSession>(player),
        world.get::<RuntimeEntityId>(player),
    ) {
        let _ = session.send(McpePacket::from(MovementEffectPacket {
            target_runtime_id: ActorRuntimeId {
                actor_runtime_id: runtime_id.0 as u64,
            },
            effect_id: EnumsMovementEffectType::GlideBoost,
            effect_duration: i32::try_from(ticks).unwrap_or(i32::MAX),
            tick: input_tick_of(world, player),
        }));
    }
    if let Some(mut motion) = world.get_mut::<PlayerMotion>(player) {
        motion.give(Impulse::Rocket { inputs: ticks });
    }
}
