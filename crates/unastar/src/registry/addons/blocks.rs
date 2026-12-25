//! Blocks of behaviour packs: their states, what each state is to the game, and
//! the definition clients are sent in `StartGame`.
//!
//! The form of a definition is taken from the 98 data-driven blocks of BDS
//! 1.26.51, whose pack documents we have: the test makes all of them from their
//! documents, byte for byte. None of those declares states or traits, or has a
//! light, a friction or a name of its own: how these are written is from public
//! descriptions of the protocol, and provisional until session K1 shows them.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Map, Value};
use unastar_data::added::{
    Conductivity, MAX_BLOCK_STATES, NewBlock, OwnedValue, PlacementTraits, StateFacts,
};
use unastar_data::fire::Flammability;
use unastar_data::item_components::FormatVersion;
use unastar_data::light::BlockLight;
use unastar_data::map_colors::Paint;
use unastar_data::pistons::Movement;
use unastar_data::shapes::ShapeBox;
use unastar_packs::nbt::{Tag, encode_network_fields};
use unastar_rules::molang::eval::{self, MolangContext, Value as Answer};
use unastar_rules::molang::{self, BuiltinQuery, Expr, QueryContext, QueryId, QueryRegistry};

use super::items::{compound, creative_category, flag, text, texts};

/// The geometry of a full block, and the format versions from which on it is the new
/// one, a block's shape counts for whether it is solid, and a material has its third
/// bit.
const FULL_BLOCK: &str = "minecraft:geometry.full_block";
const FULL_BLOCK_CHANGED: FormatVersion = FormatVersion([1, 26, 0]);
const SOLID_BY_GEOMETRY: FormatVersion = FormatVersion([1, 21, 90]);
const ISOTROPIC_SINCE: FormatVersion = FormatVersion([1, 21, 110]);

/// The Molang of the definitions BDS 1.26.51 sends.
const MOLANG_VERSION: i32 = 13;
/// What `seconds_to_destroy` and `explosion_resistance` are without the
/// component. Provisional.
const UNSET_HARDNESS: f32 = 0.0;
const UNSET_RESISTANCE: f32 = 0.0;
/// The native resistance is a fifth of `explosion_resistance` (the 96 vanilla
/// slabs and stairs that have one).
const RESISTANCE_SCALE: f32 = 0.2;
/// Of a block no explosion breaks, as bedrock's.
const INDESTRUCTIBLE: f32 = 3_600_000.0;
/// The most values of one state.
const MAX_VALUES: usize = 16;
/// The most permutations, and how often their conditions are asked in all.
const MAX_PERMUTATIONS: usize = 1024;
const MAX_CHECKS: usize = 1 << 21;

/// Components of the server alone: no definition of BDS has them.
const UNTOLD: [&str; 8] = [
    "tags",
    "loot",
    "destructible_by_explosion",
    "flammable",
    "map_color",
    "movable",
    "instrument_sound",
    "chest_obstruction",
];

/// Components this server does nothing with, whether clients are told or not.
const WITHOUT_EFFECT: [&str; 6] = [
    "chest_obstruction",
    "connection_rule",
    "instrument_sound",
    "liquid_detection",
    "precipitation_interactions",
    "support",
];

/// A block a pack defines.
#[derive(Debug, Clone)]
pub(super) struct PackBlock {
    pub origin: String,
    /// Of its document: some defaults changed.
    version: FormatVersion,
    pub identifier: String,
    /// Its place in the creative inventory, and the group there.
    pub category: i32,
    pub group: String,
    description: Map<String, Value>,
    components: Map<String, Value>,
    permutations: Vec<Permutation>,
}

#[derive(Debug, Clone)]
struct Permutation {
    source: String,
    condition: Expr,
    components: Map<String, Value>,
}

fn object(value: Option<&Value>) -> Map<String, Value> {
    value
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// Reads one `minecraft:block` document.
pub(super) fn parse(origin: &str, document: &Value) -> Result<PackBlock, String> {
    let block = document
        .get("minecraft:block")
        .ok_or("not a minecraft:block document")?;
    let description = object(block.get("description"));
    let identifier = description
        .get("identifier")
        .and_then(Value::as_str)
        .ok_or("no description.identifier")?
        .to_owned();
    let menu = object(description.get("menu_category"));
    let word = |name: &str| menu.get(name).and_then(Value::as_str);
    let permutations = block.get("permutations").and_then(Value::as_array);
    let permutations = permutations.map(Vec::as_slice).unwrap_or_default();
    if permutations.len() > MAX_PERMUTATIONS {
        return Err(format!("more than {MAX_PERMUTATIONS} permutations"));
    }
    let permutations = permutations
        .iter()
        .map(|permutation| {
            let source = permutation
                .get("condition")
                .and_then(Value::as_str)
                .ok_or("a permutation without a condition")?;
            let mut condition = molang::parse(source)?;
            condition.bind(QueryRegistry::vanilla(), QueryContext::Runtime)?;
            Ok(Permutation {
                source: source.to_owned(),
                condition,
                components: object(permutation.get("components")),
            })
        })
        .collect::<Result<_, String>>()?;
    let version = document.get("format_version").and_then(Value::as_str);
    let version = version.ok_or("no format_version")?;
    Ok(PackBlock {
        origin: origin.to_owned(),
        version: FormatVersion::parse(version)
            .ok_or_else(|| format!("format_version is {version:?}"))?,
        identifier,
        category: creative_category(word("category").unwrap_or("none"))?,
        group: word("group").unwrap_or_default().to_owned(),
        components: object(block.get("components")),
        description,
        permutations,
    })
}

type Properties = Vec<(String, Vec<OwnedValue>)>;

/// The values of a state: a list, or a range of whole numbers.
fn values(name: &str, value: &Value) -> Result<Vec<OwnedValue>, String> {
    let bad = || format!("the values of state {name} are not numbers, texts or truths of one kind");
    let value = value.get("values").unwrap_or(value);
    let values = if let Some(list) = value.as_array() {
        list.iter()
            .map(|value| match value {
                Value::Bool(truth) => Some(OwnedValue::Byte((*truth).into())),
                Value::Number(number) => {
                    Some(OwnedValue::Int(i32::try_from(number.as_i64()?).ok()?))
                }
                Value::String(text) => Some(OwnedValue::Str(text.clone())),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(bad)?
    } else {
        let end = |name: &str| i32::try_from(value.get(name)?.as_i64()?).ok();
        let (min, max) = end("min").zip(end("max")).ok_or_else(bad)?;
        if max < min || i64::from(max) - i64::from(min) >= MAX_VALUES as i64 {
            return Err(format!("state {name} goes from {min} to {max}"));
        }
        (min..=max).map(OwnedValue::Int).collect()
    };
    let kind = values.first().map(std::mem::discriminant);
    if values.is_empty() || values.len() > MAX_VALUES {
        return Err(format!(
            "state {name} has {} values, not 1 to {MAX_VALUES}",
            values.len()
        ));
    }
    if values
        .iter()
        .any(|value| Some(std::mem::discriminant(value)) != kind)
    {
        return Err(bad());
    }
    Ok(values)
}

/// The states traits bring, with the default value first (provisional: the
/// first of vanilla blocks with the same state).
fn trait_values(state: &str) -> Option<Vec<OwnedValue>> {
    let words: &[&str] = match state {
        "minecraft:cardinal_direction" => &["south", "west", "north", "east"],
        "minecraft:facing_direction" | "minecraft:block_face" => {
            &["down", "up", "north", "south", "west", "east"]
        }
        "minecraft:vertical_half" => &["bottom", "top"],
        _ => return None,
    };
    Some(
        words
            .iter()
            .map(|word| OwnedValue::Str((*word).into()))
            .collect(),
    )
}

impl PackBlock {
    /// Its states: those it declares and those of its traits, by name.
    fn properties(&self) -> Result<(Properties, PlacementTraits), String> {
        let mut properties = BTreeMap::new();
        for (name, value) in object(self.description.get("states")) {
            if !name.contains(':') || name.starts_with("minecraft:") {
                return Err(format!("state {name} needs a namespace of its own"));
            }
            let values = values(&name, &value)?;
            // Longer ones fit neither a saved world nor the packets.
            let too_long = |text: &str| text.len() > super::MAX_NAME_BYTES;
            let long_value =
                |value: &OwnedValue| matches!(value, OwnedValue::Str(text) if too_long(text));
            if too_long(&name) || values.iter().any(long_value) {
                let name: String = name.chars().take(40).collect();
                return Err(format!(
                    "state {name}... has a name or a value of more than {} bytes",
                    super::MAX_NAME_BYTES
                ));
            }
            properties.insert(name, values);
        }
        let mut placement = PlacementTraits::default();
        for (name, body) in object(self.description.get("traits")) {
            if !matches!(
                name.as_str(),
                "minecraft:placement_direction" | "minecraft:placement_position"
            ) {
                return Err(format!("trait {name} is not supported"));
            }
            for state in enabled(&body) {
                let values = trait_values(state)
                    .ok_or_else(|| format!("{name} {state} is not supported"))?;
                properties.insert(state.to_owned(), values);
            }
            if let Some(offset) = body.get("y_rotation_offset") {
                placement.y_rotation_offset = number("y_rotation_offset", offset)?;
            }
        }
        let count = properties
            .values()
            .map(Vec::len)
            .try_fold(1, usize::checked_mul);
        if count.is_none_or(|count| count > MAX_BLOCK_STATES) {
            return Err(format!("more than {MAX_BLOCK_STATES} states"));
        }
        Ok((properties.into_iter().collect(), placement))
    }

    /// The block as the state tables take it; `number` is its legacy number in
    /// the definition.
    pub fn compile(&self, number: i32) -> Result<NewBlock, String> {
        let (properties, placement) = self.properties()?;
        let count: usize = properties.iter().map(|(_, values)| values.len()).product();
        if count * self.permutations.len() > MAX_CHECKS {
            return Err("too many states for so many permutations".into());
        }
        let mut states = Vec::with_capacity(count);
        let mut first = None;
        for index in 0..count {
            let components = self.components_of(&properties, index)?;
            states.push(facts(&components)?);
            first.get_or_insert(components);
        }
        let first = first.expect("a block has a state");
        // BDS says dirt of every new block, whatever its components say.
        let own = compound([("block_id", Tag::Int(number)), ("material", text("dirt"))]);
        Ok(NewBlock {
            identifier: self.identifier.clone(),
            tags: tags(&self.components)?,
            hardness: hardness(&first)?,
            resistance: resistance(&first)?,
            friction: match component(&first, "friction") {
                // The pack counts what is lost, the game what is kept.
                Some(value) => (1.0 - number_in("friction", value, 0.0, 0.9)?).clamp(0.0, 1.0),
                None => 0.6,
            },
            definition: self.definition(&properties, own)?,
            properties,
            states,
            placement,
        })
    }

    /// The components of the state `index`: its own, and over them those of
    /// each permutation whose condition holds, in order.
    fn components_of(
        &self,
        properties: &Properties,
        index: usize,
    ) -> Result<Map<String, Value>, String> {
        let mut values = Vec::with_capacity(properties.len());
        let mut rest = index;
        for (name, all) in properties.iter().rev() {
            values.push((name.as_str(), &all[rest % all.len()]));
            rest /= all.len();
        }
        let mut state = State { values };
        let mut components = self.components.clone();
        for permutation in &self.permutations {
            let holds = eval::evaluate(&permutation.condition, &mut state)
                .map_err(|error| format!("{}: {error}", permutation.source))?;
            if holds.truthy() {
                components.extend(permutation.components.clone());
            }
        }
        Ok(components)
    }

    /// The definition of the block in network NBT. `vanilla_data` is what BDS
    /// says of the block's place among all.
    fn definition(&self, properties: &Properties, vanilla_data: Tag) -> Result<Vec<u8>, String> {
        let menu = object(self.description.get("menu_category"));
        let word =
            |name: &str, unset: &str| text(menu.get(name).and_then(Value::as_str).unwrap_or(unset));
        let hidden = menu.get("is_hidden_in_commands") == Some(&Value::Bool(true));
        let mut fields = BTreeMap::from([
            ("components".into(), told(&self.components, self.version)?),
            (
                "menu_category".into(),
                compound([
                    ("category", word("category", "none")),
                    ("group", word("group", "")),
                    ("is_hidden_in_commands", flag(hidden)),
                ]),
            ),
            ("molangVersion".into(), Tag::Int(MOLANG_VERSION)),
            ("vanilla_block_data".into(), vanilla_data),
        ]);
        let tags = tags(&self.components)?;
        if !tags.is_empty() {
            fields.insert("blockTags".into(), texts(&tags));
        }
        let mut permutations = Vec::new();
        for permutation in &self.permutations {
            let components = told(&permutation.components, self.version)?;
            // One that only the server needs is not sent.
            if components
                .as_compound()
                .is_some_and(|told| !told.is_empty())
            {
                permutations.push(compound([
                    ("components", components),
                    ("condition", text(&permutation.source)),
                ]));
            }
        }
        if !permutations.is_empty() {
            fields.insert("permutations".into(), Tag::List(permutations));
        }
        let traits = object(self.description.get("traits"));
        let declared: Vec<Tag> = properties
            .iter()
            .filter(|(name, _)| !name.starts_with("minecraft:"))
            .map(|(name, values)| {
                let values = values.iter().map(|value| match value {
                    OwnedValue::Byte(byte) => Tag::Byte(*byte as i8),
                    OwnedValue::Int(int) => Tag::Int(*int),
                    OwnedValue::Str(value) => text(value),
                });
                compound([("enum", Tag::List(values.collect())), ("name", text(name))])
            })
            .collect();
        if !declared.is_empty() {
            fields.insert("properties".into(), Tag::List(declared));
        }
        if !traits.is_empty() {
            let traits = traits
                .iter()
                .map(|(name, body)| {
                    // Every state the trait has, on or off (BDS 1.26.51).
                    let known: &[&str] = match name.as_str() {
                        "minecraft:placement_direction" => &[
                            "cardinal_direction",
                            "corner_and_cardinal_direction",
                            "facing_direction",
                            "sixteen_way_rotation",
                        ],
                        "minecraft:placement_position" => &["block_face", "vertical_half"],
                        _ => &[],
                    };
                    let on = enabled(body)
                        .map(|state| (state.trim_start_matches("minecraft:").into(), flag(true)));
                    let states: BTreeMap<String, Tag> = known
                        .iter()
                        .map(|state| ((*state).to_owned(), flag(false)))
                        .chain(on)
                        .collect();
                    let mut fields = BTreeMap::from([
                        ("enabled_states".into(), Tag::Compound(states)),
                        ("name".into(), text(name)),
                    ]);
                    if name == "minecraft:placement_direction" {
                        let offset = body.get("y_rotation_offset");
                        let offset = offset.map_or(Ok(0.0), |v| number("y_rotation_offset", v))?;
                        fields.insert("y_rotation_offset".into(), Tag::Float(offset));
                        fields.insert("blocks_to_corner_with".into(), Tag::List(Vec::new()));
                    }
                    Ok(Tag::Compound(fields))
                })
                .collect::<Result<_, String>>()?;
            fields.insert("traits".into(), Tag::List(traits));
        }
        let fields = encode_network_fields(&fields).map_err(|error| error.to_string())?;
        Ok([&[10, 0][..], &fields, &[0]].concat())
    }

    /// Components clients are not told of though they may need to be.
    pub fn untold(&self) -> Vec<String> {
        let all = self.permutations.iter().map(|p| &p.components);
        let names = all.chain([&self.components]).flat_map(|c| c.keys());
        let mut untold: Vec<String> = names
            .filter(|name| {
                let short = name.trim_start_matches("minecraft:");
                let tag = name.starts_with("tag:");
                !tag && !UNTOLD.contains(&short) && !TOLD.contains(&short)
            })
            .cloned()
            .collect();
        untold.sort();
        untold.dedup();
        untold
    }

    /// Components, and members of them, that change nothing on this server.
    pub fn without_effect(&self) -> Vec<String> {
        let all = self.permutations.iter().map(|p| &p.components);
        let mut found = Vec::new();
        for components in all.chain([&self.components]) {
            for (name, value) in components {
                let short = name.trim_start_matches("minecraft:");
                if WITHOUT_EFFECT.contains(&short) {
                    found.push(name.clone());
                }
                let member = match short {
                    "movable" => "sticky",
                    "destructible_by_mining" => "item_specific_speeds",
                    _ => continue,
                };
                if value.get(member).is_some_and(|value| value != "none") {
                    found.push(format!("{member} of {name}"));
                }
            }
        }
        found.sort();
        found.dedup();
        found
    }
}

fn enabled(body: &Value) -> impl Iterator<Item = &str> {
    let states = body.get("enabled_states").and_then(Value::as_array);
    states.into_iter().flatten().filter_map(Value::as_str)
}

/// The state a condition is asked of.
struct State<'a> {
    values: Vec<(&'a str, &'a OwnedValue)>,
}

impl MolangContext for State<'_> {
    fn query(&mut self, id: QueryId, args: &[Answer]) -> Option<Answer> {
        if BuiltinQuery::from_id(id) != Some(BuiltinQuery::BlockState) {
            return None;
        }
        let [Answer::Str(name)] = args else {
            return None;
        };
        let (_, value) = self.values.iter().find(|(known, _)| *known == &**name)?;
        Some(match value {
            OwnedValue::Byte(byte) => Answer::Num((*byte).into()),
            OwnedValue::Int(int) => Answer::Num(*int as f32),
            OwnedValue::Str(text) => Answer::Str(Arc::from(text.as_str())),
        })
    }
    fn variable(&self, _: &str) -> Option<Answer> {
        None
    }
    fn set_variable(&mut self, _: &str, _: Answer) {}
    fn context(&self, _: &str) -> Option<Answer> {
        None
    }
    fn this(&self) -> Answer {
        Answer::Num(0.0)
    }
    fn enter(&mut self, _: u64) -> bool {
        false
    }
    fn leave(&mut self) {}
    fn random(&mut self) -> f32 {
        0.0
    }
}

fn component<'a>(components: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    components.get(&format!("minecraft:{name}"))
}

fn number(name: &str, value: &Value) -> Result<f32, String> {
    let number = value.as_f64().map(|number| number as f32);
    number
        .filter(|number| number.is_finite())
        .ok_or_else(|| format!("{name} is {value}, not a number"))
}

fn number_in(name: &str, value: &Value, least: f32, most: f32) -> Result<f32, String> {
    let number = number(name, value)?;
    if !(least..=most).contains(&number) {
        return Err(format!("{name} is {number}, not {least} to {most}"));
    }
    Ok(number)
}

/// `value` itself, or the member `name` of it.
fn inner<'a>(value: &'a Value, name: &str) -> &'a Value {
    value.get(name).unwrap_or(value)
}

fn tags(components: &Map<String, Value>) -> Result<Vec<String>, String> {
    // Before 1.26 a tag was a component of its own, `tag:<name>`.
    let old = components
        .keys()
        .filter_map(|name| name.strip_prefix("tag:"));
    let mut tags: Vec<String> = old.map(str::to_owned).collect();
    if let Some(list) = component(components, "tags") {
        let list = list.as_array().ok_or("minecraft:tags is not a list")?;
        for tag in list {
            tags.push(tag.as_str().ok_or("a tag is not a text")?.to_owned());
        }
    }
    Ok(tags)
}

/// Seconds to mine it by hand; negative when nobody can.
fn hardness(components: &Map<String, Value>) -> Result<f32, String> {
    match component(components, "destructible_by_mining") {
        None | Some(Value::Bool(true)) => Ok(UNSET_HARDNESS),
        Some(Value::Bool(false)) => Ok(-1.0),
        Some(value) => {
            let seconds = inner(value, "seconds_to_destroy");
            number_in("seconds_to_destroy", seconds, 0.0, 1_000_000.0)
        }
    }
}

fn resistance(components: &Map<String, Value>) -> Result<f32, String> {
    match component(components, "destructible_by_explosion") {
        None | Some(Value::Bool(true)) => Ok(UNSET_RESISTANCE),
        Some(Value::Bool(false)) => Ok(INDESTRUCTIBLE),
        Some(value) => {
            let resistance = inner(value, "explosion_resistance");
            let resistance = number_in("explosion_resistance", resistance, 0.0, 1e9)?;
            Ok(resistance * RESISTANCE_SCALE)
        }
    }
}

/// Three numbers of `box_`.
fn three(name: &str, value: Option<&Value>, unset: [f32; 3]) -> Result<[f32; 3], String> {
    let Some(value) = value else { return Ok(unset) };
    let list = value.as_array().filter(|list| list.len() == 3);
    let list = list.ok_or_else(|| format!("{name} is not three numbers"))?;
    let at = |index: usize| number_in(name, &list[index], -64.0, 64.0);
    Ok([at(0)?, at(1)?, at(2)?])
}

/// A box as a component writes it, in sixteenths of a block around the middle of the
/// floor: origin and size.
type WrittenBox = ([f32; 3], [f32; 3]);

/// The boxes of a collision or selection box component.
fn boxes(name: &str, value: Option<&Value>) -> Result<Vec<WrittenBox>, String> {
    const ORIGIN: [f32; 3] = [-8.0, 0.0, -8.0];
    const SIZE: [f32; 3] = [16.0; 3];
    let one = |value: &Value| -> Result<_, String> {
        let origin = three(name, value.get("origin"), ORIGIN)?;
        let size = three(name, value.get("size"), SIZE)?;
        if size.iter().any(|side| *side < 0.0) {
            return Err(format!("{name} has a size below 0"));
        }
        Ok((origin, size))
    };
    match value {
        None | Some(Value::Bool(true)) => Ok(vec![(ORIGIN, SIZE)]),
        Some(Value::Bool(false)) => Ok(Vec::new()),
        Some(Value::Array(list)) if list.len() > 16 => Err(format!("{name} has over 16 boxes")),
        Some(Value::Array(list)) => list.iter().map(one).collect(),
        Some(value) => Ok(vec![one(value)?]),
    }
}

fn shape(name: &str, value: Option<&Value>) -> Result<Vec<ShapeBox>, String> {
    let boxes = boxes(name, value)?.into_iter().map(|(origin, size)| {
        let [x, y, z] = [origin[0] + 8.0, origin[1], origin[2] + 8.0];
        [x, y, z, x + size[0], y + size[1], z + size[2]].map(|side| side / 16.0)
    });
    Ok(boxes.collect())
}

/// What a state with these components is to the game.
fn facts(components: &Map<String, Value>) -> Result<StateFacts, String> {
    let get = |name: &str| component(components, name);
    let light = |name: &'static str, unset: u8| match get(name) {
        Some(value) => number_in(name, value, 0.0, 15.0).map(|light| light as u8),
        None => Ok(unset),
    };
    let collision = shape("minecraft:collision_box", get("collision_box"))?;
    let odds = |value: &Value, name: &str, unset: u8| match value.get(name) {
        Some(odds) => number_in(name, odds, 0.0, 65_535.0).map(|odds| odds.min(255.0) as u8),
        None => Ok(unset),
    };
    let flammability = match get("flammable") {
        None | Some(Value::Bool(false)) => Flammability::default(),
        Some(value) => Flammability {
            // The published defaults, those of planks.
            catch: odds(value, "catch_chance_modifier", 5)?,
            burn: odds(value, "destroy_chance_modifier", 20)?,
            lava: value.get("lava_flammable").and_then(Value::as_str) == Some("always"),
        },
    };
    let paint = match get("map_color").map(|value| inner(value, "color")) {
        Some(Value::String(color)) => {
            let digits = color.strip_prefix('#').filter(|digits| digits.len() == 6);
            let color = digits.and_then(|digits| u32::from_str_radix(digits, 16).ok());
            Paint::Color(color.ok_or("minecraft:map_color is not #rrggbb")?)
        }
        _ => Paint::Clear,
    };
    let movement = match get("movable").map(|value| inner(value, "movement_type")) {
        // Provisional: what the published text calls the default.
        None => Movement::PushPull,
        Some(kind) => match kind.as_str() {
            Some("push_pull") => Movement::PushPull,
            Some("push") => Movement::PushOnly,
            Some("popped") => Movement::Breaks,
            Some("immovable") => Movement::Immovable,
            _ => return Err(format!("minecraft:movable has no movement_type {kind}")),
        },
    };
    let loot = match get("loot") {
        Some(Value::String(path)) => {
            let table = path.strip_prefix("loot_tables/").unwrap_or(path);
            Some(table.trim_end_matches(".json").to_owned())
        }
        Some(_) => return Err("minecraft:loot is not the path of a table".into()),
        None => None,
    };
    let redstone = match get("redstone_conductivity") {
        Some(value) => {
            let truth = |name: &str, unset: bool| match value.get(name) {
                None => Ok(unset),
                Some(value) => value
                    .as_bool()
                    .ok_or_else(|| format!("{name} is {value}, not true or false")),
            };
            let unset = Conductivity::default();
            Conductivity {
                conductor: truth("redstone_conductor", unset.conductor)?,
                steps_down: truth("allows_wire_to_step_down", unset.steps_down)?,
            }
        }
        None => Conductivity::default(),
    };
    Ok(StateFacts {
        redstone,
        replaceable: get("replaceable").is_some_and(|value| value != &Value::Bool(false)),
        light: BlockLight {
            emission: light("light_emission", 0)?,
            // The published default: a block lets no light through.
            dampening: light("light_dampening", 15)?,
        },
        outline: shape("minecraft:selection_box", get("selection_box"))?,
        collision,
        flammability,
        paint,
        movement,
        loot,
    })
}

/// The components a definition has.
const TOLD: [&str; 18] = [
    "collision_box",
    "connection_rule",
    "destructible_by_mining",
    "destruction_particles",
    "display_name",
    "friction",
    "geometry",
    "light_dampening",
    "light_emission",
    "liquid_detection",
    "material_instances",
    "precipitation_interactions",
    "redstone_conductivity",
    "replaceable",
    "selection_box",
    "support",
    "transformation",
    "unit_cube",
];

fn told(components: &Map<String, Value>, version: FormatVersion) -> Result<Tag, String> {
    let mut told = BTreeMap::new();
    for (name, value) in components {
        let short = name.trim_start_matches("minecraft:");
        if TOLD.contains(&short)
            && let Some(tag) =
                tell(short, value, version).map_err(|error| format!("{name}: {error}"))?
        {
            told.insert(format!("minecraft:{short}"), tag);
        }
    }
    Ok(Tag::Compound(told))
}

fn word(value: &Value, name: &str, unset: &str) -> Tag {
    text(value.get(name).and_then(Value::as_str).unwrap_or(unset))
}

fn truth(value: &Value, name: &str, unset: bool) -> Tag {
    flag(value.get(name).and_then(Value::as_bool).unwrap_or(unset))
}

fn floats(numbers: [f32; 3]) -> Tag {
    Tag::List(numbers.map(Tag::Float).to_vec())
}

/// One component as BDS sends it.
fn tell(name: &str, value: &Value, version: FormatVersion) -> Result<Option<Tag>, String> {
    let list = |member: &str| value.get(member).and_then(Value::as_array);
    Ok(Some(match name {
        "collision_box" => {
            let boxes = boxes(name, Some(value))?;
            let enabled = !boxes.is_empty();
            let boxes = boxes.into_iter().map(|([x, y, z], [dx, dy, dz])| {
                let (x, z) = (x + 8.0, z + 8.0);
                compound([
                    ("maxX", Tag::Float(x + dx)),
                    ("maxY", Tag::Float(y + dy)),
                    ("maxZ", Tag::Float(z + dz)),
                    ("minX", Tag::Float(x)),
                    ("minY", Tag::Float(y)),
                    ("minZ", Tag::Float(z)),
                ])
            });
            compound([
                ("boxes", Tag::List(boxes.collect())),
                ("enabled", flag(enabled)),
            ])
        }
        "selection_box" => {
            let all = boxes(name, Some(value))?;
            let (origin, size) = all.first().copied().unwrap_or_default();
            compound([
                ("enabled", flag(!all.is_empty())),
                ("origin", floats(origin)),
                ("size", floats(size)),
            ])
        }
        "destructible_by_mining" => match value {
            Value::Bool(true) => return Ok(None),
            Value::Bool(false) => compound([("value", Tag::Float(-1.0))]),
            value => {
                let seconds = number(name, inner(value, "seconds_to_destroy"))?;
                compound([("value", Tag::Float(seconds))])
            }
        },
        "connection_rule" => {
            let sides = ["south", "north", "east", "west"].map(text).to_vec();
            compound([
                (
                    "accepts_connections_from",
                    word(value, "accepts_connections_from", "all"),
                ),
                ("enabled_directions", Tag::List(sides)),
            ])
        }
        "destruction_particles" => {
            let count = value.get("particle_count").and_then(Value::as_i64);
            let count = i32::try_from(count.unwrap_or(100)).map_err(|error| error.to_string())?;
            compound([
                ("particle_count", Tag::Int(count)),
                ("texture", word(value, "texture", "")),
                ("tint_method", word(value, "tint_method", "none")),
            ])
        }
        "geometry" => {
            let identifier = value.as_str().map(text);
            let identifier = identifier.unwrap_or_else(|| word(value, "identifier", ""));
            // Measured (`data/measured/packs.json`, `versions`): the game's
            // full block changed in 1.26, and older documents keep the old one.
            let old = version < FULL_BLOCK_CHANGED && identifier == text(FULL_BLOCK);
            let identifier = if old {
                text(&format!("{FULL_BLOCK}_v1"))
            } else {
                identifier
            };
            let bones = object(value.get("bone_visibility"));
            let bones = bones.into_iter().map(|(bone, shown)| {
                let shown = match shown {
                    Value::Bool(shown) => flag(shown),
                    shown => text(shown.as_str().unwrap_or_default()),
                };
                (bone, shown)
            });
            compound([
                ("bone_visibility", Tag::Compound(bones.collect())),
                ("culling", word(value, "culling", "")),
                (
                    "culling_layer",
                    word(value, "culling_layer", "minecraft:culling_layer.undefined"),
                ),
                ("culling_shape", word(value, "culling_shape", "")),
                ("identifier", identifier),
                (
                    "ignoreGeometryForIsSolid",
                    flag(version < SOLID_BY_GEOMETRY),
                ),
                ("isV1Fullblock", flag(old)),
                ("needsLegacyTopRotation", flag(false)),
                ("useBlockTypeLightAbsorption", flag(false)),
                ("uv_lock", truth(value, "uv_lock", false)),
            ])
        }
        "material_instances" => {
            let instances = value.as_object().ok_or("not an object")?;
            let bools = if version < ISOTROPIC_SINCE { 1 } else { 5 };
            let mut materials = BTreeMap::new();
            let mut mappings = BTreeMap::new();
            for (face, material) in instances {
                if let Some(other) = material.as_str() {
                    mappings.insert(face.clone(), text(other));
                    continue;
                }
                let shade = material.get("ambient_occlusion");
                let shade = match shade {
                    None | Some(Value::Bool(true)) => 1.0,
                    Some(Value::Bool(false)) => 0.0,
                    Some(shade) => number("ambient_occlusion", shade)?,
                };
                materials.insert(
                    face.clone(),
                    compound([
                        ("ambient_occlusion", Tag::Float(shade)),
                        // Only seen with the defaults of `face_dimming` and `isotropic`.
                        ("packed_bools", Tag::Byte(bools)),
                        ("render_method", word(material, "render_method", "opaque")),
                        ("texture", word(material, "texture", "")),
                        ("tint_method", word(material, "tint_method", "none")),
                    ]),
                );
            }
            compound([
                ("mappings", Tag::Compound(mappings)),
                ("materials", Tag::Compound(materials)),
            ])
        }
        "liquid_detection" => {
            let rules = list("detection_rules").into_iter().flatten().map(|rule| {
                let stops = rule.get("stops_liquid_flowing_from_direction");
                let stops = stops.and_then(Value::as_array).into_iter().flatten();
                // One bit a side; only seen as none.
                let stops = stops.filter_map(Value::as_str).fold(0, |bits, side| {
                    let sides = ["down", "up", "north", "south", "west", "east"];
                    let bit = sides.iter().position(|known| *known == side);
                    bits | bit.map_or(0, |bit| 1 << bit)
                });
                compound([
                    ("canContainLiquid", truth(rule, "can_contain_liquid", false)),
                    ("liquidType", word(rule, "liquid_type", "water")),
                    (
                        "onLiquidTouches",
                        word(rule, "on_liquid_touches", "blocking"),
                    ),
                    ("stopsLiquidFromDirection", Tag::Byte(stops)),
                    (
                        "use_liquid_clipping",
                        truth(rule, "use_liquid_clipping", false),
                    ),
                ])
            });
            compound([("detectionRules", Tag::List(rules.collect()))])
        }
        "precipitation_interactions" => compound([(
            "precipitation_behavior",
            word(value, "precipitation_behavior", "obstruct_rain"),
        )]),
        "redstone_conductivity" => compound([
            (
                "allowsWireToStepDown",
                truth(value, "allows_wire_to_step_down", true),
            ),
            (
                "redstoneConductor",
                truth(value, "redstone_conductor", false),
            ),
        ]),
        "support" => compound([("shape", word(value, "shape", ""))]),
        "transformation" => transformation(value)?,
        "replaceable" | "unit_cube" => compound([]),
        // From here on no vanilla block shows the form.
        "display_name" => compound([("value", text(value.as_str().ok_or("not a text")?))]),
        "friction" => compound([("value", Tag::Float(number(name, value)?))]),
        "light_emission" => {
            let light = number_in(name, value, 0.0, 15.0)? as i8;
            compound([("emission", Tag::Byte(light))])
        }
        "light_dampening" => {
            let light = number_in(name, value, 0.0, 15.0)? as i8;
            compound([("lightLevel", Tag::Byte(light))])
        }
        _ => return Ok(None),
    }))
}

fn transformation(value: &Value) -> Result<Tag, String> {
    let rotation = three3(value, "rotation", 0.0)?;
    if rotation.iter().any(|degrees| degrees % 90.0 != 0.0) {
        return Err("a rotation is a multiple of 90".into());
    }
    let turns = rotation.map(|degrees| Tag::Int((degrees / 90.0).rem_euclid(4.0) as i32));
    let scale = three3(value, "scale", 1.0)?.map(Tag::Float);
    let translation = three3(value, "translation", 0.0)?.map(Tag::Float);
    let rotation_pivot = three3(value, "rotation_pivot", 0.0)?.map(Tag::Float);
    let scale_pivot = three3(value, "scale_pivot", 0.0)?.map(Tag::Float);
    let mut fields = BTreeMap::new();
    for (names, tags) in [
        (["RX", "RY", "RZ"], turns),
        (["RXP", "RYP", "RZP"], rotation_pivot),
        (["SX", "SY", "SZ"], scale),
        (["SXP", "SYP", "SZP"], scale_pivot),
        (["TX", "TY", "TZ"], translation),
    ] {
        fields.extend(names.map(str::to_owned).into_iter().zip(tags));
    }
    fields.insert("hasJsonVersionBeforeValidation".into(), flag(false));
    Ok(Tag::Compound(fields))
}

/// The member `name`: three numbers, or `unset` thrice.
fn three3(value: &Value, name: &str, unset: f32) -> Result<[f32; 3], String> {
    let Some(value) = value.get(name) else {
        return Ok([unset; 3]);
    };
    let list = value.as_array().filter(|list| list.len() == 3);
    let list = list.ok_or_else(|| format!("{name} is not three numbers"))?;
    let at = |index: usize| number_in(name, &list[index], -36_000.0, 36_000.0);
    Ok([at(0)?, at(1)?, at(2)?])
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const FULL: ShapeBox = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];

    /// JSON as the vanilla data of a block is sent: truths as bytes.
    fn plain(value: &Value) -> Tag {
        match value {
            Value::Bool(truth) => flag(*truth),
            Value::String(value) => text(value),
            Value::Number(number) if number.is_i64() => Tag::Int(number.as_i64().unwrap() as i32),
            Value::Number(number) => Tag::Float(number.as_f64().unwrap() as f32),
            Value::Object(fields) => Tag::Compound(
                fields
                    .iter()
                    .map(|(name, value)| (name.clone(), plain(value)))
                    .collect(),
            ),
            other => panic!("{other}"),
        }
    }

    /// What BDS sends of `internal_vanilla_data`: the kind of the block beside
    /// what it says of itself.
    fn vanilla_data(description: &Map<String, Value>) -> Tag {
        let mut data = description["internal_vanilla_data"]
            .as_object()
            .unwrap()
            .clone();
        let kinds = data.remove("block_archetype").unwrap();
        let (kind, body) = kinds.as_object().unwrap().iter().next().unwrap();
        let Tag::Compound(mut archetype) = plain(body) else {
            panic!()
        };
        archetype.insert("type".into(), text(kind));
        let Tag::Compound(mut data) = plain(&Value::Object(data)) else {
            panic!()
        };
        data.insert("block_archetype".into(), Tag::Compound(archetype));
        Tag::Compound(data)
    }

    /// Every data-driven block of BDS 1.26.51, defined from its pack document,
    /// is what BDS sends in `StartGame`.
    #[test]
    fn vanilla_blocks_are_defined_as_bds_1_26_51_defines_them() {
        let folder = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../unastar-data/data/vanilla_bp/behavior_pack/blocks"
        );
        let mut made = 0;
        for file in std::fs::read_dir(folder).unwrap() {
            let path = file.unwrap().path();
            let origin = path.display().to_string();
            let bytes = std::fs::read(&path).unwrap();
            let document = unastar_packs::json::parse(&origin, &bytes).unwrap();
            let block = parse(&origin, &document).unwrap();
            let native = unastar_data::blocks::get(&block.identifier).unwrap();
            let own = vanilla_data(&block.description);
            let ours = block.definition(&Vec::new(), own).unwrap();
            assert_eq!(Some(ours.as_slice()), native.server_definition, "{origin}");
            assert_eq!(block.untold(), Vec::<String>::new(), "{origin}");
            made += 1;
        }
        assert_eq!(made, 98);
    }

    fn marble() -> Value {
        json!({"format_version": "1.21.100", "minecraft:block": {
            "description": {"identifier": "ours:marble",
                "states": {"ours:size": {"values": {"min": 0, "max": 3}}, "ours:lit": [false, true]},
                "traits": {"minecraft:placement_direction": {
                    "enabled_states": ["minecraft:cardinal_direction"], "y_rotation_offset": 180}}},
            "components": {
                "minecraft:destructible_by_mining": {"seconds_to_destroy": 2.5},
                "minecraft:destructible_by_explosion": {"explosion_resistance": 30},
                "minecraft:light_emission": 7,
                "minecraft:loot": "loot_tables/marble.json",
                "minecraft:collision_box": {"origin": [-8, 0, -8], "size": [16, 8, 16]}},
            "permutations": [
                {"condition": "q.block_state('ours:lit')", "components": {"minecraft:light_emission": 15}},
                {"condition": "q.block_state('ours:size') >= 2 && !q.block_state('ours:lit')",
                 "components": {"minecraft:collision_box": false}}]
        }})
    }

    #[test]
    fn permutations_lie_over_the_components_of_their_states() {
        let block = parse("p", &marble()).unwrap().compile(10_000).unwrap();
        // Four directions, two truths and four sizes, by name.
        assert_eq!(block.states.len(), 32);
        let names: Vec<&str> = block.properties.iter().map(|(name, _)| &**name).collect();
        let expected = ["minecraft:cardinal_direction", "ours:lit", "ours:size"];
        assert_eq!(names, expected);
        assert_eq!((block.hardness, block.resistance), (2.5, 6.0));
        assert_eq!(block.placement.y_rotation_offset, 180.0);
        let at = |lit: usize, size: usize| &block.states[lit * 4 + size];
        assert_eq!(at(0, 0).light.emission, 7);
        assert_eq!(at(1, 0).light.emission, 15);
        assert_eq!(at(0, 1).collision, [[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]]);
        assert!(at(0, 2).collision.is_empty());
        assert!(!at(1, 2).collision.is_empty());
        assert_eq!(at(1, 3).loot.as_deref(), Some("marble"));
        assert_eq!(at(0, 0).outline, [FULL]);
    }

    #[test]
    fn blocks_the_game_cannot_have_are_refused() {
        let refuse = |path: &str, value: Value| {
            let mut document = marble();
            *document.pointer_mut(path).unwrap() = value;
            parse("p", &document)
                .and_then(|block| block.compile(1).map(|_| ()))
                .expect_err(path)
        };
        let block = "/minecraft:block";
        let of = |path: &str| format!("{block}/{path}");
        refuse(
            &of("description/states/ours:size/values"),
            json!({"min": 0, "max": 99}),
        );
        refuse(&of("description/states/ours:lit"), json!([false, 1]));
        refuse(&of("description/states/ours:lit"), json!([]));
        refuse(&of("description/states"), json!({"minecraft:own": [1]}));
        let states: Map<String, Value> = (0..5)
            .map(|n| {
                (
                    format!("ours:s{n}"),
                    json!({"values": {"min": 0, "max": 15}}),
                )
            })
            .collect();
        let error = refuse(&of("description/states"), Value::Object(states));
        assert!(error.contains("states"), "{error}");
        refuse(&of("permutations/0/condition"), json!("q.no_such_query"));
        refuse(&of("permutations/0/condition"), json!("((("));
        refuse(
            &of("permutations/0/condition"),
            json!("(".repeat(100_000) + "1"),
        );
        let long = "x".repeat(70_000);
        refuse(
            &of("description/states"),
            json!({ (format!("ours:{long}")): [1] }),
        );
        refuse(&of("description/states/ours:lit"), json!(["short", long]));
        refuse(
            &of("components"),
            json!({"minecraft:movable": {"movement_type": "sideways"}}),
        );
        refuse(&of("components/minecraft:light_emission"), json!(16));
        refuse(
            &of("components/minecraft:collision_box"),
            json!({"size": [1, 2]}),
        );
        refuse(
            &of("components/minecraft:collision_box"),
            json!({"size": [1, 2, 1e30]}),
        );
        refuse(
            &of("components/minecraft:destructible_by_mining"),
            json!({"seconds_to_destroy": -3}),
        );
    }
}
