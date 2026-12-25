// L3: hopper lines, minecarts, items and a flying machine that cross from chunks that tick into chunks that
// are loaded but do not tick (a player's simulation distance), and into unloaded ones (a ticking area's edge).
// The border is at x = 16 of the cell; the far side joins in again 250 ticks later.
import { flyer, start } from './machines.js';

const GO = 100;
const JOIN = GO + 250;
export const options = { players: ['BDSSweep'], stand: [[80, -60, 8]], settle: 5 };
export const scenarios = {};
const common = {
  unloaded: true,
  ticks: JOIN + 220,
  watch: GO - 5,
  build() {},
  entities: [[0, 0, 0], [60, 12, 15]],
  states: ['powered_bit'],
  containers: Object.fromEntries([...Array(18)].map((_, i) => [`line${i + 7}`, [i + 7, 0, 2]])),
};
const place = (c) => {
  // Hoppers from 8 to 23 into a chest at 24, a chest over the first.
  for (let x = 8; x < 24; x++) c.set([x, 0, 2], 'hopper', { facing_direction: 5 });
  c.set([24, 0, 2], 'chest');
  c.fill([0, 0, 5], [40, 0, 5], 'rail ["rail_direction"=1]');
  c.set([0, 0, 5], 'stone');
  for (const x of [1, 4, 7, 10, 13, 18, 22, 26, 30]) (c.set([x, -1, 5], 'redstone_block'), c.set([x, 0, 5], 'golden_rail', { rail_direction: 1, rail_data_bit: true }));
  flyer(c, 'east', [3, 8, 9]);
};
const go = (c) => {
  c.put([8, 0, 2], 0, 'stone', 5);
  c.summon('minecart', [1, 0, 5]);
  start(c, 'east', [3, 8, 9]);
  c.thrown = c.drop([13, 3, 13], 'stone', 1, { x: 0.35, y: 0.3, z: 0 });
};
const each = (c, t) => {
  if (t < GO - 5) return;
  const line = [];
  for (let x = 0; x < 40; x++) line.push(...[8, 9].map((y) => c.describe([x, y, 9]).replace(/\[.*/, '')));
  const letters = { air: '.', slime: 'S', piston: 'P', sticky_piston: 'Q', observer: 'O', moving_block: 'm', stone: '#', unloaded: '~',
    piston_arm_collision: '-', sticky_piston_arm_collision: '=' };
  c.change('flyer', [0, 1].map((u) => line.filter((_, i) => i % 2 === u).map((name) => letters[name] ?? '?').join('')).join(' '));
};
scenarios.player = {
  ...common,
  origin: [64, -60, 0],
  each,
  at: { 40: place, [GO - 30]: (c) => c.run('tp BDSSweep 8 -60 8'), [GO]: go, [JOIN]: (c) => c.run('tp BDSSweep 80 -60 8') },
};
scenarios.area = {
  ...common,
  origin: [64, -60, 1008],
  each,
  at: {
    0: (c) => (c.run('tickingarea add 32 0 1008 79 0 1023 near true'), c.run('tickingarea add 80 0 1008 143 0 1023 far true')),
    40: place,
    [GO - 40]: (c) => c.run('tickingarea remove far'),
    [GO]: go,
    [JOIN]: (c) => c.run('tickingarea add 80 0 1008 143 0 1023 far true'),
  },
};
