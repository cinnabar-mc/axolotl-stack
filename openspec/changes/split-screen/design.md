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
the number in the header, and writes it into the header of what a session sends.

### Where the number stands

In bits 12 and 13 of what a client sends (`to_subclient` in `jolyne`), in bits 10 and 11 of what the server sends (`from_subclient`). Our first
recording put it into the other two: BDS 1.26.51 ignored that login and everything after it, without an answer, and the first player went on. The bits
above are from the notes of a public server that probed BDS at the same protocol
([JSPrismarine #4208](https://github.com/JSPrismarine/JSPrismarine/pull/4208)), and our second recording confirms them: the login is
answered with `PlayStatus` and then the whole join of a player at once, 0.3 seconds later, without a handshake and without resource packs. **Everything a
player gets is sent again**: registries, recipes (1 MB), commands (0.4 MB), its own player list and its own chunks. So a sub-client costs what a player
costs, and nothing is shared.

### A second login is unproven unless it names the proven key

[Decision 0159](../../../docs/decisions/0159-keep-unproven-split-screen-players-off-by-default-and-without-rights.md) has the rules and the reasons.
`jolyne` compares the key of the second token with the one the completed first handshake (or the transport) proved, which the connection keeps, not with
the first token: equal, in online mode, with a valid token and client data signed by that key, gives `Trust::Authenticated`, all else stays
`Trust::AwaitingKeyProof`, whose accessors give no account. So code that asks for an XUID to grant something gets none; `claimed_xuid` serves
only to refuse. The order of the checks: tokens, then proof, then `split_screen`, then the account's level, then the lease. A session keeps the
trust it joined with, and what gives a level (`/op`, `/permission`, the console, plugins) asks for it at one place.

### A proven login ends an unproven session

[0113](../../../docs/decisions/0113-lease-an-account-to-one-session.md) refuses the newer login. Here the lease also knows whether its holder is
proven. A proven newcomer asks the game loop to end an unproven holder and waits for the lease, a few seconds at most; the holder leaves as anybody
does, so its record is written before the newcomer reads it. When the time is over the newcomer is refused as today.

### With ordered packets (#307)

`route_packets` takes `(session, packet)` pairs in the order they came, and each session's player has its own queue. A sub-client is a session with
an id of its own, so the connection task only has to choose the session by the number in the header, before that call; the queue, the held actions
and the pace of inputs are then each player's own. Two things count per connection instead: the packets routed a tick, and the bytes waiting.
The order in which BDS lets the players of one connection act is not known; ours is the order they joined in, reversed, as #307 does for all.

### Budgets belong to the connection

The packets a tick and the bytes in the queue are counted for all sessions of a connection together. Counted for each, a client could log in
three more accounts and have four times the budget.

### Who ends what

Recorded (`protocol/split-screen`, each once unless noted). A refusal is a `Disconnect` with a reason and no text, addressed to the number of the login:

| What | BDS 1.26.51 |
|---|---|
| The client data are signed by another key | reason 46 (not authenticated) to that number; a good login under it works afterwards |
| The server is full | 25 (server full) to that number |
| The account plays already: the first player, another sub-client, or somebody on a connection of their own | 44 (id conflict) to the newcomer (three of three); nobody is thrown out |
| A login under a number in use | 44 to that number; the player who has it stays in the world and is sent everything as before |
| A login with the number 0 during play | 44, and the whole connection ends |
| A sub-client says that it leaves | that player alone leaves |
| The first player says that it leaves | that player alone leaves; **the others play on over the connection** |
| The first player is kicked | the whole connection ends (55) |
| A sub-client is kicked | 55 to that number, but the player stays in the world, listed and sent packets, for at least 4.5 seconds, until its client leaves |
| A command under a number without a player | the whole connection ends (50, invalid command request; four of four) |
| Chat, a swing or a leaving under such a number | nothing, no answer |

We do the same but for one: a kicked sub-client leaves the world at once, as a kick that waits for the client's consent is none. When `split_screen` is off the refusal has the protocol's own reason
for it, `SubClientLoginDisabled` (116).

So a connection lives as long as any of its players, and no player is special but in one thing: kicking the first ends all.

## Risks

- A second login is a way around checks. The identity is verified by the same function as the first, not a copy, and the lease of an
  account holds across sub-clients.
- What BDS sends once a connection and what once a player (chunks, registries, resource packs) is unknown until it is recorded.
