---
title: Ask the dedicated server who may run a command, and vary every field of the request before calling it refused
area: tooling
tags: [bds, commands, permissions, hidden, command-origin, bds-sweep, bds-extractor]
date: 2026-12-26
origin: hidden commands lane (branch feat/hidden-commands)
status: current
---

## Context

A wiki page says `codebuilder_actorinfo` gives anybody a player's inventory as JSON, and a public
table of permission levels lists it as `any`. The plan was built on that: open in the `vanilla` tier,
closed in the others.

## What we learned

- BDS refuses it to every player who types it, operators included. With the origin
  `automationplayer` it gives it to everybody: the page was right, for that origin.
- **We first measured the opposite, with an empty request id.** BDS then answers every command of
  that origin with `commands.generic.invalidOrigin`, which reads like a rule about the origin and is
  one about the id. One refusal repeated for every command is about the request, not the
  commands: vary each of its fields before writing down who may do what.
- A command that prints nothing may still need a context. `gettopsolidblock` and `agent` fail on
  the console and work through `execute as <player> at @s run ...` there: try both before calling a
  command dead.
- `bds-sweep-client` always says its origin is `player`. For another origin, player id or an internal
  request, spell the packet out with `bds-extractor`'s `!packet` action (`{me.raw}` is the sender's id).
  The origins `test` and `devconsole` end the connection, and so do most other names and any version but
  `latest`: give each a client of its own.
- `CommandOutput` has one more field per message since 1.26.70, an optional raw text. A reader made
  for 1.26.51 fails on it.
- To ask what counts as solid, give every block a column of its own. In a shared one lava met water,
  left stone below, and half of the answers were about that stone.

## Where it lives

`tools/bds-sweep/hidden_commands.py`, `crates/unastar/src/command/exec/testdata/bds-hidden-commands.json`,
`crates/unastar/src/command/exec/hidden/tests.rs`.
