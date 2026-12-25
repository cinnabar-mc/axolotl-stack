# The dragon fight (tasks 10.2 and 10.4)

What is left once lanes 2 and 5 are in: a server-wide state machine around the actors that exist. The dragon
(`entity/dragon/`), its boss bar and the egg are built and need nothing from it but a [`Stage`](#what-it-calls). Crystals are the
work of `feat/end-in-play`.

"Measured" is BDS 1.26.51: `docs/research/dimensions-bds-1.26.51.md` (Q20 to Q22) and its fixture
`crates/unastar/tests/fixtures/bds_1_26_51_end_fight.json`. "Java" is Java Edition's fight, not measured on BDS: `provisional` in
the row `mobs.end_fight` until the run `dimensions.py dragon` is read.

## State

`entity/dragon/fight.rs`, one resource, server-wide (`dimension/scope.rs`), saved as the record `TheEnd`:

```rust
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct DragonFight {
    dragon: Option<i64>,         // DragonUUID (Long), its unique id; -1 for none
    loaded: Option<ActorRef>,    // that dragon while its chunk is loaded; not saved
    spawned: bool,               // DragonSpawned (Byte): somebody has been to the End
    killed: bool,                // DragonKilled (Byte): the exit portal is open
    killed_before: bool,         // PreviouslyKilled (Byte): the egg and 12,000 experience were given
    exit_portal: Option<IVec3>,  // ExitPortalLocation (List of 3 Int); (0, 66, 0) at seed 12345
    gateways: Vec<u8>,           // Gateways (List of Int): the unopened ones, the last one is next
    respawn: Option<Respawn>,    // only IsRespawning (Byte) is saved
}
struct Respawn { step: Step, ticks: u32, crystals: [ActorRef; 4] }
enum Step { Preparing, Pillars, Summoning }
```

The record is a compound `data` with `DragonFight` (the fields above and `DragonFightVersion`, Byte 0) and `LimboEntities`, an empty
List. Measured, `record_hex` in the fixture: the first test decodes it, encodes it and compares the bytes. A record with another
version, an unknown field or limbo entities stops the start, as its neighbours in `storage/level/records.rs` do. A world without
the record is a fight nobody has started.

## Places

| What | Where | From |
|---|---|---|
| Pillars | `(42 cos a, 42 sin a)`, `a` = 36 degrees x i, each cut towards zero; top obsidian at 75 + 3k, radius 2 + k / 3 | measured |
| Their order | 0..9 shuffled by MT19937 seeded with the low 32 bits of the seed: for i in 1..=9 swap i and `next() % (i + 1)` | measured, four seeds |
| Their crystals | on bedrock on the top block, `SHOW_BOTTOM`; bars around k = 1 and 2 | bars measured; the crystals' places are asked in the same run |
| Gateways | 0..19 shuffled the same way with a fresh generator; number n at `(96 cos b, 96 sin b)`, `b` = 18 degrees x n, cut, y 75 | measured |
| Dragon | (0, 128, 0) | measured |
| Exit portal | the 65 blocks of `exit_portal` in the fixture, relative to `ExitPortalLocation`; closed: air for `end_portal` | open: measured; closed: Java |

`Stage { centre: exit portal + (0.5, 0, 0.5), experience }`: the dragon perches on the top of the ground there, which is the
portal's pillar.

## Tick

`fight::tick`, exclusive, in the End's schedule before `dragon::tick_dragons`; nothing while the End sleeps. In order:

1. **First arrival.** A player is in the End and `spawned` is false: place the closed portal and the crystals, spawn the dragon,
   `enter` it, set `spawned`. Only in the tick chunk (0, 0) and the pillars' chunks are loaded; until then ask for them like a ticking
   area does, at most 25 columns.
2. **Adopting.** `dragon` names an id, `loaded` is empty: look it up among the actors restored this tick
   (`persistence::LoadedActorIds`), `enter` it. If chunk (0, 0) has been loaded for 1,200 ticks and no dragon with the id was seen, spawn
   a new one (Java).
3. **Respawn**, below.

Everything else is an event, not a poll:

- **The dragon's death begins** (`dragon::falls`): `killed_before` picks the experience of its `Stage` already at `enter`, so nothing
  to do but save.
- **It has faded** (the end of `Phase::Fading` in `dragon/phases.rs`, one call `fight::slain(world, dragon)` before the despawn):
  `killed` = true, open the portal, the egg on the pillar (y + 4) if not `killed_before`, open the next gateway, `killed_before` = true,
  `dragon` = -1.
- **A crystal is placed** (the item, one call `fight::crystal_placed(world, pos)`): if `killed`, no respawn runs, and a crystal stands on
  the middle of each side of the rim ((±3, 1, 0) and (0, 1, ±3) from the portal), start the respawn with those four.
- **A crystal is destroyed** (`dragon::crystal_destroyed`): if it is one of the four, the respawn ends, the others lose their beams and
  the portal opens again.

## Respawn (Java)

| Step | Ticks | What happens |
|---|---|---|
| start | - | the portal closes; the four crystals' beams (`BLOCK_TARGET`) point at (0, 128, 0) |
| `Preparing` | 100 | growls (`mad`) at 0, 50 to 52 and from 95 |
| `Pillars` | 40 each, in the shuffled order | at its first tick the beams point at its top; at its last the pillar is cleared within 10 blocks, an explosion of 5 without block damage, the pillar and its crystal come back, the crystal invulnerable |
| `Summoning` | 100 | growls until 5 and from 80; then the four crystals explode (6, no block damage), the pillars' crystals can be hurt again, a dragon spawns as at the first arrival, `killed` = false |

One pillar is at most 7 x 7 x 40 blocks: write one a tick, never two.

## A restart in any phase

| When | On disk | After the start |
|---|---|---|
| Before the first arrival | no record, or `spawned` 0 | step 1 |
| Dragon flying or perched | the dragon with its chunk, its id in the record | step 2; it goes on by its groups, its health and the crystals are saved |
| Dragon dying | no dragon (the dead are not saved), its id, `killed` 0 | the death must not be lost: `falls` sets `killed` and saves the record at once, and a fight with `killed` 1 but a closed portal finishes `slain` at its first tick. What experience had not come yet is gone |
| Respawn running | `IsRespawning` 1 | it ends as if a crystal was destroyed; the four crystals stand and can be replaced. BDS: open |
| After the fight | `killed` 1 | nothing |

## What it calls

`dragon::enter(world, dragon, Stage)`, `dragon::FIRST_EXPERIENCE` and `LATER_EXPERIENCE`; `spawn_mob`; `end_crystal`'s beam and bottom (from
`feat/end-in-play`); `portal::end` for the blocks of the exit portal and `portal::gateway` to open one (lane 5). The boss bar needs no
call: a player who arrives, joins again or respawns in range is sent `Add` because their client has the dragon.

## Tests

1. The measured record decodes and encodes to the same bytes; a changed version and an unknown field are refused.
2. Pillars and gateways of the four measured seeds, against the fixture.
3. A first arrival: one dragon at (0, 128, 0), ten crystals, a closed portal; a second player changes nothing.
4. The death: the 65 blocks of the fixture, the egg once in two fights, the first gateway of seed 12345 at (91, 75, -29), 12,000 then 500.
5. Four crystals bring a dragon back; three do not, nor four without a kill; destroying one stops it.
6. A stop and a start in each row of the table above, ending in one dragon or an open portal, never both and never none.
7. A hostile client that places and breaks crystals each tick starts at most one respawn and writes at most one pillar a tick.
