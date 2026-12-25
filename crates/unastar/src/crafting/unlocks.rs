//! Recipes unlocked by the items a player gets.
//!
//! Measured on BDS 1.26.51. The nine unlock lists of the command capture
//! (`crates/bds-extractor/captures/1.26.51/operator-commands`), the 47
//! steps of the `pick` and `pick-data` probes (`protocol/`), each with or
//! without an unlock, and the 83 rows of
//! `testdata/bds-1.26.51-recipe-unlocks.json` all follow from these rules:
//!
//! - an item that reaches the main inventory unlocks every recipe that lists
//!   it as an unlock ingredient, by name or by tag, and every recipe that
//!   produces it with the same data value (a red bed unlocks no other
//!   colour's recipes);
//! - ten occupied slots unlock the `PlayerHasManyItems` recipe (the chest);
//!   nine do not;
//! - being in water unlocks the `PlayerInWater` recipes (the ten boats and the
//!   raft; their data names no other condition) in a list of their own, one
//!   tick after the player got in, and again at once when they are taken
//!   ([`unlock_in_water`]);
//! - armour and the off hand unlock nothing (iron leggings, iron boots and a
//!   shield brought no packet);
//! - a recipe without an unlock condition is never in a list, nor in the
//!   `/recipe` syntax: it cannot be unlocked;
//! - one `UnlockedRecipes` packet carries what the items of a tick unlock, in
//!   the order of the `/recipe` syntax, the many-items recipe first; a recipe
//!   that two of the items unlock is in it twice (coal and sticks: the torch);
//! - the `doLimitedCrafting` rule turns all of it off, in every game mode, but
//!   not `/recipe`; `recipesUnlock` changes nothing. What came while it was on
//!   unlocks nothing later;
//! - nothing keeps a player from crafting a recipe it has not unlocked, in the
//!   2 x 2 grid at least: BDS accepts it under every pair of the two rules and
//!   leaves `doLimitedCrafting` to the client.
//!
//! [`unlock_recipes`] finds changed inventories through change detection, so
//! every way into an inventory is covered and an unchanged one costs nothing.
//! It compares how many of each item the player has with what it saw last and
//! looks up only the items there are more of, in an index by item
//! ([`RecipeUnlocks`]). An item that only moves, over the cursor, the crafting
//! grid, the armour or the off hand too, is no new item ([`RecipeWatch`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Deref;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use jolyne::valentine::{
    CerealizerNetworkItemInstanceDescriptorSerializedData as WireResult,
    CerealizerRecipeUnlockingRequirementSerializedData as WireUnlock,
    EnumsRecipeUnlockingRequirementUnlockingContext as UnlockContext, McpePacket,
};

use super::CraftingCatalog;
use super::execution::{CompileError, Ingredient, compile_error, compile_ingredient};
use crate::command::exec::{UnlockedRecipes, newly_unlocked_packet, unlockable_recipes};
use crate::ecs::{NetworkSendSet, UnastarEcs};
use crate::entity::components::{
    ArmourInventory, MainInventory, OffhandSlot, PlayerSession, PlayerUi,
};
use crate::entity::player_life::motion::InWater;
use crate::item::ItemStack;
use crate::registry::ItemRegistry;
use crate::world::ecs::AwaitingSpawnStatus;
use crate::world::rules::{GameRule, GameRules};

/// Occupied main inventory slots that count as many items. Measured: the
/// `pick` probe filled nine slots without an unlock; the tenth brought one.
const MANY_ITEMS: usize = 10;

/// A recipe an item unlocks: with this data value, or with any.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Trigger {
    recipe: u32,
    aux: Option<i16>,
}

/// A handle on the server's [`UnlockIndex`].
#[derive(Resource, Debug, Clone)]
pub struct RecipeUnlocks(Arc<UnlockIndex>);

impl Deref for RecipeUnlocks {
    type Target = UnlockIndex;

    fn deref(&self) -> &UnlockIndex {
        &self.0
    }
}

/// The unlockable recipes, numbered in the order BDS lists them, and what
/// unlocks each. Built once from the advertised recipes.
#[derive(Debug)]
pub struct UnlockIndex {
    names: Vec<String>,
    numbers: HashMap<String, u32>,
    /// By item network id.
    by_item: HashMap<i32, Vec<Trigger>>,
    many_items: Vec<u32>,
    in_water: Vec<u32>,
}

/// An advertised recipe that has an unlock condition.
struct Unlockable<'a> {
    name: &'a str,
    net_id: u32,
    results: &'a [WireResult],
    requirement: &'a WireUnlock,
}

impl<'a> Unlockable<'a> {
    fn new(
        name: &'a str,
        net_id: u32,
        results: &'a [WireResult],
        requirement: Option<&'a WireUnlock>,
    ) -> Option<Self> {
        let requirement = requirement?;
        let conditional = requirement.unlocking_context != UnlockContext::None
            || requirement
                .unlocking_ingredients
                .as_ref()
                .is_some_and(|ingredients| !ingredients.is_empty());
        conditional.then_some(Self {
            name,
            net_id,
            results,
            requirement,
        })
    }
}

impl UnlockIndex {
    /// `order` is the `/recipe` syntax; recipes it lacks (none in vanilla)
    /// come after it.
    pub fn new<'a>(
        catalog: &CraftingCatalog,
        items: &ItemRegistry,
        order: impl IntoIterator<Item = &'a str>,
    ) -> Result<Self, CompileError> {
        let packet = catalog.packet();
        let shaped = packet.shaped_recipes.iter().filter_map(|recipe| {
            Unlockable::new(
                &recipe.recipe_id,
                recipe.net_id.raw_id,
                &recipe.results,
                recipe.unlocking_requirement.as_ref(),
            )
        });
        let shapeless = packet
            .shapeless_recipes
            .iter()
            .chain(&packet.user_data_shapeless_recipes)
            .filter_map(|recipe| {
                Unlockable::new(
                    &recipe.recipe_id,
                    recipe.net_id.raw_id,
                    &recipe.results,
                    recipe.unlocking_requirement.as_ref(),
                )
            });
        let recipes: Vec<Unlockable> = shaped.chain(shapeless).collect();

        let mut positions = HashMap::new();
        for (position, name) in order.into_iter().enumerate() {
            positions.entry(name).or_insert(position);
        }
        let mut listed = HashSet::new();
        let mut names: Vec<&str> = recipes
            .iter()
            .map(|recipe| recipe.name)
            .filter(|name| listed.insert(*name))
            .collect();
        names.sort_by_key(|name| positions.get(name).copied().unwrap_or(usize::MAX));

        let mut unlocks = Self {
            numbers: (0..)
                .zip(&names)
                .map(|(number, name)| ((*name).to_owned(), number))
                .collect(),
            names: names.into_iter().map(str::to_owned).collect(),
            by_item: HashMap::new(),
            many_items: Vec::new(),
            in_water: Vec::new(),
        };
        for recipe in &recipes {
            unlocks.add(recipe, items)?;
        }
        for triggers in unlocks.by_item.values_mut() {
            triggers.sort_unstable();
            triggers.dedup();
        }
        for by_context in [&mut unlocks.many_items, &mut unlocks.in_water] {
            by_context.sort_unstable();
            by_context.dedup();
        }
        Ok(unlocks)
    }

    fn add(&mut self, recipe: &Unlockable, items: &ItemRegistry) -> Result<(), CompileError> {
        let number = self.numbers[recipe.name];
        match recipe.requirement.unlocking_context {
            UnlockContext::Playerhasmanyitems => self.many_items.push(number),
            UnlockContext::Playerinwater => self.in_water.push(number),
            _ => {}
        }
        for ingredient in recipe.requirement.unlocking_ingredients.iter().flatten() {
            if let Ingredient::Items { network_ids, aux } =
                compile_ingredient(recipe.net_id, ingredient, items)?
            {
                for id in network_ids {
                    self.trigger(id, aux, number);
                }
            }
        }
        for result in recipe.results {
            // The packet carries the signed data value's bits as u32.
            let aux = i16::try_from(result.auxvalue as i32).map_err(|_| {
                compile_error(recipe.net_id, "advertised output aux does not fit i16")
            })?;
            self.trigger(result.id, Some(aux), number);
        }
        Ok(())
    }

    fn trigger(&mut self, item: i32, aux: Option<i16>, recipe: u32) {
        self.by_item
            .entry(item)
            .or_default()
            .push(Trigger { recipe, aux });
    }

    fn triggers(&self, (item, _): ItemKey) -> &[Trigger] {
        self.by_item.get(&item).map_or(&[], Vec::as_slice)
    }

    /// One flag per recipe: whether `book` has it.
    fn flags(&self, book: &UnlockedRecipes) -> Vec<bool> {
        let mut flags = vec![false; self.names.len()];
        for number in book.0.iter().filter_map(|name| self.numbers.get(name)) {
            flags[*number as usize] = true;
        }
        flags
    }

    /// Those of `recipes` that `unlocked` lacks, now flagged there, by name. One
    /// that is among them twice is so in the answer.
    fn unlock(&self, unlocked: &mut [bool], recipes: &[u32]) -> Vec<String> {
        let mut new = recipes.to_vec();
        new.retain(|&recipe| !unlocked[recipe as usize]);
        for &recipe in &new {
            unlocked[recipe as usize] = true;
        }
        new.into_iter()
            .map(|recipe| self.names[recipe as usize].clone())
            .collect()
    }
}

/// Item network id and data value.
type ItemKey = (i32, i16);

fn item_key(stack: &ItemStack) -> Option<ItemKey> {
    stack
        .item()
        .filter(|_| !stack.is_empty())
        .map(|item| (item.network_id(), stack.damage))
}

/// How many of one item a player has.
#[derive(Debug, Clone, Copy, Default)]
struct Held {
    /// In the main inventory.
    main: u32,
    /// There, on the cursor, in the crafting grid, worn and in the off hand.
    anywhere: u32,
}

/// What [`unlock_recipes`] last saw of a player. A player without one has
/// not been checked since it joined: everything it holds counts as arriving.
#[derive(Component, Debug, Default)]
pub struct RecipeWatch {
    /// How many of each item have arrived in the main inventory and not left
    /// the player since.
    arrived: BTreeMap<ItemKey, u32>,
    /// The occupied main inventory slots.
    occupied: usize,
    /// Whether the last tick left the player in water.
    in_water: bool,
    /// The player's book, one flag per unlockable recipe.
    unlocked: Vec<bool>,
}

impl RecipeWatch {
    /// The items that arrived since the last check: those the main inventory
    /// has more of than had arrived before and are still with the player.
    fn arrivals(&mut self, held: &BTreeMap<ItemKey, Held>) -> Vec<ItemKey> {
        let mut new = Vec::new();
        let mut arrived = BTreeMap::new();
        for (&item, held) in held {
            let before = self.arrived.get(&item).copied().unwrap_or(0);
            let before = before.min(held.anywhere);
            if held.main > before {
                new.push(item);
            }
            arrived.insert(item, before.max(held.main));
        }
        self.arrived = arrived;
        new
    }
}

/// What the checks have read so far. It stands still while no inventory
/// changes.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct UnlockWork {
    pub players: u64,
    pub slots: u64,
    pub triggers: u64,
}

/// Everything a player has on it.
type Inventories = (
    &'static MainInventory,
    &'static PlayerUi,
    &'static ArmourInventory,
    &'static OffhandSlot,
);

type WatchedPlayer = (
    Entity,
    Inventories,
    &'static PlayerSession,
    Option<&'static mut UnlockedRecipes>,
    Option<&'static mut RecipeWatch>,
);

/// The join lists the book after the spawn status; nothing is new before it.
type NeedsCheck = (
    Without<AwaitingSpawnStatus>,
    Or<(
        Changed<MainInventory>,
        Changed<PlayerUi>,
        Changed<ArmourInventory>,
        Changed<OffhandSlot>,
        Changed<UnlockedRecipes>,
        Without<RecipeWatch>,
    )>,
);

/// System (`NetworkSendSet`): unlocks what this tick's new items unlock.
pub fn unlock_recipes(
    mut commands: Commands,
    unlocks: Res<RecipeUnlocks>,
    rules: Res<GameRules>,
    mut work: ResMut<UnlockWork>,
    mut players: Query<WatchedPlayer, NeedsCheck>,
) {
    for (entity, inventories, session, book, mut known) in &mut players {
        work.players += 1;
        let mut first = RecipeWatch::default();
        let is_first = known.is_none();
        let watch = known.as_deref_mut().unwrap_or(&mut first);
        match &book {
            Some(book) if is_first || book.is_changed() => watch.unlocked = unlocks.flags(book),
            None if is_first => watch.unlocked = unlocks.flags(&UnlockedRecipes::default()),
            _ => {}
        }

        let (main, ui, armour, offhand) = inventories;
        let elsewhere =
            ui.0.slots()
                .iter()
                .chain(armour.slots())
                .chain([&offhand.0]);
        let mut held: BTreeMap<ItemKey, Held> = BTreeMap::new();
        let mut occupied = 0;
        for stack in main.0.slots() {
            work.slots += 1;
            if let Some(item) = item_key(stack) {
                occupied += 1;
                let held = held.entry(item).or_default();
                held.main += u32::from(stack.count);
                held.anywhere += u32::from(stack.count);
            }
        }
        for stack in elsewhere {
            work.slots += 1;
            if let Some(item) = item_key(stack) {
                held.entry(item).or_default().anywhere += u32::from(stack.count);
            }
        }
        let arrived = watch.arrivals(&held);
        let had_many = std::mem::replace(&mut watch.occupied, occupied) >= MANY_ITEMS;
        let many = occupied >= MANY_ITEMS && (!had_many || !arrived.is_empty());

        let mut new = Vec::new();
        if !rules.get(GameRule::DoLimitedCrafting) {
            if many {
                new.extend(unlocks.unlock(&mut watch.unlocked, &unlocks.many_items));
            }
            let mut from_items = Vec::new();
            for item in arrived {
                let triggers = unlocks.triggers(item);
                work.triggers += triggers.len() as u64;
                from_items.extend(
                    triggers
                        .iter()
                        .filter(|trigger| trigger.aux.is_none_or(|aux| aux == item.1))
                        .map(|trigger| trigger.recipe),
                );
            }
            from_items.sort_unstable();
            new.extend(unlocks.unlock(&mut watch.unlocked, &from_items));
        }
        if is_first {
            commands.entity(entity).insert(first);
        }
        learn(&mut commands, entity, session, book, new);
    }
}

/// Send `player` its `new` recipes, if there are any, and add them to its book.
fn learn(
    commands: &mut Commands,
    player: Entity,
    session: &PlayerSession,
    book: Option<Mut<'_, UnlockedRecipes>>,
    mut new: Vec<String>,
) {
    if new.is_empty() {
        return;
    }
    session.send(McpePacket::from(newly_unlocked_packet(new.clone())));
    // The packet's repetitions are side by side; the book has none.
    new.dedup();
    match book {
        Some(mut book) => book.0.extend(new),
        None => {
            let mut book = UnlockedRecipes::default();
            book.0.extend(new);
            commands.entity(player).insert(book);
        }
    }
}

type Wader = (
    Entity,
    &'static InWater,
    &'static PlayerSession,
    Option<&'static mut UnlockedRecipes>,
    &'static mut RecipeWatch,
);

/// System (after [`unlock_recipes`]): a player the last tick left in water
/// has what water unlocks, in a list after the one its items brought. BDS
/// 1.26.51 sends it one tick after the player got in, and in the same tick
/// when the recipes are taken from a player in water or `doLimitedCrafting`
/// goes off there.
pub fn unlock_in_water(
    mut commands: Commands,
    unlocks: Res<RecipeUnlocks>,
    rules: Res<GameRules>,
    mut players: Query<Wader, Without<AwaitingSpawnStatus>>,
) {
    for (entity, in_water, session, book, mut watch) in &mut players {
        let was_in_water = std::mem::replace(&mut watch.in_water, in_water.0);
        if was_in_water && !rules.get(GameRule::DoLimitedCrafting) {
            let new = unlocks.unlock(&mut watch.unlocked, &unlocks.in_water);
            learn(&mut commands, entity, session, book, new);
        }
    }
}

/// What unlocks the recipes of `catalog`; also the check of a pack's recipes
/// before a server has them.
pub(crate) fn compile(
    catalog: &CraftingCatalog,
    items: &ItemRegistry,
) -> Result<RecipeUnlocks, CompileError> {
    let index = UnlockIndex::new(
        catalog,
        items,
        unlockable_recipes(unastar_data::commands::vanilla()),
    )?;
    Ok(RecipeUnlocks(Arc::new(index)))
}

/// Adds the index and what the system counts.
pub fn install(world: &mut World, unlocks: RecipeUnlocks) {
    world.insert_resource(unlocks);
    world.init_resource::<UnlockWork>();
}

/// Adds what unlocks recipes to a dimension's schedule.
pub fn register(ecs: &mut UnastarEcs) {
    // BDS lists new recipes after the tick's actor data.
    ecs.schedule_mut().add_systems(
        (unlock_recipes, unlock_in_water)
            .chain()
            .in_set(NetworkSendSet)
            .after(crate::entity::player_life::actor_data::sync_players),
    );
}

#[cfg(test)]
mod tests;
