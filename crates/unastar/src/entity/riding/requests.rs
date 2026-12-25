//! What a client asks about rides.
//!
//! A player mounts by using a mob it reaches and sees ([`use_on`], after the
//! mob's own interactions had their turn), and leaves by sneaking or with
//! `Interact` leave-vehicle. A client names only itself in both: which mob it
//! rides, and where it ends up, is the server's. `Interact` mouse-over names
//! the actor the player looks at; while it could ride that actor, the player's
//! own actor data carries the mount's `interact_text`, which the client shows
//! on its ride button. A minecart or boat whose chest a use would open has
//! [`OPEN_TEXT`] instead.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::InteractPacket;
use jolyne::valentine::types::EnumsInteractPacketPayloadAction as Action;

use super::{Boarding, Leave, Riding, can_ride, dismount, mount, mount_of, place_of};
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    GameMode, PlayerSession, PlayerState, Position, RuntimeEntityId, input_tick_of,
};
use crate::entity::mob::ai::sensing::can_see;
use crate::entity::mob::components::RideableConfig;
use crate::entity::mob::constants::MELEE_REACH;
use crate::entity::mob::interaction::actions::mob_by_runtime_id;
use crate::entity::mob::mounts::screen;
use crate::registry::collision::Aabb;
use crate::server::game::books::{InteractText, interact_text_update};
use crate::server::game::client_packets::permissions::{Ability, may};

/// This tick's requests: one of each kind a player, however often its client
/// sent it.
#[derive(Resource, Debug, Default)]
pub struct RideRequests {
    leaving: HashSet<Entity>,
    /// Runtime ids of what players look at now (0 for nothing).
    looking: HashMap<Entity, u64>,
}

/// The actor a player's client says it looks at.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct LooksAt(Entity);

/// What the button to open an actor's container says. Provisional: the
/// client has this text, and BDS's use of it is not captured.
static OPEN_TEXT: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from("action.interact.opencontainer"));

/// The ride text the player's client shows.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct RideText(Arc<str>);

/// Note what an `Interact` packet asks about rides.
pub fn queue(world: &mut World, player: Entity, packet: &InteractPacket) {
    let mut requests = world.get_resource_or_init::<RideRequests>();
    match packet.action {
        Action::Stopriding => {
            requests.leaving.insert(player);
        }
        Action::Interactupdate => {
            requests
                .looking
                .insert(player, packet.target_runtime_id.actor_runtime_id);
        }
        _ => {}
    }
}

/// System (exclusive, after this tick's inputs): players that sneak or ask
/// to leave get off, and [`LooksAt`] follows the clients.
pub fn apply_requests(
    world: &mut World,
    riders: &mut QueryState<(Entity, &PlayerState), With<Riding>>,
) {
    let requests = std::mem::take(&mut *world.get_resource_or_init::<RideRequests>());
    let sneaking = riders
        .iter(world)
        .filter(|(_, state)| state.sneaking)
        .map(|(player, _)| player);
    let leaving: Vec<Entity> = requests.leaving.into_iter().chain(sneaking).collect();
    for player in leaving {
        dismount(world, player, Leave::Asked);
    }
    for (player, runtime_id) in requests.looking {
        let target = match runtime_id {
            0 => None,
            id => mob_by_runtime_id(world, id),
        };
        let Ok(mut player) = world.get_entity_mut(player) else {
            continue;
        };
        match target {
            Some(target) => player.insert(LooksAt(target)),
            None => player.remove::<LooksAt>(),
        };
    }
}

/// Whether using `target` seats `player` on it: it may ride it, reaches it
/// and sees it.
fn may_mount(world: &World, player: Entity, target: Entity) -> bool {
    let Some(config) = world.get::<RideableConfig>(target) else {
        return false;
    };
    let sneaking = world
        .get::<PlayerState>(player)
        .is_some_and(|state| state.sneaking);
    !(sneaking && config.crouching_skip_interact)
        && may(world, player, Ability::DoorsAndSwitches)
        && mount_of(world, player) != Some(target)
        && in_reach(world, player, target)
        && can_ride(world, player, target).is_ok()
        && sees(world, player, target)
}

/// How far above its feet a player looks from when its head has no room.
const LOW_EYES: f64 = 0.3;
/// Between the seen points of a mount and the faces of its box.
const SIGHT_INSET: f64 = 0.01;

/// Whether some point of `target`'s box is in a straight line from `player`,
/// so that a ride is no way through a wall. It looks from its eyes, or from
/// its body (a rider's mount) when a block is between the two: the server
/// keeps a player's eyes at standing height, above a low ceiling too.
fn sees(world: &World, player: Entity, target: Entity) -> bool {
    let (Some(eye), Some(place)) = (
        world.get::<Position>(player).map(|position| position.0),
        place_of(world, target),
    ) else {
        return false;
    };
    let body = mount_of(world, player)
        .and_then(|mount| place_of(world, mount))
        .map_or(eye - DVec3::Y * (PLAYER_EYE_HEIGHT - LOW_EYES), |mount| {
            mount.feet + DVec3::Y * (mount.height / 2.0)
        });
    let from = if can_see(world, body, eye) { eye } else { body };
    let whole = Aabb::from_feet(place.feet, place.width, place.height);
    let inset = whole.inflate(DVec3::splat(-SIGHT_INSET));
    let corners = (0..8).map(|corner| {
        DVec3::new(
            if corner & 1 == 0 {
                inset.min.x
            } else {
                inset.max.x
            },
            if corner & 2 == 0 {
                inset.min.y
            } else {
                inset.max.y
            },
            if corner & 4 == 0 {
                inset.min.z
            } else {
                inset.max.z
            },
        )
    });
    let nearest = from.clamp(inset.min, inset.max);
    let centre = (inset.min + inset.max) / 2.0;
    [nearest, centre]
        .into_iter()
        .chain(corners)
        .any(|point| can_see(world, from, point))
}

/// Whether the player's eyes are as near `target`'s box as a hit needs.
fn in_reach(world: &World, player: Entity, target: Entity) -> bool {
    let (Some(eye), Some(place)) = (
        world.get::<Position>(player).map(|position| position.0),
        place_of(world, target),
    ) else {
        return false;
    };
    let aabb = Aabb::from_feet(place.feet, place.width, place.height);
    eye.distance_squared(eye.clamp(aabb.min, aabb.max)) <= MELEE_REACH * MELEE_REACH
}

/// `player` uses `target`, and nothing else came of it: it mounts. Returns
/// whether it did.
pub fn use_on(world: &mut World, player: Entity, target: Entity) -> bool {
    world.get::<GameMode>(player).is_some()
        && may_mount(world, player, target)
        && mount(world, player, target, Boarding::Asked).is_ok()
}

/// A player with a ride text to show or to take back.
type TextQuery = (
    Entity,
    Option<&'static LooksAt>,
    Option<&'static RideText>,
    Option<&'static InteractText>,
);
/// Who may need another ride text: whoever looks at a mob or shows a text.
type TextDue = Or<(With<LooksAt>, With<RideText>)>;

/// What the button to use `target` says to `player`, if using it does
/// something.
fn text_of<'w>(world: &'w World, player: Entity, target: Entity) -> Option<&'w Arc<str>> {
    if may_mount(world, player, target) {
        return world
            .get::<RideableConfig>(target)
            .map(|config| &config.interact_text);
    }
    (mount_of(world, player) != Some(target) && screen::opens_unridden(world, player, target))
        .then(|| &*OPEN_TEXT)
}

/// A player's new ride text, and its held item's own one for when there is
/// none.
#[derive(Debug)]
pub struct TextChange {
    player: Entity,
    text: Option<Arc<str>>,
    held: &'static str,
}

/// System (exclusive, after the held item's own text was sent): show each
/// player the ride text of the mob it looks at, unless its held item has a
/// text, and take it back when it no longer applies.
pub fn sync_ride_text(
    world: &mut World,
    players: &mut QueryState<TextQuery, TextDue>,
    mut changes: Local<Vec<TextChange>>,
) {
    changes.extend(
        players
            .iter(world)
            .filter_map(|(player, looks, shown, held)| {
                let held = held.copied().unwrap_or_default().text();
                let text = looks
                    .filter(|_| held.is_empty())
                    .and_then(|looks| text_of(world, player, looks.0))
                    .filter(|text| !text.is_empty());
                (text != shown.map(|shown| &shown.0)).then(|| TextChange {
                    player,
                    text: text.cloned(),
                    held,
                })
            }),
    );
    for TextChange { player, text, held } in changes.drain(..) {
        if let (Some(id), Some(session)) = (
            world.get::<RuntimeEntityId>(player),
            world.get::<PlayerSession>(player),
        ) {
            let shown = text.as_deref().unwrap_or(held);
            let tick = input_tick_of(world, player);
            let _ = session.send(interact_text_update(*id, shown, tick).into());
        }
        let mut player = world.entity_mut(player);
        match text {
            Some(text) => player.insert(RideText(text)),
            None => player.remove::<RideText>(),
        };
    }
}
