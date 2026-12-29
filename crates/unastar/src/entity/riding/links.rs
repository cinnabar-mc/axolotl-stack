//! Rides as clients see them.
//!
//! An `AddActor` or `AddPlayer` lists the links of the actor it adds, and
//! every client that sees both ends of a ride is sent one `SetActorLink` for
//! it, at the end of the tick both became visible to it: the tick of the
//! mount, or later for a client that arrives later. The end of a ride goes at
//! once to the clients that know of it. The first rider is linked as riding,
//! the others as passengers.

use bevy_ecs::prelude::*;
use bevy_ecs::system::SystemParam;
use jolyne::valentine::SetActorLinkPacket;
use jolyne::valentine::types::{ActorLink, ActorUniqueId, EnumsActorLinkType};

use super::{Riders, Riding, Seated, riders_of};
use crate::entity::components::{ActorViewers, PlayerSession, RuntimeEntityId, RuntimeId};
use crate::entity::mob::ai::wire_actor_id;
use crate::network::outbound::SharedPacket;

fn link(mount: i64, rider: i64, kind: EnumsActorLinkType, asked: bool) -> ActorLink {
    ActorLink {
        target_a: ActorUniqueId {
            actor_unique_id: mount,
        },
        target_b: ActorUniqueId {
            actor_unique_id: rider,
        },
        type_: kind,
        immediate: false,
        passenger_initiated: asked,
        vehicle_angular_velocity: 0.0,
    }
}

fn kind(first: bool) -> EnumsActorLinkType {
    if first {
        EnumsActorLinkType::Riding
    } else {
        EnumsActorLinkType::Passenger
    }
}

/// The links the packet that adds an actor carries.
#[derive(SystemParam)]
pub struct Links<'w, 's> {
    ids: Query<'w, 's, (Option<&'static RuntimeId>, Option<&'static RuntimeEntityId>)>,
    riders: Query<'w, 's, &'static Riders>,
    riding: Query<'w, 's, &'static Riding>,
}

impl Links<'_, '_> {
    fn id(&self, actor: Entity) -> Option<i64> {
        let (mob, player) = self.ids.get(actor).ok()?;
        mob.map(|id| id.0).or(player.map(|id| id.0))
    }

    /// The links to `mount`'s riders, or the one to `only`.
    fn to(&self, mount: Entity, only: Option<Entity>) -> impl Iterator<Item = ActorLink> {
        let id = self.id(mount);
        let riders: &[Entity] = self.riders.get(mount).map_or(&[], Riders::as_slice);
        riders
            .iter()
            .enumerate()
            .filter(move |(_, rider)| only.is_none_or(|only| only == **rider))
            .filter_map(move |(index, rider)| {
                Some(link(id?, self.id(*rider)?, kind(index == 0), false))
            })
    }

    /// The links of `actor`: to its riders, and to what it rides.
    pub fn of(&self, actor: Entity) -> Vec<ActorLink> {
        let own = self
            .riding
            .get(actor)
            .ok()
            .map(|riding| self.to(riding.0, Some(actor)));
        self.to(actor, None)
            .chain(own.into_iter().flatten())
            .collect()
    }

    /// The runtime id of what `actor` rides, as `MovePlayer` carries it; 0 on
    /// foot.
    pub fn ridden(&self, actor: Entity) -> u64 {
        self.riding
            .get(actor)
            .ok()
            .and_then(|riding| self.id(riding.0))
            .map_or(0, |id| id as u64)
    }
}

/// The clients that see `actor`; a player's own client knows its player.
fn sees(world: &World, viewer: Entity, actor: Entity) -> bool {
    viewer == actor
        || world
            .get::<ActorViewers>(actor)
            .is_some_and(|viewers| viewers.viewers.contains(&viewer))
}

fn send(world: &World, viewers: &[Entity], link: ActorLink) {
    let packet = SharedPacket::new(SetActorLinkPacket { link });
    for viewer in viewers {
        if let Some(session) = world.get::<PlayerSession>(*viewer) {
            let _ = session.share(&packet);
        }
    }
}

/// System (exclusive, after every actor was shown to its new viewers): send
/// each ride to the clients that now see both ends of it and were not told.
pub fn sync_links(
    world: &mut World,
    rides: &mut QueryState<(Entity, &Riding), With<Seated>>,
    mut scratch: Local<Vec<(Entity, Entity)>>,
) {
    scratch.extend(rides.iter(world).map(|(rider, riding)| (rider, riding.0)));
    for (rider, mount) in scratch.drain(..) {
        let first = riders_of(world, mount).first() == Some(&rider);
        let viewers: Vec<Entity> = world
            .get::<ActorViewers>(mount)
            .into_iter()
            .flat_map(|viewers| viewers.viewers.iter().copied())
            .filter(|viewer| sees(world, *viewer, rider))
            .collect();
        let Some(seated) = world.get::<Seated>(rider) else {
            continue;
        };
        let fresh: Vec<Entity> = viewers
            .iter()
            .copied()
            .filter(|viewer| seated.told_first != first || !seated.told.contains(viewer))
            .collect();
        if !fresh.is_empty() {
            let ids = (seated.mount_id, wire_actor_id(world, rider));
            send(world, &fresh, link(ids.0, ids.1, kind(first), seated.asked));
        }
        if let Some(mut seated) = world.get_mut::<Seated>(rider) {
            seated.told = viewers;
            seated.told_first = first;
        }
    }
}

/// Tell the clients that know of `rider`'s ride that it is over.
pub(super) fn send_unlinked(world: &World, rider: Entity, seated: &Seated, asked: bool) {
    let over = link(
        seated.mount_id,
        wire_actor_id(world, rider),
        EnumsActorLinkType::None,
        asked,
    );
    send(world, &seated.told, over);
}
