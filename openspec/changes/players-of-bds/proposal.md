# Proposal: the players of a world BDS made

## Why

Whoever moves a world from BDS to this server comes in with nothing: we read none of BDS's player records. Inventory, armour,
ender chest, place, spawn point, experience, health, effects, recipes and game mode stay behind in the world file, and tamed
animals do not know their owner.

Found before writing: BDS looks a player up by `player_<SelfSignedId>`, whose `ServerId` names the record
([solution note](../../../docs/solutions/tooling/measure-bds-level-data-by-saving-and-decoding.md); all eight records looked at).
That id is chosen by the client. Operator rights belong to proven accounts only
([0112](../../../docs/decisions/0112-give-operator-rights-to-proven-accounts-only.md)). The record of a player has 109
fields; ours keeps its players in a database of its own, apart from the world.

## What Changes

1. **Read.** A player who joins without a record of ours and has one of BDS takes it over, once. BDS's record is then set aside
   in the world, byte for byte, so that BDS does not give the same items out again.
2. **Write**, only when 1 has shown that every field is understood: our record goes back in BDS's form, with the fields we do
   not know as they were read.

Who may take over what: with `online_mode` only an account the login proved, by an id in the record that a client cannot choose.
Without it, by the self-signed id, as BDS does. Never by name. Never operator rights, permission level or abilities.

Out of scope: worlds from before 1.16.100, the player of a single-player world (`~local_player`), `permissions.json` of BDS.

## Capabilities

### Modified Capabilities

- `world-storage`: player records of BDS are taken over once and never lost.

## Impact

- `crates/unastar`: `storage/` (a reader for the world's player records), `server/connect.rs`, `PlayerData`.
- **Open, and it blocks servers with `online_mode`:** no record of a signed-in player was seen. Published descriptions name an
  `MsaId`. The owner joins a fresh BDS world once, and only the kinds of its keys are read.

### Parity rows

- `systems`: `world.persistence`, no change of status before part 2.
