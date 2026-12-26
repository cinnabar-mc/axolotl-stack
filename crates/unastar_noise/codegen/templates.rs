//! Structure templates (`data/minecraft/structure/**/*.nbt`) read from the
//! local Java server jar at build time (feature `java-templates`, env
//! `UNASTAR_JAVA_SERVER_JAR`) and embedded as one binary blob.
//!
//! Templates are Mojang assets: they are never committed; the build reads them
//! from the user's jar. Without the feature the generated table is empty and
//! `TEMPLATES_EMBEDDED` is `false`; with `bds-templates` in its place it holds
//! only what [`super::bds_templates`] reads from a BDS install.
//!
//! Per palette, blocks are stored in Java's `StructureTemplate` load order:
//! full-cube blocks without block entities, then other blocks without block
//! entities, then blocks with block entities, each group sorted by (y, x, z).
//! Processors draw randomness per block in this order.
//!
//! Blob layout (little endian): `count: u32`, `offsets: [u32; count]`, then per
//! template: `size: [i32; 3]`, `palettes: u16`, per palette
//! `blocks: u32` and `blocks` records of `x, y, z: u8, state: u16, entity: u16`
//! (`0xFFFF` = none); `entities: u16` block-entity records (kind byte:
//! 0 jigsaw, 1 data marker, 2 Java id + typed source + native normalization + loot/spawner);
//! `entity_count: u16` entity records (`pos: [f64; 3]`, `block_pos: [i32; 3]`,
//! `id`, `yaw: f32`, `baby: u8`, raw Java NBT).

use crate::codegen::java_blocks::{JavaBlocks, Result, write_pretty};
use quote::quote;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use unastar_packs::{
    block_entity,
    nbt::{self, Tag},
};

#[path = "native_actors.rs"]
mod native_actors;

/// Where the templates come from.
pub enum Source {
    None,
    /// Every template of Java's `server.jar`.
    JavaJar(PathBuf),
    /// Bastions, end cities and ruined portals of a BDS install.
    Bds(PathBuf),
}

/// A block entity's data as stored: its Java NBT, and what Java's own loading
/// adds to it (nothing for BDS's templates, which no Java server reads).
type Actor = (Vec<u8>, Vec<u8>);

fn put_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u16).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    out.extend_from_slice(b);
}

/// Parse a block state string (`minecraft:oak_stairs[facing=north,half=top]`).
pub fn parse_state_string(blocks: &JavaBlocks, s: &str) -> Result<u16> {
    let (name, props) = match s.find('[') {
        Some(i) => (&s[..i], s[i + 1..].trim_end_matches(']')),
        None => (s, ""),
    };
    let name = if name.contains(':') {
        name.to_string()
    } else {
        format!("minecraft:{name}")
    };
    let mut map = BTreeMap::new();
    for kv in props.split(',').filter(|kv| !kv.is_empty()) {
        let (k, v) = kv
            .split_once('=')
            .ok_or_else(|| format!("bad block state string {s}"))?;
        map.insert(k.to_string(), v.to_string());
    }
    blocks.state(&name, &map)
}

fn state_of(blocks: &JavaBlocks, entry: &Tag) -> Result<u16> {
    let name = entry
        .get("Name")
        .and_then(Tag::as_str)
        .ok_or("template palette entry without Name")?;
    let mut props = BTreeMap::new();
    if let Some(p) = entry.get("Properties").and_then(Tag::as_compound) {
        for (k, v) in p {
            props.insert(
                k.clone(),
                v.as_str().ok_or("non-string property")?.to_string(),
            );
        }
    }
    blocks.state(name, &props)
}

fn encode_template(
    origin: &str,
    blocks: &JavaBlocks,
    root: &Tag,
    actor: impl Fn(usize, &Tag) -> Result<Actor>,
    out: &mut Vec<u8>,
) -> Result<()> {
    let size = root
        .get("size")
        .and_then(Tag::as_list)
        .ok_or("template without size")?;
    let size: Vec<i32> = size.iter().map(|t| t.as_int().unwrap_or(0)).collect();
    if size.len() != 3 || size.iter().any(|s| !(0..=255).contains(s)) {
        return Err(format!("template size {size:?} out of range").into());
    }
    for s in &size {
        out.extend_from_slice(&s.to_le_bytes());
    }
    let palettes: Vec<&[Tag]> = match root.get("palettes").and_then(Tag::as_list) {
        Some(ps) => ps.iter().filter_map(Tag::as_list).collect(),
        None => vec![root.get("palette").and_then(Tag::as_list).unwrap_or(&[])],
    };
    let block_list = root.get("blocks").and_then(Tag::as_list).unwrap_or(&[]);

    // Block entities are shared by every palette (they come from the block list).
    let mut be_records: Vec<Vec<u8>> = Vec::new();
    let mut be_of_block: Vec<u16> = Vec::with_capacity(block_list.len());
    for (block_index, b) in block_list.iter().enumerate() {
        match b.get("nbt") {
            None => be_of_block.push(u16::MAX),
            Some(tag) => {
                let mut rec = Vec::new();
                let id = tag.get("id").and_then(Tag::as_str).unwrap_or("");
                match id {
                    "minecraft:jigsaw" => {
                        rec.push(0);
                        let s =
                            |k: &str| tag.get(k).and_then(Tag::as_str).unwrap_or("").to_string();
                        put_str(&mut rec, &s("name"));
                        put_str(&mut rec, &s("target"));
                        put_str(&mut rec, &s("pool"));
                        let final_state = parse_state_string(blocks, &s("final_state"))?;
                        rec.extend_from_slice(&final_state.to_le_bytes());
                        // Joint: explicit, or aligned for horizontal-facing jigsaws.
                        let joint = match tag.get("joint").and_then(Tag::as_str) {
                            Some("rollable") => 0u8,
                            Some("aligned") => 1,
                            Some(other) => {
                                return Err(format!("unknown jigsaw joint {other}").into());
                            }
                            None => 2, // resolved from the block's orientation at load
                        };
                        rec.push(joint);
                        let prio = |k: &str| tag.get(k).and_then(Tag::as_int).unwrap_or(0);
                        rec.extend_from_slice(&prio("selection_priority").to_le_bytes());
                        rec.extend_from_slice(&prio("placement_priority").to_le_bytes());
                    }
                    "minecraft:structure_block"
                        if tag.get("mode").and_then(Tag::as_str) == Some("DATA") =>
                    {
                        rec.push(1);
                        put_str(
                            &mut rec,
                            tag.get("metadata").and_then(Tag::as_str).unwrap_or(""),
                        );
                    }
                    _ => {
                        let compiled =
                            block_entity::compile(origin, tag, block_entity::Source::Java)?;
                        rec.push(2);
                        let (source, patch) = actor(block_index, tag)?;
                        put_str(&mut rec, id);
                        put_bytes(&mut rec, &source);
                        put_bytes(&mut rec, &patch);
                        match compiled.loot {
                            Some((table, seed)) => {
                                rec.push(1);
                                put_str(&mut rec, &table);
                                rec.extend_from_slice(&seed.to_le_bytes());
                            }
                            None => rec.push(0),
                        }
                        match compiled.spawner_entity {
                            Some(entity) => {
                                rec.push(1);
                                put_str(&mut rec, &entity);
                            }
                            None => rec.push(0),
                        }
                    }
                }
                be_of_block.push(be_records.len() as u16);
                be_records.push(rec);
            }
        }
    }

    out.extend_from_slice(&(palettes.len() as u16).to_le_bytes());
    for palette in &palettes {
        let states: Vec<u16> = palette
            .iter()
            .map(|e| state_of(blocks, e))
            .collect::<Result<_>>()?;
        let mut normal = Vec::new();
        let mut special = Vec::new();
        let mut with_nbt = Vec::new();
        for (i, b) in block_list.iter().enumerate() {
            let pos: Vec<i32> = b
                .get("pos")
                .and_then(Tag::as_list)
                .ok_or("template block without pos")?
                .iter()
                .map(|t| t.as_int().unwrap_or(0))
                .collect();
            let idx = b
                .get("state")
                .and_then(Tag::as_int)
                .ok_or("block without state")? as usize;
            let state = *states.get(idx).ok_or("template state index out of range")?;
            let rec = (pos[1], pos[0], pos[2], state, be_of_block[i]);
            if be_of_block[i] != u16::MAX {
                with_nbt.push(rec);
            } else if blocks.full_cube_static(state) {
                normal.push(rec);
            } else {
                special.push(rec);
            }
        }
        for list in [&mut normal, &mut special, &mut with_nbt] {
            list.sort_by_key(|r| (r.0, r.1, r.2));
        }
        let total = normal.len() + special.len() + with_nbt.len();
        out.extend_from_slice(&(total as u32).to_le_bytes());
        for (y, x, z, state, be) in normal.into_iter().chain(special).chain(with_nbt) {
            out.extend_from_slice(&[x as u8, y as u8, z as u8]);
            out.extend_from_slice(&state.to_le_bytes());
            out.extend_from_slice(&be.to_le_bytes());
        }
    }

    out.extend_from_slice(&(be_records.len() as u16).to_le_bytes());
    for r in &be_records {
        out.extend_from_slice(r);
    }

    let entities = root.get("entities").and_then(Tag::as_list).unwrap_or(&[]);
    out.extend_from_slice(&(entities.len() as u16).to_le_bytes());
    for e in entities {
        let pos = e.get("pos").and_then(Tag::as_list).unwrap_or(&[]);
        for i in 0..3 {
            let v = match pos.get(i) {
                Some(Tag::Double(d)) => *d,
                _ => 0.0,
            };
            out.extend_from_slice(&v.to_le_bytes());
        }
        let bp = e.get("blockPos").and_then(Tag::as_list).unwrap_or(&[]);
        for i in 0..3 {
            let v = bp.get(i).and_then(Tag::as_int).unwrap_or(0);
            out.extend_from_slice(&v.to_le_bytes());
        }
        let tag = e.get("nbt");
        let id = tag
            .and_then(|t| t.get("id"))
            .and_then(Tag::as_str)
            .unwrap_or("");
        put_str(out, id);
        let yaw = tag
            .and_then(|t| t.get("Rotation"))
            .and_then(Tag::as_list)
            .and_then(|rotation| rotation.first())
            .map_or(0.0, |yaw| match yaw {
                Tag::Float(yaw) => *yaw,
                _ => 0.0,
            });
        out.extend_from_slice(&yaw.to_le_bytes());
        let age = tag.and_then(|t| t.get("Age")).and_then(Tag::as_int);
        out.push(u8::from(age.is_some_and(|age| age < 0)));
        put_bytes(out, &tag.map(nbt::encode_java).unwrap_or_default());
    }
    Ok(())
}

/// The encoded templates of Java's server jar, sorted by name.
fn from_jar(blocks: &JavaBlocks, jar: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let snapshots = native_actors::Snapshots::load()?;
    let zip = crate::codegen::jar::open_server_data(jar)?;
    let prefix = "data/minecraft/structure/";
    let members: Vec<String> = zip
        .names()
        .filter(|n| n.starts_with(prefix) && n.ends_with(".nbt"))
        .map(str::to_string)
        .collect();
    if members.is_empty() {
        return Err(format!("{}: no structure templates under {prefix}", jar.display()).into());
    }
    let mut records = Vec::with_capacity(members.len());
    for m in &members {
        let gz = zip.read(m)?;
        let root = nbt::read_gzip_java(m, &gz)?;
        let mut rec = Vec::new();
        let actors = native_actors::source_actors(&gz)?;
        let actor = |index: usize, _: &Tag| -> Result<Actor> {
            let source = actors
                .get(&index)
                .ok_or("missing lossless native template actor")?;
            let patch = snapshots.patch(m, index, source)?;
            Ok((source.clone(), patch.to_vec()))
        };
        encode_template(m, blocks, &root, actor, &mut rec).map_err(|e| format!("{m}: {e}"))?;
        let name = format!("minecraft:{}", &m[prefix.len()..m.len() - 4]);
        records.push((name, rec));
    }
    Ok(records)
}

/// The encoded templates of a BDS install, sorted by name.
fn from_bds(blocks: &JavaBlocks, bds: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let actor = |_: usize, tag: &Tag| -> Result<Actor> { Ok((nbt::encode_java(tag), Vec::new())) };
    let mut records = Vec::new();
    for (name, root) in super::bds_templates::read(bds)? {
        let mut rec = Vec::new();
        encode_template(&name, blocks, &root, actor, &mut rec)
            .map_err(|e| format!("{name}: {e}"))?;
        records.push((name, rec));
    }
    Ok(records)
}

/// Emit `templates.rs` (+ `templates.bin`).
pub fn emit(out_dir: &Path, blocks: &JavaBlocks, source: &Source) -> Result<Vec<String>> {
    let templates = match source {
        Source::None => Vec::new(),
        Source::JavaJar(jar) => from_jar(blocks, jar)?,
        Source::Bds(bds) => from_bds(blocks, bds)?,
    };
    let (names, records): (Vec<String>, Vec<Vec<u8>>) = templates.into_iter().unzip();
    let mut blob = Vec::new();
    blob.extend_from_slice(&(records.len() as u32).to_le_bytes());
    let mut offset = 4 + 4 * records.len();
    for r in &records {
        blob.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += r.len();
    }
    for r in &records {
        blob.extend_from_slice(r);
    }
    std::fs::write(out_dir.join("templates.bin"), &blob)?;
    let embedded = matches!(source, Source::JavaJar(_));
    let nether_and_end = !matches!(source, Source::None);
    let n = names.len();
    let tokens = quote! {
        /// Whether all structure templates were embedded (feature `java-templates`).
        pub const TEMPLATES_EMBEDDED: bool = #embedded;
        /// Whether at least those of bastions, end cities, outposts and ruined portals were
        /// (feature `java-templates` or `bds-templates`).
        pub const NETHER_AND_END_TEMPLATES: bool = #nether_and_end;
        /// Template ids (`minecraft:igloo/top`), sorted; index = template id.
        pub static TEMPLATE_NAMES: [&str; #n] = [#(#names),*];
        /// Encoded templates (see `codegen/templates.rs` for the layout).
        pub static TEMPLATE_DATA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/templates.bin"));
    };
    write_pretty(&out_dir.join("templates.rs"), tokens)?;
    Ok(names)
}
