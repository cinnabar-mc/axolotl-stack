# Spec Delta

## Purpose
What `unastar` guarantees when one server runs the Overworld, the Nether and the End: that the dimensions cannot touch each other, how a player or another actor changes dimension, what survives a disconnect on the way, and what a hostile client cannot do with it. What vanilla does in each dimension is tracked in `docs/parity` (`world.dimensions` and the rows named in this change), not here.

## ADDED Requirements

### Requirement: Dimensions are isolated from each other
Blocks, block timers, actors and players of one dimension SHALL NOT be read or changed by the simulation of another. Only travel, commands, plugins, saving and server-wide state may cross, and each MUST name the dimension it acts in.

#### Scenario: Equal coordinates in two dimensions
- **WHEN** TNT explodes at (0, 70, 0) in the Nether while the Overworld has chests, a cow and a player at the same coordinates
- **THEN** no block, actor or player of the Overworld changes, and no Overworld player receives a packet about it

#### Scenario: Nearest player
- **WHEN** a zombie stands at (0, 70, 0) in the Overworld and the only player within its range stands at (3, 70, 0) in the Nether
- **THEN** the zombie takes no target

#### Scenario: Block timers
- **WHEN** water, a repeater and a fire are due at the same position and tick in two dimensions
- **THEN** each runs once in its own dimension

### Requirement: Server-wide state is one state
The clock, the weather, the difficulty, the game rules, the scoreboard, permissions, the player list and chat SHALL be the same in every dimension, MUST advance once per server tick, and MUST be announced to every player wherever they are.

#### Scenario: Chat
- **WHEN** a player in the Nether chats
- **THEN** every connected player receives the line once

#### Scenario: Clock
- **WHEN** players are in all three dimensions for 100 ticks
- **THEN** the clock has advanced by 100

#### Scenario: Scores of two actors
- **WHEN** an actor in the Overworld and one in the End get different scores for one objective
- **THEN** each keeps its own

### Requirement: Actor ids are unique across dimensions
Runtime ids and unique ids of loaded actors SHALL be unique over all dimensions. A player MUST keep its runtime id and unique id when it changes dimension.

#### Scenario: A travelling player
- **WHEN** a player goes to the Nether and back
- **THEN** its runtime id and unique id are those of its join

### Requirement: An actor is in exactly one dimension
A change of dimension SHALL take effect between two ticks: before it the actor is in the old dimension, after it in the new one. The destination's chunks MUST be loaded and the place decided before the actor leaves. A player MUST arrive with its inventory, armour, health, hunger, experience, effects, tags, spawn point, scores and permissions. Its open windows are closed and their items given back, and a ride, a sleep and a cast line end.

#### Scenario: A fully equipped player
- **WHEN** a player with items in every slot, a stack in an open crafting table, two effects, a tag, a score and 13 health changes dimension
- **THEN** all of it is there afterwards, the crafting stack is in the inventory, and nothing exists twice

#### Scenario: Destination that cannot be read
- **WHEN** the column of the destination fails to load, or does not load within 400 ticks
- **THEN** the player stays where it is and one warning is logged

#### Scenario: Death on the way
- **WHEN** a player dies while the destination is loading
- **THEN** it dies in the old dimension and does not travel

### Requirement: A disconnect never loses or duplicates a travelling player
A player that disconnects, or that is online when the server stops, SHALL be saved with the dimension and position it is in at that moment, and MUST join there again if the server runs that dimension.

#### Scenario: Leaving inside a portal
- **WHEN** a player disconnects while it waits in a portal or the destination loads
- **THEN** its record has the old dimension and position

#### Scenario: Leaving on the loading screen
- **WHEN** a player disconnects after it was moved and before its client answered
- **THEN** its record has the new dimension and the arrival position, and it joins there

### Requirement: Clients cannot steer a change of dimension
Only the server SHALL start a change of dimension, and only one at a time per player. An acknowledgement or loading-screen message that belongs to no change under way, or names another loading screen, MUST change nothing. While a client has not answered, its movement inputs MUST be ignored. The protection of an arriving player MUST end 600 ticks after the move, whether or not its client answered.

#### Scenario: Unasked acknowledgements
- **WHEN** a client sends 1,000 dimension acknowledgements and loading-screen messages without travelling
- **THEN** its dimension, position and health do not change

#### Scenario: A client that never answers
- **WHEN** a client ignores the change of dimension for 600 ticks and a mob stands next to its player
- **THEN** the player can be hurt from then on, at the arrival position

### Requirement: Chunk requests are answered for the player's dimension only
A sub-chunk request that names a dimension the player is not in SHALL be answered with the wrong-dimension result for each entry, within the limits that apply to every request, and MUST NOT load, reveal or acknowledge a chunk.

#### Scenario: Spying on another dimension
- **WHEN** a player in the Overworld requests a sub-chunk of a loaded Nether column
- **THEN** the answer has no blocks and says wrong dimension

### Requirement: Travel costs a bounded amount
One change of dimension SHALL ask for at most 25 columns, at most 64 actors MUST change dimension per tick, and the search for a portal MUST use saved portal records, not a scan of blocks. A portal frame check MUST read at most 23 by 23 cells per axis.

#### Scenario: A flood of items
- **WHEN** 1,000 items lie in a lit portal and may travel
- **THEN** at most 64 leave per tick and the others follow

### Requirement: An unused dimension costs nothing
A dimension without players, loaded chunks, pending writes and ticking areas SHALL NOT be simulated, and one that was never entered SHALL NOT be created.

#### Scenario: Everyone in the Overworld
- **WHEN** a server with the default configuration starts and no player leaves the Overworld
- **THEN** no Nether or End chunk is generated, and neither dimension is ticked

#### Scenario: The last player leaves
- **WHEN** the only player in the Nether goes home and the unload grace period has passed
- **THEN** its chunks are saved and unloaded, and the Nether is no longer ticked

### Requirement: Existing worlds open unchanged
A world saved by a server that ran only the Overworld SHALL open with every chunk, actor, player and level record as it was, without a conversion at start. A world saved with `world.dimension` 1 or 2 MUST keep running as that single dimension with its stored blocks.

#### Scenario: An Overworld world
- **WHEN** a world saved before this change is opened, and closed again without a change
- **THEN** no Overworld chunk record has changed and no record of another dimension was added

#### Scenario: A single-dimension world with blocks below y 0
- **WHEN** a world with `world.dimension = 1` has stored blocks at y -10
- **THEN** they load and are saved again
