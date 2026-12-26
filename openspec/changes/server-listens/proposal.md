# Proposal: the listeners BDS has

## Why

`server-portv6`, `enable-lan-visibility` and `transport=nethernet` of `server.properties` had no effect: the server
listened with RakNet on one address. More listeners must not be ways around the limits of the first
([decision 0157](../../../docs/decisions/0157-every-listener-is-a-door-to-one-server.md)).

## What Changes

- `[server]` gets `bind_address_v6`, `lan_visibility` and `transport`; the three keys of `server.properties` set them.
- All listeners share the player limit, the connection gate, the player list and the login.
- Online mode refuses a login whose key was not proven, whatever transport it came over.
- NetherNet's two signalings limit what one address may ask, and a client is checked only where it offered from.
- RakNet's limits for each address count an IPv6 /64 as one.

- NetherNet is the default. Its players share UDP ports (`udp_ports`, `public_address`), which a server for its own
  machine opens too, for that machine alone. `server-ip`, `server-udp-ports` and `server-public-ip` set them.
- LAN discovery speaks as 1.26.70 does: signals are repeated until they are acknowledged.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `server-config`: where the server listens, and what the listeners share.
- `nethernet`: limits for each address, a guard for LAN discovery, where checks go.
- `raknet`: a listener that takes IPv6 alone, limits for each /64.

## Impact

- `crates/unastar/src/server/{listeners,runtime,connect}.rs`, `config/`, both `unastar.toml` files.
- `crates/jolyne/src/{listener,status}.rs`, `crates/tokio-nethernet/src/endpoint.rs`, `crates/tokio-raknet`.
- unastar now builds `tokio-nethernet`; no crate is new to the workspace.
