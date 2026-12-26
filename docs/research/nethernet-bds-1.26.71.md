# Joining BDS 1.26.71 over NetherNet

Measured on 2026-12-26 on plain BDS 1.26.71.1 (Windows, `online-mode=false`, `enable-lan-visibility=false`,
`server-ip=127.0.0.1`), black-box: what it answered to clients of ours, its console, and the ports its process held.
Where 1.26.51 is named, that is 1.26.51.1 with `transport=nethernet` asked the same way on the same day.

## The protocol number

`bds-extractor --transport nethernet --ask-protocols 2192,2193,2258,2259,2260,2300`: `RequestNetworkSettings` with each number,
the first answer as it came.

| Asked | Answer |
|---|---|
| 2259 | `NetworkSettings`, 11 bytes after the packet id (1.26.51: 10); compression threshold 1, zlib |
| 2192, 2193, 2258 | `PlayStatus` 1 (the client is outdated) and `Disconnect` in one batch, then the connection closes |
| 2260, 2300 | `PlayStatus` 2 (the server is outdated) and `Disconnect` in one batch, then the connection closes |

So 1.26.71 speaks 2259 and nothing else, the number of 1.26.70.

## Signaling

- TCP at `server-port`, HTTP. `POST /v1/join/<network id>` with the offer; the answer is in the response.
- `GET /v1/join` is 200 `application/json` with an **empty body** while `enable-lan-visibility=false` (1.26.51 too). Other paths: 404.
- What the offer has to carry (`online-mode=false`):

| `a=identity` of the offer | Answer |
|---|---|
| none | error 37 (identity not allowed) |
| self-signed token, `cpk` as a JWK (the form servers use), domain `self` | error 37 |
| the same, domain `https://authorization.franchise.minecraft-services.net/` | error 37 |
| self-signed ES384 token, `cpk` and `x5u` as base64 DER, that domain | accepted |

  Not asked: the DER form with another domain.
- With `enable-lan-visibility=false` nobody answers discovery at UDP 7551, although the port is open.
- With `enable-lan-visibility=true` (on for 37 seconds, `online-mode=true`): discovery finds the server, and `GET /v1/join` answers
  `{"name","protocol":2259,"version":"1.26.71","level","players","maxPlayers","gameType"}`. An offer over discovery without an identity got
  neither a connection nor an error in 15 seconds, twice. Whether the server keeps silent or the offer of our client is at fault is not
  known: there was no run with `online-mode=false` beside it.

## Whose login it is

1.26.71 compares the key of the login with the key of the offer's identity (both self-signed, `online-mode=false`):

| Login signed with | Answer to `Login` |
|---|---|
| the key of the offer | `ServerToClientHandshake`, then the player is in |
| another key | the connection closes, without a packet |

With `online-mode=true` a self-signed login closes the connection in the same way, after an offer that was accepted.

## No game encryption over NetherNet

The server sends `ServerToClientHandshake` as over RakNet, but neither side encrypts after it: DTLS already does.

| `ClientToServerHandshake` sent | 1.26.51 | 1.26.71 |
|---|---|---|
| plain | `PlayStatus` 0, `ResourcePacksInfo` | `PlayStatus` 0, `ResourcePacksInfo` |
| encrypted, as over RakNet | silence | silence, then it closes the connection |

## The ports it opens

| Port | Where |
|---|---|
| TCP `server-port` | `server-ip` (127.0.0.1 here) |
| UDP `server-udp-ports`, by default `server-port` | once the first offer comes: each address of the machine, not 127.0.0.1; `server-ip` does not matter |
| UDP 7551 | all interfaces, IPv4 and IPv6, also with `enable-lan-visibility=false` |

A client that gathers only loopback addresses therefore never connects, although the signaling answers it. No property was found
that keeps the UDP ports on loopback.

## server.properties against 1.26.51

Gone: `transport`, `server-portv6`. New: `persistent-ticking-area-max-count` (10), `persistent-ticking-area-max-chunks` (100),
`transient-ticking-area-max-chunks` (300), `server-performance-warning-threshold-ms` (125),
`server-performance-warning-cooldown-minutes` (2), `server-authoritative-entity-attack-range-validation` and
`-request-validation` (`disabled`), `server-authoritative-entity-attack-range-tolerance` (0.5), `server-public-ip` (commented out). `server-ip` and
`server-udp-ports` are described anew. The file ships with `allow-list=true` and `online-mode=true`, as that of 1.26.51 does.
