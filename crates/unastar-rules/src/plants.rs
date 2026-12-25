//! Which plants share their ground. Used by the server's block updates and by
//! the Bedrock world generator, so both let a plant stand on the same soil.

/// The plant whose measured soils the plant `id` uses (a key of
/// `crates/unastar-data/data/measured/block_updates/plant_soils.json`): itself, or
/// the member of its family the BDS sweep measured. `None` for any other block.
pub fn soil_plant(id: &str) -> Option<&'static str> {
    let name = id.strip_prefix("minecraft:")?;
    Some(match name {
        "dandelion" | "golden_dandelion" | "poppy" | "blue_orchid" | "allium" | "azure_bluet"
        | "red_tulip" | "orange_tulip" | "white_tulip" | "pink_tulip" | "oxeye_daisy"
        | "cornflower" | "lily_of_the_valley" | "sunflower" | "lilac" | "rose_bush" | "peony"
        | "pitcher_plant" => "minecraft:dandelion",
        "torchflower" => "minecraft:torchflower",
        "open_eyeblossom" | "closed_eyeblossom" => "minecraft:closed_eyeblossom",
        "short_grass" | "fern" | "tall_grass" | "large_fern" => "minecraft:short_grass",
        "deadbush" => "minecraft:deadbush",
        "short_dry_grass" | "tall_dry_grass" => "minecraft:short_dry_grass",
        "bush" => "minecraft:bush",
        "firefly_bush" => "minecraft:firefly_bush",
        "azalea" | "flowering_azalea" => "minecraft:azalea",
        "crimson_fungus" | "warped_fungus" => "minecraft:crimson_fungus",
        "crimson_roots" | "warped_roots" => "minecraft:crimson_roots",
        "nether_sprouts" => "minecraft:nether_sprouts",
        "sweet_berry_bush" => "minecraft:sweet_berry_bush",
        "wheat" | "carrots" | "potatoes" | "beetroot" | "torchflower_crop" => "minecraft:wheat",
        "melon_stem" | "pumpkin_stem" => "minecraft:melon_stem",
        "nether_wart" => "minecraft:nether_wart",
        "cactus" => "minecraft:cactus",
        "bamboo" | "bamboo_sapling" => "minecraft:bamboo",
        "pink_petals" | "wildflowers" => "minecraft:pink_petals",
        "mangrove_propagule" => "minecraft:mangrove_propagule",
        "waterlily" => "minecraft:waterlily",
        "wither_rose" => "minecraft:wither_rose",
        "red_shrub" => "minecraft:red_shrub",
        "cactus_flower" => "minecraft:cactus_flower",
        "frog_spawn" => "minecraft:frog_spawn",
        _ if name.ends_with("_sapling") => "minecraft:oak_sapling",
        _ => return None,
    })
}
