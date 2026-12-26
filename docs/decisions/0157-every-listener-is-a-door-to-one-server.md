---
status: proposed
date: 2026-12-25
decision-makers: [w7-match-1 lane]
supersedes:
---

# Every listener is a full door to one server, and NetherNet is the default

## Context and Problem Statement

BDS 1.26.51 takes players on an IPv4 and an IPv6 port, listens on the default ports 19132 and 19133 as well when its
own are others (`enable-lan-visibility`), and takes them over NetherNet instead with `transport=nethernet`, which is
what the file it ships says. The server had one RakNet listener. A second one must not be a way around what the
first one asks.

## Considered Options

- Listeners that share one state: player slots, connection gate, player list, login, limits
- A listener that only answers pings at the default ports
- A server for each address, joined behind the login

## Decision Outcome

Chosen option: "listeners that share one state". Everything that decides who comes in is behind the listeners and
exists once, so a new listener cannot leave a check out. RakNet's memory for received bytes is divided among them.
Rates for each address of a peer are counted by each listener.

A listener at a default port lets players in. The text of BDS says that the server "binds" there, and a client joins
at the port that answered it; whether BDS does is a question in
[the backlog](../research/verification-backlog.md#k2-where-bds-listens).

`server.transport` is `nethernet` unless `unastar.toml` or a `server.properties` says otherwise. It was `raknet` until
the server moved to 1.26.70: Minecraft and the Cinnabar client speak RakNet no more, and BDS 1.26.71 has no setting for it.
RakNet stays because our own tools use it.

Players share UDP ports, one by default, as on BDS: one port to let through is what an owner expects, and a port for each
player was the reason against NetherNet as a default.

These ports are on the machine's own addresses even if the HTTP port is on 127.0.0.1. Alternatives were the loopback
address, over which no Minecraft client connects (measured: Cinnabar's dialer gives up after 30 s), or a server
that does not start for itself alone until its owner opens it to all. So a local server opens a port, which it did not
before, and is no less closed for it: every datagram from an address that is not the machine's own is dropped before
anything parses it, and a session begins only with an offer at the HTTP port. The log says it at each start.

At the port for the local network an offer may come without a signed identity, and NetherNet carries no encryption of the
game's that could prove the key instead (BDS does not encrypt there either). A server for signed-in players therefore
takes nobody by that port and tells the client to join by address, where the offer is signed. Encrypting there for the
proof alone would be an exchange no Minecraft client knows.

Two ports of NetherNet take questions from anybody. At the HTTP port TCP proves the address; at the one for the local
network nothing does, so it hears neighbours alone. What a session sends before it is connected is bounded by us, not
by what the other side writes: it goes to the address the offer came from, at four ports at most, and to at most four
more addresses that proved the session's password, 60 checks to each from each of our addresses, and one for each
check that comes from there. A client that is reachable elsewhere is found by its own checks.

A connection takes a player's place once its login is proven, not when it connects: a stranger with one address could
otherwise keep a small server full by connecting and saying nothing. Until then it has one of the newcomers' places, of
which an address has a small share, and 5 s to send its first packet. When they are all taken, a newcomer gets the
oldest one of the address that holds the most, so a stranger with many addresses pushes out itself first. Without
`online_mode` every complete login is as good as another, and a stranger can still fill the server with invented players.

When the first listener ends, the server saves and stops: running on without a door helps nobody.

Online mode now refuses a login whose key nobody proved, whatever it came over. Before, jolyne let such a login in as
an unproven one, which only NetherNet can bring about.

### Consequences

- Good, because one test for each limit through a second door shows that the doors share it.
- Bad, because a firewall may ask about a server that is for its own machine alone; whatever is answered, that works.
- Bad, because the list of local games shows a server for signed-in players that cannot be joined from there.
- Bad, because a peer has its rate of pings at each listener: up to four times.
- Bad, because with RakNet a server at another port also takes 19132 on a machine where a second server wants it. That one says so
  in the log, or does not start if it is its own port.

### Confirmation

`crates/unastar/src/server/listeners/tests.rs` and `joins.rs`; `crates/tokio-nethernet/src/transport/shared.rs`, `crates/tokio-nethernet/src/peers.rs`, `discovery/on_link.rs`
and `listener.rs`.
