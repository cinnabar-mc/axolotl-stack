# Tasks

One pull request per section; the headings carry the PR numbers of [design.md](design.md#migration-plan).
3a, 3b and 3c can run in parallel. 5 needs 2 and 4. Paths without a crate are in
`crates/unastar/src/`. Every PR also runs section 7.

## 1. Evidence and model (this PR)

- [x] 1.1 `order_probe`: three scripted players in one process, script-controlled order and batching within a tick (`crates/bds-sweep/src/bin/order_probe.rs`)
- [x] 1.2 Race matrix captures on BDS 1.26.51 with repeats; outcome distributions; stalls excluded (`tools/bds-sweep/pvp_race*.py`)
- [x] 1.3 Fixtures `server/game/testdata/pvp-race-*.jsonl` (one trial per variant, all trials' outcomes in the header)
- [x] 1.4 Model `server/game/packet_order.rs`: measured kinds listed one by one, held actions with their arrival tick, a limit on them, dropped on death; tests that replay the captures (`packet_order_tests.rs`)
- [x] 1.5 Benchmark `packet_order_bench.rs` (ignored test) and numbers in design.md
- [x] 1.6 End-to-end replays (`packet_order_replay.rs`, ignored until 5), compared with what most BDS trials agree on; pair races judged by who dies
- [x] 1.7 Quirk rows (`docs/quirks/bds.md`), decision 0045 (accepted), solution notes

## 2. Capture the unmeasured kinds against a held attack (needs BDS)

Files: `tools/bds-sweep/pvp_race_scripts.py`, `pvp_race_summary.py`, `pvp_race_fixture.py`, `crates/bds-sweep/src/bin/order_probe.rs`, `server/game/testdata/pvp-race-*.jsonl`, `server/game/packet_order.rs`, `server/game/packet_order_tests.rs`, `docs/quirks/bds.md`.

- [ ] 2.1 Hotbar switch (`MobEquipment`), item stack request, container close, item release, use on a block, block actions inside `PlayerAuthInput`, interacting with an actor and respawn: each before and after a held attack and its input, separate and batched, 10 trials per variant
- [ ] 2.2 A command sent right after an input of the same tick (`/setblock` after the input that starts breaking the block): the order `a_command_sent_after_an_input_waits_for_it` asserts without evidence
- [ ] 2.3 List each measured kind in `timing` and test it against its fixture; a quirk row for each odd result

## 3a. Movement handler for one input (no behaviour change)

Files: `server/game/movement.rs`, `entity/player_life/motion.rs`, `server/game/elytra.rs`.

- [ ] 3a.1 `apply_auth_input` and `apply_player_action` for one packet; `apply_movement` drains its queue through them and still records `InputStart`
- [ ] 3a.2 `settle_moves`: settle one player's moves through a function that can run after every input; the system still calls it once after the tick's inputs
- [ ] 3a.3 `tick_gliding`: the usable-elytra check as a function for one player; the wear stays once a tick

## 3b. Block, inventory, item-use and throw handlers (no behaviour change)

Files: `server/game/blocks.rs`, `server/game/inventory/mod.rs`, `server/game/item_use/mod.rs`, `entity/projectile/launch.rs`.

- [ ] 3b.1 `apply_block_actions_of_input` and `apply_block_click`; the wait for a break's commit stays
- [ ] 3b.2 One handler per `InventoryAction`
- [ ] 3b.3 One handler per `UseRequest`, then the throws it queued

## 3c. Mob-action, chat and command, respawn and routing-time handlers (no behaviour change)

Files: `entity/mob/interaction/actions.rs`, `server/game/commands.rs`, `entity/player_life/respawn.rs`, `server/game/packets.rs`, `server/broadcast.rs`, `server/game/client_packets.rs`, `server/game/books.rs`, `server/game/signs.rs`.

- [ ] 3c.1 One handler per use-on-actor transaction, player hits (0046) included; `play_hit_sounds` stays once a tick, before the tick's first packet
- [ ] 3c.2 One handler for a chat line and one for a command request; console lines and `/schedule` stay in a system
- [ ] 3c.3 One handler per respawn request
- [ ] 3c.4 What `route_owned_packet` applies while routing (swings, emotes, emote lists, books, signs, blob status, closed screens) in one handler, still called while routing
- [ ] 3c.5 The malformed-input gate (`MalformedInput`, `refuse_malformed_input`) as a function that takes the input, still called while routing

## 4. Client packet log and one dispatcher in today's order (no behaviour change; needs 3a, 3b, 3c)

Files: `server/game/packet_apply.rs` (new), `server/game/packets.rs`, `server/game/packet_queues.rs`, `server/game/packet_domains.rs`, `server/game/mod.rs`, `server/game/packet_order_bench.rs`, the tests that push into the queues directly.

- [ ] 4.1 `ClientPacketLog` resource; `route_packet` only appends, and the malformed-input gate and the routing-time handlers move to the dispatcher
- [ ] 4.2 `apply_client_packets` (exclusive, `PacketApplySet`) calls every handler in today's order; where the schedule leaves two systems unordered it picks one order and says so
- [ ] 4.3 Replace the domain systems and their edges in the schedule; `announce_players` stays before the dispatcher, `apply_chunk_requests` after it, `consolidate_domain_events` last
- [ ] 4.4 Remove the packet queues; move the tests that push into them to `route_packet` or the handlers
- [ ] 4.5 Rerun `packet_order_bench` on the dispatcher and update design.md; `command_order_tests.rs` stays green

## 5. Switch to the network pass and the player pass (needs 2 and 4)

Files: `server/game/packet_apply.rs`, `server/game/packet_order.rs`, `server/game/movement.rs`, `entity/player_life/motion.rs`, `entity/player_life/pvp.rs`, `entity/player_life/respawn.rs`, `entity/mob/interaction/actions.rs`, `server/game/commands.rs`, `server/game/packets.rs`, `server/game/packet_queues.rs`, `server/game/mod.rs`, `server/game/packet_order_replay.rs`, `server/game/command_order_tests.rs`, `entity/player_life/tests/pvp.rs`, `docs/quirks/bds.md`, `docs/parity/systems.toml`, `docs/parity/PARITY.md`.

- [ ] 5.1 Network pass over the log with a `PlayerQueue` component per player, then the player pass in `PlayerOrder`; each input is settled before the next
- [ ] 5.2 Held actions: at most `MAX_HELD_ACTIONS`, the newest dropped with a debug log; `drop_held` when the player dies; gone with the entity when it leaves
- [ ] 5.3 A held attack calls `resolve_held_attack` with `Swing::now` from before its input and `Held::arrived`; remove `InputStart` and `Swing::for_attack`
- [ ] 5.4 Remove `CommandOrder`, `run_early_commands`, `applied_before_commands` and `consolidate_domain_events`
- [ ] 5.5 Un-ignore the replays in `packet_order_replay.rs` and the two ignored tests in `entity/player_life/tests/pvp.rs`. `an_attack_after_the_input_that_ends_the_sprint_is_a_plain_hit` sends no input after its attack, so the attack would stay held: give the test one more input and tick
- [ ] 5.6 `command_order_tests.rs`: the BDS replay stays green; `a_command_sent_after_an_input_waits_for_it` follows the capture from 2.2 (the network pass applies the command first, the opposite of what it asserts today)
- [ ] 5.7 Send players' health in `PlayerOrder` too: BDS sent the later joiner's first in 39 of 40 mutual trials, while `sync_player_attributes` follows the ECS query order. The four mutual and two kill replays compare that order. File: `entity/player_life/` where `sync_player_attributes` lives
- [ ] 5.8 Quirk rows from "Planned" to "Copied"; `docs/parity/systems.toml` (`player.combat`, `player.movement` tests, with their owners), then `cargo run -p parity -- generate` and `-- check`

## 6. Replace the session rotation and close the change (needs 5)

Files: `crates/unastar/src/network/inbound.rs`, `openspec/specs/server-authority/spec.md`, `openspec/changes/ordered-packet-apply/`, `docs/decisions/0036-run-a-command-before-its-players-later-inputs.md`, `docs/decisions/README.md`, `docs/solutions/server/`.

- [ ] 6.1 `InboundQueues::drain_tick` visits sessions latest joiner first; replace the test `the_first_session_of_a_tick_rotates`
- [ ] 6.2 Archive into `server-authority`; update the Evidence lines
- [ ] 6.3 Mark 0036 superseded by 0045; mark the command-order solution note stale

## 7. Validate (every PR)

- [ ] 7.1 `cargo fmt --all -- --check`
- [ ] 7.2 `cargo clippy -p unastar --all-targets -- -D warnings` (and `-p bds-sweep` in 2)
- [ ] 7.3 `cargo test -p unastar --lib --tests`
- [ ] 7.4 In 4 and 5: `cargo test -p unastar --release --lib packet_order_bench -- --ignored --nocapture`; the packet stage stays within the design's numbers
- [ ] 7.5 `cargo run -p parity -- check`; `openspec validate --all --strict`; `bun tools/agents/check-links.ts`
- [ ] 7.6 `review-change`
