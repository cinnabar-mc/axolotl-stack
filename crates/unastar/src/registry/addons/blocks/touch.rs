//! What a pack's block does to what is beside, on and in it: liquids, rain and snow,
//! fences, torches, note blocks, chests and pistons, and how fast an item mines it.
//!
//! What each component means is Mojang's published description of it. None of it was
//! measured on BDS for a block of a pack (session K1), so where the text leaves a choice
//! ours is provisional; the parity row names each.

use serde_json::{Map, Value};
use unastar_data::added::{Asked, AskedTags, ChestBelow, Connects, Notes, Rain, StateFacts};
use unastar_data::blocks::StateValue;
use unastar_data::liquids::{Holds, LiquidBlock, Reaction};
use unastar_data::pistons::Movement;

use super::{component, number, number_in};

/// The bits of `stops_liquid_flowing_from_direction`.
const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
/// The sides of [`Holds::Sides`] among [`FACES`].
const FLOWS: [usize; 4] = [4, 5, 2, 3];
/// The instruments, numbered as BDS 1.26.51's own schema lists them.
const INSTRUMENTS: [&str; 26] = [
    "harp",
    "bd",
    "snare",
    "hat",
    "bassattack",
    "flute",
    "bell",
    "guitar",
    "chime",
    "xylophone",
    "iron_xylophone",
    "cow_bell",
    "didgeridoo",
    "bit",
    "banjo",
    "pling",
    "trumpet",
    "trumpet_exposed",
    "trumpet_weathered",
    "trumpet_oxidized",
    "zombie",
    "skeleton",
    "creeper",
    "enderdragon",
    "witherskeleton",
    "piglin",
];
/// The most items `item_specific_speeds` lists (ours).
const MAX_SPEEDS: usize = 256;
/// The vanilla blocks whose shape `minecraft:support` names. The stairs have the states
/// a pack's need for it.
const CUBE: &str = "minecraft:stone";
const FENCE: &str = "minecraft:oak_fence";
const STAIR: &str = "minecraft:black_concrete_stairs";

type Components = Map<String, Value>;

/// Adds to `facts` what the components of a state say of its surroundings. `state` is
/// the word one of its states has.
pub(super) fn add<'a>(
    facts: &mut StateFacts,
    components: &Components,
    state: &dyn Fn(&str) -> Option<&'a str>,
) -> Result<(), String> {
    let get = |name: &str| component(components, name);
    if let Some(value) = get("liquid_detection") {
        liquid(facts, value)?;
    }
    if let Some(value) = get("precipitation_interactions") {
        facts.rain = match word(value, "precipitation_behavior")? {
            None | Some("obstruct_rain_accumulate_snow") => Rain::Stops { snow: true },
            Some("obstruct_rain") => Rain::Stops { snow: false },
            // Snow that fills a block is not built: it falls through it.
            Some("none" | "snowlogging") => Rain::Passes,
            Some(other) => return Err(format!("there is no precipitation_behavior {other:?}")),
        };
    }
    facts.holds_as = Some(holds_as(get("support"), state)?);
    if let Some(value) = get("connection_rule") {
        let on = enabled_directions(value)?;
        let (any, only_fences) = match word(value, "accepts_connections_from")? {
            None | Some("all") => (true, false),
            Some("only_fences") => (true, true),
            Some("none") => (false, false),
            Some(other) => return Err(format!("no accepts_connections_from is {other:?}")),
        };
        facts.connects = Some(Connects {
            sides: ["north", "east", "south", "west"].map(|side| any && on.contains(&side)),
            only_fences,
        });
    }
    if let Some(value) = get("instrument_sound") {
        facts.notes = Notes {
            on: instrument(value, "up")?,
            under: instrument(value, "down")?.flatten(),
        };
    }
    if let Some(value) = get("chest_obstruction") {
        facts.chest = match word(value, "obstruction_rule")? {
            None | Some("shape") => ChestBelow::ByShape,
            Some("always") => ChestBelow::Stays,
            Some("never") => ChestBelow::Opens,
            Some(other) => return Err(format!("there is no obstruction_rule {other:?}")),
        };
    }
    if let Some(value) = get("movable") {
        facts.sticky = match word(value, "sticky")? {
            None | Some("none") => false,
            // "This will only work with the movement_type push_pull."
            Some("same") => facts.movement == Movement::PushPull,
            Some(other) => return Err(format!("minecraft:movable is not sticky as {other:?}")),
        };
    }
    Ok(())
}

/// The text `name` of `value`, if it has one.
fn word<'a>(value: &'a Value, name: &str) -> Result<Option<&'a str>, String> {
    let Some(word) = value.get(name) else {
        return Ok(None);
    };
    let word = word.as_str();
    word.map(Some)
        .ok_or_else(|| format!("{name} is not a text"))
}

/// The directions `value` enables: all, if it does not say.
pub(super) fn enabled_directions(value: &Value) -> Result<Vec<&str>, String> {
    let Some(sides) = value.get("enabled_directions") else {
        return Ok(vec!["north", "east", "south", "west"]);
    };
    let sides = sides.as_array().into_iter().flatten();
    let known = |side: &&str| matches!(*side, "north" | "east" | "south" | "west");
    sides
        .map(|side| side.as_str().filter(known))
        .collect::<Option<_>>()
        .ok_or_else(|| "enabled_directions names something else than north to west".into())
}

/// The rule for water: "if multiple are specified, the first will be used".
fn liquid(facts: &mut StateFacts, value: &Value) -> Result<(), String> {
    let rules = value.get("detection_rules").and_then(Value::as_array);
    let mut rules = rules.into_iter().flatten();
    let Some(rule) = rules.find(|rule| {
        let kind = rule.get("liquid_type").and_then(Value::as_str);
        kind.is_none_or(|kind| kind == "water")
    }) else {
        return Ok(());
    };
    let stops = rule.get("stops_liquid_flowing_from_direction");
    for side in stops.and_then(Value::as_array).into_iter().flatten() {
        let side = side
            .as_str()
            .and_then(|side| FACES.iter().position(|face| *face == side));
        facts.liquid_stops |= 1 << side.ok_or("a liquid is stopped from no such direction")?;
    }
    let (water, washed_away) = match word(rule, "on_liquid_touches")? {
        None | Some("blocking") => (Reaction::Blocks, false),
        Some("popped") => (Reaction::Breaks(Vec::new()), false),
        Some("broken") => (Reaction::Breaks(Vec::new()), true),
        // Water that flows through a block is in it.
        Some("no_reaction") => (Reaction::Fills, false),
        Some(other) => return Err(format!("there is no on_liquid_touches {other:?}")),
    };
    let contains = rule.get("can_contain_liquid") == Some(&Value::Bool(true));
    let holds = if contains || water == Reaction::Fills {
        Holds::Sides(FLOWS.map(|side| facts.liquid_stops & (1 << side) == 0))
    } else {
        Holds::No
    };
    facts.washed_away = washed_away;
    facts.liquid = Some(LiquidBlock {
        water,
        lava: Reaction::Blocks,
        holds,
    });
    Ok(())
}

/// The vanilla state that holds torches and the like as a block with this
/// `minecraft:support` does. "Custom blocks without this component will default to unit
/// cube support."
fn holds_as<'a>(
    support: Option<&Value>,
    state: &dyn Fn(&str) -> Option<&'a str>,
) -> Result<u32, String> {
    let shape = support.map(|support| word(support, "shape")).transpose()?;
    let name = match shape.flatten() {
        None if support.is_none() => CUBE,
        Some("fence") => FENCE,
        Some("stair") => STAIR,
        _ => return Err("minecraft:support has no shape \"fence\" or \"stair\"".into()),
    };
    let block = unastar_data::blocks::get(name).ok_or("a vanilla block is missing")?;
    let mut found = block.default_state_id;
    if name == STAIR {
        let facing =
            state("minecraft:cardinal_direction").or_else(|| state("minecraft:facing_direction"));
        for (property, value) in [
            ("minecraft:cardinal_direction", facing),
            ("minecraft:vertical_half", state("minecraft:vertical_half")),
        ] {
            // Up and down are no way a stair faces.
            let known = |word: &str| {
                let property = block.properties.iter().find(|p| p.name == property)?;
                let mut values = property.values.iter();
                values.find(|v| matches!(v, StateValue::Str(known) if *known == word))
            };
            if let Some(value) = value.and_then(known) {
                found = block
                    .with_state_value(found, property, *value)
                    .unwrap_or(found);
            }
        }
    }
    Ok(found)
}

/// The instrument of a face: `None` when it is not named, `Some(None)` for no sound.
fn instrument(value: &Value, face: &str) -> Result<Option<Option<u8>>, String> {
    let Some(name) = word(value, face)? else {
        return Ok(None);
    };
    if name == "note.none" {
        return Ok(Some(None));
    }
    let known = name
        .strip_prefix("note.")
        .and_then(|name| INSTRUMENTS.iter().position(|known| *known == name));
    let known = known.ok_or_else(|| format!("there is no instrument {name:?}"))?;
    Ok(Some(Some(known as u8)))
}

/// `item_specific_speeds`: "a destroy speed applied while using the defined item". The
/// published examples give the better pickaxe the smaller number, so it is taken as the
/// seconds that `seconds_to_destroy` is.
pub(super) fn item_seconds(components: &Components) -> Result<Vec<(Asked, f32)>, String> {
    let speeds = component(components, "destructible_by_mining")
        .and_then(|mining| mining.get("item_specific_speeds"));
    let Some(speeds) = speeds else {
        return Ok(Vec::new());
    };
    let speeds = speeds.as_array().filter(|list| list.len() <= MAX_SPEEDS);
    let speeds =
        speeds.ok_or_else(|| format!("item_specific_speeds is no list of up to {MAX_SPEEDS}"))?;
    let mut all = Vec::new();
    for speed in speeds {
        let seconds = speed.get("destroy_speed").unwrap_or(&Value::Null);
        // Any negative number says that the item cannot mine it.
        let seconds = number("destroy_speed", seconds)?.max(-1.0);
        number_in("destroy_speed", &seconds.into(), -1.0, 1_000_000.0)?;
        let item = speed
            .get("item")
            .ok_or("item_specific_speeds has no item")?;
        if let Some(asked) = asked(item) {
            all.push((asked, seconds));
        }
    }
    Ok(all)
}

/// The items `item` describes, unless it asks for more than a name or tags.
fn asked(item: &Value) -> Option<Asked> {
    if let Some(tags) = item.get("tags").and_then(Value::as_str) {
        return AskedTags::parse(tags).map(Asked::Tags);
    }
    let name = item.get("name").unwrap_or(item).as_str()?;
    let space = if name.contains(':') { "" } else { "minecraft:" };
    Some(Asked::Name(format!("{space}{name}")))
}

/// What of the component `name` has no effect on this server.
pub(super) fn without_effect(name: &str, value: &Value) -> Option<String> {
    match name {
        "precipitation_interactions" => {
            let behaviour = value.get("precipitation_behavior");
            (behaviour.and_then(Value::as_str) == Some("snowlogging"))
                .then(|| "snowlogging of minecraft:precipitation_interactions".into())
        }
        "destructible_by_mining" => {
            let speeds = value.get("item_specific_speeds").and_then(Value::as_array);
            let mut items = speeds
                .into_iter()
                .flatten()
                .filter_map(|one| one.get("item"));
            items.any(|item| asked(item).is_none()).then(|| {
                "item_specific_speeds by other Molang than q.any_tag and q.all_tags".into()
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn facts(component: &str, value: Value) -> Result<StateFacts, String> {
        let mut facts = StateFacts {
            movement: Movement::PushPull,
            ..StateFacts::default()
        };
        let components = Map::from_iter([(format!("minecraft:{component}"), value)]);
        let turned = |state: &str| match state {
            "minecraft:cardinal_direction" => Some("east"),
            "minecraft:vertical_half" => Some("top"),
            _ => None,
        };
        add(&mut facts, &components, &turned)?;
        Ok(facts)
    }

    #[test]
    fn components_are_read_as_published() {
        let water = |rule: Value| {
            let found = facts("liquid_detection", json!({"detection_rules": [rule]})).unwrap();
            (found.liquid.unwrap(), found.washed_away)
        };
        let (block, _) = water(json!({"can_contain_liquid": true,
            "stops_liquid_flowing_from_direction": ["west", "up"]}));
        assert_eq!(block.water, Reaction::Blocks);
        assert_eq!(block.holds, Holds::Sides([false, true, true, true]));
        let (block, gone) = water(json!({"on_liquid_touches": "broken"}));
        assert_eq!((block.holds, gone), (Holds::No, true));
        assert_eq!(block.water, Reaction::Breaks(Vec::new()));
        assert_eq!(
            water(json!({"on_liquid_touches": "no_reaction"})).0.water,
            Reaction::Fills
        );

        let rain = |word: &str| {
            let value = json!({"precipitation_behavior": word});
            facts("precipitation_interactions", value).unwrap().rain
        };
        assert_eq!(rain("obstruct_rain"), Rain::Stops { snow: false });
        assert_eq!(rain("none"), Rain::Passes);

        let connects = facts(
            "connection_rule",
            json!({"accepts_connections_from": "only_fences",
            "enabled_directions": ["east"]}),
        );
        let connects = connects.unwrap().connects.unwrap();
        assert_eq!(
            (connects.sides, connects.only_fences),
            ([false, true, false, false], true)
        );

        let notes = facts(
            "instrument_sound",
            json!({"up": "note.none", "down": "note.bit"}),
        );
        assert_eq!(
            notes.unwrap().notes,
            Notes {
                on: Some(None),
                under: Some(13)
            }
        );
        assert!(facts("movable", json!({"sticky": "same"})).unwrap().sticky);

        let stair = facts("support", json!({"shape": "stair"}))
            .unwrap()
            .holds_as
            .unwrap();
        let block = unastar_data::blocks::get(STAIR).unwrap();
        assert!((block.min_state_id..=block.max_state_id).contains(&stair));
        let value = |name| block.state_value(stair, name);
        assert_eq!(
            value("minecraft:cardinal_direction"),
            Some(StateValue::Str("east"))
        );
        assert_eq!(
            value("minecraft:vertical_half"),
            Some(StateValue::Str("top"))
        );
    }

    #[test]
    fn words_nobody_knows_are_refused() {
        for (name, value) in [
            (
                "liquid_detection",
                json!({"detection_rules": [{"on_liquid_touches": "burns"}]}),
            ),
            (
                "precipitation_interactions",
                json!({"precipitation_behavior": "hail"}),
            ),
            (
                "connection_rule",
                json!({"accepts_connections_from": "walls"}),
            ),
            ("connection_rule", json!({"enabled_directions": ["up"]})),
            ("instrument_sound", json!({"up": "note.piano"})),
            ("chest_obstruction", json!({"obstruction_rule": 3})),
            (
                "movable",
                json!({"movement_type": "push_pull", "sticky": "honey"}),
            ),
            ("support", json!({"shape": "wall"})),
        ] {
            assert!(facts(name, value.clone()).is_err(), "{name} {value}");
        }
        let seconds = |speed: Value| {
            let mining =
                json!({"item_specific_speeds": [{"item": "stick", "destroy_speed": speed}]});
            item_seconds(&Map::from_iter([(
                "minecraft:destructible_by_mining".into(),
                mining,
            )]))
        };
        assert_eq!(seconds(json!(-7)).unwrap()[0].1, -1.0);
        assert!(seconds(json!(1e9)).is_err() && seconds(json!("fast")).is_err());
    }
}
