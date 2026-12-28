use super::position::BlockPos;

/// Bees a generated nest stores (`BeehiveDecorator`): each occupant's
/// `ticks_in_hive`, in storage order. Nests hold two or three bees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HiveOccupants {
    pub count: u8,
    pub ticks: [u16; 3],
}

/// Block entity contents produced by generation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockEntityData {
    /// Loot table id (`minecraft:chests/simple_dungeon`) with its seed.
    pub loot: Option<(&'static str, i64)>,
    /// Spawner / trial spawner entity id (`minecraft:zombie`).
    pub spawner_entity: Option<&'static str>,
    /// Full Java template identity, typed source NBT and native save normalization.
    pub template_nbt: Option<crate::structures::native_actor::TemplateActor>,
    /// Bees stored in a generated nest.
    pub bees: Option<HiveOccupants>,
    /// End gateway exit position and whether teleports land exactly on it.
    pub gateway_exit: Option<(BlockPos, bool)>,
}

impl BlockEntityData {
    /// No generated contents.
    pub const NONE: Self = Self {
        loot: None,
        spawner_entity: None,
        template_nbt: None,
        bees: None,
        gateway_exit: None,
    };

    /// Loot table only.
    pub const fn loot(table: &'static str, seed: i64) -> Self {
        Self {
            loot: Some((table, seed)),
            ..Self::NONE
        }
    }

    /// Spawner entity only.
    pub const fn spawner(entity: &'static str) -> Self {
        Self {
            spawner_entity: Some(entity),
            ..Self::NONE
        }
    }
}

/// A mob a structure is built with. The runtime spawns it once, with the chunk.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Inhabitant {
    /// Java entity id (`minecraft:villager`).
    pub id: &'static str,
    /// Its feet.
    pub pos: [f64; 3],
    /// Its yaw in degrees.
    pub yaw: f32,
    pub baby: bool,
}

/// Distinguishes the swamp hut spawn event from an ordinary cat.
pub const SWAMP_HUT_CAT: &str = "swamp_hut:cat";
