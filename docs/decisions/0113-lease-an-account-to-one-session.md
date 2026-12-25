---
status: proposed
date: 2026-12-24
decision-makers: [project owner]
---

# Lease an account to one session, from before its record is read until its last save is written

## Context and Problem Statement

A join read the player's record in its connection task, while the session before it could still be playing or waiting for
its leave save. The newcomer then started with an older record than the one about to be written, and everything the player
had moved in between existed twice. Nothing kept one account from being in the world twice either. When may a join read a
record, and what happens to a second login?

## Considered Options

- Lease the account; refuse a login while another session has it
- Lease the account; let the login wait until it is free
- Let the newer login win: end the older session, wait for its save, then read the record
- Read the record in the game loop when the player spawns

## Decision Outcome

Chosen option: the first. The lease is taken in `accept_join_sequence` before the record is read and given back by the game
loop when it despawns the player, which is after the leave save. It lives in the `OnlineRoster` beside the player's place,
which has the same life: a join that fails drops it, a player that leaves gives it back. A refused login is told
`LoggedInOtherLocation`.

### Consequences

- Good, because a record is never read while an older session can still change it, whatever saves it (the leave save, the
  autosave of decision 0073, the final save).
- Good, because nothing waits: neither the tick loop nor a connection task holds anything while it waits for the other.
- Bad, because a player whose connection broke is refused until the server notices that the old one is gone.
- Bad, because we do not know which of the two sessions BDS ends (question D10 in
  [technical-behaviours-to-confirm.md](../research/technical-behaviours-to-confirm.md)). If it is the older one, the third
  option can be built on the same lease: end the session that holds it, then try again.

### Confirmation

`an_account_belongs_to_one_session_at_a_time` (the lease), `a_leavers_account_stays_taken_until_its_save_is_written` (the
tick loop) and `crates/unastar/tests/account_lease.rs` (two real logins).

## Pros and Cons of the Options

### Let the login wait

- Good, because a quick reconnect never sees a refusal.
- Bad, because a second login of a player that plays on would wait for ever, so it needs a limit and then the refusal too.

### Read the record in the game loop

- Good, because the order of saves and reads is that of the loop.
- Bad, because `StartGame` carries the position, the game mode and the enchanting seed from the record, and it is sent long
  before the player spawns; and a slow read would hold up the tick.
