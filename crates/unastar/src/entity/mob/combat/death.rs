//! Mob death: the death animation, loot and experience.
//!
//! When a mob's health reaches zero it is marked [`Dead`] (AI, interaction
//! and despawn skip it), its viewers get `ActorEvent` death and its loot
//! table is rolled and dropped at once, followed by its equipment
//! (`mob::gear::drops`) and what it carries (`mob::gear::inventory`); a
//! hunter that killed it may celebrate (`mob::life::celebrate`). The body
//! stays for the death animation, [`constants::DEATH_TICKS`] after the death tick (the native
//! death counter is 1 on the death tick and the body goes once it passes
//! 20); then the mob's `experience_reward.on_death` is spawned as
//! experience orbs, a slime splits (`mob::life::split`) and the entity is
//! removed (viewers get `RemoveActor`).

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;
use jolyne::valentine::types::EnumsActorEvent;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use tracing::warn;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::actor_identifiers::ActorType;
use unastar_rules::molang::eval::{MolangContext, Value as MolangValue, evaluate_num};
use unastar_rules::molang::{BuiltinQuery, Expr, QueryId};

use unastar_rules::ids::Enchantment;

use crate::ecs::resources::TickCounter;
use crate::entity::components::{Health, OnGround, Player, Position};
use crate::entity::definition::apply_pending_definition;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::ActorProperties;
use crate::entity::mob::boss::wither;
use crate::entity::mob::combat::send_actor_event;
use crate::entity::mob::components::{ExperienceRewardConfig, LootConfig};
use crate::entity::mob::events::{held_item, is_family};
use crate::entity::mob::life::pets::last_hit_by_pet;
use crate::entity::mob::state::{Dead, LastHurt, LastPlayerHit, StruckBy};
use crate::entity::mob::{MobKind, constants};
use crate::entity::xp_orb::spawn_experience;
use crate::entity::{EntityRandom, spawn_item_drop};
use crate::registry::tables::Tables;
use crate::server::game::sculk::catalyst;
use crate::server::game::types::{ItemRegistryResource, RecipeRegistryResource};
use crate::server::game::vibration::{GameEvent, by_actor};
use crate::server::game::{LootContext, LootLevel, loot_stacks, world_stack};

/// The death animation of a [`Dead`] mob: the server tick its body is
/// removed at.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Dying {
    pub remove_at_tick: u64,
    /// Whether the death was a player's kill, settled when it began: the
    /// experience comes at the end of the animation, when the player's hit
    /// may be too long ago to count.
    pub killed_by_player: bool,
    /// A sculk catalyst took the experience: none is left to drop.
    pub absorbed: bool,
}

/// Whether a player hit `mob` recently enough to count as a player kill
/// ([`constants::LAST_HIT_BY_PLAYER_TICKS`]), whatever hurt it since (its
/// burning after a Fire Aspect hit). For a dying mob, whether it did when the
/// death began.
pub fn last_hit_by_player(world: &World, mob: Entity) -> bool {
    if let Some(dying) = world.get::<Dying>(mob) {
        return dying.killed_by_player;
    }
    if let Some(fading) = world.get::<wither::Fading>(mob) {
        return fading.killed_by_player;
    }
    let now = world.resource::<TickCounter>().current;
    let recent = |tick: u64| now.saturating_sub(tick) < constants::LAST_HIT_BY_PLAYER_TICKS;
    world
        .get::<LastHurt>(mob)
        .is_some_and(|hurt| hurt.by_player && recent(hurt.tick))
        || world
            .get::<LastPlayerHit>(mob)
            .is_some_and(|hit| recent(hit.tick))
}

/// Start the death of `mob`: mark it, tell viewers and drop its loot.
pub fn begin_death(world: &mut World, mob: Entity) {
    if world.get::<Dead>(mob).is_some() || world.get::<MobKind>(mob).is_none() {
        return;
    }
    if crate::entity::dragon::falls(world, mob) {
        return;
    }
    let killed_by_player = last_hit_by_player(world, mob);
    if wither::fades(world, mob, killed_by_player) {
        struck_down(world, mob);
        remembered(world, mob);
        return;
    }
    let now = world.resource::<TickCounter>().current;
    let absorbed = feed_catalyst(world, mob);
    world.entity_mut(mob).insert((
        Dead,
        Dying {
            remove_at_tick: now + u64::from(constants::DEATH_TICKS),
            killed_by_player,
            absorbed,
        },
    ));
    struck_down(world, mob);
    leave_things(world, mob, killed_by_player);
    remembered(world, mob);
}

/// The long death of a wither is over: it leaves what it had now, and its experience and
/// itself go in the next tick.
pub(in crate::entity::mob) fn end_fading(world: &mut World, mob: Entity, killed_by_player: bool) {
    let now = world.resource::<TickCounter>().current;
    let absorbed = feed_catalyst(world, mob);
    world.entity_mut(mob).insert(Dying {
        remove_at_tick: now + 1,
        killed_by_player,
        absorbed,
    });
    send_actor_event(world, mob, EnumsActorEvent::Death, 0);
    leave_things(world, mob, killed_by_player);
}

/// `mob` is seen to die.
fn struck_down(world: &mut World, mob: Entity) {
    by_actor(world, mob, GameEvent::EntityDie);
    send_actor_event(world, mob, EnumsActorEvent::Death, 0);
    // What an event of this tick changed counts: a pig or sheep sheared right
    // before the blow already gave its saddle or wool.
    apply_pending_definition(world, mob);
    super::regeneration::reward_killer(world, mob);
}

/// `mob` drops what it had.
fn leave_things(world: &mut World, mob: Entity, killed_by_player: bool) {
    // Everything it leaves falls from its feet.
    if let Some(feet) = world.get::<Position>(mob).map(|position| position.0) {
        let feet = crate::entity::riding::above_floor(world, mob, feet);
        if let Some(mut position) = world.get_mut::<Position>(mob) {
            position.0 = feet;
        }
    }
    if mob_loot(world) {
        drop_loot(world, mob);
        drop_head(world, mob);
        crate::entity::mob::gear::drops::drop_equipment(world, mob, killed_by_player);
    }
    crate::entity::mob::gear::inventory::drop_inventory(world, mob, true);
    crate::entity::mob::mounts::storage::drop_chest(world, mob);
    crate::entity::mob::gear::body::drop_on_death(world, mob);
}

/// What the death of `mob` means to others.
fn remembered(world: &mut World, mob: Entity) {
    tell_killer(world, mob);
    crate::entity::mob::life::celebrate::hunted(world, mob);
    crate::entity::effects::parting::died(world, mob);
}

/// The player whose blow killed `mob` is told so.
fn tell_killer(world: &World, mob: Entity) {
    let Some(hurt) = world.get::<LastHurt>(mob) else {
        return;
    };
    if let Some(killer) = hurt.attacker.filter(|_| hurt.by_player)
        && world.get::<Player>(killer).is_some()
    {
        crate::server::game::telemetry::killed(world, killer, mob, hurt.cause);
    }
}

/// Whether dying mobs drop loot, equipment and experience: the `doMobLoot`
/// rule (public reference: which of the three it stops is not measured; what a
/// mob carries for a player, a chest's contents, drops all the same).
fn mob_loot(world: &World) -> bool {
    world
        .get_resource::<crate::world::rules::GameRules>()
        .is_none_or(|rules| rules.do_mob_loot)
}

/// Give the sculk catalyst near `mob`, if there is one, the experience a
/// player's kill would drop; whether it took it. Whoever killed the mob does
/// not matter (the Minecraft Wiki's rule for both editions).
fn feed_catalyst(world: &mut World, mob: Entity) -> bool {
    let Some(at) = world.get::<Position>(mob).map(|position| position.0) else {
        return false;
    };
    let Some(block) = catalyst::near(world, at) else {
        return false;
    };
    let reward = world
        .get::<ExperienceRewardConfig>(mob)
        .and_then(|config| config.on_death.clone());
    let experience = reward.map_or(0, |expr| reward_for(world, mob, &expr, true));
    catalyst::feed(world, block, at, experience);
    true
}

/// The type of the actor that killed `mob` (its last attacker: a player, or
/// a mob, a projectile's shooter for a projectile kill).
fn killer_type(world: &World, mob: Entity) -> Option<ActorType> {
    let killer = world.get::<LastHurt>(mob)?.attacker?;
    if world.get::<Player>(killer).is_some() {
        return Some(ActorType::Player);
    }
    world
        .get::<MobKind>(killer)
        .and_then(|kind| kind.0.actor_type)
}

/// The type of the actor that dealt `mob`'s last hit itself: the projectile
/// that struck it in the tick it was last hurt (its explosion's hurt follows
/// in the same tick), else its killer.
fn damager_type(world: &World, mob: Entity) -> Option<ActorType> {
    let hurt = world.get::<LastHurt>(mob)?;
    let struck = world.get::<StruckBy>(mob);
    match struck.filter(|struck| struck.tick == hurt.tick) {
        Some(struck) => struck.actor_type,
        None => killer_type(world, mob),
    }
}

/// Roll the mob's `minecraft:loot` table and drop the result at its feet.
/// A killing player's held item supplies looting; `on_fire` is the mob's fire
/// state (cooked drops through `furnace_smelt`).
fn drop_loot(world: &mut World, mob: Entity) {
    let Some(name) = world.get::<LootConfig>(mob).map(|loot| loot.table.clone()) else {
        return;
    };
    let Some(table) = Tables::of(world).loot_table(&name) else {
        warn!(table = %name, "Mob loot table is not in the loot registry");
        return;
    };
    let Some(position) = world.get::<Position>(mob).map(|p| p.0) else {
        return;
    };
    let killed_by_player = last_hit_by_player(world, mob);
    let tool = world
        .get::<LastHurt>(mob)
        .and_then(|hurt| hurt.attacker)
        // A mob that lands the last hit in the player's time is not asked.
        .filter(|&killer| killed_by_player && world.get::<Player>(killer).is_some())
        .and_then(|killer| held_item(world, killer))
        .cloned();
    let on_fire = super::fire::is_burning(world, mob);
    let recipes = world
        .get_resource::<RecipeRegistryResource>()
        .map(|r| r.0.clone());
    let seed = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .r#gen::<u64>();
    let ctx = LootContext {
        tool: tool.as_ref(),
        block: None,
        killed_by_player,
        killed_by_pet: last_hit_by_pet(world, mob),
        looting: tool.as_ref().map_or(0, |tool| {
            super::enchant::weapon_level(tool, Enchantment::Looting)
        }),
        on_fire: Some(on_fire),
        recipes: recipes.as_deref(),
        color_index: crate::entity::mob::components::color::color_of(world, mob),
        is_baby: world
            .get::<ActorFlags>(mob)
            .is_some_and(|flags| flags.get(actor_flags::BABY).unwrap_or(false)),
        mark_variant: crate::entity::mob::components::variant::mark_variant_of(world, mob),
        vehicle: crate::entity::riding::mount_of(world, mob)
            .and_then(|mount| world.get::<MobKind>(mount))
            .and_then(|kind| kind.0.actor_type),
        // Burnt to death after a player's hit, the mob has no last attacker.
        killer: killer_type(world, mob).or_else(|| killed_by_player.then_some(ActorType::Player)),
        damager: damager_type(world, mob),
        variant: world.get::<EntityMetadata>(mob).and_then(|metadata| {
            crate::entity::mob::components::variant::appearance_id(
                metadata,
                jolyne::valentine::actor_data_i_ds::VARIANT,
            )
        }),
        properties: world.get::<ActorProperties>(mob),
        level: LootLevel::of(world),
        items: world
            .get_resource::<ItemRegistryResource>()
            .map(|items| &*items.0),
        // No victim of its own, biome or luck: no mob's table asks for them.
        ..LootContext::default()
    };
    let drops = match unastar_rules::loot::roll(
        Tables::of(world).loot,
        table,
        &ctx,
        &mut StdRng::seed_from_u64(seed),
    ) {
        Ok(drops) => drops,
        Err(error) => {
            warn!(table = %name, %error, "Mob loot table cannot be evaluated");
            return;
        }
    };
    for stack in loot_stacks(world, drops) {
        spawn_item_drop(world, position, stack, None);
    }
}

/// The head `mob` leaves when a charged creeper blows it up: every one of them does,
/// however many the explosion kills (BDS 1.26.71,
/// `testdata/bds-1.26.71-creeper-kills.json`: 30 of 30, none of a husk or a stray).
fn drop_head(world: &mut World, mob: Entity) {
    let blown_up_by = world
        .get::<LastHurt>(mob)
        .filter(|hurt| hurt.cause == ActorDamageCause::EntityExplosion)
        .and_then(|hurt| hurt.attacker);
    let charged = blown_up_by.is_some_and(|creeper| {
        world
            .get::<MobKind>(creeper)
            .is_some_and(|kind| kind.0.actor_type == Some(ActorType::Creeper))
            && world
                .get::<ActorFlags>(creeper)
                .is_some_and(|flags| flags.get(actor_flags::POWERED).unwrap_or(false))
    });
    let kind = world.get::<MobKind>(mob).and_then(|kind| kind.0.actor_type);
    let head = constants::CHARGED_CREEPER_HEADS
        .iter()
        .find(|(victim, _)| charged && kind == Some(*victim))
        .and_then(|(_, head)| world_stack(world, head, 1));
    let feet = world.get::<Position>(mob).map(|position| position.0);
    if let (Some(head), Some(feet)) = (head, feet) {
        spawn_item_drop(world, feet, head, None);
    }
}

/// Evaluate an `experience_reward` expression for `mob`.
///
/// The Molang value is rounded to the nearest whole point (provisional:
/// the cow's `Math.Random(1,3)` must reach the 1–3 experience the Minecraft
/// Wiki lists for cows); negative results give none.
pub fn experience_reward(world: &mut World, mob: Entity, expr: &Expr) -> u32 {
    // A pet's bite counts for the experience as its owner's hit does.
    let by_player = last_hit_by_player(world, mob) || last_hit_by_pet(world, mob);
    reward_for(world, mob, expr, by_player)
}

/// [`experience_reward`] of a mob that a player killed, or did not.
fn reward_for(world: &mut World, mob: Entity, expr: &Expr, by_player: bool) -> u32 {
    let seed = world
        .get_resource_or_init::<EntityRandom>()
        .0
        .r#gen::<u64>();
    let mut ctx = RewardMolang {
        world,
        mob,
        last_hit_by_player: by_player,
        rng: StdRng::seed_from_u64(seed),
    };
    match evaluate_num(expr, &mut ctx) {
        Ok(value) => crate::entity::xp_orb::reward(value),
        Err(error) => {
            warn!(%error, "Experience reward cannot be evaluated");
            0
        }
    }
}

/// Molang facts about a mob (experience rewards, ambient sound conditions).
pub(crate) struct RewardMolang<'w> {
    pub(crate) world: &'w World,
    pub(crate) mob: Entity,
    pub(crate) last_hit_by_player: bool,
    pub(crate) rng: StdRng,
}

fn molang_bool(value: bool) -> MolangValue {
    MolangValue::Num(if value { 1.0 } else { 0.0 })
}

impl MolangContext for RewardMolang<'_> {
    fn query(&mut self, id: QueryId, args: &[MolangValue]) -> Option<MolangValue> {
        Some(match BuiltinQuery::from_id(id)? {
            BuiltinQuery::LastHitByPlayer => molang_bool(self.last_hit_by_player),
            BuiltinQuery::IsBaby => molang_bool(
                self.world
                    .get::<ActorFlags>(self.mob)
                    .is_some_and(|flags| flags.get(actor_flags::BABY).unwrap_or(false)),
            ),
            BuiltinQuery::IsUsingItem => molang_bool(
                self.world
                    .get::<ActorFlags>(self.mob)
                    .is_some_and(|flags| flags.get(actor_flags::USINGITEM).unwrap_or(false)),
            ),
            BuiltinQuery::IsOnGround => {
                molang_bool(self.world.get::<OnGround>(self.mob).is_some_and(|g| g.0))
            }
            BuiltinQuery::Variant => MolangValue::Num(
                self.world
                    .get::<crate::entity::definition::metadata::EntityMetadata>(self.mob)
                    .and_then(|metadata| {
                        crate::entity::mob::components::variant::appearance_id(
                            metadata,
                            jolyne::valentine::actor_data_i_ds::VARIANT,
                        )
                    })
                    .unwrap_or(0) as f32,
            ),
            // The `is_underwater` rule: the breathing point is below the
            // water's surface.
            BuiltinQuery::HeadIsInWater => {
                let facts = crate::entity::mob::events::MobFacts {
                    world: self.world,
                    entity: self.mob,
                    other: None,
                };
                molang_bool(facts.under_water(self.mob).unwrap_or(false))
            }
            BuiltinQuery::AngerLevel => MolangValue::Num(
                crate::entity::mob::life::suspicion::level(self.world, self.mob) as f32,
            ),
            BuiltinQuery::EquipmentCount => MolangValue::Num(
                crate::entity::mob::gear::equipment_count(self.world, self.mob) as f32,
            ),
            BuiltinQuery::HasAnyFamily => molang_bool(args.iter().any(|arg| match arg {
                MolangValue::Str(family) => is_family(self.world, self.mob, family),
                _ => false,
            })),
            _ => return None,
        })
    }
    fn variable(&self, _: &str) -> Option<MolangValue> {
        None
    }
    fn set_variable(&mut self, _: &str, _: MolangValue) {}
    fn context(&self, _: &str) -> Option<MolangValue> {
        None
    }
    fn this(&self) -> MolangValue {
        MolangValue::Num(0.0)
    }
    fn enter(&mut self, _: u64) -> bool {
        false
    }
    fn leave(&mut self) {}
    fn random(&mut self) -> f32 {
        self.rng.r#gen()
    }
}

/// System (exclusive): mobs whose health reached zero outside
/// [`crate::entity::mob::combat::hurt_mob`] (fire, effects) die too.
#[allow(clippy::type_complexity)]
pub fn die_at_zero_health(
    world: &mut World,
    mobs: &mut QueryState<(Entity, &Health), (With<MobKind>, Without<Dead>)>,
    mut dead: Local<Vec<Entity>>,
) {
    dead.extend(
        mobs.iter(world)
            .filter(|(_, health)| health.is_dead())
            .map(|(entity, _)| entity),
    );
    for mob in dead.drain(..) {
        begin_death(world, mob);
    }
}

/// System (exclusive): at the end of a death animation spawn the
/// experience reward and remove the body.
pub fn tick_dying(
    world: &mut World,
    dying: &mut QueryState<(Entity, &Dying)>,
    mut finished: Local<Vec<(Entity, bool)>>,
) {
    let now = world.resource::<TickCounter>().current;
    finished.extend(
        dying
            .iter(world)
            .filter(|(_, death)| now >= death.remove_at_tick)
            .map(|(entity, death)| (entity, death.absorbed)),
    );
    for (mob, absorbed) in finished.drain(..) {
        let reward = world
            .get::<ExperienceRewardConfig>(mob)
            .and_then(|config| config.on_death.clone())
            .filter(|_| !absorbed);
        let position = world.get::<Position>(mob).map(|p| p.0);
        if let (Some(expr), Some(position)) = (reward, position)
            && mob_loot(world)
        {
            let amount = experience_reward(world, mob, &expr);
            spawn_experience(world, position, amount);
        }
        if let Err(error) = crate::entity::mob::life::split::split(world, mob) {
            warn!(%error, "A dying mob could not split");
        }
        world.despawn(mob);
    }
}
