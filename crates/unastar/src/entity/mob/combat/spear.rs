//! Charging with a spear: an item with `minecraft:kinetic_weapon` that is held
//! out hurts whoever its holder runs into, by their speed.
//!
//! The component names a delay, a reach, a factor on the speed and three
//! conditions: to hurt, to push and to throw off a mount. Each has a time and
//! speeds in blocks a second: `min_speed` of the holder along its view, and
//! `min_relative_speed`, that less the target's. How they come together is Java
//! Edition's rule for the same numbers, not measured on BDS. Whom a mob hits is
//! ([`spares`]):
//!
//! - the time runs from the end of the delay;
//! - the damage is the holder's bare hit and the relative speed times the factor,
//!   rounded down, then what the item's enchantments add;
//! - everyone on the line of sight within reach, up to the first block, is hit,
//!   and not again for [`CONTACT_TICKS`] ticks.
//!
//! The holder's speed is what the server saw it move over the last ticks, not
//! what a client says, and one step longer than [`MAX_STEP`] starts anew: whoever
//! was teleported did not run.

use std::collections::{HashMap, VecDeque};

use bevy_ecs::prelude::*;
use glam::DVec3;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::item_components::{KineticConditions, KineticWeapon};
use unastar_rules::ids::Enchantment;
use unastar_rules::melee;

use super::enchant::{WeaponHit, after_hurt, deal, typed_bonus, weapon_level};
use super::{Hit, melee as mob_melee};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    GameMode, Health, Hunger, PhysicsBody, Player, PlayerState, Position, Rotation, Velocity,
};
use crate::entity::mob::ai::targeting::Candidate;
use crate::entity::mob::armor_stand::ArmorStand;
use crate::entity::mob::components::{AttackConfig, KnockbackPower, UseKineticWeaponGoal};
use crate::entity::mob::events::held_item;
use crate::entity::mob::gear::mainhand;
use crate::entity::mob::native::SpawnClass;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::state::{AttackTarget, Dead};
use crate::entity::mob::{MobKind, constants::TICKS_PER_SECOND};
use crate::entity::player_life::PlayerRules;
use crate::entity::player_life::authority::PlayerMotion;
use crate::entity::player_life::hurt::push_player;
use crate::entity::projectile::{segment_entry, view_direction};
use crate::entity::riding;
use crate::entity::systems::physics::{collect_block_boxes, living_liquid};
use crate::item::ItemStack;
use crate::registry::collision::Aabb;
use crate::server::game::client_packets::permissions::may_hurt;
use crate::server::game::durability::wear_held;
use crate::server::game::hunger::exhaust_player;
use crate::server::game::item_use::ItemUsing;

/// Ticks before the same target is hit again (Java Edition).
const CONTACT_TICKS: u64 = 10;
/// Steps the speed is taken over: a client's inputs do not come one a tick.
const STEPS: usize = 4;
/// The longest step that is a run, blocks a tick; a glide is about 3.4.
const MAX_STEP: f64 = 4.0;
/// What each level of Lunge throws a player ahead with, blocks a tick, and the food
/// it takes to do so.
const LUNGE_SPEED: f64 = 0.458;
const LUNGE_FOOD: i32 = 7;
/// The farthest any spear reaches, whatever a pack authors.
const MAX_REACH: f64 = 16.0;

/// Where somebody was in the last ticks, oldest first.
#[derive(Debug, Clone, Default)]
struct Path(VecDeque<DVec3>);

impl Path {
    /// It is at `at` now; its velocity in blocks a second.
    fn step(&mut self, at: DVec3) -> DVec3 {
        let path = &mut self.0;
        let ran = path.back().is_none_or(|last| last.distance(at) <= MAX_STEP);
        if !ran {
            path.clear();
        }
        path.push_back(at);
        if path.len() > STEPS + 1 {
            path.pop_front();
        }
        let steps = path.len() - 1;
        if steps == 0 {
            return DVec3::ZERO;
        }
        (at - path[0]) / steps as f64 * f64::from(TICKS_PER_SECOND)
    }
}

/// The players' ways while somebody charges, and their velocities by them: what a
/// client says of its speed would spare it a hit.
#[derive(Resource, Debug, Default)]
struct Ways(HashMap<Entity, (Path, DVec3)>);

/// Follow every player one tick further.
fn follow_players(world: &mut World) {
    let mut players = world.query_filtered::<(Entity, &Position), With<Player>>();
    let at: Vec<(Entity, DVec3)> = players.iter(world).map(|(p, at)| (p, at.0)).collect();
    let mut before = std::mem::take(&mut world.get_resource_or_init::<Ways>().0);
    let ways = at.into_iter().map(|(player, at)| {
        let (mut path, _) = before.remove(&player).unwrap_or_default();
        let velocity = path.step(at);
        (player, (path, velocity))
    });
    let ways = Ways(ways.collect());
    world.insert_resource(ways);
}

/// Somebody holds a spear out.
#[derive(Component, Debug, Clone)]
#[component(storage = "SparseSet")]
pub struct Charging {
    /// The server tick it was raised.
    pub since: u64,
    path: Path,
    /// Who was hit lately, and when.
    hit: Vec<(Entity, u64)>,
}

impl Charging {
    pub fn new(since: u64) -> Self {
        Self {
            since,
            path: Path::default(),
            hit: Vec::new(),
        }
    }

    /// Whether `target` can be hit at `now`; from then on not for a while.
    fn touches(&mut self, target: Entity, now: u64) -> bool {
        self.hit.retain(|(_, at)| now < at + CONTACT_TICKS);
        let new = self.hit.iter().all(|(hit, _)| *hit != target);
        if new {
            self.hit.push((target, now));
        }
        new
    }
}

/// The kinetic weapon `stack` is.
pub fn kinetic(stack: &ItemStack) -> Option<&KineticWeapon> {
    stack.item()?.components().kinetic_weapon.as_ref()
}

/// The ticks from raising `weapon` until it does nothing any more.
pub fn charge_ticks(weapon: &KineticWeapon) -> u64 {
    let longest = [
        &weapon.damage_conditions,
        &weapon.knockback_conditions,
        &weapon.dismount_conditions,
    ];
    let longest = longest.iter().map(|condition| condition.max_duration);
    let ticks = weapon.delay.max(0) + longest.max().unwrap_or(0).max(0);
    u64::from(ticks.unsigned_abs())
}

/// Whether `condition` holds `ticks` after the delay at `speed` along the view
/// and `relative` to the target, its speeds times `factor`.
fn meets(
    condition: &KineticConditions,
    ticks: u64,
    speed: f64,
    relative: f64,
    factor: f64,
) -> bool {
    let above = |least: Option<f32>, speed: f64| {
        least.is_none_or(|least| speed >= f64::from(least) * factor)
    };
    ticks <= u64::from(condition.max_duration.max(0).unsigned_abs())
        && above(condition.min_speed, speed)
        && above(condition.min_relative_speed, relative)
}

/// One charge as it is this tick.
struct Lance {
    holder: Entity,
    stack: ItemStack,
    eye: DVec3,
    view: DVec3,
    /// Along the view, blocks a second.
    speed: f64,
    /// Ticks since the end of the delay.
    ticks: u64,
    min: f64,
    max: f64,
    margin: f64,
    /// What the holder's goal makes of the speeds.
    factor: f64,
}

/// System (exclusive): move every spear that is held out and hit what it meets.
pub fn tick_charges(world: &mut World) {
    raise_players(world);
    let holders: Vec<Entity> = world
        .query_filtered::<Entity, With<Charging>>()
        .iter(world)
        .collect();
    if holders.is_empty() {
        world.remove_resource::<Ways>();
        return;
    }
    follow_players(world);
    let now = world.resource::<TickCounter>().current;
    let lances: Vec<Lance> = holders
        .into_iter()
        .filter_map(|holder| lance(world, holder, now))
        .collect();
    if lances.is_empty() {
        return;
    }
    let bodies = bodies(world);
    for lance in lances {
        for (target, along) in met(world, &lance, &bodies) {
            stab(world, &lance, target, along, now);
        }
    }
}

/// Players charge while they use a spear.
fn raise_players(world: &mut World) {
    let mut players = world.query_filtered::<(Entity, Option<&ItemUsing>, Option<&Charging>), (
        With<Player>,
        Or<(With<ItemUsing>, With<Charging>)>,
    )>();
    let changed: Vec<(Entity, Option<u64>)> = players
        .iter(world)
        .filter_map(|(player, using, charging)| {
            let since = using
                .filter(|_| held_item(world, player).is_some_and(|held| kinetic(held).is_some()))
                .map(|using| using.since);
            (since != charging.map(|charging| charging.since)).then_some((player, since))
        })
        .collect();
    for (player, since) in changed {
        let mut player = world.entity_mut(player);
        match since {
            Some(since) => player.insert(Charging::new(since)),
            None => player.remove::<Charging>(),
        };
    }
}

fn lance(world: &mut World, holder: Entity, now: u64) -> Option<Lance> {
    let player = world.get::<Player>(holder).is_some();
    let stack = if player {
        held_item(world, holder)
    } else {
        mainhand(world, holder)
    };
    let stack = stack.cloned();
    let of = Candidate::of(world, holder);
    let (Some(stack), Some(of)) = (stack, of) else {
        world.entity_mut(holder).remove::<Charging>();
        return None;
    };
    let velocity = {
        let mut charging = world.get_mut::<Charging>(holder)?;
        let velocity = charging.path.step(of.pos);
        (velocity, charging.since)
    };
    let (velocity, since) = velocity;
    let weapon = kinetic(&stack)?;
    let delay = u64::from(weapon.delay.max(0).unsigned_abs());
    let ticks = now.saturating_sub(since).checked_sub(delay)?;
    let creative = world.get::<GameMode>(holder) == Some(&GameMode::Creative);
    let reach = if creative {
        &weapon.creative_reach
    } else {
        &weapon.reach
    };
    let (far, factor) = world
        .get::<UseKineticWeaponGoal>(holder)
        .map_or((1.0, 1.0), |goal| {
            (goal.reach_multiplier, goal.min_speed_multiplier)
        });
    let rotation = *world.get::<Rotation>(holder)?;
    let yaw = if player {
        rotation.yaw
    } else {
        rotation.head_yaw
    };
    let view = view_direction(yaw, rotation.pitch);
    let max = (f64::from(reach.max) * far).clamp(0.0, MAX_REACH);
    let (min, margin) = (f64::from(reach.min) * far, f64::from(weapon.hitbox_margin));
    Some(Lance {
        holder,
        eye: of.eye,
        view,
        speed: velocity.dot(view),
        ticks,
        min: min.clamp(0.0, max),
        max,
        margin: margin.clamp(0.0, 1.0),
        factor,
        stack,
    })
}

/// Every living body a spear can meet, with its velocity in blocks a second.
fn bodies(world: &mut World) -> Vec<(Entity, Aabb, DVec3)> {
    let mut mobs = world.query_filtered::<(Entity, &Position, &PhysicsBody, Option<&Velocity>), (
        With<MobKind>,
        With<Health>,
        Without<Dead>,
    )>();
    let mut out: Vec<_> = mobs
        .iter(world)
        .map(|(mob, feet, body, velocity)| {
            let aabb = Aabb::from_feet(feet.0, body.width, body.height);
            let velocity = velocity.map_or(DVec3::ZERO, |v| v.0);
            (mob, aabb, velocity * f64::from(TICKS_PER_SECOND))
        })
        .collect();
    let mut players =
        world.query_filtered::<(Entity, &Position, Option<&GameMode>, &Health), With<Player>>();
    out.extend(
        players
            .iter(world)
            .filter(|(.., mode, health)| *mode != Some(&GameMode::Spectator) && !health.is_dead())
            .map(|(player, eye, ..)| {
                let way = world
                    .get_resource::<Ways>()
                    .and_then(|ways| ways.0.get(&player));
                let velocity = way.map_or(DVec3::ZERO, |(_, velocity)| *velocity);
                (player, crate::server::game::player_box(eye.0), velocity)
            }),
    );
    out
}

/// Whom `lance` meets, nearest first, with their speed along its view.
fn met(world: &World, lance: &Lance, bodies: &[(Entity, Aabb, DVec3)]) -> Vec<(Entity, f64)> {
    let far = lance.view * lance.max;
    let line = Aabb::new(lance.eye, lance.eye).expand_towards(far);
    let near = line.inflate(DVec3::splat(lance.margin));
    let mut found: Vec<(f64, Entity, f64)> = bodies
        .iter()
        .filter(|(target, aabb, _)| *target != lance.holder && near.intersects(aabb))
        .filter_map(|(target, aabb, velocity)| {
            let wide = aabb.inflate(DVec3::splat(lance.margin));
            let at = segment_entry(&wide, lance.eye, far)?;
            // One nearer than the point of the spear is not hit by it.
            let nearest = lance.eye.clamp(aabb.min, aabb.max).distance(lance.eye);
            (nearest + lance.margin >= lance.min).then(|| (at, *target, velocity.dot(lance.view)))
        })
        .collect();
    if found.is_empty() {
        return Vec::new();
    }
    let mut boxes = Vec::new();
    collect_block_boxes(world, line.inflate(DVec3::splat(1.0e-7)), &mut boxes);
    let wall = boxes
        .iter()
        .filter_map(|aabb| segment_entry(aabb, lance.eye, far))
        .fold(1.0, f64::min);
    found.retain(|(at, ..)| *at <= wall);
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let ride = riding::mount_of(world, lance.holder);
    found
        .into_iter()
        .filter(|(_, target, _)| {
            Some(*target) != ride && riding::mount_of(world, *target) != Some(lance.holder)
        })
        .map(|(_, target, along)| (target, along))
        .collect()
}

/// Whether a mob's spear passes `target`, who is not its target, without harm: an
/// animal or an armor stand. A zombie of BDS 1.26.71 hit players, villagers and other
/// zombies on its way to somebody else, never the cows or the armor stands it ran
/// between (`testdata/bds-1.26.71-spear.json`); that all animals are like the cow is
/// ours.
fn spares(world: &World, target: Entity) -> bool {
    world.get::<ArmorStand>(target).is_some()
        || world
            .get::<MobKind>(target)
            .is_some_and(|kind| kind.0.native.spawn_class == Some(SpawnClass::Animal))
}

/// `lance` meets `target`, which moves at `along` the same way.
fn stab(world: &mut World, lance: &Lance, target: Entity, along: f64, now: u64) {
    let holder = lance.holder;
    let Some(weapon) = kinetic(&lance.stack) else {
        return;
    };
    let relative = (lance.speed - along).max(0.0);
    let meets = |condition| meets(condition, lance.ticks, lance.speed, relative, lance.factor);
    let hurts = meets(&weapon.damage_conditions);
    let pushes = meets(&weapon.knockback_conditions);
    let unseats = meets(&weapon.dismount_conditions);
    let player = world.get::<Player>(holder).is_some();
    let bystander = !player && world.get::<AttackTarget>(holder) != Some(&AttackTarget(target));
    if !(hurts || unseats)
        || (bystander && spares(world, target))
        || !may_hurt(world, holder, target)
        || !world
            .get_mut::<Charging>(holder)
            .is_some_and(|mut charging| charging.touches(target, now))
    {
        return;
    }
    if unseats && riding::mount_of(world, target).is_some() {
        riding::dismount(world, target, riding::Leave::Unseated);
    }
    if !hurts {
        return;
    }
    let bare = if player {
        PlayerRules::hand(world)
    } else {
        let attack = world.get::<AttackConfig>(holder).cloned();
        attack.map_or(0.0, |attack| {
            mob_melee::attack_damage(world, holder, &attack, target)
        })
    };
    let speed = (relative * f64::from(weapon.damage_multiplier)).floor() as f32;
    let sharpness = weapon_level(&lance.stack, Enchantment::Sharpness);
    let damage =
        melee::melee_damage(bare + speed, sharpness) + typed_bonus(world, &lance.stack, target);
    let hit = Hit {
        damage,
        cause: ActorDamageCause::EntityAttack,
        attacker: Some(holder),
        by_player: player,
        knockback_from: pushes.then_some(lance.eye),
        knockback_power: KnockbackPower::DEFAULT,
    };
    let added = if pushes {
        WeaponHit::melee(Some(&lance.stack), false)
    } else {
        WeaponHit::default()
    };
    if deal(world, target, hit, added) <= 0.0 {
        return;
    }
    after_hurt(world, target, Some(&lance.stack));
    let sounds = lance.stack.item().and_then(|item| {
        let sounds = item.components().swing_sounds.as_ref()?;
        sounds.attack_hit.clone()
    });
    if let Some(sound) = sounds {
        play_level_sound(world, Some(holder), lance.eye, &sound, -1);
    }
    if player {
        exhaust_player(world, holder, |values| values.attack);
        wear_held(world, holder, 1);
    }
}

/// `player` attacked with `weapon`, which may hit nobody: Lunge throws it ahead
/// over the ground, for food and a point of wear. Not in water, on a mount, in a
/// glide or on an empty stomach (Minecraft Wiki "Lunge", Java Edition's strength).
pub fn lunge(world: &mut World, player: Entity, weapon: &ItemStack) {
    let level = weapon_level(weapon, Enchantment::Lunge);
    let (Some(rotation), Some(at)) = (
        world.get::<Rotation>(player).copied(),
        Candidate::of(world, player),
    ) else {
        return;
    };
    // The copy may glide until the next inputs when something else ended the glide.
    let gliding = world
        .get::<PlayerState>(player)
        .is_some_and(|state| state.gliding)
        || world
            .get::<PlayerMotion>(player)
            .is_some_and(|motion| motion.body.gliding);
    let fed = world.get::<GameMode>(player) == Some(&GameMode::Creative)
        || world
            .get::<Hunger>(player)
            .is_some_and(|hunger| hunger.food_level >= LUNGE_FOOD);
    if level == 0
        || gliding
        || !fed
        || riding::mount_of(world, player).is_some()
        || living_liquid(world, at.aabb).is_some()
    {
        return;
    }
    let ahead = view_direction(rotation.yaw, rotation.pitch).with_y(0.0);
    push_player(world, player, ahead * LUNGE_SPEED * f64::from(level));
    exhaust_player(world, player, |values| values.lunge * f32::from(level));
    wear_held(world, player, 1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::test_support::stack;

    #[test]
    fn conditions_follow_the_component() {
        let spear = stack("minecraft:iron_spear", 1);
        let weapon = kinetic(&spear).unwrap();
        assert_eq!(charge_ticks(weapon), 12 + 225);
        // At least 4.6 blocks a second relative to the target, for 225 ticks.
        let hurts =
            |ticks, speed, factor| meets(&weapon.damage_conditions, ticks, speed, speed, factor);
        assert!(hurts(225, 4.7, 1.0) && !hurts(226, 4.7, 1.0) && !hurts(0, 4.5, 1.0));
        assert!(hurts(0, 1.0, 0.2), "a mob's goal lowers the bar");
        let pushes = &weapon.knockback_conditions;
        assert!(meets(pushes, 0, 5.2, 0.0, 1.0) && !meets(pushes, 0, 5.0, 9.0, 1.0));
        assert!(kinetic(&stack("minecraft:iron_sword", 1)).is_none());
    }

    #[test]
    fn a_teleport_is_no_run() {
        let mut charging = Charging::new(0);
        assert_eq!(charging.path.step(DVec3::ZERO), DVec3::ZERO);
        let speed = charging.path.step(DVec3::X * 0.3);
        assert!((speed.x - 6.0).abs() < 1e-9);
        // Two inputs in one tick and none in the next count as two ticks' run.
        charging.path.step(DVec3::X * 0.9);
        let speed = charging.path.step(DVec3::X * 0.9);
        assert!((speed.x - 6.0).abs() < 1e-9);
        assert_eq!(charging.path.step(DVec3::X * 50.0), DVec3::ZERO);
        assert_eq!(charging.path.step(DVec3::NAN), DVec3::ZERO);
    }
}
