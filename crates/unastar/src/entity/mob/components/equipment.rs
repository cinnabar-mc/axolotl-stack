//! Equipment components: `minecraft:equipment` (spawn gear and drop
//! chances), `minecraft:equip_item`, `minecraft:shareables` and the goals
//! `minecraft:behavior.pickup_items` / `minecraft:behavior.equip_item`.
//! The runtime lives in `mob::gear` (slots, spawn roll, drops,
//! replication, persistence) and `mob::ai::pickup` (the goals).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{self, EventTrigger, ItemDescriptor};

use super::common::{
    ItemMatcher, ItemNameError, SelfEvent, SelfEventError, UnknownLootTable, insert, loot_table,
    self_event,
};
use super::hostile::controls;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::goal_selector::GoalControls;
use crate::entity::mob::constants::TICKS_PER_SECOND;
use crate::entity::mob::gear::{self, GearSlot};
use crate::entity::mob::persistence::Restoring;
use crate::registry::ItemRegistry;

/// Why an equipment body cannot be compiled.
#[derive(Debug, Error)]
pub enum EquipmentError {
    #[error(transparent)]
    Table(#[from] UnknownLootTable),
    #[error(transparent)]
    Item(#[from] ItemNameError),
    #[error(transparent)]
    Event(#[from] SelfEventError),
    #[error("item descriptor {0:?} is neither an item name nor an item tag expression")]
    ItemDescriptor(String),
    #[error("item tag expression {0:?}: {1}")]
    Tags(String, String),
    #[error("`slot.armor.body` drop chances need body armour, which no supported mob wears")]
    BodySlot,
    #[error("shareables `{0}` is not implemented")]
    ShareableFeature(&'static str),
}

impl ComponentError for EquipmentError {}

/// `minecraft:equipment`: the gear table (loot registry key) rolled when the
/// component is added, and the authored drop chance per slot (`None`: the
/// native default).
#[derive(Component, Debug, Clone, PartialEq)]
pub struct EquipmentConfig {
    pub table: Option<Arc<str>>,
    pub drop_chances: [Option<f32>; GearSlot::COUNT],
}

/// `minecraft:equip_item`: picked-up items are equipped; `excluded` items
/// are held in the hand even when they could be worn.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct EquipItemConfig {
    pub can_wear_armor: bool,
    pub excluded: Arc<[ItemMatcher]>,
}

impl EquipItemConfig {
    pub fn excludes(&self, item_id: &str, aux: i16) -> bool {
        self.excluded.iter().any(|m| m.matches(item_id, aux))
    }
}

/// One wanted item of `minecraft:shareables`.
#[derive(Debug, Clone, PartialEq)]
pub struct ShareableEntry {
    pub item: ItemMatcher,
    /// 0 is the most wanted.
    pub priority: i32,
    /// Most the mob holds (-1: no limit).
    pub max_amount: i32,
    /// Most taken from one item actor (-1: no limit).
    pub pickup_limit: i32,
    pub want_amount: i32,
    pub surplus_amount: i32,
    /// The item is used up on pickup instead of being equipped.
    pub consume_item: bool,
    /// The mob admires the item before it keeps it (`mob::ai::admire`).
    pub admire: bool,
    /// Once admired, the item pays for a trade (`mob::ai::barter`).
    pub barter: bool,
    /// The item goes to the mob's `minecraft:inventory`.
    pub stored_in_inventory: bool,
    /// The mob keeps the item to itself (`behavior.share_items`).
    pub pickup_only: bool,
    /// What the mob makes of the item before it shares it.
    pub craft_into: Option<Arc<str>>,
}

/// `minecraft:shareables`: the wanted items in authored order (the first
/// match wins).
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ShareablesConfig {
    pub items: Arc<[ShareableEntry]>,
    pub all_items: bool,
    pub all_items_max_amount: i32,
    pub all_items_want_amount: i32,
    pub all_items_surplus_amount: i32,
    pub singular_pickup: bool,
}

impl ShareablesConfig {
    /// The first entry matching `item_id`/`aux`.
    pub fn entry(&self, item_id: &str, aux: i16) -> Option<&ShareableEntry> {
        self.items.iter().find(|e| e.item.matches(item_id, aux))
    }
}

/// `minecraft:behavior.pickup_items`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct PickupItemsGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
    pub speed_multiplier: f32,
    /// Horizontal search half-extent, blocks.
    pub max_dist: i32,
    /// Vertical search half-extent, blocks.
    pub search_height: i32,
    /// Squared `goal_radius`: the item is taken once this close.
    pub goal_radius_sq: f64,
    pub can_pickup_any_item: bool,
    pub can_pickup_to_hand_or_equipment: bool,
    /// Only mobs whose spawn-time pickup roll passed run the goal.
    pub pickup_based_on_chance: bool,
    /// Only items the hand holds more of are taken (no `shareables` needed).
    pub same_items_as_in_hand: bool,
    pub stop_if_holding_item: bool,
    /// Keep re-pathing to an item the mob cannot see.
    pub track_target: bool,
    /// Ticks after being attacked before the mob picks items up again.
    pub cooldown_ticks: u64,
    pub excluded: Arc<[ItemMatcher]>,
    pub on_start: Option<SelfEvent>,
    pub on_end: Option<SelfEvent>,
}

impl PickupItemsGoal {
    /// Whether the mob collects what its hand holds into its inventory.
    pub fn collects(&self) -> bool {
        self.same_items_as_in_hand && !self.can_pickup_to_hand_or_equipment
    }
}

/// `minecraft:behavior.equip_item`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct EquipItemGoal {
    pub priority: i32,
    pub(crate) controls: GoalControls,
}

/// Register the equipment component kinds.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
    items: &Arc<ItemRegistry>,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::Equipment| compile_equipment(b).map_err(Into::into),
        |config: &EquipmentConfig, entity| {
            entity.insert(config.clone());
            let roll = !entity.contains::<Restoring>();
            let mob = entity.id();
            entity.world_scope(|world| gear::spawn::equip_from_table(world, mob, config, roll));
        },
        |entity| {
            entity.remove::<EquipmentConfig>();
        },
    )?;
    let registry = Arc::clone(items);
    insert(builder, move |b: body::EquipItem| {
        Ok::<_, EquipmentError>(EquipItemConfig {
            can_wear_armor: b.can_wear_armor,
            excluded: matchers(&b.excluded_items, &registry)?,
        })
    })?;
    let registry = Arc::clone(items);
    insert(builder, move |b: body::Shareables| {
        compile_shareables(b, &registry)
    })?;
    let registry = Arc::clone(items);
    builder.register(
        move |b: body::BehaviorPickupItems| compile_pickup(b, &registry).map_err(Into::into),
        |goal: &PickupItemsGoal, entity| {
            entity.insert(goal.clone());
            if goal.pickup_based_on_chance && !entity.contains::<Restoring>() {
                let mob = entity.id();
                entity.world_scope(|world| gear::spawn::roll_loot_pickup(world, mob));
            }
        },
        |entity| {
            entity.remove::<PickupItemsGoal>();
        },
    )?;
    insert(builder, |b: body::BehaviorEquipItem| {
        Ok::<_, EquipmentError>(EquipItemGoal {
            priority: b.priority,
            controls: controls(&b.control_flags, GoalControls::NONE),
        })
    })
}

fn compile_equipment(b: body::Equipment) -> Result<EquipmentConfig, EquipmentError> {
    let mut drop_chances = [None; GearSlot::COUNT];
    for entry in &b.slot_drop_chance {
        let slot = GearSlot::from_body(entry.slot).ok_or(EquipmentError::BodySlot)?;
        drop_chances[slot as usize] = Some(entry.drop_chance);
    }
    Ok(EquipmentConfig {
        table: b.table.as_deref().map(loot_table).transpose()?,
        drop_chances,
    })
}

/// `matcher` with a legacy item name (`minecraft:horsearmorgold`,
/// `minecraft:skull:1`) resolved to the item it means today: the measured
/// identities, else the item its `descriptionId` names.
fn modern(matcher: ItemMatcher, authored: &str, items: &ItemRegistry) -> ItemMatcher {
    if items.get_by_name(&matcher.identifier).is_some() {
        return matcher;
    }
    if let Some(identity) = items.resolve_identity(authored)
        && let Some(entry) = items.get(identity.id)
    {
        return ItemMatcher {
            identifier: Arc::from(entry.identifier()),
            aux: identity.data,
        };
    }
    match items.by_legacy_name(&matcher.identifier) {
        Some(entry) => ItemMatcher {
            identifier: Arc::from(entry.identifier()),
            aux: matcher.aux,
        },
        None => matcher,
    }
}

/// What a `shareables` entry names: one item, or every item of a tag (the
/// fox's `minecraft:is_food`).
fn tagged<'a>(
    entry: &'a body::ShareableItem,
    items: &ItemRegistry,
) -> Vec<(&'a body::ShareableItem, Result<ItemMatcher, ItemNameError>)> {
    let matcher = match ItemMatcher::parse(&entry.item) {
        Ok(matcher) => modern(matcher, &entry.item, items),
        Err(error) => return vec![(entry, Err(error))],
    };
    let members: Vec<_> = if items.get_by_name(&matcher.identifier).is_some() {
        Vec::new()
    } else {
        items
            .iter()
            .filter(|item| item.has_tag(&matcher.identifier))
            .map(|item| ItemMatcher {
                identifier: Arc::from(item.identifier()),
                aux: None,
            })
            .map(|member| (entry, Ok(member)))
            .collect()
    };
    if members.is_empty() {
        vec![(entry, Ok(matcher))]
    } else {
        members
    }
}

fn compile_shareables(
    b: body::Shareables,
    items: &ItemRegistry,
) -> Result<ShareablesConfig, EquipmentError> {
    let entries = b
        .items
        .iter()
        .flat_map(|item| tagged(item, items))
        .map(|(item, matcher)| {
            if item.barter && !item.admire {
                return Err(EquipmentError::ShareableFeature("barter without admire"));
            }
            Ok(ShareableEntry {
                item: matcher?,
                priority: item.priority,
                max_amount: item.max_amount,
                pickup_limit: item.pickup_limit,
                want_amount: item.want_amount,
                surplus_amount: item.surplus_amount,
                consume_item: item.consume_item,
                admire: item.admire,
                barter: item.barter,
                stored_in_inventory: item.stored_in_inventory,
                pickup_only: item.pickup_only,
                craft_into: item.craft_into.as_deref().map(Arc::from),
            })
        })
        .collect::<Result<Vec<_>, EquipmentError>>()?;
    Ok(ShareablesConfig {
        items: entries.into(),
        all_items: b.all_items,
        all_items_max_amount: b.all_items_max_amount,
        all_items_want_amount: b.all_items_want_amount,
        all_items_surplus_amount: b.all_items_surplus_amount,
        singular_pickup: b.singular_pickup,
    })
}

fn compile_pickup(
    b: body::BehaviorPickupItems,
    items: &ItemRegistry,
) -> Result<PickupItemsGoal, EquipmentError> {
    let event = |trigger: &body::ActorDefinitionTrigger| {
        (!trigger.event.is_empty())
            .then(|| self_event(&EventTrigger::Trigger(trigger.clone())))
            .transpose()
    };
    let goal_radius = f64::from(b.goal_radius);
    Ok(PickupItemsGoal {
        priority: b.priority,
        controls: controls(
            &b.control_flags,
            GoalControls::MOVE.union(GoalControls::LOOK),
        ),
        speed_multiplier: b.speed_multiplier,
        max_dist: b.max_dist,
        search_height: b.search_height,
        goal_radius_sq: goal_radius * goal_radius,
        can_pickup_any_item: b.can_pickup_any_item,
        can_pickup_to_hand_or_equipment: b.can_pickup_to_hand_or_equipment,
        pickup_based_on_chance: b.pickup_based_on_chance,
        same_items_as_in_hand: b.pickup_same_items_as_in_hand,
        stop_if_holding_item: b.stop_if_holding_item,
        track_target: b.track_target,
        cooldown_ticks: (b.cooldown_after_being_attacked.max(0) as f32 * TICKS_PER_SECOND) as u64,
        excluded: matchers(&b.excluded_items, items)?,
        on_start: event(&b.on_pickup_item_start)?,
        on_end: event(&b.on_pickup_item_end)?,
    })
}

/// Item matchers of a descriptor list: `"name"`, `{"item": "name"}`,
/// `{"name": "name"}`, or `{"tags": "<molang>"}`, an item-tag expression
/// (`q.all_tags('minecraft:is_spear')`) that expands, once at startup, to
/// every registered item it holds for (any aux value).
pub(super) fn matchers(
    descriptors: &[ItemDescriptor],
    items: &ItemRegistry,
) -> Result<Arc<[ItemMatcher]>, EquipmentError> {
    let mut out = Vec::new();
    for descriptor in descriptors {
        let name = match descriptor {
            ItemDescriptor::String(name) => name.as_str(),
            ItemDescriptor::Map(map) if map.len() == 1 && map.contains_key("tags") => {
                let source = &map["tags"];
                let entries = crate::crafting::execution::tag_expression_items(source, items)
                    .map_err(|reason| EquipmentError::Tags(source.clone(), reason))?;
                out.extend(entries.into_iter().map(|entry| ItemMatcher {
                    identifier: Arc::from(entry.identifier()),
                    aux: None,
                }));
                continue;
            }
            ItemDescriptor::Map(map) if map.len() == 1 => map
                .get("item")
                .or_else(|| map.get("name"))
                .map(String::as_str)
                .ok_or_else(|| EquipmentError::ItemDescriptor(format!("{map:?}")))?,
            ItemDescriptor::Map(map) => {
                return Err(EquipmentError::ItemDescriptor(format!("{map:?}")));
            }
        };
        out.push(ItemMatcher::parse(name)?);
    }
    Ok(out.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vanilla_items() -> ItemRegistry {
        let mut items = ItemRegistry::new();
        items.load_vanilla();
        items
    }

    #[test]
    fn zombie_bodies_compile() {
        let items = vanilla_items();
        let pickup: body::BehaviorPickupItems = serde_json::from_value(serde_json::json!({
            "can_pickup_any_item": true,
            "excluded_items": ["minecraft:glow_ink_sac"],
            "pickup_based_on_chance": true,
            "goal_radius": 2,
            "priority": 6,
            "max_dist": 3,
            "speed_multiplier": 1
        }))
        .unwrap();
        let goal = compile_pickup(pickup, &items).unwrap();
        assert_eq!(goal.goal_radius_sq, 4.0);
        assert_eq!((goal.max_dist, goal.search_height), (3, 1));
        assert_eq!(goal.controls, GoalControls::MOVE.union(GoalControls::LOOK));
        assert!(goal.excluded[0].matches("minecraft:glow_ink_sac", 0));
        assert!(goal.on_start.is_none());

        let equip: body::EquipItem = serde_json::from_value(serde_json::json!({
            "excluded_items": [{"item": "minecraft:banner:15"}]
        }))
        .unwrap();
        let excluded = matchers(&equip.excluded_items, &items).unwrap();
        assert!(excluded[0].matches("minecraft:banner", 15));
        assert!(!excluded[0].matches("minecraft:banner", 0));
        assert!(equip.can_wear_armor);

        let shareables: body::Shareables = serde_json::from_value(serde_json::json!({
            "items": [
                {"item": "minecraft:netherite_sword", "priority": 0, "surplus_amount": 1, "want_amount": 1},
                {"item": "minecraft:iron_sword", "priority": 2}
            ]
        }))
        .unwrap();
        let wants = compile_shareables(shareables, &items).unwrap();
        assert_eq!(wants.entry("minecraft:iron_sword", 0).unwrap().priority, 2);
        assert!(wants.entry("minecraft:stone_sword", 0).is_none());

        let barter: body::Shareables = serde_json::from_value(serde_json::json!({
            "items": [{"item": "minecraft:gold_ingot", "barter": true}]
        }))
        .unwrap();
        assert!(matches!(
            compile_shareables(barter, &items),
            Err(EquipmentError::ShareableFeature("barter without admire"))
        ));

        // The piglin's list names some items by their legacy names.
        let legacy: body::Shareables = serde_json::from_value(serde_json::json!({
            "items": [
                {"item": "minecraft:horsearmorgold"},
                {"item": "minecraft:appleEnchanted"},
                {"item": "minecraft:speckled_melon"}
            ]
        }))
        .unwrap();
        let wants = compile_shareables(legacy, &items).unwrap();
        for item in [
            "minecraft:golden_horse_armor",
            "minecraft:enchanted_golden_apple",
            "minecraft:glistering_melon_slice",
        ] {
            assert!(wants.entry(item, 0).is_some(), "{item}");
        }
    }

    /// The skeleton's `excluded_items: [{"tags": "q.all_tags('minecraft:is_spear')"}]`
    /// expands to the spears and nothing else.
    #[test]
    fn a_tag_descriptor_expands_to_the_tagged_items() {
        let items = vanilla_items();
        let pickup: body::BehaviorPickupItems = serde_json::from_value(serde_json::json!({
            "excluded_items": [{"tags": "q.all_tags('minecraft:is_spear')"}]
        }))
        .unwrap();
        let goal = compile_pickup(pickup, &items).unwrap();
        let mut names: Vec<&str> = goal
            .excluded
            .iter()
            .map(|m| m.identifier.as_ref())
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "minecraft:copper_spear",
                "minecraft:diamond_spear",
                "minecraft:golden_spear",
                "minecraft:iron_spear",
                "minecraft:netherite_spear",
                "minecraft:stone_spear",
                "minecraft:wooden_spear",
            ]
        );
        assert!(goal.excluded.iter().all(|m| m.aux.is_none()));
        let bad: body::BehaviorPickupItems = serde_json::from_value(serde_json::json!({
            "excluded_items": [{"tags": "q.is_baby"}]
        }))
        .unwrap();
        assert!(matches!(
            compile_pickup(bad, &items),
            Err(EquipmentError::Tags(..))
        ));
    }
}
