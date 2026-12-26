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

**Ours:** a sprint starts and lasts from a diagonal's forward (0.7071) on, as on BDS. It used to need 0.8, which
came from our own scripted client: it claimed a sprint only from there on, and `random_14` and `random_a30`, which
the rule was fitted on, have half a forward vector. **Ours differs** in what starts one: the server takes `Sprinting`,
the held key or `StartSprinting`, each alone, where BDS goes by `Sprinting`; and it reads `move_vector`.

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
ours does (`pitch_*_swim`). The same with 95, -95, 180, 400 and -320, walking, swimming and gliding (`corpus-glide.json`, `pitch_*`): taken as it is, and the
glide goes where the formula sends it, and ours is the same bit for bit; a swimmer's pitch is wrapped first (-320 swims as 40, #274).

**A pitch that is no number** (`corpus-nan.json`; `crates/unastar-data/data/measured/technical/nan_pitch.json`, two sessions, the same) is different: BDS throws the whole input away. The player does not move, viewers are told nothing, no correction comes, and the player
stays connected. With the next good input it goes on with the speed it had. A client that keeps sending it hangs in the air as long as it likes: a fall stood still for 40 inputs (`pitch_nan_fall`).

## Falls and an elytra

Measured on 2026-12-25: `tools/movement-diff/corpus-glide.json`, traces `crates/bds-sweep/testdata/bds-1.26.51-movement-glide.json` and
a second session in `…-glide-checks.json`, the same but for what follows three deadly falls. The damage shows how many blocks BDS
had counted (absorption takes 16 of it beside the 20 of health).

- **What opens and closes it is the press of the jump key**, and nothing else. A press in the air opens it, a press in a glide closes it, each on that input, and one more opens it again (`open_jump_only`, `stop_jump`,
  `stop_jump_twice`). `StartGliding` without the key does nothing (`open_claim_only`), `StopGliding` without it neither (`stop_claimed`: it glides on to the ground), and with it they change nothing. Holding the key is one press
  (`open_held`, `stop_jump_held`). From the ground it opens two inputs after the take-off once the key was let go (`jump_open_2`); with the key still down from the jump it does not (`jump_open_1`).
- **The count goes back to 1 block with every input a glide comes into at less than 0.5 a tick downwards**; that input's own drop is added after that. The rule gives BDS's damage in all 82 landings that did not
  kill, with steady glides that sink 0.2 to 0.85 (`land_*`), falls out of them after the elytra is lost (`stop_*`), and falls before them (`before_*`). Landing out of a glide from 30 blocks costs nothing at 0.495 a tick and 9 at 0.505, which it reaches near the end.
- **Opened just above the ground**, looking level, in falls of 15, 25 and 35 blocks (`late_*`): 1, 2, 3 and 4 inputs before the one that would land, nothing is saved, and the fall may cost one more as it lasts longer
  (12, 21 and 31 without, 12, 22 and 31 to 32 with). **From 6 inputs on nothing is lost**: the level glide slows the fall under 0.5 before the ground comes. Looking 60 up or down it does not, not even 15 inputs before.
- **A worn elytra**: with 1 use left (431 of 432) it does not open. With 2, 3, 4 and 12 left it closes after 19, 39, 59 and 219 inputs of gliding, with the point of wear that leaves one use, and the player falls from there (`worn_*`). Every point is told by
  `PlayerArmorDamage`. The wear counts the server's ticks, 20 a point: while BDS stalled, the same 11 points took 319 inputs.

More of the elytra: `tools/movement-diff/corpus-elytra.json`, traces `crates/bds-sweep/testdata/bds-1.26.51-movement-elytra.json`; two sessions, all 22 scenarios the same bit for bit.

- **Closing it sets the count to the next point of wear back.** Ten batches of 15 inputs with the elytra closed for 3 or for 2 inputs in between (`wear_15_*`) cost nothing in 150 inputs of gliding; eight batches of 19 (`wear_19_2`) one
  point each, on the 19th input after the opening. So whoever closes it in time glides for free. Viewers are told of every opening and closing, on its input.
- **A press 2 to 10 inputs after the opening does not close it, one 11 after does** (`close_after_*`). Opening it again works 2 inputs after a close.
- **Out of creative flight**: the double tap of the jump key that ends the flight opens the elytra with its second press, in the same input, with `StopFlying` claimed or not (`fly_stop_double`, `fly_double_unclaimed`: the
  same path). `StopFlying` without the key, or with a single tap, does not end the flight (`fly_stop_claimed`, `fly_stop_tap`).

unastar's count is the same (`entity/player_life/environment.rs`, `PlayerFall::after_move`). #274 made its simulation go by the jump key too, and explained the last millionth of a block of the circles: **BDS does not wrap
the yaw for the one input that crosses half a turn** (from 180 to 225 it goes by 225), only from the next one on.

## Gear and Weaving

Measured on 2026-12-25 for [the note of the movement lane](movement-gear-and-weaving-rules.md): `tools/movement-diff/corpus-gear.json`, traces
`crates/bds-sweep/testdata/bds-1.26.51-movement-gear.json` and a second session in `…-gear-checks.json`: 239 of the 241 scenarios are the same bit for bit, the two walks through
powder snow freeze by the server's clock and slow down an input earlier or later. The number at the end of a scenario's name is the level, 0 plays the same without. All steps below are blocks an input;
an acceleration is the first step from rest, which holds the input's 0.98.

### Depth Strider (`ds_*`)

With `h` = level / 3 for a player that stood on the ground at the start of the input and half of that otherwise, in water:

- **drag** = d + (0.546 - d) × h, where d is water's own drag: 0.8, and 0.9 while sprinting or swimming;
- **acceleration** = 0.02 + (movement - 0.02) × h, where movement is the attribute with sprint, Speed and Slowness in it.

| | On the ground: acceleration, drag, steady | Off it, or swimming flat out |
|---|---|---|
| 0 | 0.0196, 0.8, 0.0980 | 0.0196, 0.8, 0.0980; swim 0.0196, 0.9, 0.195 |
| I | 0.0457, 0.7153, 0.1607 | 0.0327, 0.7577, 0.1348; swim 0.0376, 0.841, 0.236 |
| II | 0.0719, 0.6307, 0.1946 | 0.0457, 0.7153, 0.1607; swim 0.0555, 0.782, 0.255 |
| III | 0.0980, 0.5460, 0.2159 (the walk on land) | 0.0588, 0.6730, 0.1798; swim 0.0735, 0.723, 0.265 |

The height moves as without it. A current pushes as hard as without it, 0.014 an input, against the smaller drag (`ds_current_*`: 0.07 a tick steady without, 0.0492 with level I, 0.0308 with III).
Sneaking does not slow a player in water with or without it, ice under water changes nothing, and it does nothing in lava (`ds_sneak_*`, `ds_ice_*`, `ds_lava_*`).

### Soul Speed (`ss_*`)

- On soul sand and soul soil the movement attribute gets **0.03 + 0.0105 × level** added (0.1405, 0.151, 0.1615), before sprint, Speed and Slowness multiply it (Speed II with III: 0.2261, Slowness II: 0.1131, a
  sprint: 0.2099).
- Boots with it also **take soul sand's slowing away**: a walk on it is 0.3033, 0.3259 and 0.3486 a tick, as on soul soil, instead of 0.1174.
- **The block under the middle of the feet at the end of an input decides the next one's speed.** Onto stone the first input that starts there is back at 0.1; at an edge with the middle over stone nothing happens
  (`ss_*_edge_3`). In the air the speed stays (`ss_*_jump_*`), and the landing decides.
- **Only an input that moved the player decides.** One that stands still keeps the speed it has: the first step after a teleport onto soul soil is at 0.1, and boots taken off a standing player leave the speed until its next
  step (`ss_taken_off_standing_3`: 0.1583, then 0.1 from the second on). Boots lost in the air count until the landing.
- A carpet and a single layer of snow on the soul block do not matter, a slab does (`ss_*_carpet_3`, `ss_*_layer_3`, `ss_*_slab_3`). Through a carpet soul sand slows as well.
- Under water the attribute rises and changes nothing (`ss_soil_water_3`).
- **What BDS sends** (`bds-1.26.51-movement-gear-attributes.json`, beside the traces): `UpdateAttributes` with `minecraft:movement`, default 0.1, and the modifier `87f46a96-686f-4796-b035-22e16ee9e038`, named "Sprinting
  speed boost" like the sprint's own, operation 0, operand 2, not serializable. It comes stamped with the first input that moved on the block, and again with every input that moves over the ground there: the modifier is
  taken off and put on each time, so the list has the same row twice. In the air nothing is sent. It goes with the input that ends on another block.

### Swift Sneak (`sw_*`)

- The sneak's factor is **0.3 + 0.15 × level**: 0.45, 0.6, 0.75 of the walk (0.0971, 0.1295, 0.1619), along diagonals, backwards, on ice, on soul sand and in a jump too. Under water a sneak is not slowed, so nothing changes.
- **The first two inputs of a sneak are at 0.3**, the third has the new factor.
- **With level III a player sprints while it sneaks**, 0.2105 a tick, with sprint jumps that push as usual; with I and II it does not (0.0971 and 0.1295 stay). It is the rule of the sprint's forward part, at least
  0.70710677 of the vector BDS moves by: 0.75 passes and 0.6 does not. So a sprint ends with the first input of a sneak at every level, the factor being 0.3 there, and with III it is back on the third if the client
  still sends `Sprinting` (`sw_sprint_first_*`, `sw_sneak_first_*`, `sw_sprint_jump_*`).
- **Leggings changed straight for others with Swift Sneak keep the factor of the first**, for the same leggings with another level and for golden ones, up and down (`sw_swap_1`, `sw_swap_down_3`, `sw_swap_other_1`), as long
  as the scenario goes on. Taken off, they are gone with the next input, and put on they count from the next one, in the middle of a sneak too (`sw_taken_off_3`, `sw_put_on_0`, `sw_swap_empty_1`). Boots changed in the
  same way count at once (`ds_swap_1`, `ss_swap_1`).
- Nothing is sent about it, nor about Depth Strider: no attribute changes, `minecraft:underwater_movement` only stands in the lists of the join.

Gear that changes during a scenario comes by a command after input 20 (or as its event says), which BDS runs one to two inputs earlier against the player's inputs than the number says: the trace shows the input it
counts from.

### Weaving (`wv_*`)

In a cobweb the move is scaled by **0.5 along the ground and 0.25 in height**, instead of 0.25 and 0.05: 0.049 a tick for a walk, 0.0637 for a sprint, 0.0196 down, 0.105 up on a jump. Level II is the same as I.
Sweet berry bushes and powder snow are not touched by it.

## Moved by something else

Measured on 2026-12-25 for #131: `tools/movement-diff/corpus-moved.json` (60 scenarios, written by `moved_corpus.py`), two sessions; traces in `bds-1.26.51-movement-moved.json`. The client reports a place some blocks off, so whatever moves here is BDS's own copy.

**BDS moves its own copy of the player, whatever the client says, and on its own tick, not with the player's inputs**: a command sent after input 20 moves the player at input 22 to 26, and now and then two steps come with one input or none does. So the steps below are the same in both sessions, the inputs they fall on are not.

| What | What the copy does, in blocks a tick |
|---|---|
| a piston's head from the side, into the player's cell | 0.3, then 0.5: it stands half its width before the head. Where the head only just reaches it: 0.1, once |
| a stone a piston pushes from the side | 0.8 at once; only just reached: 0.1. No speed is left, `on_ground` stays |
| a honey block from the side | to where it touches the block's own shape, 0.737 or 0.037, and no further |
| **a slime block from the side** | 1.8, only just reached 1.1: pushed out and given a speed of 1.0, which runs out over the ground (0.546, 0.298, 0.163 and so on), 2.3 to 3.1 blocks in all |
| the same against a walking player | the same push, and the walk goes on against it: 0.5 and 0.5 (head), 1.0 (stone), 1.9 (slime), then back up to the block |
| a piston's head from below | 0.5 and 0.5 up; when it goes back the player falls as from any block |
| a stone from below | 1.0 up at once |
| a slime block from below | 2.0 up and a speed of 1.0: 0.902, 0.805, 0.711 and so on, up to 6.9 over where it stood. It comes down on the slime, bounces to 5.3, then to 4.2 |
| the stone it stands on goes sideways | 1.0 and, a tick or two later, 0.2 along with it, while it falls from the first of them on: a block on its way takes it along and does not hold it up |
| the slime it stands on goes sideways | the same; in one of four plays the player stayed on it, 1.0 along and nothing after |
| the honey it stands on goes sideways | 0.5 along, once, and it stays on the ground. It is not taken back |
| a shulker box that opens under it | 0.071, 0.064, 0.057 and so on up, from the tick after the click, 0.5 in all within 20 ticks |
| a shulker box that opens sideways into it | 0.036, 0.057, 0.051, 0.045, 0.039, 0.034 and so on, to half its width before the opened box |

**What it can stand on or run into:**

| | Ground? | Its side |
|---|---|---|
| boat, chest boat, along and across | yes, at 0.455 over the floor | a step like a bottom slab's: a walk goes up 0.455 in one input, over it and down again |
| minecart | **no**, the player falls through it | nothing |
| shulker | yes, up and down with its lid | stops the player, half its width before it |
| happy ghast | yes, at 4.0; it walks and jumps on it as on a block | nothing |

A minecart that rolls down a slope at a standing player does not move it. A boat that a piston pushes at a standing player does not take it along; some 30 ticks later the player was 0.093 to the side, once, in both sessions.

## Blocks that close on a player

Measured on 2026-12-25 with `tools/movement-diff/corpus-closing.json` (47 scenarios of the movement lane and 12 of ours that have a key held), two sessions each; traces in `bds-1.26.51-movement-closing.json`. Blocks are set by command after
input 10; the client reports 3 blocks off.

**A block set into a player pushes it out at 0.1 an input until the boxes only touch.** Then the 0.1 runs out as any speed does (on the ground 0.0546, 0.0298 and so on; in water times 0.8). Each input anew, after friction and before the keys:

1. Take the blocks at the player's feet whose own shape its box is in. The direction is from the mean of their middles (of the cells, not of the shapes) to the player's, on x and z, made 1 long. On that middle itself it is +x +z, 0.0707 each.
2. A side with a block beside one of them, that the player is not in, is closed: that part of the direction turns round. With both sides closed it is 0, so in a well nothing moves.
3. 0.1 along it is **added to the speed, on x and on z, but only up to that 0.1**: a speed that is higher the same way already stays as it is.
4. Then the keys add their step as always, and the block the player is in does not stand in its way.

So **keys work against it**: with a key held away from the block the player leaves faster (0.198), walking against it, it is still pushed out, 0.002 an input for as long as the key is held (0.1 less 0.098), sneaking against it 0.071, and **a sprinting player gets through the stone**: 0.027, 0.042 and up to 0.06 an input as far as the middle, and 0.28 behind it. Jumping, it is pushed the same.

Played by this rule outside BDS every scenario of both sessions comes out within 0.0003 at every input, all but one within 0.00005. The exception is a depth of 0.001: no push, the player is set to touching at once. Not played by it: water, jumping, and what does not push.

| What closes | Answer |
|---|---|
| stone, glass, leaves, ice, honey, soul sand, chest, wall, fence | pushes, until the player is out of the block's own shape |
| a bottom slab or a carpet at the feet, one stone at the feet | pushes the same |
| a stone or a top slab at the head only | nothing |
| a door, an open or shut trapdoor, a shut fence gate | nothing, at the middle or the edge, standing or walking |
| a stone in a crawling player's gap | pushes the same |
| gone again after one input | a push of 0.1 for each input it was there, none when both commands fall into one tick, and it runs out |

A player that walks up to where a stone or a door has just come is stopped by it as by any other. One a door shuts in walks out through it either way.

## Inputs with a number that is none

Measured on 2026-12-25 for #313: `tools/bds-sweep/odd_numbers.py`, ten such inputs in a row by a player that stands or walks, two sessions, `technical/odd_numbers.json`.

**A NaN or an infinite number in any of these fields has BDS drop the whole input**: pitch, yaw, head yaw, position x and y, `pos_delta` y, `move_vector` y, and **also `interact_rotation`, `analog_move_vector`, `raw_move_vector` and `camera_orientation`**. Its copy of the
player stands still for as many inputs, is not corrected for it, and goes on with the next good input at nearly full speed (2.06 in ten against 2.16). Nobody is disconnected. **The one exception is `vehicle_rotation` of a player that does not ride**: that input counts as any
other. Whether BDS drops it for somebody who rides was not asked.

## Not measured

- Riptide, dolphins, and standing on boats and shulkers.
- A current beside a ladder: the water washes the ladder away.
- What a game client puts in the three move vectors with two keys held.
- How BDS judges a height reported inside its threshold, firework boosts and riding: not questions a client that
  reports a far position can answer.
