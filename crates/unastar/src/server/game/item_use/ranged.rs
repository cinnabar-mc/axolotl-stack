//! Throwables, bows and crossbows.
//!
//! Shapes and timings measured from BDS 1.26.51 (capture
//! `item-use-20261029`): a bow drawn 24 ticks shoots an arrow at about 3
//! blocks per tick from 0.1 below the eye with the `bow` sound 0.9 above
//! the feet, wears by one and uses up one arrow; a crossbow loads after 25
//! ticks (loading sounds at 5, 15 and 25 ticks, `FinishedChargingItem`,
//! `CompletedUsingItem` -1, the arrow stored as `chargedItem`) and fires
//! the next use at about 3.15 blocks per tick with `crossbow.shoot`. The
//! draw-to-power curve `(f² + 2f) / 3` (f = seconds drawn, at least 0.1, at
//! most 1) is a public reference recorded in `docs/quirks/bds.md`.
//!
//! Both shoot the first arrow the player has, the off hand before the
//! inventory, plain or tipped; a tipped arrow keeps its data value on the
//! projectile, in the loaded crossbow and when it is picked up again.
//! Infinity spares plain arrows only. Power, Punch, Flame and Piercing ride
//! on the arrow (`entity::projectile::enchanted`), Quick Charge shortens the
//! loading ([`load_ticks`]) and Multishot shoots two more arrows beside the
//! first ([`MULTISHOT_YAWS`]). Those rules are unmeasured (Minecraft Wiki).
//!
//! A crossbow also loads a firework rocket, before any arrow, but only one in
//! the off hand. It keeps the rocket's stars and shoots it straight ahead
//! (`entity::projectile::firework::shoot`), for [`ROCKET_WEAR`] points of wear
//! a rocket. None of it is measured (Minecraft Wiki).
//!
//! Tridents are thrown, or with Riptide take their holder along
//! (`entity::projectile::trident`).

use bevy_ecs::prelude::*;
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::{NBTTag, tag};

use super::{ItemUsing, held, set_slot, start_using, stop_using, used_ticks};
use unastar_rules::ids::Enchantment;

use crate::block_entity::item_to_nbt;
use crate::entity::components::{GameMode, MainInventory, OffhandSlot};
use crate::entity::projectile::enchanted::ArrowEnchants;
use crate::entity::projectile::firework::{self, Fireworks};
use crate::entity::projectile::{LaunchSpec, launch_with, trident};
use crate::item::ItemStack;
use crate::item::enchant::{item_tag, with_item_tag};
use crate::server::game::durability::wear_held;

const ARROW: &str = "minecraft:arrow";
const ROCKET: &str = "minecraft:firework_rocket";
/// What each rocket a crossbow shoots wears it by (Minecraft Wiki).
const ROCKET_WEAR: i32 = 3;
/// What a loaded crossbow holds, in its user data.
const CHARGED_ITEM: &str = "chargedItem";
/// Bow speed at full draw, blocks per tick.
const BOW_SPEED: f64 = 3.0;
/// Crossbow arrow speed, blocks per tick.
const CROSSBOW_SPEED: f64 = 3.15;
/// Ticks a crossbow takes to load.
pub const CROSSBOW_LOAD_TICKS: u64 = 25;
/// Ticks Quick Charge takes off per level (Minecraft Wiki: 0.25 seconds).
const QUICK_CHARGE_TICKS: u64 = 5;
/// The degrees each arrow of a Multishot is turned by; only the first can be
/// picked up again (Minecraft Wiki "Multishot").
static MULTISHOT_YAWS: [f32; 3] = [0.0, -10.0, 10.0];

/// An item used by drawing and releasing (or, for the crossbow, charging).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawn {
    Bow,
    Crossbow,
    Trident,
}

pub fn drawn(identifier: &str) -> Option<Drawn> {
    match identifier {
        "minecraft:bow" => Some(Drawn::Bow),
        "minecraft:crossbow" => Some(Drawn::Crossbow),
        trident::TRIDENT => Some(Drawn::Trident),
        _ => None,
    }
}

/// The projectile a throwable item throws, if it is one.
pub fn thrown(item: &str) -> Option<ActorType> {
    crate::entity::projectile::thrown_by(item).map(|(actor, _)| actor)
}

/// Throw the held item (the projectile system takes it from the hand).
pub fn throw(world: &mut World, player: Entity) {
    world
        .get_resource_or_init::<crate::entity::projectile::ThrowQueue>()
        .0
        .push(player);
}

fn creative(world: &World, player: Entity) -> bool {
    world.get::<GameMode>(player) == Some(&GameMode::Creative)
}

/// Where an arrow is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ammo {
    Offhand,
    Main(usize),
}

/// The first arrow `player` has and its data value (0 plain, a tipped
/// arrow's its potion's plus one): the offhand, then the main inventory.
fn find_arrow(world: &World, player: Entity) -> Option<(Ammo, i16)> {
    let arrow = |s: &ItemStack| (s.item_id() == ARROW && !s.is_empty()).then_some(s.damage);
    if let Some(aux) = world
        .get::<OffhandSlot>(player)
        .and_then(|offhand| arrow(&offhand.0))
    {
        return Some((Ammo::Offhand, aux));
    }
    world
        .get::<MainInventory>(player)?
        .0
        .slots()
        .iter()
        .enumerate()
        .find_map(|(slot, stack)| Some((Ammo::Main(slot), arrow(stack)?)))
}

/// The rocket in `player`'s off hand, one of the stack.
fn rocket_in_offhand(world: &World, player: Entity) -> Option<ItemStack> {
    let held = &world.get::<OffhandSlot>(player)?.0;
    (held.item_id() == ROCKET && !held.is_empty()).then(|| {
        let mut one = held.clone();
        one.count = 1;
        one
    })
}

/// The aux value a tipped arrow's projectile carries; `None` for a plain
/// arrow and for a data value no tipped arrow has.
fn tipped(aux: i16) -> Option<u8> {
    u8::try_from(aux).ok().filter(|aux| *aux > 0)
}

/// One arrow with data value `aux`, for the player to pick up again.
fn returned_arrow(world: &World, aux: i16) -> Option<ItemStack> {
    crate::server::game::world_stack(world, ARROW, 1).map(|stack| stack.with_damage(aux))
}

/// Take one arrow from `ammo`.
fn take_arrow(world: &mut World, player: Entity, ammo: Ammo) {
    match ammo {
        Ammo::Offhand => {
            if let Some(mut offhand) = world.get_mut::<OffhandSlot>(player) {
                offhand.0 = offhand.0.grow(-1);
            }
            crate::server::game::inventory::resync_inventory(world, player);
        }
        Ammo::Main(slot) => {
            let Some(left) = world
                .get::<MainInventory>(player)
                .and_then(|inv| inv.0.item(slot))
                .map(|s| s.grow(-1))
            else {
                return;
            };
            if let Some(mut inv) = world.get_mut::<MainInventory>(player) {
                let _ = inv.0.set_item(slot, left.clone());
            }
            crate::server::game::send_slot(world, player, slot, &left);
        }
    }
}

fn sound(world: &World, player: Entity, name: &str) {
    if let Some(at) = super::swing_sound_at(world, player) {
        crate::entity::mob::net::sound::play_level_sound(world, Some(player), at, name, -1);
    }
}

/// The sound of `player` letting something fly: heard with it, a tick later.
fn shot_sound(world: &mut World, player: Entity, name: &str) {
    if let Some(at) = super::swing_sound_at(world, player) {
        crate::entity::mob::net::sound::queue_synced_sound(world, Some(player), at, name, -1);
    }
}

/// The arrow a crossbow holds, if loaded.
pub(crate) fn charged(stack: &ItemStack) -> bool {
    item_tag(stack).is_some_and(|tag| tag.0.contains_key(CHARGED_ITEM))
}

/// The data value of the arrow a loaded crossbow holds; 0 (plain) for one no
/// arrow has, which only edited NBT can hold.
fn charged_aux(stack: &ItemStack) -> i16 {
    match charged_item(stack).and_then(|mut arrow| arrow.0.remove("Damage")) {
        Some(NBTTag::Short(aux)) => tipped(aux.0).map_or(0, i16::from),
        _ => 0,
    }
}

/// The compound of the item a loaded crossbow holds.
fn charged_item(stack: &ItemStack) -> Option<tag::Compound> {
    match item_tag(stack)?.0.remove(CHARGED_ITEM) {
        Some(NBTTag::Compound(item)) => Some(item),
        _ => None,
    }
}

/// What the rocket a crossbow is loaded with carries, `Some(None)` for one
/// without fireworks data; `None` when it holds no rocket.
fn charged_rocket(stack: &ItemStack) -> Option<Option<Fireworks>> {
    let item = charged_item(stack)?;
    let is_rocket = matches!(item.0.get("Name"), Some(NBTTag::String(name)) if name.0 == ROCKET);
    is_rocket.then(|| match item.0.get("tag") {
        Some(NBTTag::Compound(user)) => Fireworks::in_tag(user),
        _ => None,
    })
}

/// `stack` with an arrow of data value `arrow` stored as its `chargedItem`,
/// or without one.
pub(crate) fn with_charge(stack: &ItemStack, arrow: Option<i16>) -> ItemStack {
    let arrow = arrow.map(|aux| {
        let mut arrow = std::collections::HashMap::new();
        arrow.insert("Count".to_owned(), NBTTag::Byte(tag::Byte(1)));
        arrow.insert("Damage".to_owned(), NBTTag::Short(tag::Short(aux)));
        arrow.insert(
            "Name".to_owned(),
            NBTTag::String(tag::String(ARROW.to_owned())),
        );
        arrow.insert("WasPickedUp".to_owned(), NBTTag::Byte(tag::Byte(0)));
        tag::Compound(arrow)
    });
    with_charged_item(stack, arrow)
}

/// `stack` with the item compound `item` stored as its `chargedItem`, or
/// without one.
fn with_charged_item(stack: &ItemStack, item: Option<tag::Compound>) -> ItemStack {
    let mut compound = item_tag(stack).unwrap_or_default();
    match item {
        Some(item) => {
            compound
                .0
                .insert(CHARGED_ITEM.to_owned(), NBTTag::Compound(item));
        }
        None => {
            compound.0.remove(CHARGED_ITEM);
        }
    }
    with_item_tag(stack, compound)
}

/// An air use of a bow, crossbow or trident.
pub fn use_drawn(
    world: &mut World,
    player: Entity,
    slot: u8,
    stack: &ItemStack,
    drawn: Drawn,
    using: Option<ItemUsing>,
) {
    if using.is_some() {
        return;
    }
    let Some(entry) = stack.item() else {
        return;
    };
    if drawn == Drawn::Crossbow && charged(stack) {
        fire_crossbow(world, player, slot, stack);
        return;
    }
    let ready = if drawn == Drawn::Trident {
        trident::may_draw(world, player, stack)
    } else {
        creative(world, player)
            || find_arrow(world, player).is_some()
            || (drawn == Drawn::Crossbow && rocket_in_offhand(world, player).is_some())
    };
    if !ready {
        return;
    }
    start_using(world, player, slot, entry.id);
}

/// Letting go of a drawn bow or trident (a crossbow just stops charging).
pub fn release_drawn(
    world: &mut World,
    player: Entity,
    slot: u8,
    stack: &ItemStack,
    drawn: Drawn,
    using: Option<ItemUsing>,
) {
    let Some(using) = using else {
        return;
    };
    let ticks = used_ticks(world, &using);
    stop_using(world, player);
    match drawn {
        Drawn::Bow => shoot_bow(world, player, slot, stack, ticks),
        Drawn::Trident => {
            if let Some(name) = trident::release(world, player, slot, stack, ticks) {
                shot_sound(world, player, name);
            }
        }
        Drawn::Crossbow => {}
    }
}

/// Let go of the trident `player` draws, as its own release does, also when it has
/// another slot in hand by now.
pub(crate) fn let_go_of_trident(world: &mut World, player: Entity) {
    let Some(using) = world.get::<ItemUsing>(player).copied() else {
        return;
    };
    let drawn = world
        .get::<MainInventory>(player)
        .and_then(|main| main.0.item(usize::from(using.slot)).cloned())
        .filter(|stack| stack.item_id() == trident::TRIDENT);
    if let Some(stack) = drawn {
        release_drawn(
            world,
            player,
            using.slot,
            &stack,
            Drawn::Trident,
            Some(using),
        );
    }
}

/// Bow power after `ticks` of drawing: `(f² + 2f) / 3` for `f` seconds,
/// at most 1; `None` below 0.1 (no shot).
pub fn bow_power(ticks: u64) -> Option<f64> {
    let f = ticks as f64 / 20.0;
    let power = ((f * f + 2.0 * f) / 3.0).min(1.0);
    (power >= 0.1).then_some(power)
}

fn shoot_bow(world: &mut World, player: Entity, slot: u8, stack: &ItemStack, ticks: u64) {
    let Some(power) = bow_power(ticks) else {
        return;
    };
    let creative = creative(world, player);
    let ammo = find_arrow(world, player);
    if ammo.is_none() && !creative {
        return;
    }
    let aux = ammo.map_or(0, |(_, aux)| aux);
    let infinity = aux == 0 && stack.enchantment_level(Enchantment::Infinity) > 0;
    let returned = (!creative && !infinity)
        .then(|| returned_arrow(world, aux))
        .flatten();
    let spec = LaunchSpec {
        speed: Some(power * BOW_SPEED),
        inaccuracy: 1.0,
        critical: power >= 1.0,
        item: returned,
        potion: tipped(aux),
        enchants: ArrowEnchants::of(stack),
        throw_sound: false,
        ..LaunchSpec::default()
    };
    if let Err(error) = launch_with(world, player, ActorType::Arrow, None, spec) {
        tracing::warn!(%error, "Shooting an arrow failed");
        return;
    }
    if let (Some((ammo, _)), false, false) = (ammo, creative, infinity) {
        take_arrow(world, player, ammo);
    }
    let _ = slot;
    wear_held(world, player, 1);
    shot_sound(world, player, "bow");
}

/// Ticks `crossbow` takes to load: [`CROSSBOW_LOAD_TICKS`] less Quick
/// Charge's.
pub fn load_ticks(crossbow: &ItemStack) -> u64 {
    CROSSBOW_LOAD_TICKS
        - QUICK_CHARGE_TICKS * u64::from(crossbow.enchantment_level(Enchantment::QuickCharge))
}

/// System step (from `tick_using`): crossbow loading sounds and, once its
/// [`load_ticks`] have passed, loading the arrow. BDS 1.26.51 sounds at 5 and
/// 15 of the 25 ticks; a shorter loading keeps those shares (unmeasured, as
/// are its own sounds' names).
pub fn tick_crossbow(
    world: &mut World,
    player: Entity,
    slot: u8,
    stack: &ItemStack,
    using: &ItemUsing,
) {
    let ticks = used_ticks(world, using);
    if let Some(name) = loading_sound(stack, ticks) {
        sound(world, player, name);
    }
    if ticks >= load_ticks(stack) {
        load_crossbow(world, player, slot, stack);
    }
}

/// The sound `crossbow` makes once it has been loading for `ticks`.
pub(crate) fn loading_sound(crossbow: &ItemStack, ticks: u64) -> Option<&'static str> {
    let full = load_ticks(crossbow);
    let [start, middle, end] = if full < CROSSBOW_LOAD_TICKS {
        [
            "crossbow.quick_charge.start",
            "crossbow.quick_charge.middle",
            "crossbow.quick_charge.end",
        ]
    } else {
        [
            "crossbow.loading.start",
            "crossbow.loading.middle",
            "crossbow.loading.end",
        ]
    };
    if ticks >= full {
        Some(end)
    } else if ticks == full / 5 {
        Some(start)
    } else if ticks == full * 3 / 5 {
        Some(middle)
    } else {
        None
    }
}

fn load_crossbow(world: &mut World, player: Entity, slot: u8, stack: &ItemStack) {
    stop_using(world, player);
    let creative = creative(world, player);
    let loaded = if let Some(rocket) = rocket_in_offhand(world, player) {
        if !creative {
            take_arrow(world, player, Ammo::Offhand);
        }
        with_charged_item(stack, Some(item_to_nbt(&rocket)))
    } else {
        let ammo = find_arrow(world, player);
        match ammo {
            Some((ammo, _)) if !creative => take_arrow(world, player, ammo),
            None if !creative => return,
            _ => {}
        }
        with_charge(stack, Some(ammo.map_or(0, |(_, aux)| aux)))
    };
    set_slot(world, player, slot, loaded);
    crate::entity::mob::combat::send_actor_event(
        world,
        player,
        jolyne::valentine::types::EnumsActorEvent::FinishedChargingItem,
        0,
    );
    if let Some(entry) = stack.item() {
        super::completed(world, player, entry.network_id(), super::UseMethod::None);
    }
}

/// The degrees each arrow of `crossbow`'s shot is turned by.
pub(crate) fn shot_yaws(crossbow: &ItemStack) -> &'static [f32] {
    if crossbow.enchantment_level(Enchantment::Multishot) > 0 {
        &MULTISHOT_YAWS
    } else {
        &MULTISHOT_YAWS[..1]
    }
}

/// Shoot the rocket `crossbow` is loaded with, three with Multishot.
fn fire_rocket(
    world: &mut World,
    player: Entity,
    slot: u8,
    crossbow: &ItemStack,
    fireworks: Option<&Fireworks>,
) {
    let flown = shot_yaws(crossbow)
        .iter()
        .take_while(|yaw| firework::shoot(world, player, fireworks, **yaw))
        .count();
    if flown == 0 {
        return;
    }
    set_slot(world, player, slot, with_charge(crossbow, None));
    wear_held(world, player, ROCKET_WEAR * flown as i32);
    shot_sound(world, player, "crossbow.shoot");
}

fn fire_crossbow(world: &mut World, player: Entity, slot: u8, stack: &ItemStack) {
    if let Some(fireworks) = charged_rocket(stack) {
        fire_rocket(world, player, slot, stack, fireworks.as_ref());
        return;
    }
    let aux = charged_aux(stack);
    let returned = (!creative(world, player))
        .then(|| returned_arrow(world, aux))
        .flatten();
    let yaws = shot_yaws(stack);
    let spec = LaunchSpec {
        speed: Some(CROSSBOW_SPEED),
        inaccuracy: 1.0,
        critical: true,
        potion: tipped(aux),
        enchants: ArrowEnchants::of(stack),
        throw_sound: false,
        ..LaunchSpec::default()
    };
    for (index, &yaw) in yaws.iter().enumerate() {
        let spec = LaunchSpec {
            yaw,
            item: returned.clone().filter(|_| index == 0),
            ..spec.clone()
        };
        if let Err(error) = launch_with(world, player, ActorType::Arrow, None, spec) {
            tracing::warn!(%error, "Firing a crossbow failed");
            // An arrow that already flew has used the load up.
            if index == 0 {
                return;
            }
            break;
        }
    }
    set_slot(world, player, slot, with_charge(stack, None));
    wear_held(world, player, yaws.len() as i32);
    shot_sound(world, player, "crossbow.shoot");
}

/// What `tick_using` does for a drawn item each tick.
pub fn tick_drawn(world: &mut World, player: Entity, drawn: Drawn, using: &ItemUsing) {
    let Some((slot, stack)) = held(world, player).filter(|_| drawn != Drawn::Bow) else {
        return;
    };
    if drawn == Drawn::Trident {
        let ticks = used_ticks(world, using);
        trident::drawing(world, player, &stack, ticks);
    } else {
        tick_crossbow(world, player, slot, &stack, using);
    }
}

#[cfg(test)]
mod tests {
    use bevy_ecs::prelude::*;
    use glam::DVec3;

    use super::*;
    use crate::entity::components::{
        Health, HeldSlot, Player, PlayerInput, PlayerSession, PlayerState, Position, Rotation,
        RuntimeEntityId,
    };
    use crate::entity::mob::{SpawnCause, spawn_mob};
    use crate::entity::projectile::{ProjectileItem, Stuck};
    use crate::item::enchant::durability_damage;
    use crate::item::test_support::stack;
    use crate::server::game::item_use::{ItemUseQueue, UseRequest};
    use crate::server::game::{GameServer, ServerConfig};
    use crate::world::ChunkManager;
    use crate::world::chunk::{Chunk, blocks};
    use crate::world::ecs::{ChunkData, ChunkPosition, ChunkViewers};

    mod enchanted;
    mod fire;
    mod rocket;
    mod trident;

    struct Range {
        server: GameServer,
        player: Entity,
        _rx: tokio::sync::mpsc::Receiver<jolyne::valentine::McpePacket>,
    }

    /// A stone floor at y = 63 over chunk (0, 0) and a survival player at
    /// (4.5, 64, 2.5) looking south (+z) with `hotbar`.
    fn range(hotbar: &[(&str, u8)]) -> Range {
        let mut server = GameServer::with_config(ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..ServerConfig::default()
        });
        let world = server.ecs.world_mut();
        world.insert_resource(crate::entity::EntityRandom::seeded(5));
        let mut column = Chunk::new(0, 0);
        for x in 0..16 {
            for z in 0..16 {
                column.set_block(x, 63, z, *blocks::STONE);
            }
        }
        let chunk = world.spawn(ChunkData::new(column)).id();
        world
            .resource_mut::<ChunkManager>()
            .insert(ChunkPosition::new(0, 0), chunk);
        let (tx, rx) = tokio::sync::mpsc::channel(1 << 16);
        let mut main = MainInventory::default();
        for (slot, (name, count)) in hotbar.iter().enumerate() {
            main.0.set_item(slot, stack(name, *count)).unwrap();
        }
        let player = world
            .spawn((
                Player,
                Position(DVec3::new(
                    4.5,
                    64.0 + crate::entity::PLAYER_EYE_HEIGHT,
                    2.5,
                )),
                Rotation::default(),
                GameMode::Survival,
                main,
                OffhandSlot::default(),
                HeldSlot(0),
                Health::default(),
                PlayerInput::default(),
                PlayerState::default(),
                RuntimeEntityId(1),
                PlayerSession::new(1, "archer".into(), None, None, tx),
            ))
            .id();
        let mut viewers = ChunkViewers::default();
        viewers.insert(player);
        world.entity_mut(chunk).insert(viewers);
        Range {
            server,
            player,
            _rx: rx,
        }
    }

    impl Range {
        fn world(&mut self) -> &mut World {
            self.server.ecs.world_mut()
        }

        fn send(&mut self, request: UseRequest) {
            let player = self.player;
            self.world()
                .resource_mut::<ItemUseQueue>()
                .0
                .push((player, request));
            self.server.tick();
        }

        fn ticks(&mut self, n: usize) {
            for _ in 0..n {
                self.server.tick();
            }
        }

        fn slot(&mut self, slot: usize) -> ItemStack {
            let player = self.player;
            self.world()
                .get::<MainInventory>(player)
                .unwrap()
                .0
                .item(slot)
                .unwrap()
                .clone()
        }

        fn cow(&mut self, feet: DVec3) -> Entity {
            let world = self.world();
            loop {
                let cow =
                    spawn_mob(world, "minecraft:cow", feet, 0.0, SpawnCause::Spawned).unwrap();
                if world
                    .get::<crate::entity::mob::components::LootConfig>(cow)
                    .is_some()
                {
                    break cow;
                }
                world.despawn(cow);
            }
        }
    }

    #[test]
    fn a_drawn_bow_shoots_an_arrow_that_hurts_a_cow() {
        let mut r = range(&[("minecraft:bow", 1), ("minecraft:arrow", 8)]);
        // At the middle of a cow that stands still: level, the arrow passes
        // just over its back.
        let player = r.player;
        r.world().get_mut::<Rotation>(player).unwrap().pitch = 6.0;
        let cow = r.cow(DVec3::new(4.5, 64.0, 9.5));
        r.world()
            .entity_mut(cow)
            .remove::<crate::entity::mob::ai::MobBrain>();
        r.ticks(1);
        r.send(UseRequest::UseAir);
        r.ticks(24);
        r.send(UseRequest::Release);
        assert_eq!(durability_damage(&r.slot(0)), 1, "the bow wears");
        assert_eq!(r.slot(1).count, 7, "one arrow is used up");
        r.ticks(10);
        let health = r.world().get::<Health>(cow).map_or(0.0, |h| h.current);
        assert!(health < 10.0, "cow health {health}");
    }

    #[test]
    fn a_bow_without_arrows_does_not_draw() {
        let mut r = range(&[("minecraft:bow", 1)]);
        r.send(UseRequest::UseAir);
        let player = r.player;
        assert!(r.world().get::<ItemUsing>(player).is_none());
    }

    #[test]
    fn arrows_stick_in_the_ground_and_come_back() {
        let mut r = range(&[("minecraft:bow", 1), ("minecraft:arrow", 2)]);
        let player = r.player;
        // Look down at the floor a few blocks in front.
        r.world().get_mut::<Rotation>(player).unwrap().pitch = 30.0;
        r.send(UseRequest::UseAir);
        r.ticks(24);
        r.send(UseRequest::Release);
        r.ticks(20);
        let stuck: Vec<DVec3> = r
            .world()
            .query_filtered::<&Position, (With<Stuck>, With<ProjectileItem>)>()
            .iter(r.world())
            .map(|p| p.0)
            .collect();
        assert_eq!(stuck.len(), 1, "one stuck arrow");
        assert_eq!(r.slot(1).count, 1);
        // It stays where it met the floor top.
        assert!((stuck[0].y - 64.0).abs() < 1e-9, "{}", stuck[0]);
        // Walk onto it.
        let at = stuck[0];
        r.world().get_mut::<Position>(player).unwrap().0 =
            at + DVec3::new(0.0, crate::entity::PLAYER_EYE_HEIGHT, 0.0);
        r.ticks(1);
        assert_eq!(r.slot(1).count, 2, "the arrow is picked up");
    }

    #[test]
    fn crossbows_load_after_25_ticks_then_fire() {
        let mut r = range(&[("minecraft:crossbow", 1), ("minecraft:arrow", 3)]);
        r.send(UseRequest::UseAir);
        r.ticks(23);
        assert!(!charged(&r.slot(0)));
        r.ticks(2);
        assert!(charged(&r.slot(0)), "loaded at 25 ticks");
        assert_eq!(r.slot(1).count, 2);
        r.send(UseRequest::UseAir);
        assert!(!charged(&r.slot(0)));
        assert_eq!(durability_damage(&r.slot(0)), 1);
        let arrows = r
            .world()
            .query_filtered::<&crate::entity::projectile::ProjectileFlight, ()>()
            .iter(r.world())
            .filter(|f| f.critical)
            .count();
        assert_eq!(arrows, 1);
    }

    #[test]
    fn snowballs_are_thrown() {
        let mut r = range(&[("minecraft:snowball", 4)]);
        r.send(UseRequest::UseAir);
        assert_eq!(r.slot(0).count, 3);
        let kinds: Vec<_> = r
            .world()
            .query::<&crate::entity::mob::MobKind>()
            .iter(r.world())
            .map(|k| k.0.identifier.to_string())
            .collect();
        assert!(
            kinds.contains(&"minecraft:snowball".to_owned()),
            "{kinds:?}"
        );
    }

    #[test]
    fn bow_power_follows_the_draw_curve() {
        assert_eq!(bow_power(1), None);
        assert!((bow_power(10).unwrap() - (0.25 + 1.0) / 3.0).abs() < 1e-9);
        assert_eq!(bow_power(20), Some(1.0));
        assert_eq!(bow_power(24), Some(1.0));
    }

    #[test]
    fn crossbow_charge_round_trips_through_the_item_tag() {
        let crossbow = crate::item::test_support::stack("minecraft:crossbow", 1);
        assert!(!charged(&crossbow));
        let loaded = with_charge(&crossbow, Some(26));
        assert!(charged(&loaded));
        assert_eq!(charged_aux(&loaded), 26);
        assert!(!charged(&with_charge(&loaded, None)));
    }
}
