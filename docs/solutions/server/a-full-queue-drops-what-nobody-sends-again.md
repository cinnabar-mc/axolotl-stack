---
title: A sender that ignores a full queue needs someone who remembers what was lost
area: server
tags: [outbound queue, backpressure, UpdateBlock, SetActorData, RemoveActor, SharedPacket, broadcast]
date: 2026-12-28
origin: OpenSpec change share-broadcast-packets
status: current
---

## Context

`PlayerSession::send` never blocks: a full outbound queue drops the packet and returns `false`. Most
senders ignore that. For a sound it is right. For a change that is told once it leaves the client wrong
until something else touches the same thing.

## What we learned

- **A healthy client can overflow a queue counted in packets.** One tick among hundreds of players and
  mobs queues thousands of small updates before a network task runs. Size the queue for a tick, and let
  only what can wait (terrain, catching up) stop earlier: `DEFERRABLE_PACKETS`.
- **Remember the place, not the packet.** A lost block update sent again later may be older than one that
  got through. The session keeps positions, and `send_owed_blocks` reads the block when there is room.
- **Catching up belongs to whoever has the state.** Mobs keep the viewers that are `behind` and send them
  everything once. Items, falling blocks and orbs moved their shared "last sent" state on although one
  viewer got nothing, so an item that came to rest stayed in the air for it.
- **Before adding a packet that is sent only on change**, decide which of these keeps it. Actor data and
  equipment of players still have none.
