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

- **Count the queue in ticks, not packets.** 500 players in sight of each other are 512 packets a tick for
  each of them, so 1,024 packets were two ticks. `crowd_bench` empties the queues every tick and dropped
  nothing at that size: it takes a stall. Let what can wait (terrain, catching up) stop earlier, so it
  leaves room for the rest: `DEFERRABLE_PACKETS`.
- **Remember the place, not the packet.** A lost block update sent again later may be older than one that
  got through. The session keeps positions, and `send_owed_blocks` reads the block when there is room.
- **Catching up is a sender too.** The first version of the retry read the stored block actor, which holds
  what is in a chest, and checked for room once before thousands of packets. Take the packet from the
  sender of that kind (`block_actors::shown`), and reserve room for each one (`PlayerSession::reserve`).
  Then look for the other places that catch up: the changes under a blob had the same fault.
- **Catching up belongs to whoever has the state.** Mobs keep the viewers that are `behind` and send them
  everything once. Items, falling blocks and orbs moved their shared "last sent" state on although one
  viewer got nothing, so an item that came to rest stayed in the air for it.
- **Before adding a packet that is sent only on change**, decide which of these keeps it. Actor data and
  equipment of players still have none.
