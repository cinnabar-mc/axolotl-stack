//! The portals there are: every lit one of every dimension, in the order they
//! were lit, as BDS 1.26.51 keeps them in the world database (`portals`, Q4).
//! A portal made of blocks a command set is in no record and nothing leads to
//! it.

use bevy_ecs::prelude::*;
use glam::IVec3;

use crate::dimension::Dimension;
use crate::storage::level::records::{RecordError, StoredPortal, StoredPortals};

/// The direction a portal runs along.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Axis {
    /// West to east.
    X,
    /// North to south.
    Z,
}

impl Axis {
    /// A step along the portal, away from its west or north side.
    pub const fn along(self) -> IVec3 {
        match self {
            Self::X => IVec3::X,
            Self::Z => IVec3::Z,
        }
    }

    /// The step across it.
    pub const fn across(self) -> IVec3 {
        match self {
            Self::X => IVec3::Z,
            Self::Z => IVec3::X,
        }
    }
}

/// A lit portal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Portal {
    pub dimension: Dimension,
    /// Its lowest cell on the west or north side.
    pub corner: IVec3,
    pub axis: Axis,
    pub width: i32,
}

impl Portal {
    /// The cell of its lowest row that is nearest to `block`, sideways.
    pub fn nearest_cell(&self, block: IVec3) -> IVec3 {
        let along = self.axis.along();
        let away = (block - self.corner).dot(along);
        self.corner + along * away.clamp(0, self.width - 1)
    }
}

/// Every lit portal of the server.
#[derive(Resource, Debug, Default, Clone, PartialEq, Eq)]
pub struct PortalRecords(Vec<Portal>);

impl PortalRecords {
    pub fn add(&mut self, portal: Portal) {
        self.0
            .retain(|known| (known.dimension, known.corner) != (portal.dimension, portal.corner));
        self.0.push(portal);
    }

    pub fn remove(&mut self, gone: impl Fn(&Portal) -> bool) {
        self.0.retain(|portal| !gone(portal));
    }

    pub fn iter(&self) -> impl Iterator<Item = &Portal> {
        self.0.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn from_stored(stored: &StoredPortals) -> Result<Self, RecordError> {
        let portal = |stored: &StoredPortal| {
            Ok(Portal {
                dimension: Dimension::try_from(stored.dimension)
                    .map_err(|error| RecordError::Invalid(error.to_string()))?,
                corner: stored.corner.into(),
                axis: if stored.along_x { Axis::X } else { Axis::Z },
                width: i32::from(stored.span),
            })
        };
        stored
            .0
            .iter()
            .map(portal)
            .collect::<Result<_, _>>()
            .map(Self)
    }

    pub fn to_stored(&self) -> StoredPortals {
        let stored = |portal: &Portal| StoredPortal {
            dimension: portal.dimension.wire(),
            span: portal.width as i8,
            corner: portal.corner.into(),
            along_x: portal.axis == Axis::X,
        };
        StoredPortals(self.0.iter().map(stored).collect())
    }
}
