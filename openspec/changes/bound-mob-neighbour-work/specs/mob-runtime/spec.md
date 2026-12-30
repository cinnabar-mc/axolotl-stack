## ADDED Requirements

### Requirement: Local work preserves mob tick order
The server SHALL retain the directed push order, distance ties, sensor results
and movement of a full scan while avoiding work on separated actors.

#### Scenario: Aligned pairs
- **WHEN** 2,048 mobs form isolated pairs along Z at the same X
- **THEN** each receives the same impulse bits as the full scan and the pass visits at most two candidates per mob on average

#### Scenario: A shared position
- **WHEN** 1,024 mobs stand at one position with one neighbour half a block away in the same cell
- **THEN** every member exchanges pushes with the neighbour and the pass visits at most three candidates per actor on average

#### Scenario: Tied targets
- **WHEN** actors have equal distances and one moves closer after the snapshot
- **THEN** that actor comes first and the remaining ties keep their encounter order

#### Scenario: A sensor reaches its minimum
- **WHEN** a sensor with no maximum or all-match condition sees enough actors
- **THEN** it stops testing actors as soon as the minimum is met

#### Scenario: A support block changes
- **WHEN** bodies share a loaded column and their support disappears between physics passes
- **THEN** the server resolves the column once per pass and the next pass moves the bodies off the old support
