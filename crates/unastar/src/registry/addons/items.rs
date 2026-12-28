//! Items of behaviour packs: their rows in the item registry and the component
//! data clients are sent about them.
//!
//! The form of that data is taken from the 31 component-based items of BDS
//! 1.26.51 whose pack documents we have: the test makes all of them from their
//! documents, byte for byte. A component none of them has is not sent, and
//! [`Row::untold`] names it.

use std::collections::BTreeMap;

use unastar_data::item_components::{FloatRange, ItemComponents, KineticConditions, PackItem};
use unastar_data::item_components::{FormatVersion, ItemDescriptor};
use unastar_data::items::{EMPTY_COMPONENT_NBT, ItemData};
use unastar_packs::nbt::{Tag, encode_network_fields};

use crate::entity::projectile::MAX_POWER;
use crate::server::game::placement::described_by_name;

/// The registry version of a component-based item.
const DATA_DRIVEN: i32 = 1;
/// That of an item without component data.
const PLAIN: i32 = 2;
/// Which commands list an item: every one.
const VISIBLE: i32 = 2;

/// An item's registry row.
pub(super) struct Row {
    pub data: ItemData,
    /// Components clients are not told of.
    pub untold: Vec<String>,
}

/// The row of a new item with the number `network_id`.
pub(super) fn new_row(item: &PackItem, network_id: i32) -> Result<Row, String> {
    let data = ItemData {
        component_based: true,
        version: DATA_DRIVEN,
        mine_block_type: 2,
        ..plain_row(&item.identifier, network_id, category(item)?)
    };
    row(data, item)
}

/// The row of `item` in place of the vanilla one, whose number, category and
/// other facts of the item's class it keeps.
pub(super) fn replacing_row(vanilla: &ItemData, item: &PackItem) -> Result<Row, String> {
    row(vanilla.clone(), item)
}

/// The number of the item's place in the creative inventory.
pub(super) fn category(item: &PackItem) -> Result<i32, String> {
    let menu = item.menu_category.as_ref();
    creative_category(menu.map_or("none", |menu| &menu.category))
}

/// An item without component data: that of a block, or a spawn egg.
pub(super) fn plain_row(identifier: &str, network_id: i32, creative_category: i32) -> ItemData {
    ItemData {
        identifier: identifier.to_owned(),
        network_id,
        component_based: false,
        version: PLAIN,
        max_stack_size: 64,
        tags: Vec::new(),
        component_nbt: EMPTY_COMPONENT_NBT.to_vec(),
        allow_offhand: false,
        head: false,
        command_visibility: VISIBLE,
        creative_category,
        creative_group: String::new(),
        description_id: format!("item.{identifier}"),
        explodable: true,
        fire_resistant: false,
        furnace_burn_interval_modifier: 0.0,
        furnace_xp_multiplier: 0.0,
        glint: false,
        hand_equipped: false,
        ignores_permissions: false,
        max_damage: 0,
        max_use_duration: 0,
        mine_block_type: 0,
        rarity: 0,
        should_despawn: true,
        stacked_by_data: false,
        use_animation: 0,
    }
}

pub(super) fn creative_category(name: &str) -> Result<i32, String> {
    Ok(match name {
        "none" => 0,
        "construction" => 1,
        "nature" => 2,
        "equipment" => 3,
        "items" => 4,
        other => return Err(format!("unknown menu category {other:?}")),
    })
}

/// The native number of a `use_animation`, as vanilla items have it.
fn use_animation(name: &str) -> Result<i32, String> {
    Ok(match name {
        "none" => 0,
        "eat" => 1,
        "drink" => 2,
        "block" => 3,
        "bow" => 4,
        "crossbow" => 9,
        "spyglass" => 10,
        "brush" => 12,
        other => return Err(format!("unknown use animation {other:?}")),
    })
}

/// Fills in what the components say.
fn row(mut data: ItemData, item: &PackItem) -> Result<Row, String> {
    let c = &item.components;
    check(c)?;
    data.component_based = true;
    data.version = DATA_DRIVEN;
    data.max_stack_size = c.max_stack_size.unwrap_or(64);
    data.hand_equipped = c.hand_equipped.unwrap_or(false);
    data.allow_offhand = c.allow_off_hand.unwrap_or(false);
    data.fire_resistant = c.fire_resistant.unwrap_or(false);
    data.glint = c.glint.unwrap_or(false);
    data.stacked_by_data = c.stacked_by_data.unwrap_or(false);
    data.use_animation = use_animation(c.use_animation.as_deref().unwrap_or("none"))?;
    // Ticks of the seconds the component has.
    data.max_use_duration = c
        .use_modifiers
        .as_ref()
        .map_or(0, |use_| (use_.use_duration * 20.0).round() as i32);
    // What places a block has the tags of the block too (BDS 1.26.71: icicle, ice crystal).
    let placed = c.block_placer.as_ref();
    let placed = placed.and_then(|placer| unastar_data::blocks::get(&placer.block));
    let of_block = placed.map_or(&[][..], |block| block.tags);
    let mut tags = c.tags.clone();
    tags.extend(of_block.iter().map(|tag| (*tag).to_owned()));
    data.tags = tags.clone();
    data.tags.sort();
    data.tags.dedup();
    let mut untold = Vec::new();
    let mut components = told(item, &mut untold)?;
    components.insert("item_properties".into(), properties(&data, c)?);
    components.insert("item_tags".into(), texts(&tags));
    let fields = BTreeMap::from([("components".to_owned(), Tag::Compound(components))]);
    let fields = encode_network_fields(&fields).map_err(|error| error.to_string())?;
    data.component_nbt = [&[10, 0][..], &fields, &[0]].concat();
    Ok(Row { data, untold })
}

/// Refuses numbers the game cannot count with.
fn check(c: &ItemComponents) -> Result<(), String> {
    let throwable = c.throwable.as_ref();
    let scale = throwable.and_then(|throwable| throwable.launch_power_scale);
    if scale.is_some_and(|scale| !(0.0..=MAX_POWER as f32).contains(&scale)) {
        return Err(format!("launch_power_scale is not 0 to {MAX_POWER}"));
    }
    let in_range = |name: &str, number: i64, least: i64, most: i64| {
        (least..=most)
            .contains(&number)
            .then_some(())
            .ok_or_else(|| format!("{name} is {number}, not {least} to {most}"))
    };
    if let Some(size) = c.max_stack_size {
        in_range("max_stack_size", size.into(), 1, 64)?;
    }
    if let Some(durability) = &c.durability {
        let most = i16::MAX.into();
        in_range("max_durability", durability.max_durability.into(), 0, most)?;
    }
    if let Some(damage) = c.damage {
        in_range("damage", damage.into(), 0, i16::MAX.into())?;
    }
    if let Some(food) = &c.food {
        in_range("nutrition", food.nutrition.into(), 0, 1000)?;
    }
    if let Some(storage) = &c.storage_item {
        in_range("max_slots", storage.max_slots.into(), 1, 64)?;
    }
    if let Some(enchantable) = &c.enchantable {
        in_range("enchantable value", enchantable.value.into(), 0, 127)?;
    }
    let seconds = [
        (
            "use_duration",
            c.use_modifiers.as_ref().map(|u| u.use_duration),
        ),
        ("cooldown", c.cooldown.as_ref().map(|c| c.duration)),
        ("fuel", c.fuel.as_ref().map(|f| f.duration)),
        ("swing_duration", c.swing_duration),
    ];
    for (name, seconds) in seconds {
        if let Some(seconds) = seconds.filter(|s| !(0.0..=1_000_000.0).contains(s)) {
            return Err(format!("{name} is {seconds} seconds"));
        }
    }
    Ok(())
}

pub(super) fn compound<const N: usize>(fields: [(&str, Tag); N]) -> Tag {
    Tag::Compound(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

pub(super) fn flag(value: bool) -> Tag {
    Tag::Byte(value.into())
}

pub(super) fn text(value: &str) -> Tag {
    Tag::String(value.to_owned())
}

pub(super) fn texts(values: &[String]) -> Tag {
    Tag::List(values.iter().map(|value| text(value)).collect())
}

fn byte(value: impl TryInto<i8>) -> Result<Tag, String> {
    let number = value.try_into().map_err(|_| "a number is over 127")?;
    Ok(Tag::Byte(number))
}

fn short(value: i32) -> Result<Tag, String> {
    let number = i16::try_from(value).map_err(|_| format!("{value} is out of range"))?;
    Ok(Tag::Short(number))
}

fn int(value: u32) -> Result<Tag, String> {
    let number = i32::try_from(value).map_err(|_| format!("{value} is out of range"))?;
    Ok(Tag::Int(number))
}

/// `{"value": ...}`.
fn wrapped(value: Tag) -> Tag {
    compound([("value", value)])
}

fn names(items: &[String]) -> Tag {
    Tag::List(
        items
            .iter()
            .map(|name| compound([("name", text(name))]))
            .collect(),
    )
}

fn range(range: FloatRange) -> Tag {
    compound([
        ("min", Tag::Float(range.min)),
        ("max", Tag::Float(range.max)),
    ])
}

/// `item_properties`: what every component-based item has.
fn properties(data: &ItemData, c: &ItemComponents) -> Result<Tag, String> {
    let (slot, value) = c
        .enchantable
        .as_ref()
        .map_or(("none", 0), |e| (e.slot.as_str(), e.value));
    let Tag::Compound(mut fields) = compound([
        ("allow_off_hand", flag(data.allow_offhand)),
        ("can_destroy_in_creative", flag(true)),
        ("creative_category", Tag::Int(data.creative_category)),
        ("creative_group", text("")),
        ("damage", Tag::Int(c.damage.unwrap_or(0))),
        ("enchantable_slot", text(slot)),
        ("enchantable_value", Tag::Int(value)),
        ("foil", flag(data.glint)),
        ("frame_count", Tag::Int(1)),
        ("hand_equipped", flag(data.hand_equipped)),
        ("hidden_in_commands", byte(data.command_visibility)?),
        ("liquid_clipped", flag(false)),
        ("max_stack_size", Tag::Int(data.max_stack_size.into())),
        ("mining_speed", Tag::Float(1.0)),
        ("should_despawn", flag(data.should_despawn)),
        ("stacked_by_data", flag(data.stacked_by_data)),
        ("use_animation", Tag::Int(data.use_animation)),
        ("use_duration", Tag::Int(data.max_use_duration)),
    ]) else {
        unreachable!("a compound");
    };
    if let Some(icon) = &c.icon {
        let textures = match icon {
            serde_json::Value::String(texture) => compound([("default", text(texture))]),
            icon => Tag::Compound(
                icon.get("textures")
                    .and_then(serde_json::Value::as_object)
                    .and_then(|textures| {
                        textures
                            .iter()
                            .map(|(name, texture)| Some((name.clone(), text(texture.as_str()?))))
                            .collect()
                    })
                    .ok_or("minecraft:icon needs textures by name")?,
            ),
        };
        fields.insert("minecraft:icon".into(), compound([("textures", textures)]));
    }
    Ok(Tag::Compound(fields))
}

fn kinetic_conditions(conditions: &KineticConditions) -> Result<Tag, String> {
    let speed = |speed: Option<f32>| Tag::Float(speed.unwrap_or(0.0));
    Ok(compound([
        ("max_duration", short(conditions.max_duration)?),
        ("min_relative_speed", speed(conditions.min_relative_speed)),
        ("min_speed", speed(conditions.min_speed)),
    ]))
}

/// The components of a new item that clients are told of and the server does
/// nothing with. It throws, shoots and places by the names of vanilla items.
pub(super) fn ignored(c: &ItemComponents) -> Vec<&'static str> {
    [
        (
            "minecraft:block_placer use_on with states or tags",
            c.block_placer.as_ref().is_some_and(|placer| {
                let mut blocks = placer.use_on.iter();
                blocks.any(|block| described_by_name(block).is_none())
            }),
        ),
        ("minecraft:camera", c.camera.is_some()),
        ("minecraft:max_damage", c.max_damage.is_some()),
        ("minecraft:piercing_weapon", c.piercing_weapon.is_some()),
        (
            "minecraft:projectile without minecraft:throwable",
            c.projectile.is_some() && c.throwable.is_none(),
        ),
        (
            "minecraft:throwable without minecraft:projectile",
            c.throwable.is_some() && c.projectile.is_none(),
        ),
        (
            "the draw duration of minecraft:throwable",
            c.throwable.as_ref().is_some_and(|throwable| {
                let drawn = [throwable.min_draw_duration, throwable.max_draw_duration];
                drawn.into_iter().flatten().any(|seconds| seconds > 0.0)
            }),
        ),
    ]
    .into_iter()
    .filter_map(|(name, there)| there.then_some(name))
    .collect()
}

/// The components as BDS sends them; those it was never seen to send go to
/// `untold`.
fn told(item: &PackItem, untold: &mut Vec<String>) -> Result<BTreeMap<String, Tag>, String> {
    let c = &item.components;
    let mut told = BTreeMap::new();
    let mut tell = |name: &str, tag: Tag| {
        told.insert(format!("minecraft:{name}"), tag);
    };
    if let Some(name) = &c.display_name {
        tell("display_name", wrapped(text(name)));
    }
    if let Some(size) = c.max_stack_size {
        tell("max_stack_size", wrapped(byte(size)?));
    }
    if let Some(damage) = c.damage {
        tell("damage", wrapped(short(damage)?));
    }
    if let Some(equipped) = c.hand_equipped {
        tell("hand_equipped", wrapped(flag(equipped)));
    }
    if let Some(resistant) = c.fire_resistant {
        tell("fire_resistant", wrapped(flag(resistant)));
    }
    if let Some(animation) = &c.use_animation {
        tell("use_animation", wrapped(text(animation)));
    }
    if let Some(seconds) = c.swing_duration {
        tell("swing_duration", wrapped(Tag::Float(seconds)));
    }
    if !c.tags.is_empty() {
        tell("tags", compound([("tags", texts(&c.tags))]));
    }
    if let Some(food) = &c.food {
        if food.using_converts_to.is_some() {
            untold.push("minecraft:food using_converts_to".into());
        }
        let saturation = food
            .saturation_modifier
            .value()
            .ok_or("unknown saturation_modifier")?;
        tell(
            "food",
            compound([
                ("can_always_eat", flag(food.can_always_eat)),
                ("nutrition", Tag::Int(food.nutrition)),
                ("saturation_modifier", Tag::Float(saturation)),
                ("using_converts_to", compound([])),
            ]),
        );
    }
    if let Some(use_) = &c.use_modifiers {
        let start = use_.start_using.as_deref().unwrap_or("always");
        let Tag::Compound(mut fields) = compound([
            (
                "emit_vibrations",
                flag(use_.emit_vibrations.unwrap_or(true)),
            ),
            (
                "movement_modifier",
                Tag::Float(use_.movement_modifier.unwrap_or(1.0)),
            ),
            ("start_using", text(start)),
            ("use_duration", Tag::Float(use_.use_duration)),
        ]) else {
            unreachable!("a compound");
        };
        if let Some(sound) = &use_.start_sound {
            fields.insert("start_sound".into(), text(sound));
        }
        tell("use_modifiers", Tag::Compound(fields));
    }
    if let Some(storage) = &c.storage_item {
        tell(
            "storage_item",
            compound([
                (
                    "allow_nested_storage_items",
                    flag(storage.allow_nested_storage_items),
                ),
                ("allowed_items", names(&storage.allowed_items)),
                ("banned_items", names(&storage.banned_items)),
                ("max_slots", int(storage.max_slots)?),
            ]),
        );
    }
    if let Some(limit) = &c.storage_weight_limit {
        let limit = int(limit.max_weight_limit)?;
        tell(
            "storage_weight_limit",
            compound([("max_weight_limit", limit)]),
        );
    }
    if let Some(weight) = &c.storage_weight_modifier {
        let weight = int(weight.weight_in_storage_item)?;
        tell(
            "storage_weight_modifier",
            compound([("weight_in_storage_item", weight)]),
        );
    }
    if let Some(bundle) = &c.bundle_interaction {
        let slots = int(bundle.num_viewable_slots)?;
        tell(
            "bundle_interaction",
            compound([("num_viewable_slots", slots)]),
        );
    }
    if let Some(durability) = &c.durability {
        let chance = durability.damage_chance;
        let (min, max) = chance.map_or((100, 100), |chance| (chance.min, chance.max));
        tell(
            "durability",
            compound([
                (
                    "damage_chance",
                    compound([("max", Tag::Int(max)), ("min", Tag::Int(min))]),
                ),
                ("max_durability", Tag::Int(durability.max_durability)),
            ]),
        );
    }
    if let Some(repairable) = &c.repairable {
        let rows: Option<Vec<Tag>> = repairable
            .repair_items
            .iter()
            .map(|row| {
                let items = row.items.iter().map(|item| match item {
                    ItemDescriptor::Name(name) => compound([("name", text(name))]),
                    ItemDescriptor::Tags { tags } => compound([("tags", text(tags))]),
                });
                Some(compound([
                    ("items", Tag::List(items.collect())),
                    // Only seen as an expression.
                    ("repair_amount", text(row.repair_amount.as_str()?)),
                ]))
            })
            .collect();
        match rows {
            Some(rows) => tell("repairable", compound([("repair_items", Tag::List(rows))])),
            None => untold.push("minecraft:repairable with a number".into()),
        }
    }
    if let Some(enchantable) = &c.enchantable {
        tell(
            "enchantable",
            compound([
                ("slot", text(&enchantable.slot)),
                ("value", byte(enchantable.value)?),
            ]),
        );
    }
    if let Some(cooldown) = &c.cooldown {
        tell(
            "cooldown",
            compound([
                ("category", text(&cooldown.category)),
                ("duration", Tag::Float(cooldown.duration)),
                ("type", text(cooldown.kind.as_deref().unwrap_or("use"))),
            ]),
        );
    }
    if let Some(sounds) = &c.swing_sounds {
        let sounds = [
            ("attack_hit", &sounds.attack_hit),
            ("attack_miss", &sounds.attack_miss),
            ("attack_critical_hit", &sounds.attack_critical_hit),
        ];
        let sounds = sounds
            .into_iter()
            .filter_map(|(name, sound)| Some((name.to_owned(), text(sound.as_deref()?))));
        tell("swing_sounds", Tag::Compound(sounds.collect()));
    }
    if let Some(piercing) = &c.piercing_weapon {
        tell(
            "piercing_weapon",
            compound([
                ("creative_reach", range(piercing.creative_reach)),
                ("hitbox_margin", Tag::Float(piercing.hitbox_margin)),
                ("reach", range(piercing.reach)),
            ]),
        );
    }
    if let Some(kinetic) = &c.kinetic_weapon {
        // Its own name once more inside, as BDS sends it.
        tell(
            "kinetic_weapon",
            compound([(
                "minecraft:kinetic_weapon",
                compound([
                    ("creative_reach", range(kinetic.creative_reach)),
                    (
                        "damage_conditions",
                        kinetic_conditions(&kinetic.damage_conditions)?,
                    ),
                    ("damage_modifier", Tag::Float(0.0)),
                    ("damage_multiplier", Tag::Float(kinetic.damage_multiplier)),
                    ("delay", short(kinetic.delay)?),
                    (
                        "dismount_conditions",
                        kinetic_conditions(&kinetic.dismount_conditions)?,
                    ),
                    ("hitbox_margin", Tag::Float(kinetic.hitbox_margin)),
                    (
                        "knockback_conditions",
                        kinetic_conditions(&kinetic.knockback_conditions)?,
                    ),
                    ("reach", range(kinetic.reach)),
                ]),
            )]),
        );
    }
    if let Some(placer) = &c.block_placer {
        if !placer.use_on.is_empty() {
            untold.push("minecraft:block_placer use_on".into());
        }
        tell(
            "block_placer",
            compound([
                ("alignedPlacement", flag(false)),
                ("block", text(&placer.block)),
                ("canUseBlockAsIcon", flag(true)),
                ("replaceBlockItem", flag(placer.replace_block_item)),
                ("use_on", Tag::List(Vec::new())),
            ]),
        );
        tell(
            "publisher_on_use_on",
            compound([("autoSucceedOnClient", flag(false))]),
        );
    }
    if let Some(compostable) = &c.compostable {
        let chance = byte(compostable.composting_chance)?;
        tell("compostable", compound([("composting_chance", chance)]));
    }
    if let Some(projectile) = &c.projectile {
        // What BDS 1.26.71 says for the ice ball, a document of 1.26.70, and for the wind
        // charge, one of 1.26.30. Where between them it changed is not known.
        let unset = if item.format_version < FormatVersion([1, 26, 70]) {
            0.0
        } else {
            -1.0
        };
        let name = &projectile.projectile_entity;
        let namespace = if name.contains(':') { "" } else { "minecraft:" };
        tell(
            "projectile",
            compound([
                (
                    "minimum_critical_power",
                    Tag::Float(projectile.minimum_critical_power.unwrap_or(unset)),
                ),
                // With an empty event, as BDS writes a reference to an entity.
                ("projectile_entity", text(&format!("{namespace}{name}<>"))),
            ]),
        );
    }
    if let Some(throwable) = &c.throwable {
        let number = |value: Option<f32>, unset| Tag::Float(value.unwrap_or(unset));
        tell(
            "throwable",
            compound([
                ("do_swing_animation", flag(throwable.do_swing_animation)),
                (
                    "launch_power_scale",
                    number(throwable.launch_power_scale, 1.0),
                ),
                (
                    "max_draw_duration",
                    number(throwable.max_draw_duration, 0.0),
                ),
                ("max_launch_power", number(throwable.max_launch_power, 1.0)),
                (
                    "min_draw_duration",
                    number(throwable.min_draw_duration, 0.0),
                ),
                (
                    "scale_power_by_draw_duration",
                    flag(throwable.scale_power_by_draw_duration.unwrap_or(false)),
                ),
            ]),
        );
    }
    if let Some(fuel) = &c.fuel {
        tell("fuel", compound([("duration", Tag::Float(fuel.duration))]));
    }
    if c.wearable.is_some() {
        untold.push("minecraft:wearable".into());
    }
    if c.seed.is_some() {
        untold.push("minecraft:seed".into());
    }
    untold.extend(c.unknown.iter().map(|(name, _)| name.clone()));
    Ok(told)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every component-based item of BDS 1.26.51, made from its pack document,
    /// is what BDS sends (the rows' component data is that of its item registry
    /// packet).
    #[test]
    fn vanilla_items_are_told_as_bds_tells_them() {
        let documents = unastar_data::item_components::decode_vanilla().unwrap();
        let mut made = 0;
        for vanilla in unastar_data::items::vanilla() {
            if !vanilla.component_based || vanilla.version != DATA_DRIVEN {
                continue;
            }
            let document = documents
                .iter()
                .find(|item| item.identifier == vanilla.identifier)
                .unwrap_or_else(|| panic!("{} has a document", vanilla.identifier));
            let row = replacing_row(vanilla, document).unwrap();
            assert_eq!(row.untold, Vec::<String>::new(), "{}", vanilla.identifier);
            assert_eq!(row.data, *vanilla, "{}", vanilla.identifier);
            made += 1;
        }
        assert_eq!(made, 34);
    }
}
