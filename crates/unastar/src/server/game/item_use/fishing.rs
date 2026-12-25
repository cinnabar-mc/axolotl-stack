//! Fishing rods: casting a `minecraft:fishing_hook`, waiting for a bite and
//! reeling in.
//!
//! Using a rod with no hook out casts one, using it again reels the hook in.
//! A player has at most one hook. It is gone when its owner leaves, dies,
//! selects something other than a rod or is too far away.
//!
//! Measured on BDS 1.26.51 (`testdata/bds-fishing.json`: seven casts, five into
//! water, one onto the ground and one at a cow, replayed in the tests):
//! - the hook starts [`CAST_AHEAD`] ahead of the eyes and [`CAST_DROP`] below
//!   them and flies where the player looks at the `power` of its definition,
//!   without spread;
//! - each tick it sinks and slows ([`LINE_SINK`], [`LINE_DRAG`]), moves twice
//!   by that velocity, and then takes the `inertia` and `gravity` of its
//!   definition;
//! - in water it jumps to the top of the water, stops, sinks a little and
//!   bobs; its height is within 0.025 of BDS's, whose small swell is not
//!   copied;
//! - the bite: a wait with splashes around the hook (`ActorEvent` 14) that
//!   Lure shortens to no less than a second, a fish coming closer by a tenth
//!   of a block per tick (12 wherever it swims in water) and the bite (13).
//!   The splashes are sent in world coordinates and the fish relative to the
//!   hook, both in the hook's `FISHX` and `FISHZ`;
//! - a catch, marked as one in its `AddItemActor`, flies to the player, costs
//!   the rod 1 and gives 1 to 6 experience; a hook on the ground costs 2, one
//!   in a mob 3, any other nothing;
//! - a hooked mob is hit for no damage, as by a snowball, and carries the hook
//!   at 0.8 of its height.
//!
//! What bites is the hook's loot table (its definition picks the jungle's in a
//! jungle) with the rod's Luck of the Sea as luck. The vanilla table has no
//! condition on treasure, so there is no open-water rule.

use std::ops::RangeInclusive;

use bevy_ecs::prelude::*;
use glam::{DVec2, DVec3, IVec3};
use jolyne::valentine::types::EnumsActorEvent;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use tracing::warn;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::actor_identifiers::ActorType;
use unastar_rules::ids::Enchantment;

use super::{UseMethod, completed, held};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    Caught, DroppedItem, GameMode, Health, OnGround, PhysicsBody, PickupDelay, Player, Position,
    Projectile, Rotation, Velocity,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::item_drop::drop_thrower_id;
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::{Hit, hurt_mob, knockback_power_of, send_actor_event};
use crate::entity::mob::components::LootConfig;
use crate::entity::mob::constants::{
    PROJECTILE_HIT_INFLATE_DELAY, PROJECTILE_HIT_INFLATE_MAX, PROJECTILE_HIT_INFLATE_STEP,
    PROJECTILE_VISIBLE_TICK, SNOW_TEMPERATURE, UNDERWATER_LEVEL_STEPS,
};
use crate::entity::mob::net::network::record_spawn_state;
use crate::entity::mob::net::sound::{move_synced_sounds, queue_synced_sound};
use crate::entity::mob::state::Dead;
use crate::entity::player_life::hurt::{hurt_player, push_player};
use crate::entity::projectile::{
    ProjectileConfig, ProjectileFlight, gaussian, heading, launch, segment_entry,
    set_actor_invisible, view_direction,
};
use crate::entity::systems::physics::{BlockSource, collect_block_boxes};
use crate::entity::xp_orb::spawn_experience;
use crate::entity::{EntityRandom, PLAYER_EYE_HEIGHT, spawn_item_drop};
use crate::item::ItemStack;
use crate::registry::block::LiquidKind;
use crate::registry::collision::Aabb;
use crate::server::game::durability::wear_held;
use crate::server::game::types::ItemRegistryResource;
use crate::server::game::{LootContext, biome_at, loot_stacks, player_box};
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords};
use crate::world::rules::GameRules;
use crate::world::weather::WeatherLevels;

const FISHING_ROD: &str = "minecraft:fishing_rod";

const CAST_AHEAD: f64 = 0.15;
const CAST_DROP: f64 = 0.3784;
/// The `disappeared` sound of the new hook plays this far above it.
const CAST_SOUND_HEIGHT: f64 = 0.9;
const LINE_SINK: f64 = 0.04;
const LINE_DRAG: f64 = 0.92;
const MOVES_PER_TICK: usize = 2;

/// The hook rests this far below the top of the water …
const BOB_DEPTH: f64 = 0.046;
/// … and returns there by this part of the way, keeping [`BOB_DRAG`] of its
/// motion (fitted to the captured heights).
const BOB_PULL: f64 = 0.2;
const BOB_DRAG: f64 = 0.3;
/// A bite pulls the hook down by this times three uniform draws each tick
/// (captured mean: 0.05 per tick), never deeper than [`MAX_DIP`].
const BITE_DIP: f64 = 0.4;
const MAX_DIP: f64 = 0.9;
/// How far up the top of deep water is looked for. The captured hooks entered
/// the top block of their water; that one deeper down (cast under water, too)
/// comes up at once is not measured.
const MAX_WATER_ABOVE: i32 = 16;

const WAIT_TICKS: RangeInclusive<i32> = 100..=600;
const LURE_TICKS: i32 = 100;
/// The shortest wait (three of the four captured waits with Lure III).
const MIN_WAIT_TICKS: i32 = 20;
const APPROACH_TICKS: RangeInclusive<i32> = 20..=80;
const BITE_TICKS: RangeInclusive<i32> = 20..=40;
/// Blocks the fish is away from the hook per tick left of its approach.
const APPROACH_STEP: f64 = 0.1;
/// Radians the fish's direction drifts by each tick (standard deviation of 119
/// captured ticks).
const APPROACH_DRIFT: f64 = 0.117;
/// Blocks between the hook and a splash (78 captured: 2.52 to 5.96).
const SPLASH_DISTANCE: std::ops::Range<f64> = 2.5..6.0;
/// The chances rain hurries the fish and a covered sky delays it, each tick.
const RAIN_HURRY: f32 = 0.25;
const ROOF_DELAY: f32 = 0.5;

/// A catch flies at this part of the way to [`CATCH_AIM`] above the owner's
/// feet per tick, and up by [`CATCH_LIFT`] times the fourth root of the
/// distance. The three captured catches, all 3.4 blocks away, fit to 2e-6.
const PULL: f64 = 0.1;
const CATCH_AIM: f64 = 1.745;
const CATCH_LIFT: f64 = 0.083_355;
/// The lift of a pulled actor, from the one captured cow.
const ACTOR_LIFT: f64 = 0.21;
const CATCH_EXPERIENCE: RangeInclusive<u32> = 1..=6;
/// Where the experience appears: this far above the owner's feet and half a
/// block along its view.
const EXPERIENCE_HEIGHT: f64 = 0.9;
const EXPERIENCE_AHEAD: f64 = 0.5;

const WEAR_CATCH: i32 = 1;
const WEAR_GROUND: i32 = 2;
const WEAR_ACTOR: i32 = 3;

/// The height a hooked actor carries the hook at, as a part of its own.
const HOOKED_HEIGHT: f64 = 0.8;
const MAX_OWNER_DISTANCE: f64 = 32.0;
const GROUND_LIFETIME: u64 = 1200;

/// Whether `stack` is a fishing rod.
pub fn is_rod(stack: &ItemStack) -> bool {
    stack.item_id() == FISHING_ROD
}

/// The hook a player has out.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct CastHook(pub Entity);

/// What a hook is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookState {
    Flying,
    /// In a block, since this age of the hook.
    Stuck {
        since: u64,
    },
    /// Floating in water.
    Bobbing,
    /// Carried by a hooked actor.
    Hooked(Entity),
}

/// A cast hook.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct FishingHook {
    pub owner: Entity,
    pub state: HookState,
    /// Luck of the Sea of the rod at the cast.
    pub luck: u8,
    /// Ticks since the cast.
    pub age: u64,
    pub bite: BiteCycle,
}

/// The wait for a fish, of a hook in water.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiteCycle {
    /// Lure of the rod at the cast.
    pub lure: u8,
    pub phase: BitePhase,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BitePhase {
    /// The next tick starts a wait.
    Idle,
    Waiting {
        ticks: i32,
    },
    /// A fish comes from the direction `angle`, in radians.
    Approaching {
        ticks: i32,
        angle: f64,
    },
    /// Reeling in now catches it.
    Biting {
        ticks: i32,
    },
}

/// What a tick of the bite cycle shows; offsets are x and z from the hook.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BiteEvent {
    Splash { offset: DVec2 },
    Approach { offset: DVec2, angle: f64 },
    Bite,
}

impl BiteCycle {
    fn new(lure: u8) -> Self {
        Self {
            lure,
            phase: BitePhase::Idle,
        }
    }

    pub fn biting(&self) -> bool {
        matches!(self.phase, BitePhase::Biting { .. })
    }

    /// One tick, in which `speed` ticks of waiting pass (0 to 2).
    fn tick(&mut self, speed: i32, rng: &mut impl Rng) -> Option<BiteEvent> {
        let direction = |angle: f64| DVec2::new(angle.sin(), angle.cos());
        match self.phase {
            BitePhase::Idle => {
                let ticks = rng.gen_range(WAIT_TICKS) - i32::from(self.lure) * LURE_TICKS;
                self.phase = BitePhase::Waiting {
                    ticks: ticks.max(MIN_WAIT_TICKS),
                };
                None
            }
            BitePhase::Waiting { ticks } => {
                let ticks = ticks - speed;
                let splash = rng.r#gen::<f32>() < splash_chance(ticks);
                let event = splash.then(|| BiteEvent::Splash {
                    offset: direction(rng.gen_range(0.0..std::f64::consts::TAU))
                        * rng.gen_range(SPLASH_DISTANCE),
                });
                self.phase = if ticks > 0 {
                    BitePhase::Waiting { ticks }
                } else {
                    BitePhase::Approaching {
                        ticks: rng.gen_range(APPROACH_TICKS),
                        // BDS sends angles up to 20,626: a random angle in
                        // degrees converted to degrees once more.
                        angle: rng.gen_range(0.0f64..360.0).to_degrees(),
                    }
                };
                event
            }
            BitePhase::Approaching { ticks, angle } => {
                let ticks = ticks - speed;
                if ticks <= 0 {
                    self.phase = BitePhase::Biting {
                        ticks: rng.gen_range(BITE_TICKS),
                    };
                    return Some(BiteEvent::Bite);
                }
                let angle = angle + gaussian(rng) * APPROACH_DRIFT;
                self.phase = BitePhase::Approaching { ticks, angle };
                Some(BiteEvent::Approach {
                    offset: direction(angle) * f64::from(ticks) * APPROACH_STEP,
                    angle,
                })
            }
            BitePhase::Biting { ticks } => {
                self.phase = if ticks > 1 {
                    BitePhase::Biting { ticks: ticks - 1 }
                } else {
                    BitePhase::Idle
                };
                None
            }
        }
    }
}

/// The chance of a splash with `left` ticks of the wait to go: rising over its
/// last three seconds (BDS: 69 splashes in the four captured waits, 68
/// expected).
fn splash_chance(left: i32) -> f32 {
    let left = left.max(0) as f32;
    0.15 + if left < 20.0 {
        (20.0 - left) * 0.05
    } else if left < 40.0 {
        (40.0 - left) * 0.02
    } else if left < 60.0 {
        (60.0 - left) * 0.01
    } else {
        0.0
    }
}

/// Use a rod: reel the player's hook in, or cast one.
pub fn use_rod(world: &mut World, player: Entity, rod: &ItemStack) {
    let out = world.get::<CastHook>(player).and_then(|cast| {
        let hook = world.get::<FishingHook>(cast.0)?;
        Some((cast.0, hook.age))
    });
    // A cast costs nothing, so a flood of uses gets one hook per tick: one that
    // has not flown yet stays out.
    if matches!(out, Some((_, 0))) {
        return;
    }
    if let Some(item) = rod.item() {
        completed(world, player, item.network_id(), UseMethod::None);
    }
    let Some((hook, _)) = out else {
        cast(world, player, rod);
        return;
    };
    let wear = reel(world, player, hook);
    remove_hook(world, hook);
    if wear > 0 {
        wear_held(world, player, wear);
    }
}

fn cast(world: &mut World, player: Entity, rod: &ItemStack) {
    let (Some(eye), Some(look), Some(owner_id)) = (
        world.get::<Position>(player).map(|p| p.0),
        world.get::<Rotation>(player).copied(),
        drop_thrower_id(world, player),
    ) else {
        return;
    };
    let hook = match launch(world, player, ActorType::FishingHook, None) {
        Ok(hook) => hook,
        Err(error) => {
            warn!(%error, "Casting a fishing hook failed");
            return;
        }
    };
    let start = eye + view_direction(look.yaw, 0.0) * CAST_AHEAD - DVec3::Y * CAST_DROP;
    move_synced_sounds(world, hook, start + DVec3::Y * CAST_SOUND_HEIGHT);
    let mut actor = world.entity_mut(hook);
    // It flies by the rules below, not as other projectiles do.
    actor.remove::<ProjectileFlight>();
    actor.insert((
        Position(start),
        FishingHook {
            owner: player,
            state: HookState::Flying,
            luck: rod.enchantment_level(Enchantment::LuckOfTheSea),
            age: 0,
            bite: BiteCycle::new(rod.enchantment_level(Enchantment::Lure)),
        },
    ));
    if let Some(mut metadata) = actor.get_mut::<EntityMetadata>() {
        metadata.set_long(ids::OWNER, owner_id);
        metadata.set_long(ids::TARGET, 0);
        for key in [ids::FISHX, ids::FISHZ, ids::FISHANGLE] {
            metadata.set_float(key, 0.0);
        }
    }
    record_spawn_state(world, hook, Some(false));
    world.entity_mut(player).insert(CastHook(hook));
}

/// Remove `hook`, and its owner's memory of it.
pub fn remove_hook(world: &mut World, hook: Entity) {
    if let Some(owner) = world.get::<FishingHook>(hook).map(|hook| hook.owner)
        && world.get::<CastHook>(owner) == Some(&CastHook(hook))
    {
        world.entity_mut(owner).remove::<CastHook>();
    }
    if let Ok(hook) = world.get_entity_mut(hook) {
        hook.despawn();
    }
}

/// The feet of a player (its `Position` is its eyes).
fn feet(world: &World, player: Entity) -> Option<DVec3> {
    Some(world.get::<Position>(player)?.0 - DVec3::Y * PLAYER_EYE_HEIGHT)
}

/// Whether `owner` still holds the line of a hook at `at`. A sleeper does: what
/// BDS does with its hook is not measured.
fn still_fishing(world: &World, owner: Entity, at: DVec3) -> bool {
    world.get_entity(owner).is_ok()
        && !world.get::<Health>(owner).is_some_and(Health::is_dead)
        && world.get::<GameMode>(owner) != Some(&GameMode::Spectator)
        && held(world, owner).is_some_and(|(_, stack)| is_rod(&stack))
        && feet(world, owner).is_some_and(|feet| feet.distance(at) <= MAX_OWNER_DISTANCE)
}

/// Reel `hook` in; returns the wear it costs the rod.
fn reel(world: &mut World, owner: Entity, hook: Entity) -> i32 {
    let (Some(state), Some(at), Some(feet)) = (
        world.get::<FishingHook>(hook).copied(),
        world.get::<Position>(hook).map(|p| p.0),
        feet(world, owner),
    ) else {
        return 0;
    };
    let way = feet + DVec3::Y * CATCH_AIM - at;
    match state.state {
        HookState::Hooked(target) if world.get_entity(target).is_ok() => {
            let motion = motion_along(way, ACTOR_LIFT);
            if world.get::<Player>(target).is_some() {
                push_player(world, target, motion);
            } else if let Some(mut velocity) = world.get_mut::<Velocity>(target) {
                velocity.0 += motion;
            }
            WEAR_ACTOR
        }
        HookState::Stuck { .. } => WEAR_GROUND,
        HookState::Bobbing if state.bite.biting() => {
            land_catch(
                world,
                owner,
                hook,
                state.luck,
                at,
                motion_along(way, CATCH_LIFT),
            );
            WEAR_CATCH
        }
        _ => 0,
    }
}

/// The motion that carries something `way` to the owner.
fn motion_along(way: DVec3, lift: f64) -> DVec3 {
    way * PULL + DVec3::Y * lift * way.length().sqrt().sqrt()
}

/// Roll the hook's table, send the catch off with `motion` and give the owner
/// its experience.
fn land_catch(world: &mut World, owner: Entity, hook: Entity, luck: u8, at: DVec3, motion: DVec3) {
    let mut rng = StdRng::seed_from_u64(
        world
            .get_resource_or_init::<EntityRandom>()
            .0
            .r#gen::<u64>(),
    );
    for stack in roll_catch(world, hook, luck, &mut rng) {
        if let Some(item) = spawn_item_drop(world, at, stack, None) {
            // The captured catches were picked up on their seventh tick.
            world
                .entity_mut(item)
                .insert((Velocity(motion), PickupDelay::new(0), Caught));
        }
    }
    if let (Some(feet), Some(look)) = (feet(world, owner), world.get::<Rotation>(owner).copied()) {
        let ahead = view_direction(look.yaw, look.pitch) * EXPERIENCE_AHEAD;
        spawn_experience(
            world,
            feet + DVec3::Y * EXPERIENCE_HEIGHT + ahead,
            rng.gen_range(CATCH_EXPERIENCE),
        );
    }
}

fn roll_catch(world: &World, hook: Entity, luck: u8, rng: &mut StdRng) -> Vec<ItemStack> {
    let Some(name) = world.get::<LootConfig>(hook).map(|loot| &loot.table) else {
        return Vec::new();
    };
    let Some(table) = unastar_data::loot::get(name) else {
        warn!(table = %name, "Fishing table is not in the loot registry");
        return Vec::new();
    };
    let context = LootContext {
        luck,
        items: world
            .get_resource::<ItemRegistryResource>()
            .map(|items| &*items.0),
        ..LootContext::default()
    };
    match unastar_rules::loot::roll(unastar_data::loot::vanilla(), table, &context, rng) {
        Ok(drops) => loot_stacks(world, drops),
        Err(error) => {
            warn!(table = %name, %error, "Fishing table cannot be evaluated");
            Vec::new()
        }
    }
}

/// What a flying hook may catch on.
pub type Catchable = (
    Or<(With<MobKind>, With<Player>, With<DroppedItem>)>,
    Without<Projectile>,
    Without<Dead>,
);

/// What the first look at every actor reads.
pub type Whereabouts = (Entity, &'static Position, Option<&'static PhysicsBody>);

/// Reused per-tick buffers.
#[derive(Default)]
pub struct Scratch {
    due: Vec<Entity>,
    /// The actors a flying hook may meet this tick.
    near: Vec<Entity>,
    boxes: Vec<Aabb>,
    hits: Vec<(f64, Entity)>,
}

/// No corner of a player's box is further from its eyes.
const PLAYER_REACH: f64 = 2.0;

/// Whether an actor at `position` may touch a path of half the length `half`
/// around `middle`: never false for one whose box, grown by
/// [`PROJECTILE_HIT_INFLATE_MAX`], the path meets.
fn may_meet(middle: DVec3, half: f64, position: DVec3, body: Option<&PhysicsBody>) -> bool {
    let reach = body.map_or(PLAYER_REACH, |body| body.width + body.height);
    let far = half + reach + 2.0 * PROJECTILE_HIT_INFLATE_MAX;
    position.distance_squared(middle) <= far * far
}

/// System (exclusive, `PhysicsSet`, after the projectiles flew): one tick of
/// every hook.
pub fn tick_fishing_hooks(
    world: &mut World,
    hooks: &mut QueryState<Entity, With<FishingHook>>,
    actors: &mut QueryState<Whereabouts, Catchable>,
    mut scratch: Local<Scratch>,
) {
    let mut due = std::mem::take(&mut scratch.due);
    due.extend(hooks.iter(world));
    for hook in due.drain(..) {
        tick_hook(world, hook, actors, &mut scratch);
    }
    scratch.due = due;
}

fn tick_hook(
    world: &mut World,
    hook: Entity,
    actors: &mut QueryState<Whereabouts, Catchable>,
    scratch: &mut Scratch,
) {
    let (Some(mut state), Some(at)) = (
        world.get::<FishingHook>(hook).copied(),
        world.get::<Position>(hook).map(|p| p.0),
    ) else {
        return;
    };
    if !still_fishing(world, state.owner, at) {
        remove_hook(world, hook);
        return;
    }
    // Frozen until its chunk loads, like every actor.
    if world.block_at(at.floor().as_ivec3()).is_none() {
        return;
    }
    state.age += 1;
    state.state = match state.state {
        HookState::Flying => fly(world, hook, &state, at, actors, scratch),
        HookState::Stuck { since } if state.age - since >= GROUND_LIFETIME => {
            remove_hook(world, hook);
            return;
        }
        stuck @ HookState::Stuck { .. } => stuck,
        HookState::Bobbing => bob(world, hook, &mut state.bite, at),
        HookState::Hooked(target) => ride(world, hook, target),
    };
    if state.age >= PROJECTILE_VISIBLE_TICK {
        set_actor_invisible(world, hook, false);
    }
    world.entity_mut(hook).insert(state);
}

/// One tick of flight: into a block, an actor, water, or on through the air.
fn fly(
    world: &mut World,
    hook: Entity,
    state: &FishingHook,
    mut at: DVec3,
    actors: &mut QueryState<Whereabouts, Catchable>,
    scratch: &mut Scratch,
) -> HookState {
    let velocity = world.get::<Velocity>(hook).map_or(DVec3::ZERO, |v| v.0);
    let step = (velocity - DVec3::Y * LINE_SINK) * LINE_DRAG;
    // One pass over the actors for the whole tick, by distance alone: casts are
    // free, and most actors are nowhere near.
    let half = step * MOVES_PER_TICK as f64 / 2.0;
    scratch.near.clear();
    scratch.near.extend(
        actors
            .iter(world)
            .filter(|(_, position, body)| may_meet(at + half, half.length(), position.0, *body))
            .map(|(actor, ..)| actor)
            .filter(|actor| *actor != state.owner && *actor != hook),
    );
    for _ in 0..MOVES_PER_TICK {
        match next_hit(world, state.age, at, step, scratch) {
            Some(Obstacle::Block(part)) => {
                at += step * part;
                stop(world, hook, at, true);
                // The unnamed sound of a projectile hitting a block.
                queue_synced_sound(world, None, at, "undefined", -1);
                return HookState::Stuck { since: state.age };
            }
            Some(Obstacle::Actor(target)) => {
                return hook_actor(world, hook, state.owner, target, at);
            }
            None => at += step,
        }
        if let Some(surface) = water_surface(world, at) {
            stop(world, hook, DVec3::new(at.x, surface, at.z), false);
            return HookState::Bobbing;
        }
    }
    let (gravity, inertia) = world
        .get::<ProjectileConfig>(hook)
        .map_or((0.0, 1.0), |config| (config.0.gravity, config.0.inertia));
    let (yaw, pitch) = heading(step);
    world.entity_mut(hook).insert((
        Position(at),
        Velocity(step * inertia - DVec3::Y * gravity),
        Rotation::with_head_yaw(yaw, pitch, 0.0),
    ));
    HookState::Flying
}

/// Put the hook to rest at `at`.
fn stop(world: &mut World, hook: Entity, at: DVec3, on_ground: bool) {
    world.entity_mut(hook).insert((
        Position(at),
        Velocity(DVec3::ZERO),
        Rotation::with_head_yaw(0.0, 0.0, 0.0),
        OnGround(on_ground),
    ));
}

/// What stops a move: a block after this part of it, or an actor.
enum Obstacle {
    Block(f64),
    Actor(Entity),
}

/// The first block or nearby actor in the way of the move from `from` by `step`.
fn next_hit(
    world: &mut World,
    age: u64,
    from: DVec3,
    step: DVec3,
    scratch: &mut Scratch,
) -> Option<Obstacle> {
    let Scratch {
        near, boxes, hits, ..
    } = scratch;
    let to = from + step;
    let swept = Aabb::new(from.min(to), from.max(to)).inflate(DVec3::splat(1e-7));
    boxes.clear();
    collect_block_boxes(world, swept, boxes);
    let block = boxes
        .iter()
        .filter_map(|aabb| segment_entry(aabb, from, step))
        .min_by(f64::total_cmp);
    // Actors are hit in a box that grows with the flight, as by every
    // projectile.
    let grow = ((age as f64 - PROJECTILE_HIT_INFLATE_DELAY) * PROJECTILE_HIT_INFLATE_STEP)
        .clamp(0.0, PROJECTILE_HIT_INFLATE_MAX);
    hits.clear();
    let view = &*world;
    hits.extend(
        near.iter()
            .filter_map(|&actor| {
                let aabb = catch_box(view, actor)?.inflate(DVec3::splat(grow));
                Some((segment_entry(&aabb, from, step)?, actor))
            })
            .filter(|(part, _)| block.is_none_or(|block| *part < block)),
    );
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    for &(_, actor) in hits.iter() {
        // An enderman is gone before the hook reaches it.
        if !crate::entity::mob::life::teleport::dodge_projectile(world, actor) {
            return Some(Obstacle::Actor(actor));
        }
    }
    block.map(Obstacle::Block)
}

/// The box of an actor a hook may catch on: a living mob, an item, or a player
/// other players may hurt.
fn catch_box(world: &World, actor: Entity) -> Option<Aabb> {
    if world.get::<Dead>(actor).is_some() {
        return None;
    }
    let position = world.get::<Position>(actor)?.0;
    if world.get::<Player>(actor).is_some() {
        let safe = world.get::<GameMode>(actor) == Some(&GameMode::Spectator)
            || world.get::<Health>(actor).is_some_and(Health::is_dead)
            || !world.get_resource::<GameRules>().is_none_or(|r| r.pvp);
        return (!safe).then(|| player_box(position));
    }
    let body = world.get::<PhysicsBody>(actor)?;
    Some(Aabb::from_feet(position, body.width, body.height))
}

/// Catch on `target`, coming from `from`: it is hit without damage.
fn hook_actor(
    world: &mut World,
    hook: Entity,
    owner: Entity,
    target: Entity,
    from: DVec3,
) -> HookState {
    let hit = Hit {
        damage: 0.0,
        cause: ActorDamageCause::Projectile,
        attacker: Some(owner),
        by_player: true,
        knockback_from: Some(from),
        knockback_power: knockback_power_of(world, hook, target),
    };
    if world.get::<Player>(target).is_some() {
        hurt_player(world, target, &hit);
    } else if world.get::<MobKind>(target).is_some() {
        hurt_mob(world, target, hit);
    }
    hang_on(world, hook, Some(target));
    ride(world, hook, target)
}

/// Show clients what the hook hangs on: its `TARGET`, and no gravity or
/// collision of its own while it does.
fn hang_on(world: &mut World, hook: Entity, target: Option<Entity>) {
    let id = target
        .and_then(|target| drop_thrower_id(world, target))
        .unwrap_or(0);
    let mut actor = world.entity_mut(hook);
    let words = actor.get_mut::<ActorFlags>().map(|mut flags| {
        for flag in [actor_flags::HAS_GRAVITY, actor_flags::HAS_COLLISION] {
            flags
                .update(flag, target.is_none())
                .expect("catalogue flag index");
        }
        *flags.snapshot().words()
    });
    if let Some(mut metadata) = actor.get_mut::<EntityMetadata>() {
        metadata.set_long(ids::TARGET, id);
        if let Some(words) = words {
            metadata.set_long(ids::RESERVED_0, words[0] as i64);
            metadata.set_long(ids::RESERVED_092, words[1] as i64);
        }
    }
}

/// Follow the hooked actor; the hook falls once it is gone.
fn ride(world: &mut World, hook: Entity, target: Entity) -> HookState {
    let Some(aabb) = catch_box(world, target) else {
        hang_on(world, hook, None);
        return HookState::Flying;
    };
    let middle = (aabb.min + aabb.max) / 2.0;
    let height = aabb.min.y + (aabb.max.y - aabb.min.y) * HOOKED_HEIGHT;
    world.entity_mut(hook).insert((
        Position(DVec3::new(middle.x, height, middle.z)),
        Velocity(DVec3::ZERO),
        OnGround(false),
    ));
    HookState::Hooked(target)
}

/// The cell whose water a hook at `at` floats in: one resting on the top of
/// the water is in it.
fn float_cell(at: DVec3) -> IVec3 {
    (at - DVec3::Y * 0.01).floor().as_ivec3()
}

fn is_water(world: &World, cell: IVec3) -> bool {
    world
        .block_at(cell)
        .and_then(|state| world.registry().liquid_state(state))
        .is_some_and(|liquid| liquid.kind == LiquidKind::Water)
}

/// The top of the water a hook at `at` is in, if it is in water.
fn water_surface(world: &World, at: DVec3) -> Option<f64> {
    let mut cell = float_cell(at);
    if !is_water(world, cell) {
        return None;
    }
    for _ in 0..MAX_WATER_ABOVE {
        if !is_water(world, cell + IVec3::Y) {
            break;
        }
        cell.y += 1;
    }
    // Sources (0) and falling water (8 and more) fill their cell.
    let depth = world
        .block_at(cell)
        .and_then(|state| world.registry().liquid_state(state))
        .map_or(0, |liquid| if liquid.depth < 8 { liquid.depth } else { 0 });
    Some(f64::from(cell.y) + 1.0 - f64::from(depth) / UNDERWATER_LEVEL_STEPS)
}

/// One tick in water: bob, and wait for a bite.
fn bob(world: &mut World, hook: Entity, bite: &mut BiteCycle, at: DVec3) -> HookState {
    let Some(surface) = water_surface(world, at) else {
        return HookState::Flying;
    };
    let (open, raining) = sky_above(world, float_cell(at) + IVec3::Y);
    let sinking = world.get::<Velocity>(hook).map_or(0.0, |v| v.0.y);
    let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
    let mut motion = if at.y >= surface {
        (sinking - LINE_SINK * MOVES_PER_TICK as f64) * LINE_DRAG
    } else {
        (sinking + (surface - BOB_DEPTH - at.y) * BOB_PULL) * BOB_DRAG
    };
    if bite.biting() {
        motion -= BITE_DIP * rng.r#gen::<f64>() * rng.r#gen::<f64>() * rng.r#gen::<f64>();
    }
    let mut speed = 1;
    if raining && rng.r#gen::<f32>() < RAIN_HURRY {
        speed += 1;
    }
    if !open && rng.r#gen::<f32>() < ROOF_DELAY {
        speed -= 1;
    }
    let event = bite.tick(speed, rng);
    let next = DVec3::new(at.x, (at.y + motion).max(surface - MAX_DIP), at.z);
    let (_, pitch) = heading(DVec3::Y * motion);
    world.entity_mut(hook).insert((
        Position(next),
        Velocity(DVec3::Y * motion),
        Rotation::with_head_yaw(0.0, pitch, 0.0),
        OnGround(false),
    ));
    if let Some(event) = event {
        show(world, hook, next, event);
    }
    HookState::Bobbing
}

/// Whether nothing covers `cell`, and whether rain falls there.
fn sky_above(world: &World, cell: IVec3) -> (bool, bool) {
    let (cx, cz) = world_to_chunk_coords(cell.x, cell.z);
    let open = world
        .resource::<ChunkManager>()
        .get_by_coords(cx, cz)
        .and_then(|chunk| world.get::<ChunkData>(chunk))
        .is_some_and(|chunk| {
            let (x, _, z) = world_to_local_coords(cell.x, cell.y, cell.z);
            i32::from(chunk.inner.height_map().at(x, z)) <= cell.y
        });
    let falling = world
        .get_resource::<WeatherLevels>()
        .is_some_and(|levels| levels.rain_falls(world.resource::<TickCounter>().current));
    let raining = open
        && falling
        && biome_at(world, cell)
            .and_then(|biome| biome.climate.as_ref())
            .is_some_and(|climate| {
                climate.downfall > 0.0 && climate.temperature >= SNOW_TEMPERATURE
            });
    (open, raining)
}

/// Show a bite event of the hook at `at` to its viewers.
fn show(world: &mut World, hook: Entity, at: DVec3, event: BiteEvent) {
    let here = DVec2::new(at.x, at.z);
    let (name, fish) = match event {
        BiteEvent::Splash { offset } => (
            Some(EnumsActorEvent::FishhookTease),
            Some((here + offset, None)),
        ),
        BiteEvent::Approach { offset, angle } => {
            let swims = here + offset;
            let cell = float_cell(DVec3::new(swims.x, at.y, swims.y));
            let seen = is_water(world, cell).then_some(EnumsActorEvent::FishhookFishpos);
            (seen, Some((offset, Some(angle))))
        }
        BiteEvent::Bite => (Some(EnumsActorEvent::FishhookHooktime), None),
    };
    if let Some(name) = name {
        send_actor_event(world, hook, name, 0);
    }
    if let (Some((fish, angle)), Some(mut metadata)) = (fish, world.get_mut::<EntityMetadata>(hook))
    {
        metadata.set_float(ids::FISHX, fish.x as f32);
        metadata.set_float(ids::FISHZ, fish.y as f32);
        if let Some(angle) = angle {
            metadata.set_float(ids::FISHANGLE, angle as f32);
        }
    }
}

#[cfg(test)]
mod tests;
