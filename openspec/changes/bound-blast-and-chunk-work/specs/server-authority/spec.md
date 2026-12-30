## ADDED Requirements

### Requirement: Local blast work
A batch of fuses SHALL query overlapping 3D buckets at each blast and reuse cells only while the surrounding chunk revisions match.

#### Scenario: Two blasts reach the same wall
- **WHEN** the first blast removes the wall and drops items
- **THEN** the second blast sees the opening and the drops, including across column boundaries

#### Scenario: An earlier blast moves an actor
- **WHEN** a blast wakes a player or unseats a rider across a bucket boundary
- **THEN** the next blast SHALL find the actor at its new position

#### Scenario: A chain in open air
- **WHEN** every sampled cell and the blast centre span clear space with loaded neighbours
- **THEN** the server SHALL trace no sight rays and preserve hit order, motion bits and random draws

#### Scenario: A command selects one nearby actor by type
- **WHEN** equally near actors match a type and count of one
- **THEN** the server SHALL select the first in command order without building candidates of other types

### Requirement: Incremental terrain snapshots
The server SHALL encode full columns off the tick thread and reuse unchanged section payloads from the same column.

#### Scenario: Edits overlap a worker
- **WHEN** a second edit arrives while the first is being encoded
- **THEN** the completed result includes both changes and matches a fresh encoding

#### Scenario: A block changes every tick
- **WHEN** a player requests a view with a continuously edited block
- **THEN** the server catches up the dirty section and completes the view without waiting for edits to stop

#### Scenario: Terrain compresses poorly
- **WHEN** a stored view streams over a slow link
- **THEN** the server budgets for the payload and both heightmaps without assuming any compression savings
