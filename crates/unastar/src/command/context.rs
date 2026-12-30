//! Who runs a command and the world it runs in.

use super::args::{BlockPosition, RelativeFloat};
use super::exec::Kicked;
use super::output::CommandOutput;
use super::parser::{CommandPosition, Coordinate, Target};
use super::registry::CommandRegistry;
use super::schema::CommandSchema;
use super::selector::{Candidate, CarriedItem, Selector, SelectorKind};
pub use crate::dimension::Dimension;
use crate::dimension::{self, ActorRef};
use crate::entity::components::transform::{Position, Rotation};
use crate::entity::components::{
    ArmourInventory, Experience, GameMode, InputLocks, MainInventory, OffhandSlot, Player,
    PlayerName, PlayerSession, RuntimeEntityId, RuntimeId, Tags,
};
use crate::entity::geometry::feet_position;
use crate::entity::item_drop::{EntityRandom, PLAYER_EYE_HEIGHT};
use crate::entity::mob::npc::dialogue::Initiator;
use crate::item::ItemStack;
use crate::world::scoreboard::{ScoreHolder, Scoreboard};
use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacket;
use rand::Rng;
use std::sync::Arc;
use unastar_data::commands::CommandPermission;

/// Server-owned operator grant. Client command origins never confer this marker.
#[derive(Component, Debug, Clone, Copy)]
pub struct Operator;

/// Where a command came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Player(ActorRef),
    /// Another actor, as `/execute as @e[type=cow]` makes the source.
    Actor(ActorRef),
    /// A command block, which is no actor: `@s` finds nothing.
    CommandBlock,
    /// The server console (dedicated-server origin).
    Server,
}

impl SourceKind {
    pub const fn actor(self) -> Option<ActorRef> {
        match self {
            Self::Player(actor) | Self::Actor(actor) => Some(actor),
            Self::CommandBlock | Self::Server => None,
        }
    }
}

/// The executing source: identity, permission and position.
#[derive(Debug, Clone)]
pub struct CommandSource {
    pub kind: SourceKind,
    /// BDS command permission level: players have `any`, operators
    /// `gamedirectors` (as BDS's `UpdateAbilities` reports), the console `owner`.
    pub permission: CommandPermission,
    /// The player whose rights `permission` is, whoever `/execute as` makes
    /// the source; `None` for the console and for stored commands, which
    /// have the rights of [`Self::stored_command`].
    pub authority: Option<ActorRef>,
    /// Feet position (the console is at the origin).
    pub position: DVec3,
    pub yaw: f32,
    pub pitch: f32,
    /// Name used in messages (`Server` for the console, as BDS).
    pub name: String,
    /// Height above `position` that local (`^`) coordinates start from: 0
    /// (the feet) unless `/execute anchored eyes` moved it to the eyes.
    pub anchor: f64,
    /// The dimension `position` is in and the command runs in: the player's
    /// own, or the one `/execute in` or `at` moved it to.
    pub dimension: Dimension,
    /// `/execute` subcommands this context has come through, counting those
    /// of the `/execute` lines that ran it (bounded by
    /// [`crate::command::exec::execute::MAX_DEPTH`]).
    pub depth: u32,
}

impl CommandSource {
    /// A player source, or `None` for an entity that is not a player.
    pub fn player(world: &World, entity: Entity) -> Option<Self> {
        world.get::<Player>(entity)?;
        let position = world.get::<Position>(entity).map_or(DVec3::ZERO, |p| p.0);
        let rotation = world.get::<Rotation>(entity).copied().unwrap_or_default();
        let name = world
            .get::<PlayerName>(entity)
            .map(|n| n.0.clone())
            .or_else(|| {
                world
                    .get::<PlayerSession>(entity)
                    .map(|s| s.display_name.clone())
            })
            .unwrap_or_default();
        Some(Self {
            kind: SourceKind::Player(ActorRef::of(world, entity)),
            permission: player_permission(world, entity),
            authority: Some(ActorRef::of(world, entity)),
            position: position - DVec3::Y * PLAYER_EYE_HEIGHT,
            yaw: rotation.yaw,
            pitch: rotation.pitch,
            name,
            anchor: 0.0,
            dimension: Dimension::of(world),
            depth: 0,
        })
    }

    pub fn server() -> Self {
        Self {
            kind: SourceKind::Server,
            permission: CommandPermission::Owner,
            authority: None,
            position: DVec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            name: "Server".into(),
            anchor: 0.0,
            dimension: Dimension::Overworld,
            depth: 0,
        }
    }

    /// The source of a command kept in the world: a command block at
    /// `position`, or the minecart (`SourceKind::Actor`) that carries one.
    /// It has a level of its own, `gamedirectors`: what an operator may
    /// type, and never the console's commands, whoever wrote it. It runs in
    /// the dimension it is kept in, `world`'s.
    pub fn stored_command(world: &World, kind: SourceKind, position: DVec3, name: String) -> Self {
        Self {
            kind,
            permission: CommandPermission::GameDirectors,
            authority: None,
            position,
            yaw: 0.0,
            pitch: 0.0,
            name,
            anchor: 0.0,
            dimension: Dimension::of(world),
            depth: 0,
        }
    }

    /// This source for a command that runs later than it was given
    /// (`/schedule`): with the rights its player still has, none once that
    /// player is gone, and never more than it had. A source whose own actor
    /// is gone runs without one, from the origin.
    pub fn resumed(self, world: &World) -> Self {
        let permission = match self.authority {
            Some(player) => {
                let has = player.world(world).map_or(CommandPermission::Any, |there| {
                    player_permission(there, player.entity())
                });
                self.permission.min(has)
            }
            None => self.permission,
        };
        let gone = self.actor().is_some_and(|actor| actor.get(world).is_none());
        let authority = self.authority;
        let source = if gone { Self::server() } else { self };
        Self {
            permission,
            authority,
            ..source
        }
    }

    /// The source changed dimension: `old`, now gone, is `new`.
    pub(crate) fn follow(&mut self, old: ActorRef, new: ActorRef) {
        if let SourceKind::Player(actor) | SourceKind::Actor(actor) = &mut self.kind
            && *actor == old
        {
            *actor = new;
        }
        if self.authority == Some(old) {
            self.authority = Some(new);
        }
    }

    /// The source's actor, wherever it is.
    pub fn actor(&self) -> Option<ActorRef> {
        self.kind.actor()
    }
}

/// A player's command permission: operators run `gamedirectors` commands. A
/// player that has left or was kicked has none beyond everyone's.
pub fn player_permission(world: &World, entity: Entity) -> CommandPermission {
    let operator = world.get::<Operator>(entity).is_some() && world.get::<Kicked>(entity).is_none();
    crate::command::exec::PermissionLevel::from_operator(operator).into()
}

/// Somebody a command is about: an actor of the world the command runs in (an
/// `Entity`), or of any dimension.
pub trait Who: Copy {
    fn find(self, here: &World) -> Option<(&World, Entity)>;
}

impl Who for Entity {
    fn find(self, here: &World) -> Option<(&World, Entity)> {
        Some((here, self))
    }
}

impl Who for ActorRef {
    fn find(self, here: &World) -> Option<(&World, Entity)> {
        Some((self.world(here)?, self.entity()))
    }
}

/// Executor access: the world of the source's dimension plus the source.
/// Targets may be in any dimension ([`Self::at`]).
pub struct CommandContext<'w> {
    pub world: &'w mut World,
    pub source: CommandSource,
    pub schema: Arc<CommandSchema>,
    registry: &'w CommandRegistry,
}

impl<'w> CommandContext<'w> {
    pub fn new(world: &'w mut World, source: CommandSource, registry: &'w CommandRegistry) -> Self {
        Self {
            world,
            source,
            schema: Arc::clone(registry.schema()),
            registry,
        }
    }

    /// Runs another command line for `source` through the same registry
    /// (`/execute … run`), with its own permission check and parse.
    pub fn run(&mut self, source: CommandSource, line: &str) -> CommandOutput {
        super::dispatch(self.world, self.registry, source, line)
    }

    /// Runs a line [`super::prepare`] parsed for `source`.
    pub fn run_args(&mut self, source: CommandSource, args: &super::args::Args) -> CommandOutput {
        super::run_args(self.world, self.registry, source, args)
    }

    /// Runs `f` with `source` as the command's source, in its dimension.
    pub fn with_source<R>(
        &mut self,
        source: &CommandSource,
        f: impl FnOnce(&mut CommandContext<'_>) -> R,
    ) -> R {
        let (schema, registry) = (Arc::clone(&self.schema), self.registry);
        dimension::within(self.world, source.dimension, |world| {
            f(&mut CommandContext {
                world,
                source: source.clone(),
                schema,
                registry,
            })
        })
        .expect("`/execute in` refuses a dimension the server does not run")
    }

    /// Runs `f` in the world `actor` is in; `None` when it is gone.
    pub fn at<R>(&mut self, actor: ActorRef, f: impl FnOnce(&mut World, Entity) -> R) -> Option<R> {
        actor.within(self.world, f)
    }

    /// A component of somebody, wherever it is.
    pub fn get<T: Component>(&self, who: impl Who) -> Option<&T> {
        let (world, entity) = who.find(self.world)?;
        world.get::<T>(entity)
    }

    /// Resolves a target parameter to actors, of any dimension; an omitted
    /// optional target is the source itself (`@s`). No match is
    /// `commands.generic.noTargetMatch`, as in BDS, so executors use
    /// `ctx.entities(args.get("target"))?`.
    pub fn entities(&mut self, target: Option<&Target>) -> Result<Vec<ActorRef>, CommandOutput> {
        let found = match target {
            None => self.source.actor().into_iter().collect(),
            Some(Target::Name(name)) => candidates(self.world)
                .iter()
                .filter(|c| c.is_player && c.name.eq_ignore_ascii_case(name))
                .map(|c| c.actor)
                .collect(),
            Some(Target::Selector(selector)) => self.resolve_selector(selector)?,
        };
        if found.is_empty() {
            return Err(CommandOutput::no_targets());
        }
        Ok(found)
    }

    /// Exactly one entity (`commands.generic.tooManyTargets` otherwise).
    pub fn entity(&mut self, target: Option<&Target>) -> Result<ActorRef, CommandOutput> {
        match self.entities(target)?.as_slice() {
            [entity] => Ok(*entity),
            _ => Err(CommandOutput::failure(
                "commands.generic.tooManyTargets",
                vec![],
            )),
        }
    }

    /// Like [`Self::entities`], but every match must be a player
    /// (`commands.generic.targetNotPlayer` otherwise). Measured: a selector
    /// that can select other entities (`@e[type=cow]`) is refused before
    /// anything is matched, even when nothing would match.
    pub fn players(&mut self, target: Option<&Target>) -> Result<Vec<ActorRef>, CommandOutput> {
        if let Some(Target::Selector(selector)) = target
            && selector.kind() == super::selector::SelectorKind::AllEntities
            && !selector.players_only()
        {
            return Err(CommandOutput::failure(
                "commands.generic.targetNotPlayer",
                vec![],
            ));
        }
        let found = self.entities(target)?;
        if found
            .iter()
            .any(|&actor| self.get::<Player>(actor).is_none())
        {
            return Err(CommandOutput::failure(
                "commands.generic.targetNotPlayer",
                vec![],
            ));
        }
        Ok(found)
    }

    /// Measured on BDS 1.26.51 (`docs/research/dimensions-bds-1.26.51.md`,
    /// Q16): a selector finds the actors of every dimension, and `c` takes the
    /// nearest by coordinates alone; one that looks at positions (`r`, `x`,
    /// `dx`, ...) finds those of the command's dimension only.
    fn resolve_selector(&mut self, selector: &Selector) -> Result<Vec<ActorRef>, CommandOutput> {
        if let Some(kind) = selector.nearest_actor_type() {
            return Ok(nearest_actor(self.world, self.source.position, &kind)
                .into_iter()
                .collect());
        }
        let mut candidates = matching_candidates(self.world, selector.type_filter());
        if selector.positional() {
            let dimension = self.source.dimension;
            candidates.retain(|candidate| candidate.actor.dimension() == dimension);
        }
        // `@initiator` is `@s` of the player an NPC runs this command for.
        if selector.kind() == SelectorKind::Initiator {
            let initiator = self.world.get_resource::<Initiator>().map(|who| who.0);
            let alone = Selector {
                kind: Some(SelectorKind::Executor),
                ..selector.clone()
            };
            return alone
                .resolve(&candidates, self.source.position, initiator, &mut |_| 0)
                .map_err(|error| CommandOutput::failure(error.key(), vec![]));
        }
        let mut random = self
            .world
            .get_resource_or_insert_with(EntityRandom::default);
        let mut pick = |bound: usize| random.0.gen_range(0..bound);
        selector
            .resolve(
                &candidates,
                self.source.position,
                self.source.actor(),
                &mut pick,
            )
            .map_err(|error| CommandOutput::failure(error.key(), vec![]))
    }

    /// A position parameter resolved against the source; omitted is the
    /// source's own (feet) position. Local (`^`) coordinates start at the
    /// source's anchor.
    pub fn position(&self, position: Option<CommandPosition>) -> DVec3 {
        position.map_or(self.source.position, |p| {
            let origin = if matches!(p.0[0], Coordinate::Local(_)) {
                self.source.position + DVec3::Y * self.source.anchor
            } else {
                self.source.position
            };
            p.resolve(origin, self.source.yaw, self.source.pitch)
        })
    }

    /// The block at `pos` in the source's dimension; `None` where nothing is
    /// loaded.
    pub fn block_at(&self, pos: IVec3) -> Option<u32> {
        crate::server::game::blocks::block_at(self.world, (pos.x, pos.y, pos.z))
    }

    /// Whether every chunk of the box `min..=max` is loaded in the source's
    /// dimension, inside the world's height.
    pub fn box_loaded(&self, min: IVec3, max: IVec3) -> bool {
        super::exec::box_loaded(self.world, min, max)
    }

    /// A block position parameter resolved against the source and floored;
    /// omitted is the block the source stands in.
    pub fn block_position(&self, position: Option<BlockPosition>) -> IVec3 {
        self.position(position.map(|p| p.0)).floor().as_ivec3()
    }

    /// A rotation parameter (`yRot`/`xRot`), relative to the source's rotation.
    pub fn rotation(&self, yaw: Option<RelativeFloat>, pitch: Option<RelativeFloat>) -> (f32, f32) {
        (
            yaw.map_or(self.source.yaw, |y| y.resolve(self.source.yaw)),
            pitch.map_or(self.source.pitch, |p| p.resolve(self.source.pitch)),
        )
    }

    /// The name BDS shows for an entity: a player's name, a name tag, or the
    /// English type/item name.
    pub fn name(&self, who: impl Who) -> String {
        who.find(self.world)
            .map(|(world, entity)| entity_name(world, entity))
            .unwrap_or_default()
    }

    /// Names joined the way BDS lists targets (`"Alice, Bob"`).
    pub fn names(&self, actors: &[ActorRef]) -> String {
        actors
            .iter()
            .map(|&actor| self.name(actor))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// BDS's message to a command's target, next to the command output
    /// (`gameMode.changed`, `commands.give.successRecipient`, …).
    pub fn notify(&self, who: impl Who, key: &str, params: Vec<String>) {
        self.send(who, super::output::translation_text(key, &params));
    }

    /// Prints a line on the server console besides the command's answer
    /// (see [`ConsoleNote`](super::output::ConsoleNote)).
    pub fn console_note(&mut self, error: bool, text: impl Into<String>) {
        self.world
            .get_resource_or_insert_with(super::output::ConsoleNotes::default)
            .0
            .push(super::output::ConsoleNote {
                error,
                text: text.into(),
            });
    }

    /// Sends a packet to a player (no-op for other entities).
    pub fn send(&self, who: impl Who, packet: impl Into<McpePacket>) {
        if let Some(session) = self.get::<PlayerSession>(who) {
            let _ = session.send(packet.into());
        }
    }

    /// Sends a packet to every connected player, in every dimension.
    pub fn broadcast(&mut self, packet: impl Into<McpePacket>) {
        dimension::broadcast(self.world, &packet.into());
    }

    /// Feet position of an entity.
    pub fn feet(&self, who: impl Who) -> Option<DVec3> {
        let (world, entity) = who.find(self.world)?;
        feet_position(world, entity)
    }

    /// Where somebody sent to an entity stands: at its feet, but beside a rider
    /// not lower than what it rides.
    pub fn beside(&self, who: impl Who) -> Option<DVec3> {
        let (world, entity) = who.find(self.world)?;
        let feet = feet_position(world, entity)?;
        Some(crate::entity::riding::above_floor(world, entity, feet))
    }

    /// Eye position of an entity.
    pub fn eye(&self, who: impl Who) -> Option<DVec3> {
        let (world, entity) = who.find(self.world)?;
        crate::entity::geometry::eye_position(world, entity)
    }
}

/// Wire game type of a game mode (0 survival, 1 creative, 2 adventure, 6 spectator).
pub fn game_type_id(mode: GameMode) -> i32 {
    match mode {
        GameMode::Survival => 0,
        GameMode::Creative => 1,
        GameMode::Adventure => 2,
        GameMode::Spectator => 6,
    }
}

/// Every entity a selector can see, in whatever dimension: the players in the
/// order they joined, as BDS 1.26.51 lists them (`@a` with a second player
/// online), whatever components each has; then the other actors, those of the
/// Overworld first, in the order they came (BDS 1.26.51 lists a cow and then the
/// one summoned after it).
pub fn candidates(world: &World) -> Vec<Candidate> {
    matching_candidates(world, |_| true)
}

/// The stable order of non-players, also used to break nearest-distance ties.
fn actor_order(here: &World, entity: Entity) -> (Dimension, Option<i64>, Entity) {
    (
        Dimension::of(here),
        here.get::<RuntimeId>(entity).map(|id| id.0),
        entity,
    )
}

/// A type and count of one need only positions and actor order, across all dimensions.
fn nearest_actor(world: &World, origin: DVec3, kind: &str) -> Option<ActorRef> {
    let mut best = None;
    for here in dimension::worlds(world) {
        let Some(mut placed) = here.try_query::<(Entity, &Position)>() else {
            continue;
        };
        for (entity, position) in placed.iter(here) {
            if actor_type_id(here, entity) != Some(kind)
                || here.get::<Player>(entity).is_some()
                || here
                    .get::<crate::entity::mob::state::Dead>(entity)
                    .is_some()
            {
                continue;
            }
            let distance = position.0.distance_squared(origin);
            let order = actor_order(here, entity);
            if best.is_none_or(|(old, key)| {
                distance
                    .total_cmp(&old)
                    .then_with(|| order.cmp(&key))
                    .is_lt()
            }) {
                best = Some((distance, order));
            }
        }
    }
    best.map(|(_, (dimension, _, entity))| ActorRef::new(dimension, entity))
}

#[cfg(test)]
thread_local! {
    static CANDIDATE_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Reject unrelated types before reading inventories, families, tags or scores.
fn matching_candidates(world: &World, accepts: impl Fn(&str) -> bool) -> Vec<Candidate> {
    let mut dimensions: Vec<&World> = dimension::worlds(world).collect();
    dimensions.sort_by_key(|world| Dimension::of(world));
    let (mut players, mut actors) = (Vec::new(), Vec::new());
    for here in dimensions {
        let Some(mut placed) = here.try_query::<(Entity, &Position)>() else {
            continue;
        };
        for (entity, position) in placed.iter(here) {
            if here.get::<Player>(entity).is_some() {
                if !accepts("minecraft:player") {
                    continue;
                }
                // Ids are handed out as players join.
                let joined = here.get::<RuntimeEntityId>(entity).map(|id| id.0);
                let player = player_candidate(world, here, entity);
                players.push((joined, entity, player));
            } else if let Some(kind) = actor_type_id(here, entity)
                && accepts(kind)
                && here
                    .get::<crate::entity::mob::state::Dead>(entity)
                    .is_none()
            {
                let actor = actor_candidate(world, here, entity, position.0, kind);
                actors.push((actor_order(here, entity), actor));
            }
        }
    }
    actors.sort_by_key(|&(order, _)| order);
    let actors = actors.into_iter().map(|(.., actor)| actor);
    players.sort_by_key(|&(joined, entity, _)| (joined, entity));
    let players = players.into_iter().map(|(_, _, player)| player);
    players.chain(actors).collect()
}

/// `entity`, a player of `here`; `world` has the server-wide state.
fn player_candidate(world: &World, here: &World, entity: Entity) -> Candidate {
    #[cfg(test)]
    CANDIDATE_BUILDS.set(CANDIDATE_BUILDS.get() + 1);
    let actor = ActorRef::of(here, entity);
    let rotation = here.get::<Rotation>(entity).copied().unwrap_or_default();
    Candidate {
        actor,
        is_player: true,
        type_id: "minecraft:player".into(),
        name: entity_name(here, entity),
        feet: feet_position(here, entity).unwrap_or_default(),
        yaw: rotation.yaw,
        pitch: rotation.pitch,
        game_mode: Some(game_type_id(
            here.get::<GameMode>(entity).copied().unwrap_or_default(),
        )),
        level: here.get::<Experience>(entity).map_or(0, |x| x.level),
        families: vec!["player".into()],
        items: carried_items(here, entity),
        alive: here
            .get::<crate::entity::mob::state::Dead>(entity)
            .is_none(),
        tags: tags(here, entity),
        scores: scores(world, actor),
        input_locks: Some(here.get::<InputLocks>(entity).map_or(0, |l| l.0)),
    }
}

/// A living non-player in `here`, with server-wide scores from `world`.
fn actor_candidate(
    world: &World,
    here: &World,
    entity: Entity,
    feet: DVec3,
    type_id: &str,
) -> Candidate {
    #[cfg(test)]
    CANDIDATE_BUILDS.set(CANDIDATE_BUILDS.get() + 1);
    let actor = ActorRef::of(here, entity);
    let rotation = here.get::<Rotation>(entity).copied().unwrap_or_default();
    Candidate {
        actor,
        is_player: false,
        name: name_tag(here, entity).unwrap_or_default(),
        families: actor_families(world, here, entity),
        type_id: type_id.to_owned(),
        feet,
        yaw: rotation.yaw,
        pitch: rotation.pitch,
        game_mode: None,
        level: 0,
        alive: true,
        items: Vec::new(),
        tags: tags(here, entity),
        scores: scores(world, actor),
        input_locks: None,
    }
}

fn tags(world: &World, entity: Entity) -> Vec<String> {
    world
        .get::<Tags>(entity)
        .map(|tags| tags.0.clone())
        .unwrap_or_default()
}

/// The actor's scores by objective name.
fn scores(world: &World, actor: ActorRef) -> Vec<(String, i32)> {
    world
        .get_resource::<Scoreboard>()
        .map_or_else(Vec::new, |board| {
            board
                .scores_of(&ScoreHolder::Entity(actor))
                .into_iter()
                .map(|(objective, score)| (objective.name.clone(), score))
                .collect()
        })
}

/// Namespaced type of a non-player actor, or `None` for entities that are not actors.
pub fn actor_type(world: &World, entity: Entity) -> Option<String> {
    actor_type_id(world, entity).map(str::to_owned)
}

/// Borrow the registered identifier while filtering a selector.
fn actor_type_id(world: &World, entity: Entity) -> Option<&str> {
    if let Some(kind) = world.get::<crate::entity::mob::MobKind>(entity) {
        return Some(&kind.0.identifier);
    }
    if world
        .get::<crate::entity::components::DroppedItem>(entity)
        .is_some()
    {
        return Some("minecraft:item");
    }
    if world.get::<crate::entity::xp_orb::XpOrb>(entity).is_some() {
        return Some("minecraft:xp_orb");
    }
    if world
        .get::<crate::entity::mob::leash::knot::LeashKnot>(entity)
        .is_some()
    {
        return Some(crate::entity::mob::leash::knot::IDENTIFIER);
    }
    if world
        .get::<crate::entity::painting::Painting>(entity)
        .is_some()
    {
        return Some(crate::entity::painting::IDENTIFIER);
    }
    if world
        .get::<crate::entity::evocation_fang::EvocationFang>(entity)
        .is_some()
    {
        return Some("minecraft:evocation_fang");
    }
    if world
        .get::<crate::entity::guardian_ghost::GuardianGhost>(entity)
        .is_some()
    {
        return Some(crate::entity::guardian_ghost::IDENTIFIER);
    }
    None
}

/// Family names of a mob (its current `type_family` membership).
/// The families of `entity` of `here`, by the registry `world` has.
fn actor_families(world: &World, here: &World, entity: Entity) -> Vec<String> {
    let Some(families) = here.get::<crate::entity::definition::families::ActorFamilies>(entity)
    else {
        return Vec::new();
    };
    let Some(registry) = world.get_resource::<crate::entity::mob::MobRegistry>() else {
        return Vec::new();
    };
    let registry = registry.families();
    registry
        .names()
        .filter(|name| {
            registry
                .resolve(name)
                .is_some_and(|id| families.contains(&id).unwrap_or(false))
        })
        .map(str::to_owned)
        .collect()
}

/// A mob's name tag, if it has one.
pub fn name_tag(world: &World, entity: Entity) -> Option<String> {
    use jolyne::valentine::actor_data_i_ds as ids;
    use jolyne::valentine::types::DataItemEntryPayload;
    let metadata = world.get::<crate::entity::definition::metadata::EntityMetadata>(entity)?;
    match metadata.get(ids::NAME)? {
        DataItemEntryPayload::DataItemStringPayload(name) if !name.value.is_empty() => {
            Some(name.value.to_string())
        }
        _ => None,
    }
}

/// The name BDS shows for an entity.
pub fn entity_name(world: &World, entity: Entity) -> String {
    if world.get::<Player>(entity).is_some() {
        return world
            .get::<PlayerName>(entity)
            .map(|n| n.0.clone())
            .or_else(|| {
                world
                    .get::<PlayerSession>(entity)
                    .map(|s| s.display_name.clone())
            })
            .unwrap_or_default();
    }
    if let Some(tag) = name_tag(world, entity) {
        return tag;
    }
    if let Some(stack) = world.get::<crate::entity::components::ItemEntityStack>(entity) {
        return super::names::item_name(&stack.0);
    }
    actor_type(world, entity)
        .map(|t| super::names::entity_type_name(&t))
        .unwrap_or_default()
}

/// Items a player carries, for `hasitem`.
fn carried_items(world: &World, entity: Entity) -> Vec<CarriedItem> {
    let mut items = Vec::new();
    let mut push = |stack: &ItemStack, location: &'static str, slot: usize| {
        if !stack.is_empty() {
            items.push(CarriedItem {
                identifier: stack.item_id().to_owned(),
                aux: stack.damage as i32,
                count: stack.count as i32,
                location,
                slot: slot as i32,
            });
        }
    };
    if let Some(main) = world.get::<MainInventory>(entity) {
        for (slot, stack) in main.0.slots().iter().enumerate() {
            if slot < 9 {
                push(stack, "slot.hotbar", slot);
            } else {
                push(stack, "slot.inventory", slot - 9);
            }
        }
    }
    if let Some(armour) = world.get::<ArmourInventory>(entity) {
        for (slot, stack) in armour.slots().iter().enumerate() {
            let location = match slot {
                0 => "slot.armor.head",
                1 => "slot.armor.chest",
                2 => "slot.armor.legs",
                _ => "slot.armor.feet",
            };
            push(stack, location, 0);
        }
    }
    if let Some(offhand) = world.get::<OffhandSlot>(entity) {
        push(&offhand.0, "slot.weapon.offhand", 0);
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{parser::Cursor, selector::parse_selector};
    use crate::entity::components::DroppedItem;
    use crate::entity::mob::state::Dead;
    use crate::server::game::explosion::prime_tnt;

    #[test]
    fn nearest_selector_builds_no_candidates_and_keeps_stable_ties() {
        let mut server = crate::GameServer::with_config(crate::ServerConfig {
            world: crate::world::WorldConfig::void_spawn_platform(1),
            ..Default::default()
        });
        let world = server.ecs.world_mut();
        for _ in 0..256 {
            world.spawn((Position(DVec3::ZERO), DroppedItem));
        }
        world.spawn((Player, Position(DVec3::ZERO)));
        let mut tnt = Vec::new();
        for (x, came) in [(3, 8), (-4, 2), (0, 1), (10, 3)] {
            let actor =
                prime_tnt(world, glam::IVec3::new(x, 0, 0), Some("from_explosion")).unwrap();
            world.entity_mut(actor).insert(RuntimeId(came));
            tnt.push(actor);
        }
        world.entity_mut(tnt[2]).insert(Dead);
        let registry = CommandRegistry::vanilla();
        let mut ctx = CommandContext::new(world, CommandSource::server(), &registry);
        let all = candidates(ctx.world);
        for (text, builds) in [
            ("@e[type=tnt,c=1]", 0),
            ("@e[type=minecraft:tnt,c=1]", 0),
            ("@e[type=tnt,tag=,c=1]", 3),
            ("@e[type=tnt,c=-1]", 3),
            ("@e[type=tnt,x=1,c=1]", 3),
            ("@e[type=tnt,type=!item,c=1]", 3),
        ] {
            let selector = parse_selector(&mut Cursor::new(text)).unwrap();
            // Force the original stable distance sort, then take its first result.
            let mut sorted = selector.clone();
            sorted.count = Some(selector.count.unwrap().signum() * 2);
            let mut expected = sorted
                .resolve(&all, ctx.source.position, None, &mut |_| 0)
                .unwrap();
            expected.truncate(1);
            CANDIDATE_BUILDS.set(0);
            assert_eq!(ctx.resolve_selector(&selector).unwrap(), expected, "{text}");
            assert_eq!(CANDIDATE_BUILDS.get(), builds, "{text}");
            if builds == 0 {
                assert_eq!(expected[0].entity(), tnt[1]);
            }
        }
    }
}
