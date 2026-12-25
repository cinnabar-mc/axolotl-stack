//! Lightning: where a thunderstorm strikes and what a bolt does, natural or
//! summoned (`/summon lightning_bolt`).
//!
//! A bolt is an actor its viewers get as BDS 1.26.51 sends a summoned one
//! (`operator/summons/lightning_bolt.bin`) and that leaves
//! [`BOLT_TICKS`] later. Everything else happens the moment it strikes: a
//! lightning rod under it gives a redstone pulse, copper there and around
//! loses its oxidation, fires start on normal and hard difficulty
//! while `doFireTick` is on, items and orbs around are destroyed, and the mobs
//! and players around are hurt with the bolt as their attacker, whose `lightning` family the damage sensors of
//! the packs ask for (creepers charge, pigs, mooshrooms and villagers
//! change).
//!
//! No strike is captured, so numbers and order are provisional: Java
//! Edition's, but for the rod's range (published for Bedrock Edition). A
//! strike walks the columns of at most 81 chunks for a rod, and strikes are
//! rare (one per chunk in 100000 ticks of thunder).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{ActorRuntimeId, ActorUniqueId, Vec3};
use jolyne::valentine::{AddActorPacket, McpePacket, actor_data_i_ds as ids, actor_flags};
use rand::Rng;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::actor_identifiers::ActorType;

use super::{rule_on, sky};
use crate::ecs::TickCounter;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{Player, PlayerSession, Position, RuntimeId};
use crate::entity::definition::families::ActorFamilies;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::item_drop::next_actor_id;
use crate::entity::loose_harm::{self, Harm};
use crate::entity::mob::combat::{Hit, fire, hurt_mob};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::state::Dead;
use crate::entity::mob::{MobKind, MobRegistry};
use crate::entity::player_life::environment::ignite_player;
use crate::entity::player_life::hurt_player;
use crate::entity::send_range::{chunk_of, in_range};
use crate::entity::systems::BlockSource;
use crate::registry::block::{BlockEntry, StateValue};
use crate::server::game::block_update::world_changed;
use crate::server::game::blocks::{set_block, write_block};
use crate::server::game::client_packets::permissions::{Ability, may_hurt};
use crate::server::game::nature::zones::{Doer, may_change_afar};
use crate::server::game::types::BlockRegistryResource;
use crate::server::game::vibration::{GameEvent, Vibration, emit};
use crate::server::game::{copper, fire as block_fire};
use crate::world::ecs::{ChunkData, ChunkManager};
use crate::world::rules::Difficulty;

/// The bolt actor.
pub const BOLT: ActorType = ActorType::LightningBolt;
/// How long clients keep the bolt.
const BOLT_TICKS: u64 = 10;
/// The bolt's box, as the captured `AddActor` has it.
const BOLT_BOX: (f32, f32) = (0.6, 1.8);
/// What a bolt deals to everything it hits.
const DAMAGE: f32 = 5.0;
/// How long what it hits burns.
const BURN_TICKS: u64 = 160;
/// It hits what stands within this far of it, and up to this high above.
const REACH: f64 = 3.0;
const REACH_UP: f64 = 9.0;
/// Fires a bolt tries to start beside its own.
const MORE_FIRES: usize = 4;
/// A rod draws the strikes this many blocks around it.
const ROD_RANGE: i32 = 64;
/// How long a struck rod is powered.
const ROD_TICKS: u64 = 8;
const POWERED: &str = "powered_bit";

/// A bolt clients still show.
#[derive(Component, Debug)]
pub struct LightningBolt {
    gone_at: u64,
    viewers: Vec<Entity>,
}

/// Struck rods, with the tick their pulse ends.
#[derive(Resource, Debug, Default)]
pub struct RodPulses(Vec<(u64, IVec3)>);

fn now(world: &World) -> u64 {
    world
        .get_resource::<TickCounter>()
        .map_or(0, |tick| tick.current)
}

fn entry_at(world: &World, pos: IVec3) -> Option<(&BlockEntry, u32)> {
    let state = world.block_at(pos)?;
    Some((world.registry().get_by_runtime_id(state)?, state))
}

/// The side a lightning rod at `pos` points to (it stands on the opposite
/// one); `None` for every other block.
fn rod_direction(world: &World, pos: IVec3) -> Option<IVec3> {
    let (entry, state) = entry_at(world, pos)?;
    entry.state_value(state, POWERED)?;
    if !entry.string_id.ends_with("lightning_rod") {
        return None;
    }
    match entry.state_value(state, "facing_direction")? {
        StateValue::Int(face) => crate::server::game::block_update::NEIGHBOURS
            .get(usize::try_from(face).ok()?)
            .copied(),
        _ => None,
    }
}

/// A thunderstorm strikes the column at `x`, `z`, or what draws the strike
/// away from it: the nearest rod that tops its column, else a mob or player
/// under the open sky close by. Only where rain falls.
pub(super) fn strike_near(world: &mut World, x: i32, z: i32, rng: &mut impl Rng) {
    let Some(y) = sky::rain_height(world, x, z) else {
        return;
    };
    let target = nearest_rod(world, x, z)
        .or_else(|| someone_near(world, x, z, rng))
        .unwrap_or(IVec3::new(x, y, z));
    if !sky::rains_on(world, target) {
        return;
    }
    let at = target.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    let on_rod = rod_direction(world, target - IVec3::Y).is_some();
    if on_rod || !crate::entity::mob::mounts::trap::left_by_storm(world, at, rng) {
        strike(world, at, rng);
    }
}

/// A bolt at `at` that is only seen and heard.
pub fn flash(world: &mut World, at: DVec3) -> Entity {
    spawn_bolt(world, at)
}

/// The position on top of the nearest rod around the column at `x`, `z`.
fn nearest_rod(world: &World, x: i32, z: i32) -> Option<IVec3> {
    let chunks = world.get_resource::<ChunkManager>()?;
    let mut nearest: Option<(i32, IVec3)> = None;
    for cx in (x - ROD_RANGE) >> 4..=(x + ROD_RANGE) >> 4 {
        for cz in (z - ROD_RANGE) >> 4..=(z + ROD_RANGE) >> 4 {
            if !chunks.contains_coords(cx, cz) {
                continue;
            }
            for column in 0..256 {
                let (rx, rz) = (cx * 16 + (column & 15), cz * 16 + (column >> 4));
                let distance = (rx - x).pow(2) + (rz - z).pow(2);
                if distance > ROD_RANGE.pow(2) || nearest.is_some_and(|(best, _)| best <= distance)
                {
                    continue;
                }
                let Some(top) = sky::rain_height(world, rx, rz) else {
                    continue;
                };
                let open = IVec3::new(rx, top, rz);
                if rod_direction(world, open - IVec3::Y).is_some() {
                    nearest = Some((distance, open));
                }
            }
        }
    }
    nearest.map(|(_, open)| open)
}

/// The living mobs and players and their feet.
fn living(world: &mut World) -> Vec<(Entity, DVec3, bool)> {
    let mut actors = world.query_filtered::<
        (Entity, &Position, Has<Player>),
        (Or<(With<MobKind>, With<Player>)>, Without<Dead>),
    >();
    actors
        .iter(world)
        .map(|(entity, position, player)| {
            let up = if player { PLAYER_EYE_HEIGHT } else { 0.0 };
            (entity, position.0 - DVec3::Y * up, player)
        })
        .collect()
}

/// The block of someone under the open sky within [`REACH`] of the column.
fn someone_near(world: &mut World, x: i32, z: i32, rng: &mut impl Rng) -> Option<IVec3> {
    let centre = DVec3::new(f64::from(x) + 0.5, 0.0, f64::from(z) + 0.5);
    let near: Vec<IVec3> = living(world)
        .into_iter()
        .filter(|(_, feet, _)| {
            let away = (*feet - centre).abs();
            away.x <= REACH && away.z <= REACH
        })
        .map(|(_, feet, _)| feet.floor().as_ivec3())
        .filter(|block| sky::open_to_sky(world, *block))
        .collect();
    (!near.is_empty()).then(|| near[rng.gen_range(0..near.len())])
}

/// A bolt strikes at `at` (feet).
pub fn strike(world: &mut World, at: DVec3, rng: &mut impl Rng) -> Entity {
    strike_for(world, at, (None, Doer::Nobody), rng)
}

/// [`strike`], called by the player `caller`: it does nobody and nothing harm that
/// the caller may not.
fn strike_for(
    world: &mut World,
    at: DVec3,
    (caller, doer): (Option<Entity>, Doer),
    rng: &mut impl Rng,
) -> Entity {
    let bolt = spawn_bolt(world, at);
    let heard = Vibration {
        event: GameEvent::LightningStrike,
        at,
        source: None,
    };
    emit(world, heard, None);
    // What it lands on, also when it stands exactly on top of a block.
    let struck = (at - DVec3::Y * 1.0e-6).floor().as_ivec3();
    let direction = rod_direction(world, struck);
    if direction.is_some() {
        power_rod(world, struck);
    }
    clean_copper(world, struck - direction.unwrap_or(IVec3::ZERO), doer, rng);
    start_fires(world, at.floor().as_ivec3(), doer, rng);
    hurt_around(world, at, bolt, caller);
    bolt
}

/// [`strike`] with the weather's own random source (`/summon`).
pub fn summon(world: &mut World, at: DVec3) -> Entity {
    summon_for(world, at, None, Doer::Nobody)
}

/// [`summon`] by a trident of `caller`, whose doing the blocks are as `doer`'s.
pub(crate) fn summon_for(
    world: &mut World,
    at: DVec3,
    caller: Option<Entity>,
    doer: Doer,
) -> Entity {
    world.init_resource::<super::cycle::WeatherRandom>();
    world.resource_scope(|world, mut random: Mut<super::cycle::WeatherRandom>| {
        strike_for(world, at, (caller, doer), &mut random.0)
    })
}

/// The `AddActor` of a bolt.
fn bolt_packet(runtime_id: i64, at: DVec3) -> AddActorPacket {
    let mut flags = ActorFlags::default();
    flags
        .update(actor_flags::USES_LEGACY_FRICTION, true)
        .expect("catalogue flag index");
    let words = flags.snapshot();
    let mut data = EntityMetadata::actor_base();
    data.set_long(ids::RESERVED_0, words.words()[0] as i64);
    data.set_long(ids::RESERVED_092, words.words()[1] as i64);
    data.set_float(ids::RESERVED_053, BOLT_BOX.0);
    data.set_float(ids::RESERVED_054, BOLT_BOX.1);
    AddActorPacket {
        target_actor_id: ActorUniqueId {
            actor_unique_id: runtime_id,
        },
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id as u64,
        },
        actor_type: BOLT.name().into(),
        position: Vec3 {
            x: at.x as f32,
            y: at.y as f32,
            z: at.z as f32,
        },
        actor_data: data.snapshot(),
        ..Default::default()
    }
}

fn spawn_bolt(world: &mut World, at: DVec3) -> Entity {
    let runtime_id = next_actor_id(world);
    let mut players = world.query::<(Entity, &Position, &PlayerSession)>();
    let packet = McpePacket::from(bolt_packet(runtime_id, at));
    let viewers = players
        .iter(world)
        .filter(|(_, position, _)| in_range(chunk_of(position.0), chunk_of(at)))
        .filter(|(_, _, session)| session.send(packet.clone()))
        .map(|(player, ..)| player)
        .collect();
    for sound in ["thunder", "explode"] {
        crate::entity::mob::net::sound::play_level_sound(world, None, at, sound, -1);
    }
    let families = world
        .get_resource::<MobRegistry>()
        .map(|mobs| ActorFamilies::of(mobs.families(), &["lightning".into()]));
    let gone_at = now(world) + BOLT_TICKS;
    let mut bolt = world.spawn((
        LightningBolt { gone_at, viewers },
        Position(at),
        RuntimeId(runtime_id),
    ));
    if let Some(families) = families {
        bolt.insert(families);
    }
    bolt.id()
}

fn power_rod(world: &mut World, pos: IVec3) {
    set_powered(world, pos, true);
    let until = now(world) + ROD_TICKS;
    world
        .get_resource_or_init::<RodPulses>()
        .0
        .push((until, pos));
}

/// Observer: a rod that was powered when its chunk was saved gets a whole pulse
/// anew, or nothing would end it after a restart.
pub(crate) fn rods_loaded(
    added: On<Add, ChunkData>,
    chunks: Query<&ChunkData>,
    blocks: Option<Res<BlockRegistryResource>>,
    tick: Option<Res<TickCounter>>,
    mut pulses: ResMut<RodPulses>,
) {
    let (Ok(chunk), Some(blocks)) = (chunks.get(added.entity), blocks) else {
        return;
    };
    let until = tick.map_or(0, |tick| tick.current) + ROD_TICKS;
    let powered = |state: u32| {
        blocks.0.get_by_runtime_id(state).is_some_and(|entry| {
            entry.string_id.ends_with("lightning_rod")
                && entry.state_value(state, POWERED) == Some(StateValue::Byte(1))
        })
    };
    chunk
        .inner
        .for_each_block(powered, |pos, _| pulses.0.push((until, pos)));
}

fn set_powered(world: &mut World, pos: IVec3, on: bool) {
    if rod_direction(world, pos).is_none() {
        return;
    }
    let next = entry_at(world, pos).and_then(|(entry, state)| {
        entry.with_state_value(state, POWERED, StateValue::Byte(u8::from(on)))
    });
    if let Some(next) = next {
        set_block(world, pos, next, false);
    }
}

/// Copper struck at `pos` loses all its oxidation, and three to five walks
/// from there through copper take a stage off each block they step on.
/// Waxed copper is left alone.
fn clean_copper(world: &mut World, pos: IVec3, doer: Doer, rng: &mut impl Rng) {
    let is_copper =
        |world: &World, at| entry_at(world, at).is_some_and(|(b, _)| copper::age(b.id).is_some());
    if !is_copper(world, pos) {
        return;
    }
    let cleans = |world: &mut World, at| {
        may_change_afar(world, doer, Ability::Build, at) && scrape(world, at)
    };
    while cleans(world, pos) {}
    for _ in 0..rng.gen_range(3..=5) {
        let mut at = pos;
        for _ in 0..rng.gen_range(1..=8) {
            let beside = (0..10)
                .map(|_| at + IVec3::from_array([0; 3].map(|_: i32| rng.gen_range(-1..=1))))
                .find(|next| is_copper(world, *next));
            let Some(next) = beside else {
                break;
            };
            cleans(world, next);
            at = next;
        }
    }
}

/// Take one stage of oxidation off the copper at `pos`; whether it had one.
fn scrape(world: &mut World, pos: IVec3) -> bool {
    let next = entry_at(world, pos).and_then(|(entry, state)| match copper::scrape(entry.id)? {
        copper::Scrape::Deoxidize(younger) => {
            Some(world.registry().get(younger)?.state_like(entry, state))
        }
        copper::Scrape::WaxOff(_) => None,
    });
    let Some(next) = next else {
        return false;
    };
    // A door's halves change together.
    let other = copper::other_half(world, pos, next);
    write_block(world, pos, next, false);
    if let Some((other, next)) = other {
        write_block(world, other, next, false);
        world_changed(world, other, false);
    }
    world_changed(world, pos, false);
    true
}

/// Fire where the bolt struck and in a few random blocks around, where it
/// can burn and `doer` may build.
fn start_fires(world: &mut World, pos: IVec3, doer: Doer, rng: &mut impl Rng) {
    let difficulty = world
        .get_resource::<Difficulty>()
        .copied()
        .unwrap_or_default();
    if !matches!(difficulty, Difficulty::Normal | Difficulty::Hard) || !rule_on(world, "doFireTick")
    {
        return;
    }
    let light = |world: &mut World, at| {
        if may_change_afar(world, doer, Ability::Build, at) {
            block_fire::light(world, at);
        }
    };
    light(world, pos);
    for _ in 0..MORE_FIRES {
        let beside = IVec3::from_array([0; 3].map(|_: i32| rng.gen_range(-1..=1)));
        light(world, pos + beside);
    }
}

fn hurt_around(world: &mut World, at: DVec3, bolt: Entity, caller: Option<Entity>) {
    let hit = Hit {
        damage: DAMAGE,
        cause: ActorDamageCause::Lightning,
        attacker: Some(bolt),
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    };
    let (low, high) = (
        at - DVec3::splat(REACH),
        at + DVec3::new(REACH, REACH_UP, REACH),
    );
    // First, so that what the struck drop stays.
    for actor in loose_harm::within(world, low, high) {
        if caller.is_none_or(|caller| may_hurt(world, caller, actor)) {
            loose_harm::hurt(world, actor, DAMAGE, Harm::Other);
        }
    }
    let tick = now(world);
    for (entity, feet, player) in living(world) {
        if feet.cmplt(low).any()
            || feet.cmpgt(high).any()
            || caller.is_some_and(|caller| !may_hurt(world, caller, entity))
        {
            continue;
        }
        if player {
            // The bolt is no mob, so its damage does not follow the
            // difficulty as a mob's does.
            let hit = Hit {
                attacker: None,
                ..hit
            };
            if hurt_player(world, entity, &hit) > 0.0 {
                ignite_player(world, entity, tick, BURN_TICKS);
            }
        } else {
            fire::ignite(world, entity, BURN_TICKS);
            hurt_mob(world, entity, hit);
        }
    }
}

/// System (exclusive): end the rods' pulses and take the bolts away.
pub fn tick_lightning(world: &mut World) {
    let tick = now(world);
    if let Some(mut pulses) = world.get_resource_mut::<RodPulses>()
        && !pulses.0.is_empty()
    {
        let ended: Vec<IVec3> = pulses
            .0
            .extract_if(.., |(until, _)| *until <= tick)
            .map(|(_, pos)| pos)
            .collect();
        let still: Vec<IVec3> = pulses.0.iter().map(|(_, pos)| *pos).collect();
        for pos in ended {
            // Struck again meanwhile: the later pulse ends it.
            if !still.contains(&pos) {
                set_powered(world, pos, false);
            }
        }
    }
    let mut bolts = world.query::<(Entity, &LightningBolt, &RuntimeId)>();
    let gone: Vec<Entity> = bolts
        .iter(world)
        .filter(|(_, bolt, _)| bolt.gone_at <= tick)
        .map(|(entity, ..)| entity)
        .collect();
    for entity in gone {
        if let (Some(bolt), Some(id)) = (
            world.get::<LightningBolt>(entity),
            world.get::<RuntimeId>(entity),
        ) {
            let packet =
                McpePacket::from(crate::server::broadcast::build_remove_actor_packet(id.0));
            for viewer in &bolt.viewers {
                if let Some(session) = world.get::<PlayerSession>(*viewer) {
                    let _ = session.send(packet.clone());
                }
            }
        }
        world.despawn(entity);
    }
}

#[cfg(test)]
mod tests {
    use super::super::sky::tests::raining;
    use super::super::{Weather, set_weather};
    use super::*;
    use crate::registry::BlockRegistry;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    const PLAINS: &str = "minecraft:plains";

    fn state(name: &str) -> u32 {
        let id = format!("minecraft:{name}");
        BlockRegistry::vanilla()
            .default_state_id_by_name(&id)
            .expect(name)
    }

    /// `name`, a rod, standing upright.
    fn upright(name: &str) -> u32 {
        let state = state(name);
        BlockRegistry::vanilla()
            .get_by_runtime_id(state)
            .and_then(|rod| rod.with_state_value(state, "facing_direction", StateValue::Int(1)))
            .unwrap()
    }

    fn powered(world: &World, pos: IVec3) -> bool {
        let (rod, state) = entry_at(world, pos).unwrap();
        rod.state_value(state, POWERED) == Some(StateValue::Byte(1))
    }

    /// A storm strikes the rod that tops its column instead of the ground
    /// where it aimed, and never where no rain falls.
    #[test]
    fn a_rod_draws_the_strikes_around_it() {
        let rod = IVec3::new(2, 66, 3);
        let mut rng = StdRng::seed_from_u64(1);
        for (kind, cover, biome, struck) in [
            ("lightning_rod", None, PLAINS, true),
            ("waxed_oxidized_lightning_rod", None, PLAINS, true),
            ("lightning_rod", Some("stone"), PLAINS, false),
            ("lightning_rod", None, "minecraft:desert", false),
            ("lightning_rod", None, "minecraft:ice_plains", false),
        ] {
            let mut h = raining(biome, &[]);
            let world = h.world();
            set_block(world, rod, upright(kind), false);
            if let Some(cover) = cover {
                set_block(world, rod + IVec3::Y * 9, state(cover), false);
            }
            strike_near(world, 14, 12, &mut rng);
            assert_eq!(powered(world, rod), struck, "{kind} {cover:?} {biome}");
        }
    }

    #[test]
    fn a_rods_pulse_ends_after_the_last_strike() {
        let rod = IVec3::new(2, 66, 3);
        let mut h = raining(PLAINS, &[]);
        let world = h.world();
        set_block(world, rod, upright("lightning_rod"), false);
        let mut rng = StdRng::seed_from_u64(2);
        let mut on = 0;
        for tick in 0..30 {
            if tick == 0 || tick == 5 {
                strike_near(world, 2, 3, &mut rng);
            }
            on += u32::from(powered(world, rod));
            world.resource_mut::<TickCounter>().current += 1;
            tick_lightning(world);
        }
        assert_eq!(on, 5 + 8);
    }

    #[test]
    fn storms_strike_at_nearly_full_strength_only() {
        let mut h = raining(PLAINS, &[]);
        let strikes = |world: &World| {
            let (levels, now) = super::super::levels(world);
            levels.lightning_strikes(now)
        };
        let thunder = Weather::lasting(super::super::WeatherState::Thunder, 9_000);
        assert!(!strikes(h.world()), "rain alone");
        set_weather(h.world(), thunder);
        assert!(!strikes(h.world()));
        h.world().resource_mut::<TickCounter>().current += 100;
        assert!(strikes(h.world()));
        let dry = Weather {
            raining: false,
            ..thunder
        };
        set_weather(h.world(), dry);
        h.world().resource_mut::<TickCounter>().current += 100;
        assert!(!strikes(h.world()), "thunder without rain");
    }

    /// Lightning on a rod cleans the copper it stands on and some around it,
    /// but no waxed copper.
    #[test]
    fn a_strike_cleans_the_copper_under_a_rod() {
        let base = IVec3::new(8, 65, 8);
        let old = state("oxidized_cut_copper");
        let waxed = state("waxed_oxidized_cut_copper");
        let mut h = raining(PLAINS, &[]);
        let world = h.world();
        for x in -4..=4 {
            for z in -4..=4 {
                let at = base + IVec3::new(x, 0, z);
                set_block(world, at, if x == 4 { waxed } else { old }, false);
            }
        }
        set_block(world, base + IVec3::Y, upright("lightning_rod"), false);
        let at = (base + IVec3::Y * 2).as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
        strike(world, at, &mut StdRng::seed_from_u64(3));
        assert_eq!(world.block_at(base), Some(state("cut_copper")));
        let cleaned = (-4..4)
            .flat_map(|x| (-4..=4).map(move |z| base + IVec3::new(x, 0, z)))
            .filter(|at| world.block_at(*at) != Some(old))
            .count();
        assert!((2..=41).contains(&cleaned), "{cleaned} blocks cleaned");
        let still = (-4..=4).all(|z| world.block_at(base + IVec3::new(4, 0, z)) == Some(waxed));
        assert!(still, "waxed copper keeps its age");
    }
}
