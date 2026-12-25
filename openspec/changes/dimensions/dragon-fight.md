# The dragon fight (tasks 10.2 and 10.4)

A state machine around the actors that exist, in the End's own world, built in `entity/dragon/fight/`. The dragon (`entity/dragon/`), its boss
bar and the egg need nothing from it but a [`Stage`](#what-it-calls); the crystal and its item are `entity/end_crystal.rs`.

"Measured" is BDS 1.26.51: `docs/research/dimensions-bds-1.26.51.md` (Q20 to Q22), its fixture
`crates/unastar/tests/fixtures/bds_1_26_51_end_fight.json`, and the packets and saved worlds of the same runs, distilled by
`tools/bds-sweep/dragon_fixture.py` into `crates/unastar/src/entity/dragon/testdata/`. "Java" is Java Edition's fight, not measured on BDS:
`provisional` in the row `mobs.end_fight`.

## State

`entity/dragon/fight/`, one resource of the End's world (`dimension/scope.rs`, per dimension), made by `install_dimension` from the
End's own generator settings. An End that is a platform in the void has none, and no other dimension does. It is saved as the record
`TheEnd`:

```rust
#[derive(Resource)]
pub struct DragonFight {
    seed: i64,
    saved: StoredEnd,            // the record, below
    read: bool,                  // the level data was asked for it
    settled: bool,               // what is built was compared with it, once after a start
    ghost: bool,                 // a dragon was loaded that is dead by the record
    dragon: Option<Entity>,      // the fight's dragon while it is in the world
    missing: u32,                // ticks it was not, with the whole arena loaded
    respawn: Option<Respawn>,    // its ticks, its crystals and the towers in their order
}
pub struct StoredEnd {
    version: i8,                 // DragonFightVersion (Byte): 0 in a new world, 1 once a world with a record was loaded (measured)
    dragon: i64,                 // DragonUUID (Long): its unique id, also after its death; -1 before the first
    spawned: bool,               // DragonSpawned (Byte): somebody has been to the End
    killed: bool,                // DragonKilled (Byte): the exit portal is open
    killed_before: bool,         // PreviouslyKilled (Byte): the egg and 12,000 experience were given
    respawning: bool,            // IsRespawning (Byte)
    exit_portal: Option<[i32; 3]>, // ExitPortalLocation (List of 3 Int), absent before the first arrival; (0, 66, 0) at seed 12345
    gateways: Vec<i32>,          // Gateways (List of Int): the unopened ones, the last one is next
    limbo: Vec<Tag>,             // LimboEntities, kept as it was
}
```

The record is a compound `data` with `DragonFight` and `LimboEntities`. A record with another version, an unknown field or a gateway that
is no number from 0 to 19 stops the start, as its neighbours in `storage/level/records.rs` do. A world without the record is a fight
nobody has started. While the End was not entered since the start, a save leaves the record alone.

## Places

| What | Where | From |
|---|---|---|
| Towers | `(42 cos a, 42 sin a)`, `a` = 36 degrees x i, each cut towards zero; obsidian from y 0 to 75 + 3k in a disc of `dx² + dz² <= r² + 1`, `r` = 2 + k / 3 | measured, 20 towers |
| Their order | 0..9 shuffled by MT19937 seeded with the low 32 bits of the seed: for i in 1..=9 swap i and `next() % (i + 1)` | measured, four seeds |
| Their tops | bedrock (`infiniburn_bit` 1) on the top block, fire on it, and the crystal in the fire, `SHOW_BOTTOM`; around k = 1 and 2 a ring of 16 iron bars three high from the bedrock's height and 25 over it | measured |
| Gateways | 0..19 shuffled the same way with a fresh generator; number n at `(96 cos b, 96 sin b)`, `b` = 18 degrees x n, cut, y 75, in a frame of 12 bedrock | measured |
| Dragon | (0, 128, 0), yaw 0 | measured |
| Exit portal | in the first free block over the ground at (0, 0); the blocks of `exit_portal` in the fixture | measured, open and closed |

The generators of this server make towers of their own (Java Edition's order; negative coordinates one lower): a tower is looked for at
each of the ten places by its bedrock on obsidian, and only where none stands the measured one is raised, one a tick.

## Tick

`fight::tick`, exclusive, in the End's schedule before `dragon::tick_dragons`. While no player is in the End it holds nothing and the
End falls asleep; a dragon farther out than the arena is put back over its centre first, where the next arrival finds it.

1. **The arena.** While a player is in the End, the columns within 96 blocks of the centre and those around the fight's dragon stay loaded,
   by the same list of the `ChunkManager` that ticking areas use. So the dragon is never missing because nobody looks at it.
2. **First arrival** (`spawned` false): once the towers' columns are there and the towers stand, in one tick the closed portal, the crystals and
   the dragon, and `spawned`. With `/mobevent minecraft:ender_dragon_event` or all mob events off nothing of it happens until they are on. With
   `doMobSpawning` off the towers get no crystals, but the dragon comes (measured: ten crystals in each of three saved worlds with the rule on,
   none in the two with it off whose ten towers were saved).
3. **The dragon.** The fight's dragon is the one whose unique id is `dragon`, and no other: a dragon from a command or an egg is nothing to it.
   Once found it is given its `Stage`. If the arena is loaded, its actors restored, and it is not there for 1,200 ticks (Java), a new one comes
   with the **same** id: should the lost one turn up in a far chunk, it is refused as already loaded. A dragon with the id of a fight that is won
   is removed.
4. **Respawn**, below.

In every tick each crystal in the End sets fire to the cell it stands in, if that is air (measured).

The rest are calls:

- **Its death.** Its experience is chosen at `enter` by `killed_before`. Told to die (`/kill`) it fades where it is; struck down it is left one
  point of health, flies to within 10 blocks of its perch and fades there. It fades for 200 ticks and is saved while it does, as BDS saves it: its
  actor with `Dead` 1 and `DeathTime` (Short). All measured. `killed` stays false until it is over, so nobody can start a respawn before.
- **It has faded** (the last tick of `Phase::Fading`, which waits until the columns of the portal and the next gateway are loaded; `fight::slain`
  does nothing for a dragon with another id): in one tick the open portal, the egg on the pillar (y + 4) if not `killed_before`, the next gateway,
  `killed` and `killed_before`. Measured: portal and egg in the tick it goes, the gateway 5 to 13 ticks later. Ours opens in the same tick, so that no stop falls between.
- **A crystal is placed** (the item, one call `fight::crystal_placed(world)`): if `killed`, no respawn runs, and a crystal stands on each side of
  the rim (Java's boxes, two blocks out from over the portal's middle), the respawn starts with those.
- **A crystal is destroyed** (`dragon::crystal_destroyed`): if it is one of those, the respawn ends, the others lose their beams and the portal
  opens again.

## Respawn (measured)

Ticks after the one the fourth crystal came in (`bds-1.26.51-end-respawn.json`, compared tick by tick):

| Step | Ticks | What happens |
|---|---|---|
| start | 0 | the portal closes; the crystals' beams (`BLOCK_TARGET`) point at (0, 128, 0) |
| preparing | 1 to 100 | growls (`mad`) at 1, 51 to 53 and 96 to 100 |
| towers | 102 on, 40 each, in their order around the ring | at its first tick the beams point at its crystal's cell; at its last an explosion of 5 on its bedrock, the tower and its crystal come back, and that one points at (0, 128, 0) meanwhile |
| summoning | 503 to 603 | the beams point at (0, 128, 0) again; growls at 504 to 507 and 583 to 602; at 603 the four crystals explode (6), the dragon is there as at the first arrival, `killed` = false, the towers' crystals point nowhere |

Java's: all within 10 blocks of a tower's top is cleared first, neither explosion breaks blocks, a tower's crystal cannot be hurt until the dragon is
there, and a crystal on the portal that is destroyed ends it all. One tower is written a tick at most. It waits while no player is in the End.

## A stop, and a crash

The blocks of the fight are in chunks, its state in the level data. An autosave writes the chunks first and the level data last, so a crash can
leave a record older than the chunks; a kill during the closing writes can also leave one newer. So the exit portal, which is in the same column
as the egg, is asked once after a start, and **what is built counts**:

| On disk | After the start |
|---|---|
| no record, or `spawned` 0 | step 2; a crystal that stands on its tower already is not doubled |
| `spawned` 1, `killed` 0, the portal closed | step 3; the dragon goes on by its groups, or on dying from its `DeathTime` |
| `killed` 0, the portal open | the kill was not recorded: `killed` and `killed_before` are set, the next gateway struck off if it stands, else opened; no second egg, and its dragon is removed |
| `killed` 1, no respawn, the portal closed | the outcome was not saved: portal and gateways are written again, and the egg if this was the first kill (19 gateways left) |
| `respawning` 1 | the respawn starts over from its first tick if its crystals still stand (measured), else the portal opens |

Why the portal and not the record: [decision 0132](../../../docs/decisions/0132-the-built-exit-portal-decides-after-a-crash.md).

## What it calls

`dragon::enter(world, dragon, Stage)`, `dragon::FIRST_EXPERIENCE` and `LATER_EXPERIENCE`; `spawn_mob`; `explosion::explode`. The boss bar needs no
call: every player in the End is sent the dragon.

For the lanes of portals and crossing: `fight::exit_portal(world)` is where the exit portal is and whether it is open. A gateway is opened as its
blocks only; its exit is theirs to choose.

## Tests

1. The measured records decode and encode to the same bytes; another version, an unknown field and a wrong gateway are refused.
2. Towers and gateways of the four measured seeds, and the blocks of the portal and the cages, against the fixtures.
3. A first arrival: one dragon at (0, 128, 0), ten crystals, a closed portal; a second player changes nothing. No crystals without
   `doMobSpawning`, nothing at all without the mob event.
4. The death: the portal of the fixture, the egg once in two fights, the first gateway of seed 12345 at (91, 75, -29), 12,000 then 500; by `/kill`
   and by a blow, each against its capture.
5. Another dragon's death opens nothing.
6. Four crystals bring a dragon back, tick by tick as recorded; three do not, nor four while the last one still fades; destroying one stops it,
   however often it is tried.
7. A stop and a start in each row of the table above, ending in one dragon or an open portal, never both and never none.
