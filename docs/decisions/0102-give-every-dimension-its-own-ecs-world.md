---
status: proposed
date: 2026-12-24
decision-makers: [Jviguy]
---

# Give every dimension its own ECS world, and carry the server-wide state into the one that runs

## Context and Problem Statement

The owner decided to build the Nether and the End. Today one server runs one dimension: one `bevy_ecs::World`
holds its chunks, actors, players, block timers, clock, rules and scoreboard, and nothing in it says which
dimension a position is in. How does one server run three without an actor ever acting on another dimension's
blocks?

Counted in `crates/unastar/src` at `39d8448d`, without tests and generators
([design.md](../../openspec/changes/dimensions/design.md#what-assumes-one-dimension-today) has the full list):

| What | Count |
|---|---|
| Functions that take `&World` or `&mut World` and a position, and mean "the block there" or "whoever is near" | 403 in 112 files |
| Queries over actors or players | 252 in 120 files |
| Resources keyed by position or chunk (block timers, liquids, redstone, fire, light, containers, ...) | 26 |
| Unit tests written against one world | 2,597 |
| Places that mean every player of the server (chat, clock, weather, sleep, player list, rules) | about 25 |

About 20 lanes add code of the first two kinds every day.

## Decision Drivers

- No actor, block timer or explosion may touch another dimension. A mistake must fail closed.
- The compiler should find a forgotten place. Reviews will not.
- 100 players and 1,000 mobs, and no cost for a server whose players stay in the Overworld.
- Open branches must keep merging.

## Considered Options

- **A. One ECS world, the dimension in every key**: a dimension on every actor, in every chunk key, position-keyed
  resource and spatial query.
- **B. One ECS world per dimension**: server-wide state is moved into the world that runs.
- **C. One ECS world, coordinates offset per dimension**: the Nether lives at x + 2^26, and positions are translated
  on the wire, in storage, commands, generation and plugins.

## Decision Outcome

Chosen option: **B**, because a function that is given a dimension's world cannot name a block or an actor of
another one. The 403 functions, the 252 queries and the 26 resources are right as they stand, and so is what other
lanes write meanwhile.

| | A. dimension in every key | B. a world per dimension | C. offset |
|---|---|---|---|
| A forgotten place | acts on another dimension's blocks or actors: silent damage. The compiler finds missing chunk keys, but not a distance check between two actors, nor a wrong dimension passed on | reaches only its own dimension: chat not seen elsewhere, a rule that lags. Seen at once, destroys nothing | sends a position 67 million blocks off, or saves it |
| Found by | compiler for 58 chunk lookups, discipline for 252 queries | compiler: player bundles are taken apart field by field, targets of commands become `ActorRef`. Tests that read the sources: no `Entity` in server-wide state, every resource on a list | nothing: both are `f64` |
| Change in existing code | 403 signatures and their callers in 112 files, 252 queries, most of 2,597 tests | the server loop, about 25 "every player" places, 36 command executors that take targets, 6 server-wide types that hold an `Entity`, 27 files with fixed world heights | 85 position literals in 48 files, plus reads, storage, commands, plugins |
| Open branches | conflict nearly everywhere, the frozen movement judge included | merge as they are | merge, then break silently |
| Cost, everyone in the Overworld (estimate) | longer keys on every block lookup | none: a dimension nobody uses does not exist | none |
| Cost, players in all three (estimate) | every "players near me" scan visits all 100 players | about 0.1 ms per extra dimension for moving state, plus its idle systems. Scans get shorter | as A |
| Changing dimension | set a field: everyone who targets, owns, rides or views the actor keeps a valid reference and needs a check | the actor leaves one world and enters another, so old references die by the paths a despawn already takes | as A |
| Plugins | a dimension on every call | the host enters the event's dimension; new calls name one | translate every call |
| Saving | dimension from every snapshot | one snapshot function per world, one pass over all | translate every record |

The costs are estimates from the code: nothing was built or run for this record. The first lane measures them, and
its limits are in [tasks.md](../../openspec/changes/dimensions/tasks.md).

How it works, in short: `within(world, dimension, |world| ...)` is the only door. It swaps the target dimension's
world with the caller's and moves the server-wide resources over, runs the closure, and swaps back. bevy's own
renderer moves whole worlds the same way. Everything that takes `&mut World` therefore works in either.

### Consequences

- Good, because correct block and actor code is the default, also in code nobody has written yet.
- Good, because a dimension without players and loaded chunks costs nothing per tick, and is not even built.
- Good, because the worlds share nothing while they run, so ticking them in parallel stays possible later.
- Bad, because state that belongs to the whole server must be listed. Unlisted state is per dimension, the safe side,
  but a new server-wide feature that forgets the list works in one dimension only.
- Bad, because an `Entity` alone no longer names an actor: two worlds can hand out equal ids. Outside a world it
  must be an `ActorRef`. A test that reads the sources refuses an `Entity` in server-wide state.
- Bad, because a travelling player's components are moved one by one. One missing from the list is lost; a test
  that sends a fully equipped player through compares both sides.
- Bad, because systems cannot read two dimensions at once. Whatever needs both (portals, commands, saving) runs in
  an exclusive system or after the tick, one dimension after the other.

### Confirmation

- `every_resource_has_a_scope`, `server_wide_state_holds_no_bare_entity`, `block_code_never_leaves_its_dimension` and
  `a_travelling_player_loses_nothing` (lane 2) run in `cargo test -p unastar`.
- The first lane's `parity diff` is empty and no existing test changes its expectations.
- `crates/unastar/src/dimension/` is the only module that may hold two worlds; `review-change` checks it.

## Pros and Cons of the Options

### A. One ECS world, the dimension in every key

- Good, because a system can see all dimensions, and changing dimension keeps the entity.
- Good, because removing `ChunkManager::get_by_coords(x, z)` makes the compiler list every chunk lookup.
- Bad, because the lookups are the easy part. A zombie that targets by distance, a splash potion, a hopper timer or
  an explosion compiles without a dimension check, and the bug shows only when two dimensions are in use at equal
  coordinates, which is what a portal at 0, 0 gives.
- Bad, because putting the dimension inside `Position` to catch those too rewrites every line that reads one.

### C. Offset coordinates

- Good, because it is the smallest start: distances and keys separate the dimensions by themselves.
- Bad, because every boundary must translate, and a missed one is a wrong number that looks like a position.
- Bad, because the shared movement simulation is compared with BDS bit for bit, and floats lose the low bits at
  2^26.

## More Information

- Extends [0010](0010-game-state-in-ecs-resources-plugins-outside-the-world.md): game state stays in ECS resources and
  the plugin manager stays outside; there is now one world per dimension.
- Change: [openspec/changes/dimensions](../../openspec/changes/dimensions/proposal.md), with types, lanes, migration
  and the [questions for BDS](../../openspec/changes/dimensions/bds-questions.md).
