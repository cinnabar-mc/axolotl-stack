## ADDED Requirements

### Requirement: Local blast work
A batch of fuses SHALL query actors in overlapping columns for each blast and use fresh block and exposure results.

#### Scenario: Two blasts reach the same wall
- **WHEN** the first blast removes the wall and drops items
- **THEN** the second blast sees the opening and the drops, including across column boundaries

### Requirement: Incremental terrain snapshots
The server SHALL encode edited terrain off the tick thread and reuse unchanged section payloads from the same column.

#### Scenario: Edits overlap a worker
- **WHEN** a second edit arrives while the first is being encoded
- **THEN** the next worker carries both changes forward and the completed result matches a fresh encoding
