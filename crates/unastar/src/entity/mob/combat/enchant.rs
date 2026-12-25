//! What a weapon's enchantments add to a hit, for players and mobs alike.
//! The armour side is [`super::enchant_armour`], arrows are
//! `entity::projectile::enchanted`.
//!
//! [`Strike::of`] works a player's melee hit out, on a mob or on a player, in
//! the order the BDS 1.26.51 PvP sweep measured: the item's damage plus its
//! enchantments' (and a mace's fall), then Strength and Weakness, then × 1.5
//! for a critical hit. [`deal`] lands a hit on either kind of target with
//! what the weapon adds to it ([`WeaponHit`]), and [`after_hurt`] and
//! [`Strike::landed`] do what follows a hit that hurt.
//!
//! Only Sharpness, Knockback, the sprint push and critical hits are measured
//! (`player_life/testdata/bds-1.26.51-pvp.json`). The other numbers are the
//! Minecraft Wiki's Bedrock ones and are listed as provisional in the parity
//! rows `crafting.enchantments` and `minecraft:mace/weapon`.
//!
//! `ItemStack::enchantment_level` caps every level at the highest vanilla
//! one, so an item with edited NBT gives no more here.

use bevy_ecs::prelude::*;
use glam::DVec3;
use rand::Rng;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_rules::ids::Enchantment;
use unastar_rules::melee;

use super::hit::hurt_mob_by;
use super::{Hit, fire};
use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{
    ActiveEffect, ActorViewers, EffectType, GameMode, OnGround, Player, PlayerInput, PlayerSession,
    Position, RuntimeId,
};
use crate::entity::effects;
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::events::{MobFacts, is_family};
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::state::Dead;
use crate::entity::player_life::PlayerRules;
use crate::entity::player_life::environment::{end_fall, ignite_player};
use crate::entity::player_life::hurt::{self, PlayerHit};
use crate::entity::player_life::pvp::{self, Swing};
use crate::item::ItemStack;
use crate::item::enchanting::is_enchanted_book;
use crate::world::Chunk;

/// Ticks a Fire Aspect hit burns per level (Minecraft Wiki "Fire Aspect").
pub const FIRE_ASPECT_TICKS: u64 = 80;
/// Bane of Arthropods slows an arthropod with Slowness IV for 20 ticks and a
/// draw below 10 more per level (Minecraft Wiki "Bane of Arthropods").
const BANE_SLOWNESS_LEVEL: u8 = 3;
const BANE_SLOWNESS_TICKS: u32 = 20;
const BANE_SLOWNESS_TICKS_PER_LEVEL: u32 = 10;
/// The item whose hits smash.
const MACE_ITEM: &str = "minecraft:mace";
/// The longest fall that counts for a smash: the height of the Overworld.
const MAX_SMASH_FALL: f64 = (Chunk::STORAGE.end - Chunk::STORAGE.start) as f64;
/// A smash on a grounded target after more than this many blocks sounds
/// heavy (Minecraft Wiki "Mace", Bedrock sounds).
const HEAVY_SMASH_FALL: f64 = 5.0;

/// What a weapon adds to a hit beyond [`Hit`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WeaponHit {
    /// A second push after the native one (sprint, Knockback, Punch).
    pub extra_knockback: Option<KnockbackPower>,
    /// The Breach level the target's armour faces.
    pub breach: u8,
    /// The hit goes through a raised shield (Piercing).
    pub ignores_shield: bool,
}

impl WeaponHit {
    /// What `weapon` adds to a melee hit, with `sprint` the push of a
    /// sprinting attacker.
    pub fn melee(weapon: Option<&ItemStack>, sprinting: bool) -> Self {
        let level = |enchantment| weapon.map_or(0, |weapon| weapon_level(weapon, enchantment));
        let sprint = if sprinting {
            pvp::SPRINT_KNOCKBACK_POWER
        } else {
            0.0
        };
        Self {
            extra_knockback: second_push(
                pvp::KNOCKBACK_ENCHANT_POWER * f64::from(level(Enchantment::Knockback)) + sprint,
            ),
            breach: level(Enchantment::Breach),
            ignores_shield: false,
        }
    }
}

/// The second push of `power`, none for 0 (BDS 1.26.51 PvP sweep: horizontal
/// × power, lift 0.1 × power before the native scale).
pub fn second_push(power: f64) -> Option<KnockbackPower> {
    (power > 0.0).then_some(KnockbackPower {
        horizontal: power,
        vertical: power * pvp::EXTRA_KNOCKBACK_LIFT,
        ..KnockbackPower::DEFAULT
    })
}

/// Land `hit` on a player or a mob with what the weapon adds; returns the
/// damage it dealt, what absorption took of it included: 0 for a hit that did
/// not hurt.
pub fn deal(world: &mut World, target: Entity, hit: Hit, weapon: WeaponHit) -> f32 {
    if world.get::<Player>(target).is_some() {
        hurt::apply_player_hit(
            world,
            target,
            &hit,
            PlayerHit {
                extra_knockback: weapon.extra_knockback,
                breach: weapon.breach,
                ignores_shield: weapon.ignores_shield,
                ..PlayerHit::default()
            },
        )
        .damage
    } else {
        hurt_mob_by(world, target, hit, weapon)
    }
}

/// The level a melee enchantment acts with in the hand. An enchanted book
/// only stores its enchantments: it hits like the empty hand (Minecraft Wiki
/// "Enchanted Book"; unmeasured on BDS).
pub fn weapon_level(weapon: &ItemStack, enchantment: Enchantment) -> u8 {
    if weapon.item().is_some_and(is_enchanted_book) {
        0
    } else {
        weapon.enchantment_level(enchantment)
    }
}

/// What Smite, Bane of Arthropods and Impaling of `weapon` add to a hit on
/// `target`: against the undead, against arthropods, and against anything in
/// water or rain (Bedrock's Impaling; Minecraft Wiki).
pub fn typed_bonus(world: &World, weapon: &ItemStack, target: Entity) -> f32 {
    let bonus = |enchantment, applies: &dyn Fn() -> bool| match weapon_level(weapon, enchantment) {
        0 => 0.0,
        level if applies() => melee::typed_damage(level),
        _ => 0.0,
    };
    bonus(Enchantment::Smite, &|| effects::is_undead(world, target))
        + bonus(Enchantment::BaneOfArthropods, &|| {
            is_family(world, target, "arthropod")
        })
        + bonus(Enchantment::Impaling, &|| {
            let facts = MobFacts {
                world,
                entity: target,
                other: None,
            };
            facts.wet(target).unwrap_or(false)
        })
}

/// A player's melee hit on a target, worked out before it lands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strike {
    pub damage: f32,
    pub cause: ActorDamageCause,
    pub critical: bool,
    /// An enchantment of the weapon raised the damage.
    pub enchanted: bool,
    /// The blocks fallen that a mace turned into damage.
    pub smash: Option<f64>,
    pub weapon: WeaponHit,
}

impl Strike {
    /// `attacker`'s hit on `target` with `held`, from the state `swing`.
    pub fn of(
        world: &World,
        attacker: Entity,
        target: Entity,
        held: Option<&ItemStack>,
        swing: Swing,
    ) -> Self {
        let sharpness = held.map_or(0, |held| weapon_level(held, Enchantment::Sharpness));
        let typed = held.map_or(0.0, |held| typed_bonus(world, held, target));
        let fall = swing.fall_distance.min(MAX_SMASH_FALL);
        let smash = held
            .filter(|held| held.item_id() == MACE_ITEM && !swing.on_ground)
            .and_then(|held| melee::smash_damage(fall, weapon_level(held, Enchantment::Density)));
        let hand = unastar_data::melee::attack_damage(None);
        let own = world
            .get_resource::<PlayerRules>()
            .map_or(hand, |rules| rules.attack);
        // What an item adds comes on top of what the hand deals.
        let base = own + held.map_or(0.0, |held| held.attack_damage() - hand);
        let damage = melee::melee_damage(base, sharpness) + typed + smash.unwrap_or(0.0);
        let damage = effects::strengthened(world, attacker, damage);
        let critical = pvp::critical(world, attacker, swing);
        Self {
            damage: if critical {
                damage * pvp::CRITICAL_FACTOR
            } else {
                damage
            },
            cause: if smash.is_some() {
                ActorDamageCause::MaceSmash
            } else {
                ActorDamageCause::EntityAttack
            },
            critical,
            enchanted: sharpness > 0 || typed > 0.0,
            smash: smash.map(|_| fall),
            weapon: WeaponHit::melee(held, swing.sprinting),
        }
    }

    /// The hit hurt `target`: Fire Aspect and Bane of Arthropods, then a
    /// smash's end.
    pub fn landed(
        &self,
        world: &mut World,
        attacker: Entity,
        target: Entity,
        held: Option<&ItemStack>,
    ) {
        after_hurt(world, target, held);
        if let Some(fall) = self.smash {
            end_smash(world, attacker, target, held, fall);
        }
    }
}

/// What a melee hit with `weapon` that hurt `target` leaves behind: Fire
/// Aspect's burning and, on arthropods, Bane of Arthropods' slowness.
pub fn after_hurt(world: &mut World, target: Entity, weapon: Option<&ItemStack>) {
    let Some(weapon) = weapon else {
        return;
    };
    let burn = weapon_level(weapon, Enchantment::FireAspect);
    ignite(world, target, FIRE_ASPECT_TICKS * u64::from(burn));
    let bane = u32::from(weapon_level(weapon, Enchantment::BaneOfArthropods));
    if bane > 0 && world.get::<Dead>(target).is_none() && is_family(world, target, "arthropod") {
        let extra = world
            .get_resource_or_init::<EntityRandom>()
            .0
            .gen_range(0..BANE_SLOWNESS_TICKS_PER_LEVEL * bane);
        effects::give(
            world,
            target,
            EffectType::SLOWNESS,
            ActiveEffect::new(BANE_SLOWNESS_LEVEL, BANE_SLOWNESS_TICKS + extra),
        );
    }
}

/// Set a player or mob that can burn alight for at least `ticks`.
pub fn ignite(world: &mut World, target: Entity, ticks: u64) {
    if ticks == 0 || world.get::<Dead>(target).is_some() {
        return;
    }
    if world.get::<Player>(target).is_none() {
        fire::ignite(world, target, ticks);
        return;
    }
    let mode = world.get::<GameMode>(target).copied().unwrap_or_default();
    if mode.allows_damage() {
        let now = world.resource::<TickCounter>().current;
        ignite_player(world, target, now, ticks);
    }
}

/// A smash that hurt ends the attacker's fall where it was, for the fall
/// damage and for its other attacks of the tick, sounds by its height and
/// the target's footing, and with Wind Burst throws the attacker up again.
fn end_smash(
    world: &mut World,
    attacker: Entity,
    target: Entity,
    held: Option<&ItemStack>,
    fall: f64,
) {
    end_fall(world, attacker);
    let grounded = match world.get::<PlayerInput>(target) {
        Some(input) => input.on_ground,
        None => world.get::<OnGround>(target).is_some_and(|ground| ground.0),
    };
    let sound = match (grounded, fall > HEAVY_SMASH_FALL) {
        (false, _) => "mace.smash_air",
        (true, false) => "mace.smash_ground",
        (true, true) => "mace.heavy_smash_ground",
    };
    let Some(at) = feet(world, target) else {
        return;
    };
    play_level_sound(world, Some(attacker), at, sound, -1);
    if grounded {
        super::smash::raise_dust(world, at);
    }
    super::smash::push_around(world, attacker, target, fall > HEAVY_SMASH_FALL);
    let burst = held.map_or(0, |held| weapon_level(held, Enchantment::WindBurst));
    if let Some(speed) = wind_burst_speed(burst) {
        hurt::launch_player(world, attacker, speed);
        if let Some(at) = feet(world, attacker) {
            crate::entity::projectile::wind::throw_up(world, attacker, at.y);
            play_level_sound(world, Some(attacker), at, "wind_charge.burst", -1);
        }
    }
}

/// The upward speed Wind Burst of `level` throws its attacker with, blocks
/// per tick: 1.2, 1.75, 2.2 (Minecraft Wiki "Wind Burst"; under a player's
/// gravity they rise the 8, 16 and 24 blocks the page gives).
fn wind_burst_speed(level: u8) -> Option<f64> {
    match level {
        0 => None,
        1 => Some(1.2),
        2 => Some(1.75),
        _ => Some(2.2),
    }
}

/// The feet of `actor` (a player's position is its eye).
fn feet(world: &World, actor: Entity) -> Option<DVec3> {
    let position = world.get::<Position>(actor)?.0;
    Some(if world.get::<Player>(actor).is_some() {
        position - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT
    } else {
        position
    })
}

/// The particles of a player's hit on a mob, for the mob's viewers: an
/// enchanted weapon's, then a critical hit's, as BDS 1.26.51 sends them for a
/// player hit ([`hurt::hit_particles`]; unmeasured for mobs).
pub(super) fn show_mob_hit(world: &World, mob: Entity, strike: &Strike) {
    let (Some(viewers), Some(runtime_id)) =
        (world.get::<ActorViewers>(mob), world.get::<RuntimeId>(mob))
    else {
        return;
    };
    let runtime_id = runtime_id.0 as u64;
    for packet in hurt::hit_particles(runtime_id, strike.enchanted, strike.critical) {
        for viewer in &viewers.viewers {
            if let Some(session) = world.get::<PlayerSession>(*viewer) {
                let _ = session.send(packet.clone());
            }
        }
    }
}
