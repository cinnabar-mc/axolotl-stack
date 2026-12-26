//! What blocks look like on a map: `map_colors.json` with a colour, a tint or
//! the two colours of a log per block, and the tints of every biome.
//!
//! - `mapColor` of the native block table; a data-driven block that is transparent
//!   there has a `minecraft:map_color` in the behaviour pack.
//! - A log's two colours depend on its axis, so the native table has neither:
//!   the ends are its planks' (the stripped logs that have one colour in the
//!   table have that one), the bark is its wood block's.
//! - A native colour of a block in `map_tints.json` is what the biome's colour
//!   goes on, not what a map shows, so the tint replaces it.
//! - Grass, leaves and water take the biome's colour: `minecraft:map_tints` of
//!   the pack's biomes, else the vanilla colour maps at the biome's climate,
//!   and the native `mapWaterColor`.
//!
//! Colours are `0xRRGGBB`.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use serde_json::{Value, json};
use unastar_packs::packs::{Family, PackStack};

fn read(path: &Path) -> Vec<u8> {
    println!("cargo:rerun-if-changed={}", path.display());
    std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&read(path)).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The digits of `#RRGGBB`, `#RRGGBBAA` or `#AARRGGBB`.
fn digits<'a>(value: &'a Value, what: &str) -> &'a str {
    value
        .as_str()
        .and_then(|text| text.strip_prefix('#'))
        .filter(|digits| matches!(digits.len(), 6 | 8) && digits.is_ascii())
        .unwrap_or_else(|| panic!("{what}: {value} is not a colour"))
}

fn rgb(digits: &str, what: &str) -> u32 {
    u32::from_str_radix(digits, 16).unwrap_or_else(|_| panic!("{what}: #{digits} is not a colour"))
}

/// An opaque native `mapColor` (`#RRGGBBAA`); `None` for a transparent one.
fn native_color(name: &str, block: &Value) -> Option<u32> {
    let color = digits(&block["mapColor"], name);
    match &color[6..] {
        "ff" => Some(rgb(&color[..6], name)),
        "00" => None,
        alpha => panic!("{name}: a map colour with alpha {alpha}"),
    }
}

/// The colours of the pack's data-driven blocks.
fn pack_colors(pack: &Path) -> BTreeMap<String, u32> {
    let folder = pack.join("blocks");
    println!("cargo:rerun-if-changed={}", folder.display());
    let entries =
        std::fs::read_dir(&folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display()));
    let mut colors = BTreeMap::new();
    for entry in entries {
        let path = entry.expect("pack block file").path();
        let document = read_json(&path);
        let block = &document["minecraft:block"];
        let name = block["description"]["identifier"]
            .as_str()
            .unwrap_or_else(|| panic!("{}: no identifier", path.display()));
        let color = &block["components"]["minecraft:map_color"];
        if !color.is_null() {
            colors.insert(name.to_owned(), rgb(&digits(color, name)[..6], name));
        }
    }
    colors
}

/// The end and bark colours of a log without a colour of its own.
fn log_colors(name: &str, colors: &BTreeMap<String, u32>) -> Option<[u32; 2]> {
    let stem = name.strip_suffix("_log")?;
    let of = |block: String| {
        *colors
            .get(&block)
            .unwrap_or_else(|| panic!("{name}: {block} has no map colour"))
    };
    let planks = format!("{}_planks", stem.replace("stripped_", ""));
    Some([of(planks), of(format!("{stem}_wood"))])
}

/// An 8-bit PNG, decoded.
struct Image {
    width: usize,
    channels: usize,
    samples: Vec<u8>,
}

impl Image {
    fn read(path: &Path) -> Self {
        let data = read(path);
        let bad = |what: &str| -> ! { panic!("{}: {what}", path.display()) };
        let word = |at: usize| {
            u32::from_be_bytes(data[at..at + 4].try_into().expect("four bytes")) as usize
        };
        let (mut at, mut header, mut packed) = (8, None, Vec::new());
        while at + 8 <= data.len() {
            let length = word(at);
            let body = &data[at + 8..at + 8 + length];
            match &data[at + 4..at + 8] {
                b"IHDR" => header = Some((word(at + 8), word(at + 12), body[8..13].to_vec())),
                b"IDAT" => packed.extend_from_slice(body),
                _ => {}
            }
            at += 12 + length;
        }
        let Some((width, height, kind)) = header else {
            bad("no header")
        };
        let channels = match kind[..] {
            [8, 2, 0, 0, 0] => 3,
            [8, 6, 0, 0, 0] => 4,
            _ => bad("not a plain 8-bit colour image"),
        };
        let mut rows = Vec::new();
        flate2::read::ZlibDecoder::new(&packed[..])
            .read_to_end(&mut rows)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let stride = width * channels;
        if rows.len() != (stride + 1) * height {
            bad("not one row of samples after another");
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
                    _ => bad("unknown row filter"),
                };
                samples[at] = value.wrapping_add(predicted);
            }
        }
        Self {
            width,
            channels,
            samples,
        }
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

fn blocks(pack: &Path, native: &Path, tints: &Path) -> Value {
    let table: BTreeMap<String, Value> =
        serde_json::from_value(read_json(&native.join("block_properties_table.json")))
            .expect("native block properties");
    let mut colors: BTreeMap<String, u32> = table
        .iter()
        .filter_map(|(name, block)| Some((name.clone(), native_color(name, block)?)))
        .collect();
    let tints: BTreeMap<String, Vec<String>> =
        serde_json::from_value(read_json(tints)["tints"].take()).expect("map tints");
    colors.retain(|name, _| !tints.values().flatten().any(|tinted| tinted == name));
    for (name, color) in pack_colors(pack) {
        assert!(table.contains_key(&name), "pack block {name} is not native");
        colors.entry(name).or_insert(color);
    }
    let mut rows: BTreeMap<String, Value> = colors
        .iter()
        .map(|(name, color)| (name.clone(), json!({ "color": color })))
        .collect();
    let mut add = |name: &str, row: Value| {
        assert!(table.contains_key(name), "{name} is not a native block");
        assert!(
            rows.insert(name.to_owned(), row).is_none(),
            "{name} has two map colours"
        );
    };
    for name in table.keys().filter(|name| !colors.contains_key(*name)) {
        if let Some(pillar) = log_colors(name, &colors) {
            add(name, json!({ "pillar": pillar }));
        }
    }
    for (tint, names) in &tints {
        for name in names {
            add(name, json!({ "tint": tint }));
        }
    }
    json!(rows)
}

fn biomes(pack: &Path, native: &Path) -> Value {
    let ids: BTreeMap<String, u32> =
        serde_json::from_value(read_json(&native.join("biome_id_map.json")))
            .expect("native biome ids");
    let definitions = read_json(&native.join("biome_definitions.json"));
    let documents = PackStack::single_pack("bedrock-samples", pack)
        .resolve(Family::Biomes)
        .unwrap_or_else(|e| panic!("biomes: {e}"));
    let textures = pack.join("../resource_pack/textures/colormap");
    let map = |name: &str| Image::read(&textures.join(format!("{name}.png")));
    let (grass, foliage) = (map("grass"), map("foliage"));
    let (birch, evergreen, swamp) = (map("birch"), map("evergreen"), map("swamp_grass"));
    let mut rows = BTreeMap::new();
    for (name, id) in &ids {
        let definition = &definitions[name];
        let number = |field: &str| {
            definition[field]
                .as_f64()
                .unwrap_or_else(|| panic!("{name}: missing native {field}"))
        };
        let (temperature, downfall) = (number("temperature"), number("downfall"));
        let climate = |image: &Image| image.climate(temperature, downfall);
        let tints = documents.get(name).map_or(
            &Value::Null,
            |biome| &biome.body["components"]["minecraft:map_tints"],
        );
        let grass = match tints["grass"]["type"].as_str() {
            None => climate(&grass),
            Some("tint") => rgb(digits(&tints["grass"]["tint"], name), name),
            // The swamps' two greens, by a noise no source describes.
            Some("noise") => climate(&swamp),
            Some(other) => panic!("{name}: unknown grass tint {other}"),
        };
        let foliage = match &tints["foliage"] {
            Value::Null => climate(&foliage),
            color => rgb(digits(color, name), name),
        };
        let water = digits(&definition["mapWaterColor"], name);
        rows.insert(
            id.to_string(),
            json!({
                "grass": grass,
                "foliage": foliage,
                "birch": climate(&birch),
                "evergreen": climate(&evergreen),
                "water": rgb(&water[2..], name),
            }),
        );
    }
    json!(rows)
}

pub fn write(pack: &Path, native: &Path, tints: &Path, out: &Path) {
    let table = json!({
        "blocks": blocks(pack, native, tints),
        "biomes": biomes(pack, native),
    });
    std::fs::write(
        out.join("map_colors.json"),
        serde_json::to_vec(&table).expect("map colours serialize"),
    )
    .expect("map colour table");
}
