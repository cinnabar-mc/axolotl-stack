# server-authority Delta

## MODIFIED Requirements

### Requirement: Inputs that arrive together are applied together
Where `fast_breaking` is open (the `vanilla` tier), a player's `PlayerAuthInput`s that arrive in the same tick SHALL each advance the break, in arrival order, within that tick; the server does not hold a client to server time. A player's block actions after an input that completed a break MUST wait for the next tick, when that break has been committed. At most 64 actions MAY wait per player; more MUST be dropped.

#### Scenario: A burst of inputs
- **WHEN** a survival player breaking dirt by hand on a `vanilla` server sends its 2nd to 16th inputs at once
- **THEN** the block breaks on the 15th input without waiting for further ticks, and the 16th input finds air

Evidence: crates/unastar/src/server/game/blocks.rs (`apply_block_actions`, `MAX_WAITING_BLOCK_ACTIONS`), crates/unastar/src/server/game/blocks/breaking_tests.rs (`survival_breaking_answers_every_input_like_bds`: the burst scenario), [docs/quirks/bds.md](../../../../../docs/quirks/bds.md) (Blocks / mining: inputs are not held to server time)

### Requirement: Guarded breaking is the default
Survival breaking SHALL be guarded unless `fast_breaking` is open in the register: since a break's progress last began from zero at most one input of progress SHALL count per server tick, counted from the tick of its first input; a new progress MUST NOT count an input in a tick where the previous one counted one. Every input is still answered as where it is open.

#### Scenario: A flood of inputs
- **WHEN** a survival player breaking dirt by hand on a `standard` server sends 21 inputs in one tick and then 3 inputs in each later tick
- **THEN** the dirt breaks in the 15th tick, not on the 15th input

#### Scenario: A lagging client
- **WHEN** a breaking player's inputs for ten ticks arrive together
- **THEN** they count up to the ticks elapsed since the progress began, and no further

Evidence: crates/unastar/src/protection/register.rs (`fast_breaking`, `air_breaking`), crates/unastar/src/entity/components/player.rs (`BreakInputBudget`, `BreakingState::retarget`), crates/unastar/src/server/game/blocks.rs (`guard_input`, tests `guarded_breaking_counts_one_input_per_tick`, `guarded_breaking_lets_a_lagging_client_catch_up`, `guarded_breaking_begins_again_on_a_block_placed_over_air`, `guarded_breaking_begins_again_on_another_block`), [docs/decisions/0056-guarded-block-breaking.md](../../../../../docs/decisions/0056-guarded-block-breaking.md)

### Requirement: Guarded breaking begins again on another block
Unless `air_breaking` is open in the register, the progress of a break MUST begin again when the block at its position is no longer the one being broken: another block, or one put there after the progress began over the air.

#### Scenario: A block put on a break's air
- **WHEN** dirt is broken by hand on a `standard` server, the player keeps breaking the air for 30 inputs, and dirt is put back
- **THEN** the new dirt's progress begins from zero, where a `vanilla` server breaks it on the next input

Evidence: crates/unastar/src/protection/register.rs (`fast_breaking`, `air_breaking`), crates/unastar/src/entity/components/player.rs (`BreakInputBudget`, `BreakingState::retarget`), crates/unastar/src/server/game/blocks.rs (`guard_input`, tests `guarded_breaking_counts_one_input_per_tick`, `guarded_breaking_lets_a_lagging_client_catch_up`, `guarded_breaking_begins_again_on_a_block_placed_over_air`, `guarded_breaking_begins_again_on_another_block`), [docs/decisions/0056-guarded-block-breaking.md](../../../../../docs/decisions/0056-guarded-block-breaking.md)

### Requirement: Block interaction requires reach and a building game mode
Every block break action, click and placement SHALL pass `can_interact`: the player has a game mode that can break blocks (survival or creative), a finite server-tracked position, the target is inside the world height in a loaded chunk, and the nearest point of the target block is within 5 blocks of that position (6 in creative) unless `distant_blocks` is open in the register, which lifts the distance only. A failed check MUST change nothing and send an `UpdateBlock` with the server's block; a failed click also resends the neighbour and the inventory.

#### Scenario: Out of reach
- **WHEN** a survival player tries to break a block beyond reach
- **THEN** the block is unchanged

#### Scenario: The exception
- **WHEN** `allow:distant_blocks` is set and a creative and an adventure player each break a distant block
- **THEN** only the creative player's break counts

#### Scenario: Adventure mode
- **WHEN** an adventure player sends a break for a block within reach
- **THEN** the block is unchanged

Evidence: crates/unastar/src/server/game/blocks.rs (`can_interact`, `correct_block`, `handle_block_click`, tests `distant_break_leaves_block_unchanged`, `a_distant_block_breaks_only_by_exception`, `adventure_break_leaves_block_unchanged`, `forged_placement_sends_authoritative_block_and_inventory_corrections`), crates/unastar/src/entity/components/player.rs (`GameMode::can_break_blocks`)

### Requirement: Attacks on players are checked against server state
An attack aimed at another player SHALL be applied only when the attacker is alive and not a spectator, the victim is a live player that can take damage, the `pvp` game rule is on, the transaction names the held hotbar slot and its item, its claimed position is within 6 blocks of the attacker's tracked position, and the two tracked positions are within 6.7 blocks (12 in creative). The two distances are the entry `distant_hits` of the register, which no tier opens; an exception MUST lift nothing but them. A refused attack MUST change nothing and send nothing.

#### Scenario: Out of reach
- **WHEN** a survival player attacks a player whose position is 6.8 blocks from its own
- **THEN** the victim's health and velocity are unchanged and no packet is sent

#### Scenario: Claimed position off by more than 6 blocks
- **WHEN** the transaction's claimed position is 6.1 blocks from the attacker's tracked position
- **THEN** the attack is refused

#### Scenario: Spectator attacker
- **WHEN** a spectator sends an attack on a survival player within reach
- **THEN** the attack is refused

Evidence: crates/unastar/src/entity/player_life/pvp.rs (`check`, `Refusal`), crates/unastar/src/entity/player_life/tests/pvp.rs (`reach_and_the_claimed_position_limit_hits_like_bds`, `game_modes_and_the_pvp_rule_decide_who_can_be_hit`, `a_spectator_cannot_hit`), crates/unastar/src/entity/player_life/tests/protection.rs (`a_distant_hit_lands_only_by_exception`)
