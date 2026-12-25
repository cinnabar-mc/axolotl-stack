//! `minecraft:boss`: the bar with a boss's name and health that every player
//! within `hud_range` sees.
//!
//! A player in range whose client was sent the boss gets `BossEvent` `Add`, and
//! `Remove` once they leave, their client loses the boss or it is gone; between
//! them a change of the health or the name is sent once a tick at most. No capture shows a boss bar. Provisional:
//! the distance runs from the boss's feet to the player's eyes, the bar is
//! purple without notches, and a boss without a name shows its translation
//! key, as death messages name it. `should_darken_sky` is not sent: the
//! packet has no field for it.

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::*;
use jolyne::valentine::types::{
    ActorUniqueId, EnumsBossBarColor, EnumsBossBarOverlay, EnumsBossEventUpdateType,
};
use jolyne::valentine::{BossEventPacket, McpePacket};
use unastar_data::actor_components::body;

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

#[derive(Debug, Clone, PartialEq)]
struct Bar {
    actor: i64,
    name: String,
    /// The share of its health the boss has left.
    health: f32,
    viewers: HashSet<Entity>,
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
    fn show(&self, world: &World, before: Option<&Bar>) {
        for &viewer in &self.viewers {
            let Some(before) = before.filter(|bar| bar.viewers.contains(&viewer)) else {
                self.send(world, viewer, EnumsBossEventUpdateType::Add);
                continue;
            };
            if before.health.to_bits() != self.health.to_bits() {
                self.send(world, viewer, EnumsBossEventUpdateType::UpdatePercent);
            }
            if before.name != self.name {
                self.send(world, viewer, EnumsBossEventUpdateType::UpdateName);
            }
        }
        for viewer in before.into_iter().flat_map(|bar| &bar.viewers) {
            if !self.viewers.contains(viewer) {
                self.send(world, *viewer, EnumsBossEventUpdateType::Remove);
            }
        }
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

/// Send `viewer` the whole bar of a raid (`mob::raid`), in the form BDS 1.26.51
/// sends a boss's: always `Add`, with an empty filtered name. Provisional: that
/// it is red and hangs on the viewer's own id, as a raid is no actor.
pub fn send_raid_bar(world: &World, viewer: Entity, name: &str, share: f32) {
    let Some(session) = world.get::<PlayerSession>(viewer) else {
        return;
    };
    let _ = session.send(McpePacket::from(BossEventPacket {
        target_actor_id: ActorUniqueId {
            actor_unique_id: crate::entity::mob::ai::wire_actor_id(world, viewer),
        },
        event_type: EnumsBossEventUpdateType::Add,
        name: name.into(),
        filtered_name: "".into(),
        health_percent: share,
        color: EnumsBossBarColor::Red,
        overlay: EnumsBossBarOverlay::Progress,
    }));
}

/// System (exclusive, `NetworkSendSet`): show, change and take away the boss
/// bars.
pub fn sync_boss_bars(
    world: &mut World,
    bosses: &mut QueryState<Boss, With<MobKind>>,
    players: &mut QueryState<(Entity, &Position), (With<Player>, With<PlayerSession>)>,
) {
    let mut shown = std::mem::take(&mut world.resource_mut::<BossBars>().0);
    let view: &World = world;
    let bars: HashMap<Entity, Bar> = bosses
        .iter(view)
        .map(|(boss, config, id, feet, health, seen_by)| {
            let bar = Bar {
                actor: id.0,
                name: if config.name.is_empty() {
                    actor_name(view, boss)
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
                    .map(|(player, _)| player)
                    .collect(),
            };
            (boss, bar)
        })
        .collect();
    for (boss, bar) in &bars {
        bar.show(world, shown.remove(boss).as_ref());
    }
    // The bosses that died away, were unloaded or are bosses no more.
    for bar in shown.into_values() {
        for viewer in &bar.viewers {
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
