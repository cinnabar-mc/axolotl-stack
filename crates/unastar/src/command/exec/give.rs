//! `/give <player> <itemName> [amount] [data] [components]`.
//!
//! Measured (BDS 1.26.51): the items fill matching stacks, then empty slots
//! of the main inventory (`/give @s stone 600` makes nine stacks of 64 and
//! one of 24); the answer is `commands.give.success [item name, amount,
//! player names]`, each target reads `commands.give.successRecipient [item
//! name, amount]`, gets its whole inventory resent and hears `pop` at its eye
//! position. Legacy spellings resolve through the item registry's measured
//! identities; `components` carries the vanilla item components
//! (`minecraft:can_place_on`, `minecraft:can_destroy`, `minecraft:item_lock`
//! as NBT byte 1 = lock_in_slot / 2 = lock_in_inventory,
//! `minecraft:keep_on_death` as NBT byte 1).
//!
//! What lands in the slot, and the items `/give` refuses, are measured for
//! every item of the native registry (`unastar_data::give`): a legacy name
//! gives its first flattened item (`wool` gives `white_wool`), three items
//! the item list names answer `commands.give.item.notFound` with an empty
//! name, and `air` is "given" (a success; the slot stays empty).
//!
//! The recipes the items unlock follow at the end of the tick
//! (`crate::crafting::unlocks`). Names and data values from before the
//! flattening give what they became (`/give @s wool 3 14` is red wool;
//! [`crate::command::legacy`]). [INFERENCE] A data value that names nothing
//! answers `commands.give.item.invalid`.

use zuri_nbt::{NBTTag, tag};

use crate::command::names;
use crate::command::prelude::*;
use crate::entity::components::MainInventory;
use crate::entity::spawn_item_drop;
use crate::item::ItemStack;
use crate::item::enchant::{item_tag, with_block_lists, with_durability_damage, with_item_tag};
use crate::server::game::maps;
use crate::server::game::types::{BlockRegistryResource, ItemRegistryResource};

overloads! {
    pub enum GiveArgs for "give" {
        0 => Give {
            player: Target,
            item_name: EnumValue = "itemName",
            amount: Option<i32>,
            data: Option<i32>,
            components: Option<serde_json::Value>,
        },
    }
}

/// Largest `amount` accepted. [INFERENCE] BDS's item count bound (`i16`).
const MAX_AMOUNT: i32 = i16::MAX as i32;

pub fn run(ctx: &mut CommandContext<'_>, args: GiveArgs) -> CommandResult {
    let GiveArgs::Give {
        player,
        item_name,
        amount,
        data,
        components,
    } = args;
    let amount = amount.unwrap_or(1);
    // [INFERENCE] amount bounds answer the generic number messages.
    if amount < 1 {
        return failure!("commands.generic.num.tooSmall", amount, 1);
    }
    if amount > MAX_AMOUNT {
        return failure!("commands.generic.num.tooBig", amount, MAX_AMOUNT);
    }
    let stack = given_stack(ctx.world, &item_name, data.unwrap_or(0))?;
    let stack = match &components {
        Some(components) => with_components(ctx.world, stack, components)?,
        None => stack,
    };

    let targets = ctx.players(Some(&player))?;
    start_map(ctx, &stack)?;
    let name = names::item_name(&stack);
    for &target in &targets {
        ctx.at(target, |world, target| {
            give(world, target, &stack, amount as u32);
            crate::server::game::send_inventory_contents(world, target);
        });
        ctx.notify(
            target,
            "commands.give.successRecipient",
            vec![name.clone(), amount.to_string()],
        );
        ctx.at(target, |world, target| {
            if let Some(eye) = crate::entity::geometry::eye_position(world, target) {
                crate::entity::mob::net::sound::play_level_sound(world, None, eye, "pop", -1);
            }
        });
    }
    Ok(CommandOutput::success(
        "commands.give.success",
        vec![name, amount.to_string(), ctx.names(&targets)],
    )
    .with_count(targets.len()))
}

/// Starts the map of a given filled map; fails when the source started too many
/// just now, instead of giving a map without one. The message is ours.
pub(super) fn start_map(
    ctx: &mut CommandContext<'_>,
    stack: &ItemStack,
) -> Result<(), CommandOutput> {
    maps::start_given(ctx.world, ctx.source.authority, stack, ctx.source.position).map_err(
        |maps::TooMany| CommandOutput::failure("Too many new maps at once, wait a moment", vec![]),
    )
}

pub(super) fn given_stack(
    world: &World,
    name: &str,
    data: i32,
) -> Result<ItemStack, CommandOutput> {
    let invalid = || CommandOutput::failure("commands.give.item.invalid", vec![name.to_owned()]);
    let items = &world.resource::<ItemRegistryResource>().0;
    let blocks = &world.resource::<BlockRegistryResource>().0;
    // Measured (`unastar_data::give`): a few listed items are not given,
    // with an empty item name, and a legacy name gives its flattened item.
    let qualified = unastar_data::item_identity::qualify(name);
    let qualified: &str = &qualified;
    let table = unastar_data::give::vanilla();
    if table.not_found.iter().any(|n| n == qualified) {
        return failure!("commands.give.item.notFound", "");
    }
    if data == 0
        && let Some(given) = table.given.get(qualified)
        && given.item != qualified
    {
        return given_stack(world, &given.item, 0);
    }
    // What an old name or data value became is current, so this looks once.
    if let Some((current, data)) = crate::command::legacy::item(name, data) {
        return given_stack(world, current, data);
    }
    let spelled = if data == 0 {
        name.to_owned()
    } else {
        format!("{name}:{data}")
    };
    let identity = items.resolve_identity(&spelled).ok_or_else(invalid)?;
    let entry = items.get(identity.id).ok_or_else(invalid)?;
    let stack = items
        .stack_with_block(entry.identifier(), 1, blocks)
        .ok_or_else(invalid)?;
    let stack = with_given_user_data(
        world,
        stack,
        crate::server::game::durability::max_durability(entry) > 0,
    );
    let aliased = entry.identifier() != qualified;
    let aux = identity.data.unwrap_or(0);
    if data == 0 || aliased {
        // No data value, or a measured legacy alias consumed it.
        return Ok(stack.with_damage(aux));
    }
    if entry.tool_info().max_damage > 0 {
        return Ok(with_durability_damage(&stack, data));
    }
    if entry.stacked_by_data() {
        return Ok(stack.with_damage(aux));
    }
    Err(invalid())
}

/// The NBT compound BDS 1.26.51 writes into a stack it gives, beyond
/// `Damage` (capture of `tools/bds-sweep/scripts/give.txt`,
/// `testdata/bds-give.json`).
fn given_tag(item_id: &str) -> Option<tag::Compound> {
    let compound = |entries: Vec<(&str, NBTTag)>| {
        tag::Compound(
            entries
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
        )
    };
    let byte = |value: u8| NBTTag::Byte(tag::Byte(value));
    Some(match item_id {
        "minecraft:banner" => compound(vec![("Type", NBTTag::Int(tag::Int(0)))]),
        "minecraft:firework_rocket" => compound(vec![(
            "Fireworks",
            NBTTag::Compound(compound(vec![
                ("Explosions", NBTTag::List(tag::List(Vec::new()))),
                ("Flight", byte(1)),
            ])),
        )]),
        "minecraft:firework_star" => compound(vec![
            (
                "FireworksItem",
                NBTTag::Compound(compound(vec![
                    ("FireworkColor", NBTTag::ByteArray(tag::ByteArray(vec![0]))),
                    (
                        "FireworkFade",
                        NBTTag::ByteArray(tag::ByteArray(Vec::new())),
                    ),
                    ("FireworkFlicker", byte(0)),
                    ("FireworkTrail", byte(0)),
                    ("FireworkType", byte(0)),
                ])),
            ),
            // ARGB 0xff1d1d21, the black dye's firework colour.
            ("customColor", NBTTag::Int(tag::Int(0xff1d_1d21_u32 as i32))),
        ]),
        _ => return None,
    })
}

/// A given stack as BDS writes it: an item with durability carries
/// `Damage` 0 (the flint and steel, every tool, weapon and armour piece, the
/// shield...), the banner and fireworks their measured tags, and a filled map a
/// new `map_uuid`, whose map the command starts ([`start_map`]).
fn with_given_user_data(world: &World, stack: ItemStack, durable: bool) -> ItemStack {
    if stack.item_id() == maps::items::FILLED {
        let id = world.get_resource::<maps::Maps>().map(maps::Maps::free_id);
        return id.map_or(stack.clone(), |id| maps::items::with_map(&stack, id));
    }
    if let Some(compound) = given_tag(stack.item_id()) {
        return with_item_tag(&stack, compound);
    }
    if durable || UNDECLARED_DURABLE.contains(&stack.item_id()) {
        return with_durability_damage(&stack, 0);
    }
    stack
}

/// Items BDS gives with `Damage` 0 though the native item data declares no
/// durability for them (the `/give` sweep). Fishing wears the rod and a
/// strider's boost the stick (`server::game::durability`); nothing wears the
/// wolf armour on this server.
const UNDECLARED_DURABLE: [&str; 3] = [
    "minecraft:fishing_rod",
    "minecraft:warped_fungus_on_a_stick",
    "minecraft:wolf_armor",
];

/// `stack` carrying the vanilla item components of `/give`'s JSON.
pub(super) fn with_components(
    world: &World,
    stack: ItemStack,
    components: &serde_json::Value,
) -> Result<ItemStack, CommandOutput> {
    // [INFERENCE] malformed components answer `commands.give.tagError`
    // with the offending component.
    let tag_error =
        |what: &str| CommandOutput::failure("commands.give.tagError", vec![what.to_owned()]);
    let serde_json::Value::Object(components) = components else {
        return Err(tag_error(&components.to_string()));
    };
    let blocks = &world.resource::<BlockRegistryResource>().0;
    let block_list = |key: &str, value: &serde_json::Value| -> Result<Vec<String>, CommandOutput> {
        let names = value
            .get("blocks")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| tag_error(key))?;
        names
            .iter()
            .map(|name| {
                let name = name.as_str().ok_or_else(|| tag_error(key))?;
                let name = unastar_data::item_identity::qualify(name).into_owned();
                blocks
                    .get_by_name(&name)
                    .map(|_| name)
                    .ok_or_else(|| tag_error(key))
            })
            .collect()
    };
    let mut compound = item_tag(&stack).unwrap_or_default();
    let mut tagged = false;
    let mut can_place_on = Vec::new();
    let mut can_destroy = Vec::new();
    for (key, value) in components {
        match key.as_str() {
            "minecraft:can_place_on" => can_place_on = block_list(key, value)?,
            "minecraft:can_destroy" => can_destroy = block_list(key, value)?,
            "minecraft:item_lock" => {
                let mode = match value.get("mode").and_then(serde_json::Value::as_str) {
                    Some("lock_in_slot") => 1,
                    Some("lock_in_inventory") => 2,
                    _ => return Err(tag_error(key)),
                };
                compound
                    .0
                    .insert(key.clone(), NBTTag::Byte(tag::Byte(mode)));
                tagged = true;
            }
            "minecraft:keep_on_death" => {
                compound.0.insert(key.clone(), NBTTag::Byte(tag::Byte(1)));
                tagged = true;
            }
            // [INFERENCE] other keys are not item components; ignored.
            _ => {}
        }
    }
    let stack = if tagged {
        with_item_tag(&stack, compound)
    } else {
        stack
    };
    Ok(if can_place_on.is_empty() && can_destroy.is_empty() {
        stack
    } else {
        with_block_lists(&stack, &can_place_on, &can_destroy)
    })
}

/// Put `amount` of `stack` into `player`'s main inventory, matching stacks
/// first; what does not fit drops at the player as if it threw it.
pub(super) fn give(world: &mut World, player: Entity, stack: &ItemStack, amount: u32) {
    let per_stack = u32::from(stack.max_stack_size().max(1));
    let mut overflow = Vec::new();
    if let Some(mut main) = world.get_mut::<MainInventory>(player) {
        let mut remaining = amount;
        while remaining > 0 {
            let count = remaining.min(per_stack);
            remaining -= count;
            let (_, leftover) = main.0.add_item(stack.clone().with_count(count as u8));
            if !leftover.is_empty() {
                overflow.push(leftover);
            }
        }
    }
    let Some(eye) = world
        .get::<crate::entity::components::Position>(player)
        .map(|p| p.0)
    else {
        return;
    };
    for leftover in overflow {
        spawn_item_drop(world, eye, leftover, Some(player));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::exec::test_support::Harness;
    use crate::command::output::translation_text;
    use crate::entity::components::{DroppedItem, ItemEntityStack};
    use crate::item::enchant::block_lists;
    use crate::server::game::capture_replay::then;
    use jolyne::valentine::McpePacketData;

    fn main_slots(h: &mut Harness, player: Entity) -> Vec<(String, u8)> {
        h.world()
            .get::<MainInventory>(player)
            .unwrap()
            .0
            .slots()
            .iter()
            .map(|s| (s.item_id().to_owned(), s.count))
            .collect()
    }

    fn slot(h: &mut Harness, player: Entity, index: usize) -> ItemStack {
        h.world().get::<MainInventory>(player).unwrap().0.slots()[index].clone()
    }

    #[test]
    fn giving_wheat_matches_bds() {
        let mut h = Harness::new();
        let op = h.player("BDSExtractor", true);
        h.view_chunk(op);
        assert_eq!(
            h.run(op, "/give @s wheat 64"),
            CommandOutput::success(
                "commands.give.success",
                vec!["Wheat".into(), "64".into(), "BDSExtractor".into()]
            )
        );
        assert_eq!(main_slots(&mut h, op)[0], ("minecraft:wheat".into(), 64));

        let sent = h.sent(op);
        let contents: Vec<_> = sent
            .iter()
            .filter_map(|p| match p {
                McpePacketData::InventoryContentPacket(c) => Some(c.slots.len()),
                _ => None,
            })
            .collect();
        assert_eq!(contents, [36, 5, 57, 1], "main, armour, UI, offhand");
        assert!(
            sent.iter()
                .any(|p| matches!(p, McpePacketData::PlayerHotbarPacket(_)))
        );
        let recipient = format!(
            "{:?}",
            translation_text(
                "commands.give.successRecipient",
                &["Wheat".into(), "64".into()]
            )
        );
        assert!(
            sent.iter().any(
                |p| matches!(p, McpePacketData::TextPacket(t) if format!("{t:?}") == recipient)
            )
        );
        let pop = sent
            .iter()
            .find_map(|p| match p {
                McpePacketData::LevelSoundEventPacket(s) if &*s.sound_event == "pop" => Some(s),
                _ => None,
            })
            .expect("pop at the player");
        assert_eq!(
            (pop.position.x, pop.position.y, pop.position.z),
            (3.5, 65.62, 3.5)
        );
        assert_eq!((pop.data, pop.actor_unique_id), (-1, -1));
        assert_eq!(&*pop.actor_identifier, "");
    }

    #[test]
    fn amounts_fill_stacks_then_empty_slots_and_drop_the_rest() {
        let mut h = Harness::new();
        let op = h.player("BDSExtractor", true);
        h.run(op, "/give @s wheat 64");
        h.run(op, "/give @s minecraft:diamond_sword");
        assert_eq!(
            h.run(op, "/give @s stone 600"),
            CommandOutput::success(
                "commands.give.success",
                vec!["Stone".into(), "600".into(), "BDSExtractor".into()]
            )
        );
        let slots = main_slots(&mut h, op);
        assert_eq!(slots[0], ("minecraft:wheat".into(), 64));
        assert_eq!(slots[1], ("minecraft:diamond_sword".into(), 1));
        for slot in &slots[2..11] {
            assert_eq!(*slot, ("minecraft:stone".into(), 64));
        }
        assert_eq!(slots[11], ("minecraft:stone".into(), 24));

        // Stone merges into the partial stack; the rest of 36 slots fill and
        // what is left drops at the player.
        h.run(op, "/give @s stone 2000");
        let slots = main_slots(&mut h, op);
        assert!(
            slots[11..]
                .iter()
                .all(|s| *s == ("minecraft:stone".into(), 64))
        );
        let stored: u32 = slots[2..].iter().map(|s| u32::from(s.1)).sum();
        let mut drops = h
            .world()
            .query_filtered::<&ItemEntityStack, bevy_ecs::query::With<DroppedItem>>();
        let dropped: u32 = drops.iter(h.world()).map(|s| u32::from(s.0.count)).sum();
        assert_eq!(stored + dropped, 2600);
        assert!(dropped > 0);
    }

    #[test]
    fn data_values_and_invalid_items() {
        let mut h = Harness::new();
        let op = h.player("BDSExtractor", true);
        assert!(h.run(op, "/give @s bucket 1 1").is_success());
        assert_eq!(slot(&mut h, op, 0).item_id(), "minecraft:milk_bucket");
        assert!(h.run(op, "/give @s diamond_sword 1 17").is_success());
        assert_eq!(
            crate::item::enchant::durability_damage(&slot(&mut h, op, 1)),
            17
        );
        // Names and data values of old give what they became, a current
        // name's old data values too.
        for (index, (line, item)) in [
            ("wool 3 14", "minecraft:red_wool"),
            ("stone 3 1", "minecraft:granite"),
            ("stone_slab 3 3", "minecraft:cobblestone_slab"),
            ("reeds 3", "minecraft:sugar_cane"),
            ("fish 3", "minecraft:cod"),
        ]
        .into_iter()
        .enumerate()
        {
            let output = h.run(op, &format!("/give @s {line}"));
            assert!(output.is_success(), "{line}: {output:?}");
            assert_eq!(slot(&mut h, op, 2 + index).item_id(), item, "{line}");
        }
        // A data value that names nothing.
        for name in ["bucket", "wool", "diamond"] {
            assert_eq!(
                h.run(op, &format!("/give @s {name} 1 99")),
                CommandOutput::failure("commands.give.item.invalid", vec![name.into()])
            );
        }
        assert_eq!(main_slots(&mut h, op)[7].1, 0, "nothing given");
    }

    #[test]
    fn components_become_item_data() {
        let mut h = Harness::new();
        let op = h.player("BDSExtractor", true);
        h.run(op, "/give @s wheat 32");
        assert_eq!(
            h.run(op, r#"/give @s wheat 64 0 {"minecraft:keep_on_death":{}}"#),
            CommandOutput::success(
                "commands.give.success",
                vec!["Wheat".into(), "64".into(), "BDSExtractor".into()]
            )
        );
        // Different item data: a stack of its own.
        let kept = slot(&mut h, op, 1);
        assert_eq!((kept.item_id(), kept.count), ("minecraft:wheat", 64));
        assert!(crate::entity::player_life::death::keeps_on_death(&kept));

        assert_eq!(
            h.run(
                op,
                r#"/give @s minecraft:diamond_sword 1 0 {"minecraft:item_lock":{"mode":"lock_in_inventory"}}"#
            ),
            CommandOutput::success(
                "commands.give.success",
                vec!["Diamond Sword".into(), "1".into(), "BDSExtractor".into()]
            )
        );
        let locked = item_tag(&slot(&mut h, op, 2)).unwrap();
        assert!(matches!(
            locked.0.get("minecraft:item_lock"),
            Some(NBTTag::Byte(b)) if b.0 == 2
        ));

        h.run(
            op,
            r#"/give @s diamond_pickaxe 1 0 {"minecraft:can_destroy":{"blocks":["stone"]},"minecraft:can_place_on":{"blocks":["minecraft:dirt","grass_block"]}}"#,
        );
        assert_eq!(
            block_lists(&slot(&mut h, op, 3)),
            (
                vec![
                    "minecraft:dirt".to_owned(),
                    "minecraft:grass_block".to_owned()
                ],
                vec!["minecraft:stone".to_owned()]
            )
        );
        assert_eq!(
            h.run(
                op,
                r#"/give @s stone 1 0 {"minecraft:item_lock":{"mode":"nope"}}"#
            ),
            CommandOutput::failure("commands.give.tagError", vec!["minecraft:item_lock".into()])
        );
    }

    /// Every item of the native registry given on BDS 1.26.51
    /// (`testdata/bds-give.json`): the same user data for every item BDS
    /// gives. (The table's `refused` items, which BDS's `/give` does not
    /// accept, are given here: a commands-lane gap.)
    #[test]
    fn every_item_is_given_like_bds() {
        #[derive(serde::Deserialize)]
        struct Given {
            id: i32,
            aux: u32,
            block: u32,
            user_data: String,
        }
        #[derive(serde::Deserialize)]
        struct Table {
            given: std::collections::BTreeMap<String, Given>,
        }
        let table: Table = serde_json::from_str(include_str!("testdata/bds-give.json")).unwrap();
        let mut h = Harness::new();
        let world = h.world();
        let items = world.resource::<ItemRegistryResource>().0.clone();
        let block_ids = crate::server::game::types::block_network_ids(world);
        let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let mut wrong = Vec::new();
        for (name, bds) in &table.given {
            let short = name.trim_start_matches("minecraft:");
            let Ok(stack) = given_stack(world, short, 0) else {
                wrong.push(format!("{name}: refused, BDS gives it"));
                continue;
            };
            // Each filled map given is a new one: compare as BDS's.
            let stack = match maps::items::shown(&stack) {
                Some(_) => maps::items::with_map(&stack, -4_294_967_288),
                None => stack,
            };
            let ours = crate::server::game::item_descriptor(&stack, &items, block_ids).unwrap();
            // Compared as NBT (a compound's key order is not kept) and as
            // the bytes after it.
            let bds_bytes: Vec<u8> = (0..bds.user_data.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&bds.user_data[i..i + 2], 16).unwrap())
                .collect();
            let bds_stack = stack.clone().with_nbt(bds_bytes.clone());
            // Equal tags encode to the same length in any key order, so the
            // lengths and the last 8 bytes (the can-place-on and
            // can-destroy counts) compare what follows the NBT.
            let tail = |bytes: &[u8]| bytes[bytes.len().saturating_sub(8)..].to_vec();
            if item_tag(&stack) != item_tag(&bds_stack)
                || ours.user_data_buffer.len() != bds_bytes.len()
                || tail(&ours.user_data_buffer) != tail(&bds_bytes)
            {
                wrong.push(format!(
                    "{name}: user data BDS {}, ours {}",
                    bds.user_data,
                    hex(&ours.user_data_buffer)
                ));
            }
            // Legacy names give their flattened item and stacks carry BDS's
            // block state (`every_item_is_given_as_bds_gives_it`).
            if (i32::from(ours.id), ours.auxvalue, ours.block_runtime_id)
                != (then::item(bds.id), bds.aux, then::block(bds.block))
            {
                wrong.push(format!(
                    "{name}: item, aux, block BDS {:?}, ours {:?}",
                    (bds.id, bds.aux, bds.block),
                    (ours.id, ours.auxvalue, ours.block_runtime_id)
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "{}",
            wrong.join(
                "
"
            )
        );
    }
}

/// Replays of the committed BDS 1.26.51 command capture
/// (`crates/bds-extractor/captures/1.26.51/operator-commands`).
#[cfg(test)]
mod bds_capture {
    use crate::command::exec::evidence::{Replay, assert_same_packets};

    #[test]
    fn give_and_clear_match_the_bds_capture() {
        let steps = Replay::new().assert_segment("give", &[]);
        assert_same_packets(&steps, &["TextPacket"], &[]);
    }
}

/// The BDS 1.26.51 `/give` sweep (`testdata/bds-give.json`, every item of
/// the native registry).
#[cfg(test)]
mod sweep {
    use std::collections::BTreeMap;

    use sha2::Digest;

    use crate::command::exec::test_support::Harness;
    use crate::server::game::capture_replay::then;
    use crate::server::game::types::ItemRegistryResource;

    /// One given stack: hotbar slot 0 after `/give @s <item>`.
    #[derive(serde::Deserialize)]
    struct Given {
        id: i32,
        block: u32,
    }

    #[derive(serde::Deserialize)]
    struct Sweep {
        given: BTreeMap<String, Given>,
        refused: Vec<String>,
    }

    const SWEEP: &str = include_str!("testdata/bds-give.json");

    fn sweep() -> Sweep {
        serde_json::from_str(SWEEP).expect("the give sweep")
    }

    /// Every item BDS gives lands as the item and block state BDS's did.
    #[test]
    fn every_item_is_given_as_bds_gives_it() {
        let mut h = Harness::new();
        let world = h.world();
        let ids = crate::server::game::types::block_network_ids(world);
        let mut wrong = Vec::new();
        for (name, bds) in &sweep().given {
            let short = name.trim_start_matches("minecraft:");
            let stack = match super::given_stack(world, short, 0) {
                Ok(stack) => stack,
                Err(output) => {
                    wrong.push(format!("{name}: refused ({output:?})"));
                    continue;
                }
            };
            let id = stack.item().map(|item| item.network_id());
            let block = ids.item_block_to_wire(
                id.unwrap_or_default(),
                u32::try_from(stack.runtime_id).unwrap_or_default(),
            );
            if (id, block, stack.damage) != (Some(then::item(bds.id)), then::block(bds.block), 0) {
                wrong.push(format!(
                    "{name}: ours {id:?} {block} {}, BDS {} {}",
                    stack.damage, bds.id, bds.block
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "{}",
            wrong.join(
                "
"
            )
        );
    }

    /// The command probe's refusals (`testdata/bds-command-probe.json`).
    #[test]
    fn refusals_answer_like_bds() {
        use crate::command::exec::probe::{Probe, captured_player, player_commands};
        let mut probe = Probe::new();
        let player = probe.player();
        let commands = player_commands("/give @s ");
        assert!(commands.len() >= 7);
        for command in commands {
            let output = probe.h.run(player, &command);
            assert_eq!(output.messages, captured_player(&command), "{command}");
        }
        // Every refused item outside the command's item list is a syntax error.
        let sweep = sweep();
        let not_found = &unastar_data::give::vanilla().not_found;
        for name in &sweep.refused {
            let short = name.trim_start_matches("minecraft:");
            let output = probe.h.run(player, &format!("/give @s {short}"));
            let key = &output.messages[0].key;
            if not_found.contains(name) {
                assert_eq!(key, "commands.give.item.notFound", "{name}");
            } else if name != "minecraft:air" {
                assert_eq!(key, "commands.generic.syntax", "{name}");
            }
        }
    }

    /// Writes `crates/unastar-data/data/measured/give_items.json` from the
    /// sweep: `UNASTAR_GIVE_TABLE_OUT=<path> cargo test -p unastar --lib
    /// writes_the_give_table -- --ignored`.
    #[test]
    #[ignore = "writes unastar-data's give table from testdata/bds-give.json"]
    fn writes_the_give_table() {
        let out = std::env::var("UNASTAR_GIVE_TABLE_OUT").expect("UNASTAR_GIVE_TABLE_OUT");
        let mut h = Harness::new();
        let world = h.world();
        let items = world.resource::<ItemRegistryResource>().0.clone();
        let schema = crate::command::schema::CommandSchema::vanilla();
        let sweep = sweep();
        let given: serde_json::Map<String, serde_json::Value> = sweep
            .given
            .iter()
            .map(|(name, given)| {
                let item = items.get_by_network_id(given.id).expect("an item BDS gave");
                let value = serde_json::json!({
                    "item": item.identifier(),
                });
                (name.clone(), value)
            })
            .collect();
        // Air is "given" (the answer is a success; the slot stays empty).
        let not_found: Vec<&String> = sweep
            .refused
            .iter()
            .filter(|name| *name != "minecraft:air")
            .filter(|name| schema.enum_value("Item", name).is_some())
            .collect();
        let source_sha256: String = sha2::Sha256::digest(SWEEP.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let table = serde_json::json!({
            "source_sha256": source_sha256,
            "//": "BDS 1.26.51 /give @s <item> for every item of the native registry: the item in \
                   hotbar slot 0 (from crates/unastar/src/command/exec/testdata/bds-give.json by the \
                   ignored test writes_the_give_table in crates/unastar/src/command/exec/give.rs); \
                   not_found: in the command's item list, answered commands.give.item.notFound. The \
                   block state a stack carries is unastar_data::item_blocks.",
            "given": given,
            "not_found": not_found,
        });
        let text = serde_json::to_string_pretty(&table).expect("JSON") + "\n";
        std::fs::write(out, text).expect("write the give table");
    }
}
