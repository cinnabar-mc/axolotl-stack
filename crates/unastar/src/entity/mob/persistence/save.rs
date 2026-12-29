//! Encoding a mob as Bedrock actor NBT (the tag table is in the `persistence` module docs).

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::DataItemEntryPayload;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use zuri_nbt::{NBTTag, tag};

use crate::dimension::Dimension;
use crate::dimension::portal::passers::CameThrough;
use crate::ecs::resources::TickCounter;
use crate::entity::components::{AirSupply, OnGround, Position, Rotation, Tags, Velocity};
use crate::entity::definition::DefinitionState;
use crate::entity::definition::attributes::ActorAttributes;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::{ActorProperties, NamedPropertyValue};
use crate::entity::mob::components::spawn_entity::SpawnEntityTimers;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{
    BreedableConfig, ExperienceRewardConfig, NameableConfig, Timer, TransformationDue,
};
use crate::entity::mob::interaction::bribe;
use crate::entity::mob::interaction::naming::{CustomName, NameShown};
use crate::entity::mob::life::ageing::BabyAge;
use crate::entity::mob::life::pets;
use crate::entity::mob::state::{BreedCooldown, InLove, Persistent};
use crate::entity::mob::{MobArchetype, MobKind};
use crate::entity::spawning::{NaturalMob, SurfaceMob};
use crate::item::nbt::{COMPONENTS, write_sorted};

use super::{
    DIMENSION, PORTAL_COOLDOWN, TIMER_AT, TIMER_FIRED, TIMER_REMAINING, TIMER_SPAN, TRANSFORMATION,
};

pub(super) fn list<T: Into<NBTTag>>(values: impl IntoIterator<Item = T>) -> NBTTag {
    NBTTag::List(tag::List(values.into_iter().map(Into::into).collect()))
}

/// Tags a record goes without when the actor has nothing to put there: one
/// that is missing was dropped, not forgotten, so [`KeptTags`] leaves it out.
const OPTIONAL_TAGS: [&str; 20] = [
    "ActiveEffects",
    "Age",
    "BreedCooldown",
    "ChestItems",
    "CustomName",
    "CustomNameVisible",
    DIMENSION,
    "GrowthPaused",
    "InLove",
    "InventoryVersion",
    "LeasherID",
    "LinksTag",
    PORTAL_COOLDOWN,
    "Persistent",
    "Tags",
    "entries",
    TIMER_AT,
    TIMER_FIRED,
    TIMER_REMAINING,
    TIMER_SPAN,
];

/// Tags this server once wrote and BDS never did: the side of a shulker, which finds it anew.
const OLD_TAGS: [&str; 1] = ["AttachFace"];

/// What the record of a vehicle, an end crystal or a shulker says that this
/// server does not run: the command of a command block minecart, the block a
/// minecart shows, a loot table no pack here has, whatever holds a crystal's
/// beam. It is written back as it came, so that a world made on BDS loses
/// none of it by being loaded here.
#[derive(Component, Debug, Clone)]
#[component(storage = "SparseSet")]
pub(super) struct KeptTags(HashMap<String, NBTTag>);

impl KeptTags {
    /// Everything of `record` that [`encode_mob`] may not write itself.
    /// (What it always writes takes the place of the kept.)
    pub(super) fn of(record: &HashMap<String, NBTTag>) -> Self {
        let kept = record
            .iter()
            .filter(|(name, value)| {
                // Only the storage key was in it, which is left out as it is read.
                let emptied = *name == COMPONENTS
                    && matches!(value, NBTTag::Compound(value) if value.0.is_empty());
                let name = name.as_str();
                !(emptied || OPTIONAL_TAGS.contains(&name) || OLD_TAGS.contains(&name))
            })
            .map(|(name, value)| (name.clone(), value.clone()));
        Self(kept.collect())
    }

    /// The loot table a container was generated with and its seed.
    pub(super) fn loot(&self) -> Option<(String, i64)> {
        let path = match self.0.get(LOOT_TABLE)? {
            NBTTag::String(path) if !path.0.is_empty() => path.0.clone(),
            _ => return None,
        };
        let seed = match self.0.get(LOOT_SEED) {
            Some(NBTTag::Int(seed)) => i64::from(seed.0),
            Some(NBTTag::Long(seed)) => seed.0,
            _ => 0,
        };
        Some((path, seed))
    }

    /// The loot was rolled: it is not to be rolled again.
    pub(super) fn forget_loot(&mut self) {
        self.0.remove(LOOT_TABLE);
        self.0.remove(LOOT_SEED);
    }
}

const LOOT_TABLE: &str = "LootTable";
const LOOT_SEED: &str = "LootTableSeed";

/// Encode one mob as Bedrock actor NBT. `mob` must be a mob entity. The same
/// state always gives the same bytes: the autosave compares them to tell
/// whether a mob changed.
pub(super) fn encode_mob(world: &World, mob: Entity, unique_id: i64) -> Vec<u8> {
    let archetype = &world.get::<MobKind>(mob).expect("saved actors are mobs").0;
    let state = world
        .get::<DefinitionState>(mob)
        .expect("every mob has a definition");
    let mut position = world
        .get::<Position>(mob)
        .expect("every mob has a position")
        .0;
    let above_feet = super::above_feet(&archetype.identifier);
    position.y += above_feet;
    let rotation = world
        .get::<Rotation>(mob)
        .expect("every mob has a rotation");
    let velocity = world.get::<Velocity>(mob).map_or(DVec3::ZERO, |v| v.0);

    let mut fields = HashMap::new();
    let mut put = |name: &str, value: NBTTag| {
        fields.insert(name.to_owned(), value);
    };
    put(
        "identifier",
        NBTTag::String(archetype.identifier.as_ref().into()),
    );
    put("UniqueID", NBTTag::Long(unique_id.into()));
    put(
        "Pos",
        list(position.to_array().map(|v| tag::Float(v as f32))),
    );
    if above_feet > 0.0 {
        put(super::AT_ORIGIN, NBTTag::Byte(1.into()));
    }
    put(
        "Rotation",
        list([tag::Float(rotation.yaw), tag::Float(rotation.pitch)]),
    );
    put(
        "Motion",
        list(velocity.to_array().map(|v| tag::Float(v as f32))),
    );
    put(
        "OnGround",
        NBTTag::Byte(u8::from(world.get::<OnGround>(mob).is_some_and(|g| g.0)).into()),
    );
    put(
        "definitions",
        list(
            std::iter::once(format!("+{}", archetype.identifier))
                .chain(
                    state
                        .group_history()
                        .map(|(group, added)| format!("{}{group}", if added { '+' } else { '-' })),
                )
                .map(tag::String),
        ),
    );
    let attributes = super::attributes::save(world, mob);
    if !attributes.is_empty() {
        put("Attributes", list(attributes));
    }
    if let Some(properties) = world.get::<ActorProperties>(mob) {
        let mut saved = HashMap::new();
        for (name, value) in properties.named_values() {
            let value = match value {
                NamedPropertyValue::Bool(v) => NBTTag::Byte(u8::from(v).into()),
                NamedPropertyValue::Int(v) => NBTTag::Int(v.into()),
                NamedPropertyValue::Float(v) => NBTTag::Float(v.into()),
                NamedPropertyValue::Enum(v) => NBTTag::String(v.into()),
            };
            saved.insert(name.to_owned(), value);
        }
        put("properties", NBTTag::Compound(saved.into()));
    }
    if let Some(air) = world.get::<AirSupply>(mob) {
        let (least, most) = (i32::from(i16::MIN), i32::from(i16::MAX));
        let left = air.current_ticks.clamp(least, most) as i16;
        put("Air", NBTTag::Short(left.into()));
    }
    if world.get::<Persistent>(mob).is_some() {
        put("Persistent", NBTTag::Byte(1.into()));
    }
    if let Some(colour) = crate::entity::mob::components::color::color_of(world, mob) {
        put("Color", NBTTag::Byte(colour.into()));
    }
    for (name, value) in nature(world, mob, archetype) {
        put(name, value);
    }
    let now = current_tick(world);
    if let Some(love) = world.get::<InLove>(mob)
        && love.until_tick > now
    {
        put(
            "InLove",
            NBTTag::Int(remaining_ticks(love.until_tick, now).into()),
        );
    }
    if let Some(cooldown) = world.get::<BreedCooldown>(mob)
        && cooldown.until_tick > now
    {
        put(
            "BreedCooldown",
            NBTTag::Int(remaining_ticks(cooldown.until_tick, now).into()),
        );
    }
    // `Never` is recreated by the ageable composition and not stored.
    let growth = match world.get::<BabyAge>(mob) {
        Some(BabyAge::Growing { grow_tick }) => Some((remaining_ticks(*grow_tick, now), false)),
        Some(BabyAge::Paused { remaining }) => Some((remaining_ticks(*remaining, 0), true)),
        Some(BabyAge::Never) | None => None,
    };
    if let Some((remaining, paused)) = growth {
        put("Age", NBTTag::Int((-remaining).into()));
        put("GrowthPaused", NBTTag::Byte(u8::from(paused).into()));
    }
    if let Some(timers) = world.get::<SpawnEntityTimers>(mob) {
        put("entries", timers.to_nbt(now));
    }
    if let Some(timer) = world.get::<Timer>(mob) {
        let at = i64::try_from(timer.deadline).unwrap_or(i64::MAX);
        put(TIMER_AT, NBTTag::Long(at.into()));
        put(TIMER_FIRED, NBTTag::Byte(u8::from(timer.fired).into()));
    }
    if let Some(due) = world.get::<TransformationDue>(mob) {
        put(
            TRANSFORMATION,
            NBTTag::Int(remaining_ticks(due.0, now).into()),
        );
    }
    for (name, value) in crate::entity::mob::gear::persist::save(world, mob) {
        put(name, value);
    }
    if let Some((name, value)) = super::effects::save(world, mob) {
        put(name, value);
    }
    let shorn = world
        .get::<ActorFlags>(mob)
        .is_some_and(|flags| flags.get(actor_flags::SHEARED).unwrap_or(false));
    put("Sheared", NBTTag::Byte(u8::from(shorn).into()));
    if archetype.native.slime.is_some()
        && let Some(size) = world
            .get::<EntityMetadata>(mob)
            .and_then(|metadata| appearance_id(metadata, ids::VARIANT))
    {
        let size = u8::try_from(size).unwrap_or(u8::MAX);
        put("Size", NBTTag::Byte(size.into()));
    }
    for (name, value) in crate::entity::mob::life::wild_records::save(world, mob) {
        put(name, value);
    }
    if let Some((name, pose)) = crate::entity::mob::armor_stand::save(world, mob) {
        put(name, pose);
    }
    if let Some((name, cooldown)) = crate::entity::mob::life::allay::save(world, mob) {
        put(name, cooldown);
    }
    if let Some((name, nuisances)) = crate::entity::mob::life::suspicion::save(world, mob) {
        put(name, nuisances);
    }
    for (name, value) in crate::entity::mob::trade::record::save(world, mob) {
        put(name, value);
    }
    for (name, value) in crate::entity::mob::village::record::save(world, mob) {
        put(name, value);
    }
    for (name, value) in crate::entity::mob::life::shore_records::save(world, mob) {
        put(name, value);
    }
    // BDS writes who owns it into every record: the evoker of a vex, or a player.
    put("OwnerNew", NBTTag::Long(pets::NOBODY.into()));
    if let Some((name, value)) = crate::entity::mob::ai::spell::save(world, mob) {
        put(name, value);
    }
    if let Some((name, links)) = crate::entity::riding::persist::save(world, mob) {
        put(name, links);
    }
    if let Some(name) = world.get::<CustomName>(mob) {
        let shown = world
            .get::<NameableConfig>(mob)
            .is_some_and(|config| config.always_show)
            || world.get::<NameShown>(mob).is_some();
        put("CustomName", NBTTag::String(name.0.as_str().into()));
        put("CustomNameVisible", NBTTag::Byte(u8::from(shown).into()));
    }
    if let Some(holder) = crate::entity::mob::leash::stored_holder(world, mob) {
        put("LeasherID", NBTTag::Long(holder.into()));
    }
    for (name, value) in pets::save(world, mob) {
        put(name, value);
    }
    for (name, value) in crate::entity::mob::life::home::save(world, mob) {
        put(name, value);
    }
    for (name, value) in crate::entity::mob::boss::wither::record::save(world, mob) {
        put(name, value);
    }
    if let Some((name, temper)) = crate::entity::mob::mounts::temper::save(world, mob) {
        put(name, temper);
    }
    for (name, value) in crate::entity::mob::npc::save(world, mob) {
        put(name, value);
    }
    for (name, value) in super::loose::projectile::save(world, mob) {
        put(name, value);
    }
    for (name, value) in crate::server::game::operator_blocks::minecart::save(world, mob) {
        put(name, value);
    }
    for (name, value) in crate::entity::dragon::record::save(world, mob) {
        put(name, value);
    }
    put(DIMENSION, NBTTag::Int(Dimension::of(world).wire().into()));
    if let Some(came) = world.get::<CameThrough>(mob) {
        let ticks = i32::try_from(came.cooldown).unwrap_or(i32::MAX);
        put(PORTAL_COOLDOWN, NBTTag::Int(ticks.into()));
    }
    if let Some(tags) = world.get::<Tags>(mob).filter(|tags| !tags.0.is_empty()) {
        put("Tags", list(tags.0.iter().cloned().map(tag::String)));
    }
    if let Some(KeptTags(kept)) = world.get::<KeptTags>(mob) {
        for (name, value) in kept {
            fields.entry(name.clone()).or_insert_with(|| value.clone());
        }
    }

    let mut out = Vec::new();
    write_sorted(&mut out, &fields.into())
        .expect("actor NBT lists are homogeneous and its strings are short");
    out
}

pub(super) fn current_tick(world: &World) -> u64 {
    world
        .get_resource::<TickCounter>()
        .map_or(0, |tick| tick.current)
}

/// What BDS says of every living mob, whatever it is: most of it follows from the groups
/// in `definitions`, but BDS takes what is missing for 0.
fn nature(world: &World, mob: Entity, archetype: &MobArchetype) -> Vec<(&'static str, NBTTag)> {
    let mut out = Vec::new();
    let byte = |value: bool| NBTTag::Byte(u8::from(value).into());
    let int = |value: i32| NBTTag::Int(value.into());
    let living = world
        .get::<ActorAttributes>(mob)
        .is_some_and(|attributes| !attributes.layout().is_empty());
    let (Some(flags), Some(metadata), true) = (
        world.get::<ActorFlags>(mob),
        world.get::<EntityMetadata>(mob),
        living,
    ) else {
        return out;
    };
    for (name, flag) in [
        ("Chested", actor_flags::CHESTED),
        ("IsAngry", actor_flags::ANGRY),
        ("IsBaby", actor_flags::BABY),
        ("IsIllagerCaptain", actor_flags::IS_ILLAGER_CAPTAIN),
        ("IsPregnant", actor_flags::IS_PREGNANT),
        ("IsTamed", actor_flags::TAMED),
        ("Saddled", actor_flags::SADDLED),
    ] {
        out.push((name, byte(flags.get(flag).unwrap_or(false))));
    }
    for (name, key) in [
        ("MarkVariant", ids::MARK_VARIANT),
        ("SkinID", ids::SKIN_ID),
        ("Strength", ids::STRENGTH),
        ("StrengthMax", ids::STRENGTH_MAX),
        ("Variant", ids::VARIANT),
    ] {
        out.push((name, int(appearance_id(metadata, key).unwrap_or(0))));
    }
    if let Some(DataItemEntryPayload::DataItemBytePayload(colour)) =
        metadata.get(ids::COLOR_2_INDEX)
    {
        out.push(("Color2", NBTTag::Byte((colour.value as u8).into())));
    }
    out.push(("NaturalSpawn", byte(world.get::<NaturalMob>(mob).is_some())));
    out.push(("Surface", byte(world.get::<SurfaceMob>(mob).is_some())));
    if world.get::<ExperienceRewardConfig>(mob).is_some() {
        out.push(("expDropEnabled", byte(true)));
    }
    if world.get::<BreedableConfig>(mob).is_some() {
        // Whoever fed it is not remembered.
        out.push(("LoveCause", NBTTag::Long(0.into())));
        out.push(("InLove", int(0)));
        out.push(("BreedCooldown", int(0)));
    }
    if let Some(left) = bribe::time_left(world, mob) {
        out.push((bribe::BRIBE_TIME, int(left)));
    }
    if let Some(class) = archetype.native.guardian {
        out.push(("Elder", byte(class.elder)));
    }
    out
}

/// Ticks from `now` until the deadline `until_tick`, as BDS stores timers.
fn remaining_ticks(until_tick: u64, now: u64) -> i32 {
    i32::try_from(until_tick.saturating_sub(now)).unwrap_or(i32::MAX)
}
