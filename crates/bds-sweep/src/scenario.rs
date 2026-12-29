//! Movement scenarios of the three-way movement harness
//! (`tools/movement-diff`): a small world, a start state and a list of
//! per-tick inputs, played the same way by BDS 1.26.51 (through the scripted
//! client), `unastar_rules::movement` ([`simulate`]) and bedsim (the Go
//! runner). Each implementation writes one [`Traces`] file: the state after
//! every input, with exact `f32` bit patterns.
//!
//! Positions in traces are wire positions (the feet plus
//! [`physics::NETWORK_OFFSET`], added in `f32`), because that is what BDS
//! sends; comparing them bit for bit compares the feet too.

use crate::physics::{self, Body, Controls, Enchantments};
use crate::world::World;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use unastar_data::blocks::{self, BlockData, StateValue};

/// Every scenario's blocks and start lie inside this box (inclusive), which
/// the BDS runner clears before building a scenario. It is high above the
/// superflat ground, so nothing else is near.
pub const AREA_MIN: [i32; 3] = [-8, 90, -8];
pub const AREA_MAX: [i32; 3] = [8, 120, 40];

/// The highest a scenario's area may reach ([`Scenario::top`]).
pub const TOP_MAX: i32 = 200;

/// Blocks one `/fill` may place.
const FILL_LIMIT: i32 = 32768;

/// Idle inputs every scenario starts with.
pub const LEADING_IDLE: u32 = 3;

/// The scenario corpus (`tools/movement-diff/corpus.json`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Corpus {
    pub scenarios: Vec<Scenario>,
}

impl Corpus {
    /// Parse and validate a corpus.
    pub fn parse(text: &str) -> Result<Self> {
        let corpus: Corpus = serde_json::from_str(text).context("parsing the corpus")?;
        let mut names = std::collections::HashSet::new();
        for scenario in &corpus.scenarios {
            ensure!(
                names.insert(scenario.name.as_str()),
                "scenario {} is listed twice",
                scenario.name
            );
            scenario
                .validate()
                .with_context(|| format!("scenario {}", scenario.name))?;
        }
        Ok(corpus)
    }

    pub fn get(&self, name: &str) -> Option<&Scenario> {
        self.scenarios.iter().find(|s| s.name == name)
    }

    /// The highest block of any scenario's area: every setup clears up to
    /// it, so a tall scenario leaves nothing for the next one.
    pub fn top(&self) -> i32 {
        self.scenarios
            .iter()
            .map(Scenario::area_top)
            .max()
            .unwrap_or(AREA_MAX[1])
    }
}

/// One scenario.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub name: String,
    pub description: String,
    /// Blocks placed in order into an empty (air) [`AREA_MIN`]..[`AREA_MAX`].
    pub world: Vec<Fill>,
    pub start: Start,
    /// The inputs, in runs of identical ticks.
    pub inputs: Vec<Segment>,
    #[serde(default)]
    pub events: Vec<Event>,
    /// Blocks BDS forms from the placed ones while the scenario is set up
    /// (a bubble column from water over soul sand, with the water in its
    /// second layer; a bed's other half): part of the scenario's world and
    /// of the setup check, never placed by a command. Placed after `world`.
    #[serde(default)]
    pub formed: Vec<Fill>,
    /// The highest block of the scenario's area, where it needs more height
    /// than [`AREA_MAX`] (a tall column, a long fall).
    #[serde(default)]
    pub top: Option<i32>,
    /// Inputs to wait for the placed blocks, where the client's usual number
    /// is too few (a tall bubble column forms block by block).
    #[serde(default)]
    pub settle: Option<u32>,
    /// Where the client's derived input flags come from, where the answer
    /// depends on them; else the run's (`--flag-source`).
    #[serde(default)]
    pub flags: Option<FlagSource>,
}

/// How a scenario input's derived flags (`StartSprinting`, `StartJumping`,
/// the collisions...) are chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum FlagSource {
    /// From the client's own simulation, as a vanilla client derives them
    /// from its prediction.
    Simulation,
    /// From the keys alone, with no simulation: starts and stops on the
    /// key edges, no collision or swim flags (harness validation: BDS's
    /// copy must not depend on them).
    Keys,
    /// As `keys`, but no sprint is claimed: only the held key shows, so a
    /// sprint is BDS's own.
    Held,
}

impl FlagSource {
    pub fn from_keys(self) -> bool {
        self != FlagSource::Simulation
    }
}

/// A box of one block, corners inclusive.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fill {
    pub from: [i32; 3],
    pub to: [i32; 3],
    pub block: BlockSpec,
    /// The block layer: 0, or 1 for the water of a waterlogged block (only
    /// in `formed`: no command places the second layer).
    #[serde(default)]
    pub layer: u8,
}

/// A block state: the block's name and the states that differ from its
/// first canonical state.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockSpec {
    pub name: String,
    #[serde(default)]
    pub states: BTreeMap<String, StateJson>,
}

/// A state value as written in the corpus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StateJson {
    Bool(bool),
    Int(i32),
    Str(String),
}

impl StateJson {
    fn matches(&self, value: &StateValue) -> bool {
        match (self, value) {
            (StateJson::Bool(b), StateValue::Byte(v)) => u8::from(*b) == *v,
            (StateJson::Int(i), StateValue::Int(v)) => i == v,
            (StateJson::Int(i), StateValue::Byte(v)) => *i == i32::from(*v),
            (StateJson::Str(s), StateValue::Str(v)) => s == v,
            _ => false,
        }
    }
}

/// A resolved block state.
#[derive(Debug, Clone, Copy)]
pub struct BlockState {
    pub state: u32,
    pub data: &'static BlockData,
}

impl BlockSpec {
    /// The canonical state this names.
    pub fn resolve(&self) -> Result<BlockState> {
        let data =
            blocks::get(&self.name).with_context(|| format!("unknown block {}", self.name))?;
        let mut state = data.min_state_id;
        for (property, wanted) in &self.states {
            let row = data
                .properties
                .iter()
                .find(|p| p.name == property)
                .with_context(|| format!("{} has no state {property}", self.name))?;
            let value = row
                .values
                .iter()
                .find(|v| wanted.matches(v))
                .with_context(|| format!("{} {property} cannot be {wanted:?}", self.name))?;
            state = data
                .with_state_value(state, property, *value)
                .with_context(|| {
                    format!("{} has no state with {property} {wanted:?}", self.name)
                })?;
        }
        Ok(BlockState { state, data })
    }
}

/// The arguments of a `/setblock` as the corpora write them: `x y z name`, then the
/// states that differ (`["name"="value",...]`).
pub fn set_block(args: &str) -> Result<([i32; 3], BlockState)> {
    let mut parts = args.splitn(5, ' ');
    let mut next = || parts.next().context("a part is missing");
    let pos = [next()?.parse()?, next()?.parse()?, next()?.parse()?];
    let name = format!("minecraft:{}", next()?);
    let states = match parts.next() {
        None => BTreeMap::new(),
        Some(states) => {
            let list = states
                .strip_prefix('[')
                .and_then(|states| states.strip_suffix(']'))
                .context("states outside brackets")?;
            serde_json::from_str(&format!("{{{}}}", list.replace("\"=", "\":")))?
        }
    };
    Ok((pos, BlockSpec { name, states }.resolve()?))
}

impl BlockState {
    /// Its collision boxes in block-local coordinates, as
    /// `[min_x, min_y, min_z, max_x, max_y, max_z]` (BDS 1.26.51's shapes).
    pub fn collision_boxes(&self) -> Result<Vec<[f32; 6]>> {
        let block = crate::world::Block {
            state: self.state,
            data: self.data,
        };
        Ok(block
            .boxes([0, 0, 0])?
            .into_iter()
            .map(|b| [b.min[0], b.min[1], b.min[2], b.max[0], b.max[1], b.max[2]])
            .collect())
    }

    /// Every state of the block, as the corpus writes them (bytes as
    /// booleans).
    pub fn states(&self) -> BTreeMap<String, StateJson> {
        self.data
            .properties
            .iter()
            .filter_map(|p| {
                let value = match self.data.state_value(self.state, p.name)? {
                    StateValue::Byte(v) => StateJson::Bool(v != 0),
                    StateValue::Int(v) => StateJson::Int(v),
                    StateValue::Str(v) => StateJson::Str(v.to_owned()),
                };
                Some((p.name.to_owned(), value))
            })
            .collect()
    }

    /// The block as a command argument, every state spelled out so BDS
    /// places exactly this state.
    pub fn command_text(&self) -> String {
        let name = self
            .data
            .identifier
            .strip_prefix("minecraft:")
            .unwrap_or(self.data.identifier);
        if self.data.properties.is_empty() {
            return name.to_owned();
        }
        let states: Vec<String> = self
            .data
            .properties
            .iter()
            .filter_map(|p| {
                let value = self.data.state_value(self.state, p.name)?;
                Some(match value {
                    StateValue::Byte(v) => format!("\"{}\"={}", p.name, v != 0),
                    StateValue::Int(v) => format!("\"{}\"={v}", p.name),
                    StateValue::Str(v) => format!("\"{}\"=\"{v}\"", p.name),
                })
            })
            .collect();
        format!("{name} [{}]", states.join(","))
    }
}

/// Where and how the player starts: at rest at `feet`, as a teleport leaves
/// it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    pub feet: [f32; 3],
    #[serde(default)]
    pub yaw: f32,
    #[serde(default)]
    pub pitch: f32,
    #[serde(default)]
    pub effects: Vec<EffectSpec>,
    /// An elytra in the chest slot.
    #[serde(default)]
    pub elytra: bool,
    /// Other things worn, or an elytra that is worn out.
    #[serde(default)]
    pub gear: Vec<Gear>,
}

/// An armour slot a scenario may fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GearSlot {
    Chest,
    Legs,
    Feet,
}

impl GearSlot {
    pub const ALL: [Self; 3] = [Self::Chest, Self::Legs, Self::Feet];

    /// The name `/replaceitem` and `/loot` take, after `slot.armor.`.
    pub fn command_name(self) -> &'static str {
        match self {
            Self::Chest => "chest",
            Self::Legs => "legs",
            Self::Feet => "feet",
        }
    }

    /// Its place in the armour container.
    pub fn index(self) -> usize {
        match self {
            Self::Chest => 1,
            Self::Legs => 2,
            Self::Feet => 3,
        }
    }
}

/// The enchantments that change movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Enchantment {
    DepthStrider,
    SoulSpeed,
    SwiftSneak,
}

impl Enchantment {
    fn name(self) -> &'static str {
        match self {
            Self::DepthStrider => "depth_strider",
            Self::SoulSpeed => "soul_speed",
            Self::SwiftSneak => "swift_sneak",
        }
    }

    /// The one of the loot table a command gives ([`Gear::loot_table`]), and its
    /// level.
    fn in_command(command: &str) -> Option<(Self, i16)> {
        [Self::DepthStrider, Self::SoulSpeed, Self::SwiftSneak]
            .into_iter()
            .find_map(|which| {
                let (_, level) = command.split_once(&format!("_{}_", which.name()))?;
                Some((which, level.trim_end_matches('"').parse().ok()?))
            })
    }

    /// Its numeric id in an item's NBT.
    fn id(self) -> i16 {
        match self {
            Self::DepthStrider => 7,
            Self::SoulSpeed => 36,
            Self::SwiftSneak => 37,
        }
    }
}

/// Something the player wears: enchanted, or used already.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gear {
    pub slot: GearSlot,
    /// Without `minecraft:`.
    pub item: String,
    /// One enchantment and its level. `/replaceitem` cannot give it: the BDS
    /// runner writes a loot table for it ([`Gear::loot_table`]).
    #[serde(default)]
    pub enchantment: Option<(Enchantment, i16)>,
    /// How much it is used; an elytra with 431 of 432 no longer glides.
    #[serde(default)]
    pub damage: i32,
}

impl Gear {
    /// The loot table that gives it, as `bds_run.py` names it.
    pub fn loot_table(&self) -> Option<String> {
        let (enchantment, level) = self.enchantment?;
        Some(format!(
            "movement/{}_{}_{level}",
            self.item,
            enchantment.name()
        ))
    }

    fn command(&self) -> String {
        let slot = self.slot.command_name();
        match self.loot_table() {
            Some(table) => {
                format!("/loot replace entity @s slot.armor.{slot} 0 loot \"{table}\"")
            }
            None => format!(
                "/replaceitem entity @s slot.armor.{slot} 0 {} 1 {}",
                self.item, self.damage
            ),
        }
    }

    /// Whether an item's user data (little-endian NBT) says the same.
    pub fn is_in(&self, user_data: &[u8]) -> bool {
        let entry = |tag: u8, name: &str, value: &[u8]| {
            let mut bytes = vec![tag, name.len() as u8, 0];
            bytes.extend_from_slice(name.as_bytes());
            bytes.extend_from_slice(value);
            user_data.windows(bytes.len()).any(|at| at == bytes)
        };
        let enchanted = self.enchantment.is_none_or(|(enchantment, level)| {
            entry(2, "id", &enchantment.id().to_le_bytes()) && entry(2, "lvl", &level.to_le_bytes())
        });
        enchanted && (self.damage == 0 || entry(3, "Damage", &self.damage.to_le_bytes()))
    }
}

/// A status effect active through the scenario.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectSpec {
    pub effect: Effect,
    /// Zero-based, as `/effect` takes it (0 is level I).
    pub amplifier: u8,
}

/// The status effects that change movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Speed,
    Slowness,
    JumpBoost,
    SlowFalling,
    Levitation,
    /// No movement effect: keeps a player in lava alive.
    FireResistance,
    /// No movement effect: takes a fall's damage without a death, and shows
    /// all of it (`minecraft:absorption`, four a level, 16 at most).
    Absorption,
    Weaving,
}

impl Effect {
    /// The `/effect` name.
    pub fn command_name(self) -> &'static str {
        match self {
            Effect::Speed => "speed",
            Effect::Slowness => "slowness",
            Effect::JumpBoost => "jump_boost",
            Effect::SlowFalling => "slow_falling",
            Effect::Levitation => "levitation",
            Effect::FireResistance => "fire_resistance",
            Effect::Absorption => "absorption",
            Effect::Weaving => "weaving",
        }
    }

    /// The effect's numeric id in `MobEffect`.
    pub fn id(self) -> i32 {
        match self {
            Effect::Speed => 1,
            Effect::Slowness => 2,
            Effect::JumpBoost => 8,
            Effect::FireResistance => 12,
            Effect::Absorption => 22,
            Effect::Levitation => 24,
            Effect::SlowFalling => 27,
            Effect::Weaving => 33,
        }
    }
}

/// `ticks` inputs with the same keys. Yaw and pitch carry over from the
/// previous segment unless set, then turn by `turn` and `tilt` each tick.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Segment {
    pub ticks: u32,
    /// Forward (W positive) and strafe (A positive), each in -1..=1.
    pub forward: f32,
    pub strafe: f32,
    /// The `analog_move_vector` and `raw_move_vector` the client sends, as
    /// `[strafe, forward]`, where they differ from the move vector above
    /// (to see which one BDS reads).
    pub analog: Option<[f32; 2]>,
    pub raw: Option<[f32; 2]>,
    pub jump: bool,
    pub sneak: bool,
    pub sprint: bool,
    /// Open the elytra on this segment's first tick.
    pub glide: bool,
    pub yaw: Option<f32>,
    /// Any number, or the text `NaN`, which JSON has no number for.
    #[serde(deserialize_with = "angle")]
    pub pitch: Option<f32>,
    /// Degrees per tick.
    pub turn: f32,
    pub tilt: f32,
}

fn angle<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<f32>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Angle {
        Degrees(f32),
        Text(String),
    }
    match Option::<Angle>::deserialize(from)? {
        None => Ok(None),
        Some(Angle::Degrees(degrees)) => Ok(Some(degrees)),
        Some(Angle::Text(text)) if text == "NaN" => Ok(Some(f32::NAN)),
        Some(Angle::Text(text)) => Err(serde::de::Error::custom(format!("{text:?} is no angle"))),
    }
}

/// Something the server does between two inputs.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    /// After this tick's input (1-based).
    pub after: u32,
    /// The command the BDS runner sends.
    #[serde(default)]
    pub command: Option<String>,
    /// The velocity the server gives the player (a knockback), taken by the
    /// next input's move. For BDS it is what `command` causes, recorded from
    /// its `SetActorMotion`.
    #[serde(default)]
    pub velocity: Option<[f32; 3]>,
    /// Input flags the scripted client adds to the next input, by the names
    /// its `press` order takes (`startcrawling`): what a client would claim
    /// that the simulation does not derive.
    #[serde(default)]
    pub press: Vec<String>,
}

/// One tick's input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TickInput {
    pub controls: Controls,
    /// Open the elytra this tick.
    pub glide: bool,
    /// The analog and the raw move vector, `[strafe, forward]`.
    pub analog: [f32; 2],
    pub raw: [f32; 2],
}

impl Scenario {
    /// The highest block of the scenario's area.
    pub fn area_top(&self) -> i32 {
        self.top.unwrap_or(AREA_MAX[1])
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            (AREA_MAX[1]..=TOP_MAX).contains(&self.area_top()),
            "top outside {}..={TOP_MAX}",
            AREA_MAX[1]
        );
        let max = [AREA_MAX[0], self.area_top(), AREA_MAX[2]];
        let inside = |p: [i32; 3]| (0..3).all(|a| p[a] >= AREA_MIN[a] && p[a] <= max[a]);
        ensure!(
            self.world.iter().all(|fill| fill.layer == 0),
            "a placed fill in the second layer (only formed blocks can be)"
        );
        ensure!(
            self.formed.iter().all(|fill| fill.layer <= 1),
            "a formed fill beyond the second layer"
        );
        for fill in self.world.iter().chain(&self.formed) {
            ensure!(
                inside(fill.from) && inside(fill.to),
                "fill {:?}..{:?} leaves the scenario area",
                fill.from,
                fill.to
            );
            let volume: i64 = (0..3)
                .map(|a| i64::from((fill.to[a] - fill.from[a]).abs() + 1))
                .product();
            ensure!(
                volume <= i64::from(FILL_LIMIT),
                "fill of {volume} blocks (BDS takes {FILL_LIMIT})"
            );
            fill.block.resolve()?;
        }
        ensure!(
            inside(self.start.feet.map(|v| v.floor() as i32)),
            "start outside the scenario area"
        );
        for (n, gear) in self.start.gear.iter().enumerate() {
            let slot = gear.slot;
            ensure!(
                self.start.gear[..n].iter().all(|other| other.slot != slot)
                    && !(self.start.elytra && slot == GearSlot::Chest),
                "two things in one armour slot"
            );
            ensure!(
                gear.enchantment.is_none() || gear.damage == 0,
                "enchanted gear is new"
            );
            unastar_data::items::get(&format!("minecraft:{}", gear.item))
                .with_context(|| format!("no item {}", gear.item))?;
        }
        ensure!(!self.inputs.is_empty(), "no inputs");
        // The BDS runner may send the first inputs before it sees the
        // teleport to the start; they go out idle.
        let lead = &self.inputs[0];
        ensure!(
            lead.ticks >= LEADING_IDLE
                && lead.forward == 0.0
                && lead.strafe == 0.0
                && lead.analog.is_none()
                && lead.raw.is_none()
                && !(lead.jump || lead.sneak || lead.sprint || lead.glide)
                && lead.turn == 0.0
                && lead.tilt == 0.0
                && lead.yaw.is_none()
                && lead.pitch.is_none(),
            "a scenario starts with at least {LEADING_IDLE} idle ticks"
        );
        let ticks = self.ticks();
        for event in &self.events {
            ensure!(
                event.after >= 1 && event.after < ticks,
                "event after tick {} of {ticks}",
                event.after
            );
            ensure!(
                event.command.is_some() || event.velocity.is_some() || !event.press.is_empty(),
                "an event without a command, a velocity or a pressed flag"
            );
        }
        for segment in &self.inputs {
            ensure!(segment.ticks > 0, "empty segment");
            ensure!(
                [segment.strafe, segment.forward]
                    .into_iter()
                    .chain(segment.analog.into_iter().flatten())
                    .chain(segment.raw.into_iter().flatten())
                    .all(|part| (-1.0..=1.0).contains(&part)),
                "move vector outside -1..=1"
            );
        }
        Ok(())
    }

    /// The number of inputs.
    pub fn ticks(&self) -> u32 {
        self.inputs.iter().map(|s| s.ticks).sum()
    }

    /// The inputs, one per tick.
    pub fn tick_inputs(&self) -> Vec<TickInput> {
        let (mut yaw, mut pitch) = (self.start.yaw, self.start.pitch);
        let mut out = Vec::new();
        for segment in &self.inputs {
            yaw = segment.yaw.unwrap_or(yaw);
            pitch = segment.pitch.unwrap_or(pitch);
            for tick in 0..segment.ticks {
                yaw += segment.turn;
                pitch += segment.tilt;
                let glide = segment.glide && tick == 0;
                out.push(TickInput {
                    controls: Controls {
                        forward: segment.forward,
                        strafe: segment.strafe,
                        yaw,
                        pitch,
                        // A vanilla client opens the elytra on a jump press.
                        jump: segment.jump || glide,
                        sneak: segment.sneak,
                        sprint: segment.sprint,
                    },
                    glide,
                    analog: segment.analog.unwrap_or([segment.strafe, segment.forward]),
                    raw: segment.raw.unwrap_or([segment.strafe, segment.forward]),
                });
            }
        }
        out
    }

    /// [`Scenario::tick_inputs`] as BDS reads them, for the simulation: it moves by the
    /// analog vector or the direction keys ([`Controls::vector`]), and sprints by
    /// the `Sprinting` flag, not by the held key. A client that takes its flags from
    /// the simulation or the keys sends it with the key.
    pub fn read_inputs(&self) -> Vec<TickInput> {
        let mut inputs = self.tick_inputs();
        for (tick, input) in (0u32..).zip(&mut inputs) {
            let Controls {
                strafe,
                forward,
                sneak,
                ..
            } = input.controls;
            input.controls.sprint &= match self.flags {
                Some(FlagSource::Held) => false,
                Some(FlagSource::Keys) => forward > 0.0 && !sneak,
                _ => true,
            };
            let pressed = |key: &str| self.pressed_after(tick).any(|flag| flag == key);
            input.controls.sprint |= pressed("sprinting");
            // It sends the keys of its move vector, and those the scenario adds.
            let keys = [
                forward > 0.0 || pressed("up"),
                forward < 0.0 || pressed("down"),
                strafe > 0.0 || pressed("left"),
                strafe < 0.0 || pressed("right"),
            ];
            [input.controls.strafe, input.controls.forward] = Controls::vector(input.analog, keys);
        }
        inputs
    }

    /// The velocity the server sets after input `tick`, if any.
    pub fn velocity_after(&self, tick: u32) -> Option<[f32; 3]> {
        self.events
            .iter()
            .filter(|e| e.after == tick)
            .find_map(|e| e.velocity)
    }

    /// The blocks the server sets after input `tick` (`/setblock` events), in order.
    /// Only what the command sets: the simulation has no falling blocks.
    pub fn blocks_after(&self, tick: u32) -> Result<Vec<([i32; 3], BlockState)>> {
        self.commands_after(tick)
            .filter_map(|command| command.strip_prefix("/setblock "))
            .map(|args| set_block(args).with_context(|| format!("/setblock {args}")))
            .collect()
    }

    /// Changes `world` as the server does after input `tick`.
    pub fn change(&self, world: &mut World, tick: u32) -> Result<()> {
        for (pos, block) in self.blocks_after(tick)? {
            world.put(pos, block.state, 0)?;
        }
        Ok(())
    }

    /// The commands to send after input `tick`.
    pub fn commands_after(&self, tick: u32) -> impl Iterator<Item = &str> {
        self.events
            .iter()
            .filter(move |e| e.after == tick)
            .filter_map(|e| e.command.as_deref())
    }

    /// The input flags to add to the input after `tick`.
    pub fn pressed_after(&self, tick: u32) -> impl Iterator<Item = &str> {
        self.events
            .iter()
            .filter(move |e| e.after == tick)
            .flat_map(|e| e.press.iter().map(String::as_str))
    }

    /// The block state of every position and layer of the scenario's world:
    /// the placed fills, the later over the earlier, then the formed ones.
    pub fn placed_blocks(&self) -> Result<BTreeMap<([i32; 3], u8), u32>> {
        let mut placed = BTreeMap::new();
        for fill in self.world.iter().chain(&self.formed) {
            let state = fill.block.resolve()?.state;
            let (lo, hi) = corners(fill);
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        placed.insert(([x, y, z], fill.layer), state);
                    }
                }
            }
        }
        Ok(placed)
    }

    /// The scenario's world for the simulation.
    pub fn world(&self) -> Result<World> {
        let mut placed = self.placed_blocks()?;
        // An air block marks the area so the columns around it load even
        // for a scenario without blocks.
        let air = blocks::get("minecraft:air").context("air")?.min_state_id;
        placed.entry((AREA_MIN, 0)).or_insert(air);
        placed
            .entry(([AREA_MAX[0], self.area_top(), AREA_MAX[2]], 0))
            .or_insert(air);
        World::with_blocks(
            placed
                .into_iter()
                .map(|((pos, layer), state)| (pos, state, usize::from(layer))),
            2,
        )
    }

    /// The commands that build the scenario on BDS and give the player its
    /// effects and equipment, before the teleport to the start. The area is
    /// filled with stone before it is cleared: `/fill` with air leaves the
    /// water a block holds in its second layer (a bubble column's), which
    /// then flows into the next scenarios. `top` is the highest block to
    /// clear ([`Corpus::top`]).
    pub fn setup_commands(&self, top: i32) -> Result<Vec<String>> {
        let layer = (AREA_MAX[0] - AREA_MIN[0] + 1) * (AREA_MAX[2] - AREA_MIN[2] + 1);
        let height = FILL_LIMIT / layer;
        let mut out = Vec::new();
        for block in ["stone", "air"] {
            for low in (AREA_MIN[1]..=top).step_by(height as usize) {
                let high = (low + height - 1).min(top);
                out.push(format!(
                    "/fill {} {low} {} {} {high} {} {block}",
                    AREA_MIN[0], AREA_MIN[2], AREA_MAX[0], AREA_MAX[2]
                ));
            }
        }
        for fill in &self.world {
            let (lo, hi) = corners(fill);
            out.push(format!(
                "/fill {} {} {} {} {} {} {}",
                lo[0],
                lo[1],
                lo[2],
                hi[0],
                hi[1],
                hi[2],
                fill.block.resolve()?.command_text()
            ));
        }
        out.push("/effect @s clear".to_owned());
        for effect in &self.start.effects {
            out.push(format!(
                "/effect @s {} 100000 {} true",
                effect.effect.command_name(),
                effect.amplifier
            ));
        }
        for slot in GearSlot::ALL {
            let worn = self.start.gear.iter().find(|gear| gear.slot == slot);
            let elytra = self.start.elytra && slot == GearSlot::Chest;
            // The slot is emptied before anything is put in: BDS goes on with
            // the old Swift Sneak when leggings change to the same ones with
            // another level (`sw_swap`).
            out.push(format!(
                "/replaceitem entity @s slot.armor.{} 0 {}",
                slot.command_name(),
                if elytra { "elytra" } else { "air" }
            ));
            out.extend(worn.map(Gear::command));
        }
        Ok(out)
    }

    /// The teleport to the start. A whole number is written with its point:
    /// BDS takes `1` for the middle of the block, 1.5, and `1.0` for itself.
    pub fn start_command(&self) -> String {
        let [x, y, z] = self.start.feet;
        let mut text = String::new();
        let _ = write!(
            text,
            "/tp @s {x:?} {y:?} {z:?} {} {}",
            self.start.yaw, self.start.pitch
        );
        text
    }

    /// The level of `effect`, 1-based (0 when absent).
    pub fn effect_level(&self, effect: Effect) -> u8 {
        self.start
            .effects
            .iter()
            .filter(|e| e.effect == effect)
            .map(|e| e.amplifier + 1)
            .max()
            .unwrap_or(0)
    }

    /// The enchantments worn at input `tick`: the start's, and those the events
    /// before it put on or take off.
    pub fn enchantments(&self, tick: u32) -> Enchantments {
        let mut worn: BTreeMap<GearSlot, (Enchantment, i16)> = self
            .start
            .gear
            .iter()
            .filter_map(|gear| Some((gear.slot, gear.enchantment?)))
            .collect();
        // BDS runs a command an input or two before the player's input it is
        // numbered after.
        let events = self.events.iter().filter(|event| event.after <= tick);
        for command in events.filter_map(|event| event.command.as_deref()) {
            for slot in GearSlot::ALL {
                if command.contains(&format!(" slot.armor.{} ", slot.command_name())) {
                    worn.remove(&slot);
                    worn.extend(Enchantment::in_command(command).map(|worn| (slot, worn)));
                }
            }
        }
        let level = |which| {
            let level = worn.values().find(|(worn, _)| *worn == which);
            level.map_or(0, |(_, level)| u8::try_from(*level).unwrap_or(0))
        };
        Enchantments {
            depth_strider: level(Enchantment::DepthStrider),
            soul_speed: level(Enchantment::SoulSpeed),
            swift_sneak: level(Enchantment::SwiftSneak),
        }
    }

    /// Whether an elytra is on at input `tick`: the start's, until a command takes it.
    pub fn wears_elytra(&self, tick: u32) -> bool {
        let worn = |gear: &Gear| gear.slot == GearSlot::Chest && gear.item == "elytra";
        let taken = |event: &Event| {
            let command = event.command.as_deref().unwrap_or_default();
            event.after <= tick && command.contains(" slot.armor.chest ")
        };
        (self.start.elytra || self.start.gear.iter().any(worn)) && !self.events.iter().any(taken)
    }

    /// Whether it opens: one with a single use left does not.
    pub fn elytra(&self, tick: u32) -> bool {
        self.wears_elytra(tick) && !self.elytra_wear().used_up()
    }

    /// The use its elytra has at the start.
    pub fn elytra_wear(&self) -> ElytraWear {
        let chest = |gear: &&Gear| gear.slot == GearSlot::Chest;
        ElytraWear {
            damage: self.start.gear.iter().find(chest).map_or(0, |g| g.damage),
            glided: 0,
        }
    }

    /// The body at the start, at rest and on the ground: BDS's `/tp` leaves
    /// its copy on the ground (the teleport's `MovePlayer` says so too), even
    /// in the air, until the first move.
    pub fn start_body(&self) -> Body {
        let mut body = Body::at(self.start.feet);
        body.on_ground = true;
        body.jump_boost = self.effect_level(Effect::JumpBoost);
        body.slow_falling = self.effect_level(Effect::SlowFalling) > 0;
        body.levitation = self.effect_level(Effect::Levitation);
        body.weaving = self.effect_level(Effect::Weaving) > 0;
        body.speed = self.effect_level(Effect::Speed);
        body.slowness = self.effect_level(Effect::Slowness);
        body.enchantments = self.enchantments(0);
        body.follow_speed();
        body
    }
}

/// An elytra worn as the server wears it: by a point every 20 of its ticks in a glide
/// (one an input here), and the point that leaves a single use ends the glide (BDS
/// 1.26.51, `worn_*` of `corpus-glide.json`).
#[derive(Debug, Clone, Copy)]
pub struct ElytraWear {
    damage: i32,
    /// Ticks of the glide that goes on, the one that opened it counted.
    glided: u32,
}

impl ElytraWear {
    /// Whether it has a single use left, with which it does not open.
    pub fn used_up(&self) -> bool {
        self.damage >= 431
    }

    /// Before an input of a player that came into it `gliding`: whether the wear of
    /// its tick ends the glide.
    pub fn ends_glide(&mut self, gliding: bool) -> bool {
        self.glided = if gliding { self.glided.max(1) + 1 } else { 0 };
        if self.glided == 0 || !self.glided.is_multiple_of(20) {
            return false;
        }
        self.damage += 1;
        self.used_up()
    }
}

fn corners(fill: &Fill) -> ([i32; 3], [i32; 3]) {
    let lo = [0, 1, 2].map(|a| fill.from[a].min(fill.to[a]));
    let hi = [0, 1, 2].map(|a| fill.from[a].max(fill.to[a]));
    (lo, hi)
}

/// Who produced a trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Implementation {
    /// BDS 1.26.51, measured.
    Bds,
    /// `unastar_rules::movement`.
    Unastar,
    /// oomph-ac/bedsim.
    Bedsim,
}

/// `f32` values with their exact bit patterns: serialized as the shortest
/// decimal (for reading) and the hex bits (authoritative).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Exact<const N: usize>(pub [f32; N]);

#[derive(Serialize, Deserialize)]
struct ExactRepr {
    value: Vec<f32>,
    bits: Vec<String>,
}

impl<const N: usize> Serialize for Exact<N> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ExactRepr {
            value: self.0.to_vec(),
            bits: self
                .0
                .iter()
                .map(|v| format!("{:08x}", v.to_bits()))
                .collect(),
        }
        .serialize(serializer)
    }
}

impl<'de, const N: usize> Deserialize<'de> for Exact<N> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let repr = ExactRepr::deserialize(deserializer)?;
        let bits: Vec<f32> = repr
            .bits
            .iter()
            .map(|b| u32::from_str_radix(b, 16).map(f32::from_bits))
            .collect::<Result<_, _>>()
            .map_err(D::Error::custom)?;
        let values: [f32; N] = bits
            .try_into()
            .map_err(|_| D::Error::custom(format!("expected {N} values")))?;
        if repr.value.len() != N
            || repr
                .value
                .iter()
                .zip(values)
                .any(|(v, b)| v.to_bits() != b.to_bits() && !(v.is_nan() && b.is_nan()))
        {
            return Err(D::Error::custom("value and bits disagree"));
        }
        Ok(Exact(values))
    }
}

/// The state after one input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TickState {
    /// 1-based input number in the scenario.
    pub tick: u32,
    /// The wire position (feet plus 1.62001).
    pub position: Exact<3>,
    /// Velocity carried into the next tick. BDS's is known only on the ticks
    /// it sent a correction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<Exact<3>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_ground: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal_collision: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_collision: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fall_distance: Option<Exact<1>>,
}

impl From<(u32, &Body)> for TickState {
    fn from((tick, body): (u32, &Body)) -> Self {
        TickState {
            tick,
            position: Exact(body.network_position()),
            velocity: Some(Exact(body.velocity)),
            on_ground: Some(body.on_ground),
            horizontal_collision: Some(body.horizontal_collision),
            vertical_collision: Some(body.vertical_collision),
            fall_distance: None,
        }
    }
}

/// One implementation's states for every scenario it ran.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Traces {
    pub implementation: Implementation,
    /// What produced it (version, pinned commit, capture).
    pub source: String,
    pub scenarios: BTreeMap<String, ScenarioTrace>,
}

/// One scenario's states, and what an implementation noted about the run.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScenarioTrace {
    pub ticks: Vec<TickState>,
    /// Velocities the server set (BDS: its `SetActorMotion`), by the tick
    /// they follow.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub velocity_events: BTreeMap<u32, Exact<3>>,
    /// The `minecraft:movement` values BDS sent during the scenario.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub movement_speeds: Vec<Exact<1>>,
    /// What hurt or healed the player, by the input BDS stamped it with;
    /// input 0 is the state the scenario started in (BDS only, and only in a
    /// scenario where it changed).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub harm: BTreeMap<u32, Harm>,
    /// The pose BDS sent (the box's height and the flags), by the input it
    /// changed with; input 0 as in `harm`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub poses: BTreeMap<u32, PoseState>,
}

/// The player's health after an input, and the hurt event with it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Harm {
    /// The hurt event's data: the cause (5 for a fall), not the amount.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hurt: Option<i32>,
    pub health: f32,
    pub absorption: f32,
}

impl Default for Harm {
    /// Unhurt, as a player joins.
    fn default() -> Self {
        Self {
            hurt: None,
            health: 20.0,
            absorption: 0.0,
        }
    }
}

/// The pose BDS's actor data gives the player.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PoseState {
    pub height: f32,
    pub sneaking: bool,
    pub sprinting: bool,
    pub swimming: bool,
    pub crawling: bool,
    pub gliding: bool,
}

impl Default for PoseState {
    /// Standing, as a player joins.
    fn default() -> Self {
        Self {
            height: 1.8,
            sneaking: false,
            sprinting: false,
            swimming: false,
            crawling: false,
            gliding: false,
        }
    }
}

impl ScenarioTrace {
    /// A SHA-256 of the exact values every run of a scenario must repeat:
    /// positions, ground contact, collision flags, the velocities set and the
    /// speeds sent. Not the corrected velocities: which inputs BDS corrects
    /// depends on when the first far input arrives, so two runs read the
    /// velocity on different inputs ([`ScenarioTrace::velocities`]).
    pub fn digest(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        let mut put = |values: &[f32]| {
            for value in values {
                hash.update(value.to_bits().to_le_bytes());
            }
        };
        for state in &self.ticks {
            put(&[f32::from_bits(state.tick)]);
            put(&state.position.0);
            for flag in [
                state.on_ground,
                state.horizontal_collision,
                state.vertical_collision,
            ] {
                put(&[f32::from_bits(flag.map_or(2, u32::from))]);
            }
        }
        for (tick, velocity) in &self.velocity_events {
            put(&[f32::from_bits(*tick)]);
            put(&velocity.0);
        }
        for speed in &self.movement_speeds {
            put(&speed.0);
        }
        hex::encode(hash.finalize())
    }
}

impl ScenarioTrace {
    /// The corrected velocities, by input.
    pub fn velocities(&self) -> BTreeMap<u32, Exact<3>> {
        self.ticks
            .iter()
            .filter_map(|state| Some((state.tick, state.velocity?)))
            .collect()
    }
}

/// The harness's own checks against BDS (`tools/movement-diff/README.md`,
/// "Harness validation"): other BDS runs of the corpus, each reduced to one
/// digest per scenario ([`ScenarioTrace::digest`]), to compare with the
/// committed run.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarnessRuns {
    pub runs: Vec<HarnessRun>,
}

/// One more BDS run of the corpus.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarnessRun {
    /// What the run checks: `repeat`, `offset` or `flags`.
    pub check: HarnessCheck,
    /// The run directory's name.
    pub run: String,
    /// The reported position's offset.
    pub offset: [f32; 3],
    /// Where the input flags came from: `simulation` or `keys`.
    pub flag_source: String,
    /// Each scenario's digest ([`ScenarioTrace::digest`]).
    pub digests: BTreeMap<String, String>,
    /// Each scenario's corrected velocities: equal to the committed run's on
    /// every input both corrected.
    pub velocities: BTreeMap<String, BTreeMap<u32, Exact<3>>>,
    /// Each scenario's harm and poses, where it has any (not in the digest).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub harm: BTreeMap<String, BTreeMap<u32, Harm>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub poses: BTreeMap<String, BTreeMap<u32, PoseState>>,
    /// Scenarios this run is known to differ in from the committed run,
    /// and why.
    #[serde(default)]
    pub differs: BTreeMap<String, String>,
}

/// What a harness run checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessCheck {
    /// The same corpus in another BDS session: repeatability.
    Repeat,
    /// Another reported offset: BDS's copy ignores the reported position.
    Offset,
    /// Input flags from the keys alone: BDS's copy does not depend on the
    /// flags the subject derives from unastar's simulation.
    Flags,
}

/// BDS's velocity after every input where shifted runs show it.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct DenseVelocities {
    pub scenarios: BTreeMap<String, DenseVelocity>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DenseVelocity {
    /// The velocity after each input (`None` where no run corrected it).
    Known { velocities: Vec<Option<Exact<3>>> },
    /// The shifted copies did not move as the original.
    Diverged { reason: String },
}

/// Where the BDS runner played a scenario: the subject's runtime id and the
/// input tick of the scenario's first input (the inputs after it follow one
/// tick apart). The scripted client writes these (`--scenario-log`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScenarioRun {
    pub name: String,
    pub runtime_id: u64,
    pub first_input: u64,
    pub ticks: u32,
}

/// What powder snow does to `body` after an input, which the server and not the
/// movement works out: a hundred-and-fortieth colder in it, two warmer out of it.
pub fn freeze(body: &mut Body, world: &World) {
    let step = if physics::in_powder_snow(world, &body.aabb()) {
        1.0
    } else {
        -2.0
    };
    body.cold = (body.cold + step / 140.0).clamp(0.0, 1.0);
    body.follow_speed();
}

/// Play `scenario` through `unastar_rules::movement`.
pub fn simulate(scenario: &Scenario) -> Result<ScenarioTrace> {
    let mut world = scenario.world()?;
    let mut body = scenario.start_body();
    // The input BDS rests after the start teleport.
    physics::rest(&mut body, &world);
    let mut trace = ScenarioTrace::default();
    let mut wear = scenario.elytra_wear();
    for (tick, input) in (1u32..).zip(scenario.read_inputs()) {
        scenario.change(&mut world, tick - 1)?;
        if let Some(velocity) = scenario.velocity_after(tick - 1) {
            body.velocity = velocity;
        }
        if !input.controls.pitch.is_finite() {
            // BDS throws the whole input away.
            trace.ticks.push(TickState::from((tick, &body)));
            continue;
        }
        body.enchantments = scenario.enchantments(tick);
        body.gliding &= scenario.wears_elytra(tick) && !wear.ends_glide(body.gliding);
        body.elytra = scenario.elytra(tick) && !wear.used_up();
        let changes = physics::step(&mut body, &input.controls, &world);
        freeze(&mut body, &world);
        if changes.frozen {
            bail!("tick {tick}: the scenario world is not loaded around the player");
        }
        trace.ticks.push(TickState::from((tick, &body)));
    }
    for event in &scenario.events {
        if let Some(velocity) = event.velocity {
            trace.velocity_events.insert(event.after, Exact(velocity));
        }
    }
    Ok(trace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_specs_resolve_and_spell_every_state() {
        let slab = BlockSpec {
            name: "minecraft:smooth_stone_slab".into(),
            states: [(
                "minecraft:vertical_half".to_owned(),
                StateJson::Str("top".into()),
            )]
            .into(),
        }
        .resolve()
        .unwrap();
        assert_eq!(
            slab.command_text(),
            "smooth_stone_slab [\"minecraft:vertical_half\"=\"top\"]"
        );
        let stone = BlockSpec {
            name: "minecraft:stone".into(),
            states: BTreeMap::new(),
        };
        assert_eq!(stone.resolve().unwrap().command_text(), "stone");
    }

    #[test]
    fn a_setblock_names_a_place_and_a_state() {
        let (pos, block) = set_block("0 100 -2 stone").unwrap();
        assert_eq!(pos, [0, 100, -2]);
        assert_eq!(block.command_text(), "stone");
        let slab = "smooth_stone_slab [\"minecraft:vertical_half\"=\"top\"]";
        let (_, block) = set_block(&format!("1 2 3 {slab}")).unwrap();
        assert_eq!(block.command_text(), slab);
        for bad in ["0 100 stone", "0 100 2", "0 100 2 stone open", "0 1 2 ston"] {
            assert!(set_block(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn gear_comes_from_loot_tables_and_is_read_back_from_its_nbt() {
        let boots: Gear = serde_json::from_str(
            r#"{"slot": "feet", "item": "diamond_boots", "enchantment": ["depth_strider", 3]}"#,
        )
        .unwrap();
        assert_eq!(
            boots.command(),
            "/loot replace entity @s slot.armor.feet 0 loot \"movement/diamond_boots_depth_strider_3\""
        );
        let enchanted = |id: u8, level: u8| {
            [
                b"\x02\x02\x00id".as_slice(),
                &[id, 0],
                b"\x02\x03\x00lvl",
                &[level, 0],
            ]
            .concat()
        };
        assert!(boots.is_in(&enchanted(7, 3)));
        assert!(!boots.is_in(&enchanted(7, 2)));
        assert!(!boots.is_in(&enchanted(36, 3)));
        let elytra: Gear =
            serde_json::from_str(r#"{"slot": "chest", "item": "elytra", "damage": 431}"#).unwrap();
        assert_eq!(
            elytra.command(),
            "/replaceitem entity @s slot.armor.chest 0 elytra 1 431"
        );
        assert!(elytra.is_in(b"\x03\x06\x00Damage\xaf\x01\x00\x00"));
        assert!(!elytra.is_in(b""));
    }

    #[test]
    fn a_pitch_may_be_no_number() {
        let pitch = |text: &str| serde_json::from_str::<Segment>(text).map(|s| s.pitch);
        assert!(
            pitch(r#"{"ticks": 1, "pitch": "NaN"}"#)
                .unwrap()
                .unwrap()
                .is_nan()
        );
        assert_eq!(
            pitch(r#"{"ticks": 1, "pitch": -320}"#).unwrap(),
            Some(-320.0)
        );
        assert_eq!(pitch(r#"{"ticks": 1}"#).unwrap(), None);
        assert!(pitch(r#"{"ticks": 1, "pitch": "up"}"#).is_err());
    }

    #[test]
    fn exact_values_round_trip_through_their_bits() {
        let exact = Exact([0.1f32, -0.0, 1.620_01]);
        let text = serde_json::to_string(&exact).unwrap();
        let back: Exact<3> = serde_json::from_str(&text).unwrap();
        assert_eq!(back.0.map(f32::to_bits), exact.0.map(f32::to_bits));
    }
}
