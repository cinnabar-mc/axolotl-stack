# Tasks

## 1. Before code

- [ ] 1.1 Add a `[[claim]]` for `SubClientLoginPacket` to `docs/parity/claims.toml` with `change = "split-screen"`
- [ ] 1.2 Record a second login on one connection to BDS 1.26.51: what it sends to whom, a wrong identity, the same account twice, a fifth player, each leaving first

## 2. Protocol

- [ ] 2.1 `jolyne`: verify the identity of a `SubClientLogin` with the function of the first login
- [ ] 2.2 `jolyne`: give the reader the header's sender and let the writer name a target

## 3. Server

- [ ] 3.1 Sessions by connection and sub-client id; packets routed by the sender, unknown senders dropped
- [ ] 3.2 Budgets and queue limits for the connection
- [ ] 3.3 Join, leave and refusal of a sub-client; the connection ends with its first player
- [ ] 3.4 Tests: two players on one connection move and build apart; a forged identity, the same account twice and a fifth login are refused without ending the session; three sub-clients get no larger budget

## 4. Finish

- [ ] 4.1 `docs/parity/protocol.toml`, then `cargo run -p parity -- generate` and `-- check`
- [ ] 4.2 `cargo fmt --all -- --check`, `cargo clippy -p jolyne -p unastar --all-targets -- -D warnings`, `cargo test -p jolyne`, `cargo test -p unastar`
- [ ] 4.3 `openspec validate --all --strict`
