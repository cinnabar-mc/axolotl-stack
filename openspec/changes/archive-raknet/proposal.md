# Retire the RakNet transport

## Why

Decision 0157 kept RakNet for tools. Those tools can now use the same NetherNet endpoint as Unastar. The old ACK quirk and terrain pacing notes describe the retired transport.

## What Changes

Archive the transport and its spec. Move live clients, examples and benchmarks to NetherNet. Keep recorded data and the codecs that read it.

## Impact

Unastar, Jolyne, Valentine, bench-compare, client-diff, bds-extractor and bds-sweep stop building tokio-raknet. Live runs against RakNet-only servers are out of scope.

### Parity rows

Keep systems platform.server_config partial, platform.transports done and commands setmaxplayers done with endpoint tests.
