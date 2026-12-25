//! Camera presets, aim assist and camera splines: BDS's own, and those of
//! behaviour packs.
//!
//! | Folder of a pack | Root of a document |
//! |---|---|
//! | `cameras/presets` | `minecraft:camera_preset` |
//! | `cameras/splines` | `minecraft:camera_custom_splines` |
//! | `aim_assist/categories` | `minecraft:aim_assist_categories` |
//! | `aim_assist/presets` | `minecraft:aim_assist_preset` |
//!
//! The fields are those of the definitions the client is sent (Mojang's protocol
//! docs), and of the documents in BDS 1.26.51's own packs, which the tests turn
//! into the packets BDS sends. What a document of splines looks like was asked of
//! BDS (`tools/bds-sweep/packs/splines`).
//!
//! All of it is the client's to act on. The server knows names, which camera of
//! the game a preset comes from, and the aim assist a preset switches on.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

use bevy_ecs::prelude::{Resource, World};
use jolyne::valentine::bedrock::codec::BedrockSized;
use jolyne::valentine::types::{
    CameraPresets, CerealizerRecipeIngredientSerializedDataDescriptorItem as ItemSetting,
    EnumsCameraAimAssistTargetMode as TargetMode, EnumsControlSchemeScheme as Scheme,
    EnumsSharedTypesv12190CameraPresetAudioListener as Listener,
    SharedTypesv1260CameraSplineControlPoint as Point,
    SharedTypesv1260CameraSplineDefinition as Spline,
    SharedTypesv1260CameraSplineProgressKeyFrame as Progress,
    SharedTypesv1260CameraSplineRotationKeyFrame as Turn,
    SharedTypesv12150CameraAimAssistCategoryDefinition as Category,
    SharedTypesv12150CameraAimAssistCategoryPriorities as Priorities,
    SharedTypesv12150CameraAimAssistCategoryPrioritiesEntitiesItem as Priority,
    SharedTypesv12150CameraAimAssistCommandPresetDefinition as AimCommand,
    SharedTypesv12650CameraPreset as Preset,
    SharedTypesv121120CameraAimAssistPresetDefinition as AimPreset,
    SharedTypesv121120CameraAimAssistPresetExclusionDefinition as Exclusions, Vec2, Vec3,
};
use jolyne::valentine::{CameraAimAssistPresetsPacket, CameraPresetsPacket, CameraSplinePacket};
use serde_json::{Map, Value};

use crate::server::game::join_data;

/// The camera presets BDS 1.26.51 has, in the order it sends them.
pub const PRESETS: [&str; 6] = [
    "minecraft:first_person",
    "minecraft:fixed_boom",
    "minecraft:follow_orbit",
    "minecraft:free",
    "minecraft:third_person",
    "minecraft:third_person_front",
];
pub const FIXED_BOOM: usize = 1;
pub const FOLLOW_ORBIT: usize = 2;
pub const FREE: usize = 3;
pub const THIRD_PERSON: usize = 4;

/// The aim assist preset BDS 1.26.51 has.
pub const DEFAULT_AIM: &str = "minecraft:aim_assist_default";

/// The most presets, splines, and points and key frames of one spline (ours).
const MAX_PRESETS: usize = 256;
const MAX_SPLINES: usize = 256;
const MAX_POINTS: usize = 1024;
/// The most aim assist categories, and presets (ours).
const MAX_AIM: usize = 256;
/// The most bytes of each of the three packets of the join (ours): some clients drop
/// what comes in one message of more than about 700 KB, and all three may.
const MAX_BYTES: usize = 128 * 1024;
/// The folders that are read.
const READ: &str = "cameras/presets, cameras/splines, aim_assist/categories and aim_assist/presets";
/// The largest number of a document, either way, and the longest spline in
/// seconds (ours).
const LARGEST: f64 = 1e8;
const LONGEST: f32 = 3600.0;

/// What aim assist helps with, and how far.
#[derive(Debug, Clone, PartialEq)]
pub struct AimSettings {
    pub preset: Arc<str>,
    /// Degrees across and up, 10 to 90.
    pub angle: [f32; 2],
    /// Blocks, 1 to 16.
    pub distance: f32,
    pub by_distance: bool,
}

impl Default for AimSettings {
    /// What BDS 1.26.51 sends when it takes aim assist away. Provisional: that
    /// what `/aimassist set` and a preset leave out is the same, with the preset
    /// of the game.
    fn default() -> Self {
        Self {
            preset: DEFAULT_AIM.into(),
            angle: [30.0, 45.0],
            distance: 5.7,
            by_distance: false,
        }
    }
}

/// What still fits into a packet.
struct Room {
    bytes: usize,
    count: usize,
}

impl Room {
    /// Beside what `packet` has already.
    fn beside(packet: &impl BedrockSized, count: usize) -> Self {
        Self {
            bytes: MAX_BYTES.saturating_sub(packet.encoded_size()),
            count,
        }
    }

    /// Takes the room of `new`, in the place of `old`; whether there was enough.
    fn take<T: BedrockSized>(&mut self, new: &T, old: Option<&T>) -> bool {
        let bytes = self.bytes + old.map_or(0, BedrockSized::encoded_size);
        let count = self.count + usize::from(old.is_some());
        let fits = new.encoded_size() <= bytes && count > 0;
        if fits {
            self.bytes = bytes - new.encoded_size();
            self.count = count - 1;
        }
        fits
    }
}

/// Puts `all` into `known`, each in the place of the one of its name or at the end, as
/// long as there is room.
fn lay_over<T: BedrockSized>(
    known: &mut Vec<T>,
    all: BTreeMap<String, T>,
    mut room: Room,
    name_of: impl Fn(&T) -> &str,
    what: &str,
    problems: &mut Vec<String>,
) {
    for (name, new) in all {
        let place = known.iter().position(|known| name_of(known) == name);
        if !room.take(&new, place.map(|place| &known[place])) {
            problems.push(left_out(what, &name));
            continue;
        }
        match place {
            Some(place) => known[place] = new,
            None => known.push(new),
        }
    }
}

fn left_out(what: &str, name: &str) -> String {
    format!(
        "{what} {name} is left out: there are too many, or they take more than {} KiB together",
        MAX_BYTES / 1024
    )
}

/// The cameras of a server. A handle.
#[derive(Resource, Debug, Clone)]
pub struct Cameras(Arc<Known>);

#[derive(Debug)]
struct Known {
    presets: CameraPresetsPacket,
    /// For each preset, the one of [`PRESETS`] it comes from.
    roots: Vec<usize>,
    /// For each preset, the aim assist it switches on.
    aims: Vec<Option<AimSettings>>,
    aim_presets: BTreeSet<String>,
    aim_assist: CameraAimAssistPresetsPacket,
    splines: CameraSplinePacket,
}

static VANILLA: LazyLock<Cameras> = LazyLock::new(|| {
    CameraDocuments::default()
        .compile(&mut Vec::new())
        .expect("the captured presets of BDS are its six")
});

impl Cameras {
    pub fn vanilla() -> Self {
        VANILLA.clone()
    }

    /// Those of `world`'s server.
    pub fn of(world: &World) -> Self {
        let known = world.get_resource::<Self>();
        known.cloned().unwrap_or_else(Self::vanilla)
    }

    /// The place of the preset `name`, which is its number on the wire.
    pub fn preset(&self, name: &str) -> Option<usize> {
        let presets = &self.0.presets.camera_presets.presets;
        presets.iter().position(|preset| &*preset.name == name)
    }

    /// The names of those packs added.
    pub fn new_presets(&self) -> Vec<String> {
        let presets = self.0.presets.camera_presets.presets.iter();
        let new = presets.skip(PRESETS.len());
        new.map(|preset| preset.name.to_string()).collect()
    }

    /// The camera of the game (its place in [`PRESETS`]) preset `index` comes from.
    pub fn root(&self, index: usize) -> Option<usize> {
        self.0.roots.get(index).copied()
    }

    /// The aim assist preset `index` switches on while a client uses it.
    pub fn aim(&self, index: usize) -> Option<&AimSettings> {
        self.0.aims.get(index)?.as_ref()
    }

    /// The aim assist preset `name`; one without a namespace is the game's.
    pub fn aim_preset(&self, name: &str) -> Option<&str> {
        let whole = if name.contains(':') {
            name.to_owned()
        } else {
            format!("minecraft:{name}")
        };
        self.0.aim_presets.get(&whole).map(String::as_str)
    }

    #[cfg(test)]
    pub fn spline(&self, name: &str) -> Option<&Spline> {
        let splines = &self.0.splines.camera_data_splines;
        splines.iter().find(|spline| &*spline.name == name)
    }

    /// What a player is told in the join: presets, aim assist, splines.
    pub fn join_packets(
        &self,
    ) -> (
        &CameraPresetsPacket,
        &CameraAimAssistPresetsPacket,
        &CameraSplinePacket,
    ) {
        (&self.0.presets, &self.0.aim_assist, &self.0.splines)
    }
}

/// The camera documents of packs, the first of a name.
#[derive(Debug, Default)]
pub struct CameraDocuments {
    /// Each with the file it is from.
    presets: BTreeMap<String, (String, Preset)>,
    splines: BTreeMap<String, Spline>,
    categories: BTreeMap<String, Category>,
    aim_presets: BTreeMap<String, AimPreset>,
}

impl CameraDocuments {
    pub fn is_empty(&self) -> bool {
        self.presets.is_empty()
            && self.splines.is_empty()
            && self.categories.is_empty()
            && self.aim_presets.is_empty()
    }

    /// Adds the document `file` of the folder `folder` of a pack. What it says
    /// that nobody here knows is returned.
    pub fn add(
        &mut self,
        origin: &str,
        folder: &str,
        file: &str,
        document: &Value,
        check_name: impl Fn(&str) -> Result<(), String>,
    ) -> Result<Vec<String>, String> {
        check_numbers(document)?;
        let kind = file.split_once('/').map_or("", |(kind, _)| kind);
        let root = |name: &str| {
            let body = document.get(name).and_then(Value::as_object);
            body.ok_or_else(|| format!("not a {name} document"))
        };
        let mut fields;
        match (folder, kind) {
            ("cameras", "presets") => {
                fields = Fields::of(root("minecraft:camera_preset")?);
                let preset = preset(&mut fields)?;
                check_name(&preset.name)?;
                let name = preset.name.to_string();
                self.presets
                    .entry(name)
                    .or_insert((origin.to_owned(), preset));
            }
            ("cameras", "splines") => {
                fields = Fields::of(root("minecraft:camera_custom_splines")?);
                // BDS refuses the document for one bad spline.
                let mut all = Vec::new();
                for one in fields.list("splines")? {
                    let mut one = Fields::of(object("splines", one)?);
                    let spline = spline(&mut one)?;
                    check_name(&spline.name)?;
                    all.push(spline);
                    fields.unknown.append(&mut one.rest());
                }
                for spline in all {
                    let name = spline.name.to_string();
                    self.splines.entry(name).or_insert(spline);
                }
            }
            ("aim_assist", "categories") => {
                fields = Fields::of(root("minecraft:aim_assist_categories")?);
                for one in fields.list("categories")? {
                    let mut one = Fields::of(object("categories", one)?);
                    let category = category(&mut one)?;
                    check_name(&category.name)?;
                    let name = category.name.to_string();
                    self.categories.entry(name).or_insert(category);
                    fields.unknown.append(&mut one.rest());
                }
            }
            ("aim_assist", "presets") => {
                fields = Fields::of(root("minecraft:aim_assist_preset")?);
                let preset = aim_preset(&mut fields)?;
                check_name(&preset.identifier)?;
                let name = preset.identifier.to_string();
                self.aim_presets.entry(name).or_insert(preset);
            }
            _ => {
                return Err(format!(
                    "it is in none of the folders that are read: {READ}"
                ));
            }
        }
        Ok(fields.rest())
    }

    /// The cameras of the game with these laid over them: in the place of one of
    /// its name, or after them by name (provisional). `problems` gets a line for
    /// each preset that is left out.
    pub fn compile(self, problems: &mut Vec<String>) -> Result<Cameras, String> {
        let vanilla = join_data::camera_presets();
        let mut room = Room::beside(&vanilla, MAX_PRESETS - PRESETS.len());
        let mut presets = vanilla.camera_presets.presets;
        let names = presets.iter().map(|preset| &*preset.name);
        if !names.eq(PRESETS) {
            return Err("BDS's camera presets are not those known here".into());
        }
        let mut roots: Vec<usize> = (0..PRESETS.len()).collect();
        let parents: BTreeMap<&str, &str> = self
            .presets
            .iter()
            .map(|(name, (_, preset))| (name.as_str(), &*preset.inherit_from))
            .collect();
        let mut added: Vec<(&String, &(String, Preset), usize)> = Vec::new();
        for (name, entry) in &self.presets {
            let (origin, preset) = entry;
            if let Some(place) = PRESETS.iter().position(|known| known == name) {
                if room.take(preset, Some(&presets[place])) {
                    presets[place] = preset.clone();
                } else {
                    problems.push(format!("{origin}: {}", left_out("camera", name)));
                }
                continue;
            }
            let Some(root) = root_of(name, &parents) else {
                problems.push(format!(
                    "{origin}: camera {name} is left out: it does not inherit from a camera of the game"
                ));
                continue;
            };
            if !room.take(preset, None) {
                problems.push(format!("{origin}: {}", left_out("camera", name)));
                continue;
            }
            added.push((name, entry, root));
        }
        // One without the camera it comes from is none.
        loop {
            let there: BTreeSet<&str> = added.iter().map(|(name, ..)| name.as_str()).collect();
            let before = added.len();
            added.retain(|(name, (origin, preset), _)| {
                let from = &*preset.inherit_from;
                let stays = there.contains(from) || PRESETS.contains(&from);
                if !stays {
                    problems.push(format!(
                        "{origin}: camera {name} is left out with {from}, which it inherits from"
                    ));
                }
                stays
            });
            if added.len() == before {
                break;
            }
        }
        for (_, (_, preset), root) in added {
            presets.push(preset.clone());
            roots.push(root);
        }

        let mut aim_assist = join_data::camera_aim_assist_presets();
        // The packet's names for its two lists are the wrong way round.
        let count = MAX_AIM.saturating_sub(aim_assist.camera_aim_assist_presets.len());
        let room = Room::beside(&aim_assist, count);
        lay_over(
            &mut aim_assist.camera_aim_assist_presets,
            self.categories,
            room,
            |known| &known.name,
            "aim assist category",
            problems,
        );
        let count = MAX_AIM.saturating_sub(aim_assist.camera_aim_assist_categories.len());
        let room = Room::beside(&aim_assist, count);
        lay_over(
            &mut aim_assist.camera_aim_assist_categories,
            self.aim_presets,
            room,
            |known| &known.identifier,
            "aim assist preset",
            problems,
        );
        let aim_presets: BTreeSet<String> = aim_assist
            .camera_aim_assist_categories
            .iter()
            .map(|preset| preset.identifier.to_string())
            .collect();

        let by_name: BTreeMap<&str, &Preset> = presets
            .iter()
            .map(|preset| (&*preset.name, preset))
            .collect();
        let mut aims = Vec::with_capacity(presets.len());
        for preset in &presets {
            // The nearest one that says something about it.
            let mut at = Some(preset);
            let mut said = None;
            for _ in 0..=presets.len() {
                let Some(preset) = at else { break };
                if preset.aim_assist.is_some() {
                    said = preset.aim_assist.as_ref();
                    break;
                }
                at = by_name.get(&*preset.inherit_from).copied();
            }
            let aim = said.map(aim_settings);
            let known = aim
                .as_ref()
                .is_none_or(|aim| aim_presets.contains(&*aim.preset));
            if !known {
                let name = &preset.name;
                problems.push(format!("camera {name} names an unknown aim assist preset"));
            }
            aims.push(aim.filter(|_| known));
        }
        let mut splines = CameraSplinePacket::default();
        let room = Room::beside(&splines, MAX_SPLINES);
        lay_over(
            &mut splines.camera_data_splines,
            self.splines,
            room,
            |known| &known.name,
            "camera spline",
            problems,
        );
        Ok(Cameras(Arc::new(Known {
            presets: CameraPresetsPacket {
                camera_presets: CameraPresets { presets },
            },
            roots,
            aims,
            aim_presets,
            aim_assist,
            splines,
        })))
    }
}

/// The camera of the game `name` comes from, through any others of packs.
fn root_of(name: &str, parents: &BTreeMap<&str, &str>) -> Option<usize> {
    let mut at = *parents.get(name)?;
    // A chain is no longer than there are presets, or it is a ring.
    for _ in 0..=parents.len() {
        if let Some(root) = PRESETS.iter().position(|known| *known == at) {
            return Some(root);
        }
        at = parents.get(at)?;
    }
    None
}

fn aim_settings(said: &AimCommand) -> AimSettings {
    let unset = AimSettings::default();
    AimSettings {
        preset: said
            .preset_id
            .as_ref()
            .map_or(unset.preset, |preset| Arc::from(&**preset)),
        angle: said
            .view_angle
            .as_ref()
            .map_or(unset.angle, |angle| [angle.x, angle.y]),
        distance: said.distance.unwrap_or(unset.distance),
        by_distance: said.target_mode == Some(TargetMode::Distance),
    }
}

/// Refuses numbers no packet field holds.
fn check_numbers(value: &Value) -> Result<(), String> {
    match value {
        Value::Number(number) if number.as_f64().is_none_or(|n| n.abs() > LARGEST) => {
            Err(format!("{number} is not between -{LARGEST} and {LARGEST}"))
        }
        Value::Array(list) => list.iter().try_for_each(check_numbers),
        Value::Object(fields) => fields.values().try_for_each(check_numbers),
        _ => Ok(()),
    }
}

fn object<'a>(name: &str, value: &'a Value) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{name} is {value}, not an object"))
}

fn numbers<const N: usize>(name: &str, value: &Value) -> Result<[f32; N], String> {
    let list = value.as_array().filter(|list| list.len() == N);
    let list = list.ok_or_else(|| format!("{name} is not {N} numbers"))?;
    let mut numbers = [0.0; N];
    for (number, value) in numbers.iter_mut().zip(list) {
        let value = value.as_f64();
        *number = value.ok_or_else(|| format!("{name} is not {N} numbers"))? as f32;
    }
    Ok(numbers)
}

/// The fields of an object, each asked for once. Those nobody asks for are named.
struct Fields<'a> {
    fields: &'a Map<String, Value>,
    asked: BTreeSet<&'static str>,
    unknown: Vec<String>,
}

impl<'a> Fields<'a> {
    fn of(fields: &'a Map<String, Value>) -> Self {
        Self {
            fields,
            asked: BTreeSet::new(),
            unknown: Vec::new(),
        }
    }

    fn get(&mut self, name: &'static str) -> Option<&'a Value> {
        self.asked.insert(name);
        self.fields.get(name)
    }

    fn read<T>(
        &mut self,
        name: &'static str,
        what: &str,
        read: impl Fn(&'a Value) -> Option<T>,
    ) -> Result<Option<T>, String> {
        self.get(name)
            .map(|value| read(value).ok_or_else(|| format!("{name} is {value}, not {what}")))
            .transpose()
    }

    fn float(&mut self, name: &'static str) -> Result<Option<f32>, String> {
        self.read(name, "a number", |value| value.as_f64().map(|n| n as f32))
    }

    fn int(&mut self, name: &'static str) -> Result<Option<i32>, String> {
        self.read(name, "a whole number", |value| {
            i32::try_from(value.as_i64()?).ok()
        })
    }

    fn truth(&mut self, name: &'static str) -> Result<Option<bool>, String> {
        self.read(name, "true or false", Value::as_bool)
    }

    fn text(&mut self, name: &'static str) -> Result<Option<&'a str>, String> {
        self.read(name, "a text", Value::as_str)
    }

    fn needed<T>(name: &str, value: Option<T>) -> Result<T, String> {
        value.ok_or_else(|| format!("there is no {name}"))
    }

    fn list(&mut self, name: &'static str) -> Result<&'a [Value], String> {
        let list = self.read(name, "a list", Value::as_array)?;
        Ok(list.map(Vec::as_slice).unwrap_or_default())
    }

    fn texts(&mut self, name: &'static str) -> Result<Vec<String>, String> {
        self.list(name)?
            .iter()
            .map(|value| value.as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .ok_or_else(|| format!("{name} is not a list of texts"))
    }

    fn pair(&mut self, name: &'static str) -> Result<Option<Vec2>, String> {
        let pair = self.get(name).map(|value| numbers::<2>(name, value));
        Ok(pair.transpose()?.map(|[x, y]| Vec2 { x, y }))
    }

    fn triple(&mut self, name: &'static str) -> Result<Option<Vec3>, String> {
        let triple = self.get(name).map(|value| numbers::<3>(name, value));
        Ok(triple.transpose()?.map(vec3))
    }

    /// The names nobody asked for.
    fn rest(self) -> Vec<String> {
        let rest = self.fields.keys();
        let rest = rest.filter(|name| !self.asked.contains(name.as_str()));
        rest.cloned().chain(self.unknown).collect()
    }
}

fn vec3([x, y, z]: [f32; 3]) -> Vec3 {
    Vec3 { x, y, z }
}

fn within(name: &str, value: f32, least: f32, most: f32) -> Result<f32, String> {
    if (least..=most).contains(&value) {
        Ok(value)
    } else {
        Err(format!("{name} is {value}, not {least} to {most}"))
    }
}

fn preset(of: &mut Fields<'_>) -> Result<Preset, String> {
    let name = of.text("identifier")?;
    let aim_assist = match of.get("aim_assist") {
        None => None,
        Some(aim) => {
            let mut aim = Fields::of(object("aim_assist", aim)?);
            let angle = aim.pair("angle")?;
            if let Some(angle) = &angle {
                within("aim_assist.angle", angle.x, 10.0, 90.0)?;
                within("aim_assist.angle", angle.y, 10.0, 90.0)?;
            }
            let distance = aim.float("distance")?;
            if let Some(distance) = distance {
                within("aim_assist.distance", distance, 1.0, 16.0)?;
            }
            let said = AimCommand {
                preset_id: aim.text("preset")?.map(Into::into),
                target_mode: aim.read("target_mode", "\"angle\" or \"distance\"", |mode| {
                    Some(match mode.as_str()? {
                        "angle" => TargetMode::Angle,
                        "distance" => TargetMode::Distance,
                        _ => return None,
                    })
                })?,
                view_angle: angle,
                distance,
            };
            of.unknown.append(&mut aim.rest());
            Some(said)
        }
    };
    Ok(Preset {
        name: Fields::needed("identifier", name)?.into(),
        inherit_from: of.text("inherit_from")?.unwrap_or_default().into(),
        pos_x: of.float("pos_x")?,
        pos_y: of.float("pos_y")?,
        pos_z: of.float("pos_z")?,
        rot_x: of.float("rot_x")?,
        rot_y: of.float("rot_y")?,
        rotation_speed: of.float("rotation_speed")?,
        snapto_target: of.truth("snap_to_target")?,
        horizontal_rotation_limit: of.pair("horizontal_rotation_limit")?,
        vertical_rotation_limit: of.pair("vertical_rotation_limit")?,
        continue_targeting: of.truth("continue_targeting")?,
        block_listening_radius: of.float("block_listening_radius")?,
        view_offset: of.pair("view_offset")?,
        entity_offset: of.triple("entity_offset")?,
        radius: of.float("radius")?,
        yaw_limit_min: of.float("yaw_limit_min")?,
        yaw_limit_max: of.float("yaw_limit_max")?,
        listener: of.read("listener", "\"camera\" or \"player\"", |listener| {
            Some(match listener.as_str()? {
                "camera" => Listener::Camera,
                "player" => Listener::Player,
                _ => return None,
            })
        })?,
        player_effects: of.truth("player_effects")?,
        aim_assist,
        control_scheme: of.read("control_scheme", "a control scheme", |scheme| {
            Some(match scheme.as_str()? {
                "locked_player_relative_strafe" => Scheme::LockedPlayerRelativeStrafe,
                "camera_relative" => Scheme::CameraRelative,
                "camera_relative_strafe" => Scheme::CameraRelativeStrafe,
                "player_relative" => Scheme::PlayerRelative,
                "player_relative_strafe" => Scheme::PlayerRelativeStrafe,
                _ => return None,
            })
        })?,
        apply_inherited_starting_rotation: of
            .truth("apply_inherited_starting_rotation")?
            .unwrap_or(true),
        starting_rotation: of.pair("starting_rotation")?,
    })
}

fn category(of: &mut Fields<'_>) -> Result<Category, String> {
    let name = of.text("name")?;
    let empty = Map::new();
    let priorities = match of.get("priorities") {
        Some(priorities) => object("priorities", priorities)?.clone(),
        None => empty,
    };
    let mut from = Fields::of(&priorities);
    let mut of_kind = |kind: &'static str| -> Result<Vec<Priority>, String> {
        let Some(all) = from.get(kind) else {
            return Ok(Vec::new());
        };
        object(kind, all)?
            .iter()
            .map(|(key, value)| {
                let value = value.as_i64().and_then(|value| i32::try_from(value).ok());
                Ok(Priority {
                    key: key.as_str().into(),
                    value: value.ok_or_else(|| format!("{kind}: {key} has no whole number"))?,
                })
            })
            .collect()
    };
    let priorities = Priorities {
        entities: of_kind("entities")?,
        blocks: of_kind("blocks")?,
        block_tags: of_kind("block_tags")?,
        entity_type_families: of_kind("entity_type_families")?,
        entity_default: from.int("entity_default")?,
        block_default: from.int("block_default")?,
    };
    of.unknown.append(&mut from.rest());
    Ok(Category {
        name: Fields::needed("name", name)?.into(),
        priorities,
    })
}

fn aim_preset(of: &mut Fields<'_>) -> Result<AimPreset, String> {
    let wire = |texts: Vec<String>| texts.into_iter().map(Into::into).collect();
    let name = of.text("identifier")?;
    let exclusion_settings = match of.get("exclusion_settings") {
        None => Exclusions::default(),
        Some(all) => {
            let mut all = Fields::of(object("exclusion_settings", all)?);
            let exclusions = Exclusions {
                blocks: wire(all.texts("blocks")?),
                entities: wire(all.texts("entities")?),
                block_tags: wire(all.texts("block_tags")?),
                entity_type_families: wire(all.texts("entity_type_families")?),
            };
            of.unknown.append(&mut all.rest());
            exclusions
        }
    };
    let item_settings = match of.get("item_settings") {
        None => Vec::new(),
        Some(all) => object("item_settings", all)?
            .iter()
            .map(|(item, category)| {
                let category = category.as_str();
                Ok(ItemSetting {
                    key: item.as_str().into(),
                    value: category
                        .ok_or_else(|| format!("item_settings: {item} names no category"))?
                        .into(),
                })
            })
            .collect::<Result<_, String>>()?,
    };
    Ok(AimPreset {
        identifier: Fields::needed("identifier", name)?.into(),
        exclusion_settings,
        liquid_targeting_list: wire(of.texts("liquid_targeting_list")?),
        item_settings,
        default_item_settings: of.text("default_item_settings")?.map(Into::into),
        hand_settings: of.text("hand_settings")?.map(Into::into),
    })
}

fn spline(of: &mut Fields<'_>) -> Result<Spline, String> {
    let name = Fields::needed("name", of.text("name")?)?;
    let total_time = Fields::needed("total_time", of.float("total_time")?)?;
    within("total_time", total_time, 0.0, LONGEST)?;
    let spline_type = of.text("spline_type")?.unwrap_or("catmullrom");
    if !matches!(spline_type, "catmullrom" | "linear") {
        return Err(format!(
            "spline_type is {spline_type:?}, not \"catmullrom\" or \"linear\""
        ));
    }
    let points = of.list("control_points")?;
    let [progress, turns] = ["progress_key_frames", "rotation_key_frames"].map(|name| {
        // BDS takes no spline without them.
        let list = of.get(name).is_some();
        if list {
            of.list(name)
        } else {
            Err(format!("{name} is missing"))
        }
    });
    let (progress, turns) = (progress?, turns?);
    if !(2..=MAX_POINTS).contains(&points.len()) {
        return Err(format!("a spline has 2 to {MAX_POINTS} control_points"));
    }
    if progress.len() > MAX_POINTS || turns.len() > MAX_POINTS {
        return Err(format!("a spline has at most {MAX_POINTS} key frames"));
    }
    let mut unknown = Vec::new();
    // The time and easing of a key frame.
    let mut when = |mut frame: Fields<'_>| -> Result<(f32, Option<String>), String> {
        let time = Fields::needed("time", frame.float("time")?)?;
        within("time", time, 0.0, LONGEST)?;
        let easing = frame.text("easing")?;
        if let Some(easing) = easing
            && !is_easing(easing)
        {
            return Err(format!("there is no easing {easing:?}"));
        }
        unknown.append(&mut frame.rest());
        Ok((time, easing.map(str::to_owned)))
    };
    let progress_key_frames = progress
        .iter()
        .map(|frame| {
            let mut frame = Fields::of(object("progress_key_frames", frame)?);
            let progress = Fields::needed("progress", frame.float("progress")?)?;
            within("progress", progress, 0.0, 1.0)?;
            let (time, easing) = when(frame)?;
            Ok(Progress {
                progress,
                time,
                easing: easing.map(Into::into),
            })
        })
        .collect::<Result<_, String>>()?;
    let rotation_key_frames = turns
        .iter()
        .map(|frame| {
            let mut frame = Fields::of(object("rotation_key_frames", frame)?);
            let rotation = Fields::needed("rotation", frame.triple("rotation")?)?;
            let (time, easing) = when(frame)?;
            Ok(Turn {
                rotation,
                time,
                easing: easing.map(Into::into),
            })
        })
        .collect::<Result<_, String>>()?;
    let control_points = points
        .iter()
        .map(|point| {
            let mut point = Fields::of(object("control_points", point)?);
            let position = Fields::needed("position", point.triple("position")?)?;
            unknown.append(&mut point.rest());
            Ok(Point { position })
        })
        .collect::<Result<_, String>>()?;
    of.unknown.append(&mut unknown);
    Ok(Spline {
        name: name.into(),
        total_time,
        spline_type: spline_type.into(),
        control_points,
        progress_key_frames,
        rotation_key_frames,
    })
}

/// Whether BDS's commands know the easing `name`.
fn is_easing(name: &str) -> bool {
    let easings = unastar_data::commands::vanilla().enum_named("Easing");
    easings.is_some_and(|easings| easings.values.iter().any(|known| known == name))
}

#[cfg(test)]
mod tests;
