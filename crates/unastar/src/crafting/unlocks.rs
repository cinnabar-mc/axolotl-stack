//! Recipes unlocked by the items a player gets, and crafting limited to
//! unlocked recipes.
//!
//! Measured on BDS 1.26.51. The nine unlock lists of the command capture
//! (`crates/bds-extractor/captures/1.26.51/operator-commands`) and the 47
//! steps of the `pick` and `pick-data` probes (`protocol/`), each with or
//! without an unlock, all follow from these rules:
//!
//! - an item that reaches the main inventory unlocks every recipe that lists
//!   it as an unlock ingredient, by name or by tag, and every recipe that
//!   produces it with the same data value (a red bed unlocks no other
//!   colour's recipes);
//! - ten occupied slots unlock the `PlayerHasManyItems` recipe (the chest);
//!   nine do not;
//! - armour and the off hand unlock nothing (iron leggings, iron boots and a
//!   shield brought no packet);
//! - a recipe without an unlock condition is never in a list, nor in the
//!   `/recipe` syntax: it cannot be unlocked;
//! - one `UnlockedRecipes` packet carries what is new, in the order of the
//!   `/recipe` syntax, the many-items recipe first. No capture has one list
//!   from two known items; ours keeps the same order across them;
//! - the `recipesUnlock` rule turns all of it off (the saved player record in
//!   `crates/unastar/tests/fixtures/bds_1_26_51_level_data.json`), but not
//!   `/recipe`.
//!
//! [`unlock_recipes`] finds changed inventories through change detection, so
//! every way into an inventory is covered and an unchanged one costs nothing.
//! It compares the slots with what it saw last and looks up only the stacks
//! that appeared or grew, in an index by item ([`RecipeUnlocks`]).

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::*;
use jolyne::valentine::{
    CerealizerNetworkItemInstanceDescriptorSerializedData as WireResult,
    CerealizerRecipeUnlockingRequirementSerializedData as WireUnlock,
    EnumsRecipeUnlockingRequirementUnlockingContext as UnlockContext, ItemStackRequestPacket,
    ItemStackRequestPacketDataRequestDataActionsItem as Action, McpePacket,
};

use super::CraftingCatalog;
use super::execution::{CompileError, Ingredient, compile_error, compile_ingredient};
use crate::command::exec::{UnlockedRecipes, newly_unlocked_packet, unlockable_recipes};
use crate::ecs::{NetworkSendSet, UnastarEcs};
use crate::entity::components::{MainInventory, PlayerSession};
use crate::item::ItemStack;
use crate::registry::ItemRegistry;
use crate::server::game::types::{CraftingCatalogResource, ItemRegistryResource};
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

/// The unlockable recipes, numbered in the order BDS lists them, and what
/// unlocks each. Built once from the advertised recipes.
#[derive(Resource, Debug)]
pub struct RecipeUnlocks {
    names: Vec<String>,
    numbers: HashMap<String, u32>,
    /// By item network id.
    by_item: HashMap<i32, Vec<Trigger>>,
    many_items: Vec<u32>,
    /// By recipe network id; a recipe has one per station.
    by_net_id: HashMap<u32, u32>,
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

impl RecipeUnlocks {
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
            by_net_id: HashMap::new(),
        };
        for recipe in &recipes {
            unlocks.add(recipe, items)?;
        }
        for triggers in unlocks.by_item.values_mut() {
            triggers.sort_unstable();
            triggers.dedup();
        }
        unlocks.many_items.sort_unstable();
        unlocks.many_items.dedup();
        Ok(unlocks)
    }

    fn add(&mut self, recipe: &Unlockable, items: &ItemRegistry) -> Result<(), CompileError> {
        let number = self.numbers[recipe.name];
        self.by_net_id.insert(recipe.net_id, number);
        if recipe.requirement.unlocking_context == UnlockContext::Playerhasmanyitems {
            self.many_items.push(number);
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

    /// The name of an advertised recipe that has to be unlocked.
    fn unlockable(&self, net_id: u32) -> Option<&str> {
        let number = *self.by_net_id.get(&net_id)?;
        Some(&self.names[number as usize])
    }
}

/// Item network id and data value.
type ItemKey = (i32, i16);

/// What a slot held at the last check.
#[derive(Debug, Clone, Copy, Default)]
struct SeenStack {
    item: Option<ItemKey>,
    count: u8,
}

impl SeenStack {
    fn new(stack: &ItemStack) -> Self {
        Self {
            item: stack
                .item()
                .filter(|_| !stack.is_empty())
                .map(|item| (item.network_id(), stack.damage)),
            count: stack.count,
        }
    }

    /// The item this slot got since `before`: a new stack, or more of the
    /// same.
    fn arrived_since(self, before: Self) -> Option<ItemKey> {
        self.item
            .filter(|_| self.item != before.item || self.count > before.count)
    }
}

/// What [`unlock_recipes`] last saw of a player. A player without one has
/// not been checked since it joined: everything it holds counts as arriving.
#[derive(Component, Debug, Default)]
pub struct RecipeWatch {
    slots: Vec<SeenStack>,
    /// The player's book, one flag per unlockable recipe.
    unlocked: Vec<bool>,
}

/// What the checks have read so far. It stands still while no inventory
/// changes.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct UnlockWork {
    pub players: u64,
    pub slots: u64,
    pub triggers: u64,
}

type WatchedPlayer = (
    Entity,
    &'static MainInventory,
    &'static PlayerSession,
    Option<&'static mut UnlockedRecipes>,
    Option<&'static mut RecipeWatch>,
);

/// The join lists the book after the spawn status; nothing is new before it.
type NeedsCheck = (
    Without<AwaitingSpawnStatus>,
    Or<(
        Changed<MainInventory>,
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
    for (entity, main, session, mut book, mut known) in &mut players {
        work.players += 1;
        let mut first = RecipeWatch::default();
        let is_first = known.is_none();
        let RecipeWatch { slots, unlocked } = known.as_deref_mut().unwrap_or(&mut first);
        match &book {
            Some(book) if is_first || book.is_changed() => *unlocked = unlocks.flags(book),
            None if is_first => *unlocked = unlocks.flags(&UnlockedRecipes::default()),
            _ => {}
        }

        let stacks = main.0.slots();
        slots.resize(stacks.len(), SeenStack::default());
        let mut arrived = Vec::new();
        for (seen, stack) in slots.iter_mut().zip(stacks) {
            work.slots += 1;
            let now = SeenStack::new(stack);
            arrived.extend(now.arrived_since(*seen));
            *seen = now;
        }
        arrived.sort_unstable();
        arrived.dedup();

        let mut new = Vec::new();
        if !arrived.is_empty() && rules.get(GameRule::RecipesUnlock) {
            let mut unlock = |recipe: u32| {
                let had = std::mem::replace(&mut unlocked[recipe as usize], true);
                (!had).then_some(recipe)
            };
            let occupied = stacks.iter().filter(|stack| !stack.is_empty()).count();
            if occupied >= MANY_ITEMS {
                new.extend(unlocks.many_items.iter().copied().filter_map(&mut unlock));
            }
            let mut from_items = Vec::new();
            for item in arrived {
                let triggers = unlocks.triggers(item);
                work.triggers += triggers.len() as u64;
                from_items.extend(
                    triggers
                        .iter()
                        .filter(|trigger| trigger.aux.is_none_or(|aux| aux == item.1))
                        .filter_map(|trigger| unlock(trigger.recipe)),
                );
            }
            from_items.sort_unstable();
            new.extend(from_items);
        }
        if is_first {
            commands.entity(entity).insert(first);
        }
        if new.is_empty() {
            continue;
        }
        let names: Vec<String> = new
            .into_iter()
            .map(|recipe| unlocks.names[recipe as usize].clone())
            .collect();
        session.send(McpePacket::from(newly_unlocked_packet(names.clone())));
        match &mut book {
            Some(book) => book.0.extend(names),
            None => {
                let mut book = UnlockedRecipes::default();
                book.0.extend(names);
                commands.entity(entity).insert(book);
            }
        }
    }
}

/// The recipes (network ids) `request` crafts that `player` has to unlock
/// first: none unless the `doLimitedCrafting` rule is on. A recipe that
/// cannot be unlocked is never one of them.
pub fn locked_crafts(world: &World, player: Entity, request: &ItemStackRequestPacket) -> Vec<u32> {
    if !world
        .get_resource::<GameRules>()
        .is_some_and(|rules| rules.get(GameRule::DoLimitedCrafting))
    {
        return Vec::new();
    }
    let unlocks = world.resource::<RecipeUnlocks>();
    let book = world
        .get::<UnlockedRecipes>(player)
        .cloned()
        .unwrap_or_default();
    request
        .requests
        .iter()
        .flat_map(|request| &request.actions)
        .filter_map(|action| match action {
            Action::CraftRecipeActionData(craft) => Some(craft.recipe_net_id.raw_id),
            _ => None,
        })
        .filter(|net_id| {
            unlocks
                .unlockable(*net_id)
                .is_some_and(|name| !book.0.iter().any(|unlocked| unlocked == name))
        })
        .collect()
}

/// Adds the index and the system, once the recipes and items are resources.
pub fn register(ecs: &mut UnastarEcs) {
    let world = ecs.world_mut();
    let unlocks = RecipeUnlocks::new(
        &world.resource::<CraftingCatalogResource>().0,
        &world.resource::<ItemRegistryResource>().0,
        unlockable_recipes(unastar_data::commands::vanilla()),
    )
    .expect("vanilla unlock conditions compile");
    world.insert_resource(unlocks);
    world.init_resource::<UnlockWork>();
    // BDS lists new recipes after the tick's actor data.
    ecs.schedule_mut().add_systems(
        unlock_recipes
            .in_set(NetworkSendSet)
            .after(crate::entity::player_life::actor_data::sync_players),
    );
}

#[cfg(test)]
mod tests;
