//! Tridents players throw: Impaling, Loyalty, Channeling and Riptide.
//!
//! Flight, sticking and pick-up are every projectile's; damage (8), speed and
//! sounds are the packs' (`minecraft:thrown_trident`). What is added here follows
//! public reference (Minecraft Wiki "Trident" and its enchantments, Java Edition's
//! numbers) and is not measured:
//!
//! - a trident hurts one actor and falls ([`Spent`]);
//! - **Loyalty**: once it is spent or stuck it flies back through anything, faster
//!   by level, into the inventory of who threw it. Whoever is dead or gone gets it
//!   nowhere: it drops where it is;
//! - **Channeling**: under a thunderstorm and the open sky lightning strikes what it
//!   hit, an actor or a lightning rod;
//! - **Riptide**: it is not thrown but takes its holder along, only in water or
//!   rain ([`super::riptide`] has the push); the first one in its way is hurt.
//!
//! The trident itself is in [`ProjectileItem`], as an arrow is, so it comes back
//! once: a creative player's has none, and vanishes when it returns.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::actor_identifiers::ActorType;
use unastar_rules::ids::Enchantment;

use super::config::ProjectileRules;
use super::flight::Target;
use super::launch::heading;
use super::{LaunchSpec, ProjectileFlight, ProjectileItem, Stuck, launch_with, pickup};
use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{
    GameMode, Health, MainInventory, OnGround, PhysicsBody, Player, Position, Rotation, Velocity,
};
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::Hit;
use crate::entity::mob::combat::enchant::{WeaponHit, deal, typed_bonus};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::state::Dead;
use crate::entity::player_life::actor_data::{Keys, send_changes};
use crate::entity::player_life::authority::PlayerMotion;
use crate::entity::systems::BlockSource;
use crate::item::ItemStack;
use crate::item::enchant::durability_damage;
use crate::registry::collision::Aabb;
use crate::server::game::client_packets::permissions::may_hurt;
use crate::server::game::durability::{max_durability, wear};
use crate::server::game::item_use::{ItemUsing, give_or_drop, set_slot};
use crate::server::game::player_box;
use crate::world::weather::{lightning, sky};

pub const TRIDENT: &str = "minecraft:trident";
/// Ticks it must be drawn.
const DRAW_TICKS: u64 = 10;
/// Ticks it sticks before Loyalty calls it back.
const STUCK_TICKS: u64 = 4;
/// What a return adds to its speed per level, blocks a tick, and what it keeps.
const RETURN_PULL: f64 = 0.05;
const RETURN_INERTIA: f64 = 0.95;
/// The share of the height still to go that it rises by at once, per level.
const RETURN_LIFT: f64 = 0.015;
/// Ticks a riptide spin lasts, and its damage.
const SPIN_TICKS: u64 = 20;
const SPIN_DAMAGE: f32 = 8.0;
/// Ticks after the last wet one in which a spin may still start: the client's
/// input and its release do not come in the same tick.
const READY_TICKS: u64 = 5;
/// The longest step of a spin that counts as its way.
const MAX_SPIN_STEP: f64 = 8.0;

/// The trident as it was thrown, wear included.
#[derive(Component, Debug, Clone)]
pub struct Thrown(ItemStack);

/// It hurt somebody, and hurts nobody any more.
#[derive(Component, Debug, Clone, Copy)]
pub struct Spent;

/// It is on its way back.
#[derive(Component, Debug, Clone, Copy)]
pub struct Returning;

/// The player drew a riptide trident long enough in water or rain, until this tick:
/// its copy has the push ([`super::riptide::Riptide`]).
#[derive(Component, Debug, Clone, Copy)]
#[component(storage = "SparseSet")]
pub struct RiptideReady {
    until: u64,
    level: u8,
}

/// The player spins until this tick.
#[derive(Component, Debug, Clone, Copy)]
#[component(storage = "SparseSet")]
pub struct Spinning {
    until: u64,
    from: DVec3,
}

/// What a save keeps of `trident`: the item as it was thrown, and whether it hurts
/// nobody any more. None of one no player threw.
pub(crate) fn saved(world: &World, trident: Entity) -> Option<(&ItemStack, bool)> {
    let thrown = world.get::<Thrown>(trident)?;
    let spent = world.get::<Spent>(trident).is_some() || world.get::<Returning>(trident).is_some();
    Some((&thrown.0, spent))
}

/// Give a loaded `trident` back what [`saved`] said.
pub(crate) fn restore(world: &mut World, trident: Entity, item: ItemStack, spent: bool) {
    let mut trident = world.entity_mut(trident);
    trident.insert(Thrown(item));
    if spent {
        trident.insert(Spent);
    }
}

fn now(world: &World) -> u64 {
    world.resource::<TickCounter>().current
}

fn wet(world: &World, player: Entity) -> bool {
    let facts = MobFacts {
        world,
        entity: player,
        other: None,
    };
    facts.wet(player).unwrap_or(false)
}

fn riptide(trident: &ItemStack) -> u8 {
    trident.enchantment_level(Enchantment::Riptide)
}

/// Whether `player` can draw `trident`: not one that the throw would break, and
/// with Riptide only where that works.
pub fn may_draw(world: &World, player: Entity, trident: &ItemStack) -> bool {
    let sound = trident
        .item()
        .is_some_and(|item| durability_damage(trident) < max_durability(item));
    sound && (riptide(trident) == 0 || wet(world, player))
}

/// `player` has drawn `trident` for `ticks`: from the next tick's inputs on, the
/// first one after [`DRAW_TICKS`], a Riptide may start.
pub fn drawing(world: &mut World, player: Entity, trident: &ItemStack, ticks: u64) {
    if riptide(trident) > 0 && ticks + 1 >= DRAW_TICKS && may_draw(world, player, trident) {
        arm(world, player, riptide(trident), 1);
    } else {
        disarm(world, player);
    }
}

fn arm(world: &mut World, player: Entity, level: u8, ticks: u64) {
    let until = now(world) + ticks;
    if let Some(mut motion) = world.get_mut::<PlayerMotion>(player) {
        motion.riptide.arm(level);
        world
            .entity_mut(player)
            .insert(RiptideReady { until, level });
    }
}

/// `player` draws nothing any more.
pub fn disarm(world: &mut World, player: Entity) {
    if let Some(mut motion) = world.get_mut::<PlayerMotion>(player) {
        motion.riptide.disarm();
    }
}

/// The trident `player` draws may have been moved or swapped since its copy was armed for
/// it: without one of that level in its slot the next input starts no spin, or the push
/// would be free, or paid for with a lesser trident. After a release there is nothing to
/// look for: it is paid for.
pub(crate) fn disarm_without_trident(world: &mut World, player: Entity) {
    let (Some(ready), Some(using)) = (
        world.get::<RiptideReady>(player).copied(),
        world.get::<ItemUsing>(player).copied(),
    ) else {
        return;
    };
    let drawn = world
        .get::<MainInventory>(player)
        .and_then(|main| main.0.item(usize::from(using.slot)))
        .filter(|stack| stack.item_id() == TRIDENT)
        .map(riptide);
    if drawn != Some(ready.level) {
        disarm(world, player);
    }
}

/// [`disarm_without_trident`] for everybody who draws one.
pub(crate) fn disarm_all_without_trident(world: &mut World) {
    let mut ready = world.query_filtered::<Entity, With<RiptideReady>>();
    let ready: Vec<Entity> = ready.iter(world).collect();
    for player in ready {
        disarm_without_trident(world, player);
    }
}

fn take_launched(world: &mut World, player: Entity) -> bool {
    world
        .get_mut::<PlayerMotion>(player)
        .is_some_and(|mut motion| motion.riptide.take_launched())
}

/// `player` lets go of `trident`, in hotbar `slot`, after `ticks`, or an input of it
/// has started the spin; the sound of it, if it did something.
pub fn release(
    world: &mut World,
    player: Entity,
    slot: u8,
    trident: &ItemStack,
    ticks: u64,
) -> Option<&'static str> {
    let spins = take_launched(world, player);
    let level = riptide(trident);
    if spins {
        // The push is given: it is paid for, whatever has changed since.
        if level == 0 {
            return None;
        }
    } else if ticks < DRAW_TICKS || !may_draw(world, player, trident) {
        return None;
    } else if level > 0 {
        // The input that starts the spin is still to come.
        arm(world, player, level, READY_TICKS);
    }
    match level {
        0 => throw(world, player, slot, trident).then_some("item.trident.throw"),
        level => {
            let from = world.get::<Position>(player)?.0;
            let until = now(world) + SPIN_TICKS;
            world.entity_mut(player).insert(Spinning { until, from });
            send_changes(world, player, Keys::All);
            let creative = world.get::<GameMode>(player) == Some(&GameMode::Creative);
            let worn = (!creative)
                .then(|| {
                    wear(
                        trident,
                        1,
                        &mut world.get_resource_or_init::<EntityRandom>().0,
                    )
                })
                .flatten();
            if let Some(worn) = worn {
                set_slot(world, player, slot, worn);
            }
            Some(match level {
                1 => "item.trident.riptide_1",
                2 => "item.trident.riptide_2",
                _ => "item.trident.riptide_3",
            })
        }
    }
}

fn throw(world: &mut World, player: Entity, slot: u8, trident: &ItemStack) -> bool {
    let creative = world.get::<GameMode>(player) == Some(&GameMode::Creative);
    let one = trident.clone().with_count(1).with_net_id(0);
    let worn = if creative {
        None
    } else {
        wear(&one, 1, &mut world.get_resource_or_init::<EntityRandom>().0)
    };
    let thrown = worn.unwrap_or(one);
    let spec = LaunchSpec {
        inaccuracy: 1.0,
        item: (!creative).then(|| thrown.clone()),
        throw_sound: false,
        ..LaunchSpec::default()
    };
    let projectile = match launch_with(world, player, ActorType::ThrownTrident, None, spec) {
        Ok(projectile) => projectile,
        Err(error) => {
            tracing::warn!(%error, "Throwing a trident failed");
            return false;
        }
    };
    world.entity_mut(projectile).insert(Thrown(thrown));
    if !creative {
        set_slot(world, player, slot, trident.grow(-1));
    }
    true
}

/// What the trident's enchantments add to its hit on `target`.
pub(super) fn bonus(world: &World, projectile: Entity, target: Entity) -> f32 {
    world
        .get::<Thrown>(projectile)
        .map_or(0.0, |thrown| typed_bonus(world, &thrown.0, target))
}

/// `projectile` hit `target` at `at`, coming from `origin`.
pub(super) fn landed(
    world: &mut World,
    projectile: Entity,
    rules: &ProjectileRules,
    (origin, at): (DVec3, DVec3),
    target: Target,
) {
    if rules.stop_on_hurt && matches!(target, Target::Actor(_)) {
        world.entity_mut(projectile).insert(Spent);
    }
    let channels = world
        .get::<Thrown>(projectile)
        .is_some_and(|thrown| thrown.0.enchantment_level(Enchantment::Channeling) > 0);
    if !channels {
        return;
    }
    let owner = world
        .get::<ProjectileFlight>(projectile)
        .and_then(|flight| flight.owner)
        .filter(|owner| world.get_entity(*owner).is_ok());
    if let (Target::Actor(actor), Some(owner)) = (target, owner)
        && !may_hurt(world, owner, actor)
    {
        return;
    }
    let struck = match target {
        Target::Actor(actor) => world.get::<Position>(actor).map(|position| {
            let eyes = if world.get::<Player>(actor).is_some() {
                crate::entity::PLAYER_EYE_HEIGHT
            } else {
                0.0
            };
            position.0 - DVec3::Y * eyes
        }),
        Target::Block => {
            let block = (at + (at - origin).normalize_or_zero() * 1.0e-3)
                .floor()
                .as_ivec3();
            let is_rod = world
                .block_at(block)
                .and_then(|state| world.registry().get_by_runtime_id(state))
                .is_some_and(|block| block.string_id.ends_with("lightning_rod"));
            is_rod.then(|| block.as_dvec3() + DVec3::new(0.5, 1.0, 0.5))
        }
    };
    let Some(struck) = struck else {
        return;
    };
    let cell = struck.floor().as_ivec3();
    if sky::storm_over(world, cell) && sky::open_to_sky(world, cell) {
        let doer = super::doer(world, projectile);
        lightning::summon_for(world, struck, owner, doer);
        play_level_sound(world, None, struck, "item.trident.thunder", -1);
    }
}

/// Right after `player`'s inputs and before anything else it asks for: a spin that an
/// input started lets go of the trident and wears it, if its release did not come first.
/// Later in the tick the player may have moved the trident or use something else.
pub fn pay_for_spin(world: &mut World, player: Entity) {
    let launched = world.get::<RiptideReady>(player).is_some()
        && world
            .get::<PlayerMotion>(player)
            .is_some_and(|motion| motion.riptide.has_launched());
    if launched {
        crate::server::game::item_use::ranged::let_go_of_trident(world, player);
        take_launched(world, player);
    }
}

/// System (exclusive, after the projectiles flew): tridents with Loyalty come back,
/// and spins go on and end.
pub fn tick_tridents(world: &mut World) {
    let mut thrown = world.query::<(Entity, &Thrown, &ProjectileFlight)>();
    let thrown: Vec<(Entity, u8, Entity)> = thrown
        .iter(world)
        .filter_map(|(trident, thrown, flight)| {
            let level = thrown.0.enchantment_level(Enchantment::Loyalty);
            (level > 0).then_some((trident, level, flight.owner?))
        })
        .collect();
    for (trident, level, owner) in thrown {
        come_back(world, trident, level, owner);
    }
    let mut spinning = world.query::<(Entity, &Spinning)>();
    let spinning: Vec<(Entity, Spinning)> = spinning
        .iter(world)
        .map(|(player, spin)| (player, *spin))
        .collect();
    for (player, spin) in spinning {
        spin_on(world, player, spin);
    }
    let now = now(world);
    let mut ready = world.query::<(Entity, &RiptideReady)>();
    let ready: Vec<(Entity, u64)> = ready
        .iter(world)
        .map(|(player, ready)| (player, ready.until))
        .collect();
    for (player, until) in ready {
        if now > until {
            disarm(world, player);
            world.entity_mut(player).remove::<RiptideReady>();
        }
    }
}

/// `trident` can go no farther than `at`: with Loyalty it is on its way back from
/// there. Whether it is.
pub(super) fn turn_back(world: &mut World, trident: Entity, at: DVec3) -> bool {
    let loyal = world
        .get::<Thrown>(trident)
        .is_some_and(|thrown| thrown.0.enchantment_level(Enchantment::Loyalty) > 0);
    let owned = world
        .get::<ProjectileFlight>(trident)
        .is_some_and(|flight| flight.owner.is_some());
    if loyal && owned {
        let there = (Position(at), Velocity(DVec3::ZERO), Spent);
        world.entity_mut(trident).insert(there);
    }
    loyal && owned
}

fn come_back(world: &mut World, trident: Entity, level: u8, owner: Entity) {
    let calls = world.get::<Returning>(trident).is_some()
        || world.get::<Spent>(trident).is_some()
        || world
            .get::<Stuck>(trident)
            .is_some_and(|stuck| now(world) >= stuck.since + STUCK_TICKS);
    let Some(at) = world
        .get::<Position>(trident)
        .map(|position| position.0)
        .filter(|_| calls)
    else {
        return;
    };
    let waits = world.get::<GameMode>(owner) != Some(&GameMode::Spectator)
        && world
            .get::<Health>(owner)
            .is_some_and(|health| !health.is_dead());
    let eyes = world.get::<Position>(owner).map(|eyes| eyes.0);
    let Some(eyes) = eyes.filter(|eyes| waits && eyes.is_finite()) else {
        let item = world.entity_mut(trident).take::<ProjectileItem>();
        world.despawn(trident);
        if let Some(ProjectileItem(item)) = item {
            crate::entity::spawn_item_drop(world, at, item.into_slot(), None);
        }
        return;
    };
    if world.get::<Returning>(trident).is_none() {
        let mut entity = world.entity_mut(trident);
        entity
            .insert((Returning, OnGround(false)))
            .remove::<Stuck>();
        crate::entity::mob::ai::set_flag(&mut entity, actor_flags::RETURNTRIDENT, true);
        play_level_sound(world, Some(trident), at, "item.trident.return", -1);
    }
    let reach = player_box(eyes).inflate(DVec3::new(1.0, 0.5, 1.0));
    if (reach.min.cmple(at) & at.cmple(reach.max)).all() {
        pickup::show_taken(world, trident, owner);
        let item = world.entity_mut(trident).take::<ProjectileItem>();
        world.despawn(trident);
        if let Some(ProjectileItem(item)) = item {
            give_or_drop(world, owner, item.into_slot());
        }
        return;
    }
    let level = f64::from(level);
    let way = eyes - at;
    let velocity = world.get::<Velocity>(trident).map_or(DVec3::ZERO, |v| v.0) * RETURN_INERTIA
        + way.normalize_or_zero() * RETURN_PULL * level;
    let lift = DVec3::Y * way.y * RETURN_LIFT * level;
    // It must not fly past whoever it comes to.
    let step = (velocity + lift).clamp_length_max(way.length());
    let (yaw, pitch) = heading(velocity);
    world.entity_mut(trident).insert((
        Position(at + step),
        Velocity(velocity),
        Rotation::with_head_yaw(yaw, pitch, 0.0),
    ));
}

/// `player` spins: the first one it runs into is hurt and ends it.
fn spin_on(world: &mut World, player: Entity, spin: Spinning) {
    let alive = world
        .get::<Health>(player)
        .is_some_and(|health| !health.is_dead());
    let eyes = world.get::<Position>(player).map(|eyes| eyes.0);
    let over = !alive || now(world) >= spin.until;
    let struck = eyes
        .filter(|eyes| !over && eyes.distance(spin.from) <= MAX_SPIN_STEP)
        .and_then(|eyes| {
            let way = player_box(spin.from).expand_towards(eyes - spin.from);
            first_in(world, player, &way)
        });
    let Some(eyes) = eyes.filter(|_| !over && struck.is_none()) else {
        world.entity_mut(player).remove::<Spinning>();
        send_changes(world, player, Keys::All);
        if let Some(struck) = struck {
            hurt_by_spin(world, player, struck, spin.from);
        }
        return;
    };
    world
        .entity_mut(player)
        .insert(Spinning { from: eyes, ..spin });
}

/// The living actor `player` may hurt in `way` that is nearest to it.
fn first_in(world: &mut World, player: Entity, way: &Aabb) -> Option<Entity> {
    let mut mobs = world
        .query_filtered::<(Entity, &Position, &PhysicsBody), (With<MobKind>, With<Health>, Without<Dead>)>();
    let mobs = mobs.iter(world).filter_map(|(mob, feet, body)| {
        let hit = Aabb::from_feet(feet.0, body.width, body.height).intersects(way);
        hit.then_some((mob, feet.0))
    });
    let mut met: Vec<(Entity, DVec3)> = mobs.collect();
    let mut players =
        world.query_filtered::<(Entity, &Position, &Health, Option<&GameMode>), With<Player>>();
    met.extend(
        players
            .iter(world)
            .filter(|(other, eyes, health, mode)| {
                *other != player
                    && !health.is_dead()
                    && *mode != Some(&GameMode::Spectator)
                    && player_box(eyes.0).intersects(way)
            })
            .map(|(other, eyes, ..)| (other, eyes.0)),
    );
    let from = (way.min + way.max) / 2.0;
    met.into_iter()
        .filter(|(target, _)| may_hurt(world, player, *target))
        .min_by(|a, b| {
            let away = |at: DVec3| at.distance_squared(from);
            away(a.1).total_cmp(&away(b.1))
        })
        .map(|(target, _)| target)
}

fn hurt_by_spin(world: &mut World, player: Entity, target: Entity, from: DVec3) {
    let held = crate::entity::mob::events::held_item(world, player).cloned();
    let more = held.map_or(0.0, |held| typed_bonus(world, &held, target));
    let hit = Hit {
        damage: SPIN_DAMAGE + more,
        cause: ActorDamageCause::EntityAttack,
        attacker: Some(player),
        by_player: true,
        knockback_from: Some(from),
        knockback_power: KnockbackPower::DEFAULT,
    };
    deal(world, target, hit, WeaponHit::default());
}
