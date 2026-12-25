# Proposal: protection tiers and one register of glitches and checks

## Why

The owner wants a 100 % vanilla experience, BDS's glitches included, and competitive servers without them, and "not like
50 options that say allow_xyz_bug" ([decision 0114](../../../docs/decisions/0114-choose-rules-and-protection-not-single-switches.md),
[0111](../../../docs/decisions/0111-switch-exploits-off-by-default-never-allow-force-op.md)). Today block breaking has a
setting of its own ([0056](../../../docs/decisions/0056-guarded-block-breaking.md)), and every other check on clients is
fixed in the code, with no place that lists them.

## What Changes

- `[gameplay]` gets `rules`, `protection` (`vanilla`, `standard`, `competitive`), `exceptions` and `on_violation`.
- A register in the code has one entry per glitch and per anticheat check: name, what a player does, the lowest tier that
  closes it, what BDS was measured doing, and where that is recorded. `docs/guides/protection.md` is made from it.
- Guarded block breaking (two entries), the movement judgement, block reach, hit reach, item stack requests and the
  budget for relayed packets are entries. Nothing changes with the default settings.
- Duplications nobody has measured on BDS are entries without code. One that BDS turns out to have is built behind its entry.
- `block_breaking` still works as an old name of two exceptions, with a notice
  ([decision 0134](../../../docs/decisions/0134-keep-block-breaking-as-an-old-name.md)).

Out of scope: `rules = "java"`, building any glitch, checks tighter than BDS's, a tier per world (a server has one world).

## Capabilities

### New Capabilities

- `protection-register`: what the register guarantees, and what it never contains.

### Modified Capabilities

- `server-config`: the settings, their errors and the line at the start.
- `server-authority`: guarded breaking and reach follow the register.

## Impact

- `crates/unastar/src/protection/` (new), `config/`, `server/config.rs`, both `unastar.toml` files.
- Call sites: `server/game/{blocks,movement,inventory}`, `client_packets/limits.rs`, `entity/player_life/pvp.rs`,
  `entity/mob/combat/hit.rs`, `command/exec/chat.rs`. `player_life/authority.rs` and `unastar-rules` do not change (PR #131).
- Parity rows: `platform.server_config`, `player.block_breaking`, `player.block_placing` (all stay `partial`).
