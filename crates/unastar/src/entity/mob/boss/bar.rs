//! `minecraft:boss`: the bar with a boss's name and health that every player
//! within `hud_range` sees.
//!
//! A player in range whose client was sent the boss gets `BossEvent` `Add`, and
//! `Remove` once they leave, their client loses the boss or it is gone; between
//! them a change of the health or the name is sent once a tick at most.
//!
//! BDS 1.26.51 sends the ender dragon's bar purple, as
//! `entity.ender_dragon.name`, and `Add` again about every 21 ticks (Q21 in
//! `docs/research/dimensions-bds-1.26.51.md`), so all three hold for every boss
//! here. Provisional: the distance runs from the boss's feet to the player's
//! eyes, the bar has no notches, and changes between two `Add` are sent at once.
//! `should_darken_sky` is not sent: the packet has no field for it.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use jolyne::valentine::types::{
    ActorUniqueId, EnumsBossBarColor, EnumsBossBarOverlay, EnumsBossEventUpdateType,
};
use jolyne::valentine::{BossEventPacket, McpePacket};
use unastar_data::actor_components::body;

use crate::ecs::TickCounter;
use crate::entity::components::{ActorViewers, Health, Player, PlayerSession, Position, RuntimeId};
use crate::entity::definition::{ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::insert_infallible;
use crate::entity::player_life::death::actor_name;

/// `minecraft:boss`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct BossConfig {
    /// Blocks within which players see the bar.
    pub hud_range: f64,
    /// Shown instead of the actor's name, unless empty.
    pub name: String,
}

/// The bars players see, by boss.
#[derive(Resource, Debug, Default)]
pub struct BossBars(HashMap<Entity, Bar>);

/// Ticks until a player who sees a bar is sent `Add` for it again.
const REPEAT_TICKS: u64 = 21;

#[derive(Debug, Clone, PartialEq)]
struct Bar {
    actor: i64,
    name: String,
    /// The share of its health the boss has left.
    health: f32,
    /// Who sees it, and the tick they are sent `Add` again.
    viewers: HashMap<Entity, u64>,
}

impl Bar {
    fn send(&self, world: &World, viewer: Entity, event: EnumsBossEventUpdateType) {
        let Some(session) = world.get::<PlayerSession>(viewer) else {
            return;
        };
        let _ = session.send(McpePacket::from(BossEventPacket {
            target_actor_id: ActorUniqueId {
                actor_unique_id: self.actor,
            },
            event_type: event,
            name: self.name.as_str().into(),
            filtered_name: self.name.as_str().into(),
            health_percent: self.health,
            color: EnumsBossBarColor::Purple,
            overlay: EnumsBossBarOverlay::Progress,
        }));
    }

    /// Bring everyone who saw `before` or sees this bar up to date.
    fn show(&mut self, world: &World, before: Option<&Bar>, now: u64) {
        let mut viewers = std::mem::take(&mut self.viewers);
        for (&viewer, again) in &mut viewers {
            let seen = before.and_then(|bar| Some((bar, *bar.viewers.get(&viewer)?)));
            let Some((before, due)) = seen.filter(|(_, due)| now < *due) else {
                self.send(world, viewer, EnumsBossEventUpdateType::Add);
                continue;
            };
            *again = due;
            if before.health.to_bits() != self.health.to_bits() {
                self.send(world, viewer, EnumsBossEventUpdateType::UpdatePercent);
            }
            if before.name != self.name {
                self.send(world, viewer, EnumsBossEventUpdateType::UpdateName);
            }
        }
        for viewer in before.into_iter().flat_map(|bar| bar.viewers.keys()) {
            if !viewers.contains_key(viewer) {
                self.send(world, *viewer, EnumsBossEventUpdateType::Remove);
            }
        }
        self.viewers = viewers;
    }
}

/// The name of a boss without one of its own: its translation key, which death
/// messages have after a `%`, or its name tag.
fn name(world: &World, boss: Entity) -> String {
    let name = actor_name(world, boss);
    match name.strip_prefix('%') {
        Some(key) if key.starts_with("entity.") => key.to_owned(),
        _ => name,
    }
}

type Boss = (
    Entity,
    &'static BossConfig,
    &'static RuntimeId,
    &'static Position,
    &'static Health,
    &'static ActorViewers,
);

/// System (exclusive, `NetworkSendSet`): show, change and take away the boss
/// bars.
pub fn sync_boss_bars(
    world: &mut World,
    bosses: &mut QueryState<Boss, With<MobKind>>,
    players: &mut QueryState<(Entity, &Position), (With<Player>, With<PlayerSession>)>,
) {
    let mut shown = std::mem::take(&mut world.resource_mut::<BossBars>().0);
    let now = world.resource::<TickCounter>().current;
    let view: &World = world;
    let mut bars: HashMap<Entity, Bar> = bosses
        .iter(view)
        .map(|(boss, config, id, feet, health, seen_by)| {
            let bar = Bar {
                actor: id.0,
                name: if config.name.is_empty() {
                    name(view, boss)
                } else {
                    config.name.clone()
                },
                health: (health.current / health.max.max(f32::MIN_POSITIVE)).clamp(0.0, 1.0),
                viewers: players
                    .iter(view)
                    .filter(|(player, eyes)| {
                        eyes.0.distance(feet.0) <= config.hud_range
                            && seen_by.viewers.contains(player)
                    })
                    .map(|(player, _)| (player, now + REPEAT_TICKS))
                    .collect(),
            };
            (boss, bar)
        })
        .collect();
    for (boss, bar) in &mut bars {
        bar.show(world, shown.remove(boss).as_ref(), now);
    }
    // The bosses that died away, were unloaded or are bosses no more.
    for bar in shown.into_values() {
        for viewer in bar.viewers.keys() {
            bar.send(world, *viewer, EnumsBossEventUpdateType::Remove);
        }
    }
    world.resource_mut::<BossBars>().0 = bars;
}

/// Register the boss kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert_infallible(builder, |b: body::Boss| BossConfig {
        hud_range: f64::from(b.hud_range.max(0)),
        name: b.name,
    })
}
