//! Using the held item in the air: eating, drinking, throwing, fishing, bows,
//! crossbows, tridents and opening a book and quill for writing.
//!
//! The client starts using an item with an `ItemUse` transaction of action
//! `Use` (click air). Like BDS 1.26.51 (capture `item-use-20261029`), the
//! server finishes eating and drinking by itself once the item's use
//! duration has passed in server ticks; an `ItemRelease` of action `Use`
//! (consume) finishes it at once, even early, and `Release` or selecting
//! another hotbar slot cancels it. The item is always the one the server
//! has in the selected hotbar slot; the client's item description is not
//! trusted.

mod bundle;
pub mod fish_bucket;
pub mod fishing;
pub mod food;
pub mod on_block;
pub mod ranged;
pub mod shield;
pub mod totem;

use bevy_ecs::prelude::*;
use jolyne::valentine::types::ActorRuntimeId;
use jolyne::valentine::{CompletedUsingItemPacket, McpePacket};

use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::entity::components::{
    GameMode, Health, HeldSlot, MainInventory, PlayerSession, Position, RuntimeEntityId,
};
use crate::item::ItemStack;
use crate::network::outbound::SharedPacket;

const DRAGON_BREATH: &str = "minecraft:dragon_breath";

/// An air-use packet of one player, in arrival order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UseRequest {
    /// `ItemUse` action `Use`: start using, or finish eating.
    UseAir,
    /// The same with the block place and face its packet names, as every client's does.
    UseAirNaming { place: glam::IVec3, face: u8 },
    /// `ItemRelease` action `Release`: let go of a drawn bow or trident.
    Release,
    /// `ItemRelease` action `Use` (consume).
    Consume,
    /// `ItemUse` action `UseAsAttack`: the held item attacks by itself and
    /// hits nothing (a spear's jab).
    AttackAir,
    /// The `MissedSwing` input flag: an arm swing that hit nothing.
    MissedSwing,
}

/// Air-use packets waiting for [`apply_item_use`].
#[derive(Resource, Debug, Default)]
pub struct ItemUseQueue(pub Vec<(Entity, UseRequest)>);

/// The item a player is using (eating, drawing, charging).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct ItemUsing {
    /// Hotbar slot of the used item.
    pub slot: u8,
    /// Registry id of the used item.
    pub item: u32,
    /// Server tick using started.
    pub since: u64,
}

/// What `UseAir` does with an item.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UseKind {
    Consume(food::Consumable),
    Draw(ranged::Drawn),
    Throw,
    /// Open a book and quill for `BookEdit` ([`super::books::open`]).
    OpenBook,
    /// A signed book, which the client opens itself ([`super::books::read`]).
    ReadBook,
    /// Held while the button is down (`minecraft:use_modifiers` on an item
    /// that is not eaten: the spears; the spyglass). BDS 1.26.51 sets the
    /// using flag at the use and clears it at the release (spear and
    /// item-use captures).
    Hold,
    /// The goat horn: [`play_horn`].
    Instrument,
    /// A firework rocket: pushes a glide (`entity::projectile::firework`).
    Rocket,
    /// An eye of ender: `entity::projectile::eye`.
    EnderEye,
    /// The fishing rod: cast the hook, or reel it in ([`fishing::use_rod`]).
    Fish,
    /// A bundle: throw what went in last ([`bundle::empty`]).
    Empty,
    /// An empty map: `maps::start`.
    EmptyMap,
    /// An empty bottle: fill it from a dragon's breath
    /// (`entity::projectile::cloud`).
    Bottle,
}

/// How an item is used in the air, from its data.
pub fn use_kind(stack: &ItemStack, books: &super::books::BookItems) -> Option<UseKind> {
    if books.is_writable(stack) {
        return Some(UseKind::OpenBook);
    }
    if books.is_written(stack) {
        return Some(UseKind::ReadBook);
    }
    let entry = stack.item()?;
    if let Some(consumable) = food::consumable(entry) {
        return Some(UseKind::Consume(consumable));
    }
    if let Some(drawn) = ranged::drawn(entry.identifier()) {
        return Some(UseKind::Draw(drawn));
    }
    if ranged::thrown(entry.identifier()).is_some()
        || crate::entity::projectile::thrown_by_pack_item(entry).is_some()
    {
        return Some(UseKind::Throw);
    }
    match entry.identifier() {
        "minecraft:firework_rocket" => return Some(UseKind::Rocket),
        "minecraft:ender_eye" => return Some(UseKind::EnderEye),
        "minecraft:empty_map" => return Some(UseKind::EmptyMap),
        "minecraft:glass_bottle" => return Some(UseKind::Bottle),
        _ => {}
    }
    if crate::item::bundle::is_bundle(stack) {
        return Some(UseKind::Empty);
    }
    if fishing::is_rod(stack) {
        return Some(UseKind::Fish);
    }
    // The native use animation: 10 looks through a spyglass, 11 plays an
    // instrument.
    match entry.data().use_animation {
        10 => return Some(UseKind::Hold),
        11 => return Some(UseKind::Instrument),
        _ => {}
    }
    entry
        .components()
        .use_modifiers
        .is_some()
        .then_some(UseKind::Hold)
}

/// The selected hotbar slot and its stack.
pub fn held(world: &World, player: Entity) -> Option<(u8, ItemStack)> {
    let slot = world.get::<HeldSlot>(player)?.0;
    let stack = world
        .get::<MainInventory>(player)?
        .0
        .item(usize::from(slot))?
        .clone();
    (!stack.is_empty()).then_some((slot, stack))
}

/// Replace the stack in hotbar `slot` and tell the client.
pub fn set_slot(world: &mut World, player: Entity, slot: u8, stack: ItemStack) {
    let Some(stored) = world.get_mut::<MainInventory>(player).and_then(|mut inv| {
        inv.0.set_item(usize::from(slot), stack).ok()?;
        inv.0.item(usize::from(slot)).cloned()
    }) else {
        return;
    };
    super::send_slot(world, player, usize::from(slot), &stored);
}

/// Put `stack` into the player's inventory, dropping what does not fit at
/// the player's feet as a thrown item.
pub fn give_or_drop(world: &mut World, player: Entity, stack: ItemStack) {
    if stack.is_empty() {
        return;
    }
    let Some((before, leftover, after)) = world.get_mut::<MainInventory>(player).map(|mut inv| {
        let before = inv.0.slots().to_vec();
        let (_, leftover) = inv.0.add_item(stack.clone());
        (before, leftover, inv.0.slots().to_vec())
    }) else {
        return;
    };
    for (slot, (old, new)) in before.iter().zip(&after).enumerate() {
        if old != new {
            super::send_slot(world, player, slot, new);
        }
    }
    if !leftover.is_empty() {
        let thrower = crate::entity::item_drop::drop_thrower_id(world, player).map(|_| player);
        if let Some(feet) = world.get::<Position>(player).map(|p| p.0) {
            crate::entity::spawn_item_drop(world, feet, leftover, thrower);
        }
    }
}

/// Send `packet` to `players`.
pub fn send_to(world: &World, players: &[Entity], packet: &McpePacket) {
    let packet = SharedPacket::new(packet.clone());
    for viewer in players {
        if let Some(session) = world.get::<PlayerSession>(*viewer) {
            let _ = session.share(&packet);
        }
    }
}

/// The current server tick.
fn server_tick(world: &World) -> u64 {
    world
        .get_resource::<crate::ecs::resources::TickCounter>()
        .map_or(0, |t| t.current)
}

/// Whether a player may use items at all.
fn can_use(world: &World, player: Entity) -> bool {
    world
        .get::<GameMode>(player)
        .is_some_and(|mode| *mode != GameMode::Spectator)
        && world.get::<Health>(player).is_some_and(|h| !h.is_dead())
}

/// Tell the player and the players near it that it started or stopped
/// using an item: the flag word with `USINGITEM` (BDS sends it to the user
/// too; capture `item-use-20261029`), through the player's actor data.
fn broadcast_using(world: &mut World, player: Entity) {
    crate::entity::player_life::actor_data::send_changes(
        world,
        player,
        crate::entity::player_life::actor_data::Keys::All,
    );
}

/// Start using the held item.
pub fn start_using(world: &mut World, player: Entity, slot: u8, item: u32) {
    let since = server_tick(world);
    world
        .entity_mut(player)
        .insert(ItemUsing { slot, item, since });
    broadcast_using(world, player);
}

/// Stop using whatever the player uses.
pub fn stop_using(world: &mut World, player: Entity) {
    if world.entity_mut(player).take::<ItemUsing>().is_some() {
        crate::entity::projectile::trident::disarm(world, player);
        broadcast_using(world, player);
    }
}

/// Server ticks since the player started using the current item.
pub fn used_ticks(world: &World, using: &ItemUsing) -> u64 {
    server_tick(world).saturating_sub(using.since)
}

/// `CompletedUsingItem` methods BDS sends (capture `item-use-20261029`):
/// 1 for food, 3 for potions and ominous bottles, and -1 for the milk
/// bucket and crossbow charging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum UseMethod {
    None = -1,
    Eat = 1,
    Drink = 3,
}

/// Tell the player's client the item use finished.
pub fn completed(world: &World, player: Entity, network_id: i32, method: UseMethod) {
    if let (Some(session), Ok(item_id)) = (
        world.get::<PlayerSession>(player),
        i16::try_from(network_id),
    ) {
        let _ = session.send(McpePacket::from(CompletedUsingItemPacket {
            item_id,
            item_use_method: method as i32,
        }));
    }
}

/// System (exclusive, `PacketApplySet`): handle queued air uses in order.
pub fn apply_item_use(world: &mut World) {
    let requests = std::mem::take(&mut world.get_resource_or_init::<ItemUseQueue>().0);
    for (player, request) in requests {
        if !can_use(world, player) {
            stop_using(world, player);
            continue;
        }
        let (request, named) = match request {
            UseRequest::UseAirNaming { place, face } => (UseRequest::UseAir, Some((place, face))),
            other => (other, None),
        };
        if let Some(mut events) = world.get_resource_mut::<EventBuffer>()
            && request == UseRequest::UseAir
        {
            events.push(ServerEvent::PlayerItemUse { entity: player });
        }
        handle(world, player, request, named);
    }
}

fn handle(
    world: &mut World,
    player: Entity,
    request: UseRequest,
    named: Option<(glam::IVec3, u8)>,
) {
    let held = held(world, player);
    match request {
        UseRequest::AttackAir => return attack_air(world, player, held.map(|(_, stack)| stack)),
        UseRequest::MissedSwing => {
            return missed_swing(world, player, held.map(|(_, stack)| stack));
        }
        _ => {}
    }
    let Some((slot, stack)) = held else {
        stop_using(world, player);
        return;
    };
    let Some(item) = stack.item().map(|entry| entry.id) else {
        return;
    };
    // Switching items abandons what was being used.
    let using = world
        .get::<ItemUsing>(player)
        .copied()
        .filter(|using| using.slot == slot && using.item == item);
    if using.is_none() {
        stop_using(world, player);
    }
    let kind = use_kind(&stack, world.resource::<super::books::BookItems>());
    match (kind, request, using) {
        (Some(UseKind::Consume(consumable)), UseRequest::UseAir, None) => {
            food::start(world, player, slot, &stack, consumable)
        }
        // Already eating: BDS finishes on its own.
        (Some(UseKind::Consume(_)), UseRequest::UseAir, Some(_)) => {}
        // BDS honours an early consume and finishes at once.
        (Some(UseKind::Consume(consumable)), UseRequest::Consume, Some(_)) => {
            food::finish(world, player, slot, &stack, consumable.kind)
        }
        (Some(UseKind::Draw(drawn)), UseRequest::UseAir, using) => {
            ranged::use_drawn(world, player, slot, &stack, drawn, using)
        }
        (Some(UseKind::Draw(drawn)), UseRequest::Release, using) => {
            ranged::release_drawn(world, player, slot, &stack, drawn, using)
        }
        (Some(UseKind::Throw), UseRequest::UseAir, _) => ranged::throw(world, player),
        (Some(UseKind::Fish), UseRequest::UseAir, _) => fishing::use_rod(world, player, &stack),
        (Some(UseKind::Empty), UseRequest::UseAir, _) => bundle::empty(world, player, slot, &stack),
        (Some(UseKind::EmptyMap), UseRequest::UseAir, _) => {
            super::maps::start(world, player, slot, &stack)
        }
        (Some(UseKind::ReadBook), UseRequest::UseAir, _) => super::books::read(world, player),
        (Some(UseKind::OpenBook), UseRequest::UseAir, _) => {
            super::books::open(world, player, slot, &stack, named)
        }
        (Some(UseKind::Hold), UseRequest::UseAir, None) => {
            if let Some(entry) = stack.item() {
                start_using(world, player, slot, entry.id);
            }
        }
        (Some(UseKind::Hold), UseRequest::UseAir, Some(_)) => {}
        (Some(UseKind::Instrument), UseRequest::UseAir, None) => {
            play_horn(world, player, slot, &stack)
        }
        (Some(UseKind::Instrument), UseRequest::UseAir, Some(_)) => {}
        (Some(UseKind::Rocket), UseRequest::UseAir, _) => {
            if crate::entity::projectile::firework::launch_from_hand(world, player, &stack) {
                use_up_one(world, player, slot, &stack);
            }
        }
        (Some(UseKind::EnderEye), UseRequest::UseAir, _) => {
            if crate::entity::projectile::eye::throw(world, player, &stack) {
                use_up_one(world, player, slot, &stack);
            }
        }
        (Some(UseKind::Bottle), UseRequest::UseAir, _) => {
            if crate::entity::projectile::cloud::bottle(world, player)
                && let Some(breath) = super::world_stack(world, DRAGON_BREATH, 1)
            {
                use_up_one(world, player, slot, &stack);
                give_or_drop(world, player, breath);
            }
        }
        (_, UseRequest::Release | UseRequest::Consume, _) => stop_using(world, player),
        // The carrot on a stick does nothing but boost a mount.
        (None, UseRequest::UseAir, _) => crate::entity::riding::steer::boost(world, player),
        // Answered above, and the place taken off in `apply_item_use`.
        (
            _,
            UseRequest::AttackAir | UseRequest::MissedSwing | UseRequest::UseAirNaming { .. },
            _,
        ) => {}
    }
}

/// Use up one item of `stack` in hotbar `slot`, outside creative.
fn use_up_one(world: &mut World, player: Entity, slot: u8, stack: &ItemStack) {
    if world.get::<GameMode>(player) != Some(&GameMode::Creative) {
        set_slot(world, player, slot, stack.grow(-1));
    }
}

/// The goat horn's cooldown: category `minecraft:goat_horn`, 140 ticks (BDS
/// 1.26.51 item-use capture).
fn horn_cooldown() -> crate::item::cooldown::Cooldown {
    crate::item::cooldown::Cooldown {
        category: "minecraft:goat_horn".into(),
        ticks: 140,
        attack: false,
    }
}

/// Play the held goat horn. Measured on BDS 1.26.51 (item-use capture, horns
/// 0-7): outside its cooldown it starts the cooldown, sets the using flag
/// (cleared at the release) and plays `horn_call<data>` 0.1 below the eyes;
/// inside the cooldown nothing happens.
fn play_horn(world: &mut World, player: Entity, slot: u8, stack: &ItemStack) {
    let cooldown = horn_cooldown();
    if crate::item::cooldown::cooling(world, player, &cooldown.category) {
        return;
    }
    let Some(entry) = stack.item() else {
        return;
    };
    crate::item::cooldown::start(world, player, &cooldown);
    start_using(world, player, slot, entry.id);
    super::vibration::by_actor(world, player, super::vibration::GameEvent::InstrumentPlay);
    if let Some(eye) = world.get::<Position>(player).map(|p| p.0) {
        crate::entity::mob::net::sound::play_level_sound(
            world,
            Some(player),
            eye - glam::DVec3::new(0.0, 0.1, 0.0),
            &format!("horn_call{}", stack.damage.max(0)),
            -1,
        );
    }
}

/// Feet + 0.9: where BDS plays a player's swing and shooting sounds.
pub fn swing_sound_at(world: &World, player: Entity) -> Option<glam::DVec3> {
    world.get::<Position>(player).map(|p| {
        p.0 - glam::DVec3::new(0.0, crate::entity::item_drop::PLAYER_EYE_HEIGHT - 0.9, 0.0)
    })
}

/// The `swing_sounds` miss sound of an item, if its document has one.
fn miss_sound(stack: Option<&ItemStack>) -> Option<String> {
    stack?
        .item()?
        .components()
        .swing_sounds
        .as_ref()?
        .attack_miss
        .clone()
}

/// A jab that hit nothing (`UseAsAttack`). Measured on BDS 1.26.51 (spear
/// capture): an item with an attack cooldown starts it and plays its miss
/// sound, unless the cooldown runs, when nothing happens; any other item
/// (a sword, the empty hand) does nothing.
fn attack_air(world: &mut World, player: Entity, stack: Option<ItemStack>) {
    let Some(cooldown) = stack
        .as_ref()
        .and_then(ItemStack::item)
        .and_then(crate::item::cooldown::cooldown)
        .filter(|cooldown| cooldown.attack)
    else {
        return;
    };
    if crate::item::cooldown::cooling(world, player, &cooldown.category) {
        return;
    }
    crate::item::cooldown::start(world, player, &cooldown);
    if let Some(stack) = &stack {
        crate::entity::mob::combat::spear::lunge(world, player, stack);
    }
    if let (Some(sound), Some(at)) = (miss_sound(stack.as_ref()), swing_sound_at(world, player)) {
        crate::entity::mob::net::sound::play_level_sound(world, Some(player), at, &sound, -1);
    }
}

/// A missed swing. Measured on BDS 1.26.51 (spear capture): the `MissedSwing`
/// input flag, not the `Animate` swing, plays the held item's `swing_sounds`
/// miss sound, or `attack.nodamage` for an item without one and for the empty
/// hand, at the player's feet + 0.9; it starts no cooldown.
fn missed_swing(world: &mut World, player: Entity, stack: Option<ItemStack>) {
    let sound = miss_sound(stack.as_ref()).unwrap_or_else(|| "attack.nodamage".to_owned());
    if let Some(at) = swing_sound_at(world, player) {
        crate::entity::mob::net::sound::play_level_sound(world, Some(player), at, &sound, -1);
    }
}

/// `MovePlayer` teleport causes (protocol constants).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum TeleportCause {
    /// No cause of its own: a rider put beside its mount.
    Dismount = 0,
    Projectile = 1,
    ChorusFruit = 2,
    /// Through an End gateway, which BDS 1.26.51 sends without a cause.
    Gateway = -1,
}

impl TeleportCause {
    /// The actor type `MovePlayer` names as the source, as Bedrock numbers
    /// them: a landing pearl's own (BDS 1.26.51
    /// `testdata/bds-ender-pearl.jsonl`), else the player's.
    const fn source_actor_type(self) -> i32 {
        match self {
            Self::Projectile => 4_194_391,
            Self::Dismount | Self::ChorusFruit => 63,
            Self::Gateway => 0,
        }
    }

    const fn wire(self) -> i32 {
        match self {
            Self::Gateway => 0,
            _ => self as i32,
        }
    }
}

/// Move a player to `feet` and tell its client (teleport mode).
pub fn teleport(world: &mut World, player: Entity, feet: glam::DVec3, cause: TeleportCause) {
    // A teleport ends a ride and wakes a sleeper (`player_life::sleep`).
    crate::entity::riding::dismount(world, player, crate::entity::riding::Leave::Moved);
    crate::entity::player_life::sleep::wake(
        world,
        player,
        crate::entity::player_life::sleep::WakeCause::Moved,
    );
    use jolyne::valentine::types::{
        EnumsPlayerPositionModeComponentPositionMode, MovePlayerTeleportData, Vec2, Vec3,
    };
    let eye = feet + glam::DVec3::new(0.0, crate::entity::item_drop::PLAYER_EYE_HEIGHT, 0.0);
    let Some(rotation) = world
        .get::<crate::entity::components::Rotation>(player)
        .copied()
    else {
        return;
    };
    let Some(runtime_id) = world.get::<RuntimeEntityId>(player).map(|r| r.0) else {
        return;
    };
    if let Some(mut position) = world.get_mut::<Position>(player) {
        position.0 = eye;
    }
    if let Some(mut motion) =
        world.get_mut::<crate::entity::player_life::authority::PlayerMotion>(player)
    {
        motion.teleported(eye);
    }
    crate::entity::player_life::environment::end_fall(world, player);
    let packet = McpePacket::from(jolyne::valentine::MovePlayerPacket {
        player_runtime_id: ActorRuntimeId {
            actor_runtime_id: runtime_id as u64,
        },
        position: Vec3 {
            x: eye.x as f32,
            y: eye.y as f32,
            z: eye.z as f32,
        },
        rotation: Vec2 {
            x: rotation.pitch,
            y: rotation.yaw,
        },
        y_head_rotation: rotation.head_yaw,
        position_mode: EnumsPlayerPositionModeComponentPositionMode::Teleport,
        // A pearl lands its player on the ground (the same capture), and so does
        // a gateway.
        on_ground: matches!(cause, TeleportCause::Projectile | TeleportCause::Gateway),
        riding_runtime_id: ActorRuntimeId {
            actor_runtime_id: 0,
        },
        teleport_data: Some(MovePlayerTeleportData {
            teleportation_cause: cause.wire(),
            source_actor_type: cause.source_actor_type(),
        }),
        tick: crate::entity::components::input_tick_of(world, player),
    });
    // Other players follow through the regular position broadcast.
    send_to(world, &[player], &packet);
}

/// System (exclusive): finish eating and drinking whose use duration has
/// passed and drop uses whose item left the selected slot. What other players
/// see of the bites are those the eater's client reports
/// ([`super::client_packets::relay_eating`]).
pub fn tick_using(
    world: &mut World,
    users: &mut QueryState<(Entity, &ItemUsing)>,
    mut due: Local<Vec<(Entity, ItemUsing)>>,
) {
    due.extend(users.iter(world).map(|(entity, using)| (entity, *using)));
    for (player, using) in due.drain(..) {
        let current = held(world, player).filter(|(slot, stack)| {
            *slot == using.slot && stack.item().is_some_and(|e| e.id == using.item)
        });
        let Some((slot, stack)) = current else {
            stop_using(world, player);
            continue;
        };
        let consumable = match use_kind(&stack, world.resource::<super::books::BookItems>()) {
            Some(UseKind::Consume(consumable)) => consumable,
            Some(UseKind::Draw(drawn)) => {
                ranged::tick_drawn(world, player, drawn, &using);
                continue;
            }
            _ => continue,
        };
        if used_ticks(world, &using) >= u64::from(consumable.duration_ticks) {
            food::finish(world, player, slot, &stack, consumable.kind);
        }
    }
}

#[cfg(test)]
mod bucket_tests;
#[cfg(test)]
mod candle_tests;
#[cfg(test)]
mod drink_tests;
#[cfg(test)]
mod flint_tests;
#[cfg(test)]
mod food_tests;
#[cfg(test)]
mod pack_tests;
#[cfg(test)]
mod shield_totem_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod throw_tests;
#[cfg(test)]
mod thrown_tests;
#[cfg(test)]
mod tool_use_tests;
