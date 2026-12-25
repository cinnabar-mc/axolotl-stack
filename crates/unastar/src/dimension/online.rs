//! Who is online, whatever dimension they are in.

use std::collections::{BTreeMap, HashMap};

use bevy_ecs::prelude::Resource;

use super::ActorRef;
use crate::network::SessionId;
use crate::world::scoreboard::PlayerUniqueId;

/// The players online: their session, the unique id they are saved under, and
/// the actor each one is now. The actor changes with the dimension, the other
/// two do not.
///
/// Their connections are components ([`PlayerSession`]);
/// [`broadcast`](super::broadcast) sends to all of them.
///
/// [`PlayerSession`]: crate::entity::components::PlayerSession
#[derive(Resource, Debug, Default)]
pub struct OnlinePlayers {
    /// In session order, which is join order.
    players: BTreeMap<SessionId, (ActorRef, PlayerUniqueId)>,
    sessions: HashMap<i64, SessionId>,
}

impl OnlinePlayers {
    /// `session` plays as `actor` from now on: it joined, or it changed
    /// dimension.
    pub fn insert(&mut self, session: SessionId, id: PlayerUniqueId, actor: ActorRef) {
        self.remove(session);
        self.players.insert(session, (actor, id));
        self.sessions.insert(id.0, session);
    }

    /// `session` left; returns who it played as.
    pub fn remove(&mut self, session: SessionId) -> Option<ActorRef> {
        let (actor, id) = self.players.remove(&session)?;
        // Unless a later session took the id over.
        if self.sessions.get(&id.0) == Some(&session) {
            self.sessions.remove(&id.0);
        }
        Some(actor)
    }

    pub fn get(&self, session: SessionId) -> Option<ActorRef> {
        self.players.get(&session).map(|(actor, _)| *actor)
    }

    /// The online player saved under the unique id `id`.
    pub fn find(&self, id: PlayerUniqueId) -> Option<ActorRef> {
        self.get(*self.sessions.get(&id.0)?)
    }

    pub fn len(&self) -> usize {
        self.players.len()
    }

    pub fn is_empty(&self) -> bool {
        self.players.is_empty()
    }

    /// Everyone online, in join order.
    pub fn iter(&self) -> impl Iterator<Item = (SessionId, ActorRef)> + '_ {
        self.players
            .iter()
            .map(|(&session, &(actor, _))| (session, actor))
    }
}
