//! The structure templates of bastions, end cities, outposts and ruined portals from a
//! local BDS install (feature `bds-templates`, env `UNASTAR_BDS_DIR`), for the
//! Bedrock-style generators.
//!
//! BDS ships them in the vanilla behaviour pack in Java's own format, but as Java
//! had them at 1.9 (end cities) and just before 1.16: this brings names, a few
//! block states and block entity ids up to today's. Like Java's they are Mojang
//! assets, read at build time and never committed.
//!
//! The five bastion templates that only hold a mob are in Bedrock's own format
//! ([`mob_template`]).

use crate::codegen::java_blocks::Result;
use std::collections::BTreeMap;
use std::path::Path;
use unastar_packs::nbt::{self, Tag};
use walkdir::WalkDir;

/// Where the vanilla behaviour pack keeps its templates.
pub const STRUCTURES: &str = "behavior_packs/vanilla/structures";

/// Directory in the pack and Java's name for it.
const FAMILIES: [(&str, &str); 4] = [
    ("bastion", "bastion"),
    ("endcity", "end_city"),
    ("pillageroutpost", "pillager_outpost"),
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
            let extension = path.extension().and_then(|extension| extension.to_str());
            if !matches!(extension, Some("nbt" | "mcstructure")) {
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
            let bytes = std::fs::read(path)?;
            let template = if extension == Some("mcstructure") {
                let root = nbt::read_compound(&origin, &bytes, nbt::Encoding::LittleEndian)?;
                mob_template(&root)
            } else {
                let mut template = nbt::read_gzip_java(&origin, &bytes)?;
                upgrade(&mut template)
                    .and_then(|()| move_in(&mut template))
                    .map(|()| template)
            };
            let template = template.map_err(|e| format!("{origin}: {e}"))?;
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

/// A structure of Bedrock's format that is a jigsaw block, air and one mob, in
/// Java's format. The mob's id says what it carries: `bastion:crossbow_piglin`,
/// `bastion:sword_piglin`.
fn mob_template(root: &Tag) -> Result<Tag> {
    let map = |fields: Vec<(&str, Tag)>| {
        let fields = fields.into_iter();
        Tag::Compound(fields.map(|(name, tag)| (name.to_owned(), tag)).collect())
    };
    let text = |text: &str| Tag::String(text.to_owned());
    let ints = |values: &[i32]| Tag::List(values.iter().copied().map(Tag::Int).collect());
    let list = |tag: &Tag, name: &str| -> Result<Vec<Tag>> {
        let items = tag.get(name).and_then(Tag::as_list);
        Ok(items.ok_or_else(|| format!("no list {name}"))?.to_vec())
    };
    let of = |tag: &Tag, name: &str| -> Result<Tag> {
        Ok(tag.get(name).ok_or_else(|| format!("no {name}"))?.clone())
    };
    let string = |tag: &Tag, name: &str| -> Result<String> {
        let text = tag.get(name).and_then(Tag::as_str);
        Ok(text.ok_or_else(|| format!("no text {name}"))?.to_owned())
    };
    let size: Vec<i32> = (list(root, "size")?.iter())
        .filter_map(Tag::as_int)
        .collect();
    let &[1, height, 1] = size.as_slice() else {
        return Err(format!("a mob's template of {size:?} blocks").into());
    };
    let structure = of(root, "structure")?;
    let palette = of(&of(&structure, "palette")?, "default")?;
    let names: Vec<String> = (list(&palette, "block_palette")?.iter())
        .map(|block| string(block, "name"))
        .collect::<Result<_>>()?;
    let first = list(&structure, "block_indices")?;
    let first: Vec<i32> = (first.first().and_then(Tag::as_list).unwrap_or_default())
        .iter()
        .filter_map(Tag::as_int)
        .collect();
    let above = vec![1; first.len().saturating_sub(1)];
    if names != ["minecraft:jigsaw", "minecraft:air"]
        || first.len() != height as usize
        || first.first() != Some(&0)
        || first[1..] != above
    {
        return Err(format!("not a jigsaw under air: {names:?} {first:?}").into());
    }
    let data = of(
        &of(&of(&palette, "block_position_data")?, "0")?,
        "block_entity_data",
    )?;
    // Bedrock's older name of the block the jigsaw turns into.
    let state = match string(&data, "final_state")?.as_str() {
        "minecraft:blackstone_bricks" => "minecraft:polished_blackstone_bricks",
        other => return Err(format!("a jigsaw that turns into {other}").into()),
    };
    let jigsaw = map(vec![
        ("id", text("minecraft:jigsaw")),
        ("name", text(&string(&data, "name")?)),
        ("target", text(&string(&data, "target")?)),
        ("pool", text(&string(&data, "target_pool")?)),
        ("final_state", text(state)),
        ("joint", text(&string(&data, "joint")?)),
    ]);
    let mut blocks = vec![map(vec![
        ("state", Tag::Int(0)),
        ("pos", ints(&[0, 0, 0])),
        ("nbt", jigsaw),
    ])];
    blocks
        .extend((1..height).map(|y| map(vec![("state", Tag::Int(1)), ("pos", ints(&[0, y, 0]))])));
    let float = |tag: &Tag| match tag {
        Tag::Float(value) => Ok(*value),
        _ => Err("not a float"),
    };
    let floats = |tag: &Tag, name: &str| -> Result<Vec<f32>> {
        let items = list(tag, name)?;
        Ok(items
            .iter()
            .map(float)
            .collect::<std::result::Result<_, _>>()?)
    };
    let origin = list(root, "structure_world_origin")?;
    let mut entities = Vec::new();
    for mob in list(&structure, "entities")? {
        let place: Vec<f64> = (floats(&mob, "Pos")?.iter().zip(&origin))
            .map(|(at, origin)| f64::from(*at) - f64::from(origin.as_int().unwrap_or(0)))
            .collect();
        let hand = list(&mob, "Mainhand")?;
        let held = hand.first().map(|item| string(item, "Name")).transpose()?;
        let id = match (string(&mob, "identifier")?.as_str(), held.as_deref()) {
            ("minecraft:piglin", Some("minecraft:crossbow")) => "bastion:crossbow_piglin",
            ("minecraft:piglin", Some("minecraft:golden_sword")) => "bastion:sword_piglin",
            ("minecraft:piglin_brute", Some("minecraft:golden_axe")) => "minecraft:piglin_brute",
            ("minecraft:hoglin", Some("")) => "minecraft:hoglin",
            other => return Err(format!("no mob like {other:?} is known").into()),
        };
        let yaw = floats(&mob, "Rotation")?.first().copied().unwrap_or(0.0);
        let block = place.iter().map(|at| at.floor() as i32).collect::<Vec<_>>();
        let nbt = vec![
            ("id", text(id)),
            (
                "Rotation",
                Tag::List(vec![Tag::Float(yaw), Tag::Float(0.0)]),
            ),
        ];
        entities.push(map(vec![
            (
                "pos",
                Tag::List(place.into_iter().map(Tag::Double).collect()),
            ),
            ("blockPos", ints(&block)),
            ("nbt", map(nbt)),
        ]));
    }
    let down = map(vec![("orientation", text("down_south"))]);
    let palette = vec![
        map(vec![
            ("Name", text("minecraft:jigsaw")),
            ("Properties", down),
        ]),
        map(vec![("Name", text("minecraft:air"))]),
    ];
    Ok(map(vec![
        ("size", ints(&size)),
        ("palette", Tag::List(palette)),
        ("blocks", Tag::List(blocks)),
        ("entities", Tag::List(entities)),
    ]))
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
                "minecraft:banner" => {
                    // Outposts have ominous banners only. BDS saves them as such.
                    data.remove("Patterns");
                    data.insert("Type".to_owned(), Tag::Int(1));
                    data.insert("Base".to_owned(), Tag::Int(0));
                    continue;
                }
                id if id.starts_with("minecraft:") => continue,
                id => return Err(format!("unknown block entity {id}").into()),
            };
            data.insert("id".to_owned(), Tag::String(id.to_owned()));
        }
    }
    Ok(())
}

/// Who comes where BDS's outposts have a mark. A saved tower has 7 pillagers and a
/// captain, one at each. How many allays a group has is Java's number.
const WHO: [(&str, &[&str]); 4] = [
    ("pillager", &["minecraft:pillager"]),
    ("captain", &["outpost:captain"]),
    ("cage", &["outpost:iron_golem"]),
    (
        "Group of Allays",
        &["minecraft:allay", "minecraft:allay", "minecraft:allay"],
    ),
];

/// Put those among the template's entities whom its structure blocks name.
fn move_in(template: &mut Tag) -> Result<()> {
    let root = compound(template)?;
    let mut entities = Vec::new();
    for block in list(root.get_mut("blocks").ok_or("no blocks")?)? {
        let mark = (block.get("nbt").and_then(|data| data.get("metadata"))).and_then(Tag::as_str);
        let Some((_, who)) = WHO.iter().find(|(name, _)| Some(*name) == mark) else {
            continue;
        };
        let place = block.get("pos").ok_or("a block without a place")?.clone();
        let at: Vec<f64> = (place.as_list().unwrap_or_default().iter())
            .filter_map(Tag::as_int)
            .map(f64::from)
            .collect();
        let &[x, y, z] = at.as_slice() else {
            return Err(format!("a block at {place:?}").into());
        };
        let feet = [x + 0.5, y, z + 0.5].map(Tag::Double);
        for id in *who {
            let id = Tag::String((*id).to_owned());
            entities.push(Tag::Compound(BTreeMap::from([
                ("pos".to_owned(), Tag::List(feet.to_vec())),
                ("blockPos".to_owned(), place.clone()),
                (
                    "nbt".to_owned(),
                    Tag::Compound(BTreeMap::from([("id".to_owned(), id)])),
                ),
            ])));
        }
    }
    if entities.is_empty() {
        return Ok(());
    }
    match root.get_mut("entities") {
        Some(there) => list(there)?.extend(entities),
        None => drop(root.insert("entities".to_owned(), Tag::List(entities))),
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
        // Walls had no heights yet.
        if name.ends_with("_wall") {
            for side in ["north", "east", "south", "west"] {
                let height = match states.get(side).and_then(Tag::as_str) {
                    Some("true") => "low",
                    Some("false") => "none",
                    _ => continue,
                };
                states.insert(side.to_owned(), Tag::String(height.to_owned()));
            }
        }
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
            "minecraft:illager_captain_wall_banner" => "minecraft:white_wall_banner".to_owned(),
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
