// For #211: daylight that comes from the side: a stone hall 20 deep with one open side, and in it, block by block away from
// the opening, a daylight detector (its signal), wheat and a mushroom (whether they stay). At noon, for three heights.
import { shared } from './shared.js';

export const options = { spacing: 40, columns: 4, settle: 40, first: [24, 24], time: shared.time ?? 'noon' };
export const scenarios = {};
const DEEP = 20;
const SOWN = { wheat: ['farmland', 'wheat ["growth"=3]'], mushroom: ['stone', 'red_mushroom'], sapling: ['grass_block', 'oak_sapling'] };
for (const high of [1, 2, 4])
  for (const wide of [1, 7])
    scenarios[`an opening ${high} high and ${wide} wide`] = {
      ticks: 460,
      build(c) {
        const side = (wide - 1) / 2;
        c.fill([-side - 4, 0, 0], [side + 4, high + 3, DEEP + 3], 'stone').fill([-side, 0, 0], [side, high - 1, DEEP], 'air');
      },
      at: {
        10(c) {
          for (let z = 0; z <= DEEP; z++) c.run(`setblock ${c.text([0, 0, z])} daylight_detector`, false);
        },
        90(c) {
          c.note('signal', Array.from({ length: DEEP + 1 }, (_, z) => c.describe([0, 0, z]).match(/redstone_signal=(\d+)/)?.[1] ?? '?').join(' '));
          const block = c.block([0, 0, 3]);
          c.note('api', [typeof block.getLightLevel, typeof block.getSkyLightLevel]);
          if (block.getSkyLightLevel) c.note('sky light', Array.from({ length: DEEP + 1 }, (_, z) => c.block([0, 0, z]).getSkyLightLevel()));
        },
        ...Object.fromEntries(Object.entries(SOWN).flatMap(([name, [ground, plant]], i) => [
          [100 + i * 110, (c) => {
            for (let z = 0; z <= DEEP; z++) {
              c.run(`setblock ${c.text([0, 0, z])} air`, false);
              c.run(`setblock ${c.text([0, -1, z])} ${ground}`, false);
              c.run(`setblock ${c.text([0, 0, z])} ${plant}`, false);
            }
          }],
          [130 + i * 110, (c) => c.note(`${name} stands`, Array.from({ length: DEEP + 1 }, (_, z) => (c.describe([0, 0, z]).startsWith('air') ? '-' : '+')).join(''))],
          // A block that changes under each plant makes it look again.
          [135 + i * 110, (c) => c.run('gamerule randomtickspeed 400')],
          [195 + i * 110, (c) => (c.run('gamerule randomtickspeed 0'), c.note(`${name} after random ticks`, Array.from({ length: DEEP + 1 }, (_, z) => c.describe([0, 0, z]))))],
        ])),
      },
    };
