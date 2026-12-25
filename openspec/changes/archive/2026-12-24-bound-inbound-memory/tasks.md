# Tasks

- [x] 1.1 Work out what one connection could hold, from the code, and the most memory a decoded packet takes per wire byte
- [x] 1.2 tokio-raknet: count buffered and unread bytes per session, limit them per session and in total
- [x] 1.3 jolyne: login-stage batch limit, auth JSON limit
- [x] 1.4 unastar: byte budget charged before decoding, released after the tick; reads stop without room; floods judged by the clock
- [x] 1.5 Tests: floods within the budget with other sessions routed each tick, a stalled tick keeps the connection, room given back when a session ends, the charge covers measured memory
- [x] 1.6 Decision 0078, solution note, READMEs
- [x] 1.7 `cargo clippy -p jolyne --all-targets -- -D warnings` and `-p unastar` (tests type-checked; the coordinator runs them)
- [x] 1.8 Review: login JSON, pack answers, relayed packets, RakNet's per-message overhead, the split-screen guest's login
