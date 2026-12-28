//! World-wide gameplay state shared by every gameplay system: difficulty,
//! game rules and the world clock.
//!
//! These are ECS resources inserted by `GameServer`. Systems read them
//! instead of scanning the StartGame template; the systems in
//! `world::clock` advance the clock and replicate changes to players.
//!
//! They are saved with the world's level data (`crate::world::level_data`):
//! the clock and game rules are restored when the world loads; the
//! difficulty comes from the configuration at every start, as BDS takes it
//! from `server.properties`.

use std::sync::Arc;

use bevy_ecs::prelude::Resource;
use jolyne::valentine::StartGamePacket;
use jolyne::valentine::types::{
    EnumsSharedTypesLegacyDifficulty, GameRule as WireGameRule, GameRuleRuleValue,
    GameRulesChangedPacketData,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use unastar_data::game_rules::{GameRuleDefault, GameRuleValue};

use crate::command::exec::{OperatorList, PermissionLevel};
use crate::entity::components::GameMode;
use crate::entity::player_life::sleep::Tally;
use crate::server::game::roster::SleepingPlayers;

/// Level difficulty, as Bedrock numbers it on the wire.
#[derive(
    Resource, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Difficulty {
    Peaceful = 0,
    #[default]
    Easy = 1,
    Normal = 2,
    Hard = 3,
}

impl Difficulty {
    pub const fn wire(self) -> u32 {
        self as u32
    }

    /// The StartGame level setting.
    pub const fn legacy(self) -> EnumsSharedTypesLegacyDifficulty {
        match self {
            Self::Peaceful => EnumsSharedTypesLegacyDifficulty::Peaceful,
            Self::Easy => EnumsSharedTypesLegacyDifficulty::Easy,
            Self::Normal => EnumsSharedTypesLegacyDifficulty::Normal,
            Self::Hard => EnumsSharedTypesLegacyDifficulty::Hard,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "peaceful" | "p" | "0" => Self::Peaceful,
            "easy" | "e" | "1" => Self::Easy,
            "normal" | "n" | "2" => Self::Normal,
            "hard" | "h" | "3" => Self::Hard,
            _ => return None,
        })
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Peaceful => "peaceful",
            Self::Easy => "easy",
            Self::Normal => "normal",
            Self::Hard => "hard",
        }
    }
}

/// One of the game rules [`GameRules`] holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameRule {
    DoDaylightCycle,
    RecipesUnlock,
    DoLimitedCrafting,
    DoMobLoot,
    DoMobSpawning,
    DoTileDrops,
    DrowningDamage,
    FallDamage,
    FireDamage,
    KeepInventory,
    MobGriefing,
    NaturalRegeneration,
    DoImmediateRespawn,
    ShowDeathMessages,
    FreezeDamage,
    Pvp,
    TntExplodes,
    TntExplosionDropDecay,
    RespawnBlocksExplode,
}

impl GameRule {
    /// Every typed rule (`GameRulesChanged` order comes from the captured
    /// defaults, `unastar_data::game_rules`).
    pub const ALL: [Self; 19] = [
        Self::DoDaylightCycle,
        Self::RecipesUnlock,
        Self::DoLimitedCrafting,
        Self::DoMobLoot,
        Self::DoMobSpawning,
        Self::DoTileDrops,
        Self::DrowningDamage,
        Self::FallDamage,
        Self::FireDamage,
        Self::KeepInventory,
        Self::MobGriefing,
        Self::NaturalRegeneration,
        Self::DoImmediateRespawn,
        Self::ShowDeathMessages,
        Self::FreezeDamage,
        Self::Pvp,
        Self::TntExplodes,
        Self::TntExplosionDropDecay,
        Self::RespawnBlocksExplode,
    ];

    /// The rule's name as BDS sends it (`GameRulesChanged` at join).
    pub const fn name(self) -> &'static str {
        match self {
            Self::DoDaylightCycle => "doDayLightCycle",
            Self::RecipesUnlock => "recipesUnlock",
            Self::DoLimitedCrafting => "doLimitedCrafting",
            Self::DoMobLoot => "doMobLoot",
            Self::DoMobSpawning => "doMobSpawning",
            Self::DoTileDrops => "doTileDrops",
            Self::DrowningDamage => "drowningDamage",
            Self::FallDamage => "fallDamage",
            Self::FireDamage => "fireDamage",
            Self::KeepInventory => "keepInventory",
            Self::MobGriefing => "mobGriefing",
            Self::NaturalRegeneration => "naturalRegeneration",
            Self::DoImmediateRespawn => "doImmediateRespawn",
            Self::ShowDeathMessages => "showDeathMessages",
            Self::FreezeDamage => "freezeDamage",
            Self::Pvp => "pvp",
            Self::TntExplodes => "tntExplodes",
            Self::TntExplosionDropDecay => "tntExplosionDropDecay",
            Self::RespawnBlocksExplode => "respawnBlocksExplode",
        }
    }

    /// The rule a command names, ignoring case (`keepinventory`).
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|rule| rule.name().eq_ignore_ascii_case(name))
    }
}

/// The name of the integer rule [`GameRules::players_sleeping_percentage`]
/// holds, as BDS sends it.
pub const PLAYERS_SLEEPING_PERCENTAGE: &str = "playersSleepingPercentage";

/// BDS's game rules with BDS's defaults (`unastar_data::game_rules`, the
/// captured join `GameRulesChanged`). The rules gameplay reads are typed
/// fields; every other captured rule keeps its value in `other`, so
/// `/gamerule` and the join list cover exactly what BDS has.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct GameRules {
    pub keep_inventory: bool,
    pub do_immediate_respawn: bool,
    pub show_death_messages: bool,
    pub natural_regeneration: bool,
    pub do_mob_spawning: bool,
    pub mob_griefing: bool,
    pub do_daylight_cycle: bool,
    /// Items reaching an inventory unlock recipes (`crafting::unlocks`).
    pub recipes_unlock: bool,
    /// Only unlocked recipes can be crafted (`crafting::unlocks`).
    pub do_limited_crafting: bool,
    pub do_mob_loot: bool,
    /// Broken blocks drop items and experience (`server::game::block_drops`).
    pub do_tile_drops: bool,
    pub fall_damage: bool,
    pub fire_damage: bool,
    pub drowning_damage: bool,
    pub freeze_damage: bool,
    /// Players can hurt each other with melee hits (`player_life::pvp`).
    pub pvp: bool,
    /// `playersSleepingPercentage`: the share of players that must sleep
    /// for the night to pass (`player_life::sleep`).
    pub players_sleeping_percentage: i32,
    /// TNT can be lit (`server::game::explosion`).
    pub tnt_explodes: bool,
    /// TNT explosions drop each block with a chance of one in the power.
    pub tnt_explosion_drop_decay: bool,
    /// Respawn anchors outside the nether explode when used.
    pub respawn_blocks_explode: bool,
    /// Captured rules without a typed field that were changed from BDS's default.
    other: Vec<(&'static str, GameRuleValue)>,
}

impl Default for GameRules {
    fn default() -> Self {
        let mut rules = Self {
            keep_inventory: false,
            do_immediate_respawn: false,
            show_death_messages: true,
            natural_regeneration: true,
            do_mob_spawning: true,
            mob_griefing: true,
            do_daylight_cycle: true,
            recipes_unlock: true,
            do_limited_crafting: false,
            do_mob_loot: true,
            do_tile_drops: true,
            fall_damage: true,
            fire_damage: true,
            drowning_damage: true,
            freeze_damage: true,
            pvp: true,
            players_sleeping_percentage: 100,
            tnt_explodes: true,
            tnt_explosion_drop_decay: false,
            respawn_blocks_explode: true,
            other: Vec::new(),
        };
        // The captured defaults are the source of truth for typed rules too.
        for rule in unastar_data::game_rules::vanilla() {
            match (GameRule::from_name(&rule.name), rule.value) {
                (Some(typed), GameRuleValue::Bool(value)) => rules.set(typed, value),
                (None, GameRuleValue::Int(value)) if rule.name == PLAYERS_SLEEPING_PERCENTAGE => {
                    rules.players_sleeping_percentage = value;
                }
                _ => {}
            }
        }
        rules
    }
}

impl GameRules {
    fn slot(&mut self, rule: GameRule) -> &mut bool {
        match rule {
            GameRule::DoDaylightCycle => &mut self.do_daylight_cycle,
            GameRule::RecipesUnlock => &mut self.recipes_unlock,
            GameRule::DoLimitedCrafting => &mut self.do_limited_crafting,
            GameRule::DoMobLoot => &mut self.do_mob_loot,
            GameRule::DoMobSpawning => &mut self.do_mob_spawning,
            GameRule::DoTileDrops => &mut self.do_tile_drops,
            GameRule::DrowningDamage => &mut self.drowning_damage,
            GameRule::FallDamage => &mut self.fall_damage,
            GameRule::FireDamage => &mut self.fire_damage,
            GameRule::KeepInventory => &mut self.keep_inventory,
            GameRule::MobGriefing => &mut self.mob_griefing,
            GameRule::NaturalRegeneration => &mut self.natural_regeneration,
            GameRule::DoImmediateRespawn => &mut self.do_immediate_respawn,
            GameRule::ShowDeathMessages => &mut self.show_death_messages,
            GameRule::FreezeDamage => &mut self.freeze_damage,
            GameRule::Pvp => &mut self.pvp,
            GameRule::TntExplodes => &mut self.tnt_explodes,
            GameRule::TntExplosionDropDecay => &mut self.tnt_explosion_drop_decay,
            GameRule::RespawnBlocksExplode => &mut self.respawn_blocks_explode,
        }
    }

    pub const fn get(&self, rule: GameRule) -> bool {
        match rule {
            GameRule::DoDaylightCycle => self.do_daylight_cycle,
            GameRule::RecipesUnlock => self.recipes_unlock,
            GameRule::DoLimitedCrafting => self.do_limited_crafting,
            GameRule::DoMobLoot => self.do_mob_loot,
            GameRule::DoMobSpawning => self.do_mob_spawning,
            GameRule::DoTileDrops => self.do_tile_drops,
            GameRule::DrowningDamage => self.drowning_damage,
            GameRule::FallDamage => self.fall_damage,
            GameRule::FireDamage => self.fire_damage,
            GameRule::KeepInventory => self.keep_inventory,
            GameRule::MobGriefing => self.mob_griefing,
            GameRule::NaturalRegeneration => self.natural_regeneration,
            GameRule::DoImmediateRespawn => self.do_immediate_respawn,
            GameRule::ShowDeathMessages => self.show_death_messages,
            GameRule::FreezeDamage => self.freeze_damage,
            GameRule::Pvp => self.pvp,
            GameRule::TntExplodes => self.tnt_explodes,
            GameRule::TntExplosionDropDecay => self.tnt_explosion_drop_decay,
            GameRule::RespawnBlocksExplode => self.respawn_blocks_explode,
        }
    }

    pub fn set(&mut self, rule: GameRule, value: bool) {
        *self.slot(rule) = value;
    }

    /// `sendCommandFeedback`: whether players are told what their commands
    /// did.
    pub fn sends_command_feedback(&self) -> bool {
        !matches!(
            self.value("sendCommandFeedback"),
            Some((_, GameRuleValue::Bool(false)))
        )
    }

    /// `doEntityDrops`: whether what is no mob (a falling block that finds
    /// no place, a boat or minecart that breaks) drops its item.
    pub fn drops_entities(&self) -> bool {
        !matches!(
            self.value("doEntityDrops"),
            Some((_, GameRuleValue::Bool(false)))
        )
    }

    /// The value of a rule without a typed field, by BDS's spelling. Cheap
    /// enough for every tick, unlike [`Self::value`].
    fn untyped(&self, name: &str) -> Option<GameRuleValue> {
        let changed = self.other.iter().find(|(rule, _)| *rule == name);
        changed.map(|(_, value)| *value).or_else(|| {
            let rules = unastar_data::game_rules::vanilla();
            Some(rules.iter().find(|rule| rule.name == name)?.value)
        })
    }

    /// `commandBlocksEnabled`: whether stored commands run.
    pub fn command_blocks_enabled(&self) -> bool {
        self.untyped("commandBlocksEnabled") != Some(GameRuleValue::Bool(false))
    }

    /// `invisibleArmor`: whether players may have their armour not drawn.
    pub fn hides_armor(&self) -> bool {
        self.untyped("invisibleArmor") == Some(GameRuleValue::Bool(true))
    }

    /// `commandBlockOutput`: whether operators are told what command blocks
    /// did.
    pub fn command_block_output(&self) -> bool {
        self.untyped("commandBlockOutput") != Some(GameRuleValue::Bool(false))
    }

    /// `maxCommandChainLength`: the most chain blocks run in a tick. Never
    /// more than BDS's default, whatever the rule says.
    pub fn max_command_chain_length(&self) -> u32 {
        const DEFAULT: i32 = 65_535;
        match self.untyped("maxCommandChainLength") {
            Some(GameRuleValue::Int(length)) => length.clamp(0, DEFAULT) as u32,
            _ => DEFAULT as u32,
        }
    }

    /// One gameplay rule as `GameRulesChanged` carries it.
    pub fn wire(&self, rule: GameRule) -> WireGameRule {
        self.wire_named(rule.name())
            .expect("every gameplay rule is a captured BDS rule")
    }

    /// Every BDS rule with its current value, in BDS's join order.
    pub fn iter(&self) -> impl Iterator<Item = (&'static GameRuleDefault, GameRuleValue)> + '_ {
        unastar_data::game_rules::vanilla().iter().map(move |rule| {
            let value = match GameRule::from_name(&rule.name) {
                Some(typed) => GameRuleValue::Bool(self.get(typed)),
                None if rule.name == PLAYERS_SLEEPING_PERCENTAGE => {
                    GameRuleValue::Int(self.players_sleeping_percentage)
                }
                None => self
                    .other
                    .iter()
                    .find(|(name, _)| *name == rule.name)
                    .map_or(rule.value, |(_, value)| *value),
            };
            (rule, value)
        })
    }

    /// A rule by name, ignoring case (`keepinventory`).
    pub fn value(&self, name: &str) -> Option<(&'static GameRuleDefault, GameRuleValue)> {
        self.iter()
            .find(|(rule, _)| rule.name.eq_ignore_ascii_case(name))
    }

    /// Sets a rule by name (ignoring case); the value must have the rule's
    /// type. Returns the rule, or `None` for an unknown name or wrong type.
    pub fn set_value(
        &mut self,
        name: &str,
        value: GameRuleValue,
    ) -> Option<&'static GameRuleDefault> {
        let (rule, current) = self.value(name)?;
        if std::mem::discriminant(&current) != std::mem::discriminant(&value) {
            return None;
        }
        match (GameRule::from_name(&rule.name), value) {
            (Some(typed), GameRuleValue::Bool(value)) => self.set(typed, value),
            (None, GameRuleValue::Int(value)) if rule.name == PLAYERS_SLEEPING_PERCENTAGE => {
                self.players_sleeping_percentage = value;
            }
            _ => match self.other.iter_mut().find(|(n, _)| *n == rule.name) {
                Some((_, slot)) => *slot = value,
                None => self.other.push((rule.name.as_str(), value)),
            },
        }
        Some(rule)
    }

    /// One rule by name as `GameRulesChanged` carries it.
    pub fn wire_named(&self, name: &str) -> Option<WireGameRule> {
        self.value(name).map(|(rule, value)| wire_rule(rule, value))
    }

    /// Every rule, for StartGame and the join `GameRulesChanged`.
    pub fn packet_data(&self) -> GameRulesChangedPacketData {
        GameRulesChangedPacketData {
            rules_list: self
                .iter()
                .map(|(rule, value)| wire_rule(rule, value))
                .collect(),
        }
    }
}

fn wire_rule(rule: &GameRuleDefault, value: GameRuleValue) -> WireGameRule {
    WireGameRule {
        rule_name: rule.name.as_str().into(),
        rule_can_be_modified: rule.editable,
        rule_value: match value {
            GameRuleValue::Bool(v) => GameRuleRuleValue::Bool(v),
            GameRuleValue::Int(v) => GameRuleRuleValue::Int32(v),
            GameRuleValue::Float(v) => GameRuleRuleValue::Float(v),
        },
    }
}

/// The world clock in ticks since the world was created. Time of day is
/// `ticks % 24000`, 0 being sunrise.
///
/// BDS keeps the clock in an `i32`: it never exceeds [`WorldTime::MAX`].
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WorldTime {
    /// Signed like BDS's: `/time set -5` keeps a clock of -5.
    pub ticks: i64,
    /// `/time pause`: the clock stands until `/time resume`.
    pub paused: bool,
}

impl WorldTime {
    /// A running clock at `ticks`.
    pub const fn at(ticks: i64) -> Self {
        Self {
            ticks,
            paused: false,
        }
    }

    pub const DAY_TICKS: i64 = 24_000;
    /// The largest clock value; the next tick restarts the clock at 1.
    pub const MAX: i64 = i32::MAX as i64;
    /// The smallest clock value (`/time set` takes any `i32`).
    pub const MIN: i64 = i32::MIN as i64;

    /// The tick of the day, `0..24000` also for a negative clock (measured:
    /// a clock of -5 reads daytime 23995).
    pub const fn time_of_day(self) -> i64 {
        self.ticks.rem_euclid(Self::DAY_TICKS)
    }

    /// One tick of the daylight cycle (BDS wraps the clock at `i32::MAX`
    /// to 0 before counting the tick).
    pub fn advance(&mut self) {
        if self.ticks >= Self::MAX {
            self.ticks = 0;
        }
        self.ticks += 1;
    }

    /// The clock as the wire carries it.
    pub fn wire(self) -> i32 {
        i32::try_from(self.ticks).expect("the world clock stays within i32")
    }
}

/// What StartGame announces about the world, shared with the connection
/// tasks that build StartGame off the game thread. The clock systems
/// publish the live resources into it every tick.
#[derive(Resource, Debug, Clone, Default)]
pub struct StartGameWorldState(Arc<Mutex<StartGameSnapshot>>, Arc<Mutex<Vec<FirstJoin>>>);

/// Somebody who joins for the first time and waits to hear where it stands.
#[derive(Debug)]
pub struct FirstJoin {
    /// Takes the place, in the players' `Position` convention. Dropped, it is the
    /// world spawn itself.
    pub answer: oneshot::Sender<glam::DVec3>,
    /// Ticks it has waited for the ground to load.
    pub waited: u32,
}

/// How long a first join waits for its place around the world spawn.
const FIRST_PLACE_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

#[derive(Debug, Clone, Default)]
struct StartGameSnapshot {
    time: WorldTime,
    difficulty: Difficulty,
    rules: GameRules,
    /// Ticks the level has run, over every start (`currentTick`).
    level_tick: u64,
    /// The world spawn a command set or the level data holds.
    world_spawn: Option<glam::IVec3>,
    /// Who sleeps and who does not count for the night skip.
    sleepers: Tally,
    /// The default game mode an operator chose since the start.
    default_game_mode: Option<GameMode>,
    /// Who may do what.
    operators: OperatorList,
    /// Whether cheats/commands are enabled, if changed since startup.
    commands_enabled: Option<bool>,
}

impl StartGameWorldState {
    pub fn publish(&self, time: WorldTime, difficulty: Difficulty, rules: &GameRules) {
        let mut snapshot = self.0.lock();
        snapshot.time = time;
        snapshot.difficulty = difficulty;
        if snapshot.rules != *rules {
            snapshot.rules = rules.clone();
        }
    }

    /// Publish the levels players join with.
    pub fn set_operators(&self, operators: &OperatorList) {
        let mut snapshot = self.0.lock();
        if snapshot.operators != *operators {
            snapshot.operators = operators.clone();
        }
    }

    /// The level a player joins with ([`OperatorList::level`]).
    pub fn level(&self, name: &str, xuid: Option<&str>) -> PermissionLevel {
        self.0.lock().operators.level(name, xuid)
    }

    /// The world clock as last published.
    pub fn time(&self) -> WorldTime {
        self.0.lock().time
    }

    /// Publish who sleeps (`player_life::sleep`, every tick).
    pub fn set_sleepers(&self, sleepers: Tally) {
        self.0.lock().sleepers = sleepers;
    }

    /// The sleeping-players counts a player joining as one of `online` is
    /// sent before StartGame.
    pub fn sleeping_players(&self, online: usize) -> SleepingPlayers {
        let snapshot = self.0.lock();
        snapshot
            .sleepers
            .counts(online, snapshot.rules.players_sleeping_percentage)
    }

    pub fn set_default_game_mode(&self, mode: GameMode) {
        self.0.lock().default_game_mode = Some(mode);
    }

    /// The default game mode an operator chose since the start, if one did.
    pub fn default_game_mode(&self) -> Option<GameMode> {
        self.0.lock().default_game_mode
    }

    /// Publishes a live `allow-cheats` override for subsequent joins.
    pub fn set_commands_enabled(&self, enabled: bool) {
        self.0.lock().commands_enabled = Some(enabled);
    }

    /// The live `allow-cheats` override, if changed since startup.
    pub fn commands_enabled(&self) -> Option<bool> {
        self.0.lock().commands_enabled
    }

    pub fn set_level_tick(&self, tick: u64) {
        self.0.lock().level_tick = tick;
    }

    pub fn set_world_spawn(&self, spawn: Option<glam::IVec3>) {
        self.0.lock().world_spawn = spawn;
    }

    /// The world spawn a command set or the level data holds.
    pub fn world_spawn(&self) -> Option<glam::IVec3> {
        self.0.lock().world_spawn
    }

    /// Asks the game thread for a place around the world spawn
    /// (`player_life::spread`).
    pub fn ask_first_place(&self) -> oneshot::Receiver<glam::DVec3> {
        let (answer, place) = oneshot::channel();
        self.1.lock().push(FirstJoin { answer, waited: 0 });
        place
    }

    /// The answer to [`Self::ask_first_place`]; `None`, the world spawn itself,
    /// when there is no place or none in time.
    pub async fn first_place(&self) -> Option<glam::DVec3> {
        let place = tokio::time::timeout(FIRST_PLACE_WAIT, self.ask_first_place());
        place.await.ok()?.ok()
    }

    /// Those who asked for a place.
    pub fn take_first_joins(&self) -> Vec<FirstJoin> {
        std::mem::take(&mut *self.1.lock())
    }

    /// `joins` ask again in the next tick.
    pub fn keep_first_joins(&self, joins: Vec<FirstJoin>) {
        self.1.lock().extend(joins);
    }

    /// Write the level time, clock, difficulty, game rules and world spawn
    /// into a player's StartGame. Measured (BDS 1.26.51 rejoin after a
    /// restart, `tools/bds-sweep/level_data.py`): `level_current_time` is
    /// the ticks the level has run (`/time query gametime`, 751 while the
    /// clock read 4321), `day_cycle_stop_time` the clock (4321; 32 in the
    /// member join capture, where both read 32) and
    /// `default_spawn_block_position` the world spawn.
    pub fn apply(&self, start: &mut StartGamePacket) {
        let snapshot = self.0.lock();
        start.level_current_time = snapshot.level_tick;
        start.settings.day_cycle_stop_time = snapshot.time.wire();
        start.settings.game_difficulty = snapshot.difficulty.legacy();
        start.settings.rule_data = snapshot.rules.packet_data();
        if let Some(spawn) = snapshot.world_spawn {
            start.settings.default_spawn_block_position = jolyne::valentine::types::BlockPos {
                x: spawn.x,
                y: spawn.y,
                z: spawn.z,
            };
        }
        if let Some(commands_enabled) = snapshot.commands_enabled {
            start.settings.commands_enabled = commands_enabled;
        }
    }
}
