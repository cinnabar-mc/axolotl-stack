# Proposal: the listeners BDS has

## Why

`server-portv6`, `enable-lan-visibility` and `transport=nethernet` of `server.properties` had no effect: the server
listened with RakNet on one address. More listeners must not be ways around the limits of the first
([decision 0154](../../../docs/decisions/0154-every-listener-is-a-door-to-one-server.md)).

## What Changes

- `[server]` gets `bind_address_v6`, `lan_visibility` and `transport`; the three keys of `server.properties` set them.
- All listeners share the player limit, the connection gate, the player list and the login.
- Online mode refuses a login whose key was not proven, whatever transport it came over.
- NetherNet's HTTP endpoint limits what one address may ask.

Out of scope: `server-ip`, `server-udp-ports`.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `server-config`: where the server listens, and what the listeners share.
- `nethernet`: limits for each address at the HTTP endpoint.
- `raknet`: a listener that takes IPv6 alone.

## Impact

- `crates/unastar/src/server/{listeners,runtime,connect}.rs`, `config/`, both `unastar.toml` files.
- `crates/jolyne/src/{listener,status}.rs`, `crates/tokio-nethernet/src/endpoint.rs`, `crates/tokio-raknet`.
- unastar now builds `tokio-nethernet`; no crate is new to the workspace.
