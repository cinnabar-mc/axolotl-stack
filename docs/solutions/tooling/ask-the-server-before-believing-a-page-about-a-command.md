---
title: Ask the dedicated server who may run a command; public pages give levels of other games, and an empty answer is an answer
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

- BDS 1.26.51 refuses it to every player, operators included. Its data can only go to a Code
  Builder connection, which a dedicated server does not have: `/wsserver` on the console connects to
  nothing, and a `CommandRequest` with the origin `automationplayer` is answered with
  `commands.generic.invalidOrigin`. Measure who may run a command before designing rights for it.
- A command that prints nothing may still need a context. `gettopsolidblock` and `agent` fail on
  the console and work through `execute as <player> at @s run ...` there: try both before calling a
  command dead.
- `bds-sweep-client` always says its origin is `player`. For another origin, player id or an internal
  request, spell the packet out with `bds-extractor`'s `!packet` action (`{me.raw}` is the sender's id).
  The origins `test` and `devconsole` end the connection, so ask them last.
- To ask what counts as solid, give every block a column of its own. In a shared one lava met water,
  left stone below, and half of the answers were about that stone.

## Where it lives

`tools/bds-sweep/hidden_commands.py`, `crates/unastar/src/command/exec/testdata/bds-hidden-commands.json`,
`crates/unastar/src/command/exec/hidden/tests.rs`.
