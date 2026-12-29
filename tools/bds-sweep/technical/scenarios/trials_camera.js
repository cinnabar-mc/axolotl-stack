// B3: through which blocks a creaking feels a look (`collision_for_camera`): a column of each block, as it is placed by command and
// turned a quarter where it has a direction, in the only way between a player and a creaking.
import { BlockPermutation } from '@minecraft/server';
import { shared } from './shared.js';
import { PLAYERS, SPOTS, attempt, hold, options as four, place, stand, sweep } from './trials.js';

export const options = { ...four, rules: [...four.rules, 'dotiledrops false', 'tntexplodes false', 'respawnblocksexplode false'] };
const SKIP = /air$|portal|piston_arm|moving_block|element_|hard_|chemistry|_command_block|structure_block|jigsaw|client_request|info_update|reserved|unknown|border_block|allow|deny|test_|camera|underwater_t|colored_torch|_double_slab$/;
// Not alike from all sides.
const THIN = /door|gate|anvil|grindstone|lectern|hopper|chain|rod$|bell|campfire|skull|head$|stairs$|shelf|piston|coral_fan|sign|banner|bed$/;
const TURNS = ['minecraft:cardinal_direction', 'direction', 'facing_direction', 'minecraft:facing_direction', 'pillar_axis', 'weirdo_direction'];
// Its states can only be asked once the world runs: `way` 0 is the block as it comes, 1 turned a quarter, 2 open.
const turned = (id, way) => {
  const base = attempt(() => BlockPermutation.resolve(id));
  if (!base || !way) return base;
  const states = base.getAllStates();
  if (way === 2) return 'open_bit' in states ? base.withState('open_bit', true) : undefined;
  const turn = TURNS.find((name) => name in states);
  const other = { 'minecraft:cardinal_direction': 'west', pillar_axis: 'z', 'minecraft:facing_direction': 'west', facing_direction: 4 }[turn] ?? 1;
  return turn && attempt(() => base.withState(turn, other));
};
const cases = shared.blocks.filter((name) => !SKIP.test(name)).flatMap((name) => (THIN.test(name) ? [0, 1, 2] : [0]).map((way) => [name, way]));
const ONE = 9;
export const scenarios = {};
PLAYERS.forEach((player, i) => {
  const own = cases.filter((_, n) => n % 4 === i);
  scenarios[`camera ${i}`] = {
    origin: [SPOTS[i][0], -60, SPOTS[i][1]],
    ticks: 20 + own.length * ONE + 5,
    over: (c) => c.next >= own.length,
    build(c) {
      sweep(c);
      stand(c, player);
      // Blinkers: only the column between them is open to the look.
      c.fill([-3, -1, 3], [3, -1, 3], 'stone');
    },
    each(c, t) {
      if (t === 2) {
        c.one = c.dimension.spawnEntity('minecraft:creaking', c.at([0.5, 0, 4.5]));
        hold(c.one);
        c.seen = {};
      }
      if (t < 20) return;
      // What a block has no state for costs no time.
      c.next ??= 0;
      if ((t - 20) % ONE === 0) while (c.next < own.length && !(c.block3 = turned(`minecraft:${own[c.next][0]}`, own[c.next][1]))) c.next++;
      const k = (t - 20) % ONE;
      if (c.next >= own.length) return;
      const [name, way] = own[c.next];
      const block = c.block3;
      if (k === 0) {
        if (!c.one.isValid) c.one = c.dimension.spawnEntity('minecraft:creaking', c.at([0.5, 0, 4.5])), hold(c.one);
        place(c, player, [0.5, 0, 0.5]);
        c.one.teleport({ x: c.origin.x + 0.5, y: c.origin.y, z: c.origin.z + 5.5 });
        for (let y = 0; y < 4; y++) attempt(() => c.block([0, y, 3]).setPermutation(block));
      }
      if (k === ONE - 2) {
        const there = [0, 1, 2].every((y) => attempt(() => c.block([0, y, 3]).typeId) === `minecraft:${name}`);
        c.note(name, [way, there ? 1 : 0, { neutral: 'N', hostile_observed: 'o', hostile_unobserved: 'u' }[c.one.isValid ? c.one.getProperty('minecraft:creaking_state') : 'x'] ?? 'x']);
        c.fill([-1, 0, 1], [1, 5, 4], 'air');
      }
      if (k === ONE - 1) c.next++;
    },
  };
});
