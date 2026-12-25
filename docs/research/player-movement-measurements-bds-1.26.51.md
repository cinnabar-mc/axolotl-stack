# Player movement on BDS 1.26.51: what unastar's simulation still guessed

Measured on 2026-12-24 with the movement harness ([`tools/movement-diff`](../../tools/movement-diff/README.md),
"The measurement corpus"): BDS's own copy of a client that reports a position 3 blocks off, read after every
input. Scenarios: `tools/movement-diff/corpus-measure.json`. Traces:
`crates/bds-sweep/testdata/bds-1.26.51-movement-measure.json`. Every scenario was played in two BDS sessions:
movement, poses and fall damage are the same in both, bit for bit (`crates/bds-sweep/tests/movement_measure.rs`).
Only a magma block's burn and natural regeneration come an input or two apart, in five of the columns.

"Ours" is `unastar_rules::movement` on `fix/movement-round-8` (`5b05d679`). Nothing here is implemented yet.
[`tools/movement-diff/report-measure.md`](../../tools/movement-diff/report-measure.md) lists every scenario with the
first tick at which ours differs and by how much. (There ours gets the move vector and the sprint key alone, so the
`vector_*`, `key_*`, `share_*` and `sprint_*` rows also show what it does not read.)

A client that reports 3 blocks off is not always far enough: where BDS bounced a player and ours did not, the two came
within 0.1 of each other, and BDS took the reported height. The scenarios with fast launches (`column_launch_*`,
`fall_slime_under_water_*`) were therefore played reporting -5, -5 and -4 off, both times, and the extraction now
refuses a run in which BDS took a reported position. The checks file records the offset of each run.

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
| Smallest that starts one while the client sends `Sprinting` | the same | `share_start_claimed_*` |
| `Sprinting` alone from rest, no `StartSprinting` | sprints from that input on | `sprint_never_claimed` |
| `StartSprinting` alone, `Sprinting` never sent | refused, walks on | `sprint_by_claim` |
| Forward back at that part after BDS ended a sprint for less, no new `StartSprinting` | sprints again in that input, on the ground, in the air and swimming (16 of 16) | `share_keep_all_1`, `_analog_1`, `_slant`, `share_swim_keep`, `share_jump_keep` |
| Smallest that starts a double tap | the same | `share_tap_*` |
| In a sprinting swim and over sprint jumps | the same | `share_swim_keep`, `share_jump_keep` |
| Before or after scaling a long vector | after: (1, 0.95) does not sprint, (0.5, 0.75) does | `share_*_slant` |
| The sprint key held, neither `StartSprinting` nor `Sprinting` sent | never sprints, straight ahead either | `*_key_only_*` |

So **every diagonal sprints**, with the vectors at 0.7071 each or at 1, and at the full 0.2806 a tick (0.1984 on
each axis); turning into a diagonal, jumping, swimming and double-tapping too (`diagonal_*`). BDS answers a
sprint's start with the sprinting flag and the movement attribute at 0.13. A refused one gets the attribute at
0.1 again and no flag; a sprint that ends gets the flag taken away and the attribute at 0.1.

**The flag that starts a sprint is `Sprinting`.** Sent alone it starts one, and starts it again after a
`StopSprinting` (`sprint_by_sprinting`); `StartSprinting` alone starts nothing, though never revoked. A sprint once
started does not need the flag any more: `key_up_no_vector` sends it on its first input only and sprints to the end.
Only a double tap starts without it.

**Ours differs:** a sprint starts and lasts only from 0.8 forward, so a client whose diagonal is normalised to
0.7071 is simulated walking (0.2159 a tick) from the first diagonal input. The 0.8 came from our own scripted
client, which claimed a sprint only from there on; `random_14` and `random_a30`, which it was fitted on, have half
a forward vector. Ours also starts a sprint from the held key alone; the server
reads `move_vector`, and judges a sprint by the held key or `StartSprinting` where BDS goes by `Sprinting`, which the
server takes only for an input it trusts.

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

- **Its look two inputs earlier decides, not its speed.** Looking up 32.77 degrees or more then ends the swim, 32.76
  or less holds (the look's sine at about 0.5412). `surface_look_*` changes the look for one or two inputs around the
  edge, and the swim ends exactly where the steep look was two inputs before: 60 up only two inputs before the edge
  ends it at the edge, only one before an input later, only at the edge two inputs later, only three before not at
  all; 20 up in a steep swim delays the end the same way.
- Swims that look steadily arrive there at 0.10345 and 0.10348 a tick (`surface_look_s3276`, `_s3277`), so for a
  steady look ours (0.1046 a tick) is only a little high. But swims arriving at 0.107 and 0.116 looking 25 and 20 up
  hold (`surface_edge_p75x7_p25x4`, `_p60x9_p20x2`), and a swimmer held still stops two inputs after it looks 80 up
  (`surface_hold_then_pm80`).
- Held there, looking level or 10 up goes on holding, and so does the jump key. **Looking 30, 45 or 75 down dives in
  the same input**, at the usual 8.5 % (`surface_hold_then_p30`, `_p45`, `_p75`). Ours holds.

After it broke the surface and fell back in, keys held, BDS starts the swim again:

- if it looked level or down two inputs earlier: in the first input that starts with its eyes under, the feet 1.66
  under the surface (refused at 1.51);
- if it looked 30 to 90 up two inputs earlier: only from 1.9104 on, refused down to 1.8875 (`surface_breach_*`,
  `surface_hold_then_pm*`, `surface_hold_knocked`).

The start is as late as the stop: in `surface_breach_d3_then_p0` and `_p30` input 52 starts 1.7723 under and already
looks level or 30 down for the second time, but BDS refuses it, because the look two inputs before was still 70 up. It
swims in the next one.

Ours starts once the eyes are under whatever the look, an input or more early after a look up.

## Currents beside a cell without water

With water under it, an empty cell beside a current's water pulls the current towards it as ours does: 45 degrees for
a source under it (`current_drop_air`), and further for water of depth 3 (`current_drop_air_flowing`). **With a sign
or an open fence gate in that cell there is no pull**, though neither stops a body (`current_drop_sign`, `_gate`); nor
with an open trapdoor. Ours asks only for collision boxes, so it is pulled sideways at a sign and a gate.

The block stops the pull, not the depth of the current's water: beside the channel's last water (depth 7), where an
empty cell pulls, a sign and a gate stop it as they do beside water of depth 3 (`current_drop_sign_last`,
`_gate_last`).

Falling water beside a wall pushes a player in it straight down by 0.014 an input, as strongly as a current pushes
sideways: in a walled shaft it sinks at 0.095 a tick instead of 0.025, and rises at 0.105 instead of 0.175 with the
jump key (`falling_water_sink`, `_jump`). With no wall beside it the water does not push: there it sinks at 0.025
(`falling_water_open`, past the glass at its top), as items do (`docs/quirks/bds.md`, "Entities / liquid currents").
Flowing lava pushes 0.0035 an input along its flow, before its drag, so a player standing in it drifts 0.007 a tick
(`lava_current_stand`). Ours has neither push.

## Bubble columns

**Every limit ours guessed is BDS's**, bit for bit on every tick of 27 of the 29 columns:

| Question | BDS | Scenarios |
|---|---|---|
| Fastest up in a column | 0.7 a tick after the push, at the top of a column 40 tall | `column_up_40` |
| Fastest up in the top block | 1.8 | `column_launch_top`: thrown up at 2.2, held to 1.8 |
| Fastest down in the top block | 0.9 | `column_down_fall_20`: a fall of 1.51 a tick leaves the top block at 0.9 |
| Fastest down below it | 0.3 (0.33 with a push after the clamp) | `column_down_40`, `column_down_fall_*` |
| The jump and the sneak key in one | as in still water, on top of the pushes | `column_*_40_jump`, `_sneak` |
| Two or four columns side by side, also up beside down | each block touched pushes, as in one column | `columns_*` |
| Stone, a slab or a trapdoor over the column | its last block pushes as one below the top (0.06, to 0.7) | `column_*_under_*` |

The limits also cut a speed that is already higher: a fall into the column at 1.51 a tick moves 0.9 in the next input
and 0.33 in the one after.

The two others are bounces off slime beside a column (`column_launch_*`): the landing input starts with the body in
the column's water. BDS bounces it all the same, ours stops it.

## Falls onto beds, slime, hay and honey

- **The bounce rule of round 8 holds at every speed measured**: beds from 3 to 60 blocks (landings at 0.65 to 2.34 a
  tick) and slime from 10 to 60, on every tick to the end of the run (`fall_bed_*`, `fall_slime_*`). A bed returns
  0.75 of the speed, slime all of it; hay, honey and stone return nothing.
- Under Slow Falling a player bounces off both too, by the same rule. The rest of the landing input and the way up
  take the full 0.08; the light gravity is back once it falls (`slow_fall_*`). As ours.
- Across two blocks, the one under the body's centre decides, 0.1 either side of the seam: it bounces and lands
  softly on slime or the bed, and stops and is hurt on the stone or stonecutter beside it (`mixed_*`). As ours.
- **Under water the bounce stays.** Where the landing input starts in water, slime returns the speed with the
  water's drag, less the sink for the part of the input after the impact: `0.8 v - 0.005 (1 - t)`, `t` being the
  share of the input's move made before the slime (1.2040 up after a landing at 1.5061, `fall_slime_under_water_2`).
  Ours stops there; that is also the difference in `column_launch_*`.

Damage, in all 26 landings that hurt (`harm` in the traces): **the fall counted is the one up to the
input before the landing**, times the block's factor, less 3, rounded up. The landing input's own drop does not count,
so 25 blocks onto a bed cost 9 and not 10, and 30 onto stone 26 and not 27.

| Block | Factor | Cost of 10 / 30 / 60 blocks |
|---|---|---|
| Stone | 1 | 7 / 26 / not measured (it kills) |
| Bed, honey | 0.5 | 2 / 12 / 27 |
| Hay | 0.2 | 0 / 3 / 9 |
| Slime | 0 | 0 / 0 / 0 |

A bounce off a bed starts a new fall: after 60 blocks the second landing costs 4 more. unastar's factors and its
count are the same (`entity/mob/combat/fall.rs`, `FallDistance::after_move`).

`bed_10` of `falls_hurt_like_bds` is an ordinary case on `5b05d679`, not an exempted one: BDS deals 2 there and
bounces the player, as here.

## Crawling and swimming under a low ceiling

- A player in a gap one block high crawls: box 0.6 high, the crawling flag, 0.0648 a tick forward, as fast as a sneak
  and no slower with the sneak key too. A sprint claimed there is refused (`crawl_*`).
- It can jump in the gap, up to the ceiling. With the key held the first lift comes one input after the press, where
  in the open it comes in the same input; the next ones follow every ten inputs (`crawl_jump`).
- It crawls because of the blocks, in the input they appear (`crawl_block_overhead`); a `StartCrawling` claimed in the
  open does nothing (`crawl_claimed_in_the_open`), and walking against such a gap does not enter it (`crawl_walk_in`).
- It stands up in the first input that starts with at most 0.01 of its standing box in the ceiling: at 0.0042 deep it
  stands, at 0.0106 it does not (`crawl_exit_slow`). That is the rule for a sneak let go under a slab.
- Out from under a ceiling of 1 to one of 1.5 it rises to a crouch by itself (1.49 high, the sneaking flag, still
  0.0648 a tick), and stands once that ends (`crawl_under_slab`).
- A swimmer that lets go of its keys in a flooded gap stays a swimmer, 0.6 high. **Its swim ends once there is room
  and forward is not held**: with no key held it stands up in the first input with room (`tunnel_swim_through`); with
  forward alone, no sprint key, it swims on past the gap at up to 0.196 a tick (`tunnel_swim_keys_let_go`,
  `tunnel_swim_sprint_let_go`, where it ends with the first input without forward).

Ours does not crawl; the server trusts a player in such a gap.

## Pitches out of range

A swimmer that sends a pitch of 120 or -120 is neither refused nor clamped: it steers by the sine of that pitch, as
ours does (`pitch_*_swim`).

## Not measured

- Depth Strider, Swift Sneak, Soul Speed and riptide: the harness cannot give a player enchanted gear.
- A current beside a ladder: the water washes the ladder away.
- What a game client puts in the three move vectors with two keys held.
- How BDS judges a height reported inside its threshold, firework boosts and riding: not questions a client that
  reports a far position can answer.
