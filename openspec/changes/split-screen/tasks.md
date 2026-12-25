# Tasks

## 1. Before code

- [x] 1.1 Add a `[[claim]]` for `SubClientLoginPacket` to `docs/parity/claims.toml` with `change = "split-screen"`
- [x] 1.2 Record a second login on one connection to BDS 1.26.51: what it sends to whom, a wrong identity, the same account twice, a fifth player, each leaving first (`tools/bds-sweep/protocol_probe.py split-screen`, eleven sessions, `protocol/split-screen`)

- [ ] 1.3 A split-screen login of a real console, recorded through a proxy: do its players name one key? (needs the owner's hardware: on the list of the play session)

## 2. Protocol

- [ ] 2.1 `jolyne`: verify the identity of a `SubClientLogin` with the function of the first login
- [ ] 2.2 `jolyne`: a second login is `Authenticated` when it names the proven key of the first, over RakNet and NetherNet, else `AwaitingKeyProof`. Tests: the key taken from the completed handshake, one that was only named, encryption off, an expired token, a wrong audience, client data of another key, offline mode
- [ ] 2.3 `jolyne`: give the reader the header's sub-client id and let the writer name one

## 3. Server

- [ ] 3.1 Sessions by connection and sub-client id; packets routed by it, those of an unknown one dropped, a command of one ends the connection
- [ ] 3.2 Budgets and queue limits for the connection
- [ ] 3.3 Join, leave and refusal of a sub-client; the connection ends with its last player, or when the first is kicked
- [ ] 3.4 `split_screen` in `[server]` (off in online mode, on in offline mode) with its reason in `unastar.toml`, and in plain words that a recorded login opens the inventory of a player who is away; refusals as BDS words them where recorded
- [ ] 3.5 An unproven player: no level can be given to it, refused while its account has one, never displaces, is displaced by a proven login
- [ ] 3.6 Tests of 3.4 and 3.5: another player's login sent again with the setting on and off, an operator's, one whose owner is online, one whose owner comes; items counted
- [ ] 3.7 Tests: two players on one connection move and build apart; a forged identity, the same account twice and a fifth login are refused without ending the session; three sub-clients get no larger budget

## 4. Finish

- [ ] 4.1 `docs/parity/protocol.toml`, then `cargo run -p parity -- generate` and `-- check`
- [ ] 4.2 `cargo fmt --all -- --check`, `cargo clippy -p jolyne -p unastar --all-targets -- -D warnings`, `cargo test -p jolyne`, `cargo test -p unastar`
- [ ] 4.3 `openspec validate --all --strict`
