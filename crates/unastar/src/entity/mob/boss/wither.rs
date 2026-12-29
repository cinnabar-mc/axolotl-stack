//! What the wither does besides thinking (its goals are `mob::ai::wither`).
//!
//! - **Growing.** A new wither stands still for [`WITHER_GROWING_TICKS`], beyond
//!   harm, while its health rises from 1 to its maximum, the share of its
//!   definition's that the difficulty leaves it: by as much a tick as fills it
//!   in that time, rounded up, so an easy and a normal one are full after 150
//!   ticks. Every player hears it ([`WITHER_GROWTH_SOUNDS`]). Then it bursts.
//! - **Breaking out.** [`WITHER_BREAK_DELAY`] after something hurt it, the
//!   blocks within a block of its box break and drop, unless `mobGriefing` is
//!   off: obsidian and liquids too, unbreakable ones not. All withers together
//!   look at [`CELLS_PER_TICK`] cells a tick for this; the others wait. Dashes do
//!   not count.
//! - **Quicker.** On normal and hard, hurts that take it past some sixths of its
//!   health halve the ticks between its skulls ([`WITHER_QUICKER`]), once a hurt.
//! - **Armoured.** The hurt that takes it to half its health makes projectiles
//!   harmless for good, also once it is healed. It crashes to the ground, bursts
//!   there, on normal and hard with [`WITHER_GUARDS`] wither skeletons, and lies
//!   for [`WITHER_LIE_TICKS`].
//! - **Dashing** ([`dash`]): it breaks what is within two blocks of its box and
//!   hurts whoever is in its way.
//! - It regains no health by itself or from a kill.
//! - **Damage.** It remembers who hurt it how much
//!   (`behavior.wither_target_highest_damage`).
//! - **Dying.** Its death takes [`FADING_TICKS`] ([`Fading`]): it stands, counts down in
//!   its actor data, flickers between its two looks ([`flickers`]) and is heard three
//!   times. Then it bursts once more and leaves its star, and its experience a tick
//!   later. Recorded from BDS 1.26.51 (`testdata/bds-1.26.51-wither-death.json`) for
//!   withers killed right after they were summoned.
//!
//! Measured on BDS 1.26.71 but for the death: `docs/research/wither-bds-1.26.71.md`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use tracing::warn;
use unastar_data::actor_components::body::ActorDamageCause;

use crate::ecs::TickCounter;
use crate::entity::components::{Health, OnGround, PhysicsBody, Position, Velocity};
use crate::entity::definition::components::MovementConfig;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::attributes::FollowRange;
use crate::entity::mob::combat::death::end_fading;
use crate::entity::mob::combat::roar::actors_in;
use crate::entity::mob::combat::{Hit, hurt_mob};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::constants::{
    WITHER_BREAK_DELAY, WITHER_BREAK_REACH, WITHER_BURST_POWER, WITHER_BURST_UP,
    WITHER_CRASH_BURST_UP, WITHER_DASH_BREAK_REACH, WITHER_DASH_DAMAGE, WITHER_DASH_SPEED,
    WITHER_EXTRA_HEIGHT, WITHER_FOLLOW_RANGE, WITHER_GROWING_TICKS, WITHER_GROWTH_SOUNDS,
    WITHER_GUARDS, WITHER_HEALTH_SHARE, WITHER_LIE_TICKS, WITHER_MOVEMENT, WITHER_QUICKER,
    WITHER_SKULL_GAP,
};
use crate::entity::mob::net::network::MobNetState;
use crate::entity::mob::net::sound::{body_centre, play_global_sound, play_level_sound};
use crate::entity::mob::state::Dead;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::player_life::hurt::hurt_player;
use crate::entity::systems::BlockSource;
use crate::registry::block::BlockId;
use crate::registry::collision::Aabb;
use crate::server::game::blocks::destroy_block;
use crate::server::game::explosion::{Blast, BlastSource, explode, in_water};
use crate::world::rules::{Difficulty, GameRules};

/// Most attackers a wither remembers; the one that did least is forgotten.
const MAX_ATTACKERS: usize = 32;
/// Cells all hurt withers together look at for blocks to break in a tick. A safety
/// cap of ours: one looks at 96, once a hurt. A dash looks at 288 in each of its
/// ticks and is not held back by it: one that waited would not get through.
const CELLS_PER_TICK: usize = 256;

const GUARD: &str = "minecraft:wither_skeleton";
const BREAK_SOUND: &str = "break.block";
const SPAWN_SOUND: &str = "spawn";
const EXPLODE_SOUND: &str = "explode";

/// The wither's own state.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct Wither {
    /// Ticks until it breaks the blocks around it, once it was hurt.
    break_in: Option<u32>,
    /// A hurt took it to half its health.
    pub armoured: bool,
    /// It crashes to the ground, where it bursts.
    pub falling: bool,
    /// Ticks it still lies there.
    lies: u32,
    /// Ticks between two of its skulls.
    pub gap: u32,
    /// How often it was hurt.
    pub hurts: u32,
    /// Who hurt it, and how much.
    wounds: Vec<(Entity, f32)>,
}

impl Default for Wither {
    fn default() -> Self {
        Self {
            break_in: None,
            armoured: false,
            falling: false,
            lies: 0,
            gap: WITHER_SKULL_GAP,
            hurts: 0,
            wounds: Vec::new(),
        }
    }
}

impl Wither {
    /// Whether it lies on the ground after its crash.
    pub fn lies(&self) -> bool {
        self.lies > 0
    }

    /// Ticks until it may get up: all of them while it still falls.
    pub fn down_for(&self) -> u32 {
        if self.falling {
            WITHER_LIE_TICKS
        } else {
            self.lies
        }
    }

    /// A hurt left it `health` of `most`: it shoots quicker past the next of its
    /// sixths, one for each hurt.
    fn quickens(&mut self, health: f32, most: f32) {
        let [first, second] = WITHER_QUICKER[usize::from(self.armoured)];
        let sixth = if self.gap == WITHER_SKULL_GAP {
            first
        } else {
            second
        };
        if self.gap > WITHER_SKULL_GAP / 4 && health <= most * sixth / 6.0 {
            self.gap /= 2;
        }
    }

    /// Who hurt it, the one that did most first.
    pub fn attackers(&self) -> Vec<Entity> {
        let mut wounds = self.wounds.clone();
        wounds.sort_by(|a, b| b.1.total_cmp(&a.1));
        wounds.into_iter().map(|(attacker, _)| attacker).collect()
    }

    fn wounded(&mut self, attacker: Entity, damage: f32) {
        if let Some((_, dealt)) = self.wounds.iter_mut().find(|(who, _)| *who == attacker) {
            *dealt += damage;
            return;
        }
        if self.wounds.len() >= MAX_ATTACKERS {
            let least = (0..self.wounds.len())
                .min_by(|&a, &b| self.wounds[a].1.total_cmp(&self.wounds[b].1));
            if let Some(least) = least {
                self.wounds.swap_remove(least);
            }
        }
        self.wounds.push((attacker, damage));
    }
}

/// The wither still grows.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Growing {
    pub left: u32,
}

/// Ticks from a wither's death to its last burst.
pub const FADING_TICKS: u32 = 198;
/// What [`ids::INV`] counts down from at its death.
const FADES_FROM: u32 = 199;
/// The ticks of its death in which it flickers, before it does in every one.
const FLICKERS: [u32; 13] = [14, 27, 38, 47, 54, 59, 62, 63, 69, 71, 74, 75, 77];
const FLICKERS_ALWAYS: u32 = 79;
/// What is heard of a dying wither from its eyes, and in which tick.
const DEATH_SOUNDS: [(u32, &str); 3] = [
    (1, "death.min.volume"),
    (79, "death"),
    (139, "death.mid.volume"),
];
/// How far over its feet its death sounds and its last burst are.
const DEATH_HEARD_UP: f64 = 2.55;
const LAST_BURST_UP: f64 = 2.7;

/// The wither is dead and not gone yet. It pays at the end, and is saved until then.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Fading {
    /// Ticks since its death.
    ticks: u32,
    /// The server tick that was counted last; none of a loaded one.
    counted: Option<u64>,
    /// See [`crate::entity::mob::combat::death::Dying`].
    pub killed_by_player: bool,
}

/// The look (of the armour) a dying wither turns to in the tick `ticks` of its death.
fn flickers(ticks: u32) -> Option<bool> {
    if ticks >= FLICKERS_ALWAYS {
        return Some(!ticks.is_multiple_of(2));
    }
    let turn = FLICKERS.iter().position(|flicker| *flicker == ticks)?;
    Some(!turn.is_multiple_of(2))
}

/// Whether `mob` is a wither, which dies slowly: it begins to.
pub(in crate::entity::mob) fn fades(
    world: &mut World,
    mob: Entity,
    killed_by_player: bool,
) -> bool {
    if world.get::<Wither>(mob).is_none() {
        return false;
    }
    let now = world.resource::<TickCounter>().current;
    fade_on(world, mob, 0, Some(now), killed_by_player);
    true
}

/// The wither `mob` is dead for `ticks` ticks.
fn fade_on(
    world: &mut World,
    mob: Entity,
    ticks: u32,
    counted: Option<u64>,
    killed_by_player: bool,
) {
    let mut wither = world.entity_mut(mob);
    wither.remove::<Growing>().insert((
        Dead,
        Fading {
            ticks,
            counted,
            killed_by_player,
        },
    ));
    if let Some(mut metadata) = wither.get_mut::<EntityMetadata>() {
        metadata.set_int(ids::INV, FADES_FROM.saturating_sub(ticks) as i32);
    }
}

/// System (exclusive, with [`tick_withers`]): every dying wither's tick.
pub fn fade_withers(
    world: &mut World,
    withers: &mut QueryState<(Entity, &mut Fading)>,
    mut due: Local<Vec<(Entity, Fading)>>,
) {
    let now = world.resource::<TickCounter>().current;
    for (wither, mut fading) in withers.iter_mut(world) {
        // Not in the tick it died in.
        if fading.counted != Some(now) {
            fading.counted = Some(now);
            fading.ticks += 1;
            due.push((wither, *fading));
        }
    }
    for (wither, fading) in due.drain(..) {
        fade(world, wither, fading);
    }
}

fn fade(world: &mut World, wither: Entity, fading: Fading) {
    let ticks = fading.ticks;
    if let Some(mut metadata) = world.get_mut::<EntityMetadata>(wither) {
        metadata.set_int(ids::INV, FADES_FROM.saturating_sub(ticks) as i32);
        if let Some(look) = flickers(ticks) {
            metadata.set_short(ids::AERIAL_ATTACK, i16::from(look));
        }
    }
    let Some(feet) = world.get::<Position>(wither).map(|feet| feet.0) else {
        return;
    };
    for (_, sound) in DEATH_SOUNDS.iter().filter(|(tick, _)| *tick == ticks) {
        let at = feet + DVec3::Y * DEATH_HEARD_UP;
        play_level_sound(world, Some(wither), at, sound, -1);
    }
    if ticks >= FADING_TICKS {
        blow_up(world, wither, feet, feet + DVec3::Y * LAST_BURST_UP);
        world.entity_mut(wither).remove::<Fading>();
        end_fading(world, wither, fading.killed_by_player);
    }
}

fn difficulty(world: &World) -> Difficulty {
    world
        .get_resource::<Difficulty>()
        .copied()
        .unwrap_or_default()
}

fn griefing(world: &World) -> bool {
    world
        .get_resource::<GameRules>()
        .is_none_or(|rules| rules.mob_griefing)
}

/// The actor data a wither starts with: no head has a target, and it attacks
/// from the air.
pub(in crate::entity::mob) fn actor_data(metadata: &mut EntityMetadata) {
    for head in [ids::TARGET_A, ids::TARGET_B, ids::TARGET_C] {
        metadata.set_long(head, -1);
    }
    metadata.set_int(ids::INV, 0);
    metadata.set_int(ids::SPAWNING_FRAMES, WITHER_GROWING_TICKS as i32);
    metadata.set_short(ids::AERIAL_ATTACK, 1);
}

/// Give a wither its own state as its definition arrives; a new one (not
/// `restored`) starts to grow.
pub(in crate::entity::mob) fn born(world: &mut World, wither: Entity, restored: bool) {
    world.entity_mut(wither).insert((
        Wither::default(),
        FollowRange {
            base: WITHER_FOLLOW_RANGE,
            ..FollowRange::DEFAULT
        },
    ));
    if restored {
        // One that still grows gives it up again (`record::restore`).
        world.entity_mut(wither).insert(MovementConfig {
            value: WITHER_MOVEMENT,
        });
        return;
    }
    let share = WITHER_HEALTH_SHARE[difficulty(world) as usize];
    if let Some(mut health) = world.get_mut::<Health>(wither) {
        health.max *= share;
        health.current = 1.0;
    }
    grow_on(world, wither, WITHER_GROWING_TICKS);
}

/// The wither grows for `left` ticks more.
pub(in crate::entity::mob) fn grow_on(world: &mut World, wither: Entity, left: u32) {
    let mut entity = world.entity_mut(wither);
    entity.remove::<MovementConfig>().insert(Growing { left });
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_int(ids::INV, left as i32);
    }
}

/// Whether nothing `hit` does reaches `target`: a growing wither, and what
/// never hurts one.
pub(in crate::entity::mob) fn shrugs_off(world: &World, target: Entity, hit: &Hit) -> bool {
    use ActorDamageCause as Cause;
    let Some(wither) = world.get::<Wither>(target) else {
        return false;
    };
    match hit.cause {
        Cause::Override | Cause::SelfDestruct | Cause::Void => false,
        Cause::Fall | Cause::Drowning => true,
        Cause::Projectile if wither.armoured => true,
        _ => world.get::<Growing>(target).is_some(),
    }
}

/// `attacker` took `damage` off the wither `target`.
pub(in crate::entity::mob) fn hurt_by(
    world: &mut World,
    target: Entity,
    attacker: Option<Entity>,
    damage: f32,
) {
    let fierce = matches!(difficulty(world), Difficulty::Normal | Difficulty::Hard);
    let Some((health, most)) = world.get::<Health>(target).map(|h| (h.current, h.max)) else {
        return;
    };
    let Some(mut wither) = world.get_mut::<Wither>(target) else {
        return;
    };
    wither.break_in.get_or_insert(WITHER_BREAK_DELAY);
    wither.hurts = wither.hurts.wrapping_add(1);
    if let Some(attacker) = attacker.filter(|_| damage > 0.0) {
        wither.wounded(attacker, damage);
    }
    if health <= 0.0 {
        // One that dies keeps its look (`testdata/bds-1.26.51-wither-death.json`).
        return;
    }
    if !wither.armoured && health <= most / 2.0 {
        wither.armoured = true;
        wither.falling = true;
        wither.gap = WITHER_SKULL_GAP;
        if let Some(mut metadata) = world.get_mut::<EntityMetadata>(target) {
            metadata.set_short(ids::AERIAL_ATTACK, 0);
        }
    } else if fierce {
        wither.quickens(health, most);
    }
}

/// Living withers, but not in the tick they spawned.
type LivingWithers = (Entity, Option<&'static MobNetState>);

/// System (exclusive, `EntityLogicSet`): every wither's tick.
pub fn tick_withers(
    world: &mut World,
    withers: &mut QueryState<LivingWithers, (With<Wither>, Without<Dead>)>,
    mut due: Local<Vec<Entity>>,
) {
    due.extend(
        withers
            .iter(world)
            .filter(|(_, net)| !net.is_some_and(MobNetState::in_spawn_tick))
            .map(|(wither, _)| wither),
    );
    let mut cells = CELLS_PER_TICK;
    for wither in due.drain(..) {
        if grow(world, wither) {
            continue;
        }
        crash(world, wither);
        break_out(world, wither, &mut cells);
    }
}

/// One tick of growing; `false` once the wither is grown.
fn grow(world: &mut World, wither: Entity) -> bool {
    let Some(mut growing) = world.get_mut::<Growing>(wither) else {
        return false;
    };
    growing.left = growing.left.saturating_sub(1);
    let left = growing.left;
    let mut entity = world.entity_mut(wither);
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_int(ids::INV, left as i32);
    }
    if let Some(mut health) = entity.get_mut::<Health>() {
        let step = (health.max / WITHER_GROWING_TICKS as f32).ceil();
        health.current = (health.current + step).min(health.max);
    }
    let feet = world.get::<Position>(wither).map(|feet| feet.0);
    if let Some(feet) = feet
        && WITHER_GROWTH_SOUNDS.contains(&(WITHER_GROWING_TICKS - left.min(WITHER_GROWING_TICKS)))
    {
        play_global_sound(world, wither, feet, SPAWN_SOUND);
    }
    if left == 0 {
        burst(world, wither, WITHER_BURST_UP);
        if let Some(feet) = feet {
            play_global_sound(world, wither, feet, SPAWN_SOUND);
        }
        world
            .entity_mut(wither)
            .insert(MovementConfig {
                value: WITHER_MOVEMENT,
            })
            .remove::<Growing>();
    }
    true
}

/// The explosion that ends the growing or the crash, `up` over the wither's feet.
/// It hurts and moves the wither no more than any other of its own.
fn burst(world: &mut World, wither: Entity, up: f64) {
    let Some(feet) = world.get::<Position>(wither).map(|p| p.0) else {
        return;
    };
    let still = world.get::<Velocity>(wither).map(|v| v.0);
    blow_up(world, wither, feet, feet + DVec3::Y * up);
    if let (Some(still), Some(mut velocity)) = (still, world.get_mut::<Velocity>(wither)) {
        velocity.0 = still;
    }
}

/// The burst of the wither with its feet at `feet`, from `centre`.
fn blow_up(world: &mut World, wither: Entity, feet: DVec3, centre: DVec3) {
    let blast = Blast {
        centre,
        damage_centre: centre,
        power: WITHER_BURST_POWER,
        source: Some(BlastSource {
            entity: wither,
            feet,
            in_water: in_water(world, feet),
            igniter: None,
        }),
        breaks_blocks: griefing(world),
        causes_fire: false,
        max_resistance: f32::MAX,
        damage_scaling: 1.0,
        knockback_scaling: 1.0,
        drop_chance: Blast::decayed_drops(WITHER_BURST_POWER),
        sound: EXPLODE_SOUND.into(),
    };
    explode(world, &blast);
}

/// A wither that crashes bursts once it is down, and lies there for a while. Its
/// guards come out of the burst.
fn crash(world: &mut World, wither: Entity) {
    let down = world.get::<OnGround>(wither).is_some_and(|ground| ground.0);
    let Some(mut state) = world.get_mut::<Wither>(wither) else {
        return;
    };
    state.lies = state.lies.saturating_sub(1);
    if !state.falling || !down {
        return;
    }
    state.falling = false;
    state.lies = WITHER_LIE_TICKS;
    burst(world, wither, WITHER_CRASH_BURST_UP);
    if !matches!(difficulty(world), Difficulty::Normal | Difficulty::Hard) {
        return;
    }
    let Some(feet) = world.get::<Position>(wither).map(|p| p.0) else {
        return;
    };
    for _ in 0..WITHER_GUARDS {
        if let Err(error) = spawn_mob(world, GUARD, feet, 0.0, SpawnCause::Spawned) {
            warn!(%error, "a wither's guard could not spawn");
            return;
        }
    }
}

/// The cells within `reach` of the box of a wither at `feet`: the box of its
/// definition, as BDS's has it from the tick after it came. So a hurt always breaks
/// six layers and a dash eight, whatever the height of its feet.
fn around(feet: DVec3, body: &PhysicsBody, reach: f64) -> (IVec3, IVec3) {
    let height = body.height - f64::from(WITHER_EXTRA_HEIGHT);
    let aabb = Aabb::from_feet(feet, body.width, height).inflate(DVec3::splat(reach));
    (aabb.min.floor().as_ivec3(), aabb.max.floor().as_ivec3())
}

/// Break the blocks from `low` to `high` that `may` go; whether any did.
fn break_all(
    world: &mut World,
    (low, high): (IVec3, IVec3),
    may: impl Fn(&World, IVec3) -> bool,
) -> bool {
    let mut broke = false;
    for y in low.y..=high.y {
        for x in low.x..=high.x {
            for z in low.z..=high.z {
                let pos = IVec3::new(x, y, z);
                if may(world, pos) {
                    destroy_block(world, pos);
                    broke = true;
                }
            }
        }
    }
    broke
}

/// The wither is about to dash `way`, one tick's part of it: it breaks what is
/// around it, unless `mobGriefing` is off, and hurts who is in its way.
pub(in crate::entity::mob) fn dash(world: &mut World, wither: Entity, way: DVec3) {
    let (Some(feet), Some(body)) = (
        world.get::<Position>(wither).map(|p| p.0),
        world.get::<PhysicsBody>(wither).copied(),
    ) else {
        return;
    };
    if griefing(world) {
        break_all(
            world,
            around(feet, &body, WITHER_DASH_BREAK_REACH),
            dashes_through,
        );
    }
    let aabb = Aabb::from_feet(feet, body.width, body.height);
    let to = way * WITHER_DASH_SPEED;
    let swept = Aabb::new(aabb.min.min(aabb.min + to), aabb.max.max(aabb.max + to));
    for near in actors_in(world, wither, swept) {
        if !near.mortal {
            continue;
        }
        let hit = Hit {
            damage: WITHER_DASH_DAMAGE,
            cause: ActorDamageCause::EntityAttack,
            attacker: Some(wither),
            by_player: false,
            knockback_from: Some(feet),
            knockback_power: KnockbackPower::DEFAULT,
        };
        if near.player {
            hurt_player(world, near.actor, &hit);
        } else {
            hurt_mob(world, near.actor, hit);
        }
    }
}

/// Break the blocks around a wither whose delay ran out.
fn break_out(world: &mut World, wither: Entity, cells: &mut usize) {
    let (Some(feet), Some(body)) = (
        world.get::<Position>(wither).map(|p| p.0),
        world.get::<PhysicsBody>(wither).copied(),
    ) else {
        return;
    };
    let (low, high) = around(feet, &body, WITHER_BREAK_REACH);
    let size = high - low + IVec3::ONE;
    let around = (size.x * size.y * size.z).max(1) as usize;
    let Some(mut state) = world.get_mut::<Wither>(wither) else {
        return;
    };
    let wait = state.break_in;
    match wait {
        None => return,
        Some(left) if left > 1 => {
            state.break_in = Some(left - 1);
            return;
        }
        // Its turn comes in a later tick.
        Some(_) if *cells < around => return,
        Some(_) => state.break_in = None,
    }
    *cells -= around;
    if !griefing(world) {
        return;
    }
    let broke = break_all(world, (low, high), breaks);
    if broke && let Some(centre) = body_centre(world, wither) {
        play_level_sound(world, Some(wither), centre, BREAK_SOUND, -1);
    }
}

/// Blocks a wither leaves standing although their hardness does not say so.
const SPARED: [BlockId; 5] = [
    BlockId::REINFORCED_DEEPSLATE,
    BlockId::STRUCTURE_VOID,
    BlockId::ALLOW,
    BlockId::DENY,
    BlockId::BORDER_BLOCK,
];

/// Whether a hurt wither breaks the block at `pos`: any but air, blocks nobody
/// can break and the [`SPARED`] ones. Liquids go as well, and so does the jigsaw
/// block.
fn breaks(world: &World, pos: IVec3) -> bool {
    let registry = world.registry();
    world
        .block_at(pos)
        .filter(|&state| state != *crate::world::chunk::blocks::AIR)
        .is_some_and(|state| {
            registry.liquid_state(state).is_some()
                || registry.get_by_runtime_id(state).is_some_and(|block| {
                    let id = block.block_id();
                    id == BlockId::JIGSAW || (block.hardness >= 0.0 && !SPARED.contains(&id))
                })
        })
}

/// Whether a dash breaks the block at `pos`: what a hurt wither does, but for obsidian,
/// which stops it although its own blue skulls break it. Crying obsidian does not.
fn dashes_through(world: &World, pos: IVec3) -> bool {
    let block = world
        .block_at(pos)
        .and_then(|state| world.registry().block_id(state));
    block != Some(BlockId::OBSIDIAN) && breaks(world, pos)
}

pub(in crate::entity::mob) mod record {
    //! What a wither adds to its saved record (`mob::persistence`): `Invul`
    //! (Int), the ticks it still grows, and `AirAttack` (Byte), 0 once it is
    //! armoured. A dying one saves `Dead` (Byte) and `DeathTime` (Short), its ticks, as
    //! BDS does for the dragon, and dies on where it is loaded. The other names and types are those the public description of Bedrock's
    //! level format gives; no wither record of BDS is committed to compare
    //! with. Its maximum health is in the shared `Attributes`.
    //!
    //! Of ours, as how BDS saves them is not known: `UnastarFalls` (Byte) while it
    //! crashes, `UnastarLies` (Int), the ticks it still lies there, and
    //! `UnastarSkullGap` (Int), the ticks between its skulls. Without the last, one
    //! past half its health is as quick as its health allows.

    use std::collections::HashMap;

    use bevy_ecs::prelude::*;
    use zuri_nbt::{NBTTag, tag};

    use super::{
        Difficulty, EntityMetadata, FADING_TICKS, Fading, Growing, Health, WITHER_GROWING_TICKS,
        WITHER_LIE_TICKS, WITHER_SKULL_GAP, Wither, difficulty, fade_on, grow_on, ids,
    };
    use crate::entity::mob::persistence::ActorDecodeError;

    const GROWS: &str = "Invul";
    const FLIES: &str = "AirAttack";
    const DEAD: &str = "Dead";
    const DEATH_TIME: &str = "DeathTime";
    const FALLS: &str = "UnastarFalls";
    const LIES: &str = "UnastarLies";
    const GAP: &str = "UnastarSkullGap";

    pub fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
        let Some(wither) = world.get::<Wither>(mob) else {
            return Vec::new();
        };
        let left = world.get::<Growing>(mob).map_or(0, |growing| growing.left);
        let mut tags = vec![
            (GROWS, NBTTag::Int((left as i32).into())),
            (FLIES, NBTTag::Byte(u8::from(!wither.armoured).into())),
            (GAP, NBTTag::Int((wither.gap as i32).into())),
        ];
        if wither.falling {
            tags.push((FALLS, NBTTag::Byte(tag::Byte(1))));
        }
        if wither.lies > 0 {
            tags.push((LIES, NBTTag::Int((wither.lies as i32).into())));
        }
        if let Some(fading) = world.get::<Fading>(mob) {
            let ticks = i16::try_from(fading.ticks).unwrap_or(i16::MAX);
            tags.push((DEAD, NBTTag::Byte(tag::Byte(1))));
            tags.push((DEATH_TIME, NBTTag::Short(tag::Short(ticks))));
        }
        tags
    }

    fn ticks(
        fields: &HashMap<String, NBTTag>,
        name: &'static str,
    ) -> Result<Option<u32>, ActorDecodeError> {
        match fields.get(name) {
            None => Ok(None),
            Some(NBTTag::Int(ticks)) => Ok(Some(u32::try_from(ticks.0).unwrap_or(0))),
            Some(_) => Err(ActorDecodeError::WrongType {
                name,
                kind: "an Int",
            }),
        }
    }

    fn flag(
        fields: &HashMap<String, NBTTag>,
        name: &'static str,
    ) -> Result<Option<bool>, ActorDecodeError> {
        match fields.get(name) {
            None => Ok(None),
            Some(NBTTag::Byte(set)) => Ok(Some(set.0 != 0)),
            Some(_) => Err(ActorDecodeError::WrongType {
                name,
                kind: "a Byte",
            }),
        }
    }

    pub fn restore(
        world: &mut World,
        mob: Entity,
        fields: &HashMap<String, NBTTag>,
    ) -> Result<(), ActorDecodeError> {
        if world.get::<Wither>(mob).is_none() {
            return Ok(());
        }
        let left = ticks(fields, GROWS)?.unwrap_or(0);
        let flies = flag(fields, FLIES)?.unwrap_or(true);
        let dead = flag(fields, DEAD)?.unwrap_or(false);
        let falls = flag(fields, FALLS)?.unwrap_or(false);
        let lies = ticks(fields, LIES)?.unwrap_or(0);
        let gap = ticks(fields, GAP)?;
        let faded = match fields.get(DEATH_TIME) {
            None => 0,
            Some(NBTTag::Short(ticks)) => u32::try_from(ticks.0).unwrap_or(0),
            Some(_) => {
                return Err(ActorDecodeError::WrongType {
                    name: DEATH_TIME,
                    kind: "a Short",
                });
            }
        };
        if dead {
            fade_on(world, mob, faded.min(FADING_TICKS - 1), None, false);
        } else if left > 0 {
            grow_on(world, mob, left.min(WITHER_GROWING_TICKS));
        }
        if !flies {
            let health = world.get::<Health>(mob).map(|h| (h.current, h.max));
            let fierce = matches!(difficulty(world), Difficulty::Normal | Difficulty::Hard);
            if let Some(mut wither) = world.get_mut::<Wither>(mob) {
                wither.armoured = true;
                if let Some((health, most)) = health.filter(|_| fierce) {
                    wither.quickens(health, most);
                    wither.quickens(health, most);
                }
            }
            if let Some(mut metadata) = world.get_mut::<EntityMetadata>(mob) {
                metadata.set_short(ids::AERIAL_ATTACK, 0);
            }
        }
        if let Some(mut wither) = world.get_mut::<Wither>(mob) {
            wither.falling = falls;
            wither.lies = lies.min(WITHER_LIE_TICKS);
            if let Some(gap) = gap {
                wither.gap = gap.clamp(WITHER_SKULL_GAP / 4, WITHER_SKULL_GAP);
            }
        }
        Ok(())
    }
}
