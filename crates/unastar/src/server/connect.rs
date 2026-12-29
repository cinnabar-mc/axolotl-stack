//! Connection handling and join sequence.
//!
//! Contains the handshake logic for new player connections.

use glam::DVec3;
use jolyne::auth::ValidatedIdentity;
use jolyne::stream::{Failed, Handshake, Play, Server, Transport};
use jolyne::valentine::types::{BlockPos, Vec2, Vec3};
use jolyne::{BedrockStream, JolyneError, WorldTemplate};
use p384::SecretKey;
use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_nethernet::newcomers::Newcomer;
use unastar_packs::cache::Cache;

use crate::config::{PlayerDataStore, SpawnLocation, UnastarConfig};
use crate::dimension::Dimension;
use crate::server::bds_players::{self, Takeover};
use crate::storage::level::dat::LevelDat;
use crate::storage::{PlayerData, PlayerProvider, StorageError, StorageResult};
use crate::world::generator::ahead::Helper;

/// Why a join sequence stopped. The client has been sent a disconnect.
#[derive(Debug, thiserror::Error)]
pub enum JoinError {
    #[error(transparent)]
    Protocol(#[from] JolyneError),
    /// The player's stored record exists but can't be read or is invalid.
    /// The join is refused so the record is kept for repair instead of being
    /// overwritten by a save of first-join state.
    ///
    /// This includes transient storage I/O errors from the player database,
    /// on purpose: the server can't tell a passing read failure from a lost
    /// record, and letting the player in with first-join state would let that
    /// session's save overwrite the real one. The player can retry the join.
    #[error("saved player data is unreadable: {0}")]
    SavedPlayerData(StorageError),
    /// Another session plays with the account, or was not saved yet after it
    /// left ([`OnlineRoster::lease`](crate::server::game::roster::OnlineRoster::lease)).
    #[error("the account is in use by another session")]
    AccountInUse,
    /// The server wants signed-in players, and nothing proved that the client holds the
    /// key of its login.
    #[error("the login's account was not proven")]
    UnprovenAccount,
    /// All players' places are taken.
    #[error("the server is full")]
    Full,
    /// It took too long to log in while others wait ([`Newcomer`]).
    #[error("its place went to another newcomer")]
    Displaced,
}

/// Disconnect message for a login nobody proved, in online mode (the client's
/// `disconnectionScreen.notAuthenticated` text).
pub const NOT_AUTHENTICATED_MESSAGE: &str = "You need to authenticate to Microsoft services.";

/// Disconnect message for a join with an account that is in use (the client's
/// `disconnectionScreen.loggedinOtherLocation` text).
pub const ACCOUNT_IN_USE_MESSAGE: &str = "Logged in from other location";

/// Disconnect message for a join refused over its saved record.
pub const UNREADABLE_PLAYER_DATA_MESSAGE: &str =
    "Unable to load saved player data. Contact the server operator.";

/// Lets one join at a time write its skin for the player list. That builds a tree of the
/// skin's geometry, up to about 25 MiB (decision 0078).
static SKIN_CONVERSION: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

/// What StartGame is built from: the startup template and the live clock,
/// difficulty and game rules.
#[derive(Clone, Copy)]
pub struct JoinWorld<'a> {
    pub template: &'a WorldTemplate,
    pub state: &'a crate::world::rules::StartGameWorldState,
    /// Who is online; the join reserves its place before StartGame.
    pub roster: &'a crate::server::game::roster::OnlineRoster,
    /// The players' places; a proven login gets one.
    pub places: &'a Arc<Semaphore>,
    /// The players' records of BDS in the world, if it can have some.
    pub bds_players: Option<&'a Takeover>,
}

/// A join that reached the client's chunk radius request.
pub struct AcceptedJoin<T: Transport> {
    pub play: BedrockStream<Play, Server, T>,
    pub identity: ValidatedIdentity,
    pub dimension: Dimension,
    pub position: Vec3,
    pub saved_data: Option<PlayerData>,
    /// The enchanting seed sent in StartGame.
    pub enchanting_seed: u32,
    /// The player's list entry (name, skin, platform), as the client itself
    /// was sent it.
    pub roster_entry: crate::server::game::roster::RosterEntry,
    /// The player's place in the online roster; give it to the game loop
    /// with [`Reservation::keep`](crate::server::game::roster::Reservation::keep)
    /// once it has the player, or drop it to free the place.
    pub reservation: crate::server::game::roster::Reservation,
    /// The player's account; it goes the way of `reservation`.
    pub lease: crate::server::game::roster::AccountLease,
    /// Its place among `max_players`; dropped when its connection is gone.
    pub place: OwnedSemaphorePermit,
}

/// Performs the complete join sequence for a connecting player.
///
/// This includes:
/// 1. Network settings negotiation
/// 2. Authentication
/// 3. Encryption handshake
/// 4. A player's place instead of the `newcomer`'s, and the account's lease (one
///    session at a time)
/// 5. Resource pack negotiation, the player's record, which may be taken over from
///    BDS's ([`bds_players`]), and the spawn location
/// 6. A place in the online roster, then the packets BDS sends before
///    `StartGame` (sleeping-player count, the player's own list entry, the
///    clock state) and `StartGame`, returning at the client's chunk radius
///    request (streamed spawn: the client has not initialized yet)
///
/// A failed step sends the client a reasoned disconnect before returning. A
/// stored player record that can't be loaded refuses the join (see
/// [`load_player_data`]), and so does an account another session has.
pub async fn accept_join_sequence<T: Transport>(
    world: JoinWorld<'_>,
    server_key: &SecretKey,
    config: &UnastarConfig,
    player_data_store: &PlayerDataStore,
    player_provider: Option<&dyn PlayerProvider>,
    session_id: u64,
    (newcomer, handshake_stream): (Newcomer, BedrockStream<Handshake, Server, T>),
) -> Result<AcceptedJoin<T>, JoinError> {
    /// Tells the client why a join step failed, then surfaces the error.
    async fn reasoned<N, T: Transport>(
        step: impl Future<Output = Result<N, Failed<T>>>,
    ) -> Result<N, JolyneError> {
        match step.await {
            Ok(next) => Ok(next),
            Err(failed) => Err(failed.disconnect().await),
        }
    }

    let login = async {
        // 1. Network Settings
        let login = reasoned(handshake_stream.accept_network_settings()).await?;
        // 2. Auth
        let secure = reasoned(login.authenticate()).await?;
        // 3. Encryption/handshake: the identity is authenticated once the client
        // proved it holds the login's key.
        reasoned(secure.finish_handshake(server_key)).await
    };
    let packs = tokio::select! {
        packs = login => packs?,
        () = newcomer.displaced() => return Err(JoinError::Displaced),
    };
    let identity = packs.login().identity.clone();
    // Whatever it came over: a login whose key nobody proved may be a copy of
    // somebody's, and would play with what that player has.
    if config.server.online_mode && !identity.is_authenticated() {
        let _ = packs
            .disconnect(
                jolyne::valentine::EnumsConnectionDisconnectFailReason::NotAuthenticated,
                NOT_AUTHENTICATED_MESSAGE,
            )
            .await;
        return Err(JoinError::UnprovenAccount);
    }

    // 4. Only now does it take a player's place, and the account before anything that lasts:
    // one account holds one place, and while another session has it, no record is what
    // the player carries.
    let Ok(seat) = world.places.clone().try_acquire_owned() else {
        let _ = packs
            .disconnect(
                jolyne::valentine::EnumsConnectionDisconnectFailReason::ServerFull,
                jolyne::stream::server::SERVER_FULL_MESSAGE,
            )
            .await;
        return Err(JoinError::Full);
    };
    drop(newcomer);
    let Some(lease) = world.roster.lease(session_id, identity.uuid()) else {
        let _ = packs
            .disconnect(
                jolyne::valentine::EnumsConnectionDisconnectFailReason::LoggedInOtherLocation,
                ACCOUNT_IN_USE_MESSAGE,
            )
            .await;
        return Err(JoinError::AccountInUse);
    };

    // 5. Resource packs (from the listener config)
    let start_game_state = reasoned(packs.negotiate_packs()).await?;
    // Then the spawn, before StartGame.
    let uuid = identity.uuid().to_string();
    let left = lease.left_behind();
    let mut saved = player_data(left.as_deref(), player_provider, identity.uuid()).await;
    // Who played here a moment ago has its record in memory and nothing to take over.
    if let (Some(bds), Some(provider), None) = (world.bds_players, player_provider, &left)
        && let Some(claim) = bds_players::claim(
            config.server.online_mode,
            identity.uuid(),
            &start_game_state.login().client_data,
        )
        && let Ok(ours) = saved
    {
        saved = bds.at_join(ours, provider, identity.uuid(), claim).await;
    }
    let mut saved_data = match saved {
        Ok(saved) => saved,
        Err(error) => {
            tracing::warn!(
                %uuid,
                name = identity.display_name(),
                xuid = identity.xuid().unwrap_or("none"),
                %error,
                "Refusing join for {}: saved player data is unreadable; keeping the record",
                identity.display_name()
            );
            let _ = start_game_state
                .disconnect(
                    jolyne::valentine::EnumsConnectionDisconnectFailReason::Disconnected,
                    UNREADABLE_PLAYER_DATA_MESSAGE,
                )
                .await;
            return Err(JoinError::SavedPlayerData(error));
        }
    };
    let house = config.server_config().house;
    if let Some(saved) = &mut saved_data {
        saved.game_mode = house.game_mode(saved.game_mode);
    }
    let world_spawn = world.state.world_spawn();
    let JoinPlace {
        dimension,
        location: spawn,
    } = resolve_join_place(
        config,
        Some(&uuid),
        world.template,
        player_data_store,
        // Without a player database it still comes back where it left.
        saved_data.as_ref().or(left.as_deref()),
        world_spawn,
        None,
    )
    .await;
    if let Some(saved) = &mut saved_data {
        saved.rotation = [spawn.yaw, spawn.pitch];
    }
    // Who was never here before stands somewhere around the world spawn, unless a
    // rule says where.
    let fixed = config
        .spawn_rules
        .iter()
        .any(|rule| rule.always_at_location && rule.location.is_some());
    let first = saved_data.is_none()
        && left.is_none()
        && !fixed
        && !starts_in_the_middle(&config.world.generator, world_spawn);
    let at_world_spawn = first && {
        let stranger = None;
        let at_spawn = resolve_join_place(
            config,
            stranger,
            world.template,
            player_data_store,
            None,
            world_spawn,
            None,
        );
        at_spawn.await
            == JoinPlace {
                dimension,
                location: spawn,
            }
    };
    let place = if at_world_spawn {
        world.state.first_place().await
    } else {
        None
    };
    let initial_position = place.map_or(
        Vec3 {
            x: spawn.x,
            y: spawn.y,
            z: spawn.z,
        },
        |place| Vec3 {
            x: place.x as f32,
            y: place.y as f32,
            z: place.z as f32,
        },
    );

    // 6. Build join params (use session_id as entity/runtime ID for now). The
    // client gets the view distance it requests, up to `max_chunk_radius`
    // (BDS caps requests at `view-distance`); later radius requests are
    // handled by the chunk systems with the same cap.
    let mut join_params = world.template.to_join_params(session_id as i64);
    join_params.max_chunk_radius = Some(config.server.max_chunk_radius);
    join_params.start_game.position = initial_position.clone();
    join_params.start_game.settings.spawn_settings.dimension = dimension.wire();
    // The seed the player's enchanting offers are drawn from: BDS sends it to
    // the client here (the enchanting captures' offers follow from it).
    let enchanting_seed = saved_data
        .as_ref()
        .and_then(|saved| saved.enchanting_seed)
        .unwrap_or_else(|| crate::item::enchanting::new_seed(&mut rand::thread_rng()));
    join_params.start_game.enchantment_seed = enchanting_seed as i32;
    // Apply static house rules first, then live world state overrides so
    // runtime changes (such as `/changesetting allow-cheats`) win over startup
    // config.
    apply_world_settings(&house, world.state, &mut join_params.start_game);
    // The player's game mode travels in StartGame only: BDS sends no
    // SetPlayerGameType during the join.
    crate::server::game::join::announce_player(
        &mut join_params.start_game,
        saved_data
            .as_ref()
            .and_then(|saved| crate::server::game::join::own_game_mode(saved.game_mode)),
        // The default an operator chose, then the configured one.
        world
            .state
            .default_game_mode()
            .unwrap_or(config.server.default_gamemode),
        world.state.level(identity.display_name(), identity.xuid()),
    );
    // The world spawn when one is set (BDS sends it even to a player who
    // spawns elsewhere), else where this player spawns, or would in the home
    // dimension.
    let world_spawn = match world_spawn {
        Some(block) => block,
        None => {
            let place = if dimension.wire() == config.world.dimension {
                spawn
            } else {
                resolve_spawn_location(config, None, world.template, player_data_store, None).await
            };
            glam::Vec3::new(place.x, place.y, place.z)
                .floor()
                .as_ivec3()
        }
    };
    join_params.start_game.settings.default_spawn_block_position = BlockPos {
        x: world_spawn.x,
        y: world_spawn.y,
        z: world_spawn.z,
    };
    join_params.start_game.rotation = Vec2 {
        x: spawn.pitch,
        y: spawn.yaw,
    };

    // BDS counts the player as online, with its colour, from here on, and
    // opens the StartGame batch with the count, the player's own list entry
    // and the clock state (member join fixtures 00011-00013).
    let reservation = world.roster.reserve(session_id);
    let roster_entry = {
        let turn = SKIN_CONVERSION
            .acquire()
            .await
            .expect("the semaphore is never closed");
        // On a blocking thread: checking a large skin takes a tenth of a second.
        let (uuid, colour) = (identity.uuid(), reservation.colour());
        let (name, xuid) = (
            identity.display_name().to_owned(),
            identity.xuid().map(str::to_owned),
        );
        let client_data = start_game_state.login().client_data.clone();
        tokio::task::spawn_blocking(move || {
            // Until the skin is written, also when the join is given up meanwhile.
            let _turn = turn;
            crate::server::game::roster::RosterEntry::new(
                uuid,
                session_id as i64,
                &name,
                xuid.as_deref(),
                &client_data,
                colour,
            )
        })
        .await
        .expect("building a player's list entry panicked")
    };
    join_params.before_start_game = crate::server::game::roster::before_start_game(
        world.state.sleeping_players(reservation.online()),
        &roster_entry,
        world.state.time(),
    );

    // 7. Join. The streamed spawn returns at the client's radius request, before
    // it initializes: the chunk systems send the view, the chunks they have and
    // `PlayStatus(PlayerSpawn)`, and keep streaming while the client loads (BDS
    // order). The play receive path enforces `SetLocalPlayerAsInitialized`.
    let play = reasoned(start_game_state.start_game_streamed(join_params)).await?;
    Ok(AcceptedJoin {
        play,
        identity,
        dimension,
        position: initial_position,
        saved_data,
        enchanting_seed,
        roster_entry,
        reservation,
        lease,
        place: seat,
    })
}

/// Applies static house rules first, then live world state overrides (clock,
/// difficulty, game rules, world spawn, and live `commands_enabled`) so runtime
/// changes such as `/changesetting allow-cheats` win over startup config.
pub(crate) fn apply_world_settings(
    house: &crate::server::house_rules::HouseRules,
    state: &crate::world::rules::StartGameWorldState,
    start: &mut jolyne::valentine::StartGamePacket,
) {
    house.announce(start);
    state.apply(start);
}

/// What a joining player carries: what its account `left` with while no save has
/// written that yet, else its stored record ([`load_player_data`]). Without a
/// player database everybody starts afresh.
pub async fn player_data(
    left: Option<&PlayerData>,
    provider: Option<&dyn PlayerProvider>,
    uuid: uuid::Uuid,
) -> StorageResult<Option<PlayerData>> {
    match left {
        Some(left) if provider.is_some() => {
            left.validate(uuid)?;
            Ok(Some(left.clone()))
        }
        _ => load_player_data(provider, Some(&uuid.to_string())).await,
    }
}

/// Load validated player state once, before StartGame and ECS spawning.
///
/// `Ok(None)` means first join (no provider, no UUID, or no record). A record
/// that can't be read, parsed or validated is an error and is left untouched:
/// joining with defaults instead would let that session's save overwrite it.
/// Only a number that is not finite is replaced ([`PlayerData::mend`]): the
/// rest of the record is whole.
pub async fn load_player_data(
    provider: Option<&dyn PlayerProvider>,
    uuid: Option<&str>,
) -> StorageResult<Option<PlayerData>> {
    let Some(provider) = provider else {
        return Ok(None);
    };
    let Some(uuid) = uuid.and_then(|uuid| uuid::Uuid::parse_str(uuid).ok()) else {
        return Ok(None);
    };
    match provider.load(uuid).await? {
        Some(mut data) => {
            let mended = data.mend();
            if !mended.is_empty() {
                tracing::error!(
                    %uuid,
                    fields = ?mended,
                    "Saved player data has numbers that are not finite; using a new player's"
                );
            }
            data.validate(uuid)?;
            Ok(Some(data))
        }
        None => Ok(None),
    }
}

/// Where a player joins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JoinPlace {
    pub dimension: Dimension,
    pub location: SpawnLocation,
}

/// Whether everybody's first place is the middle of the spawn block: in a flat world of
/// BDS 1.26.51 whose spawn nobody set all of 418 joins were at 0.5, -60, 0.5
/// (`unastar-data/data/measured/flat_world.json`). Who dies there comes back somewhere
/// around it like anywhere else (`player_life::spread`).
fn starts_in_the_middle(
    generator: &crate::world::WorldGenerator,
    world_spawn: Option<glam::IVec3>,
) -> bool {
    world_spawn.is_none() && generator.flat_surface().is_some()
}

/// Resolves the spawn location for a player based on config rules.
///
/// IMPORTANT: This function trusts user-configured spawn locations directly. Without a
/// configured location, generated worlds use the generator's spawn search, which runs once
/// per process (see [`crate::world::WorldGenerator::spawn`]).
pub async fn resolve_spawn_location(
    config: &UnastarConfig,
    uuid: Option<&str>,
    template: &WorldTemplate,
    player_data_store: &PlayerDataStore,
    saved_data: Option<&PlayerData>,
) -> SpawnLocation {
    let place = resolve_join_place(
        config,
        uuid,
        template,
        player_data_store,
        saved_data,
        None,
        None,
    );
    place.await.location
}

/// Starts the search [`resolve_join_place`] ends with, if it will need one, so that the terrain
/// is made while the registries compile. The point is found once and shared, whoever comes first.
pub(crate) fn search_spawn_ahead(
    config: &UnastarConfig,
    saved: Option<&LevelDat>,
    cache: Option<Arc<Cache>>,
) -> Helper {
    let set = saved.and_then(|dat| crate::world::level_data::saved_spawn(dat).ok()?);
    let world = config.world;
    if set.is_some()
        || world.dimension != 0
        || !world.generator.uses_generation_pool()
        || config
            .spawn_rules
            .iter()
            .any(|rule| rule.location.is_some())
    {
        return Helper::default();
    }
    let (dir, jar) = (config.java_data_dir.clone(), config.java_server_jar.clone());
    // Without a thread, whoever asks for the place searches.
    Helper::start("spawn-search", move || {
        let (dir, jar) = (dir.as_deref(), jar.as_deref());
        let generator = world.generator;
        generator.spawn_with_data(world.bounds, dir, jar, cache.as_deref());
    })
}

/// [`resolve_spawn_location`] in a world whose spawn a command set or the
/// level data holds (`world_spawn`, a block): a player no rule places
/// (previous position, `always_at_location`) spawns standing in it, before
/// any fallback location or the generator's spawn.
///
/// Only the previous position can be outside of the home dimension. The rule
/// does not answer when the server does not run the dimension it names (any
/// more), so the player spawns at home.
///
/// A generator's spawn comes from `cache` or goes there, if this is who finds it.
pub async fn resolve_join_place(
    config: &UnastarConfig,
    uuid: Option<&str>,
    template: &WorldTemplate,
    player_data_store: &PlayerDataStore,
    saved_data: Option<&PlayerData>,
    world_spawn: Option<glam::IVec3>,
    cache: Option<Arc<Cache>>,
) -> JoinPlace {
    let runs = config.world.runs();
    let run = |wire: i32| runs.iter().copied().find(|runs| runs.wire() == wire);
    let at_home = |location| JoinPlace {
        dimension: runs[0],
        location,
    };

    let mut last_position = None;
    if config.spawn_rules.iter().any(|rule| rule.previous_position)
        && let Some(uuid) = uuid
    {
        match player_data_store.load_last_position(uuid).await {
            Ok(last) => last_position = last,
            Err(error) => {
                tracing::warn!(%uuid, %error, "Failed to load last player position; using spawn defaults")
            }
        }
    }
    // Check spawn rules in order
    for rule in &config.spawn_rules {
        // Check for previous position first if enabled
        if rule.previous_position {
            if let Some(saved) = saved_data
                && let Some(dimension) = run(saved.dimension)
                && let Some([x, y, z]) = saved.place()
            {
                let location = SpawnLocation {
                    x: x as f32,
                    y: y as f32,
                    z: z as f32,
                    yaw: saved.rotation[0],
                    pitch: saved.rotation[1],
                };
                return JoinPlace {
                    dimension,
                    location,
                };
            }
            // A record that lost its position answers for the file too: the
            // two are saved together.
            if let Some(last) = &last_position
                && let Some(dimension) = run(last.dimension)
                && saved_data.is_none_or(|saved| saved.place().is_some())
                && last.location.is_finite()
            {
                return JoinPlace {
                    dimension,
                    location: last.location,
                };
            }
        }
        // Use configured location directly (trust the user's config)
        if rule.always_at_location
            && let Some(location) = rule.location
        {
            return at_home(location);
        }
    }

    if let Some(block) = world_spawn {
        let at = crate::world::level_data::standing_in(block);
        return at_home(SpawnLocation {
            x: at.x as f32,
            y: at.y as f32,
            z: at.z as f32,
            yaw: 0.0,
            pitch: 0.0,
        });
    }

    // Fallback: if any rule has a location, use it directly
    if let Some(location) = config.spawn_rules.iter().find_map(|r| r.location) {
        return at_home(location);
    }

    // Final fallback: template spawn (flat/void) or the generator's spawn search
    // (terrain), computed once on a blocking thread.
    if config.world.generator.uses_generation_pool() {
        let world = config.world;
        let (dir, jar) = (config.java_data_dir.clone(), config.java_server_jar.clone());
        let spawn = tokio::task::spawn_blocking(move || {
            if let Some(generator) = world.standalone_bedrock().expect("validated at startup") {
                return crate::world::generator::ChunkPipeline::new(generator)
                    .find_spawn_within(world.bounds);
            }
            world.generator.spawn_with_data(
                world.bounds,
                dir.as_deref(),
                jar.as_deref(),
                cache.as_deref(),
            )
        })
        .await
        .expect("spawn search panicked");
        return at_home(SpawnLocation {
            x: spawn.x as f32 + 0.5,
            y: spawn.y as f32,
            z: spawn.z as f32 + 0.5,
            yaw: 0.0,
            pitch: 0.0,
        });
    }

    at_home(SpawnLocation {
        x: template.start_game_template.position.x,
        y: template.start_game_template.position.y,
        z: template.start_game_template.position.z,
        yaw: template.start_game_template.rotation.y,
        pitch: template.start_game_template.rotation.x,
    })
}

/// Convert a spawn location to a DVec3 position.
pub fn spawn_to_dvec3(pos: &Vec3) -> DVec3 {
    DVec3::new(pos.x as f64, pos.y as f64, pos.z as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{PlayerLastPosition, SpawnRule};

    const UUID: &str = "00000000-0000-0000-0000-00000000002a";

    fn at(x: f32) -> SpawnLocation {
        SpawnLocation {
            x,
            y: 70.0,
            z: 0.5,
            yaw: 0.0,
            pitch: 0.0,
        }
    }

    fn previous() -> SpawnRule {
        SpawnRule {
            name: "previous".into(),
            previous_position: true,
            always_at_location: false,
            location: None,
        }
    }

    fn fixed(x: f32) -> SpawnRule {
        SpawnRule {
            name: format!("fixed {x}"),
            previous_position: false,
            always_at_location: true,
            location: Some(at(x)),
        }
    }

    /// A fallback-only rule: it has a location but never answers on its own.
    fn fallback(x: f32) -> SpawnRule {
        SpawnRule {
            always_at_location: false,
            ..fixed(x)
        }
    }

    fn saved(x: f64, dimension: i32) -> PlayerData {
        PlayerData {
            uuid: UUID.into(),
            position: [x, 70.0, 0.5],
            dimension,
            ..PlayerData::default()
        }
    }

    struct Store(PlayerDataStore, std::path::PathBuf);

    impl Store {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("unastar-spawn-rules-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            Self(PlayerDataStore::new(root.clone()), root)
        }
    }

    impl Drop for Store {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }

    async fn resolve(
        rules: Vec<SpawnRule>,
        store: &PlayerDataStore,
        saved_data: Option<&PlayerData>,
    ) -> f32 {
        let world = crate::world::WorldConfig::void_spawn_platform(1);
        let place = resolve_in(world, rules, store, saved_data).await;
        assert_eq!(place.dimension, Dimension::Overworld);
        place.location.x
    }

    async fn resolve_in(
        world: crate::world::WorldConfig,
        rules: Vec<SpawnRule>,
        store: &PlayerDataStore,
        saved_data: Option<&PlayerData>,
    ) -> JoinPlace {
        let config = UnastarConfig {
            world,
            spawn_rules: rules,
            ..UnastarConfig::default()
        };
        let template = WorldTemplate::default();
        resolve_join_place(
            &config,
            Some(UUID),
            &template,
            store,
            saved_data,
            None,
            None,
        )
        .await
    }

    /// The previous position counts in every dimension the server runs, from
    /// the record and from the last-position file, and in no other.
    #[tokio::test]
    async fn a_player_joins_in_the_dimension_it_left_if_the_server_runs_it() {
        let store = Store::new("dimensions");
        let all = crate::world::WorldConfig::void_spawn_platform(1);
        let without_the_nether = crate::world::WorldConfig {
            nether: Some(crate::world::OtherDimensionConfig {
                enabled: false,
                ..Default::default()
            }),
            ..all
        };
        let only_the_end = crate::world::WorldConfig {
            dimension: 2,
            ..all
        };
        let rules = || vec![previous(), fixed(1.0)];
        let in_the_nether = saved(44.0, 1);
        for (world, expected) in [
            (all, (Dimension::Nether, 44.0)),
            (without_the_nether, (Dimension::Overworld, 1.0)),
            (only_the_end, (Dimension::TheEnd, 1.0)),
        ] {
            let record = resolve_in(world, rules(), &store.0, Some(&in_the_nether)).await;
            assert_eq!((record.dimension, record.location.x), expected, "{world:?}");
        }

        let last = PlayerLastPosition {
            dimension: 1,
            location: at(55.0),
        };
        store.0.save_last_position(UUID, &last).await.unwrap();
        for (world, expected) in [
            (all, (Dimension::Nether, 55.0)),
            (without_the_nether, (Dimension::Overworld, 1.0)),
        ] {
            let file = resolve_in(world, rules(), &store.0, None).await;
            assert_eq!((file.dimension, file.location.x), expected, "{world:?}");
        }
    }

    #[tokio::test]
    async fn spawn_rules_are_evaluated_top_to_bottom() {
        let store = Store::new("order");
        let in_world = saved(33.25, 0);

        // The saved record answers the previous-position rule...
        assert_eq!(
            resolve(vec![previous(), fixed(1.0)], &store.0, Some(&in_world)).await,
            33.25
        );
        // ...but only when listed before a fixed rule.
        assert_eq!(
            resolve(vec![fixed(1.0), previous()], &store.0, Some(&in_world)).await,
            1.0
        );

        // Without a record the last-position file answers; a record wins over it.
        store
            .0
            .save_last_position(
                UUID,
                &PlayerLastPosition {
                    dimension: 0,
                    location: at(55.0),
                },
            )
            .await
            .unwrap();
        assert_eq!(
            resolve(vec![previous(), fixed(1.0)], &store.0, None).await,
            55.0
        );
        assert_eq!(
            resolve(vec![previous(), fixed(1.0)], &store.0, Some(&in_world)).await,
            33.25
        );
    }

    /// A record whose position is no number, and the last-position file saved
    /// with it, place nobody: the player joins at the spawn.
    #[tokio::test]
    async fn a_position_that_is_no_number_joins_at_the_spawn() {
        let store = Store::new("nowhere");
        let nowhere = saved(f64::NAN, 0);
        assert_eq!(
            resolve(vec![previous(), fallback(3.0)], &store.0, Some(&nowhere)).await,
            3.0
        );
        for (x, spawn) in [(f32::NAN, 3.0), (55.0, 55.0)] {
            let last = PlayerLastPosition {
                dimension: 0,
                location: at(x),
            };
            store.0.save_last_position(UUID, &last).await.unwrap();
            let rules = || vec![previous(), fallback(3.0)];
            assert_eq!(resolve(rules(), &store.0, None).await, spawn);
            assert_eq!(resolve(rules(), &store.0, Some(&nowhere)).await, 3.0);
        }
    }

    #[tokio::test]
    async fn without_an_answering_rule_the_first_location_then_the_template_is_used() {
        let store = Store::new("fallback");
        assert_eq!(
            resolve(
                vec![previous(), fallback(3.0), fallback(4.0)],
                &store.0,
                None
            )
            .await,
            3.0
        );
        let template = WorldTemplate::default();
        assert_eq!(
            resolve(vec![previous()], &store.0, None).await,
            template.start_game_template.position.x
        );
    }

    /// All of BDS's first joins in flat worlds were in the middle of one block; elsewhere,
    /// and round a spawn somebody set, they are spread.
    #[test]
    fn first_joins_in_a_flat_world_are_not_spread() {
        use crate::world::WorldGenerator;
        let recorded: serde_json::Value = serde_json::from_str(include_str!(
            "../../../unastar-data/data/measured/flat_world.json"
        ))
        .unwrap();
        let joins = recorded["joins"].as_object().unwrap();
        assert_eq!(joins.len(), 1);
        let flat = WorldGenerator::SuperFlat;
        let ground = flat.flat_surface().unwrap();
        assert!(joins["0.5 -60 0.5"].as_u64().unwrap() > 400 && ground == -60);
        assert!(starts_in_the_middle(&flat, None));
        assert!(starts_in_the_middle(&WorldGenerator::RaisedFlat, None));
        assert!(!starts_in_the_middle(
            &flat,
            Some(glam::IVec3::new(9, -60, 9))
        ));
        assert!(!starts_in_the_middle(&WorldGenerator::bedrock(1), None));
    }

    /// The generator's spawn search stays inside `world.bounds`: with a rect far from
    /// where the unbounded search lands, the spawn is still in a bounded chunk. Java-style
    /// generation needs the structure templates of `java-worldgen`.
    #[cfg(feature = "java-worldgen")]
    #[tokio::test]
    async fn the_generated_spawn_is_inside_the_world_bounds() {
        let store = Store::new("bounded-spawn");
        let bounds = crate::world::WorldBounds::Rect {
            min_x: 100,
            max_x: 101,
            min_z: -101,
            max_z: -100,
        };
        let config = UnastarConfig {
            world: crate::world::WorldConfig {
                bounds,
                generator: crate::world::WorldGenerator::Java { seed: 12345 },
                ..crate::world::WorldConfig::default()
            },
            spawn_rules: vec![previous()],
            ..UnastarConfig::default()
        };
        let spawn =
            resolve_spawn_location(&config, None, &WorldTemplate::default(), &store.0, None).await;
        let chunk = crate::world::ChunkPos::new(
            (spawn.x.floor() as i32) >> 4,
            (spawn.z.floor() as i32) >> 4,
        );
        assert!(
            bounds.contains(chunk),
            "spawn {spawn:?} is in chunk {chunk:?}"
        );
    }

    /// The refused player is told the server, not their client, is at fault.
    #[test]
    fn the_unreadable_record_disconnect_points_to_the_operator() {
        assert_eq!(
            UNREADABLE_PLAYER_DATA_MESSAGE,
            "Unable to load saved player data. Contact the server operator."
        );
    }

    /// The search ahead has no head start it could count on: whoever asks for the place first
    /// has to use the cache as well.
    #[tokio::test]
    async fn the_spawn_is_kept_and_used_without_a_search_ahead() {
        use crate::world::{WorldBounds, WorldGenerator};
        use std::fs;

        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("noise_settings");
        fs::create_dir(&settings).unwrap();
        let slope = serde_json::json!({
            "noise":{"min_y":-64,"height":384,"size_horizontal":1,"size_vertical":2},"sea_level":63,
            "noise_router":{"final_density":{"type":"minecraft:y_clamped_gradient",
                "from_y":0,"to_y":160,"from_value":1,"to_value":-1}}
        });
        fs::write(settings.join("overworld.json"), slope.to_string()).unwrap();
        let mut config = UnastarConfig {
            java_data_dir: Some(dir.path().to_owned()),
            ..Default::default()
        };
        config.world.generator = WorldGenerator::RuntimeOverworld { seed: 387 };
        config.world.bounds = WorldBounds::Infinite;
        config.spawn_rules.clear();
        let store = PlayerDataStore::new(dir.path().join("players"));
        let folder = dir.path().join("cache");
        let ask = async || {
            let cache = Arc::new(Cache::new(&folder));
            let template = WorldTemplate::default();
            let ours = Some(cache.clone());
            let place = resolve_join_place(&config, None, &template, &store, None, None, ours);
            let place = place.await.location;
            cache.write().unwrap();
            place
        };
        let first = ask().await;
        assert_eq!(first.y, 80.0);
        let file = folder.join("spawn");
        let written = fs::metadata(&file).unwrap().modified().unwrap();
        assert_eq!(ask().await, first);
        let after = fs::metadata(&file).unwrap().modified().unwrap();
        assert_eq!(after, written, "it was searched and written again");
    }
}
