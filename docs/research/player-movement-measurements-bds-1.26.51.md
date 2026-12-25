# Player movement on BDS 1.26.51: what unastar's simulation still guessed

Measured on 2026-12-24 with the movement harness ([`tools/movement-diff`](../../tools/movement-diff/README.md),
"The measurement corpus"): BDS's own copy of a client that reports a position 3 blocks off, read after every
input. Scenarios: `tools/movement-diff/corpus-measure.json`. Traces:
`crates/bds-sweep/testdata/bds-1.26.51-movement-measure.json`. Every scenario was played in two BDS sessions
and is the same in both, bit for bit (`crates/bds-sweep/tests/movement_measure.rs`).

"Ours" is `unastar_rules::movement` on `fix/movement-round-8` (`5b05d679`). Nothing here is implemented yet.

## Which input moves the player, and when it sprints

An input carries three move vectors (`move_vector`, `analog_move_vector`, `raw_move_vector`) and the direction
keys as input flags. In mouse input mode:

- **BDS moves the player by `analog_move_vector` when it is not zero**, all of it: with the analog vector to the
  left and everything else ahead, the player walks left (`vector_analog_sideways`), and a left key beside it
  changes nothing (`key_left_with_analog`).
- **When it is zero, the direction keys move the player**, at full length whatever the move vector says: every
  vector zero and the up key sprints ahead at 0.2806 a tick (`key_up_no_vector`); up and left go diagonally; up
  and down cancel out though the move vector points ahead (`key_up_down_no_analog`); a move vector of 0.1 ahead
  walks as fast as 1 (`share_start_*_move_no_analog_*`).
- **`move_vector` and `raw_move_vector` changed nothing in any run** (`share_*_move_1`, `share_*_raw_1`,
  `vector_only_raw`: no movement at all).

The sprint, by the vector BDS uses (scaled to length 1 first if it is longer):

| Question | BDS | Scenarios |
|---|---|---|
| Smallest forward part that keeps a sprint | 0.70710677; one `f32` step less (0.7071067) ends it | `share_keep_*` |
| Smallest that starts one the client claims (`StartSprinting`) | the same | `share_start_claimed_*` |
| Smallest that starts a double tap | the same | `share_tap_*` |
| In a sprinting swim and over sprint jumps | the same | `share_swim_keep`, `share_jump_keep` |
| Before or after scaling a long vector | after: (1, 0.95) does not sprint, (0.5, 0.75) does | `share_*_slant` |
| The sprint key held, no claim | never sprints, straight ahead either | `*_key_only_*` |

So **every diagonal sprints**, with the vectors at 0.7071 each or at 1, and at the full 0.2806 a tick (0.1984 on
each axis); turning into a diagonal, jumping, swimming and double-tapping too (`diagonal_*`). BDS answers an
accepted claim with the sprinting flag and the movement attribute at 0.13. A refused claim gets the attribute at
0.1 again and no flag; a sprint that ends gets the flag taken away and the attribute at 0.1.

**Ours differs:** a sprint starts and lasts only from 0.8 forward, so a client whose diagonal is normalised to
0.7071 is simulated walking (0.2159 a tick) from the first diagonal input. The 0.8 came from our own scripted
client, which claimed a sprint only from there on; `random_14` and `random_a30`, which it was fitted on, have half
a forward vector. Ours also starts a sprint from the held key alone, and the server reads `move_vector`.

**What the game client sends is not proven.** No capture in this repository has a real client's
`PlayerAuthInput` with two keys held. All 15,736 committed ones come from scripted clients and none has both
parts of the move vector; the committed real-client captures (`crates/tokio-raknet/tests/captures/real-client`)
keep only the first byte of each game packet. The rule above gives the same diagonal sprint whether a client
fills the analog vector or leaves it at zero.

## Swimmers holding jump or sneak

- **Jump replaces the steering.** From the first input with the key, each input rises
  `0.8 × the last + 0.04`, towards 0.2 a tick at every pitch from 75 down to 75 up (`swim_jump_*`): a swimmer
  looking 75 down turns round in five inputs, one looking 75 up slows from 0.233 to 0.2. The horizontal move does
  not change. Ours keeps steering and adds 0.04 (up to 8.3 blocks apart after 35 inputs).
- **Sneak does nothing to a swimmer** but set its flag: it goes on swimming, sprinting and steering
  (`swim_sneak_*`). Ours ends the swim.
- Without swimming, jump rises to 0.175 a tick and sneak sinks at the usual 0.025, as ours.

## At the surface

A swimmer whose water no longer reaches 0.4 over its feet either holds its height or stops swimming.

- **Its look decides, not its speed.** `surface_hold_then_pm80` and `_pm90` hold still, look up and stop two inputs
  later without having moved. Swims that arrive at 0.107 or 0.116 a tick looking 25 or 20 up hold
  (`surface_edge_p75x7_p25x4`, `_p60x9_p20x2`), slower ones looking higher stop.
- The change acts late: a swimmer that had looked 60 or 75 up for one input when it reached the surface still held
  in that input; after two it stopped.
- Steady looks hold up to 32.5 degrees and stop from 33.5 (0.1029 and 0.1053 a tick).
- Held there, looking level or 10 up goes on holding, and so does the jump key. **Looking 30, 45 or 75 down dives
  in the same input**, at the usual 8.5 % (`surface_hold_then_p30`, `_p45`, `_p75`). Ours holds.

After it broke the surface and fell back in, keys held, BDS starts the swim again:

- looking level or down: with the input after the feet are 1.66 under the surface (refused at 1.51), so once the
  eyes are under;
- looking 30 to 90 up: only from 1.9104 on, refused down to 1.8875 (`surface_breach_*`, `surface_hold_then_pm*`).

Ours starts at the eyes either way, an input or more early when looking up.

## Currents beside a cell without water

With water under it, an empty cell beside a current's water pulls the current towards it as ours does: 45 degrees
for a source under it (`current_drop_air`), and further for water of depth 3 (`current_drop_air_flowing`). **A sign
or an open fence gate in that cell stops the pull**, though neither stops a body (`current_drop_sign`, `_gate`);
an open trapdoor too. Ours asks only for collision boxes, so it is pulled sideways at a sign and a gate. A ladder
could not be measured: the current washes it away.
