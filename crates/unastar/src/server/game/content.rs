//! What a server compiles from data when it starts: its registries, the
//! tables looked up from them and the join packets that advertise them.
//!
//! None of it changes afterwards, and without behaviour packs it is the same
//! for every server, so those servers hold one value compiled once in the
//! process ([`Content::of`]). A server with packs compiles its own, in the same
//! way, and no other server sees it. Everything here is therefore a handle
//! ([`Arc`]) that nothing can write through, or a small copy.

use std::sync::{Arc, LazyLock};

use bevy_ecs::prelude::World;
use jolyne::WorldTemplate;
use jolyne::valentine::{
    AvailableActorIdentifiersPacket, BiomeDefinitionListPacket, CreativeContentPacket,
    ItemRegistryPacket, ServerBlockProperty, VoxelShapesPacket,
};
use tracing::info;
use unastar_data::recipes::RecipeRegistry;

use super::hunger::ExhaustionValues;
use super::inventory::actor_pick::ActorPickItems;
use super::inventory::stations::StationRules;
use super::{GameServer, books, check_station_rules, join_data, liquids, redstone, types};
use crate::command::CommandRegistry;
use crate::crafting::CraftingCatalog;
use crate::crafting::execution::CraftingExecutor;
use crate::crafting::unlocks::{self, RecipeUnlocks};
use crate::entity::definition::properties::ActorPropertyRegistry;
use crate::entity::mob::MobRegistry;
use crate::entity::mob::ai::PathBlockTable;
use crate::entity::player_life::PlayerRules;
use crate::entity::player_life::authority::MotionTable;
use crate::entity::spawning::{self, NaturalSpawnRules};
use crate::registry::addons::Addons;
use crate::registry::block::BlockNetworkIds;
use crate::registry::cameras::Cameras;
use crate::registry::entity::{
    ActorDefinitionRegistry, ActorDefinitionRegistryBuilder, EntityRegistryResource,
};
use crate::registry::tables::Tables;
use crate::registry::{BiomeRegistry, BlockRegistry, EntityRegistry, ItemRegistry};

/// What [`validate_base`] compiled. A server without behaviour packs has exactly the same, so
/// the first one takes it over.
pub(super) struct Checked {
    items: Arc<ItemRegistry>,
    recipes: RecipeRegistry,
    catalog: CraftingCatalog,
    executor: CraftingExecutor,
    unlocks: RecipeUnlocks,
}

/// Report bad cross-references before the shared registries are frozen.
pub(super) fn validate_base(
    base: &unastar_data::runtime::Data,
    recipes: Vec<unastar_data::recipes::PackRecipe>,
    trims: &jolyne::valentine::TrimDataPacket,
) -> Result<Checked, String> {
    let mut items = ItemRegistry::new();
    items
        .load_base(base.items()?)
        .map_err(|e| format!("items: {e}"))?;
    StationRules::with_trims(&items, trims).map_err(|e| e.to_string())?;
    let items = Arc::new(items);
    let rows: Vec<_> = items.iter().map(|item| item.data().clone()).collect();
    let recipes =
        RecipeRegistry::with_items(recipes, &rows).map_err(|e| format!("recipes: {e}"))?;
    let catalog = CraftingCatalog::new(&recipes, &items, BlockRegistry::vanilla())
        .map_err(|e| format!("recipes: {e:#}"))?;
    let executor =
        CraftingExecutor::new(&catalog, &items).map_err(|e| format!("recipes: {e:#}"))?;
    let unlocks = unlocks::compile(&catalog, &items).map_err(|e| format!("recipes: {e}"))?;
    let mut builder = ActorDefinitionRegistryBuilder::default();
    for definition in base.actors() {
        builder.register(definition.clone());
    }
    let definitions = builder.freeze();
    ActorPropertyRegistry::compile(&definitions).map_err(|e| format!("entities: {e}"))?;
    MobRegistry::compile_kinds(&definitions, &items).map_err(|e| format!("entities: {e}"))?;
    if let Some(player) = definitions.get("minecraft:player") {
        PlayerRules::compile(player).map_err(|e| format!("player.json: {e}"))?;
        ExhaustionValues::of(player).map_err(|e| format!("player.json: {e}"))?;
    }
    Ok(Checked {
        items,
        recipes,
        catalog,
        executor,
        unlocks,
    })
}

#[derive(Clone)]
pub(super) struct Content {
    tables: Tables,
    definitions: ActorDefinitionRegistry,
    actor_properties: ActorPropertyRegistry,
    mobs: MobRegistry,
    entities: Arc<EntityRegistry>,
    items: Arc<ItemRegistry>,
    blocks: Arc<BlockRegistry>,
    commands: CommandRegistry,
    cameras: Cameras,
    recipes: Arc<RecipeRegistry>,
    catalog: CraftingCatalog,
    executor: Arc<CraftingExecutor>,
    unlocks: RecipeUnlocks,
    player: PlayerRules,
    exhaustion: ExhaustionValues,
    books: books::BookItems,
    stations: StationRules,
    actor_picks: ActorPickItems,
    path_blocks: PathBlockTable,
    motion: MotionTable,
    liquids: liquids::LiquidStates,
    circuits: redstone::CircuitTable,
    /// Compiled, and a copy per server: tests narrow them.
    spawn_rules: NaturalSpawnRules,
    packets: Packets,
}

/// The parts of the join sequence that follow from the registries.
#[derive(Clone)]
struct Packets {
    items: Arc<ItemRegistryPacket>,
    biomes: Arc<BiomeDefinitionListPacket>,
    entities: Arc<AvailableActorIdentifiersPacket>,
    creative: Arc<CreativeContentPacket>,
    block_properties: Arc<[ServerBlockProperty]>,
    voxel_shapes: Arc<VoxelShapesPacket>,
}

/// The vanilla content for each numbering of blocks, which the creative
/// inventory is written in.
static HASHED: LazyLock<Content> =
    LazyLock::new(|| Content::compile(&mut Addons::default(), BlockNetworkIds::Hashed));
static SEQUENTIAL: LazyLock<Content> =
    LazyLock::new(|| Content::compile(&mut Addons::default(), BlockNetworkIds::Sequential));

impl Content {
    /// The vanilla data with `addons` laid over them.
    pub fn of(addons: &mut Addons, ids: BlockNetworkIds) -> Self {
        if !addons.is_vanilla() {
            return Self::compile(addons, ids);
        }
        match ids {
            BlockNetworkIds::Hashed => HASHED.clone(),
            BlockNetworkIds::Sequential => SEQUENTIAL.clone(),
        }
    }

    fn compile(addons: &mut Addons, ids: BlockNetworkIds) -> Self {
        // Taken in any case: with packs they are of no further use.
        let checked = join_data::take_checked().filter(|_| addons.is_vanilla());
        let tables = addons.tables();
        let blocks = addons.blocks(ids, tables);
        let new_blocks: Vec<String> = blocks
            .iter()
            .filter(|block| unastar_data::blocks::get(&block.string_id).is_none())
            .map(|block| block.string_id.clone())
            .collect();
        let items = match &checked {
            Some(checked) => {
                let items = Arc::clone(&checked.items);
                info!(item_registry_rows = items.len(), "Loaded item definitions");
                items
            }
            None => {
                let mut items = addons.items(check_station_rules);
                items.set_added_blocks(blocks.added_network_numbers().collect());
                Arc::new(items)
            }
        };
        let (definitions, actor_properties, mobs) = addons.mobs(&items, tables);
        let player = addons.player();
        let mut entities = EntityRegistry::new();
        entities.load_vanilla(&definitions);
        let new_entities = Addons::list_actors(&mut entities, &definitions);
        let new_items: Vec<String> = items
            .iter()
            .filter(|item| item.is_new())
            .map(|item| item.identifier().to_owned())
            .collect();
        let cameras = addons.cameras();
        let commands = CommandRegistry::with_names(
            &new_items,
            &new_entities,
            &new_blocks,
            &cameras.new_presets(),
        );
        let mut biomes = BiomeRegistry::new();
        biomes.load_vanilla();
        let (recipes, catalog, executor, unlocks) = match checked {
            Some(checked) => (
                checked.recipes,
                checked.catalog,
                checked.executor,
                checked.unlocks,
            ),
            None => {
                let (recipes, catalog, executor) = addons.recipes(&items, &blocks, |catalog| {
                    unlocks::compile(catalog, &items)
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                });
                let unlocks = unlocks::compile(&catalog, &items)
                    .expect("vanilla unlock conditions compile, and checked ones of packs");
                (recipes, catalog, executor, unlocks)
            }
        };
        let mut creative = GameServer::build_creative_content(&items, &blocks, ids);
        addons.show(&mut creative, &items, &blocks, ids);
        let spawn_rules = spawning::compile(&addons.spawn_rules(), &mobs, &blocks);
        addons.check_spawn_rules(&spawn_rules);
        Self {
            unlocks,
            player: player
                .as_deref()
                .map(PlayerRules::compile)
                .transpose()
                .expect("validated player rules")
                .unwrap_or_else(PlayerRules::minimal),
            exhaustion: player
                .as_deref()
                .map(ExhaustionValues::of)
                .transpose()
                .expect("validated player exhaustion")
                .unwrap_or_default(),
            books: books::BookItems::resolve(&items)
                .expect("vanilla book and quill and written book"),
            stations: StationRules::compile(&items)
                .expect("vanilla repair rules and armour trims name registered items"),
            actor_picks: ActorPickItems::resolve(unastar_data::actor_picks::vanilla(), &items)
                .expect("measured actor pick items are registered"),
            path_blocks: PathBlockTable::new(&blocks),
            motion: MotionTable::new(&blocks),
            liquids: liquids::LiquidStates::resolve(&blocks)
                .expect("the vanilla registry has every block the liquids write"),
            circuits: redstone::CircuitTable(Arc::new(
                redstone::kinds::Table::build(&blocks)
                    .expect("the vanilla registry has every block a circuit writes"),
            )),
            spawn_rules,
            packets: Packets {
                items: Arc::new(items.to_packet()),
                biomes: Arc::new(biomes.to_packet()),
                entities: Arc::new(entities.to_available_entity_identifiers_packet()),
                creative: Arc::new(creative),
                block_properties: blocks.to_block_properties().into(),
                voxel_shapes: Arc::new(join_data::voxel_shapes()),
            },
            tables,
            definitions,
            actor_properties,
            mobs,
            entities: Arc::new(entities),
            items,
            blocks,
            commands,
            cameras,
            recipes: Arc::new(recipes),
            catalog,
            executor: Arc::new(executor),
        }
    }

    /// Fills in what players are told of the content when they join.
    pub fn advertise(&self, template: &mut WorldTemplate) {
        let packets = &self.packets;
        template.item_registry = Arc::clone(&packets.items);
        template.biome_definitions = Arc::clone(&packets.biomes);
        template.available_entities = Arc::clone(&packets.entities);
        template.creative_content = Arc::clone(&packets.creative);
        template.voxel_shapes = Arc::clone(&packets.voxel_shapes);
        template.start_game_template.block_properties = packets.block_properties.to_vec();
    }

    /// Puts the registries and tables into the world, as resources of the
    /// server and not of one dimension.
    pub fn install(self, world: &mut World) {
        world.insert_resource(self.tables);
        world.insert_resource(self.definitions);
        world.insert_resource(self.actor_properties);
        world.insert_resource(self.mobs);
        world.insert_resource(EntityRegistryResource(self.entities));
        world.insert_resource(self.commands);
        world.insert_resource(self.cameras);
        world.insert_resource(types::RecipeRegistryResource(self.recipes));
        world.insert_resource(types::CraftingCatalogResource(self.catalog));
        world.insert_resource(types::CraftingExecutorResource(self.executor));
        world.insert_resource(self.player);
        world.insert_resource(self.exhaustion);
        world.insert_resource(self.books);
        world.insert_resource(self.stations);
        world.insert_resource(self.actor_picks);
        world.insert_resource(types::ItemRegistryResource(self.items));
        world.insert_resource(self.path_blocks);
        world.insert_resource(self.motion);
        world.insert_resource(self.liquids);
        world.insert_resource(self.circuits);
        world.insert_resource(types::BlockRegistryResource(self.blocks));
        spawning::install(world, self.spawn_rules);
        unlocks::install(world, self.unlocks);
        crate::entity::player_life::sleep::install(world).expect("vanilla beds and monster family");
    }
}

#[cfg(test)]
mod tests;
