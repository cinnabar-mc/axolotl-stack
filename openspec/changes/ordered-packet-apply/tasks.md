# Tasks

Paths without a crate are in `crates/unastar/src/`.

## 1. Evidence and model (this PR)

- [x] 1.1 `order_probe`: three scripted players in one process, script-controlled order and batching within a tick (`crates/bds-sweep/src/bin/order_probe.rs`)
- [x] 1.2 Race matrix captures on BDS 1.26.51 with repeats; outcome distributions; stalls excluded (`tools/bds-sweep/pvp_race*.py`)
- [x] 1.3 Fixtures `server/game/testdata/pvp-race-*.jsonl` (one trial per variant, all trials' outcomes in the header)
- [x] 1.4 Model `server/game/packet_order.rs`: measured kinds listed one by one, held actions with their arrival tick, a limit on them, dropped on death; tests that replay the captures (`packet_order_tests.rs`)
- [x] 1.5 Benchmark `packet_order_bench.rs` (ignored test) and numbers in design.md
- [x] 1.6 End-to-end replays (`packet_order_replay.rs`, ignored until 5), compared with what most BDS trials agree on; pair races judged by who dies
- [x] 1.7 Quirk rows (`docs/quirks/bds.md`), decision 0045 (accepted), solution notes

## 2. What was built, 2026-12-25 (branch `feat/ordered-packets`)

The split into six pull requests is given up: `packet_apply.rs` hands each packet to its domain's
existing function when it is its turn, so no handler had to be rewritten first. The change lands
alone.

- [x] 2.1 Captures: hotbar switches, attacks without inputs, steps over the edge of the reach, for a player and a cow (first session, `docs/research/technical-bds-1.26.51.md`), cut into `pvp-race-switch-attack*`, `-silent`, `-step*`
- [x] 2.2 `PlayerPackets`, one queue a player; routing puts what a player does into it (`packet_order::timing`, `packet_apply::Step`)
- [x] 2.3 `apply_client_packets`: the only system that applies them; players latest joiner first; moves of players with nothing waiting share one run of the movement system
- [x] 2.4 Limits: 64 actions, 600 ticks, no item data; death, leaving and another dimension end what waits
- [x] 2.4a What was dropped is taken back at its client: blocks, slots, the selected slot (`packet_apply::Owed`)
- [x] 2.5 `InputStart` and the arrival tick are gone (decision 0155); every attack is heard; the reach to a mob is that to a player
- [x] 2.6 Health is sent latest joiner first
- [x] 2.7 The replays and the two tests in `player_life/tests/pvp.rs` are no longer ignored; replays of the new captures

- [x] 2.8 A use and a click are done with the slot their packet names, if its item is there (`switch-use`, `switch-place`); a placement remembers it until the plugins have seen it
- [x] 2.9 Commands run before everything the players did, also one sent after an input (`command-after-input`); `CommandOrder` is gone. Stack requests are carried out on arrival (`switch-stack`)

- [x] 2.10 What follows a break or a placement in its tick waits until that is done, with its slot (`blocks::WaitingBlockActions`)
- [x] 2.11 Viewers are told of a hand when the switch is carried out, four times a tick at most and then at its end

## 3. The rest

- [x] 3.1 Two sessions of every kind are the fixtures and are replayed (`packet_order_replay.rs`)
- [x] 3.2 BDS mines on once a break has begun, keeps the progress when the tool changes and breaks a block set there meanwhile (`switch-break`): built since the breaking capture of 2026-11-10 (`docs/quirks/bds.md`, Blocks / mining). It goes on by inputs, idle ones too, and not in ticks without one: measured again on 2026-12-25 with 10 ticks without inputs in the middle
- [ ] 3.3 Plugin events in the order things happen: `consolidate_domain_events` goes

## 4. Close the change

- [x] 4.1 `InboundQueues::drain_tick` keeps rotating: it decides who comes first among what is applied on arrival (two players' requests at one chest), where BDS's order across players is not measured and a fixed one would always favour the same player
- [ ] 4.2 `packet_order_bench` in release with 100 players; numbers into design.md
- [ ] 4.3 `player.combat` and `player.movement` rows; archive into `server-authority`; the command-order solution note stale

## 5. Validate

- [ ] 5.1 `cargo clippy -p unastar --all-targets -- -D warnings`
- [ ] 5.2 `cargo test -p unastar --lib --tests`, the loopback tests included: their clients send an input after each action now
- [ ] 5.3 `parity -- check`; `openspec validate --all --strict`; `bun tools/agents/check-links.ts`
- [ ] 5.4 `review-change`
