## Why

A peer can move its DTLS traffic to another working ICE pair. The listener keeps answering on the first pair until that pair times out.

## What Changes

- Follow fresh authenticated application data across checked paths and expire silent sessions.
- Keep shared routes isolated, publish monitor snapshots and avoid redundant per-connection work.

## Capabilities

### New Capabilities

### Modified Capabilities

- `nethernet` adds path migration and nonblocking observations to the existing address and session bounds.

## Impact

Only `tokio-nethernet` owns these transport decisions. The listener and memory decisions (0157, 0078) leave path selection open. No related solution or quirk specifies migration. Wire framing, gameplay and signaling stay unchanged.
