# Script scenarios on BDS, many at once

Drop a JavaScript file into `scenarios/`, get JSON of what BDS 1.26.71 did, tick by tick. Every scenario has a walled
arena of its own and all of them play side by side in one BDS. Players are `SimulatedPlayer`s: no client is needed.
Only Mojang's public script API (`@minecraft/server`, `@minecraft/server-gametest`) and commands are used.

```sh
SLOT="--slot C:/Users/you/bds/slotN-1.26.71 --port 19260"      # your own slot, or BDS_RUNTIME and BDS_PORT
python tools/bds-gametest/harness.py $SLOT run fights mounts   # scenarios/fights.js and scenarios/mounts.js
python tools/bds-gametest/harness.py $SLOT run fights --only 'guardian on player Hard'
python tools/bds-gametest/harness.py show RESULT.json 'guardian' --fields hp,target,pos --every 10
python tools/bds-gametest/versions.py $SLOT                    # which module versions a BDS loads
python -m unittest discover -s tools/bds-gametest              # the runner itself, without a BDS
```

`run` ends with 1 and a `!` line when an arena had an error or did not end, a script threw, BDS or the observer
stopped, or `--timeout` passed. The result and BDS's log are written to `<slot>/captures/<version>/gametest/` in
those cases too: look at `complete` before you use one. Scenario files of one run need different names.

## What BDS needs (measured on 1.26.71, `versions.py`)

| | |
|---|---|
| `@minecraft/server` | loads: `1.19.0`, `2.0.0`, `2.8.0` to `2.12.0`; `2.13.0-beta` and `beta` (the same) with the experiment. Refused: `2.13.0`, `2.14.0`, `2.12.0-beta`, `2.14.0-beta` |
| `@minecraft/server-gametest` | only `1.0.0-beta` or `beta`, always with the experiment; beside `@minecraft/server` `2.0.0`, `2.12.0`, `2.13.0-beta` or `beta`. Refused: `0.1.0`, `1.0.0`, `0.1.0-beta`, `1.1.0-beta` |
| Experiment | "Beta APIs", in `level.dat`: `experiments { gametest: 1, experiments_ever_used: 1, saved_with_toggled_experiments: 1 }`. A `level.dat` with little more than that is enough, BDS writes the rest. No server property does it |
| Modules allowed | `config/default/permissions.json` as shipped already lists both |
| Without a client | everything works: `worldLoad`, `system.runInterval`, ticking areas, `spawnSimulatedPlayer`, and `gametest run NAME` typed on the console |

The harness calls `spawnSimulatedPlayer` itself and not `/gametest`: no structure files, no test grid, a place per arena.
Type definitions: npm, `@minecraft/server@2.13.0-beta.1.26.71-stable`, `@minecraft/server-gametest@1.0.0-beta.1.26.71-stable`.

The slot is a copy of the server folder ([Parallel slots](../bds-sweep/README.md#parallel-slots)). A run makes the world
`bds-gametest` with the pack in it, starts BDS below normal priority with view distance 5, signaling on 127.0.0.1, offline and
without LAN visibility, types `stop`, removes the world and puts back `server.properties` and the small files BDS rewrote.
NetherNet's UDP ports open on the machine's own addresses and no property changes that. One run per slot at a time:
while another BDS has the slot or its port, a run is refused before it touches either. A BDS that does not start is cleaned up after
like any other.

## A scenario

```js
// scenarios/creepers.js
export const scenarios = {
  'creeper at 2 blocks': {
    repeat: 10,                             // ten arenas, for what is drawn
    difficulty: 'Hard',                     // of the world, as are `time` and `rules`: arenas that agree play together
    rules: { naturalRegeneration: false },
    build: (a) => a.fill([4, 0, 0], [4, 2, 15], 'stone'),
    run: async (a) => {                     // [0, 0, 0] is the first air over the floor, in a corner
      const player = a.player([8, 0, 4]);
      const creeper = a.spawn('creeper', [8, 0, 6], { label: 'creeper' });
      await a.until(() => !creeper.isValid, 100);
      a.note('creeper gone');
    },
  },
};
```

Other keys: `ticks` (fixed length; without it the arena ends with `run`), `size` (default `[16, 8, 16]`), `walls: false`,
`blocks: [low, high]` (record every block of that box), `dimension` (below), `each(a)` (every tick).
Helpers (`pack/arena.js`): `spawn`, `grown` (again until it is no baby), `player`, `hold`, `wear`, `item`
(with enchantments), `set`, `fill`, `run` (a command), `wait`, `until`, `note`, `check`, `carried`.

| `dimension` | World height of `[0, 0, 0]` | The arena |
|---|---|---|
| `overworld` (default) | -60 | on the grass of the flat world |
| `nether` | 64 | room cut into the terrain: stone floor, air, barrier walls and lid. `size` up to 62 high |
| `the_end` | 64 | the same. `size` up to 190 high |

With `walls: false` the room in the Nether and the End has no lid either, and lava may run in. Neither dimension has been played
on a BDS yet: arenas start near x 0, z 0, so in the End look out for the dragon.

The whole result has `complete` (every planned arena played to its end), `planned` (the arenas `--only` left, null when the
scripts did not get that far), `failed` (arena to its errors, `did not end` or `did not start`), `trouble` (script errors and what
ended the run early) and `arenas`. Per arena (`FILE NAME`, `FILE NAME@2` for repeats):

- `tracks[label][field] = [[tick, value], ...]`, a row only where the value changed; it holds until the next
  (`harness.value_at`). Fields: `type`, `here`, `pos` (in the arena), `vel`, `rot`, `hp`, `is` (on ground, in water, sneaking...),
  `fire`, `target`, `rides`, `item`, `effect NAME` (`[amplifier, ticks left]`). Block changes are the label `blocks`.
- `events = [[tick, name, fields], ...]`: hurt (damage, cause, by whom, with what), health changes, heals, deaths, spawns, removals,
  effects, the pack events of mobs, projectile hits, explosions, item use, blocks placed and broken (`pack/events.js`).
- `notes`, `errors`, `ticks`, `phase`.

Everything is read once per tick. An event stamped `t` is already in the readings of `t`; what `run` does after
`wait` at `t` shows in those of `t + 1`.

BDS keeps 300 chunks ticking for scripts. An arena up to 16 x 16 takes 9 of them, one of 32 x 32 takes 16; what does not fit plays in
the next wave. So keep arenas small and put scenarios that need the same difficulty and rules in one run.

## What a SimulatedPlayer can do (measured, `scenarios/player.js`, `scenarios/mounts.js`)

| Works | |
|---|---|
| Walk, sprint, jump, look, find a way | `move` 4.06 blocks in 20 ticks from standing, sprinting 5.28; `jump` 1.2522 high; `navigateToLocation` around a wall |
| Swim, glide, fly, die, respawn | |
| Melee | `attackEntity`, `attack`; in the fall it is a critical hit (iron sword on a cow 7, falling 10.5) |
| Bow, milk, food, saddle, harness | `useItemInSlot`, then `stopUsingItem` for the bow; `interactWithEntity` with the saddle in the hand |
| Shield | by `isSneaking = true` (no damage in 6 of 6 arrow hits) |
| Blocks | place, break in the time of the tool, pull a lever |
| Be a target | mobs hunt it, and it takes damage and effects |
| **Steer a mount** | `moveRelative` or `move` while riding moves horse, donkey, skeleton horse, camel, happy ghast and nautilus; the rider's look turns them. Pig and strider walk by themselves while the rider holds the stick, and follow its look. The same mounts under a rider who does nothing stay where they are |

| Does not work | |
|---|---|
| Steer a boat or a minecart | no order moves it. A llama is not steered either |
| Make a mount jump | `jump()` answers true, but called once or every tick for a second, the mount stays down |
| Sneak slowly | with `isSneaking` it is shown sneaking but walks as fast as before |
| Get off by sneaking | `rideable.ejectRider` does it |
| Raise a shield by using it | `useItemInSlot` answers true and the arrows hurt (4 of 4 arrow hits) |
| `inputInfo.getMovementVector()` | always 0, 0 |

Things that spoil a scenario quietly:

- `attackEntity` ignores distance and walls (it hit at 8 blocks and through stone). `attack()` obeys the reach: look first.
- `lookAtEntity` aims low: a full bow shot at a cow 8 blocks away hit the ground. Use `lookAtLocation` at its body.
- `move`'s third argument did not slow it (0.3 and 1 go equally far).
- `spawnSimulatedPlayer` drops the fraction of the place: asked for 6.5 it stands at 6. `a.player` moves it to the middle.
- Mobs have no `equippable` component: `a.wear` dresses them with `/replaceitem`, so in plain items only.
- An enderman's anger ends after 25 seconds. Count only the ticks with a `target`.
- A run with more than one wave now and then stands still between two of them until `--timeout` (2 of 15 runs). What was
  played is written; play the rest with `--only`.
- A mob far from every player is gone within a tick unless it is persistent. `a.spawn` makes it so; with
  `initialPersistence: false` put a player near.
- What a mob is born as is drawn: a baby horse has no tame or ride component. Use `a.grown`.
- With a glass wall between them, no guardian hurt the player in 420 ticks; in open water all did.

## When to record packets too

| Question | Tool |
|---|---|
| Health, damage and causes, effects, timing of attacks, paths, targets, spawns, blocks, difficulty | this one |
| Contraptions, redstone, restarts | `tools/bds-sweep/technical.py` |
| Exact packets and their order, actor flags and data, sounds, particles, boss bars, what a client is corrected to, boat steering | `tools/bds-sweep` |

Both at once: `run FILE --only ONE_ARENA --observer PATH/bds-sweep-client.exe` logs one recording client in over NetherNet before
the play. `a.observer([x, y, z])` brings it to the arena as a spectator, `a.mark('text')` leaves a line in its capture. The packets are in
the folder named like the result, `packets.jsonl`. If the client ends before the run does, the run stops. Play one arena at a time with it: there is one observer.

## Monsters

`scenarios/monster_*.js` are the runs behind [the note on monsters](../../docs/research/monsters-bds-1.26.71.md).
`monsters_fixture.py NAME RESULT.json ...` makes the fixtures of unastar's tests out of their results.

## First results (BDS 1.26.71, 2026-12-26)

`run fights mounts player`: **72 arenas, 16,888 arena ticks (14 minutes one after the other) in 83.5 s**, start and stop included
(3.3 s and 0.5 s), on a machine that ran other servers. `run fights` alone: 25 arenas in 49.3 s. A start took 3 to 28 s,
by load.

| Scenario | Seen, in both runs |
|---|---|
| Beam on a player, Easy / Normal / Hard (3 arenas each) | guardian 4 / 6 / 9, elder guardian 5 / 8 / 12, all `entityAttack`; `magic` 0 in the same tick. The pack's 6 and 8 are the whole damage |
| Shulker, player 9 blocks away | bullets at ticks 48, 93, 138 to 140, 191 to 194 of the arena; 4 damage each on Normal, levitation 200 ticks |
| Evoker 2 blocks away | first fangs at tick 21, the next attack at 161; 6 `magic`, once per attack |
| Wither rose | 1 `wither` damage every 10 ticks on player, skeleton and cow; nothing on a wither skeleton |
