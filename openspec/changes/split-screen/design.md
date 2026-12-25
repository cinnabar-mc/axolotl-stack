# Design: split screen

## Context

One connection is one session, one player entity and one send queue. A sub-client shares the connection, its encryption and its
compression, and has everything else of its own.

## Decisions

### A player per sub-client, not a session with several players

- Option A: sessions keep one player; a connection has a list of up to four sessions, by sub-client id.
- Option B: a session holds several players.

A is chosen. Everything above the transport maps a session to one entity (join, saving, permissions, plugins, protection); with B each
of them would have to learn about a second player. With A only the connection task changes: it picks the session of a packet by
the header's sender, and writes the target into the header of what a session sends.

### Budgets belong to the connection

The packets a tick and the bytes in the queue are counted for all sessions of a connection together. Counted for each, a client could log in
three more accounts and have four times the budget.

### The first player ends the connection

When sub-client 0 leaves, the connection closes and the others leave with it. That is an assumption to be compared with the recording.

## Risks

- A second login is a way around checks. The identity is verified by the same function as the first, not a copy, and the lease of an
  account holds across sub-clients.
- What BDS sends once a connection and what once a player (chunks, registries, resource packs) is unknown until it is recorded.
