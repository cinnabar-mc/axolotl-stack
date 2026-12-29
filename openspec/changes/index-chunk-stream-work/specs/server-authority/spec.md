## ADDED Requirements

### Requirement: Bounded stationary chunk selection

Streaming an unchanged view SHALL visit only changed columns, potential sends and candidates within the remaining load budgets. Eligible columns MUST keep their relative order within each budget.

#### Scenario: Generation is full
- **WHEN** a stationary player waits for a large view with no resident columns or new completions and all generation slots occupied
- **THEN** the next tick skips the unscheduled backlog

#### Scenario: A distant column becomes ready
- **WHEN** nearer columns are still loading and the send window has room
- **THEN** the player receives the available column without waiting for the nearer ones
