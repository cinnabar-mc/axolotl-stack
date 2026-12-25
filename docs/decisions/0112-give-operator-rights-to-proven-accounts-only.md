---
status: proposed
date: 2026-12-24
decision-makers: [project owner]
---

# Give operator rights to proven accounts only, and only from the console

## Context and Problem Statement

[0111](0111-switch-exploits-off-by-default-never-allow-force-op.md) says that nothing may raise a player's permissions,
without a switch for it. Whom do rights belong to, then? Our config listed operators by display name or XUID, and the
console's `/op` was kept by name for players without an XUID. A name is a claim: without `online_mode` every client
chooses its own, and with it a gamertag can change hands. And who may give rights? BDS refuses `/op` typed by an operator
(measured), but a client also has a packet for the player list of the pause screen, `RequestPermissions`, and what BDS does
with an operator's is not measured.

## Considered Options

For whom rights belong to:

- Names and XUIDs, with a warning about offline servers
- Names, bound to the first XUID that joins under each
- XUIDs only

For who makes an operator:

- The console, and any operator from the pause screen
- The console only

## Decision Outcome

Chosen options: XUIDs only, and the console only.

1. **An operator is an XUID the login proved.** `server.operators` takes XUIDs and refuses to start with anything else;
   `permissions.json` stores XUIDs already. `/op <name>` on the console is the easy way: it takes the XUID of the player online.
2. **Without a proven XUID, rights last until the player leaves.** The console can still op somebody on an offline server;
   whoever joins next under that name gets nothing. If two players online share the name, no way of naming them makes an
   operator, neither `/op Steve` nor `/op @a[name=Steve]`. `@a` and other selectors without a name mean whoever they find.
3. **No packet makes an operator** or gives an operator ability. An operator's pause screen still moves players between
   visitor, member and custom.
4. **Rights are looked at when they are used.** A queued command and a scheduled function run with what their player may do at
   that moment, and never as the console unless the console gave them. A kicked player may do nothing, connected or not.

Binding names on first use was close: it is easier to configure, but it gives the rights to whoever comes first, needs a
file of its own, and leaves names in the one place where they do harm.

### Consequences

- Good, because "who is an operator" has one answer, which no client can influence.
- Bad, because a config that lists names no longer starts; the message says what to type instead.
- Bad, because an operator cannot make another one from the pause screen, which BDS may allow. If the owner wants that back
  once BDS is measured, it is the condition in `permissions_requested`.
- Bad, because tests and benchmarks on offline servers have to op their bots on the console (`UnastarServer::set_console`).

### Confirmation

`openspec/specs/server-authority/spec.md` ("No client input raises permissions", "Late commands run with the rights that are
left"); the tests in `crates/unastar/src/server/game/privilege_tests.rs`, one per way in, listed in
[privilege-audit.md](../research/privilege-audit.md).
