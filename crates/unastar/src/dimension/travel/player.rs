//! Taking a player out of one world and putting it into another.
//!
//! A world hands out an entity of its own, so the player becomes another
//! entity, and its components move over one by one. Each is on one of two
//! lists: [`Carried`] goes along, [`stays_behind`] names what is about the old
//! place and is made anew. A component on neither would be lost without a
//! word: the test `every_component_has_a_place_in_a_journey` asks for a
//! decision about each one the crate defines, and [`check_left`] logs one that
//! is met all the same.

use std::any::TypeId;

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::exchange::{self, Arriving, Landing};
use super::{Arrival, Departing};
use crate::command::Operator;
use crate::command::exec::speed::PlayerSpeed;
use crate::command::exec::{CameraState, FogStack, FunctionSchedule, Kicked, UnlockedRecipes};
use crate::crafting::unlocks::RecipeWatch;
use crate::dimension::portal::end::{self, SeenCredits, WatchingCredits};
use crate::dimension::portal::{contact::PortalWait, link::come_out};
use crate::dimension::{ActorRef, Dimension, OnlinePlayers, within};
use crate::ecs::events::{ActionQueue, PluginAction};
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    ActorViewers, ArmourInventory, BreakingState, ChunkRadius, ContainerWindows, DamageImmunity,
    Effects, EnderChestInventory, Experience, GameMode, Health, HeldSlot, Hunger, InputLocks,
    LastBroadcastPosition, MainInventory, OffhandSlot, Player, PlayerInput, PlayerName,
    PlayerSession, PlayerState, PlayerUi, PlayerUuid, Position, Rotation, RuntimeEntityId,
    SpatialChunk, Tags,
};
use crate::entity::effects::{
    EffectFlags, EffectModifiers, EffectPhysics, EffectsChanged, GivenByItem, PendingInstant,
};
use crate::entity::mob::combat::HurtTimer;
use crate::entity::mob::combat::spear::Charging;
use crate::entity::mob::components::RideableConfig;
use crate::entity::mob::environment::exposure::Freezing;
use crate::entity::mob::life::pets::LastPetHit;
use crate::entity::mob::mounts::steer::Driving;
use crate::entity::mob::npc::dialogue::{self, OpenDialogue};
use crate::entity::mob::raid::omen::Looming;
use crate::entity::mob::state::{LastAttack, LastHurt, LastPlayerHit, StruckBy};
use crate::entity::player_life::actor_data::{ExplicitGameMode, PlayerActorData};
use crate::entity::player_life::anchor_spawn::{AnchorLost, AnchorPaid, AnchorSpawn};
use crate::entity::player_life::authority::PlayerMotion;
use crate::entity::player_life::breath::PlayerBreath;
use crate::entity::player_life::death::DeathMessageOverride;
use crate::entity::player_life::environment::{Burning, PlayerFall};
use crate::entity::player_life::hazards::Exposure;
use crate::entity::player_life::motion::{InWater, PlayerMoves};
use crate::entity::player_life::respawn::{
    PlayerSpawnPoint, RespawnQueue, WORLD_SPAWN_SEARCH, feet_block,
};
use crate::entity::player_life::spread::SpreadSpawn;
use crate::entity::player_life::submerged::Submerged;
use crate::entity::player_life::{Dead, respawn::WorldSpawn, sleep};
use crate::entity::projectile::trident::{RiptideReady, Spinning};
use crate::entity::projectile::wind::ThrownUp;
use crate::entity::riding::{self, requests::LooksAt, requests::RideText};
use crate::entity::spawning::insomnia::TimeSinceRest;
use crate::item::cooldown::ItemCooldowns;
use crate::protection::Violations;
use crate::server::game::appearance::equipment::{HandReport, ShownEquipment};
use crate::server::game::appearance::skin::{NextSkinChange, WaitingSkin};
use crate::server::game::attributes::{Absorption, SentAttributes};
use crate::server::game::books::{InteractText, OpenBook};
use crate::server::game::boots::LastStep;
use crate::server::game::client_packets::limits::RelayBudget;
use crate::server::game::client_packets::permissions::GivenAccess;
use crate::server::game::client_packets::screens::ScreenOptions;
use crate::server::game::current_structure::NextTold;
use crate::server::game::effects::SentVisibleEffects;
use crate::server::game::elytra::GlideTicks;
use crate::server::game::forms::OpenForms;
use crate::server::game::hunger::FoodTimer;
use crate::server::game::idle::LastActive;
use crate::server::game::item_use::fishing::CastHook;
use crate::server::game::item_use::{ItemUsing, shield::SneakTicks};
use crate::server::game::join::preload::WaitsForAreas;
use crate::server::game::locator::{self, LocatorBar};
use crate::server::game::lodestone::{Asked, Requests};
use crate::server::game::maps::MapViews;
use crate::server::game::packet_apply::PlayerPackets;
use crate::server::game::roster::RosterEntry;
use crate::server::game::sculk::shrieker::WardenWarning;
use crate::server::game::shown::Shown;
use crate::server::game::vibration::Dressed;
use crate::server::game::{
    FatalInventoryRequest, InputPace, MalformedInput, PlayerEnchanting, RequestIdAssignments,
    blocks, signs,
};
use crate::world::ecs::{
    AwaitingSpawnStatus, BlobCache, ChunkLoader, LastPublisherState, world_to_chunk_coords,
};
use crate::world::scoreboard::{PlayerUniqueId, SentScoreTag};

/// Lists the components a player takes along.
macro_rules! carried {
    ($($field:ident: $component:ty),* $(,)?) => {
        /// What a player takes along: everything it has of these.
        struct Carried {
            $($field: Option<$component>),*
        }

        impl Carried {
            fn take(player: &mut EntityWorldMut<'_>) -> Self {
                Self {
                    $($field: player.take()),*
                }
            }

            fn put(self, player: &mut EntityWorldMut<'_>) {
                $(if let Some(component) = self.$field {
                    player.insert(component);
                })*
            }
        }

        /// Their names.
        #[cfg(test)]
        pub(in crate::dimension) const CARRIED: &[&str] = &[$(stringify!($component)),*];
    };
}

carried! {
    // Who it is, and its connection.
    player: Player,
    name: PlayerName,
    uuid: PlayerUuid,
    session: PlayerSession,
    runtime_id: RuntimeEntityId,
    unique_id: PlayerUniqueId,
    roster_entry: RosterEntry,
    awaiting_spawn_status: AwaitingSpawnStatus,
    // What it may do. One truth, on the player: nothing is worked out again.
    operator: Operator,
    given_access: GivenAccess,
    relay_budget: RelayBudget,
    kicked: Kicked,
    last_active: LastActive,
    malformed_input: MalformedInput,
    input_pace: InputPace,
    packets: PlayerPackets,
    violations: Violations,
    fatal_request: FatalInventoryRequest,
    // How it lives.
    game_mode: GameMode,
    explicit_game_mode: ExplicitGameMode,
    state: PlayerState,
    input: PlayerInput,
    input_locks: InputLocks,
    speed: PlayerSpeed,
    rotation: Rotation,
    chunk_radius: ChunkRadius,
    health: Health,
    absorption: Absorption,
    hunger: Hunger,
    food_timer: FoodTimer,
    experience: Experience,
    breath: PlayerBreath,
    time_since_rest: TimeSinceRest,
    burning: Burning,
    freezing: Freezing,
    dead: Dead,
    hurt_timer: HurtTimer,
    damage_immunity: DamageImmunity,
    last_player_hit: LastPlayerHit,
    struck_by: StruckBy,
    effects: Effects,
    effect_modifiers: EffectModifiers,
    effect_physics: EffectPhysics,
    effect_flags: EffectFlags,
    effects_changed: EffectsChanged,
    pending_instant: PendingInstant,
    given_by_item: GivenByItem,
    spawn_point: PlayerSpawnPoint,
    anchor_spawn: AnchorSpawn,
    anchor_lost: AnchorLost,
    anchor_paid: AnchorPaid,
    spread_spawn: SpreadSpawn,
    warden_warning: WardenWarning,
    looming: Looming,
    seen_credits: SeenCredits,
    tags: Tags,
    // What it has.
    main_inventory: MainInventory,
    armour: ArmourInventory,
    offhand: OffhandSlot,
    held_slot: HeldSlot,
    ui: PlayerUi,
    ender_chest: EnderChestInventory,
    windows: ContainerWindows,
    screens: ScreenOptions,
    request_ids: RequestIdAssignments,
    enchanting: PlayerEnchanting,
    item_cooldowns: ItemCooldowns,
    unlocked_recipes: UnlockedRecipes,
    // Its shoulders, where parrots sit.
    seats: RideableConfig,
    recipe_watch: RecipeWatch,
    // What its client was told: BDS repeats none of it.
    actor_data: PlayerActorData,
    sent_attributes: SentAttributes,
    sent_visible_effects: SentVisibleEffects,
    sent_score_tag: SentScoreTag,
    shown_equipment: ShownEquipment,
    interact_text: InteractText,
    ride_text: RideText,
    camera: CameraState,
    fog: FogStack,
    waiting_skin: WaitingSkin,
    next_skin_change: NextSkinChange,
    blob_cache: BlobCache,
    open_forms: OpenForms,
    shown: Shown,
    waits_for_areas: WaitsForAreas,
    map_views: MapViews,
    asked_lodestones: Asked,
    next_told: NextTold,
}

/// Lists the components that stay.
macro_rules! left_behind {
    ($($component:ty),* $(,)?) => {
        /// The components that are about the place a player leaves, or name an
        /// actor there.
        fn stays_behind(component: TypeId) -> bool {
            [$(TypeId::of::<$component>()),*].contains(&component)
        }

        /// Their names.
        #[cfg(test)]
        pub(in crate::dimension) const LEFT_BEHIND: &[&str] = &[$(stringify!($component)),*];
    };
}

left_behind! {
    Position,
    SpatialChunk,
    LastBroadcastPosition,
    ActorViewers,
    ChunkLoader,
    LastPublisherState,
    BreakingState,
    PlayerMotion,
    PlayerMoves,
    PlayerFall,
    InWater,
    Submerged,
    ThrownUp,
    SneakTicks,
    GlideTicks,
    Charging,
    RiptideReady,
    Spinning,
    ItemUsing,
    HandReport,
    OpenBook,
    CastHook,
    LooksAt,
    LocatorBar,
    OpenDialogue,
    Requests,
    LastStep,
    // What it wears is not heard going on when it arrives.
    Dressed,
    Driving,
    Exposure,
    // Only there while a mob's area attack hurts the player.
    DeathMessageOverride,
    LastHurt,
    LastAttack,
    LastPetHit,
    PortalWait,
    WatchingCredits,
    // It may go on before its client has acknowledged the last change.
    Arriving,
    Landing,
}

/// Says so when `player`, whose [`Carried`] was taken, has something left that
/// nobody decided about. The player goes without it.
fn check_left(world: &World, player: Entity) {
    let left = world.inspect_entity(player).expect("still in its world");
    for component in left {
        if component.type_id().is_some_and(stays_behind) {
            continue;
        }
        let name = component.name();
        tracing::error!(component = %name, "A player lost a component changing dimension");
        if cfg!(test) {
            panic!("say in dimension/travel/player.rs what becomes of {name}");
        }
    }
}

/// A player between two worlds.
struct Luggage {
    carried: Carried,
    departing: Departing,
    /// Who it was.
    was: ActorRef,
    /// Where its eyes were.
    left: DVec3,
    /// What plugins asked for in the tick it leaves in.
    actions: Vec<PluginAction>,
}

/// Moves `player` from `from` to `to` and tells everybody.
pub(super) fn cross(
    world: &mut World,
    from: Dimension,
    player: Entity,
    to: Dimension,
    arrival: Arrival,
) {
    let portal = match arrival {
        Arrival::NetherPortal(_) | Arrival::EndPlatform | Arrival::EndExit => Some(to),
        Arrival::At { .. } | Arrival::Respawn => None,
    };
    let luggage = within(world, from, |world| pack(world, player, portal));
    let Some(luggage) = luggage.flatten() else {
        return;
    };
    within(world, to, |world| unpack(world, luggage, arrival))
        .expect("`begin` refuses a dimension the server does not run");
}

/// Takes `player` out of its world, which it leaves in order: nothing it held
/// stays taken, and nothing of its own stays behind. `portal` is where one leads that it
/// goes through.
fn pack(world: &mut World, player: Entity, portal: Option<Dimension>) -> Option<Luggage> {
    let departing = world.get_entity_mut(player).ok()?.take::<Departing>()?;
    leave_world(world, player);
    let actions = world
        .get_resource_mut::<ActionQueue>()
        .map_or_else(Vec::new, |mut queue| queue.take_of(player));
    if let Some(to) = portal {
        crate::server::game::telemetry::used_portal(world, player, to);
    }
    exchange::forget_actors(world, player);
    let left = world
        .get::<Position>(player)
        .map_or(DVec3::ZERO, |position| position.0);
    let mut entity = world.entity_mut(player);
    let mut carried = Carried::take(&mut entity);
    if let Some(blobs) = &mut carried.blob_cache {
        blobs.leave_places();
    }
    if let Some(session) = &carried.session {
        session.forget_owed_blocks(|_| true);
    }
    let viewers = entity.take::<ActorViewers>();
    check_left(world, player);
    world.despawn(player);
    if let (Some(runtime_id), Some(viewers)) = (carried.runtime_id, viewers) {
        exchange::leave_afterimage(world, runtime_id, viewers);
    }
    Some(Luggage {
        carried,
        departing,
        was: ActorRef::of(world, player),
        left,
        actions,
    })
}

/// Ends what ties `player` to its world: its ride and who rides it, its sleep,
/// its windows, whose items it gets back, the NPC it talks to, the players on
/// its locator bar, the block it breaks and the sign it writes. A line it
/// cast, leads it holds and mobs after it find it gone, as when it disconnects.
fn leave_world(world: &mut World, player: Entity) {
    riding::dismount(world, player, riding::Leave::Moved);
    riding::let_off(world, player);
    sleep::wake(world, player, sleep::WakeCause::Moved);
    crate::server::game::close_every_window(world, player);
    dialogue::leave(world, player);
    locator::leave(world, player);
    blocks::abandon_break(world, player);
    signs::stop_editing(world, player);
}

/// Puts a player that left the End, and is in the world it respawns in, where it
/// comes back.
fn come_home(world: &mut World, player: Entity) {
    let eye = end::home_place(world, player);
    let block = eye.floor().as_ivec3();
    let position = Position(eye);
    let radius = world
        .get::<ChunkRadius>(player)
        .copied()
        .unwrap_or_default()
        .0;
    let rotation = world.get::<Rotation>(player).copied().unwrap_or_default();
    world.entity_mut(player).insert((
        position,
        SpatialChunk::from_position(&position),
        LastBroadcastPosition {
            x: eye.x,
            y: eye.y,
            z: eye.z,
            yaw: rotation.yaw,
            pitch: rotation.pitch,
        },
        ChunkLoader::new_at(radius, world_to_chunk_coords(block.x, block.z)),
        PlayerMotion::spawned(eye),
    ));
}

/// Puts the player into the current world, where `arrival` says.
fn unpack(world: &mut World, luggage: Luggage, arrival: Arrival) {
    let Luggage {
        mut carried,
        departing,
        was,
        left,
        actions,
    } = luggage;
    // Where it is, and what its client is told first.
    let (feet, announced) = match arrival {
        Arrival::At { feet, yaw, pitch } => {
            carried.rotation = Some(Rotation::new(yaw, pitch));
            (feet, feet)
        }
        Arrival::NetherPortal(passage) => {
            let exit = come_out(world, &passage);
            carried.rotation = Some(Rotation::new(exit.yaw, passage.pitch));
            (exit.feet, exit.announced)
        }
        Arrival::EndPlatform => {
            let feet = end::platform(world);
            // It looks on as it did, but level.
            if let Some(rotation) = &mut carried.rotation {
                rotation.pitch = 0.0;
            }
            (feet, feet)
        }
        // At the corner of the block. Dead, `respawn` puts it on its feet; from
        // the End, `come_home` does.
        Arrival::Respawn | Arrival::EndExit => {
            let own = match arrival {
                Arrival::EndExit => end::home_point(carried.spawn_point, carried.anchor_spawn),
                _ => carried.spawn_point,
            };
            let own = own.map(|point| point.position);
            let point = own.unwrap_or(world.resource::<WorldSpawn>().0);
            let corner = feet_block(point).as_dvec3();
            // BDS has not placed the world spawn yet (Q10).
            (
                corner,
                own.map_or(WORLD_SPAWN_SEARCH.as_dvec3(), |_| corner),
            )
        }
    };
    let eye = feet + DVec3::Y * PLAYER_EYE_HEIGHT;
    let position = Position(eye);
    let block = eye.floor().as_ivec3();
    let radius = carried.chunk_radius.unwrap_or_default().0;
    let rotation = carried.rotation.unwrap_or_default();
    let online = carried
        .session
        .as_ref()
        .zip(carried.unique_id)
        .map(|(session, unique_id)| (session.session_id, unique_id));

    let mut entity = world.spawn((
        position,
        SpatialChunk::from_position(&position),
        LastBroadcastPosition {
            x: eye.x,
            y: eye.y,
            z: eye.z,
            yaw: rotation.yaw,
            pitch: rotation.pitch,
        },
        ActorViewers::default(),
        ChunkLoader::new_at(radius, world_to_chunk_coords(block.x, block.z)),
        LastPublisherState::default(),
        BreakingState::default(),
        PlayerMotion::spawned(eye),
        PlayerMoves::default(),
        PlayerFall::default(),
        InWater::default(),
    ));
    // A client may drop its movement with the dimension. BDS repeats none, so only what
    // `/speed` made of it is sent again.
    if carried
        .speed
        .is_some_and(|speed| speed.modifier().is_some())
        && let Some(sent) = &mut carried.sent_attributes
    {
        sent.forget_movement();
    }
    carried.put(&mut entity);
    // Its place among the players stays; what waited there is not done here.
    if let Some(mut packets) = entity.get_mut::<PlayerPackets>() {
        packets.clear();
    }
    let player = entity.id();
    let actor = ActorRef::of(world, player);
    if let Some((session, unique_id)) = online {
        world
            .resource_mut::<OnlinePlayers>()
            .insert(session, unique_id, actor);
    }
    if let Some(mut schedule) = world.get_resource_mut::<FunctionSchedule>() {
        schedule.follow(was, actor);
    }
    for mut action in actions {
        // A place a plugin named is one of the dimension the player left.
        if matches!(action, PluginAction::Teleport { .. }) {
            tracing::debug!(?action, "A plugin's teleport ends with the dimension");
            continue;
        }
        if let Some(named) = action.player_mut() {
            *named = player;
        }
        world.resource_mut::<ActionQueue>().push(action);
    }
    let way = match arrival {
        Arrival::Respawn => {
            world.resource_mut::<RespawnQueue>().0.push(player);
            exchange::Way::Dead
        }
        Arrival::EndExit => {
            come_home(world, player);
            exchange::Way::Home
        }
        Arrival::NetherPortal(_) | Arrival::EndPlatform => exchange::Way::Portal,
        Arrival::At { .. } => exchange::Way::Sent,
    };
    exchange::arrive(world, player, announced, left, way);
    exchange::tell_everyone(world, player, departing.afterwards);
}
