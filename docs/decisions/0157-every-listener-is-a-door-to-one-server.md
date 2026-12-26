---
status: proposed
date: 2026-12-25
decision-makers: [w7-match-1 lane]
supersedes:
---

# Every listener is a full door to one server, and RakNet stays the default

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

`server.transport` is `raknet` unless `unastar.toml` or a `server.properties` says otherwise. With NetherNet every
player needs a UDP port of their own through the firewall, and no real client has joined this server over it yet.

Two ports of NetherNet take questions from anybody. At the HTTP port TCP proves the address; at the one for the local
network nothing does, so it hears neighbours alone. What a session sends before it is connected is bounded by us, not
by what the other side writes: it goes to the address the offer came from, at four ports at most, and to at most four
more addresses that proved the session's password, 60 checks to each from each of our addresses, and one for each
check that comes from there. A client that is reachable elsewhere is found by its own checks.

When the first listener ends, the server saves and stops: running on without a door helps nobody.

Online mode now refuses a login whose key nobody proved, whatever it came over. Before, jolyne let such a login in as
an unproven one, which only NetherNet can bring about.

### Consequences

- Good, because one test for each limit through a second door shows that the doors share it.
- Bad, because a peer has its rate of pings at each listener: up to four times.
- Bad, because a server at another port also takes 19132 on a machine where a second server wants it. That one says so
  in the log, or does not start if it is its own port.

### Confirmation

`crates/unastar/src/server/listeners/tests.rs` and `joins.rs`; `crates/tokio-nethernet/src/peers.rs`, `discovery/on_link.rs`
and `listener.rs`.
