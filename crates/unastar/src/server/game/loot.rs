//! Entity/block facts supplied to the shared loot evaluator.
//! Evaluation and typed loot schemas live in the bevy-free `unastar-rules`
//! crate; this adapter alone knows about ItemStack and the block registry.

mod stack;

use bevy_ecs::prelude::World;
use glam::IVec3;
use unastar_data::actor_identifiers::ActorType;
use unastar_data::biomes::BiomeData;
use unastar_rules::enchanting::ItemEnchanting;
use unastar_rules::ids::Enchantment;
use unastar_rules::loot::{Difficulty as LootDifficulty, LootError, LootStateValue};

pub(crate) use stack::dress;

use crate::entity::definition::properties::{ActorProperties, PropertyValue};
use crate::entity::mob::constants::{
    LEGACY_ITEM_NAMES, LEGACY_SKULL, LEGACY_WOOL, SKULL_ITEMS, WOOL_ITEMS,
};
use crate::item::ItemStack;
use crate::registry::ItemRegistry;
use crate::registry::block::{BlockEntry, StateValue};
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords};
use crate::world::regional_difficulty::clamped_regional_difficulty;
use crate::world::rules::{Difficulty, WorldTime};

#[derive(Debug, Clone, Copy, Default)]
pub struct LootContext<'a> {
    pub tool: Option<&'a ItemStack>,
    pub block: Option<(&'a BlockEntry, u32)>,
    pub killed_by_player: bool,
    /// The killer was a tamed mob a player owns (`killed_by_player_or_pets`).
    pub killed_by_pet: bool,
    pub looting: u8,
    /// None means this evaluation has no THIS actor.
    pub on_fire: Option<bool>,
    pub recipes: Option<&'a unastar_data::recipes::RecipeRegistry>,
    /// Palette colour of the THIS actor, when it has one.
    pub color_index: Option<u8>,
    /// The THIS actor is a baby (`is_baby`).
    pub is_baby: bool,
    /// The THIS actor's mark variant (`has_mark_variant`).
    pub mark_variant: Option<i32>,
    /// The actor the THIS actor rides (`passenger_of_entity`).
    pub vehicle: Option<ActorType>,
    /// The actor that killed the THIS actor, a projectile's shooter for a
    /// projectile kill (`killed_by_entity`).
    pub killer: Option<ActorType>,
    /// The actor that dealt the THIS actor its last damage itself, the
    /// projectile of a projectile hit (`damaged_by_entity`).
    pub damager: Option<ActorType>,
    /// The actor the THIS actor killed (`entity_killed`).
    pub victim: Option<ActorType>,
    /// The THIS actor's variant (`has_variant`).
    pub variant: Option<i32>,
    /// The THIS actor's properties (`bool_property`).
    pub properties: Option<&'a ActorProperties>,
    /// The tags of the biome the roll happens in (`biome_has_tag`).
    pub biome_tags: &'a [String],
    /// The rod's Luck of the Sea level when fishing.
    pub luck: u8,
    /// Level facts for difficulty conditions and gear enchanting; tables
    /// that need them fail to evaluate without.
    pub level: Option<LootLevel>,
    /// Item definitions for item facts (random enchanting); tables that
    /// need them fail to evaluate without.
    pub items: Option<&'a ItemRegistry>,
}

/// The level facts loot reads: difficulty and clamped regional difficulty.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LootLevel {
    pub difficulty: Difficulty,
    pub clamped_regional_difficulty: f32,
}

impl LootLevel {
    /// The level facts of `world` from its `Difficulty` and `WorldTime`
    /// resources; `None` for a world without them.
    pub fn of(world: &World) -> Option<Self> {
        let difficulty = *world.get_resource::<Difficulty>()?;
        world.get_resource::<WorldTime>()?;
        Some(Self {
            difficulty,
            clamped_regional_difficulty: clamped_regional_difficulty(world),
        })
    }
}

/// The biome at `pos`; `None` while its chunk is not loaded.
pub(crate) fn biome_at(world: &World, pos: IVec3) -> Option<&'static BiomeData> {
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    let chunk = world
        .get_resource::<ChunkManager>()?
        .get_by_coords(cx, cz)?;
    let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
    let id = world.get::<ChunkData>(chunk)?.inner.biome_at(x, y, z)?;
    unastar_data::biomes::vanilla()
        .iter()
        .find(|row| row.id == id)
}

/// The tags of the biome at `pos` (`biome_has_tag`).
pub(crate) fn biome_tags_at(world: &World, pos: IVec3) -> &'static [String] {
    biome_at(world, pos).map_or(&[], |biome| &biome.tags)
}

impl unastar_rules::loot::LootContext for LootContext<'_> {
    fn tool_item(&self) -> Option<&str> {
        self.tool.filter(|t| !t.is_empty()).map(|t| t.item_id())
    }

    fn enchantment_level(&self, enchantment: Enchantment) -> u8 {
        self.tool
            .map_or(0, |tool| tool.enchantment_level(enchantment))
    }

    fn block_state_matches(&self, property: &str, expected: &LootStateValue) -> bool {
        let Some((block, state)) = self.block else {
            return false;
        };
        match (block.state_value(state, property), expected) {
            (Some(StateValue::Int(v)), LootStateValue::Int(e)) => v == *e,
            (Some(StateValue::Byte(v)), LootStateValue::Int(e)) => i32::from(v) == *e,
            (Some(StateValue::Str(v)), LootStateValue::Str(e)) => v == e,
            _ => false,
        }
    }

    fn killed_by_player(&self) -> bool {
        self.killed_by_player
    }
    fn killed_by_pet(&self) -> bool {
        self.killed_by_pet
    }
    fn looting(&self) -> u8 {
        self.looting
    }

    fn is_baby(&self) -> bool {
        self.is_baby
    }

    fn this_mark_variant(&self) -> Option<i32> {
        self.mark_variant
    }

    fn vehicle_is(&self, entity_type: &str) -> bool {
        self.vehicle
            .is_some_and(|vehicle| vehicle.name() == entity_type)
    }

    fn killed_by(&self, entity_type: &str) -> bool {
        self.killer
            .is_some_and(|killer| killer.name() == entity_type)
    }

    fn damaged_by(&self, entity_type: &str) -> bool {
        self.damager
            .is_some_and(|damager| damager.name() == entity_type)
    }

    fn victim_is(&self, entity_type: &str) -> bool {
        self.victim
            .is_some_and(|victim| victim.name() == entity_type)
    }

    fn this_variant(&self) -> Option<i32> {
        self.variant
    }

    fn this_bool_property(&self, property: &str) -> Option<bool> {
        let properties = self.properties?;
        let slot = properties.layout().slot(property)?;
        match properties.value(&slot).ok()? {
            PropertyValue::Bool(value) => Some(value),
            _ => None,
        }
    }

    fn biome_has_tag(&self, tag: &str) -> bool {
        self.biome_tags.iter().any(|has| has == tag)
    }

    fn luck(&self) -> f32 {
        f32::from(self.luck)
    }

    fn difficulty(&self) -> Option<LootDifficulty> {
        self.level.map(|level| match level.difficulty {
            Difficulty::Peaceful => LootDifficulty::Peaceful,
            Difficulty::Easy => LootDifficulty::Easy,
            Difficulty::Normal => LootDifficulty::Normal,
            Difficulty::Hard => LootDifficulty::Hard,
        })
    }

    fn clamped_regional_difficulty(&self) -> Option<f32> {
        self.level.map(|level| level.clamped_regional_difficulty)
    }

    fn item_enchanting(&self, item: &str) -> Result<ItemEnchanting, LootError> {
        self.items
            .and_then(|items| items.get_by_name(item))
            .and_then(crate::item::enchanting::table_enchanting)
            .ok_or_else(|| LootError::Unsupported(format!("random enchanting of {item}")))
    }

    fn on_fire(&self) -> Option<bool> {
        self.on_fire
    }

    fn furnace(&self) -> Option<&dyn unastar_rules::loot::FurnaceSmelt> {
        self.recipes
            .map(|recipes| recipes as &dyn unastar_rules::loot::FurnaceSmelt)
    }

    fn this_color_index(&self) -> Option<u8> {
        self.color_index
    }

    /// A listed legacy name, else the item whose `descriptionId` names it
    /// (the music discs: `minecraft:record_stal` is `item.record_stal`,
    /// `minecraft:music_disc_stal`), else the item BDS reads the name as in a
    /// recipe (`minecraft:chain`).
    fn item_alias(&self, name: &str) -> Option<&str> {
        LEGACY_ITEM_NAMES
            .iter()
            .find(|(legacy, _)| legacy.eq_ignore_ascii_case(name))
            .map(|(_, modern)| *modern)
            .or_else(|| {
                let items = self.items?;
                if items.get_by_name(name).is_some() {
                    return None;
                }
                items
                    .by_legacy_name(name)
                    .map(|entry| entry.identifier())
                    .or_else(|| {
                        unastar_data::item_identity::input_alias(name, None).map(|item| item.name)
                    })
            })
    }

    fn data_alias(&self, name: &str, data: i16) -> Option<&str> {
        let items: &[&str] = if LEGACY_WOOL.eq_ignore_ascii_case(name) {
            &WOOL_ITEMS
        } else if LEGACY_SKULL.eq_ignore_ascii_case(name) {
            &SKULL_ITEMS
        } else {
            return None;
        };
        usize::try_from(data)
            .ok()
            .and_then(|index| items.get(index))
            .copied()
    }
}

#[cfg(test)]
mod tests;
