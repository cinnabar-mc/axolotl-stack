//! Beehives and bee nests.
//!
//! **Harvest** (captured): one full of honey gives three honeycombs to
//! shears, popping one by one, and a honey bottle to a glass bottle, with the
//! sounds at the far corner of the block, and is empty again. Dispensers do
//! both too.
//!
//! **Bees.** Up to [`MOST_BEES`] live in one. A bee that comes home
//! ([`returned`]) is taken out of the world and kept in the block's actor:
//! `Occupants`, a list of `ActorIdentifier`, `SaveData` (the bee's saved
//! record) and `TicksLeftToStay`, as the public description of the level
//! format gives BDS's. It comes out in front once its time is up, by day and
//! in dry weather ([`tick`]); one that brought nectar leaves honey. A nest that
//! no bee ever lived in, as the world generators leave them, gets its bees when
//! its chunk loads (`ShouldSpawnBees`).
//!
//! **Anger.** A harvest or a break lets every bee out disturbed, unless a lit
//! campfire smokes the hive ([`smoked`]); fire beside it drives them out as
//! well. Broken with silk touch the bees stay in the item, and move in where it
//! is placed.
//!
//! BDS 1.26.71 (`docs/research/flyers-bds-1.26.71.md`): a bee stays 600 ticks,
//! 2,400 with nectar, and then leaves by chance; at night, in the rain and with
//! its way out closed it stays in; one that brought nectar leaves a level of
//! honey; a fourth bee is turned away.
//!
//! Provisional: the second level of honey one time in a hundred, the reach of
//! the smoke and of the fire, and what a dispenser does to the bees are Java
//! Edition's; three bees in a fresh nest is the number the Bedrock edition is
//! documented with.

use std::collections::BTreeMap;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use tracing::warn;
use unastar_data::actor_identifiers::ActorType;
use unastar_rules::ids::Enchantment;
use zuri_nbt::{NBTTag, tag};

use super::{Click, Kind, at, bit, centre, exchange, int, set_state, sound};
use crate::entity::EntityRandom;
use crate::entity::mob::ai::solid;
use crate::entity::mob::components::{Home, SelfEvent};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::persistence::{release_housed, whole_record};
use crate::entity::mob::state::Dead;
use crate::entity::mob::{ActorReference, MobKind, SpawnCause, spawn_mob_as};
use crate::entity::systems::BlockSource;
use crate::item::ItemStack;
use crate::item::enchant::{item_tag, try_with_item_tag};
use crate::registry::block::{BlockEntry, BlockId, StateValue};
use crate::server::game::block_actors;

const HONEY: &str = "honey_level";
const FULL: i32 = 5;
const HONEYCOMBS: usize = 3;

/// Bees in one hive.
const MOST_BEES: usize = 3;
/// Ticks a bee stays, without and with nectar.
const STAY: i32 = 600;
const STAY_WITH_NECTAR: i32 = 2400;
/// Chance per tick that a bee whose stay is over leaves (BDS 1.26.71: 38 bees
/// left 0 to 55 ticks after it, 15 on average).
const LEAVE_CHANCE: f64 = 1.0 / 16.0;
/// Chance that a bee brings two levels of honey.
const DOUBLE_HONEY_CHANCE: f64 = 0.01;
/// Chance per tick that the bees inside are heard.
const WORK_CHANCE: f64 = 0.005;
/// Blocks below a hive from which a campfire smokes it.
const SMOKE_REACH: i32 = 5;
/// Ticks between two looks for fire beside a hive.
const FIRE_CHECK_TICKS: u64 = 20;
/// Ticks between two writes of the running stays to the chunk's actor; a reload
/// takes a stay back by less than this. Bees that come and go are written at
/// once, and stays that are over not again, so a hive at rest leaves its chunk
/// clean.
const SAVE_TICKS: u64 = 600;

const BEE: &str = "minecraft:bee";
/// A bee of a fresh nest: the definition's event for it.
const FRESH_BEE: &str = "minecraft:bee<minecraft:spawn_adult>";
const NECTAR: &str = "minecraft:has_nectar";

const ACTOR_ID: &str = "Beehive";
const OCCUPANTS: &str = "Occupants";
const IDENTIFIER: &str = "ActorIdentifier";
const RECORD: &str = "SaveData";
const STAY_LEFT: &str = "TicksLeftToStay";
const UNPOPULATED: &str = "ShouldSpawnBees";

/// A bee in a hive.
#[derive(Debug, Clone)]
pub(super) struct Occupant {
    actor: String,
    /// Its saved record; `None` for a bee that was never outside.
    record: Option<tag::Compound>,
    /// Ticks until it wants out.
    left: i32,
}

impl Occupant {
    /// Read one entry of `Occupants`; `None` for anything but a bee.
    fn read(entry: &NBTTag) -> Option<Self> {
        let NBTTag::Compound(entry) = entry else {
            return None;
        };
        let Some(NBTTag::String(actor)) = entry.0.get(IDENTIFIER) else {
            return None;
        };
        if actor.0.split('<').next() != Some(BEE) {
            return None;
        }
        Some(Self {
            actor: actor.0.clone(),
            record: match entry.0.get(RECORD) {
                Some(NBTTag::Compound(record)) if !record.0.is_empty() => Some(record.clone()),
                _ => None,
            },
            left: match entry.0.get(STAY_LEFT) {
                Some(NBTTag::Int(left)) => left.0.clamp(0, STAY_WITH_NECTAR),
                _ => 0,
            },
        })
    }

    fn write(&self) -> NBTTag {
        let record = self.record.clone().unwrap_or_default();
        let entries = [
            (IDENTIFIER.to_owned(), block_actors::string(&self.actor)),
            (RECORD.to_owned(), NBTTag::Compound(record)),
            (STAY_LEFT.to_owned(), block_actors::int(self.left)),
        ];
        NBTTag::Compound(tag::Compound(entries.into_iter().collect()))
    }

    fn has_nectar(&self) -> bool {
        let properties = self.record.as_ref().and_then(|r| r.0.get("properties"));
        matches!(
            properties,
            Some(NBTTag::Compound(p)) if matches!(p.0.get(NECTAR), Some(NBTTag::Byte(b)) if b.0 != 0)
        )
    }
}

/// The hives with bees in them.
#[derive(Resource, Debug, Default)]
pub(super) struct Hives {
    now: u64,
    living: BTreeMap<[i32; 3], Housed>,
}

/// The bees of one hive.
#[derive(Debug, Clone)]
struct Housed {
    bees: Vec<Occupant>,
    /// A stay ran on since the chunk's actor was written.
    stale: bool,
}

impl From<Vec<Occupant>> for Housed {
    fn from(bees: Vec<Occupant>) -> Self {
        Self { bees, stale: false }
    }
}

/// When within [`SAVE_TICKS`] the hive at `pos` does what it does now and then,
/// so that the hives of a farm do not all do it in one tick.
pub(super) fn phase(pos: IVec3) -> u64 {
    let mixed = pos.x.wrapping_mul(73_856_093)
        ^ pos.y.wrapping_mul(19_349_663)
        ^ pos.z.wrapping_mul(83_492_791);
    u64::from(mixed.unsigned_abs()) % SAVE_TICKS
}

/// How the bees leave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exit {
    Calm,
    Disturbed,
    Fire,
}

impl Exit {
    /// The event it fires on the bee.
    fn event(self) -> &'static str {
        match self {
            Self::Calm => "minecraft:exited_hive",
            Self::Disturbed => "minecraft:exited_disturbed_hive",
            Self::Fire => "minecraft:exited_hive_on_fire",
        }
    }
}

/// The bees that a hive's actor or item holds.
fn bees_in(compound: &tag::Compound) -> Vec<Occupant> {
    match compound.0.get(OCCUPANTS) {
        Some(NBTTag::List(entries)) => entries
            .0
            .iter()
            .filter_map(Occupant::read)
            .take(MOST_BEES)
            .collect(),
        _ => Vec::new(),
    }
}

fn hive_at(world: &World, pos: IVec3) -> Option<(BlockEntry, u32)> {
    at(world, pos).filter(|(block, _)| Kind::of(block) == Some(Kind::Hive))
}

/// The bees in the hive at `pos`.
fn bees_at(world: &World, pos: IVec3) -> Vec<Occupant> {
    let living = world
        .get_resource::<Hives>()
        .and_then(|hives| hives.living.get(&pos.to_array()))
        .map(|housed| housed.bees.clone());
    living.unwrap_or_else(|| {
        block_actors::read(world, pos)
            .map(|actor| bees_in(&actor))
            .unwrap_or_default()
    })
}

/// Write `bees` to the actor of the hive at `pos`. Viewers are not told: BDS
/// sends no actor data for a hive (none came with a placed one).
fn write_bees(world: &mut World, pos: IVec3, bees: &[Occupant]) {
    let mut actor = block_actors::read(world, pos)
        .unwrap_or_else(|| tag::Compound(block_actors::header(ACTOR_ID, pos)));
    let entries = bees.iter().map(Occupant::write).collect();
    actor
        .0
        .insert(OCCUPANTS.to_owned(), NBTTag::List(tag::List(entries)));
    actor
        .0
        .insert(UNPOPULATED.to_owned(), block_actors::byte(0));
    block_actors::write(world, pos, actor);
}

/// Keep `bees` in the hive at `pos`, in the world and in its chunk.
fn house(world: &mut World, pos: IVec3, bees: Vec<Occupant>) {
    write_bees(world, pos, &bees);
    let mut hives = world.get_resource_or_init::<Hives>();
    if bees.is_empty() {
        hives.living.remove(&pos.to_array());
    } else {
        hives.living.insert(pos.to_array(), bees.into());
    }
}

/// `bee` reached the hive at `pos`: it goes in, or hears that it is full.
pub(super) fn returned(world: &mut World, bee: Entity, pos: IVec3) {
    let is_bee = world
        .get::<MobKind>(bee)
        .is_some_and(|kind| kind.0.actor_type == Some(ActorType::Bee));
    if !is_bee || world.get::<Dead>(bee).is_some() || hive_at(world, pos).is_none() {
        return;
    }
    let mut bees = bees_at(world, pos);
    if bees.len() >= MOST_BEES {
        fire(world, bee, "minecraft:hive_full");
        return;
    }
    let Some(record) = whole_record(world, bee) else {
        return;
    };
    let mut occupant = Occupant {
        actor: format!("{BEE}<>"),
        record: Some(record),
        left: STAY,
    };
    if occupant.has_nectar() {
        occupant.left = STAY_WITH_NECTAR;
    }
    bees.push(occupant);
    house(world, pos, bees);
    // Its lead stays outside.
    crate::entity::mob::leash::release(world, bee, None);
    world.despawn(bee);
    sound(world, centre(pos), "block.beehive.enter", -1);
}

fn fire(world: &mut World, bee: Entity, event: &str) {
    fire_named(world, bee, &SelfEvent(Arc::from(event)), None, "beehive");
}

/// Put `occupant` of the hive at `pos` into the world at `feet`.
fn let_out(world: &mut World, pos: IVec3, feet: DVec3, occupant: &Occupant, exit: Exit) -> bool {
    let bee = match &occupant.record {
        Some(record) => release_housed(world, BEE, record, feet).map_err(|error| error.to_string()),
        None => occupant
            .actor
            .trim_end_matches("<>")
            .parse::<ActorReference>()
            .map_err(|error| error.to_string())
            .and_then(|reference| {
                spawn_mob_as(world, &reference, feet, 0.0, SpawnCause::Spawned)
                    .map_err(|error| error.to_string())
            }),
    };
    let bee = match bee {
        Ok(bee) => bee,
        Err(error) => {
            warn!(?pos, %error, "a bee cannot leave its hive");
            return false;
        }
    };
    world
        .entity_mut(bee)
        .insert(Home(pos.as_dvec3() + DVec3::new(0.5, 0.0, 0.5)));
    fire(world, bee, exit.event());
    sound(world, centre(pos), "block.beehive.exit", -1);
    true
}

/// The way out of a hive in state `state`.
fn front(block: &BlockEntry, state: u32) -> IVec3 {
    match int(block, state, "direction") {
        1 => IVec3::NEG_X,
        2 => IVec3::NEG_Z,
        3 => IVec3::X,
        _ => IVec3::Z,
    }
}

/// Where a bee leaves the hive at `pos`: in the middle of the cell before it
/// (BDS 1.26.71, 9 bees).
fn doorstep(pos: IVec3, step: IVec3) -> DVec3 {
    (pos + step).as_dvec3() + DVec3::splat(0.5)
}

/// Whether nothing stands in the cell at `pos`.
fn is_open(world: &World, pos: IVec3) -> bool {
    solid(world, pos) == Some(false)
}

/// Let every bee out of the hive at `pos`, on whichever side is open.
fn evacuate(world: &mut World, pos: IVec3, exit: Exit) {
    let Some((block, state)) = hive_at(world, pos) else {
        return;
    };
    let bees = bees_at(world, pos);
    if bees.is_empty() {
        return;
    }
    let sides = [
        front(&block, state),
        IVec3::Y,
        IVec3::X,
        IVec3::NEG_X,
        IVec3::Z,
        IVec3::NEG_Z,
        IVec3::NEG_Y,
    ];
    let Some(step) = sides.into_iter().find(|step| is_open(world, pos + *step)) else {
        return;
    };
    let feet = doorstep(pos, step);
    let kept = bees
        .into_iter()
        .filter(|bee| !let_out(world, pos, feet, bee, exit))
        .collect();
    house(world, pos, kept);
}

/// Whether a lit campfire below the hive at `pos`, with nothing solid
/// between, smokes it.
fn smoked(world: &World, pos: IVec3) -> bool {
    for below in 1..=SMOKE_REACH {
        let cell = pos - IVec3::Y * below;
        let Some((block, state)) = at(world, cell) else {
            return false;
        };
        if Kind::of(&block) == Some(Kind::Campfire) {
            return !bit(&block, state, "extinguished");
        }
        if !is_open(world, cell) {
            return false;
        }
    }
    false
}

/// Whether fire burns in a cell around the hive at `pos`.
fn fire_near(world: &World, pos: IVec3) -> bool {
    (-1..=1).any(|x| {
        (-1..=1).any(|y| {
            (-1..=1).any(|z| {
                let block = world
                    .block_at(pos + IVec3::new(x, y, z))
                    .and_then(|state| world.registry().get_by_runtime_id(state));
                block.is_some_and(|block| {
                    matches!(block.block_id(), BlockId::FIRE | BlockId::SOUL_FIRE)
                })
            })
        })
    })
}

/// Three honeycombs pop out of the hive at `pos`.
fn pop_combs(world: &mut World, pos: IVec3) {
    for _ in 0..HONEYCOMBS {
        if let Some(comb) = crate::server::game::world_stack(world, "minecraft:honeycomb", 1) {
            crate::server::game::block_drops::pop_resource(world, pos, comb);
        }
    }
}

/// The honey of the hive at `pos` is gone, and its bees know.
fn harvested(world: &mut World, pos: IVec3, heard: &str, exit: Exit) {
    set_state(world, pos, HONEY, StateValue::Int(0));
    sound(world, pos.as_dvec3() + DVec3::ONE, heard, -1);
    if !smoked(world, pos) {
        evacuate(world, pos, exit);
    }
}

pub(super) fn used(world: &mut World, click: &Click) -> Option<bool> {
    if click.int(HONEY) < FULL {
        return None;
    }
    let heard = match click.held.as_ref()?.item_id() {
        "minecraft:shears" => {
            pop_combs(world, click.pos);
            crate::server::game::durability::wear_held_predicted(world, click.player, 1);
            "block.beehive.shear"
        }
        "minecraft:glass_bottle" => {
            let honey = crate::server::game::world_stack(world, "minecraft:honey_bottle", 1);
            exchange(world, click.player, honey);
            "bucket.fill.water"
        }
        _ => return None,
    };
    harvested(world, click.pos, heard, Exit::Disturbed);
    Some(true)
}

/// Whether the block at `pos` is a hive full of honey.
fn is_full(world: &World, pos: IVec3) -> bool {
    hive_at(world, pos).is_some_and(|(block, state)| int(&block, state, HONEY) >= FULL)
}

/// A dispenser shears the hive at `pos`; whether there was honey.
pub(super) fn sheared_by_dispenser(world: &mut World, pos: IVec3) -> bool {
    let full = is_full(world, pos);
    if full {
        pop_combs(world, pos);
        harvested(world, pos, "block.beehive.shear", Exit::Calm);
    }
    full
}

/// A dispenser fills a glass bottle at the hive at `pos`.
pub(super) fn bottled_by_dispenser(world: &mut World, pos: IVec3) -> Option<ItemStack> {
    if !is_full(world, pos) {
        return None;
    }
    let honey = crate::server::game::world_stack(world, "minecraft:honey_bottle", 1)?;
    harvested(world, pos, "bucket.fill.water", Exit::Calm);
    Some(honey)
}

/// A bee left `honey` in the hive at `pos`.
fn add_honey(world: &mut World, pos: IVec3) {
    let Some((block, state)) = hive_at(world, pos) else {
        return;
    };
    let level = int(&block, state, HONEY);
    if level < FULL {
        let double = world
            .get_resource_or_init::<EntityRandom>()
            .0
            .gen_bool(DOUBLE_HONEY_CHANCE);
        let level = (level + 1 + i32::from(double)).min(FULL);
        set_state(world, pos, HONEY, StateValue::Int(level));
    }
}

/// One tick of the bees indoors.
pub(super) fn tick(world: &mut World) {
    let (now, living) = {
        let mut hives = world.get_resource_or_init::<Hives>();
        hives.now += 1;
        (hives.now, std::mem::take(&mut hives.living))
    };
    if living.is_empty() {
        return;
    }
    let (levels, tick) = crate::world::weather::levels(world);
    // Without a sky there is no night (Java Edition).
    let night = crate::dimension::rules(world).sky && !crate::world::clock::is_daytime(world);
    let asleep = night || levels.rain_falls(tick);
    // In the resource again before a bee leaves: leaving reads and writes it.
    let homes: Vec<[i32; 3]> = living.keys().copied().collect();
    world.resource_mut::<Hives>().living = living;
    for key in homes {
        tend(world, IVec3::from_array(key), now, asleep);
    }
}

/// One tick of the hive at `pos`.
fn tend(world: &mut World, pos: IVec3, now: u64, asleep: bool) {
    let Some((block, state)) = hive_at(world, pos) else {
        // Gone, or its chunk is.
        world.resource_mut::<Hives>().living.remove(&pos.to_array());
        return;
    };
    let now = now + phase(pos);
    if now.is_multiple_of(FIRE_CHECK_TICKS) && fire_near(world, pos) {
        evacuate(world, pos, Exit::Fire);
        return;
    }
    if world
        .get_resource_or_init::<EntityRandom>()
        .0
        .gen_bool(WORK_CHANCE)
    {
        sound(world, centre(pos), "block.beehive.work", -1);
    }
    let step = front(&block, state);
    let may_leave = !asleep
        && is_open(world, pos + step)
        && world
            .get_resource_or_init::<EntityRandom>()
            .0
            .gen_bool(LEAVE_CHANCE);
    let mut hives = world.resource_mut::<Hives>();
    let Some(housed) = hives.living.get_mut(&pos.to_array()) else {
        return;
    };
    for bee in housed.bees.iter_mut().filter(|bee| bee.left > 0) {
        bee.left -= 1;
        housed.stale = true;
    }
    let due = may_leave
        .then(|| housed.bees.iter().position(|bee| bee.left == 0))
        .flatten();
    let Some(due) = due else {
        if housed.stale && now.is_multiple_of(SAVE_TICKS) {
            housed.stale = false;
            let bees = housed.bees.clone();
            write_bees(world, pos, &bees);
        }
        return;
    };
    // One a tick: they come out in a row.
    let mut bees = housed.bees.clone();
    let mut leaving = bees.remove(due);
    if let_out(world, pos, doorstep(pos, step), &leaving, Exit::Calm) {
        house(world, pos, bees);
        if leaving.has_nectar() {
            add_honey(world, pos);
        }
    } else {
        leaving.left = STAY;
        bees.push(leaving);
        house(world, pos, bees);
    }
}

/// The hive at `pos` came with its chunk: its bees live on, and a nest that
/// never had any gets them.
pub(super) fn loaded(world: &mut World, pos: IVec3) {
    let Some((block, _)) = hive_at(world, pos) else {
        return;
    };
    let actor = block_actors::read(world, pos).unwrap_or_default();
    let bees = bees_in(&actor);
    let unpopulated = match actor.0.get(UNPOPULATED) {
        Some(NBTTag::Byte(flag)) => flag.0 != 0,
        _ => block.block_id() == BlockId::BEE_NEST && !actor.0.contains_key(OCCUPANTS),
    };
    if unpopulated && bees.is_empty() {
        populate(world, pos, MOST_BEES);
    } else if !bees.is_empty() {
        let mut hives = world.get_resource_or_init::<Hives>();
        let bees = Housed::from(bees);
        hives.living.entry(pos.to_array()).or_insert(bees);
    }
}

/// Put `count` bees that were never outside into the nest at `pos`.
pub(super) fn populate(world: &mut World, pos: IVec3, count: usize) {
    let random = &mut world.get_resource_or_init::<EntityRandom>().0;
    let bees = (0..count.min(MOST_BEES))
        .map(|_| Occupant {
            actor: FRESH_BEE.to_owned(),
            record: None,
            left: random.gen_range(0..STAY),
        })
        .collect();
    house(world, pos, bees);
}

/// The block at `pos` became a hive (a command, a piston): it is no fresh nest,
/// and the bees its actor holds live on.
pub(super) fn appeared(world: &mut World, pos: IVec3) {
    if hive_at(world, pos).is_some() {
        let bees = block_actors::read(world, pos).map(|actor| bees_in(&actor));
        house(world, pos, bees.unwrap_or_default());
    }
}

/// Give the hive just placed at `pos` the bees of the stack it came from.
pub(super) fn placed(world: &mut World, pos: IVec3, held: Option<&ItemStack>) {
    let bees = held
        .and_then(item_tag)
        .map(|tag| bees_in(&tag))
        .unwrap_or_default();
    house(world, pos, bees);
}

/// Take the bees out of the hive at `pos`, which is about to go, and the item
/// that would hold them.
pub(super) fn take_all(world: &mut World, pos: IVec3) -> (Vec<Occupant>, Option<ItemStack>) {
    let bees = bees_at(world, pos);
    world
        .get_resource_or_init::<Hives>()
        .living
        .remove(&pos.to_array());
    let name = hive_at(world, pos).map(|(block, _)| block.string_id);
    let item = name.filter(|_| !bees.is_empty()).and_then(|name| {
        let entries = bees.iter().map(Occupant::write).collect();
        let held = [(OCCUPANTS.to_owned(), NBTTag::List(tag::List(entries)))];
        let stack = crate::server::game::world_stack(world, &name, 1)?;
        try_with_item_tag(&stack, &tag::Compound(held.into_iter().collect())).ok()
    });
    (bees, item)
}

/// Whether `tool` takes a hive with its bees in it.
pub(super) fn takes_bees(world: &World, tool: Option<&ItemStack>) -> bool {
    crate::server::game::tile_drops(world)
        && tool.is_some_and(|tool| tool.enchantment_level(Enchantment::SilkTouch) > 0)
}

/// `bees` come out where their hive at `pos` was.
pub(super) fn spill(world: &mut World, pos: IVec3, bees: &[Occupant]) {
    let exit = if smoked(world, pos) {
        Exit::Calm
    } else {
        Exit::Disturbed
    };
    for bee in bees {
        let_out(world, pos, doorstep(pos, IVec3::ZERO), bee, exit);
    }
}
