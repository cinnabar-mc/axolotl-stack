# Proposal: no client input raises permissions

## Why

[Decision 0111](../../../../docs/decisions/0111-switch-exploits-off-by-default-never-allow-force-op.md), point 2: nothing a
client sends may raise its rights, and there is no switch for it. The audit of every way in
([privilege-audit.md](../../../../docs/research/privilege-audit.md)) found rights that hung on a name, that outlived the player
who had them, and that a packet gave although the command for it is the console's.

Prior work: decisions 0058 and 0111, the requirement "Command permission is decided by the server", quirks "Commands /
permission" and "Commands / console". No `docs/solutions` note covers permissions.

## What Changes

- Operator rights belong to an XUID the login proved. `server.operators` refuses names.
- Without a proven XUID they end when the player leaves, and `/op` refuses a name two players have, in a selector too.
- A level reaches every session of the account; `/permission reload` applies what was taken out of the file.
- `RequestPermissions` never gives an operator ability.
- Queued commands and scheduled functions run with the rights that are left. A kicked player, by `/kick` or a plugin, has
  none, and its packets are not read any more.
- `permissions.json` is replaced whole, and the answer says when it could not be written.

Out of scope: what offline servers cannot know (who a player is), admission by the allowlist, two sessions of one account at
once.

## Impact

- `crates/unastar` (`command`, `server/game`, `config`), its end-to-end tests and `load_bench`.
- A config that lists operators by name no longer starts.

### Parity rows

- `commands`: `op`, `permission`, `schedule` (tests, `provisional`); no status changes.
- `protocol`: `RequestPermissionsPacket` stays `partial`; `CommandRequestPacket` stays `done`.
- `systems`: `player.abilities_permissions`, `platform.server_config` stay `partial`.
