//! Counting every item of the [`Room`]: what players, blocks, mobs, the ground
//! and the records of absent players hold.
//!
//! What a block holds is read from the chunk's own data, the form that is
//! saved, by looking for item compounds in it. So the count does not lean on
//! the code it checks, a new kind of container is counted without being named
//! here, and what a block only has in memory is missing at once.
//!
//! [`Room::ending`] writes the same count down for another server's to be
//! compared with.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::{NBTTag, tag};

use super::{INSIDE, Room, WALL};
use crate::entity::components::{
    ArmourInventory, EnderChestInventory, FallingBlock, ItemEntityStack, MainInventory,
    OffhandSlot, PlayerUi,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::admire::OwesTrade;
use crate::entity::mob::gear::body::BodyGear;
use crate::entity::mob::gear::inventory::MobInventory;
use crate::entity::mob::gear::{GearSlot, MobEquipment, PendingEquip};
use crate::entity::mob::leash::Leashed;
use crate::entity::mob::state::{Dead, StruckBy};
use crate::entity::painting::Painting;
use crate::entity::projectile::ProjectileItem;
use crate::item::ItemStack;
use crate::item::enchant::item_tag;
use crate::registry::BlockRegistry;
use crate::server::game::types::ItemRegistryResource;
use crate::storage::{PlayerData, StoredItemStack};
use crate::world::ecs::ChunkData;

/// A kind of matter: items that crafting, smelting or using turns into each
/// other are of one kind.
pub(super) type Kind = &'static str;

/// What one of `item` is worth, in units of its kind that no recipe the room
/// allows changes; `None` for items nobody counts (loot).
pub(super) fn worth(item: &str) -> Option<(Kind, i64)> {
    Some(match item.strip_prefix("minecraft:")? {
        "oak_log" | "charcoal" => ("wood", 8),
        "oak_planks" => ("wood", 2),
        "stick" => ("wood", 1),
        "crafting_table" => ("wood", 8),
        "chest" => ("wood", 16),
        "gold_block" => ("gold", 81),
        "gold_ingot" | "raw_gold" => ("gold", 9),
        "gold_nugget" => ("gold", 1),
        "bucket" | "water_bucket" | "milk_bucket" | "axolotl_bucket" => ("bucket", 1),
        "potion" | "glass_bottle" | "honey_bottle" => ("bottle", 1),
        "emerald" => ("emerald", 1),
        "potato" | "baked_potato" => ("potato", 1),
        "sand" | "glass" => ("sand", 1),
        "bread" => ("bread", 1),
        "saddle" => ("saddle", 1),
        "lead" => ("lead", 1),
        "music_disc_cat" => ("disc", 1),
        "writable_book" => ("book", 1),
        "frame" => ("frame", 1),
        "dandelion" => ("flower", 1),
        "undyed_shulker_box" | "red_shulker_box" => ("shulker box", 1),
        "bundle" | "red_bundle" => ("bundle", 1),
        "diamond_sword" => ("sword", 1),
        "trident" => ("trident", 1),
        "arrow" => ("arrow", 1),
        "painting" => ("painting", 1),
        "lapis_lazuli" => ("lapis", 1),
        _ => return None,
    })
}

/// How many of each item are where.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Census(BTreeMap<(String, String), i64>);

impl Census {
    fn add(&mut self, place: &str, item: &str, count: i64) {
        let key = (item.to_owned(), place.to_owned());
        *self.0.entry(key).or_default() += count;
    }

    fn add_stack(&mut self, place: &str, stack: &ItemStack) {
        if stack.is_empty() {
            return;
        }
        let count = i64::from(stack.count);
        self.add(place, stack.item_id(), count);
        if let Some(tag) = item_tag(stack) {
            self.add_nested(place, &tag, count);
        }
    }

    fn add_stacks<'a>(&mut self, place: &str, stacks: impl IntoIterator<Item = &'a ItemStack>) {
        for stack in stacks {
            self.add_stack(place, stack);
        }
    }

    /// Every item compound in `compound`, which there are `times` of. The depth
    /// is what the server let an item have.
    fn add_nested(&mut self, place: &str, compound: &tag::Compound, mut times: i64) {
        if let (Some(NBTTag::String(name)), Some(NBTTag::Byte(count))) =
            (compound.0.get("Name"), compound.0.get("Count"))
        {
            self.add(place, &name.0, i64::from(count.0) * times);
            times *= i64::from(count.0);
        }
        // A flower pot keeps its plant as a block, a piston what it moves.
        for block in ["PlantBlock", "movingBlock"] {
            if let Some(NBTTag::Compound(block)) = compound.0.get(block)
                && let Some(NBTTag::String(name)) = block.0.get("name")
            {
                self.add(place, &name.0, times);
            }
        }
        for (key, value) in &compound.0 {
            // What a mob's crossbow is loaded with came from nowhere.
            if key == "chargedItem" {
                continue;
            }
            match value {
                NBTTag::Compound(inner) => self.add_nested(place, inner, times),
                NBTTag::List(list) => {
                    for value in &list.0 {
                        if let NBTTag::Compound(inner) = value {
                            self.add_nested(place, inner, times);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// How much there is of each kind.
    pub(super) fn totals(&self) -> BTreeMap<Kind, i64> {
        let mut totals = BTreeMap::new();
        for ((item, _), count) in &self.0 {
            if let Some((kind, units)) = worth(item) {
                *totals.entry(kind).or_default() += units * count;
            }
        }
        totals
    }

    pub(super) fn total(&self, kind: Kind) -> i64 {
        self.totals().get(kind).copied().unwrap_or(0)
    }

    /// The items of `kind` of which there are more or fewer somewhere `later`.
    pub(super) fn moved(&self, later: &Self, kind: Kind) -> Vec<String> {
        let mut keys: Vec<_> = self.0.keys().chain(later.0.keys()).collect();
        keys.retain(|(item, _)| worth(item).is_some_and(|(other, _)| other == kind));
        keys.sort();
        keys.dedup();
        let mut moved = Vec::new();
        for key in keys {
            let (item, place) = key;
            let [was, is] = [self, later].map(|census| census.0.get(key).copied().unwrap_or(0));
            if was != is {
                moved.push(format!("{item}, {place}: {was}, then {is}"));
            }
        }
        moved
    }
}

/// A furnace between two ticks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Furnace {
    /// It took a fuel item in the last tick.
    pub started: bool,
    /// Its input is an old piece of golden gear, which smelts into a nugget.
    pub smelts_gear: bool,
}

/// The room between two ticks.
#[derive(Debug, Clone, Default)]
pub(super) struct Snapshot {
    pub items: Census,
    /// What the blocks themselves are worth, which an explosion may destroy.
    pub blocks: BTreeMap<Kind, i64>,
    /// Where they stand, each with what is on its six sides.
    pub standing: Vec<(Kind, String)>,
    pub furnaces: Vec<Furnace>,
    /// Piglins that put a gold ingot away and will pay for it.
    pub owed: i64,
    /// How many of each mob are alive.
    pub mobs: BTreeMap<String, i64>,
    /// Leads in the hand of a wandering trader, which brings them along.
    pub traders_leads: i64,
    /// Wandering traders that hold a drink.
    pub drinks: i64,
    /// Actors an arrow has hit, and when: the last one that hit each.
    pub shot: Vec<(Entity, u64)>,
    /// What dead mobs did not drop and take with them: a villager's inventory is
    /// its own.
    pub doomed: BTreeMap<Kind, i64>,
}

fn name_of(state: u32) -> &'static str {
    BlockRegistry::vanilla()
        .get_by_runtime_id(state)
        .map_or("", |block| block.string_id.as_str())
}

fn short(compound: &tag::Compound, key: &str) -> i16 {
    match compound.0.get(key) {
        Some(NBTTag::Short(value)) => value.0,
        _ => 0,
    }
}

/// The furnace whose actor `compound` is, if it is one's.
fn furnace(compound: &tag::Compound) -> Option<Furnace> {
    let lit = short(compound, "BurnTime");
    if !compound.0.contains_key("BurnDuration") {
        return None;
    }
    let input = match compound.0.get("Items") {
        Some(NBTTag::List(items)) => items.0.iter().find_map(|item| match item {
            NBTTag::Compound(item) if matches!(item.0.get("Slot"), Some(NBTTag::Byte(slot)) if slot.0 == 0) => {
                match item.0.get("Name") {
                    Some(NBTTag::String(name)) => Some(name.0.clone()),
                    _ => None,
                }
            }
            _ => None,
        }),
        _ => None,
    };
    Some(Furnace {
        started: lit > 0 && lit == short(compound, "BurnDuration"),
        smelts_gear: input.is_some_and(|name| name.starts_with("minecraft:golden_")),
    })
}

impl Room {
    pub(super) fn snapshot(&mut self) -> Snapshot {
        let mut out = Snapshot::default();
        self.count_blocks(&mut out);
        self.count_players(&mut out.items);
        self.count_actors(&mut out);
        out
    }

    /// The count as text, one tab-separated line for each item in a place, each
    /// kind of matter in all and each kind of mob.
    pub(super) fn ending(&mut self) -> String {
        let end = self.snapshot();
        let mut text = String::new();
        let mut line = |what: &str, name: &str, count: i64, place: &str| {
            text.push_str(&format!("{what}\t{name}\t{count}\t{place}\n"));
        };
        for ((item, place), count) in &end.items.0 {
            line("item", item, *count, place);
        }
        for (kind, units) in end.items.totals() {
            line("matter", kind, units, "everywhere");
        }
        for (mob, count) in &end.mobs {
            line("mob", mob, *count, "alive");
        }
        text
    }

    /// Everything of `kind` there is.
    pub(super) fn total(&mut self, kind: Kind) -> i64 {
        self.snapshot().items.total(kind)
    }

    fn count_blocks(&mut self, out: &mut Snapshot) {
        let chunk = self.chunk;
        let data = &self
            .world()
            .get::<ChunkData>(chunk)
            .expect("the room is loaded")
            .inner;
        for x in INSIDE {
            for z in INSIDE {
                for y in WALL {
                    let name = name_of(data.get_block(x as u8, y as i16, z as u8));
                    if name == "minecraft:air" {
                        continue;
                    }
                    out.items.add("blocks", name, 1);
                    if let Some((kind, units)) = worth(name) {
                        *out.blocks.entry(kind).or_default() += units;
                        let beside = |[dx, dy, dz]: [i32; 3]| {
                            let [x, z] = [x + dx, z + dz].map(u8::try_from);
                            match (x, z) {
                                (Ok(x @ 0..16), Ok(z @ 0..16)) => {
                                    name_of(data.get_block(x, (y + dy) as i16, z))
                                }
                                _ => "outside",
                            }
                        };
                        let sides = [
                            [0, -1, 0],
                            [0, 1, 0],
                            [0, 0, -1],
                            [0, 0, 1],
                            [-1, 0, 0],
                            [1, 0, 0],
                        ];
                        let sides = sides.map(beside).join(", ");
                        let state = data.get_block(x as u8, y as i16, z as u8);
                        out.standing.push((
                            kind,
                            format!("{name} ({state}) at {x} {y} {z}; below, above, north, south, west, east: {sides}"),
                        ));
                    }
                }
            }
        }
        for actor in data.block_entities() {
            let Some(Ok(compound)) = actor.bedrock_compound() else {
                panic!("the block actor at {:?} is unreadable", actor.position());
            };
            let [x, y, z] = actor.position();
            let place = format!("block {x} {y} {z}");
            out.items.add_nested(&place, &compound, 1);
            out.furnaces.extend(furnace(&compound));
        }
    }

    fn count_players(&mut self, items: &mut Census) {
        for seat in 0..self.seats.len() {
            let place = format!("player {}", self.seats[seat].name());
            if let Some(record) = self.seats[seat].record.clone() {
                let registry = self.world().resource::<ItemRegistryResource>().0.clone();
                for stored in record_stacks(record) {
                    let stack = stored.restore(&registry).expect("a saved item is readable");
                    items.add_stack(&place, &stack);
                }
            }
            let Some(player) = self.seats[seat].player else {
                continue;
            };
            let world = self.world();
            items.add_stacks(
                &place,
                world.get::<MainInventory>(player).unwrap().0.slots(),
            );
            items.add_stacks(
                &place,
                world.get::<ArmourInventory>(player).unwrap().slots(),
            );
            items.add_stack(&place, &world.get::<OffhandSlot>(player).unwrap().0);
            items.add_stacks(&place, world.get::<PlayerUi>(player).unwrap().0.slots());
            items.add_stacks(
                &place,
                world.get::<EnderChestInventory>(player).unwrap().0.slots(),
            );
        }
    }

    fn count_actors(&mut self, out: &mut Snapshot) {
        let world = self.world();
        let mut dropped = world.query::<&ItemEntityStack>();
        for stack in dropped.iter(world) {
            out.items.add_stack("ground", &stack.0);
        }
        let mut falling = world.query::<&FallingBlock>();
        for block in falling.iter(world) {
            out.items.add("air", name_of(block.state), 1);
        }
        let mut shot = world.query::<&ProjectileItem>();
        for item in shot.iter(world) {
            out.items.add_stack("air", &item.0);
        }
        let mut hung = world.query::<&Painting>();
        let hung = hung.iter(world).count() as i64;
        if hung > 0 {
            out.items.add("walls", "minecraft:painting", hung);
        }
        let mut leads = world.query::<&Leashed>();
        let holders: Vec<_> = leads.iter(world).map(|lead| lead.holder).collect();
        if !holders.is_empty() {
            out.items
                .add("on mobs", "minecraft:lead", holders.len() as i64);
        }
        let of_trader = |holder: &&Option<Entity>| {
            holder
                .and_then(|holder| world.get::<MobKind>(holder))
                .is_some_and(|kind| kind.0.actor_type == Some(ActorType::WanderingTrader))
        };
        out.traders_leads = holders.iter().filter(of_trader).count() as i64;
        let mut struck = world.query::<(Entity, &StruckBy)>();
        out.shot = struck
            .iter(world)
            .filter(|(_, by)| by.actor_type == Some(ActorType::Arrow))
            .map(|(actor, by)| (actor, by.tick))
            .collect();
        let mut mobs = world.query::<(EntityRef, &MobKind)>();
        for (mob, kind) in mobs.iter(world) {
            let identifier = &kind.0.identifier;
            let place = format!("on {identifier}");
            let alive = !mob.contains::<Dead>();
            if alive {
                *out.mobs.entry(identifier.to_string()).or_default() += 1;
            }
            if let Some(gear) = mob.get::<MobEquipment>() {
                let trader = kind.0.actor_type == Some(ActorType::WanderingTrader);
                for slot in GearSlot::ALL {
                    let stack = gear.get(slot);
                    // A trader's potion or milk comes from nowhere, and goes.
                    if trader && slot == GearSlot::Mainhand {
                        out.drinks += i64::from(alive && !stack.is_empty());
                    } else {
                        out.items.add_stack(&place, stack);
                    }
                }
            }
            if let Some(carried) = mob.get::<MobInventory>() {
                out.items.add_stacks(&place, carried.items());
                for stack in carried.items().filter(|_| !alive) {
                    if let Some((kind, units)) = worth(stack.item_id()) {
                        *out.doomed.entry(kind).or_default() += units * i64::from(stack.count);
                    }
                }
            }
            if let Some(BodyGear(stack)) = mob.get::<BodyGear>() {
                out.items.add_stack(&place, stack);
            }
            if let Some(PendingEquip(stack)) = mob.get::<PendingEquip>() {
                out.items.add_stack(&place, stack);
            }
            if mob.contains::<OwesTrade>() {
                out.owed += 1;
                out.items.add(&place, "minecraft:gold_ingot", 1);
            }
            // What a dead one wore was in its loot.
            if !alive {
                continue;
            }
            let shows = |flag| {
                let flags = mob.get::<ActorFlags>();
                flags.is_some_and(|flags| flags.get(flag).unwrap_or(false))
            };
            let mut carried = mob
                .get::<MobInventory>()
                .into_iter()
                .flat_map(MobInventory::items);
            // A mount that carries things has its saddle among them.
            if shows(actor_flags::SADDLED)
                && !carried.any(|stack| stack.item_id() == "minecraft:saddle")
            {
                out.items.add(&place, "minecraft:saddle", 1);
            }
            if shows(actor_flags::CHESTED) {
                out.items.add(&place, "minecraft:chest", 1);
            }
        }
    }
}

/// Every stack a player's record holds.
fn record_stacks(record: PlayerData) -> Vec<StoredItemStack> {
    let PlayerData {
        inventory,
        armour,
        offhand,
        cursor,
        ui,
        ender_chest,
        ..
    } = record;
    inventory
        .into_iter()
        .chain(armour)
        .chain([offhand, cursor])
        .chain(ui)
        .chain(ender_chest)
        .collect()
}
