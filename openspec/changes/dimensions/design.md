# Design: three dimensions in one server

## Context

Motivation and scope: [proposal.md](proposal.md). The main choice, one ECS world per dimension, is
[decision 0102](../../../docs/decisions/0102-give-every-dimension-its-own-ecs-world.md) with its alternatives. This
file says how, exactly enough to build from. Lanes are in [tasks.md](tasks.md), what each lane closes in
[parity-rows.md](parity-rows.md), what BDS must still answer in [bds-questions.md](bds-questions.md) (Q1, Q2, ...).

Paths without a crate are in `crates/unastar/src/`. Counts are of `39d8448d` (join/wave-3).
Statements about vanilla name their evidence. "Published" means a public reference nobody here has measured, so a
value built on it goes into the row's `provisional`.

### What assumes one dimension today

| Area | Today | With a world per dimension | Lane |
|---|---|---|---|
| Chunk map | `ChunkManager` keys `(x, z)`, holds one `WorldConfig` with one `dimension` and one generator (`world/ecs/manager.rs`) | unchanged, one per world, `dimension()` from the world | 1 |
| Streaming, views, unloading | `ColumnLoads`, `ChunkLoader`, `ChunkViewers`, `ChunkTickingState` key `(x, z)`; `LevelChunk` names `ChunkLoadConfig::dimension`; `SubChunk` answers echo the dimension the client named | unchanged, one per world; a request naming another dimension is refused | 1 |
| Generation pool | one pipeline and one bounds per pool, up to 16 threads (`world/ecs/generation_worker.rs`) | one pool; the request brings its pipeline and bounds | 1 |
| World height | `MIN_Y` and `SUBCHUNK_COUNT` are used as the world's height in 27 files | `DimensionRules::build` | 1 |
| Block light | `WorldLight` keyed by column | unchanged, one per world | - |
| Sky light, daylight | every world has a sky (`world/clock.rs`, `world/weather/sky.rs`) | `DimensionRules::sky` | 11 |
| Storage | keys and `WorldProvider` calls carry a dimension already (`storage/keys.rs`, `blazedb.rs`); biome records always have 24 sections from y -64 | biome records by the dimension's range | 3 |
| Autosave (#145) | one pass over one world, `Entity` per chunk | one pass over all worlds, `ActorRef` per chunk | 3 |
| Ticking areas (#146) | `kept_chunks(dimension)` exists; commands use the one dimension | each world asks for its own | 3 |
| Actors and near queries | 252 queries without a dimension; `EntityGrid` keyed by chunk | unchanged | - |
| Spawning and caps | per loaded chunk, census over the world (`entity/spawning/cycle.rs`) | unchanged, so caps are per dimension (Q18) | 7 |
| Random ticks, block updates, redstone, fire, explosions, falling blocks, containers | position-keyed resources, `&mut World` functions | unchanged | - |
| Liquids | `Liquids::nether` exists and is always `false` | set when the world is built | 11 |
| Clock, weather | one clock, one weather, sent to every session in the world | server-wide, ticked by the home world, sent to every player | 1, 11 |
| Regional difficulty | from difficulty and clock, takes no position | unchanged | - |
| Commands | `CommandSource::dimension` exists; everything but six commands is refused outside the Overworld (`command/exec/execute.rs`); targets are `Entity` | a command runs in its source's world; targets are `ActorRef` | 2 |
| `/locate` | answers for a flat world only | runs in the source's world; the search is not part of this change | - |
| Plugins | positions and players without a dimension; one `World` pointer (`plugin/manager.rs`) | the host enters the event's dimension; API 0.4.0 names it | 12 |
| Player record | `PlayerData::dimension` exists, filled from the config; records of another dimension are skipped at join (`server/connect.rs`) | filled from the player's world and honoured | 2 |
| Join packets | `StartGame`'s dimension comes from the shared template | per join | 2 |
| Beds, respawn anchor | a bed works everywhere; an anchor always explodes (`server/game/respawn_anchor.rs`) | `DimensionRules` | 11 |
| Movement judge | reads blocks through `ChunkManager` (`entity/player_life/authority.rs`) | unchanged, not touched | - |
| Sessions | `SessionEntityMap`: session to `Entity` | `OnlinePlayers`: session to `ActorRef` | 1 |

The generators are further than the parity goal suggests. The Java-style generator already makes the Nether and the
End, with fortresses, bastions and end cities: 769 Nether and 509 End frames equal native Java
(`crates/unastar/README.md`, "Compatibility Evidence"). `WorldGenerator::build` only ever asks for the Overworld. The
Bedrock-style generator compiles Overworld biomes only (`unastar_bedrock_codegen/src/model.rs`); its Nether surfaces
are written and tested but never run.

## Goals / Non-Goals

**Goals:** block and actor code stays correct without knowing about dimensions; one owner per file across lanes; no
measurable cost while everyone is in the Overworld; existing worlds open unchanged.

**Non-Goals:** custom dimensions from add-ons; ticking worlds in parallel (nothing here prevents it); maps
(`player.maps`); raids and patrols; making every cave, vein and plant of the Bedrock-style Nether stand
where BDS has it (its terrain and biomes do).

## Decisions

### 1. Types and modules

New module `dimension/`. Nothing outside it holds two worlds.

| File | Holds | Lane |
|---|---|---|
| `dimension/mod.rs` | `Dimension`, `ActorRef` | 1 |
| `dimension/worlds.rs` | `ParkedWorlds`, `within`, which worlds are awake, `broadcast` to every player | 1 |
| `dimension/scope.rs` | the list of server-wide resources, which moves them, and the list of per-dimension ones | 1 |
| `dimension/online.rs` | `OnlinePlayers` | 1 |
| `dimension/rules.rs` | `DimensionRules` | 1, values by 11 |
| `dimension/travel/mod.rs` | `Departing`, `Arrival`, `begin`, `run` | 2 |
| `dimension/travel/player.rs` | taking a player out and putting it in, `Arriving` | 2 |
| `dimension/travel/exchange.rs` | the packets, in BDS's order | 2 |
| `dimension/travel/actor.rs` | mobs and items | 6 |
| `dimension/portal/{records,contact}.rs` | `PortalRecords`, who stands in a portal | 4 |
| `dimension/portal/{frame,link}.rs` | Nether portals | 4 |
| `dimension/portal/{end,gateway}.rs` | End portals and gateways | 5 |

```rust
/// The one dimension type: `command::context::Dimension` moves here and is re-exported.
/// As a resource it says which dimension a world is.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Dimension { #[default] Overworld, Nether, TheEnd }
// ALL (tick order), wire() -> i32, TryFrom<i32>, FromStr/Display as `/execute in` spells them.

/// An actor and the dimension it is in. An `Entity` alone means nothing outside its world.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ActorRef { dimension: Dimension, entity: Entity }

/// Runs `f` in `dimension`'s world; `None` when the server does not run that dimension.
pub fn within<R>(world: &mut World, dimension: Dimension, f: impl FnOnce(&mut World) -> R) -> Option<R>;
```

`JavaDimension` stays: it names a pinned Java preset. It gets `From<Dimension>`. Storage and packets keep `i32`,
converted at their edge.

### 2. `within`: one door between worlds

`GameServer::ecs` stays and is the *home* world: the Overworld, or the one dimension of an old single-dimension
config. The other worlds are parked in its resource `ParkedWorlds`. `within`:

1. returns `Some(f(world))` when `world` already is that dimension;
2. takes `ParkedWorlds` out of `world`, and the target out of it, building the target on first use;
3. moves every server-wide resource that is present from `world` to the target;
4. `std::mem::swap`s the two `World` values, so the caller's `&mut World` now is the target;
5. parks the caller's world, puts `ParkedWorlds` into the target, runs `f`, flushes the commands `f` and its hooks
   queued (they belong to this world), and undoes 5 to 2.

It nests: from the Nether, `within(Overworld)` finds the Overworld parked. Safe Rust; `World` and `Schedules` are
`Send + Sync`, and an exclusive system may swap because it gets the same `World` back before it returns. bevy's
renderer does the same with its main world.

Rules for callers:

- Never per packet, per actor or per block. Group by dimension first: one call costs about 70 resource moves each
  way (estimated 10 to 20 µs).
- Only with `&mut World`. A system with `Query` or `Res` parameters, an observer and a component hook see one world;
  they leave a component or a request behind for an exclusive system.
- A `QueryState` belongs to one world. bevy panics on a foreign one, so make it inside the closure.
- Do not call it inside `resource_scope` of a server-wide resource, except `CommandRegistry`: the target would lack
  the resource. The registry is passed along by reference.
- **Change detection.** A resource that moved looks added and changed to every reader, in both worlds, because bevy's
  ticks are counters of one world and are not taken along. `is_changed` of a server-wide resource may skip work that
  would come out the same; it never proves that something happened. Components are not affected.
- `command::execute` enters the dimension of the source's actor before it takes the registry out.
- A panic inside `f` leaves the worlds swapped. The server does not catch panics in a tick, so none survives.

*Alternative:* make every command, plugin and portal function generic over "several worlds". Rejected: about 1,300
functions take one world today, and all of them work unchanged through `within`.

### 3. What is server-wide

A resource is per dimension unless `dimension/scope.rs` lists it as server-wide. The default is the safe side: a
forgotten entry makes a feature work per dimension, it never mixes two.

`server_wide!` in that file turns the list into the function that moves the resources, so what is listed is moved.
Two tests read the crate's sources, because no single test server creates every resource (some exist only after a
certain block was used):

- `every_resource_has_a_scope`: each type that is a `Resource` is on the server-wide list or on the per-dimension one,
  and on one only. A new resource fails it until somebody decides.
- `server_wide_state_holds_no_bare_entity`: no server-wide type names bevy's `Entity`, however deep in the crate's own
  types and aliases; `ActorRef` ends the search, because it names its dimension. A type name that could mean two types
  fails it.

An auto trait (`NoEntity`, with `impl !NoEntity for Entity`) would let the compiler say the second. It needs the nightly
features `auto_traits` and `negative_impls`, and a written exception for every `dyn Trait` and foreign type with one
inside. Lane 1 was written without a compiler at hand and took the test instead; nothing depends on the choice, and the
trait can replace the test in a small PR of its own.

| Server-wide | Types |
|---|---|
| Registries, fixed after the start | `ActorDefinitionRegistry`, `ActorPropertyRegistry`, `MobRegistry`, `EntityRegistryResource`, `ItemRegistryResource`, `BlockRegistryResource`, `RecipeRegistryResource`, `CraftingCatalogResource`, `CraftingExecutorResource`, `RecipeUnlocks`, `PathBlockTable`, `MotionTable`, `LiquidStates`, `CircuitTable`, `NaturalSpawnRules`, `PlayerRules`, `SleepIds`, `ExhaustionValues`, `BookItems`, `StationRules`, `ActorPickItems`, `ServerConfigResource`, `ServerWorldTemplate`, `CommandRegistry` |
| Files and storage | `PlayerProviderResource`, `PlayerDataStoreResource`, `LevelStorage`, `WorldFiles`, `ServerFiles`, `ServerIdentity`, `StreamStats`, `Autosave` (#145) |
| The world's state | `TickCounter`, `WorldTime`, `ClockSync`, `Weather`, `WeatherLevels`, `WeatherRandom`, `Difficulty`, `GameRules`, `StartGameWorldState`, `Scoreboard`, `MobEvents`, `TickingAreas`, `Structures`, `LevelSpawn`, `WorldSpawn`, `FunctionRegistry`, `FunctionSchedule`, `RunningFunction`, `PortalRecords`, `DragonFight` |
| Players and administration | `OnlinePlayers`, `OnlineRoster`, `OperatorList`, `Allowlist`, `ServerSettings`, `PlayerLimit`, `SaveState`, `StopRequested`, `ConsoleCommands`, `ConsoleNotes`, `SkinChecks`, `SkinDeliveries`, `TimerManager`, `ItemEntityIdCounter`, `ActorIds`, `Autosave`, `UnloadWritesPaused` |

`ItemEntityIdCounter` and `ActorIds` are on the list so that runtime and unique ids stay unique across
dimensions. Players' runtime ids come from the session, so they survive a change of world.

Everything else is per dimension: chunks, loads, light, block timers, liquids, redstone, fire, containers, grids,
packet queues, plugin events and actions, random generators, `Messages`, `Schedules`. So are `AnchorIds`, `GolemBlocks`
and `ExplosionBlocks`: block ids that a world looks up when it first needs them, equal in all of them.

Types on the list that held an `Entity`, and what they hold instead: `SessionEntityMap` (became `OnlinePlayers`),
`Scoreboard` (`ScoreHolder::Entity`) and `FunctionSchedule` (through `CommandSource`): `ActorRef`. `SkinDeliveries` and
`SkinChecks`: session ids. `Autosave` is lane 3's.

**Every player.** `OnlinePlayers` keeps, per session, the `ActorRef` and the unique id the player is saved under, and
finds a player by either (`get`, `find`). It holds no connection: the `PlayerSession` component is the one place that
does, and `dimension::broadcast(world, packet)`, or the parameter `Everyone` in a system, visits the players of all
worlds. These places mean the whole server and use it: `command/context.rs`
(`broadcast`, `candidates`), `command/mod.rs::run_as_player`, `command/exec/{admin,chat,difficulty,gamemode,op}.rs`,
`entity/player_life/death.rs` (death messages), `entity/player_life/sleep.rs` (who must sleep, Q15),
`server/game/client_packets/permissions.rs`, `server/game/roster.rs`, `world/{clock,scoreboard}.rs`,
`world/weather/cycle.rs`, `plugin/manager.rs` (chat, count, list), `server/game/mod.rs` (save all, quit all).
All other player queries mean "near me" and stay.

### 4. The tick

```
network events; then for each awake dimension: within(route its sessions' packets)
for each awake dimension, home first, then Overworld, Nether, End: within(run its schedule)
travel::run            departures become arrivals, one dimension after the other
tick counter + 1       (increment_tick leaves the schedule)
autosave step          (#145, over all dimensions)
plugins                each dimension's events inside within
disconnects            save, despawn
```

- `GameServer::with_config` creates the server-wide state (`install_rules` the registries and what is compiled from
  them) and calls `install_dimension`, which registers a dimension's resources, observers and systems and is what
  `build_world` makes a parked world with. The schedule is in the world (`Schedules`, label `DimensionTick`), so a world
  is complete by itself.
- Every world has the same schedule. What must run once per server tick asks for the home world: the clock and the
  weather cycle with `run_if(dimension::at_home)`, console lines, scheduled functions and skin deliveries with
  `dimension::is_home`. The home world always ticks, first, so the others see this tick's clock. Score tags stay per
  dimension: a tag goes to the player and those who see it.
- Another dimension is **awake** while it has a player, a loaded or loading chunk, a write in flight or a ticking area.
  Chunks unload by the ordinary grace period, then it sleeps. A dimension nobody entered is not built.
- The server builds the dimensions with ticking areas at start. The others are built by the first `within`: one
  slow tick, measured by lane 1. If it is over 25 ms, build them all at start instead.
- `InboundQueues::drain_tick` is unchanged (#139 rewrites it), so budgets and order per session stay as they are:
  `GameServer::route_packets` sorts what it gave by dimension and enters each once. The
  change `ordered-packet-apply` keeps one packet log per world; its two passes run per dimension. Players in
  different dimensions cannot hit each other, so nothing measured there is lost.

### 5. Height, sky and other rules of a dimension

```rust
#[derive(Resource, Clone, Debug)]
pub struct DimensionRules {
    pub build: Range<i32>,        // legal block heights; the only field of lane 1, the others are lane 11's
    pub sky: bool,                // sky light, daylight, rain, lightning
    pub brightness: [f32; 16],    // replaces OVERWORLD_BRIGHTNESS_RAMP
    pub water: WaterRule,         // Places | Evaporates
    pub lava: LavaRule,           // delay and depth step
    pub beds: BedRule,            // Sleep | Explode
    pub anchors: AnchorRule,      // SetsSpawn | Explodes
    pub scale: i32,               // horizontal blocks per Overworld block: 1 or 8
}
```

Values come from `crates/unastar-data/data/measured/dimensions.json`, decoded at start with a typed error. Lane 11 creates
that file; until then `DimensionRules::vanilla` has the three height ranges. What exists
as evidence today: heights 0..128 and 0..256 (sub-chunk records of BDS worlds, `world.persistence`), Nether lava
(`data/measured/liquids/liquids_nether.json`). The rest waits for Q8 to Q14; until then the published value stands and is
listed as provisional. The packs ship no file for the vanilla dimensions.

`MIN_Y` and `SUBCHUNK_COUNT` stay the size of a chunk's memory in every dimension. They become
`pub(in crate::world)`, so the compiler lists the 27 files that use them as the world's height. Those ask
`world.build_range()` (a `BlockSource` method; `dimension::build_range(world)` is the same), or the chunk's
`block_bounds()`. `Chunk::STORAGE` and `Chunk::SECTIONS` are the memory's size for code outside `world/`.

A chunk is cut to the range when it is loaded or generated (`Chunk::confine`): outside it reads as air and takes no
block, and `store_block` stores and sends nothing there, so a caller that forgot to ask does no harm.

On the wire a column's biome sections and its sub-chunk limit count from `build.start`. `EncodedColumn` uses the chunk's
bounds instead of `LOWEST_SUBCHUNK`. How many sections BDS sends is Q2.

### 6. Travel

```rust
/// Wants to leave this dimension. One at a time; a second request is refused.
/// `afterwards` is sent to the player once it has left (the message of the `/tp`).
#[derive(Component)] pub struct Departing { to: Dimension, arrival: Arrival, since: u64, afterwards: Vec<McpePacket> }

pub enum Arrival {
    At { feet: DVec3, yaw: f32, pitch: f32 },             // /tp, plugins                 lane 2
    Respawn,                                              // the player's spawn point      lane 2
    NetherPortal { near: IVec3, entered: PortalContact }, // search, else build            lane 4
    EndPlatform, EndExit, Gateway { exit: IVec3 },        //                               lane 5
}
```

`travel::begin(world, actor, to, arrival)` is the only way to ask. It refuses a dimension the server does not run, an actor
that is departing, a dead one that does not respawn, and until lane 6 whatever is not a player (later a `dimension_bound`
actor). `travel::run` comes after all schedules and after the plugins, whose events still name the actor in its old world. It
takes every `Departing`, and enters each destination once a tick however many wait. What plugins asked for in that tick goes
along with the player, but for a teleport, whose place was one of the old dimension:

1. **Loading.** Inside the target it asks for the columns the arrival needs, with the existing `request_column`. Until
   all are loaded, the actor stays where it is, in its old world, and can walk away, be hurt or leave.
2. **Resolving.** `Arrival::resolve(&mut World) -> DVec3` finds or builds the place. Each variant has its function in
   its lane's file.
3. **Moving**, in one call without a tick in between: `leave_world`, take out, put in, tell `OnlinePlayers`.

A player:

- `leave_world` ends what ties it to the old world: it dismounts, wakes up, its windows close and give their items back, and
  it stops breaking and editing. A line it cast, leads it holds and mobs after it find it gone, as when it disconnects.
- What goes along is one typed list, `Carried` in `travel/player.rs`; what is about the old place is another,
  `stays_behind`. After both, nothing may be left on the entity. A test reads the sources and asks for every
  component the crate defines whether it goes along, stays, or is never on a player (`travel/not_a_players.txt`); one that is met
  all the same is logged and left behind.
  `a_travelling_player_loses_nothing` compares the record and the components of both sides. (Planned were two
  bundles taken apart without `..`; many components are optional and no bundle has them.)
- Rebuilt in the target: `Position`, `ChunkLoader`, `LastPublisherState`, `SpatialChunk`, `LastBroadcastPosition`,
  `ActorViewers`, `BreakingState`, `PlayerMotion::spawned`, fall and move state. Everything else is carried.
- Old viewers get `RemoveActor` from the `ActorViewers` hook that runs today when a player leaves; new ones get
  `AddPlayer` from `sync_player_viewers`. References to the old `Entity` (targets, owners, leads) die as in a despawn.

`exchange.rs` tells the clients what BDS tells them, in the same ticks (Q1; replayed from
`travel/testdata/bds-travel.jsonl`). BDS sends nothing the client knows already, so what was sent to it (attributes, actor
data, effects, equipment) is carried too. Loading screens are numbered over the whole server.

Then `Arriving`: the player is in the target world and its chunks stream, whatever the client does. Its
`PlayerAction` `ChangeDimensionAck` ends it. Until then its inputs are dropped, and so, ours, is everything else it does to
blocks and actors. What it does in its own inventory (`ItemStackRequest`, `MobEquipment`) counts, or its client would show
another one than the server has. Mobs do not target it and nothing hurts it before the acknowledgement or the `ServerboundLoadingScreen` end that names
its screen. It may change dimension again before it has answered, and one acknowledgement is enough for both (Q3).

A dead player lies where it died until its client asks to respawn. Then it travels dead (`Arrival::Respawn`) to the Overworld
and respawns there as always, one tick later. It is saved where it will come back.

Mobs and items (lane 6): a mob travels as its saved record, `encode_mob`, despawn, `restore_mob` with the new
position and the same unique id. Saving already covers a mob completely, and what it drops (targets, paths) should not
travel. An item moves as its bundle. Other actors stay until measured (Q7).

Projectiles (lane 6, task 6.6): the packs bind arrows, tridents, fireballs, wither skulls and fishing hooks to their
dimension (`dimension_bound`). A pearl, a snowball, a potion and a wind charge are not bound, so they may cross, as their
bundle with their velocity.

- **A thrower is an id, not an `Entity`.** A player's `Entity` changes when it travels or joins again, so today a pearl
  forgets its thrower at both. `Projectile` and `ProjectileFlight` keep the thrower's unique id and find the actor when
  they need it, a player with `OnlinePlayers::find`. That id is the one the player is saved under (`PlayerUniqueId`), not
  the id on the wire, which comes from the session and is another one after a rejoin.
- **A pearl that lands while its thrower is in another dimension** does nothing (Q7b, measured).
- **Pearls that wait** (held up by a bubble column until a trapdoor closes) need three things: bubble
  columns that lift projectiles, a pearl that keeps its chunk in memory and is saved with it, and the thrower as an id
  (`Pearl`). What BDS does after an unload, a rejoin and a death is Q7b.
- Limits: one pull per player and tick; a pearl never starts a second travel; `Arriving` protects as in every travel.

### 7. When something goes wrong

| Moment | Where the actor is | What is saved, what happens at the next join |
|---|---|---|
| Standing in a portal, waiting | old world | old dimension and place; the wait starts again |
| `Departing`, target loading | old world | the same. The requested columns unload after their grace period |
| Target column unreadable, or not loaded after 400 ticks | old world | `Departing` is dropped, the actor must leave the portal before it may try again; one warning; a respawn goes on all the same, because nobody can stay dead |
| `Arriving`, then the client disconnects | new world | new dimension, at the arrival. A player that joins inside a portal must leave it first (BDS: Q6) |
| Server stops | as above | as above |
| Crash | - | the last saved player record: its dimension and place are from one snapshot |
| Player dies while `Departing` | old world | the death cancels the travel |

There is no moment in which an actor is in no world or in two: step 3 is one call on the tick thread, and it does not
start before the place is resolved.

### 8. Limits against hostile clients

Ours, unless a question answers them. Each gets a test.

| What | Limit |
|---|---|
| `ChangeDimensionAck` or loading-screen end without a travel, a second time, or with another id | ignored, as BDS does with the first (Q3) |
| A loading-screen start without a travel | ignored; BDS disconnects the client (Q3). Copy that once a vanilla client's own screens are recorded: its join shows one that has no id |
| A client that never answers | as on BDS there is no limit: it stands there unhurt, sees its view and can do nothing. (Planned were 600 ticks; Q3 says nobody gives up) |
| Travels per player | one at a time while the destination loads; after an arrival the portal must be left first |
| Columns a travel asks for | at most 25 |
| Actors moved per tick, all dimensions together | 64, the rest wait; a player always goes first |
| `SubChunkRequest` naming a dimension the player is not in | answered `WrongDimension`, which Mojang documents for this case, counted like refusals now |
| Portal search | by record, never by scanning blocks; at most the 289 columns within 128 blocks are looked up in a map |
| Frame check when fire is placed | at most 23 x 23 cells per axis, no recursion, only next to obsidian |
| Portal and gateway places | clamped into the target's bounds and build range; no arithmetic on client values |

### 9. Portals (lanes 4 and 5)

- `PortalRecords` (server-wide): a list of `{dimension, corner, axis, width}`. BDS saves the same in its
  `portals` record: dimension, `Span`, the lowest corner cell on the west or north side (`TpX`, `TpY`, `TpZ`) and the
  axis (`Xa`, `Za`), without the entries of broken portals
  (measured: `docs/research/dimensions-bds-1.26.51.md` on `parity/measure-dimensions`). Lane 4 adds it to
  `storage/level/records.rs`, strict like its neighbours: a record it cannot read stops the start and stays on disk.
- Frames, lighting and breaking: port `server/game/block_behaviour/utility/portals.rs` of
  `origin/integration/2026-11-04-lanes`. Its recordings `crates/client-diff/scenarios/blocks-{nether,end}-portal` are BDS
  1.26.51 and become fixtures. The rest of that file is a claim to check against the measured frame tables: 2 to 21 wide, 3
  to 21 high, corners free, no crying obsidian, fire in any inner cell, not in the End. One difference is known already:
  a portal block set by a command stays until a block beside it changes, while the old code checks it a tick later.
- Built for players (lane 4): `portal/{frame,records,contact,link}.rs`. A search reads at most some 600 blocks; `PortalRecords` is a
  plain list in the order of lighting, read once per journey. A new portal needs one read of the columns around, one per tick.
- Contact is a component on actors that move, filled where `entity/player_life/environment.rs` and the mobs' block
  contacts already walk a box's blocks. No new scan.
- Linking: the position times or divided by `scale`, the nearest record in range, else a new portal. Wait times, range,
  tie-breaks and where a portal is built: Q5, Q6.
- The End: frames and eyes, the platform (Java's `end_platform` feature exists), the exit portal and gateways as block
  actors.

### 10. Generators (lanes 2 and 8)

`WorldGenerator::for_dimension(dimension)`:

| `world.generator` | Nether | End |
|---|---|---|
| `java` | Java-style, same seed | Java-style, same seed |
| `bedrock` | Java-style until lane 8, then Bedrock-style | the same |
| `super_flat` | Java-style, seed 0 (that BDS flat worlds have an ordinary Nether is Q17) | the same |
| `void_spawn_platform` | the same platform | the same platform |

`[world.nether] generator` and `[world.the_end] generator` override it. Until lane 8 a `bedrock` world logs at start
which generator its Nether uses.

- Java's Nether stores blocks up to y 255, Bedrock's up to 127. The chunk is cut to `DimensionRules::build` after its
  conversion, which removes what Java grows on the roof. Quirk row in `docs/quirks/java.md`.
- One generation pool for all dimensions. A request carries its `Arc<ChunkPipeline>` and bounds; two requests of
  different dimensions never wait for each other.
- Bedrock-style Nether and End (lane 8): **not** on the Java-exact noise. Q23 showed that decision 0053 stops at the
  Overworld: at the same seed BDS's Nether agrees with Java's no better than chance, and its outer End islands lie
  elsewhere. Both dimensions draw their noises from the world seed's 32-bit Mersenne Twister, as BDS's other measured
  randoms do; the Nether has the height shape Java dropped in 1.16, the End has Java's formula. Built that way, 9 of
  3.3 million Nether blocks and 5 of 939,000 End blocks differ from the saved chunks.
- The Nether's biomes are the nearest of the packs' `multinoise_generation_rules`, zoomed from 4 x 4 blocks to blocks as
  old Java worlds did, which gives the ragged borders BDS saves; a chunk stores them per block column. Surfaces and the
  19 feature rules come from the packs. Ores are counted in the saved chunks. What BDS ships no data for and the
  chunks do not settle (glowstone, springs, fire, fortresses, chorus, small End islands) follows Java's rules on BDS's
  terrain and is provisional. Bastions and end cities are built from the templates in the packs.

### 11. Commands and plugins

- `dispatch` enters the source's dimension, so `CommandContext::world` is the world the command acts in. `/execute in`
  only changes the source. `RUN_IN_EMPTY_DIMENSIONS` and `other_dimension()` go; the captured answers for an unloaded
  dimension follow from nothing being loaded.
- `entities()`, `players()` and `entity()` return `ActorRef`. 36 executors with 74 calls stop compiling and use
  `ctx.at(actor, |world, entity| ...)`. Selectors with a position look in the source's dimension, plain `@a` and `@s` in
  all (measured, `docs/quirks/bds.md`, "Commands / execute in"); plain `@e` is Q16.
- `/tp` within a dimension is what it is today. Into another one it calls `travel::begin` with `Arrival::At`.
- Plugins, API 0.4.0 (lane 12): `enum dimension`, `player.get-dimension`, `player.teleport-to(dimension, vec3)`,
  `host.get-block-in` and `set-block-in`, event `on-player-change-dimension(player, from, to)` after the move.
  `get-block` and `set-block` mean the dimension of the event being handled, and the Overworld in `on-load`, `on-tick`
  and `on-timer`. Events are handled one dimension after the other, in order within each.

## Risks / Trade-offs

- [A new server-wide feature forgets the list] → the test above names the resource; the feature works in the Overworld.
- [Carrying costs more than estimated] → lane 1 measures it before anything builds on it. Way out: hand the fixed
  registries out as `Arc` clones once, which halves the moves.
- [The Java-style generator keeps every chunk it made in memory, now for three dimensions] → decision 0034, still
  proposed. Lane 2 reports the growth; building 0034 comes before calling `world.dimensions` done.
- [Core conflicts with the lanes running now] → lane 1 changes no block or actor function. Its wide edits are the
  height constants and the "every player" places, and both are one-line changes. Land it between waves.
- [#145 rewrites the save path at the same time] → lane 3 starts after #145 is merged. Until then only the home world is
  saved by an autosave, and every world by unload and shutdown (lane 2 wires those two).

## Migration Plan

- A world of a config with `world.dimension = 0`, the default, keeps every record. Overworld keys are unchanged; the
  other dimensions start empty and generate when first entered. Nothing is converted at start.
- `world.dimension = 1` or `2` keeps its meaning, "this server runs only this dimension", with today's height range of
  -64..320, so columns such a server saved outside the vanilla range load as they are. It logs that the key is for old
  worlds. Portals do nothing there.
- New keys, all optional: `[world.nether]` and `[world.the_end]` with `enabled` (default `true`), `generator` and
  `bounds`. Default bounds: `world.bounds` for the End, and for the Nether the same divided by 8, rounded outwards.
- Biome records of dimensions 1 and 2: unastar wrote 24 sections from y -64, BDS writes 8 and 16 from y 0. More sections
  than the dimension has means the old form. It is read as such and written in BDS's form at the next save.
- A stored column with blocks outside its dimension's range (a world that once ran with `world.dimension = 1` or `2`) is
  cut in memory: a client reads as many sections as its dimension has, so a wider column cannot be shown. **What is cut
  must not be lost at the next save**, and cutting alone would lose it: LevelDB keeps the section records outside the
  range, but all block entities of a chunk are one record, and `snapshot_chunks` saves every column with actors, so
  BlazeDB, with a column in one record, loses the blocks without anybody having edited one. So lane 2, before anybody can
  get there, lets `ChunkColumn` carry the cut sections and block entities and writes them back as they were (task 2.12).
- `PlayerData` gets `spawn_dimension` (default 0) and `spawn_anchor` (default none). Old records need nothing.
- A player saved in a dimension that is switched off goes to the next spawn rule, as today.
- Going back to an older build: it runs the Overworld of the same database and ignores the other keys. Players saved in
  the Nether join at the spawn.

## Open Questions

None that would change the types, the lanes or the specs. What BDS does in detail is in
[bds-questions.md](bds-questions.md), each with the file its answer goes into.
