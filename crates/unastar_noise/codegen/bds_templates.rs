//! The structure templates of bastions, end cities and ruined portals from a
//! local BDS install (feature `bds-templates`, env `UNASTAR_BDS_DIR`), for the
//! Bedrock-style Nether and End.
//!
//! BDS ships them in the vanilla behaviour pack in Java's own format, but as Java
//! had them at 1.9 (end cities) and just before 1.16: this brings names, a few
//! block states and block entity ids up to today's. Like Java's they are Mojang
//! assets, read at build time and never committed.
//!
//! The five bastion templates that only hold a mob are not among them. The
//! assembly takes a missing template for a piece without blocks, as Java does.

use crate::codegen::java_blocks::Result;
use std::collections::BTreeMap;
use std::path::Path;
use unastar_packs::nbt::{self, Tag};
use walkdir::WalkDir;

/// Where the vanilla behaviour pack keeps its templates.
pub const STRUCTURES: &str = "behavior_packs/vanilla/structures";

/// Directory in the pack and Java's name for it.
const FAMILIES: [(&str, &str); 3] = [
    ("bastion", "bastion"),
    ("endcity", "end_city"),
    ("ruined_portal", "ruined_portal"),
];

/// Java's name of a template, or `None` for the two nothing refers to.
fn java_name(family: &str, name: &str) -> Option<String> {
    // Some directories are flattened: `walls/bottom__wall_0`.
    let name = match (family, name) {
        ("bastion", "jigsaw_test") | ("end_city", "third_floor_b") => return None,
        ("end_city", "second_floor") => "second_floor_1".to_owned(),
        ("end_city", "third_floor") => "third_floor_1".to_owned(),
        ("end_city", "third_floor_c") => "third_floor_2".to_owned(),
        _ => name.replace("__", "/"),
    };
    Some(format!("minecraft:{family}/{name}"))
}

/// Every template by Java's name.
pub fn read(bds: &Path) -> Result<BTreeMap<String, Tag>> {
    let mut templates = BTreeMap::new();
    for (directory, family) in FAMILIES {
        let root = bds.join(STRUCTURES).join(directory);
        for entry in WalkDir::new(&root) {
            let entry = entry?;
            let path = entry.path();
            if path.extension().is_none_or(|extension| extension != "nbt") {
                continue;
            }
            let relative = path.strip_prefix(&root)?.with_extension("");
            let relative: Vec<_> = (relative.components())
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            let Some(name) = java_name(family, &relative.join("/")) else {
                continue;
            };
            let origin = path.display().to_string();
            let mut template = nbt::read_gzip_java(&origin, &std::fs::read(path)?)?;
            upgrade(&mut template).map_err(|e| format!("{origin}: {e}"))?;
            if templates.insert(name, template).is_some() {
                return Err(format!("{origin}: two files for one template").into());
            }
        }
    }
    if templates.is_empty() {
        return Err(format!("no templates in {}", bds.join(STRUCTURES).display()).into());
    }
    Ok(templates)
}

fn upgrade(template: &mut Tag) -> Result<()> {
    let root = compound(template)?;
    if let Some(palettes) = root.get_mut("palettes") {
        for palette in list(palettes)? {
            upgrade_palette(palette)?;
        }
    } else if let Some(palette) = root.get_mut("palette") {
        upgrade_palette(palette)?;
    }
    let blocks = root.get_mut("blocks").ok_or("no blocks")?;
    for block in list(blocks)? {
        if let Some(data) = compound(block)?.get_mut("nbt") {
            let data = compound(data)?;
            let id = data
                .get("id")
                .and_then(Tag::as_str)
                .ok_or("a block entity without id")?;
            let id = match id {
                "Structure" => "minecraft:structure_block",
                "Chest" => "minecraft:chest",
                "EnderChest" => "minecraft:ender_chest",
                "Cauldron" => "minecraft:brewing_stand",
                "Skull" => "minecraft:skull",
                "Banner" => "minecraft:banner",
                id if id.starts_with("minecraft:") => continue,
                id => return Err(format!("unknown block entity {id}").into()),
            };
            data.insert("id".to_owned(), Tag::String(id.to_owned()));
        }
    }
    Ok(())
}

fn upgrade_palette(palette: &mut Tag) -> Result<()> {
    for entry in list(palette)? {
        let entry = compound(entry)?;
        let name = entry
            .get("Name")
            .and_then(Tag::as_str)
            .ok_or("a block without name")?
            .to_owned();
        let mut none = Tag::Compound(BTreeMap::new());
        let states = compound(entry.get_mut("Properties").unwrap_or(&mut none))?;
        let new = match name.as_str() {
            "minecraft:chain" => "minecraft:iron_chain".to_owned(),
            "minecraft:end_bricks" => "minecraft:end_stone_bricks".to_owned(),
            "minecraft:stained_glass" => {
                let colour = states
                    .remove("color")
                    .ok_or("stained glass without colour")?;
                let colour = colour.as_str().ok_or("a colour that is no text")?;
                format!("minecraft:{colour}_stained_glass")
            }
            // The one skull is the dragon's, on the bow of the ship.
            "minecraft:skull" => {
                states.remove("nodrop");
                "minecraft:dragon_wall_head".to_owned()
            }
            // End cities have magenta banners only.
            "minecraft:wall_banner" => "minecraft:magenta_wall_banner".to_owned(),
            "minecraft:purpur_slab" => {
                states.remove("variant");
                if let Some(half) = states.remove("half") {
                    states.insert("type".to_owned(), half);
                }
                name
            }
            _ => continue,
        };
        entry.insert("Name".to_owned(), Tag::String(new));
    }
    Ok(())
}

fn compound(tag: &mut Tag) -> Result<&mut BTreeMap<String, Tag>> {
    match tag {
        Tag::Compound(map) => Ok(map),
        _ => Err("not a compound".into()),
    }
}

fn list(tag: &mut Tag) -> Result<&mut Vec<Tag>> {
    match tag {
        Tag::List(items) => Ok(items),
        _ => Err("not a list".into()),
    }
}
