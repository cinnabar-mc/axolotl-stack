//! What a block looks like on a map, and the colours biomes give to grass,
//! leaves and water there.
//!
//! Built by `build/map_colors.rs` from the native block and biome tables and
//! the vanilla packs; `data/overrides/map_tints.json` says which blocks take a
//! biome's colour.

use crate::runtime::read_optional;
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;
use unastar_packs::packs::{ENTRY_LIMIT, PackStack, entries};

use serde::Deserialize;

use crate::blocks::{ALL_BLOCKS, BlockData, StateValue};

/// A colour, `0xRRGGBB`.
pub type Rgb = u32;

/// A colour that depends on the biome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tint {
    Grass,
    Foliage,
    Birch,
    Evergreen,
    Water,
}

/// What a block state shows on a map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Paint {
    /// Nothing: the map shows what is below.
    #[default]
    Clear,
    Color(Rgb),
    Tint(Tint),
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Row {
    Color(Rgb),
    Tint(Tint),
    /// The colours of a log's ends and of its bark.
    Pillar([Rgb; 2]),
}

/// The colours of one biome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BiomeTints {
    grass: Rgb,
    foliage: Rgb,
    birch: Rgb,
    evergreen: Rgb,
    water: Rgb,
}

impl BiomeTints {
    pub fn of(&self, tint: Tint) -> Rgb {
        match tint {
            Tint::Grass => self.grass,
            Tint::Foliage => self.foliage,
            Tint::Birch => self.birch,
            Tint::Evergreen => self.evergreen,
            Tint::Water => self.water,
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct Table {
    blocks: HashMap<String, Row>,
    #[serde(default)]
    biomes: HashMap<u32, BiomeTints>,
}

struct Compiled {
    /// By canonical block state.
    states: Vec<Paint>,
    biomes: HashMap<u32, BiomeTints>,
}

fn paint(block: &BlockData, row: Row, state: u32) -> Paint {
    match row {
        Row::Color(color) => Paint::Color(color),
        Row::Tint(tint) => Paint::Tint(tint),
        Row::Pillar([end, bark]) => {
            let upright = block.state_value(state, "pillar_axis") == Some(StateValue::Str("y"));
            Paint::Color(if upright { end } else { bark })
        }
    }
}

static COMPILED: LazyLock<Compiled> = LazyLock::new(|| {
    let table = &crate::runtime::data().colors;
    let last = ALL_BLOCKS.iter().map(|block| block.max_state_id).max();
    let mut states = vec![Paint::Clear; last.map_or(0, |last| last as usize + 1)];
    for block in &ALL_BLOCKS {
        if let Some(row) = table.blocks.get(block.identifier) {
            for state in block.min_state_id..=block.max_state_id {
                states[state as usize] = paint(block, *row, state);
            }
        }
    }
    Compiled {
        states,
        biomes: table.biomes.clone(),
    }
});

/// What canonical block state `state` shows.
#[inline]
pub fn of(state: u32) -> Paint {
    COMPILED
        .states
        .get(state as usize)
        .copied()
        .or_else(|| Some(crate::added::of(state)?.facts(state).paint))
        .unwrap_or_default()
}

/// The colours of the biome with the native `id`; `None` for a custom one.
pub fn biome(id: u32) -> Option<&'static BiomeTints> {
    COMPILED.biomes.get(&id)
}

/// An 8-bit PNG, decoded.
struct Image {
    width: usize,
    channels: usize,
    samples: Vec<u8>,
}

impl Image {
    fn read(root: &Path, path: &Path) -> Result<Option<Self>, String> {
        let Some(data) = read_optional(root, path, 4 << 20)? else {
            return Ok(None);
        };
        let bad = |what: &str| format!("{}: {what}", path.display());
        if !data.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(bad("expected PNG"));
        }
        let word = |data: &[u8]| u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
        let (mut at, mut header, mut packed) = (8, None, Vec::new());
        while at + 12 <= data.len() {
            let length = word(&data[at..]);
            let body = data
                .get(at + 8..at + 8 + length)
                .ok_or_else(|| bad("truncated chunk"))?;
            match &data[at + 4..at + 8] {
                b"IHDR" if body.len() == 13 => {
                    header = Some((word(body), word(&body[4..]), &body[8..]))
                }
                b"IDAT" => packed.extend_from_slice(body),
                _ => {}
            }
            at += 12 + length;
        }
        let Some((width, height, kind)) = header else {
            return Err(bad("no header"));
        };
        if width != height || !(1..=1024).contains(&width) {
            return Err(bad("expected square colour map up to 1024 pixels"));
        }
        let channels = match kind {
            [8, 2, 0, 0, 0] => 3,
            [8, 6, 0, 0, 0] => 4,
            _ => return Err(bad("not an 8-bit colour image")),
        };
        let stride = width * channels;
        let mut rows = Vec::new();
        flate2::read::ZlibDecoder::new(&packed[..])
            .take(((stride + 1) * height + 1) as u64)
            .read_to_end(&mut rows)
            .map_err(|e| bad(&e.to_string()))?;
        if rows.len() != (stride + 1) * height {
            return Err(bad("invalid row count"));
        }
        let mut samples = vec![0; stride * height];
        for (y, row) in rows.chunks_exact(stride + 1).enumerate() {
            for (x, value) in row[1..].iter().enumerate() {
                let at = y * stride + x;
                let left = if x < channels {
                    0
                } else {
                    samples[at - channels]
                };
                let above = if y == 0 { 0 } else { samples[at - stride] };
                let corner = if x < channels || y == 0 {
                    0
                } else {
                    samples[at - stride - channels]
                };
                let predicted = match row[0] {
                    0 => 0,
                    1 => left,
                    2 => above,
                    3 => ((u16::from(left) + u16::from(above)) / 2) as u8,
                    4 => paeth(left, above, corner),
                    _ => return Err(bad("unknown row filter")),
                };
                samples[at] = value.wrapping_add(predicted);
            }
        }
        Ok(Some(Self {
            width,
            channels,
            samples,
        }))
    }

    fn at(&self, x: usize, y: usize) -> u32 {
        let at = (y * self.width + x) * self.channels;
        let [red, green, blue] = [0, 1, 2].map(|channel| u32::from(self.samples[at + channel]));
        (red << 16) | (green << 8) | blue
    }

    /// The colour of a climate: temperature runs down to the right, rainfall
    /// (as far as the temperature lets it) down to the bottom.
    fn climate(&self, temperature: f64, downfall: f64) -> u32 {
        let temperature = temperature.clamp(0.0, 1.0);
        let downfall = downfall.clamp(0.0, 1.0) * temperature;
        let last = (self.width - 1) as f64;
        self.at(
            ((1.0 - temperature) * last) as usize,
            ((1.0 - downfall) * last) as usize,
        )
    }
}

/// PNG's fourth row filter: the neighbour nearest to `left + above - corner`.
fn paeth(left: u8, above: u8, corner: u8) -> u8 {
    let [a, b, c] = [left, above, corner].map(i16::from);
    let guess = a + b - c;
    let [da, db, dc] = [a, b, c].map(|value| (guess - value).abs());
    if da <= db && da <= dc {
        left
    } else if db <= dc {
        above
    } else {
        corner
    }
}

/// Native colours remain available when a resource or behaviour pack is absent.
pub(crate) fn load(
    root: Option<&Path>,
    stack: &PackStack,
    biomes: &[crate::biomes::BiomeData],
) -> Result<Table, String> {
    let mut table: Table =
        serde_json::from_slice(include_bytes!(concat!(env!("OUT_DIR"), "/map_colors.json")))
            .map_err(|e| e.to_string())?;
    let mut left = 16 << 20;
    let mut remaining = ENTRY_LIMIT;
    for layer in &stack.layers {
        let dir = layer.root.join("blocks");
        for (path, kind) in entries(&layer.root, &dir, &mut remaining).map_err(|e| e.to_string())? {
            if !kind.is_file() || path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let Some(bytes) = read_optional(&layer.root, &path, left)? else {
                continue;
            };
            left -= bytes.len() as u64;
            let doc = unastar_packs::json::parse(&path.display().to_string(), &bytes)
                .map_err(|e| e.to_string())?;
            let block = &doc["minecraft:block"];
            if let Some(color) = block["components"].get("minecraft:map_color") {
                let name = block["description"]["identifier"]
                    .as_str()
                    .ok_or_else(|| format!("{}: missing block identifier", path.display()))?;
                table
                    .blocks
                    .insert(name.to_owned(), Row::Color(rgb(name, color, false)?));
            }
        }
    }
    let map = |name: &str| -> Result<Option<Image>, String> {
        if let Some(root) = root {
            for dir in ["resource_pack", "resource_packs/vanilla"] {
                let path = root
                    .join(dir)
                    .join("textures/colormap")
                    .join(format!("{name}.png"));
                if let Some(image) = Image::read(root, &path)? {
                    return Ok(Some(image));
                }
            }
        }
        Ok(None)
    };
    let (grass, foliage, birch, evergreen, swamp) = (
        map("grass")?,
        map("foliage")?,
        map("birch")?,
        map("evergreen")?,
        map("swamp_grass")?,
    );
    for biome in biomes {
        let native: Value =
            serde_json::from_str(&biome.native_definition_json).map_err(|e| e.to_string())?;
        let name = &biome.identifier;
        let climate = |image: &Option<Image>| {
            image.as_ref().map_or(0, |image| {
                image.climate(
                    native["temperature"].as_f64().unwrap_or_default(),
                    native["downfall"].as_f64().unwrap_or_default(),
                )
            })
        };
        let tint = biome
            .components
            .get("minecraft:map_tints")
            .unwrap_or(&Value::Null);
        let grass = match tint["grass"]["type"].as_str() {
            Some("tint") => rgb(name, &tint["grass"]["tint"], false)?,
            Some("noise") => climate(&swamp),
            None => climate(&grass),
            Some(kind) => return Err(format!("{name}: unknown grass tint {kind}")),
        };
        let foliage = match &tint["foliage"] {
            Value::Null => climate(&foliage),
            other => rgb(name, other, false)?,
        };
        table.biomes.insert(
            biome.id,
            BiomeTints {
                grass,
                foliage,
                birch: climate(&birch),
                evergreen: climate(&evergreen),
                water: rgb(name, &native["mapWaterColor"], true)?,
            },
        );
    }
    Ok(table)
}

fn rgb(name: &str, value: &Value, alpha_first: bool) -> Result<u32, String> {
    let bad = || format!("{name}: expected an RGB colour");
    let hex = value
        .as_str()
        .and_then(|s| s.strip_prefix('#'))
        .filter(|s| matches!(s.len(), 6 | 8) && s.is_ascii())
        .ok_or_else(bad)?;
    u32::from_str_radix(
        if alpha_first {
            &hex[hex.len() - 6..]
        } else {
            &hex[..6]
        },
        16,
    )
    .map_err(|_| bad())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::get;

    fn shown(name: &str) -> Paint {
        of(get(name).expect(name).default_state_id)
    }

    /// The colours of `name` in the biome `biome`, by its pack identifier.
    fn tint(biome: &str, tint: Tint) -> Rgb {
        let id = crate::biomes::get(biome).expect(biome).id;
        super::biome(id)
            .expect("every native biome has tints")
            .of(tint)
    }

    #[test]
    fn map_colors_use_sorted_files_in_layer_order() {
        let dir = tempfile::tempdir().unwrap();
        for (layer, name, color) in [
            ("vanilla", "x", "#111111"),
            ("vanilla_1.26.70", "z", "#222222"),
            ("vanilla_1.26.70", "a", "#333333"),
            ("vanilla_1.26.71", "z", "#444444"),
        ] {
            let blocks = dir.path().join("behavior_packs").join(layer).join("blocks");
            std::fs::create_dir_all(&blocks).unwrap();
            let doc = serde_json::json!({"minecraft:block":{"description":{"identifier":"fixture:block"},"components":{"minecraft:map_color":color}}});
            std::fs::write(blocks.join(format!("{name}.json")), doc.to_string()).unwrap();
        }
        let stack = crate::runtime::stack(dir.path()).unwrap();
        let colors = load(Some(dir.path()), &stack, &[]).unwrap();
        assert!(matches!(
            colors.blocks["fixture:block"],
            Row::Color(0x222222)
        ));
    }

    #[test]
    fn every_block_a_map_should_show_has_a_colour() {
        if !crate::runtime::test_pack() {
            return;
        }
        assert_eq!(shown("minecraft:stone"), Paint::Color(0x707070));
        // Data-driven: the native table leaves it out, the pack has it.
        assert_eq!(shown("minecraft:black_wool_slab"), Paint::Color(0x1d1d21));
        assert_eq!(shown("minecraft:grass_block"), Paint::Tint(Tint::Grass));
        assert_eq!(shown("minecraft:water"), Paint::Tint(Tint::Water));
        for clear in ["minecraft:air", "minecraft:glass", "minecraft:torch"] {
            assert_eq!(shown(clear), Paint::Clear, "{clear}");
        }
        let full_but_clear: Vec<_> = ALL_BLOCKS
            .iter()
            .filter(|block| !block.is_transparent && of(block.default_state_id) == Paint::Clear)
            .map(|block| block.identifier)
            .filter(|name| !name.starts_with("minecraft:element_"))
            .collect();
        // What the native table itself has no colour for.
        assert!(
            full_but_clear.iter().all(|name| [
                "minecraft:client_request_placeholder_block",
                "minecraft:lit_redstone_lamp",
                "minecraft:redstone_lamp",
                "minecraft:unknown",
            ]
            .contains(name)),
            "{full_but_clear:?}"
        );
    }

    #[test]
    fn a_log_shows_its_wood_from_above_and_its_bark_lying_down() {
        let log = get("minecraft:acacia_log").unwrap();
        let axis = |axis| {
            log.with_state_value(log.default_state_id, "pillar_axis", StateValue::Str(axis))
                .unwrap()
        };
        assert_eq!(of(axis("y")), shown("minecraft:acacia_planks"));
        assert_eq!(of(axis("x")), shown("minecraft:acacia_wood"));
        assert_ne!(of(axis("x")), of(axis("y")));
    }

    #[test]
    fn biomes_colour_their_grass_leaves_and_water() {
        if !crate::runtime::test_pack() {
            return;
        }
        // The vanilla colour map at the climate of the plains.
        assert_eq!(tint("minecraft:plains", Tint::Foliage), 0x77ab2f);
        // The pack's own tints.
        assert_eq!(tint("minecraft:cherry_grove", Tint::Grass), 0xb6db61);
        assert_eq!(tint("minecraft:mesa", Tint::Foliage), 0x90814d);
        assert_ne!(
            tint("minecraft:desert", Tint::Grass),
            tint("minecraft:jungle", Tint::Grass)
        );
        // Native `mapWaterColor` #a5617b64, without its alpha.
        assert_eq!(tint("minecraft:swampland", Tint::Water), 0x617b64);
        for biome in crate::biomes::iter() {
            assert!(super::biome(biome.id).is_some(), "{}", biome.identifier);
        }
    }
}
