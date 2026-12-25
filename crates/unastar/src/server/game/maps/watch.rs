//! Who sees which map in this dimension, and what still has to be sent to them.
//!
//! A map that changes looks up its viewers here, so a tick visits only the maps
//! that changed and the players who are owed something.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::items::Shown;
use super::views::{MapViews, Marker};

#[derive(Resource, Debug, Default)]
pub struct Watch {
    by_map: HashMap<i64, HashSet<Entity>>,
    /// The maps each player is owed something of.
    pub due: BTreeMap<Entity, BTreeSet<i64>>,
    /// The maps players had in their hands in the last tick, and where.
    pub hands: Vec<(Entity, Shown, DVec3)>,
}

impl Watch {
    /// `player` sees map `id`, which it may not have as it is.
    pub fn begin(&mut self, player: Entity, id: i64) {
        self.by_map.entry(id).or_default().insert(player);
        self.due.entry(player).or_default().insert(id);
    }

    /// `player` does not see map `id` any more.
    pub fn end(&mut self, player: Entity, id: i64) {
        if let Some(viewers) = self.by_map.get_mut(&id) {
            viewers.remove(&player);
            if viewers.is_empty() {
                self.by_map.remove(&id);
            }
        }
        self.settle(player, id);
    }

    /// `player` has all of map `id`, or will not get it.
    pub fn settle(&mut self, player: Entity, id: i64) {
        if let Some(due) = self.due.get_mut(&player) {
            due.remove(&id);
            if due.is_empty() {
                self.due.remove(&player);
            }
        }
    }

    pub fn is_watched(&self, id: i64) -> bool {
        self.by_map.contains_key(&id)
    }

    /// Map `id` changed: everyone who sees it is owed that.
    pub fn changed(&mut self, id: i64) {
        for player in self.by_map.get(&id).into_iter().flatten() {
            self.due.entry(*player).or_default().insert(id);
        }
    }
}

/// The marks of the maps someone sees, and the maps whose marks may differ now.
#[derive(Resource, Debug, Default)]
pub struct Markers {
    pub lists: HashMap<i64, Arc<[Marker]>>,
    pub stale: HashSet<i64>,
    /// The maps with players on them the last time.
    pub held: HashSet<i64>,
}

/// Observer: a player with views is here (it may come from another dimension).
pub fn note_viewer(add: On<Add, MapViews>, views: Query<&MapViews>, mut watch: ResMut<Watch>) {
    let Ok(views) = views.get(add.entity) else {
        return;
    };
    for (id, _) in views.views.iter().filter(|(_, view)| view.visible) {
        watch.begin(add.entity, *id);
    }
}

/// Observer: a player with views is gone.
pub fn forget_viewer(
    remove: On<Remove, MapViews>,
    views: Query<&MapViews>,
    mut watch: ResMut<Watch>,
) {
    let Ok(views) = views.get(remove.entity) else {
        return;
    };
    for id in views.views.keys() {
        watch.end(remove.entity, *id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_those_who_see_a_changed_map_are_owed_something() {
        let mut world = World::new();
        let [here, there] = [(); 2].map(|()| world.spawn_empty().id());
        let mut watch = Watch::default();
        watch.begin(here, 1);
        watch.begin(there, 2);
        for (player, id) in [(here, 1), (there, 2)] {
            watch.settle(player, id);
        }
        assert!(watch.due.is_empty());
        watch.changed(1);
        assert_eq!(watch.due.keys().collect::<Vec<_>>(), [&here]);
        watch.end(here, 1);
        watch.changed(1);
        assert!(watch.due.is_empty() && !watch.is_watched(1));
    }
}
