use bevy_ecs::prelude::Entity;
use jolyne::valentine::{
    ClientboundDataDrivenUiCloseScreenPacket, ClientboundDataDrivenUiReloadPacket,
    ClientboundDataDrivenUiShowScreenPacket, McpePacket,
};
use std::collections::HashMap;
use std::path::Path;
use tracing::{error, info, warn};
use wasmtime::component::{Component, Linker, Resource, ResourceTable};
use wasmtime::{Engine, Store};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

use crate::ecs::events::{PluginAction, ServerEvent};
use crate::plugin::manifest::{PluginId, PluginLimits, PluginManifest};
use crate::server::game::forms::FormIds;
use crate::server::game::shown::{Show, prepare};

mod shown;

// ============================================================================
// bindgen! — generates UnastarPlugin, Host traits, types, etc.
// Wrapped in a module to avoid collision with the `unastar` crate name.
// ============================================================================

mod wit_bindings {
    // Imports are trappable so a host call can fail the guest invocation (for
    // example an unknown player handle) instead of panicking the server.
    wasmtime::component::bindgen!({
        path: "../unastar-api/wit",
        world: "unastar-plugin",
        imports: { default: trappable },
    });
}

use wit_bindings::UnastarPlugin;
use wit_bindings::unastar::plugin::types as wit_types;

// ============================================================================
// Host Context
// ============================================================================

/// The most a plugin shows one player in a tick: an eighth of what a player's
/// queue holds, which everything else goes through too.
const MOST_SHOWS: u32 = 128;

/// Per-plugin host state, stored inside `Store<HostContext>`.
pub struct HostContext {
    wasi_ctx: WasiCtx,
    table: ResourceTable,
    plugin_id: PluginId,
    /// Attached only inside `with_world`, including instantiation and on-load.
    world_ptr: *mut bevy_ecs::world::World,
    /// Actions accumulated during a single WASM call.
    pending_actions: Vec<PluginAction>,
    /// How much each player, by its dimension, was shown in this tick.
    shows: HashMap<(i32, Entity), u32>,
    /// Maps resource rep -> ECS Entity for player resources.
    entity_map: HashMap<u32, Entity>,
    next_rep: u32,
    limits: wasmtime::StoreLimits,
    /// Measured server ticks per second, refreshed by `PluginManager::tick`.
    tps: f32,
}

// Safety: We only access world_ptr from the thread that owns the World (during system execution).
unsafe impl Send for HostContext {}

impl WasiView for HostContext {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi_ctx,
            table: &mut self.table,
        }
    }
}

impl wasmtime::component::HasData for HostContext {
    type Data<'a> = &'a mut HostContext;
}

impl HostContext {
    fn new(wasi_ctx: WasiCtx, plugin_id: PluginId, limits: &PluginLimits) -> Self {
        Self {
            wasi_ctx,
            table: ResourceTable::new(),
            plugin_id,
            world_ptr: std::ptr::null_mut(),
            pending_actions: Vec::new(),
            shows: HashMap::new(),
            entity_map: HashMap::new(),
            next_rep: 1,
            tps: TARGET_TPS,
            limits: wasmtime::StoreLimitsBuilder::new()
                .memory_size(limits.max_memory)
                .trap_on_grow_failure(true)
                .build(),
        }
    }

    /// Get an immutable reference to the ECS World.
    /// # Safety
    /// Caller must ensure `world_ptr` is valid.
    unsafe fn world(&self) -> &bevy_ecs::world::World {
        assert!(!self.world_ptr.is_null(), "plugin world is not attached");
        unsafe { &*self.world_ptr }
    }

    fn world_mut(&mut self) -> &mut bevy_ecs::world::World {
        assert!(!self.world_ptr.is_null(), "plugin world is not attached");
        // `with_world` exclusively borrows the World for the entire host call.
        unsafe { &mut *self.world_ptr }
    }

    /// Create a new player resource handle for the given Entity.
    fn new_player_resource(&mut self, entity: Entity) -> Resource<wit_types::Player> {
        let rep = self.next_rep;
        self.next_rep += 1;
        self.entity_map.insert(rep, entity);
        Resource::new_own(rep)
    }

    /// Look up a player entity from a Resource handle. Player parameters are
    /// `borrow<player>`, so Wasmtime already rejects handles a guest kept from
    /// an earlier call; a missing mapping here is defence in depth and returns
    /// an error (trapping the call) instead of panicking.
    fn player_entity(&self, player: &Resource<wit_types::Player>) -> wasmtime::Result<Entity> {
        self.entity_map
            .get(&player.rep())
            .copied()
            .ok_or_else(|| anyhow::anyhow!("unknown player handle {}", player.rep()))
    }

    /// Look up a player's UUID string from the ECS.
    fn player_uuid(&self, entity: Entity) -> String {
        let world = unsafe { self.world() };
        world
            .get::<crate::entity::components::PlayerUuid>(entity)
            .map(|u| u.0.to_string())
            .unwrap_or_default()
    }

    /// The next id of something a plugin shows.
    fn next_id(&mut self) -> u32 {
        self.world_mut()
            .get_resource_or_init::<FormIds>()
            .allocate()
    }

    /// Whether the server gave the id a plugin names.
    fn given(&mut self, id: u64) -> Result<(), shown::Wrong> {
        self.world_mut()
            .get_resource_or_init::<FormIds>()
            .has_given(id)
            .then_some(())
            .ok_or(shown::Wrong::UnknownId(id))
    }

    /// Whether the plugin may show the player `entity` one more thing in this
    /// tick, which counts then.
    fn may_show(&mut self, entity: Entity) -> bool {
        let dimension = crate::dimension::Dimension::of(self.world_mut()).wire();
        let count = self.shows.entry((dimension, entity)).or_default();
        let may = *count < MOST_SHOWS;
        *count += u32::from(may);
        may
    }

    /// Shows `player` something, or tells the plugin why not. Nothing is sent
    /// before the call returned.
    fn show(
        &mut self,
        player: &Resource<wit_types::Player>,
        show: Result<Show, shown::Wrong>,
    ) -> wasmtime::Result<Result<(), String>> {
        let entity = self.player_entity(player)?;
        let show = match show {
            Ok(show) => show,
            Err(wrong) => return Ok(Err(wrong.to_string())),
        };
        if !self.may_show(entity) {
            return Ok(Err(shown::Wrong::TooMuch.to_string()));
        }
        let plugin = self.plugin_id.clone();
        Ok(match prepare(self.world_mut(), entity, &plugin, show) {
            Ok(packet) => {
                self.pending_actions
                    .push(PluginAction::Show { entity, packet });
                Ok(())
            }
            Err(refused) => Err(refused.to_string()),
        })
    }

    fn show_packet(
        &mut self,
        player: &Resource<wit_types::Player>,
        packet: Result<impl Into<McpePacket>, shown::Wrong>,
    ) -> wasmtime::Result<Result<(), String>> {
        self.show(player, packet.map(Show::packet))
    }
}

// ============================================================================
// Host trait: unastar:plugin/types — Player resource methods
// ============================================================================

impl wit_bindings::unastar::plugin::types::HostPlayer for HostContext {
    fn get_name(&mut self, self_: Resource<wit_types::Player>) -> wasmtime::Result<String> {
        let entity = self.player_entity(&self_)?;
        let world = unsafe { self.world() };
        Ok(world
            .get::<crate::entity::components::PlayerName>(entity)
            .map(|n| n.0.clone())
            .unwrap_or_default())
    }

    fn get_uuid(&mut self, self_: Resource<wit_types::Player>) -> wasmtime::Result<String> {
        let entity = self.player_entity(&self_)?;
        Ok(self.player_uuid(entity))
    }

    fn get_feet(
        &mut self,
        self_: Resource<wit_types::Player>,
    ) -> wasmtime::Result<wit_types::Vec3> {
        let eyes = self.get_position(self_)?;
        Ok(wit_types::Vec3 {
            y: eyes.y - crate::entity::PLAYER_EYE_HEIGHT,
            ..eyes
        })
    }

    fn get_eyes(
        &mut self,
        self_: Resource<wit_types::Player>,
    ) -> wasmtime::Result<wit_types::Vec3> {
        self.get_position(self_)
    }

    fn get_position(
        &mut self,
        self_: Resource<wit_types::Player>,
    ) -> wasmtime::Result<wit_types::Vec3> {
        let entity = self.player_entity(&self_)?;
        let world = unsafe { self.world() };
        let pos = world
            .get::<crate::entity::components::transform::Position>(entity)
            .map(|p| p.0)
            .unwrap_or(glam::DVec3::ZERO);
        Ok(wit_types::Vec3 {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        })
    }

    fn get_rotation(&mut self, self_: Resource<wit_types::Player>) -> wasmtime::Result<(f32, f32)> {
        let entity = self.player_entity(&self_)?;
        let world = unsafe { self.world() };
        Ok(world
            .get::<crate::entity::components::transform::Rotation>(entity)
            .map(|r| (r.yaw, r.pitch))
            .unwrap_or((0.0, 0.0)))
    }

    fn get_health(&mut self, self_: Resource<wit_types::Player>) -> wasmtime::Result<f32> {
        let entity = self.player_entity(&self_)?;
        let world = unsafe { self.world() };
        Ok(world
            .get::<crate::entity::components::living::Health>(entity)
            .map(|h| h.current)
            .unwrap_or(20.0))
    }

    fn get_max_health(&mut self, self_: Resource<wit_types::Player>) -> wasmtime::Result<f32> {
        let entity = self.player_entity(&self_)?;
        let world = unsafe { self.world() };
        Ok(world
            .get::<crate::entity::components::living::Health>(entity)
            .map(|h| h.max)
            .unwrap_or(20.0))
    }

    fn get_game_mode(
        &mut self,
        self_: Resource<wit_types::Player>,
    ) -> wasmtime::Result<wit_types::GameMode> {
        use crate::entity::components::GameMode;
        let entity = self.player_entity(&self_)?;
        let world = unsafe { self.world() };
        Ok(
            match world.get::<GameMode>(entity).copied().unwrap_or_default() {
                GameMode::Survival => wit_types::GameMode::Survival,
                GameMode::Creative => wit_types::GameMode::Creative,
                GameMode::Adventure => wit_types::GameMode::Adventure,
                GameMode::Spectator => wit_types::GameMode::Spectator,
            },
        )
    }

    fn send_message(
        &mut self,
        self_: Resource<wit_types::Player>,
        message: String,
    ) -> wasmtime::Result<()> {
        let entity = self.player_entity(&self_)?;
        self.pending_actions
            .push(PluginAction::SendMessage { entity, message });
        Ok(())
    }

    fn teleport(
        &mut self,
        self_: Resource<wit_types::Player>,
        position: wit_types::Vec3,
    ) -> wasmtime::Result<()> {
        let entity = self.player_entity(&self_)?;
        self.pending_actions.push(PluginAction::Teleport {
            entity,
            position: (position.x, position.y, position.z),
        });
        Ok(())
    }

    fn give_item(
        &mut self,
        self_: Resource<wit_types::Player>,
        item_id: String,
        count: u8,
    ) -> wasmtime::Result<()> {
        let entity = self.player_entity(&self_)?;
        self.pending_actions.push(PluginAction::GiveItem {
            entity,
            item_id,
            count,
        });
        Ok(())
    }

    fn kick(&mut self, self_: Resource<wit_types::Player>, reason: String) -> wasmtime::Result<()> {
        let entity = self.player_entity(&self_)?;
        self.pending_actions
            .push(PluginAction::Kick { entity, reason });
        Ok(())
    }

    fn show_form(
        &mut self,
        self_: Resource<wit_types::Player>,
        form: String,
    ) -> wasmtime::Result<Result<u32, String>> {
        let entity = self.player_entity(&self_)?;
        let form = match form.parse::<crate::server::game::forms::Form>() {
            Ok(form) => form,
            Err(error) => return Ok(Err(error.to_string())),
        };
        if !self.may_show(entity) {
            return Ok(Err(shown::Wrong::TooMuch.to_string()));
        }
        let form_id = self.next_id();
        self.pending_actions.push(PluginAction::ShowForm {
            entity,
            plugin_id: self.plugin_id.clone(),
            form_id,
            form,
        });
        Ok(Ok(form_id))
    }

    fn close_forms(&mut self, self_: Resource<wit_types::Player>) -> wasmtime::Result<()> {
        let entity = self.player_entity(&self_)?;
        self.pending_actions
            .push(PluginAction::CloseForms { entity });
        Ok(())
    }

    fn send_toast(
        &mut self,
        self_: Resource<wit_types::Player>,
        title: String,
        content: String,
    ) -> wasmtime::Result<Result<(), String>> {
        let packet = shown::toast(&title, &content);
        self.show_packet(&self_, packet)
    }

    fn show_screen(
        &mut self,
        self_: Resource<wit_types::Player>,
        screen: String,
        data_instance: Option<u32>,
    ) -> wasmtime::Result<Result<u32, String>> {
        let form_id = self.next_id();
        let show = shown::screen(&screen).map(|screen_id| {
            Show::Screen(ClientboundDataDrivenUiShowScreenPacket {
                screen_id,
                form_id,
                data_instance_id: data_instance,
            })
        });
        Ok(self.show(&self_, show)?.map(|()| form_id))
    }

    fn close_screen(
        &mut self,
        self_: Resource<wit_types::Player>,
        id: Option<u32>,
    ) -> wasmtime::Result<Result<(), String>> {
        let packet = match id {
            Some(id) => self.given(id.into()),
            None => Ok(()),
        }
        .map(|()| ClientboundDataDrivenUiCloseScreenPacket { form_id: id });
        self.show_packet(&self_, packet)
    }

    fn reload_screens(
        &mut self,
        self_: Resource<wit_types::Player>,
    ) -> wasmtime::Result<Result<(), String>> {
        self.show_packet(&self_, Ok(ClientboundDataDrivenUiReloadPacket {}))
    }

    fn update_data(
        &mut self,
        self_: Resource<wit_types::Player>,
        changes: Vec<wit_types::DataChange>,
    ) -> wasmtime::Result<Result<(), String>> {
        self.show(&self_, shown::data(changes).map(Show::Data))
    }

    fn draw_shape(
        &mut self,
        self_: Resource<wit_types::Player>,
        shape: wit_types::Shape,
    ) -> wasmtime::Result<Result<u64, String>> {
        let id = u64::from(self.next_id());
        let packet = shown::shape(self.world_mut(), id, shape);
        Ok(self.show_packet(&self_, packet)?.map(|()| id))
    }

    fn change_shape(
        &mut self,
        self_: Resource<wit_types::Player>,
        id: u64,
        shape: wit_types::Shape,
    ) -> wasmtime::Result<Result<(), String>> {
        let packet = self
            .given(id)
            .and_then(|()| shown::shape(self.world_mut(), id, shape));
        self.show_packet(&self_, packet)
    }

    fn remove_shapes(
        &mut self,
        self_: Resource<wit_types::Player>,
        ids: Vec<u64>,
    ) -> wasmtime::Result<Result<(), String>> {
        let packet = shown::no_shapes(&ids).and_then(|packet| {
            ids.iter().try_for_each(|&id| self.given(id))?;
            Ok(packet)
        });
        self.show_packet(&self_, packet)
    }

    fn add_volume(
        &mut self,
        self_: Resource<wit_types::Player>,
        volume: wit_types::Volume,
    ) -> wasmtime::Result<Result<u32, String>> {
        let id = self.next_id();
        let volume = shown::volume(self.world_mut(), id, &volume);
        Ok(self
            .show(
                &self_,
                volume.map(|volume| Show::AddVolume(Box::new(volume))),
            )?
            .map(|()| id))
    }

    fn remove_volume(
        &mut self,
        self_: Resource<wit_types::Player>,
        id: u32,
    ) -> wasmtime::Result<Result<(), String>> {
        self.show(&self_, Ok(Show::RemoveVolume(id)))
    }

    fn play_sound(
        &mut self,
        self_: Resource<wit_types::Player>,
        sound: wit_types::Sound,
    ) -> wasmtime::Result<Result<u64, String>> {
        let id = u64::from(self.next_id());
        let packet = shown::sound(id, &sound);
        Ok(self.show_packet(&self_, packet)?.map(|()| id))
    }

    fn change_sound(
        &mut self,
        self_: Resource<wit_types::Player>,
        id: u64,
        change: wit_types::SoundChange,
    ) -> wasmtime::Result<Result<(), String>> {
        let packet = self
            .given(id)
            .and_then(|()| shown::sound_change(id, change));
        self.show_packet(&self_, packet)
    }

    fn shift_texture(
        &mut self,
        self_: Resource<wit_types::Player>,
        shift: wit_types::TextureShift,
    ) -> wasmtime::Result<Result<(), String>> {
        self.show_packet(&self_, shown::texture_shift(&shift))
    }

    fn override_graphics(
        &mut self,
        self_: Resource<wit_types::Player>,
        parameter: wit_types::GraphicsParameter,
        value: wit_types::GraphicsValue,
        biome: Option<String>,
    ) -> wasmtime::Result<Result<(), String>> {
        let packet = shown::graphics(parameter, value, biome.as_deref());
        self.show_packet(&self_, packet)
    }

    fn get_near_actors(
        &mut self,
        self_: Resource<wit_types::Player>,
        distance: f32,
    ) -> wasmtime::Result<Vec<wit_types::Actor>> {
        let entity = self.player_entity(&self_)?;
        let world = self.world_mut();
        let Some(eyes) = world.get::<crate::entity::components::Position>(entity) else {
            return Ok(Vec::new());
        };
        let feet = eyes.0 - glam::DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
        Ok(shown::near_actors(world, feet, distance))
    }

    fn override_property(
        &mut self,
        self_: Resource<wit_types::Player>,
        actor: i64,
        property: String,
        value: wit_types::PropertyValue,
    ) -> wasmtime::Result<Result<(), String>> {
        let packet = shown::property_override(self.world_mut(), actor, &property, &value);
        self.show_packet(&self_, packet)
    }

    fn clear_property_overrides(
        &mut self,
        self_: Resource<wit_types::Player>,
        actor: i64,
    ) -> wasmtime::Result<Result<(), String>> {
        let packet = shown::no_overrides(self.world_mut(), actor);
        self.show_packet(&self_, packet)
    }

    fn send_script_message(
        &mut self,
        self_: Resource<wit_types::Player>,
        id: String,
        message: String,
    ) -> wasmtime::Result<Result<(), String>> {
        self.show_packet(&self_, shown::script_message(&id, &message))
    }

    fn set_presence(
        &mut self,
        self_: Resource<wit_types::Player>,
        id: Option<String>,
    ) -> wasmtime::Result<Result<(), String>> {
        self.show_packet(&self_, shown::presence(id.as_deref()))
    }

    fn send_party_cookie(
        &mut self,
        self_: Resource<wit_types::Player>,
        cookie: String,
        intent: wit_types::PartyIntent,
        destination: String,
    ) -> wasmtime::Result<Result<(), String>> {
        let cookie = shown::party_cookie(&cookie, intent, &destination);
        self.show(&self_, cookie.map(Show::Cookie))
    }

    fn drop(&mut self, rep: Resource<wit_types::Player>) -> wasmtime::Result<()> {
        self.entity_map.remove(&rep.rep());
        Ok(())
    }
}

/// Empty impl — no free functions on the `types` interface.
impl wit_bindings::unastar::plugin::types::Host for HostContext {}

// ============================================================================
// Host trait: unastar:plugin/host — world query functions
// ============================================================================

impl wit_bindings::unastar::plugin::host::Host for HostContext {
    fn get_tick_id(&mut self) -> wasmtime::Result<u64> {
        let world = unsafe { self.world() };
        Ok(world
            .get_resource::<crate::ecs::resources::TickCounter>()
            .map(|t| t.current)
            .unwrap_or(0))
    }

    fn get_tps(&mut self) -> wasmtime::Result<f32> {
        Ok(self.tps)
    }

    fn get_player_count(&mut self) -> wasmtime::Result<u32> {
        let mut count = 0;
        crate::dimension::each_world(self.world_mut(), |world| {
            count += world
                .query_filtered::<(), bevy_ecs::prelude::With<crate::entity::components::Player>>()
                .iter(world)
                .count() as u32;
        });
        Ok(count)
    }

    fn get_spawn(&mut self) -> wasmtime::Result<wit_types::Vec3> {
        let world = unsafe { self.world() };
        if let Some(wrapper) =
            world.get_resource::<crate::server::game::types::ServerWorldTemplate>()
        {
            let coords = &wrapper.0.start_game_template.position;
            Ok(wit_types::Vec3 {
                x: coords.x as f64,
                y: coords.y as f64,
                z: coords.z as f64,
            })
        } else {
            Ok(wit_types::Vec3 {
                x: 0.0,
                y: 100.0,
                z: 0.0,
            })
        }
    }

    fn get_block(&mut self, pos: wit_types::BlockPos) -> wasmtime::Result<u32> {
        let world = unsafe { self.world() };
        if let Some(chunk_manager) = world.get_resource::<crate::world::ecs::ChunkManager>() {
            use crate::world::ecs::{world_to_chunk_coords, world_to_local_coords};
            let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
            let (lx, ly, lz) = world_to_local_coords(pos.x, pos.y, pos.z);
            if let Some(chunk_entity) = chunk_manager.get_by_coords(cx, cz)
                && let Some(chunk_data) = world.get::<crate::world::ecs::ChunkData>(chunk_entity)
            {
                return Ok(chunk_data.inner.get_block(lx, ly, lz));
            }
        }
        Ok(0)
    }

    fn set_block(&mut self, pos: wit_types::BlockPos, block_id: u32) -> wasmtime::Result<()> {
        self.pending_actions.push(PluginAction::SetBlock {
            position: (pos.x, pos.y, pos.z),
            block_id,
        });
        Ok(())
    }

    fn log(&mut self, level: wit_types::LogLevel, message: String) -> wasmtime::Result<()> {
        let id = &self.plugin_id;
        match level {
            wit_types::LogLevel::Info => info!(plugin = %id, "{}", message),
            wit_types::LogLevel::Warn => warn!(plugin = %id, "{}", message),
            wit_types::LogLevel::Error => error!(plugin = %id, "{}", message),
        }
        Ok(())
    }

    fn list_players(&mut self) -> wasmtime::Result<Vec<String>> {
        use crate::entity::components::{Player, PlayerName};
        let mut names = Vec::new();
        crate::dimension::each_world(self.world_mut(), |world| {
            let mut players =
                world.query_filtered::<&PlayerName, bevy_ecs::prelude::With<Player>>();
            names.extend(players.iter(world).map(|name| name.0.clone()));
        });
        Ok(names)
    }
}

// ============================================================================
// Plugin Manager
// ============================================================================

pub struct PluginManager {
    engine: Engine,
    plugins: HashMap<PluginId, LoadedPlugin>,
    pending: Vec<PendingPlugin>,
    tps: TpsMeter,
}

/// The server's nominal tick rate.
const TARGET_TPS: f32 = 20.0;

/// Rolling ticks-per-second measured from the wall-clock times of the last
/// [`TpsMeter::WINDOW`] plugin ticks (one per server tick).
#[derive(Default)]
struct TpsMeter {
    ticks: std::collections::VecDeque<std::time::Instant>,
}

impl TpsMeter {
    /// Five seconds at the nominal rate.
    const WINDOW: usize = 100;

    fn record(&mut self, now: std::time::Instant) {
        if self.ticks.len() == Self::WINDOW + 1 {
            self.ticks.pop_front();
        }
        self.ticks.push_back(now);
    }

    /// Ticks per second over the window, capped at [`TARGET_TPS`] so scheduler
    /// jitter does not report a server running faster than it can. Before two
    /// ticks have been seen there is no interval yet, so this is the target.
    fn tps(&self) -> f32 {
        let (Some(first), Some(last)) = (self.ticks.front(), self.ticks.back()) else {
            return TARGET_TPS;
        };
        let elapsed = last.duration_since(*first).as_secs_f32();
        if self.ticks.len() < 2 || elapsed <= 0.0 {
            return TARGET_TPS;
        }
        ((self.ticks.len() - 1) as f32 / elapsed).min(TARGET_TPS)
    }
}

struct LoadedPlugin {
    manifest: PluginManifest,
    store: Store<HostContext>,
    bindings: UnastarPlugin,
    /// Set when a call into the plugin fails. A Wasmtime component instance that
    /// trapped cannot be entered again, so the plugin is skipped by every later
    /// dispatch, `on-unload` included, until the server restarts.
    disabled: bool,
}

struct PendingPlugin {
    manifest: PluginManifest,
    component: Component,
    store: Store<HostContext>,
}

/// Scope the raw host pointer to an exclusive World borrow, clearing it even
/// when a host panics. No caller may access the World while Wasm is running.
fn with_world<R>(
    store: &mut Store<HostContext>,
    world: &mut bevy_ecs::world::World,
    call: impl FnOnce(&mut Store<HostContext>) -> R,
) -> R {
    struct Attachment<'a> {
        store: &'a mut Store<HostContext>,
        _world: std::marker::PhantomData<&'a mut bevy_ecs::world::World>,
    }
    impl Drop for Attachment<'_> {
        fn drop(&mut self) {
            let ctx = self.store.data_mut();
            ctx.world_ptr = std::ptr::null_mut();
            ctx.entity_map.clear();
            ctx.next_rep = 1;
        }
    }
    store.data_mut().world_ptr = world;
    let attachment = Attachment {
        store,
        _world: std::marker::PhantomData,
    };
    call(attachment.store)
}

/// Initialization and each plugin tick batch have one shared instruction budget,
/// and one budget of what they show.
fn begin_fuel_budget(store: &mut Store<HostContext>, limits: &PluginLimits) -> anyhow::Result<()> {
    store.data_mut().shows.clear();
    store.set_fuel(limits.fuel_per_tick)
}

/// How often the engine epoch advances. Epoch deadlines count these ticks.
const EPOCH_INTERVAL: std::time::Duration = std::time::Duration::from_millis(5);

/// Wall-clock budget for one `on-unload` call at shutdown. Much longer than an
/// event callback's (two epochs, 5-10 ms) so a plugin can flush its state, for
/// example write a file through WASI, without being trapped mid-write.
pub const PLUGIN_UNLOAD_DEADLINE: std::time::Duration = std::time::Duration::from_secs(1);

/// Number of epoch ticks in `deadline`, rounded up.
fn deadline_epochs(deadline: std::time::Duration) -> u64 {
    deadline.as_nanos().div_ceil(EPOCH_INTERVAL.as_nanos()) as u64
}

/// Wall-clock interruption is independent of the shared per-tick fuel budget.
fn prepare_invocation(store: &mut Store<HostContext>) {
    store.set_epoch_deadline(2);
}

fn create_store(
    engine: &Engine,
    wasi_ctx: WasiCtx,
    plugin_id: PluginId,
    limits: &PluginLimits,
) -> anyhow::Result<Store<HostContext>> {
    let mut store = Store::new(engine, HostContext::new(wasi_ctx, plugin_id, limits));
    store.limiter(|ctx| &mut ctx.limits);
    begin_fuel_budget(&mut store, limits)?;
    prepare_invocation(&mut store);
    Ok(store)
}

/// Whether `event` goes to the plugin with `manifest`: it must subscribe to the
/// event's kind, and a fired timer or an answered form goes only to the plugin
/// that set or showed it.
fn is_delivered_to(event: &ServerEvent, manifest: &PluginManifest) -> bool {
    if !manifest.subscriptions.contains(&event.kind()) {
        return false;
    }
    match event {
        ServerEvent::Timer { plugin_id, .. } | ServerEvent::FormResponse { plugin_id, .. } => {
            *plugin_id == manifest.id
        }
        ServerEvent::ClientMessage { plugin_id, .. } => {
            plugin_id.as_ref().is_none_or(|owner| *owner == manifest.id)
        }
        _ => true,
    }
}

/// BlockClick emits interaction and placement consecutively. Cancelling the
/// clicked-face interaction must also cancel its dependent placement intent.
fn placement_depends_on_interaction(previous: &ServerEvent, event: &ServerEvent) -> bool {
    let (
        ServerEvent::PlayerInteractBlock {
            entity: clicked_entity,
            position: clicked,
            face,
        },
        ServerEvent::BlockPlace {
            entity, position, ..
        },
    ) = (previous, event)
    else {
        return false;
    };
    let offset = match face {
        0 => (0, -1, 0),
        1 => (0, 1, 0),
        2 => (0, 0, -1),
        3 => (0, 0, 1),
        4 => (-1, 0, 0),
        5 => (1, 0, 0),
        _ => return false,
    };
    entity == clicked_entity
        && i64::from(position.0) == i64::from(clicked.0) + offset.0
        && i64::from(position.1) == i64::from(clicked.1) + offset.1
        && i64::from(position.2) == i64::from(clicked.2) + offset.2
}

impl PluginManager {
    pub fn new() -> Result<Self, anyhow::Error> {
        let mut config = wasmtime::Config::new();
        config.wasm_component_model(true);
        config.epoch_interruption(true);
        config.consume_fuel(true);

        let engine = Engine::new(&config)?;

        // Increment the epoch every 5ms so that long-running plugin exports
        // trap instead of blocking the game thread indefinitely.
        // Uses the tokio runtime already running for network I/O.
        let epoch_engine = engine.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(EPOCH_INTERVAL);
            loop {
                interval.tick().await;
                epoch_engine.increment_epoch();
            }
        });

        Ok(Self {
            engine,
            plugins: HashMap::new(),
            pending: Vec::new(),
            tps: TpsMeter::default(),
        })
    }

    /// Discover and compile plugins from a directory. Instantiation and on-load
    /// run on the first tick, when the live ECS World can be safely attached.
    pub fn load_plugins(&mut self, plugins_dir: &Path) -> Result<(), anyhow::Error> {
        if !plugins_dir.exists() {
            info!(path = %plugins_dir.display(), "Plugins directory not found, creating it.");
            std::fs::create_dir_all(plugins_dir)?;
            return Ok(());
        }

        let mut found_any = false;
        for entry in std::fs::read_dir(plugins_dir)? {
            let entry = entry?;
            found_any = true;
            let path = entry.path();
            if path.is_dir() {
                info!(plugin_dir = %path.display(), "Found potential plugin directory");
                if let Err(e) = self.load_plugin(&path) {
                    error!(path = %path.display(), error = %e, "Failed to load plugin");
                }
            }
        }

        if !found_any {
            info!("Plugins directory is empty, no plugins to load.");
        }

        Ok(())
    }

    /// Load a single plugin from a directory.
    fn load_plugin(&mut self, plugin_dir: &Path) -> Result<(), anyhow::Error> {
        // 1. Read manifest
        let manifest_path = plugin_dir.join("plugin.toml");
        if !manifest_path.exists() {
            return Err(anyhow::anyhow!(
                "Manifest file not found at {:?}",
                manifest_path
            ));
        }
        let manifest_content = std::fs::read_to_string(&manifest_path)?;
        let manifest: PluginManifest = toml_edit::de::from_str(&manifest_content)?;
        manifest.check_api_version()?;
        let plugin_id = manifest.id.clone();

        if self.plugins.contains_key(&plugin_id)
            || self
                .pending
                .iter()
                .any(|plugin| plugin.manifest.id == plugin_id)
        {
            warn!(id = %plugin_id, "Duplicate plugin ID found, skipping");
            return Ok(());
        }

        // 2. Load WASM component
        let wasm_path = plugin_dir.join("plugin.wasm");
        if !wasm_path.exists() {
            return Err(anyhow::anyhow!("WASM file not found at {:?}", wasm_path));
        }

        let component = Component::from_file(&self.engine, &wasm_path)?;

        // 4. Build WasiCtx
        let mut wasi_builder = WasiCtx::builder();
        wasi_builder.inherit_stdout().inherit_stderr();
        if manifest
            .capabilities
            .contains(&crate::plugin::manifest::PluginCapability::Filesystem)
        {
            let dir_perm = wasmtime_wasi::DirPerms::all();
            let file_perm = wasmtime_wasi::FilePerms::all();
            wasi_builder.preopened_dir(plugin_dir, ".", dir_perm, file_perm)?;
        }
        let wasi_ctx = wasi_builder.build();

        let store = create_store(&self.engine, wasi_ctx, plugin_id, &manifest.limits)?;
        // Runtime discovery happens before the game World is available.
        // Defer *instantiation* too: component start functions can call hosts.
        self.pending.push(PendingPlugin {
            manifest,
            component,
            store,
        });

        Ok(())
    }

    fn initialize_pending(&mut self, world: &mut bevy_ecs::world::World) {
        for mut pending in self.pending.drain(..) {
            let result = with_world(&mut pending.store, world, |store| -> anyhow::Result<_> {
                let mut linker = Linker::<HostContext>::new(&self.engine);
                wasmtime_wasi::p2::add_to_linker_sync(&mut linker)?;
                UnastarPlugin::add_to_linker::<HostContext, HostContext>(&mut linker, |ctx| ctx)?;
                begin_fuel_budget(store, &pending.manifest.limits)?;
                prepare_invocation(store);
                let bindings =
                    UnastarPlugin::instantiate(&mut *store, &pending.component, &linker)?;
                prepare_invocation(store);
                bindings.call_on_load(&mut *store)?;
                Ok(bindings)
            });
            match result {
                Ok(bindings) => {
                    let actions = std::mem::take(&mut pending.store.data_mut().pending_actions);
                    crate::server::game::queue_actions(world, actions);
                    info!(id = %pending.manifest.id, "Plugin loaded (Component Model)");
                    self.plugins.insert(
                        pending.manifest.id.clone(),
                        LoadedPlugin {
                            manifest: pending.manifest,
                            store: pending.store,
                            bindings,
                            disabled: false,
                        },
                    );
                }
                Err(error) => {
                    error!(id = %pending.manifest.id, %error, "Plugin initialization failed")
                }
            }
        }
    }

    /// Run the tick loop for all plugins.
    pub fn tick(&mut self, ecs_world: &mut bevy_ecs::world::World) {
        self.tps.record(std::time::Instant::now());
        let tps = self.tps.tps();
        for store in self
            .pending
            .iter_mut()
            .map(|plugin| &mut plugin.store)
            .chain(self.plugins.values_mut().map(|plugin| &mut plugin.store))
        {
            store.data_mut().tps = tps;
        }
        self.initialize_pending(ecs_world);
        // Drain events from ECS
        let mut events = ecs_world
            .get_resource_mut::<crate::ecs::events::EventBuffer>()
            .unwrap()
            .drain();
        let tick_id = ecs_world
            .get_resource::<crate::ecs::resources::TickCounter>()
            .unwrap()
            .current;
        events.push(ServerEvent::Tick { tick_id });
        self.refuel();
        self.dispatch_events(events, ecs_world);
        self.dispatch_elsewhere(ecs_world);
    }

    /// Gives every plugin its instructions for this tick, for the events of
    /// all dimensions together.
    fn refuel(&mut self) {
        for plugin in self.plugins.values_mut().filter(|plugin| !plugin.disabled) {
            if let Err(error) = begin_fuel_budget(&mut plugin.store, &plugin.manifest.limits) {
                error!(plugin = %plugin.manifest.id, %error, "Failed to set tick fuel budget");
            }
        }
    }

    /// Dispatches the events of the other dimensions, each with its world.
    fn dispatch_elsewhere(&mut self, ecs_world: &mut bevy_ecs::world::World) {
        use crate::dimension::{Dimension, within, worlds};
        use crate::ecs::events::EventBuffer;
        let noisy: Vec<Dimension> = worlds(ecs_world)
            .skip(1)
            .filter(|world| {
                world
                    .get_resource::<EventBuffer>()
                    .is_some_and(|events| !events.is_empty())
            })
            .map(Dimension::of)
            .collect();
        for dimension in noisy {
            within(ecs_world, dimension, |world| {
                let events = world.resource_mut::<EventBuffer>().drain();
                self.dispatch_events(events, world);
            });
        }
    }

    /// Plugin side of server shutdown: dispatch the events still buffered
    /// (the server queues a `PlayerQuit` for every online player first), with no
    /// `Tick`, then call `on-unload` on every plugin ([`Self::unload_all`]).
    pub fn shutdown(&mut self, ecs_world: &mut bevy_ecs::world::World) {
        let events = ecs_world
            .get_resource_mut::<crate::ecs::events::EventBuffer>()
            .map(|mut buffer| buffer.drain())
            .unwrap_or_default();
        self.refuel();
        self.dispatch_events(events, ecs_world);
        self.dispatch_elsewhere(ecs_world);
        self.unload_all(ecs_world);
    }

    /// Dispatch `all_events` in order to subscribed plugins, then run the
    /// default behaviour of every event no plugin cancelled.
    fn dispatch_events(
        &mut self,
        all_events: Vec<ServerEvent>,
        ecs_world: &mut bevy_ecs::world::World,
    ) {
        if all_events.is_empty() {
            return;
        }

        // Track cancelled event indices
        let mut cancelled_indices = std::collections::HashSet::new();

        for plugin in self.plugins.values_mut() {
            if plugin.disabled {
                continue;
            }
            plugin.store.data_mut().pending_actions.clear();

            for (index, event) in all_events.iter().enumerate() {
                if index > 0
                    && cancelled_indices.contains(&(index - 1))
                    && placement_depends_on_interaction(&all_events[index - 1], event)
                {
                    cancelled_indices.insert(index);
                    continue;
                }
                // A plugin disabled by a trap earlier in this tick receives
                // nothing more; its subscriptions no longer cancel anything.
                if plugin.disabled || !is_delivered_to(event, &plugin.manifest) {
                    continue;
                }
                if cancelled_indices.contains(&index) {
                    continue;
                }

                let cancelled = Self::dispatch_event(plugin, event, ecs_world);

                // Drain pending actions after each call
                let actions: Vec<PluginAction> =
                    std::mem::take(&mut plugin.store.data_mut().pending_actions);
                crate::server::game::queue_actions(ecs_world, actions);

                if cancelled {
                    cancelled_indices.insert(index);
                }
            }
        }

        // Execute default behavior for non-cancelled events
        for (index, event) in all_events.into_iter().enumerate() {
            if !cancelled_indices.contains(&index) {
                Self::execute_default_behavior(event, ecs_world);
            } else {
                crate::server::game::reject_block_event(ecs_world, &event);
            }
        }
    }

    /// Call `on-unload` on every loaded plugin and drop them all.
    ///
    /// The World is attached for the call like any other invocation, with a fresh
    /// fuel budget and [`PLUGIN_UNLOAD_DEADLINE`] of wall-clock time. Actions a plugin requests in `on-unload` are queued in the
    /// `ActionQueue`; at server shutdown no further tick runs, so they are not
    /// applied. A trap is logged and does not stop the other plugins unloading.
    /// Pending plugins never ran `on-load`, and a plugin disabled by a trap
    /// cannot be entered again, so both are dropped without a call.
    pub fn unload_all(&mut self, world: &mut bevy_ecs::world::World) {
        self.pending.clear();
        for (id, mut plugin) in self.plugins.drain() {
            if plugin.disabled {
                info!(%id, "Disabled plugin dropped without on-unload");
                continue;
            }
            let result = with_world(&mut plugin.store, world, |store| -> anyhow::Result<()> {
                begin_fuel_budget(store, &plugin.manifest.limits)?;
                store.set_epoch_deadline(deadline_epochs(PLUGIN_UNLOAD_DEADLINE));
                plugin.bindings.call_on_unload(&mut *store)
            });
            let actions = std::mem::take(&mut plugin.store.data_mut().pending_actions);
            // A failed on-unload is rolled back like any other failed call.
            let actions = if result.is_ok() { actions } else { Vec::new() };
            if let Some(mut queue) = world.get_resource_mut::<crate::ecs::events::ActionQueue>() {
                for action in actions {
                    queue.push(action);
                }
            }
            match result {
                Ok(()) => info!(%id, "Plugin unloaded"),
                Err(error) => error!(%id, %error, "Plugin on-unload failed"),
            }
        }
    }

    /// Dispatch a single ServerEvent to a plugin's typed export.
    /// Returns `true` if the event was cancelled by the plugin.
    ///
    /// If the call fails (a trap, fuel or the epoch deadline), the plugin is
    /// disabled with one `error!`. That event itself fails closed when it is
    /// cancellable; later events skip the plugin as if it were not subscribed.
    fn dispatch_event(
        plugin: &mut LoadedPlugin,
        event: &ServerEvent,
        world: &mut bevy_ecs::world::World,
    ) -> bool {
        struct Invocation<'a> {
            store: &'a mut Store<HostContext>,
            bindings: &'a UnastarPlugin,
        }
        let result = with_world(&mut plugin.store, world, |store| {
            prepare_invocation(store);
            let mut plugin = Invocation {
                store,
                bindings: &plugin.bindings,
            };
            match event {
                ServerEvent::Tick { tick_id } => plugin
                    .bindings
                    .call_on_tick(&mut plugin.store, *tick_id)
                    .map(|_| false),
                ServerEvent::PlayerJoin {
                    entity, username, ..
                } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    plugin
                        .bindings
                        .call_on_player_join(&mut plugin.store, handle, username)
                        .map(|_| false)
                }
                ServerEvent::PlayerQuit { entity, .. } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    plugin
                        .bindings
                        .call_on_player_quit(&mut plugin.store, handle)
                        .map(|_| false)
                }
                ServerEvent::PlayerChat {
                    entity, message, ..
                } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    plugin
                        .bindings
                        .call_on_player_chat(&mut plugin.store, handle, message)
                        .map(|allow| !allow)
                }
                ServerEvent::BlockBreak {
                    entity,
                    position,
                    block_id,
                    ..
                } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    let pos = wit_types::BlockPos {
                        x: position.0,
                        y: position.1,
                        z: position.2,
                    };
                    plugin
                        .bindings
                        .call_on_block_break(&mut plugin.store, handle, pos, *block_id)
                        .map(|allow| !allow)
                }
                ServerEvent::BlockPlace {
                    entity,
                    position,
                    block_id,
                    ..
                } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    let pos = wit_types::BlockPos {
                        x: position.0,
                        y: position.1,
                        z: position.2,
                    };
                    plugin
                        .bindings
                        .call_on_block_place(&mut plugin.store, handle, pos, *block_id)
                        .map(|allow| !allow)
                }
                ServerEvent::PlayerMove { entity, from, to } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    let from_v = wit_types::Vec3 {
                        x: from.0,
                        y: from.1,
                        z: from.2,
                    };
                    let to_v = wit_types::Vec3 {
                        x: to.0,
                        y: to.1,
                        z: to.2,
                    };
                    plugin
                        .bindings
                        .call_on_player_move(&mut plugin.store, handle, from_v, to_v)
                        .map(|_| false)
                }
                ServerEvent::PlayerJump { entity } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    plugin
                        .bindings
                        .call_on_player_jump(&mut plugin.store, handle)
                        .map(|_| false)
                }
                ServerEvent::PlayerToggleSneak {
                    entity,
                    is_sneaking,
                } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    plugin
                        .bindings
                        .call_on_player_toggle_sneak(&mut plugin.store, handle, *is_sneaking)
                        .map(|_| false)
                }
                ServerEvent::PlayerToggleSprint {
                    entity,
                    is_sprinting,
                } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    plugin
                        .bindings
                        .call_on_player_toggle_sprint(&mut plugin.store, handle, *is_sprinting)
                        .map(|_| false)
                }
                ServerEvent::PlayerHeldSlotChange {
                    entity,
                    old_slot,
                    new_slot,
                } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    plugin
                        .bindings
                        .call_on_player_held_slot_change(
                            &mut plugin.store,
                            handle,
                            *old_slot,
                            *new_slot,
                        )
                        .map(|_| false)
                }
                ServerEvent::PlayerStartBreak {
                    entity,
                    position,
                    face,
                } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    let pos = wit_types::BlockPos {
                        x: position.0,
                        y: position.1,
                        z: position.2,
                    };
                    plugin
                        .bindings
                        .call_on_player_start_break(&mut plugin.store, handle, pos, *face)
                        .map(|_| false)
                }
                ServerEvent::PlayerInteractBlock {
                    entity,
                    position,
                    face,
                } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    let pos = wit_types::BlockPos {
                        x: position.0,
                        y: position.1,
                        z: position.2,
                    };
                    plugin
                        .bindings
                        .call_on_player_interact_block(&mut plugin.store, handle, pos, *face)
                        .map(|allow| !allow)
                }
                ServerEvent::PlayerItemUse { entity } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    plugin
                        .bindings
                        .call_on_player_item_use(&mut plugin.store, handle)
                        .map(|_| false)
                }
                ServerEvent::PlayerSwing { entity } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    plugin
                        .bindings
                        .call_on_player_swing(&mut plugin.store, handle)
                        .map(|_| false)
                }
                ServerEvent::FormResponse {
                    entity,
                    form_id,
                    answer,
                    ..
                } => {
                    use crate::server::game::forms::Answer;
                    let handle = make_player_handle(plugin.store, *entity);
                    let answer = match answer {
                        Answer::Given(json) => wit_types::FormAnswer::Answered(json.clone()),
                        Answer::Closed => wit_types::FormAnswer::Closed,
                        Answer::Busy => wit_types::FormAnswer::Busy,
                    };
                    plugin
                        .bindings
                        .call_on_form_response(&mut plugin.store, handle, *form_id, &answer)
                        .map(|_| false)
                }
                ServerEvent::ClientMessage {
                    entity, message, ..
                } => {
                    let handle = make_player_handle(plugin.store, *entity);
                    plugin
                        .bindings
                        .call_on_client_message(
                            &mut plugin.store,
                            handle,
                            &shown::client_message(message),
                        )
                        .map(|_| false)
                }
                ServerEvent::Timer { id, .. } => plugin
                    .bindings
                    .call_on_timer(&mut plugin.store, *id)
                    .map(|_| false),
            }
        });

        match result {
            Ok(cancelled) => cancelled,
            Err(e) => {
                // A failed call is rolled back: nothing it requested is applied.
                plugin.store.data_mut().pending_actions.clear();
                plugin.disabled = true;
                error!(
                    plugin = %plugin.manifest.id,
                    error = %e,
                    "Plugin trapped; it is disabled until the server restarts"
                );
                matches!(
                    event,
                    ServerEvent::PlayerChat { .. }
                        | ServerEvent::BlockPlace { .. }
                        | ServerEvent::BlockBreak { .. }
                        | ServerEvent::PlayerInteractBlock { .. }
                )
            }
        }
    }

    /// Execute the default server behavior for an event (e.g., broadcasting chat).
    fn execute_default_behavior(event: ServerEvent, world: &mut bevy_ecs::world::World) {
        if matches!(
            event,
            ServerEvent::BlockPlace { .. } | ServerEvent::BlockBreak { .. }
        ) {
            crate::server::game::commit_block_event(world, &event);
            return;
        }
        if let ServerEvent::PlayerChat {
            entity,
            player_id: _,
            message,
        } = event
        {
            let packet = chat_line(world, entity, &message);
            crate::dimension::broadcast(world, &packet.into());
        }
    }
}

/// What everyone is sent of a chat message, as BDS 1.26.51 passes it on
/// (`server/game/testdata/pvp-race-queue.jsonl`): the sender's name ends in a
/// formatting reset, and the XUID is the one its login proved, empty without one.
fn chat_line(
    world: &bevy_ecs::world::World,
    sender: Entity,
    message: &str,
) -> jolyne::valentine::TextPacket {
    use crate::entity::components::{PlayerName, PlayerSession};
    use jolyne::valentine::{
        TextPacket, TextPacketBody, TextPacketPayloadAuthorAndMessage,
        TextPacketPayloadAuthorAndMessageMessageType,
    };
    let name = world
        .get::<PlayerName>(sender)
        .map_or("Unknown", |name| name.0.as_str());
    let xuid = world
        .get::<PlayerSession>(sender)
        .and_then(|session| session.xuid.as_deref())
        .unwrap_or_default();
    TextPacket {
        localize: false,
        body: TextPacketBody::AuthorAndMessage(TextPacketPayloadAuthorAndMessage {
            message_type: TextPacketPayloadAuthorAndMessageMessageType::Chat,
            player_name: format!("{name}\u{a7}r").into(),
            message: message.into(),
        }),
        senders_xuid: xuid.into(),
        platform_id: "".into(),
        filtered_message: None,
    }
}

/// Create a new player resource handle for passing to WIT exports.
fn make_player_handle(
    store: &mut Store<HostContext>,
    entity: Entity,
) -> Resource<wit_types::Player> {
    store.data_mut().new_player_resource(entity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::manifest::PluginLimits;
    use wit_bindings::unastar::plugin::host::Host;

    fn engine() -> Engine {
        let mut config = wasmtime::Config::new();
        config.consume_fuel(true).epoch_interruption(true);
        Engine::new(&config).unwrap()
    }

    fn store(engine: &Engine, limits: &PluginLimits) -> Store<HostContext> {
        create_store(
            engine,
            WasiCtx::builder().build(),
            PluginId("test".into()),
            limits,
        )
        .unwrap()
    }

    /// Real component exports, with canonical ABI lifting and host imports.
    /// Keeping the fixture as WAT avoids needing a wasm32 target in host tests.
    fn component(engine: &Engine, allow: bool) -> Component {
        component_with_marker(engine, allow, 0)
    }

    /// Like [`component`], but `on-timer` and `on-unload` call
    /// `set-block((0, 0, 0), marker)` (and `on-player-quit` uses `marker + 100`)
    /// so tests can see which plugin and export was called in the `ActionQueue`.
    /// (Plain [`component`] uses marker 0, which tests ignore.)
    fn component_with_marker(engine: &Engine, allow: bool, marker: u32) -> Component {
        build_component(engine, allow, marker, false, false)
    }

    /// Like [`component_with_marker`], but `on-unload` first spins through a
    /// long countdown loop, so it outlives an event callback's epoch deadline.
    fn slow_unload_component(engine: &Engine, marker: u32) -> Component {
        build_component(engine, true, marker, false, true)
    }

    /// Like [`component_with_marker`], but every cancellable export calls
    /// `set-block((0, 0, 0), marker)` and then traps.
    fn trapping_component(engine: &Engine, marker: u32) -> Component {
        build_component(engine, true, marker, true, false)
    }

    fn build_component(
        engine: &Engine,
        allow: bool,
        marker: u32,
        trap: bool,
        slow_unload: bool,
    ) -> Component {
        let exports = [
            ("on-load", "", "", false),
            ("on-unload", "", "", false),
            ("on-tick", "(param \"tick-id\" u64)", "i64", false),
            (
                "on-player-join",
                "(param \"player\" (borrow $player)) (param \"username\" string)",
                "i32 i32 i32",
                false,
            ),
            (
                "on-player-quit",
                "(param \"player\" (borrow $player))",
                "i32",
                false,
            ),
            (
                "on-player-chat",
                "(param \"player\" (borrow $player)) (param \"message\" string)",
                "i32 i32 i32",
                true,
            ),
            (
                "on-block-break",
                "(param \"player\" (borrow $player)) (param \"position\" $pos) (param \"block-id\" u32)",
                "i32 i32 i32 i32 i32",
                true,
            ),
            (
                "on-block-place",
                "(param \"player\" (borrow $player)) (param \"position\" $pos) (param \"block-id\" u32)",
                "i32 i32 i32 i32 i32",
                true,
            ),
            (
                "on-player-move",
                "(param \"player\" (borrow $player)) (param \"old-position\" $vec) (param \"new-position\" $vec)",
                "i32 f64 f64 f64 f64 f64 f64",
                false,
            ),
            (
                "on-player-jump",
                "(param \"player\" (borrow $player))",
                "i32",
                false,
            ),
            (
                "on-player-toggle-sneak",
                "(param \"player\" (borrow $player)) (param \"is-sneaking\" bool)",
                "i32 i32",
                false,
            ),
            (
                "on-player-toggle-sprint",
                "(param \"player\" (borrow $player)) (param \"is-sprinting\" bool)",
                "i32 i32",
                false,
            ),
            (
                "on-player-held-slot-change",
                "(param \"player\" (borrow $player)) (param \"old-slot\" u8) (param \"new-slot\" u8)",
                "i32 i32 i32",
                false,
            ),
            (
                "on-player-start-break",
                "(param \"player\" (borrow $player)) (param \"position\" $pos) (param \"face\" u8)",
                "i32 i32 i32 i32 i32",
                false,
            ),
            (
                "on-player-interact-block",
                "(param \"player\" (borrow $player)) (param \"position\" $pos) (param \"face\" u8)",
                "i32 i32 i32 i32 i32",
                true,
            ),
            (
                "on-player-item-use",
                "(param \"player\" (borrow $player))",
                "i32",
                false,
            ),
            (
                "on-player-swing",
                "(param \"player\" (borrow $player))",
                "i32",
                false,
            ),
            ("on-timer", "(param \"timer-id\" u64)", "i64", false),
            (
                "on-form-response",
                "(param \"player\" (borrow $player)) (param \"form-id\" u32) (param \"answer\" $form-answer)",
                "i32 i32 i32 i32 i32",
                false,
            ),
            (
                "on-client-message",
                "(param \"player\" (borrow $player)) (param \"message\" $client-message)",
                "i32 i32 i32 i32 i32 i32 i32 i32 i32 i64 i32",
                false,
            ),
        ];
        let mut wat = String::from(
            r#"(component $root
            (import "unastar:plugin/types@0.3.0" (instance $types
                (export "player" (type (sub resource)))
                (type $pos (record (field "x" s32) (field "y" s32) (field "z" s32)))
                (export "block-pos" (type (eq $pos)))
                (type $vec (record (field "x" f64) (field "y" f64) (field "z" f64)))
                (export "vec3" (type (eq $vec)))
                (type $answer (variant (case "answered" string) (case "closed") (case "busy")))
                (export "form-answer" (type (eq $answer)))
                (type $value-def (variant (case "number" f64) (case "truth" bool) (case "text" string)))
                (export "data-value" (type $value (eq $value-def)))
                (type $path-def (record (field "store" string) (field "property" string)
                    (field "path" string) (field "value" $value)))
                (export "data-path" (type $path (eq $path-def)))
                (type $closed-def (record (field "id" u32) (field "reason" string)))
                (export "closed-screen" (type $closed (eq $closed-def)))
                (type $script-def (record (field "id" string) (field "message" string)))
                (export "script-message" (type $script (eq $script-def)))
                (type $party-def (record (field "cookie" string) (field "accepted" bool)))
                (export "party-answer" (type $party (eq $party-def)))
                (type $message-def (variant (case "screen-closed" $closed) (case "data-changed" $path)
                    (case "script" $script) (case "party-answered" $party)))
                (export "client-message" (type (eq $message-def)))))
            (alias export $types "player" (type $player))
            (alias export $types "block-pos" (type $pos))
            (alias export $types "vec3" (type $vec))
            (alias export $types "form-answer" (type $form-answer))
            (alias export $types "client-message" (type $client-message))
            (core func $player-drop (canon resource.drop $player))
            (import "unastar:plugin/host@0.3.0" (instance $host
                (alias outer $root $pos (type $host-pos))
                (export "get-tick-id" (func (result u64)))
                (export "set-block" (func (param "pos" $host-pos) (param "block-id" u32)))))
            (alias export $host "get-tick-id" (func $tick))
            (alias export $host "set-block" (func $set-block))
            (core func $tick-lowered (canon lower (func $tick)))
            (core func $set-block-lowered (canon lower (func $set-block)))
            (core module $module
                (import "host" "tick" (func $tick (result i64)))
                (import "host" "set-block" (func $set-block (param i32 i32 i32 i32)))
                (import "host" "drop-player" (func $drop-player (param i32)))
                (memory (export "memory") 1)
                (func (export "realloc") (param i32 i32 i32 i32) (result i32) i32.const 0)
        "#,
        );
        for (name, signature, params, returns_bool) in exports {
            let params = if params.is_empty() {
                String::new()
            } else {
                format!("(param {params})")
            };
            let body = if name == "on-load" {
                "call $tick i64.const 42 i64.ne if unreachable end".to_string()
            } else if name == "on-unload" && slow_unload {
                format!(
                    "(local $i i32) i32.const 50000000 local.set $i
                    (block $done (loop $spin
                        local.get $i i32.eqz br_if $done
                        local.get $i i32.const 1 i32.sub local.set $i
                        br $spin))
                    i32.const 0 i32.const 0 i32.const 0 i32.const {marker} call $set-block"
                )
            } else if name == "on-player-quit" {
                format!(
                    "i32.const 0 i32.const 0 i32.const 0 i32.const {} call $set-block",
                    marker + 100
                )
            } else if name == "on-form-response" {
                // The form's id and the case of its answer, as a position.
                format!("local.get 1 local.get 2 i32.const 0 i32.const {marker} call $set-block")
            } else if name == "on-client-message" {
                // The case of the message, as a position.
                format!("local.get 1 i32.const 0 i32.const 0 i32.const {marker} call $set-block")
            } else if name == "on-timer" || name == "on-unload" {
                format!("i32.const 0 i32.const 0 i32.const 0 i32.const {marker} call $set-block")
            } else if returns_bool && trap {
                format!(
                    "i32.const 0 i32.const 0 i32.const 0 i32.const {marker} call $set-block unreachable"
                )
            } else if returns_bool {
                format!("i32.const {}", u8::from(allow))
            } else {
                String::new()
            };
            let result = if returns_bool { "(result i32)" } else { "" };
            wat.push_str(&format!(
                "(func (export \"{name}\") {params} {result} {body} {})",
                if signature.contains("borrow") {
                    "local.get 0 call $drop-player"
                } else {
                    ""
                }
            ));
        }
        wat.push_str(
            r#")
            (core instance $host-core
                (export "tick" (func $tick-lowered))
                (export "set-block" (func $set-block-lowered))
                (export "drop-player" (func $player-drop)))
            (core instance $instance (instantiate $module (with "host" (instance $host-core))))
        "#,
        );
        for (name, params, _, returns_bool) in exports {
            let result = if returns_bool { "(result bool)" } else { "" };
            wat.push_str(&format!(
                "(func (export \"{name}\") {params} {result}
                    (canon lift (core func $instance \"{name}\")
                        (memory $instance \"memory\") (realloc (func $instance \"realloc\"))))"
            ));
        }
        wat.push(')');
        Component::new(engine, wat).unwrap()
    }

    #[test]
    fn real_plugin_load_reads_world_and_chat_cancellation_prevents_delivery() {
        for allow in [false, true] {
            let engine = engine();
            let manifest = PluginManifest {
                id: PluginId("test".into()),
                name: "test".into(),
                version: "1".into(),
                api_version: "0.3.0".into(),
                capabilities: Default::default(),
                subscriptions: [crate::ecs::events::EventKind::PlayerChat].into(),
                limits: PluginLimits::default(),
            };
            let pending = PendingPlugin {
                component: component(&engine, allow),
                store: store(&engine, &manifest.limits),
                manifest,
            };
            let mut manager = PluginManager {
                engine,
                plugins: HashMap::new(),
                pending: vec![pending],
                tps: TpsMeter::default(),
            };
            let mut world = bevy_ecs::world::World::new();
            world.insert_resource(crate::ecs::resources::TickCounter { current: 42 });
            world.insert_resource(crate::ecs::events::ActionQueue::default());
            let (tx, mut rx) = tokio::sync::mpsc::channel(8);
            let entity = world
                .spawn((
                    crate::entity::components::PlayerName("Alice".into()),
                    crate::entity::components::PlayerSession::new(
                        1,
                        "Alice".into(),
                        None,
                        None,
                        tx,
                    ),
                ))
                .id();
            let mut events = crate::ecs::events::EventBuffer::default();
            events.push(ServerEvent::PlayerChat {
                entity,
                player_id: "test".into(),
                message: "hello".into(),
            });
            world.insert_resource(events);
            manager.tick(&mut world);
            assert_eq!(manager.plugins.len(), 1, "on-load host query must succeed");
            assert!(
                manager
                    .plugins
                    .values()
                    .all(|plugin| plugin.store.data().world_ptr.is_null())
            );
            if allow {
                assert!(matches!(
                    rx.try_recv().unwrap().data,
                    jolyne::valentine::McpePacketData::TextPacket(_)
                ));
            }
            assert!(
                rx.try_recv().is_err(),
                "cancelled chat must not deliver; allowed chat delivers once"
            );
            manager.tick(&mut world);
            assert!(rx.try_recv().is_err(), "drained chat must not be replayed");
            let plugin = manager.plugins.values_mut().next().unwrap();
            for event in [
                ServerEvent::BlockPlace {
                    entity,
                    player_id: "test".into(),
                    position: (0, 1, 0),
                    block_id: 1,
                    clicked: (0, 0, 0),
                    face: 1,
                },
                ServerEvent::BlockBreak {
                    entity,
                    player_id: "test".into(),
                    position: (0, 1, 0),
                    block_id: 1,
                },
            ] {
                assert_eq!(
                    PluginManager::dispatch_event(plugin, &event, &mut world),
                    !allow
                );
                assert!(plugin.store.data().world_ptr.is_null());
            }
        }
    }

    #[test]
    fn an_answered_form_reaches_only_the_plugin_that_showed_it() {
        use crate::ecs::events::EventKind;
        let engine = engine();
        let mut manager = PluginManager {
            plugins: HashMap::new(),
            pending: vec![
                pending(&engine, manifest("owner", &[EventKind::FormResponse]), 1),
                pending(&engine, manifest("other", &[EventKind::FormResponse]), 2),
            ],
            engine,
            tps: TpsMeter::default(),
        };
        let mut world = bevy_ecs::world::World::new();
        world.insert_resource(crate::ecs::resources::TickCounter { current: 42 });
        world.insert_resource(crate::ecs::events::ActionQueue::default());
        let entity = world.spawn_empty().id();
        let mut events = crate::ecs::events::EventBuffer::default();
        use crate::server::game::forms::Answer;
        for (form_id, answer) in [
            (7, Answer::Given("true".into())),
            (8, Answer::Closed),
            (9, Answer::Busy),
        ] {
            events.push(ServerEvent::FormResponse {
                entity,
                plugin_id: PluginId("owner".into()),
                form_id,
                answer,
            });
        }
        world.insert_resource(events);
        manager.tick(&mut world);
        let called: Vec<((i32, i32, i32), u32)> = world
            .resource_mut::<crate::ecs::events::ActionQueue>()
            .drain()
            .into_iter()
            .filter_map(|action| match action {
                PluginAction::SetBlock { position, block_id } => Some((position, block_id)),
                _ => None,
            })
            .collect();
        assert_eq!(called, [((7, 0, 0), 1), ((8, 1, 0), 1), ((9, 2, 0), 1)]);
    }

    /// What a client answers reaches the plugin that asked; a script's message
    /// both.
    #[test]
    fn a_clients_answer_reaches_the_plugin_that_asked() {
        use crate::ecs::events::EventKind;
        use crate::server::game::shown::ClientMessage;
        use jolyne::valentine::types::BedrockDduiDataStoreUpdateData as Data;
        let engine = engine();
        let mut manager = PluginManager {
            plugins: HashMap::new(),
            pending: vec![
                pending(&engine, manifest("owner", &[EventKind::ClientMessage]), 1),
                pending(&engine, manifest("other", &[EventKind::ClientMessage]), 2),
            ],
            engine,
            tps: TpsMeter::default(),
        };
        let mut world = bevy_ecs::world::World::new();
        world.insert_resource(crate::ecs::resources::TickCounter { current: 42 });
        world.insert_resource(crate::ecs::events::ActionQueue::default());
        let entity = world.spawn_empty().id();
        let mut events = crate::ecs::events::EventBuffer::default();
        let owner = || Some(PluginId("owner".into()));
        let changed = |value| ClientMessage::DataChanged {
            store: "s".into(),
            property: "p".into(),
            path: "a".into(),
            value,
        };
        for (plugin_id, message) in [
            (
                owner(),
                ClientMessage::ScreenClosed {
                    id: 7,
                    reason: "clientcanceled",
                },
            ),
            (owner(), changed(Data::Double(0.5))),
            (owner(), changed(Data::String("x".into()))),
            (
                None,
                ClientMessage::Script {
                    id: "a:b".into(),
                    message: "hi".into(),
                },
            ),
            (
                owner(),
                ClientMessage::PartyAnswered {
                    cookie: "c".into(),
                    accepted: true,
                },
            ),
        ] {
            events.push(ServerEvent::ClientMessage {
                entity,
                plugin_id,
                message,
            });
        }
        world.insert_resource(events);
        manager.tick(&mut world);
        let mut called: Vec<(u32, i32)> = world
            .resource_mut::<crate::ecs::events::ActionQueue>()
            .drain()
            .into_iter()
            .filter_map(|action| match action {
                PluginAction::SetBlock { position, block_id } => Some((block_id, position.0)),
                _ => None,
            })
            .collect();
        called.sort_unstable();
        assert_eq!(called, [(1, 0), (1, 1), (1, 1), (1, 2), (1, 3), (2, 2)]);
    }

    fn manifest(id: &str, subscriptions: &[crate::ecs::events::EventKind]) -> PluginManifest {
        PluginManifest {
            id: PluginId(id.into()),
            name: id.into(),
            version: "1".into(),
            api_version: "0.3.0".into(),
            capabilities: Default::default(),
            subscriptions: subscriptions.iter().copied().collect(),
            limits: PluginLimits::default(),
        }
    }

    fn pending(engine: &Engine, manifest: PluginManifest, marker: u32) -> PendingPlugin {
        PendingPlugin {
            component: component_with_marker(engine, true, marker),
            store: store(engine, &manifest.limits),
            manifest,
        }
    }

    /// Drain the `SetBlock` markers plugins queued, in queue order.
    fn queued_markers(world: &mut bevy_ecs::world::World) -> Vec<u32> {
        world
            .resource_mut::<crate::ecs::events::ActionQueue>()
            .drain()
            .into_iter()
            .filter_map(|action| match action {
                PluginAction::SetBlock { block_id, .. } => Some(block_id),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn fired_timer_reaches_only_the_plugin_that_set_it() {
        use crate::ecs::events::EventKind;
        let engine = engine();
        let mut manager = PluginManager {
            plugins: HashMap::new(),
            pending: vec![
                pending(&engine, manifest("owner", &[EventKind::Timer]), 1),
                pending(&engine, manifest("other", &[EventKind::Timer]), 2),
            ],
            engine,
            tps: TpsMeter::default(),
        };
        let mut world = bevy_ecs::world::World::new();
        world.insert_resource(crate::ecs::resources::TickCounter { current: 42 });
        world.insert_resource(crate::ecs::events::ActionQueue::default());
        let mut events = crate::ecs::events::EventBuffer::default();
        events.push(ServerEvent::Timer {
            id: 9,
            plugin_id: PluginId("owner".into()),
        });
        world.insert_resource(events);
        manager.tick(&mut world);
        assert_eq!(manager.plugins.len(), 2);
        assert_eq!(queued_markers(&mut world), [1]);
    }

    /// One chat event from `Alice`, with a session that records broadcasts.
    fn chat_world() -> (
        bevy_ecs::world::World,
        tokio::sync::mpsc::Receiver<jolyne::valentine::McpePacket>,
        Entity,
    ) {
        let mut world = bevy_ecs::world::World::new();
        world.insert_resource(crate::ecs::resources::TickCounter { current: 42 });
        world.insert_resource(crate::ecs::events::ActionQueue::default());
        world.insert_resource(crate::ecs::events::EventBuffer::default());
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let entity = world
            .spawn((
                crate::entity::components::PlayerName("Alice".into()),
                crate::entity::components::PlayerSession::new(1, "Alice".into(), None, None, tx),
            ))
            .id();
        (world, rx, entity)
    }

    fn push_chat(world: &mut bevy_ecs::world::World, entity: Entity) {
        world
            .resource_mut::<crate::ecs::events::EventBuffer>()
            .push(ServerEvent::PlayerChat {
                entity,
                player_id: "test".into(),
                message: "hello".into(),
            });
    }

    #[test]
    fn trapped_plugin_is_disabled_and_stops_cancelling_events() {
        use crate::ecs::events::EventKind;
        let engine = engine();
        let manifest = manifest("trapper", &[EventKind::PlayerChat]);
        let mut manager = PluginManager {
            plugins: HashMap::new(),
            pending: vec![PendingPlugin {
                component: trapping_component(&engine, 5),
                store: store(&engine, &manifest.limits),
                manifest,
            }],
            engine,
            tps: TpsMeter::default(),
        };
        let (mut world, mut rx, entity) = chat_world();

        push_chat(&mut world, entity);
        manager.tick(&mut world);
        assert!(rx.try_recv().is_err(), "the trapping call fails closed");
        assert!(manager.plugins.values().all(|plugin| plugin.disabled));

        push_chat(&mut world, entity);
        manager.tick(&mut world);
        assert!(
            rx.try_recv().is_ok(),
            "a disabled plugin no longer cancels its subscribed events"
        );
        assert!(rx.try_recv().is_err());

        queued_markers(&mut world);
        manager.unload_all(&mut world);
        assert!(
            queued_markers(&mut world).is_empty(),
            "on-unload is not called on a disabled plugin"
        );
    }

    #[test]
    fn trapped_call_actions_are_discarded() {
        use crate::ecs::events::EventKind;
        let engine = engine();
        let manifest = manifest("trapper", &[EventKind::PlayerChat]);
        let mut manager = PluginManager {
            plugins: HashMap::new(),
            pending: vec![PendingPlugin {
                component: trapping_component(&engine, 6),
                store: store(&engine, &manifest.limits),
                manifest,
            }],
            engine,
            tps: TpsMeter::default(),
        };
        let (mut world, _rx, entity) = chat_world();
        push_chat(&mut world, entity);
        manager.tick(&mut world);
        assert!(
            queued_markers(&mut world).is_empty(),
            "set-block requested before the trap must not apply"
        );
    }

    #[test]
    fn on_unload_runs_under_its_own_longer_deadline() {
        assert_eq!(deadline_epochs(PLUGIN_UNLOAD_DEADLINE), 200);
        let engine = engine();
        let mut slow = manifest("slow", &[]);
        slow.limits.fuel_per_tick = u64::MAX / 4;
        let mut manager = PluginManager {
            plugins: HashMap::new(),
            pending: vec![PendingPlugin {
                component: slow_unload_component(&engine, 8),
                store: store(&engine, &slow.limits),
                manifest: slow,
            }],
            engine,
            tps: TpsMeter::default(),
        };
        let mut world = bevy_ecs::world::World::new();
        world.insert_resource(crate::ecs::resources::TickCounter { current: 42 });
        world.insert_resource(crate::ecs::events::ActionQueue::default());
        world.insert_resource(crate::ecs::events::EventBuffer::default());
        manager.tick(&mut world);
        assert_eq!(manager.plugins.len(), 1);
        // Advance the epoch 50 times while on-unload spins: past an event
        // callback's two-epoch deadline, well inside the unload deadline.
        let epochs = manager.engine.clone();
        let ticker = std::thread::spawn(move || {
            for _ in 0..50 {
                let step = std::time::Instant::now();
                while step.elapsed() < std::time::Duration::from_micros(500) {
                    std::hint::spin_loop();
                }
                epochs.increment_epoch();
            }
        });
        manager.unload_all(&mut world);
        ticker.join().unwrap();
        assert_eq!(queued_markers(&mut world), [8], "on-unload completed");
    }

    #[test]
    fn shutdown_delivers_buffered_quits_before_unloading() {
        use crate::ecs::events::EventKind;
        let engine = engine();
        let mut manager = PluginManager {
            plugins: HashMap::new(),
            pending: vec![pending(
                &engine,
                manifest("tracker", &[EventKind::PlayerQuit, EventKind::Tick]),
                1,
            )],
            engine,
            tps: TpsMeter::default(),
        };
        let mut world = bevy_ecs::world::World::new();
        world.insert_resource(crate::ecs::resources::TickCounter { current: 42 });
        world.insert_resource(crate::ecs::events::ActionQueue::default());
        world.insert_resource(crate::ecs::events::EventBuffer::default());
        manager.tick(&mut world);
        let player = world.spawn_empty().id();
        world
            .resource_mut::<crate::ecs::events::EventBuffer>()
            .push(ServerEvent::PlayerQuit { entity: player });
        manager.shutdown(&mut world);
        assert!(manager.plugins.is_empty());
        assert_eq!(
            queued_markers(&mut world),
            [101, 1],
            "on-player-quit, then on-unload"
        );
    }

    #[test]
    fn unload_all_calls_on_unload_and_drops_every_plugin() {
        use crate::ecs::events::EventKind;
        let engine = engine();
        let mut manager = PluginManager {
            plugins: HashMap::new(),
            pending: vec![pending(&engine, manifest("first", &[EventKind::Tick]), 3)],
            engine,
            tps: TpsMeter::default(),
        };
        let mut world = bevy_ecs::world::World::new();
        world.insert_resource(crate::ecs::resources::TickCounter { current: 42 });
        world.insert_resource(crate::ecs::events::ActionQueue::default());
        world.insert_resource(crate::ecs::events::EventBuffer::default());
        manager.tick(&mut world);
        assert_eq!(manager.plugins.len(), 1);
        assert!(queued_markers(&mut world).is_empty());
        manager
            .pending
            .push(pending(&manager.engine, manifest("never-loaded", &[]), 4));
        manager.unload_all(&mut world);
        assert!(manager.plugins.is_empty() && manager.pending.is_empty());
        assert_eq!(queued_markers(&mut world), [3]);
    }

    #[test]
    fn cancelled_place_leaves_world_and_owned_stack_unchanged() {
        use crate::ecs::events::EventKind;
        use crate::entity::components::{GameMode, HeldSlot, MainInventory, Position};
        use crate::server::game::types::{BlockRegistryResource, ItemRegistryResource};
        use crate::world::chunk::{Chunk, blocks};
        use crate::world::ecs::{BlockBroadcastEvent, ChunkData, ChunkManager, ChunkPosition};
        use std::sync::Arc;
        for (allow, subscription) in [
            (false, EventKind::BlockPlace),
            (true, EventKind::BlockPlace),
            (false, EventKind::PlayerInteractBlock),
        ] {
            let engine = engine();
            let manifest = PluginManifest {
                id: PluginId("test".into()),
                name: "test".into(),
                version: "1".into(),
                api_version: "0.3.0".into(),
                capabilities: Default::default(),
                subscriptions: [subscription].into(),
                limits: PluginLimits::default(),
            };
            let pending = PendingPlugin {
                component: component(&engine, allow),
                store: store(&engine, &manifest.limits),
                manifest,
            };
            let mut manager = PluginManager {
                engine,
                plugins: HashMap::new(),
                pending: vec![pending],
                tps: TpsMeter::default(),
            };
            let mut world = bevy_ecs::world::World::new();
            world.insert_resource(crate::ecs::resources::TickCounter { current: 42 });
            world.insert_resource(crate::ecs::events::ActionQueue::default());
            world.insert_resource(bevy_ecs::message::Messages::<BlockBroadcastEvent>::default());
            world.insert_resource(ChunkManager::new(
                crate::world::WorldConfig::void_spawn_platform(1),
            ));
            let chunk = world.spawn(ChunkData::new(Chunk::new(0, 0))).id();
            world
                .resource_mut::<ChunkManager>()
                .insert(ChunkPosition::new(0, 0), chunk);
            let mut items = crate::registry::ItemRegistry::new();
            items.load_vanilla();
            world.insert_resource(ItemRegistryResource(Arc::new(items)));
            world.insert_resource(BlockRegistryResource(Arc::new(
                crate::registry::BlockRegistry::vanilla().clone(),
            )));
            let mut inventory = MainInventory::default();
            inventory
                .0
                .set_item(0, crate::item::test_support::stack("minecraft:stone", 2))
                .unwrap();
            let entity = world
                .spawn((
                    inventory,
                    HeldSlot::default(),
                    GameMode::Survival,
                    Position(glam::DVec3::new(1.0, 64.0, 1.0)),
                ))
                .id();
            let mut events = crate::ecs::events::EventBuffer::default();
            events.push(ServerEvent::PlayerInteractBlock {
                entity,
                position: (1, 64, 1),
                face: 1,
            });
            events.push(ServerEvent::BlockPlace {
                entity,
                player_id: "test".into(),
                position: (1, 65, 1),
                block_id: *blocks::STONE,
                clicked: (1, 64, 1),
                face: 1,
            });
            world.insert_resource(events);
            manager.tick(&mut world);
            assert_eq!(manager.plugins.len(), 1);
            assert_eq!(
                world
                    .get::<ChunkData>(chunk)
                    .unwrap()
                    .inner
                    .get_block(1, 65, 1),
                if allow { *blocks::STONE } else { *blocks::AIR }
            );
            assert_eq!(
                world
                    .get::<MainInventory>(entity)
                    .unwrap()
                    .0
                    .item(0)
                    .unwrap()
                    .count,
                if allow { 1 } else { 2 }
            );
        }
    }

    /// The chat BDS 1.26.51 passed on in the race recording, from a player whose
    /// login proved no XUID: the same packet.
    #[test]
    fn chat_is_passed_on_like_bds() {
        use crate::entity::components::{PlayerName, PlayerSession};
        use crate::server::game::capture_replay::decode;
        use jolyne::valentine::{McpePacketData, TextPacketBody};

        let recorded = |from: &str| {
            include_str!("../server/game/testdata/pvp-race-queue.jsonl")
                .lines()
                .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
                .filter(|record| record["name"] == "TextPacket" && record["dir"] == from)
                .find_map(|record| match decode(record["hex"].as_str().unwrap()) {
                    McpePacketData::TextPacket(text)
                        if matches!(text.body, TextPacketBody::AuthorAndMessage(_)) =>
                    {
                        Some(text)
                    }
                    _ => None,
                })
                .expect("a chat line")
        };
        let said = recorded("c2s");
        let TextPacketBody::AuthorAndMessage(line) = &said.body else {
            unreachable!()
        };
        let mut world = bevy_ecs::world::World::new();
        let (tx, _rx) = tokio::sync::mpsc::channel(8);
        let name = line.player_name.to_string();
        let sender = world
            .spawn((
                PlayerName(name.clone()),
                PlayerSession::new(1, name, None, None, tx),
            ))
            .id();
        assert_eq!(
            chat_line(&world, sender, &line.message),
            recorded("s2c"),
            "from {said:?}"
        );
    }

    #[test]
    fn chat_without_plugins_delivers_once() {
        let mut manager = PluginManager {
            engine: engine(),
            plugins: HashMap::new(),
            pending: Vec::new(),
            tps: TpsMeter::default(),
        };
        let mut world = bevy_ecs::world::World::new();
        world.insert_resource(crate::ecs::resources::TickCounter::default());
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let entity = world
            .spawn((
                crate::entity::components::PlayerName("Alice".into()),
                crate::entity::components::PlayerSession::new(1, "Alice".into(), None, None, tx),
            ))
            .id();
        let mut events = crate::ecs::events::EventBuffer::default();
        events.push(ServerEvent::PlayerChat {
            entity,
            player_id: "test".into(),
            message: "hello".into(),
        });
        world.insert_resource(events);
        manager.tick(&mut world);
        assert!(matches!(
            rx.try_recv().unwrap().data,
            jolyne::valentine::McpePacketData::TextPacket(_)
        ));
        assert!(rx.try_recv().is_err());
        manager.tick(&mut world);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn loading_wasm_host_calls_observe_world_and_clear_attachment() {
        let engine = engine();
        let mut store = store(&engine, &PluginLimits::default());
        let mut world = bevy_ecs::world::World::new();
        world.insert_resource(crate::ecs::resources::TickCounter { current: 42 });
        let mut linker = wasmtime::Linker::new(&engine);
        linker
            .func_wrap(
                "host",
                "tick",
                |mut caller: wasmtime::Caller<'_, HostContext>| {
                    caller.data_mut().get_tick_id().unwrap() as i64
                },
            )
            .unwrap();
        let module = wasmtime::Module::new(
            &engine,
            r#"
            (module
                (import "host" "tick" (func $tick (result i64)))
                (func $load
                    call $tick
                    i64.const 42
                    i64.ne
                    if unreachable end)
                (start $load))
        "#,
        )
        .unwrap();
        with_world(&mut store, &mut world, |store| {
            linker.instantiate(store, &module).unwrap();
        });
        assert!(store.data().world_ptr.is_null());
    }

    #[test]
    fn unknown_player_handle_is_an_error_not_a_panic() {
        use wit_bindings::unastar::plugin::types::HostPlayer;
        let engine = engine();
        let mut store = store(&engine, &PluginLimits::default());
        let mut world = bevy_ecs::world::World::new();
        let known = world.spawn_empty().id();
        with_world(&mut store, &mut world, |store| {
            let ctx = store.data_mut();
            let handle = ctx.new_player_resource(known);
            assert!(ctx.get_health(handle).is_ok());
            let stale = Resource::<wit_types::Player>::new_own(999);
            assert!(ctx.get_name(stale).is_err());
            let stale = Resource::<wit_types::Player>::new_own(999);
            assert!(ctx.send_message(stale, "hi".into()).is_err());
            assert!(ctx.pending_actions.is_empty());
        });
    }

    #[test]
    fn get_game_mode_reads_the_player_game_mode() {
        use crate::entity::components::GameMode;
        use wit_bindings::unastar::plugin::types::HostPlayer;
        let engine = engine();
        let mut store = store(&engine, &PluginLimits::default());
        let mut world = bevy_ecs::world::World::new();
        let modes = [
            (GameMode::Survival, wit_types::GameMode::Survival),
            (GameMode::Creative, wit_types::GameMode::Creative),
            (GameMode::Adventure, wit_types::GameMode::Adventure),
            (GameMode::Spectator, wit_types::GameMode::Spectator),
        ];
        let entities: Vec<_> = modes
            .iter()
            .map(|(mode, _)| world.spawn(*mode).id())
            .collect();
        with_world(&mut store, &mut world, |store| {
            let ctx = store.data_mut();
            for (entity, (_, expected)) in entities.into_iter().zip(modes) {
                let handle = ctx.new_player_resource(entity);
                assert_eq!(ctx.get_game_mode(handle).unwrap(), expected);
            }
        });
    }

    #[test]
    fn tps_meter_reports_the_measured_rate_capped_at_target() {
        let start = std::time::Instant::now();
        let mut meter = TpsMeter::default();
        assert_eq!(meter.tps(), TARGET_TPS);
        meter.record(start);
        assert_eq!(meter.tps(), TARGET_TPS);
        for tick in 1..=10 {
            meter.record(start + std::time::Duration::from_millis(100 * tick));
        }
        assert!((meter.tps() - 10.0).abs() < 1e-3, "{}", meter.tps());
        // Older ticks fall out of the window: 200 fast ticks read as the cap.
        for tick in 1..=200 {
            meter.record(start + std::time::Duration::from_millis(1000 + 10 * tick));
        }
        assert_eq!(meter.ticks.len(), TpsMeter::WINDOW + 1);
        assert_eq!(meter.tps(), TARGET_TPS);
    }

    #[test]
    fn get_tps_returns_the_measured_rate() {
        let engine = engine();
        let mut store = store(&engine, &PluginLimits::default());
        store.data_mut().tps = 12.5;
        assert_eq!(store.data_mut().get_tps().unwrap(), 12.5);
    }

    #[test]
    fn plugin_with_incompatible_api_version_is_not_loaded() {
        let dir = tempfile::tempdir().unwrap();
        // No plugin.wasm: the version check must reject the plugin before the
        // component is read, so the error names the version, not the file.
        let plugin = dir.path().join("old");
        std::fs::create_dir(&plugin).unwrap();
        std::fs::write(
            plugin.join("plugin.toml"),
            "id = 'old'\nname = 'old'\nversion = '1.0.0'\napi_version = '0.1.0'\n",
        )
        .unwrap();
        let mut manager = PluginManager {
            engine: engine(),
            plugins: HashMap::new(),
            pending: Vec::new(),
            tps: TpsMeter::default(),
        };
        let old = manager.load_plugin(&dir.path().join("old")).unwrap_err();
        assert!(old.to_string().contains("0.1.0"), "{old}");
        assert!(manager.pending.is_empty());
    }

    #[test]
    fn world_attachment_is_cleared_on_unwind() {
        let engine = engine();
        let mut store = store(&engine, &PluginLimits::default());
        let mut world = bevy_ecs::world::World::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_world(&mut store, &mut world, |_| panic!("host panic"));
        }));
        assert!(result.is_err());
        assert!(store.data().world_ptr.is_null());
    }

    #[test]
    fn wasm_memory_growth_traps_at_manifest_limit() {
        let engine = engine();
        let mut store = store(
            &engine,
            &PluginLimits {
                max_memory: 65536,
                ..PluginLimits::default()
            },
        );
        let module = wasmtime::Module::new(
            &engine,
            r#"
            (module (memory 1)
                (func (export "grow") i32.const 1 memory.grow drop))
        "#,
        )
        .unwrap();
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        let grow = instance
            .get_typed_func::<(), ()>(&mut store, "grow")
            .unwrap();
        assert!(grow.call(&mut store, ()).is_err());
    }

    #[test]
    fn wasm_initial_memory_cannot_exceed_manifest_limit() {
        let engine = engine();
        let mut store = store(
            &engine,
            &PluginLimits {
                max_memory: 65536,
                ..PluginLimits::default()
            },
        );
        let module = wasmtime::Module::new(&engine, "(module (memory 2))").unwrap();
        assert!(wasmtime::Instance::new(&mut store, &module, &[]).is_err());
    }

    #[test]
    fn wasm_invocations_share_tick_fuel_and_next_tick_replenishes_it() {
        let engine = engine();
        let limits = PluginLimits {
            fuel_per_tick: 100,
            ..PluginLimits::default()
        };
        let mut store = store(&engine, &limits);
        let module = wasmtime::Module::new(
            &engine,
            r#"
            (module
                (func (export "spin") (loop br 0))
                (func (export "ok") (result i32) i32.const 7))
        "#,
        )
        .unwrap();
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        let spin = instance
            .get_typed_func::<(), ()>(&mut store, "spin")
            .unwrap();
        let error = spin.call(&mut store, ()).unwrap_err();
        assert!(matches!(
            error.downcast_ref::<wasmtime::Trap>(),
            Some(wasmtime::Trap::OutOfFuel)
        ));
        prepare_invocation(&mut store);
        let ok = instance
            .get_typed_func::<(), i32>(&mut store, "ok")
            .unwrap();
        let second_error = ok.call(&mut store, ()).unwrap_err();
        assert!(matches!(
            second_error.downcast_ref::<wasmtime::Trap>(),
            Some(wasmtime::Trap::OutOfFuel)
        ));
        begin_fuel_budget(&mut store, &limits).unwrap();
        prepare_invocation(&mut store);
        assert_eq!(ok.call(&mut store, ()).unwrap(), 7);
    }
}
