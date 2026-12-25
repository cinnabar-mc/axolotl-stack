---
status: proposed
date: 2026-12-25
decision-makers: [project owner]
---

# Keep reading `block_breaking` as an old name of two exceptions

## Context and Problem Statement

[0114](0114-choose-rules-and-protection-not-single-switches.md) makes guarded block breaking
([0056](0056-guarded-block-breaking.md)) an entry of the register and says the old key "is refused with a message that names
the new one". But every `unastar.toml` written since 0056 contains `block_breaking = "guarded"`, because the server writes
its commented default file. Refusing the key would stop every existing server at its next update, for a line that changes nothing.

## Considered Options

- Refuse the key, as 0114 says
- Read it as the exceptions it stands for, and say at the start what to write instead
- Ignore it with a warning

## Decision Outcome

Chosen option: the second. `"bds"` is `allow:fast_breaking` and `allow:air_breaking`, `"guarded"` is `block:` of both. The
warning at the start names the new settings, or says to remove the line where it changes nothing. If the key contradicts
`exceptions`, the server does not start. Everything else in 0114 stands.

The entry became two, because they are two behaviours with a recording each: inputs faster than real time, and progress
kept over the air. A server can want one of them.

### Consequences

- Good, because servers start after the update and break blocks as before.
- Bad, because `protection = "vanilla"` beside a left-over `"guarded"` is not all of vanilla. The warning says so.
- The key can go once 0114's settings have been out for a while; that is a new decision.

### Confirmation

`the_old_block_breaking_key_still_works` and `mistakes_in_the_protection_stop_the_start` in
`crates/unastar/src/config/tests.rs`.
