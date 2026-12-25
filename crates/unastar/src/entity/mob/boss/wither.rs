//! What the wither does besides thinking (its goals are `mob::ai::wither`).
//!
//! - **Growing.** A new wither stands still for
//!   [`WITHER_GROWING_TICKS`], beyond harm, while its health rises from 1 to
//!   its maximum, the share of its definition's that the difficulty leaves it.
//!   Then it bursts. BDS 1.26.51's summon (`operator/summons/wither.bin`)
//!   shows the state it starts in: `INV` and `SPAWNING_FRAMES` 200, health 1
//!   of 300 on easy, movement 0.
//! - **Breaking out.** [`WITHER_BREAK_DELAY`] after something hurt it, the
//!   blocks its box and one block around it touch break and drop, unless
//!   `mobGriefing` is off. Unbreakable blocks and liquids stay. All withers
//!   together look at [`CELLS_PER_TICK`] cells a tick; the others wait.
//! - **Armoured.** From half its health on, projectiles no longer hurt it and
//!   it flies no higher than its target. On normal and hard, wither skeletons
//!   come.
//! - **Damage.** It remembers who hurt it how much
//!   (`behavior.wither_target_highest_damage`).
//! - **Dying.** Its death takes [`FADING_TICKS`] ([`Fading`]): it stands, counts down in
//!   its actor data, flickers between its two looks ([`flickers`]) and is heard three
//!   times. Then it bursts once more and leaves its star, and its experience a tick
//!   later. Recorded from BDS 1.26.51 (`testdata/bds-1.26.51-wither-death.json`) for
//!   withers killed right after they were summoned.
//!
//! The start of the growing and the death are measured; the rest is provisional
//! (`mob::constants`).

use std::f64::consts::TAU;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use rand::Rng;
use tracing::warn;
use unastar_data::actor_components::body::ActorDamageCause;

use crate::ecs::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{Health, PhysicsBody, Position, Velocity};
use crate::entity::definition::components::MovementConfig;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::attributes::FollowRange;
use crate::entity::mob::combat::Hit;
use crate::entity::mob::combat::death::end_fading;
use crate::entity::mob::constants::{
    MOB_EYE_HEIGHT_RATIO, WITHER_BREAK_DELAY, WITHER_BURST_POWER, WITHER_FOLLOW_RANGE,
    WITHER_GROWING_TICKS, WITHER_GROWTH_STEP, WITHER_GUARD_DISTANCE, WITHER_GUARDS,
    WITHER_HEALTH_SHARE, WITHER_REGAIN_TICKS,
};
use crate::entity::mob::net::network::MobNetState;
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::mob::state::Dead;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::collides_with_blocks;
use crate::registry::block::BlockId;
use crate::registry::collision::Aabb;
use crate::server::game::blocks::destroy_block;
use crate::server::game::explosion::{Blast, BlastSource, explode, in_water};
use crate::world::rules::{Difficulty, GameRules};

/// Most attackers a wither remembers; the one that did least is forgotten.
const MAX_ATTACKERS: usize = 32;
/// Cells all withers together look at for blocks to break in a tick. A safety
/// cap of ours: one wither looks at 36.
const CELLS_PER_TICK: usize = 256;

const GUARD: &str = "minecraft:wither_skeleton";
const BREAK_SOUND: &str = "break.block";
const SPAWN_SOUND: &str = "spawn";
const EXPLODE_SOUND: &str = "explode";

/// The wither's own state.
#[derive(Component, Debug, Clone, PartialEq, Default)]
pub struct Wither {
    /// Ticks until it breaks the blocks around it, once it was hurt.
    break_in: Option<u32>,
    /// It fell to half its health.
    pub armoured: bool,
    /// Who hurt it, and how much.
    wounds: Vec<(Entity, f32)>,
}

impl Wither {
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
    /// Its movement once it is done.
    movement: f32,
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
    let movement = entity
        .take::<MovementConfig>()
        .map_or(0.0, |movement| movement.value);
    entity.insert(Growing { left, movement });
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
    let Some(mut wither) = world.get_mut::<Wither>(target) else {
        return;
    };
    wither.break_in.get_or_insert(WITHER_BREAK_DELAY);
    if let Some(attacker) = attacker.filter(|_| damage > 0.0) {
        wither.wounded(attacker, damage);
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
        put_on_armour(world, wither);
        break_out(world, wither, &mut cells);
        let now = world.resource::<TickCounter>().current;
        if now.is_multiple_of(WITHER_REGAIN_TICKS)
            && let Some(mut health) = world.get_mut::<Health>(wither)
            && health.current < health.max
        {
            health.current = (health.current + 1.0).min(health.max);
        }
    }
}

/// One tick of growing; `false` once the wither is grown.
fn grow(world: &mut World, wither: Entity) -> bool {
    let Some(mut growing) = world.get_mut::<Growing>(wither) else {
        return false;
    };
    growing.left = growing.left.saturating_sub(1);
    let Growing { left, movement } = *growing;
    let mut entity = world.entity_mut(wither);
    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
        metadata.set_int(ids::INV, left as i32);
    }
    if left.is_multiple_of(WITHER_GROWTH_STEP)
        && let Some(mut health) = entity.get_mut::<Health>()
    {
        let grown = 1.0 - left as f32 / WITHER_GROWING_TICKS as f32;
        health.current = health.current.max(1.0 + (health.max - 1.0) * grown);
    }
    if left == 0 {
        burst(world, wither);
        world
            .entity_mut(wither)
            .insert(MovementConfig { value: movement })
            .remove::<Growing>();
    }
    true
}

/// The explosion that ends the growing. It still counts as growing, so its
/// own burst does not hurt it.
fn burst(world: &mut World, wither: Entity) {
    let (Some(feet), Some(body)) = (
        world.get::<Position>(wither).map(|p| p.0),
        world.get::<PhysicsBody>(wither),
    ) else {
        return;
    };
    let eye = feet + DVec3::Y * body.height * MOB_EYE_HEIGHT_RATIO;
    let still = world.get::<Velocity>(wither).map(|v| v.0);
    blow_up(world, wither, feet, eye);
    // Nor does it push the wither away.
    if let (Some(still), Some(mut velocity)) = (still, world.get_mut::<Velocity>(wither)) {
        velocity.0 = still;
    }
    play_level_sound(world, Some(wither), eye, SPAWN_SOUND, -1);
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

/// The wither fell to half its health: armour, and its guards.
fn put_on_armour(world: &mut World, wither: Entity) {
    let half = world
        .get::<Health>(wither)
        .is_some_and(|health| health.current <= health.max / 2.0);
    let Some(mut state) = world.get_mut::<Wither>(wither).filter(|_| half) else {
        return;
    };
    if state.armoured {
        return;
    }
    state.armoured = true;
    if let Some(mut metadata) = world.get_mut::<EntityMetadata>(wither) {
        metadata.set_short(ids::AERIAL_ATTACK, 0);
    }
    if matches!(difficulty(world), Difficulty::Normal | Difficulty::Hard) {
        call_guards(world, wither);
    }
}

/// Wither skeletons in a circle around the wither, at its height, where they
/// fit.
fn call_guards(world: &mut World, wither: Entity) {
    let Some(feet) = world.get::<Position>(wither).map(|p| p.0) else {
        return;
    };
    let (count, turn) = {
        let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
        let (least, most) = WITHER_GUARDS;
        (rng.gen_range(least..=most), rng.gen_range(0.0..TAU))
    };
    for index in 0..count {
        let angle = turn + TAU * f64::from(index) / f64::from(count);
        let aside = DVec3::new(angle.cos(), 0.0, angle.sin()) * WITHER_GUARD_DISTANCE;
        let guard = match spawn_mob(world, GUARD, feet + aside, 0.0, SpawnCause::Spawned) {
            Ok(guard) => guard,
            Err(error) => {
                warn!(%error, "a wither's guard could not spawn");
                return;
            }
        };
        let stuck = world.get::<PhysicsBody>(guard).is_some_and(|body| {
            let aabb = Aabb::from_feet(feet + aside, body.width, body.height);
            collides_with_blocks(world, aabb)
        });
        if stuck {
            world.entity_mut(guard).insert(Position(feet));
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
    let aside = (body.width / 2.0 + 1.0).floor() as i32;
    let up = body.height.floor() as i32;
    let around = ((2 * aside + 1) * (2 * aside + 1) * (up + 1)).max(1) as usize;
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
    let at = feet.floor().as_ivec3();
    let mut broke = false;
    for y in 0..=up {
        for x in -aside..=aside {
            for z in -aside..=aside {
                let pos = at + IVec3::new(x, y, z);
                if breaks(world, pos) {
                    destroy_block(world, pos);
                    broke = true;
                }
            }
        }
    }
    if broke && let Some(centre) = body_centre(world, wither) {
        play_level_sound(world, Some(wither), centre, BREAK_SOUND, -1);
    }
}

/// Blocks a wither leaves standing although a player can break them. That BDS's
/// does so with the three of the Education Edition, which keep players from
/// building, is not measured.
const SPARED: [BlockId; 4] = [
    BlockId::REINFORCED_DEEPSLATE,
    BlockId::ALLOW,
    BlockId::DENY,
    BlockId::BORDER_BLOCK,
];

/// Whether a wither breaks the block at `pos`: any but air, liquids, blocks
/// nobody can break and the [`SPARED`] ones.
fn breaks(world: &World, pos: IVec3) -> bool {
    let registry = world.registry();
    world
        .block_at(pos)
        .filter(|&state| {
            state != *crate::world::chunk::blocks::AIR && registry.liquid_state(state).is_none()
        })
        .and_then(|state| registry.get_by_runtime_id(state))
        .is_some_and(|block| block.hardness >= 0.0 && !SPARED.contains(&block.block_id()))
}

pub(in crate::entity::mob) mod record {
    //! What a wither adds to its saved record (`mob::persistence`): `Invul`
    //! (Int), the ticks it still grows, and `AirAttack` (Byte), 0 once it is
    //! armoured. A dying one saves `Dead` (Byte) and `DeathTime` (Short), its ticks, as
    //! BDS does for the dragon, and dies on where it is loaded. The other names and types are those the public description of Bedrock's
    //! level format gives; no wither record of BDS is committed to compare
    //! with. Its maximum health is in the shared `Attributes`.

    use std::collections::HashMap;

    use bevy_ecs::prelude::*;
    use zuri_nbt::{NBTTag, tag};

    use super::{
        EntityMetadata, FADING_TICKS, Fading, Growing, WITHER_GROWING_TICKS, Wither, fade_on,
        grow_on, ids,
    };
    use crate::entity::mob::persistence::ActorDecodeError;

    const GROWS: &str = "Invul";
    const FLIES: &str = "AirAttack";
    const DEAD: &str = "Dead";
    const DEATH_TIME: &str = "DeathTime";

    pub fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
        let Some(wither) = world.get::<Wither>(mob) else {
            return Vec::new();
        };
        let left = world.get::<Growing>(mob).map_or(0, |growing| growing.left);
        let mut tags = vec![
            (GROWS, NBTTag::Int((left as i32).into())),
            (FLIES, NBTTag::Byte(u8::from(!wither.armoured).into())),
        ];
        if let Some(fading) = world.get::<Fading>(mob) {
            let ticks = i16::try_from(fading.ticks).unwrap_or(i16::MAX);
            tags.push((DEAD, NBTTag::Byte(tag::Byte(1))));
            tags.push((DEATH_TIME, NBTTag::Short(tag::Short(ticks))));
        }
        tags
    }

    pub fn restore(
        world: &mut World,
        mob: Entity,
        fields: &HashMap<String, NBTTag>,
    ) -> Result<(), ActorDecodeError> {
        if world.get::<Wither>(mob).is_none() {
            return Ok(());
        }
        let left = match fields.get(GROWS) {
            None => 0,
            Some(NBTTag::Int(left)) => u32::try_from(left.0).unwrap_or(0),
            Some(_) => {
                return Err(ActorDecodeError::WrongType {
                    name: GROWS,
                    kind: "an Int",
                });
            }
        };
        let flies = match fields.get(FLIES) {
            None => true,
            Some(NBTTag::Byte(flies)) => flies.0 != 0,
            Some(_) => {
                return Err(ActorDecodeError::WrongType {
                    name: FLIES,
                    kind: "a Byte",
                });
            }
        };
        let dead = match fields.get(DEAD) {
            None => false,
            Some(NBTTag::Byte(dead)) => dead.0 != 0,
            Some(_) => {
                return Err(ActorDecodeError::WrongType {
                    name: DEAD,
                    kind: "a Byte",
                });
            }
        };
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
            if let Some(mut wither) = world.get_mut::<Wither>(mob) {
                wither.armoured = true;
            }
            if let Some(mut metadata) = world.get_mut::<EntityMetadata>(mob) {
                metadata.set_short(ids::AERIAL_ATTACK, 0);
            }
        }
        Ok(())
    }
}
