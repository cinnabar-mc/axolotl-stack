// Villagers: how far away one takes a job site and a bed. One villager a cell, held still for the first
// JOB_BY ticks of a day, with a bed and a fletching table: one beside it, the other `d` blocks east, or `h` up or
// down a stair. Its profession shows the job; let go at midnight, the place it lies down shows the bed.
import { shared } from './shared.js';

const JOB_BY = 900;
const NIGHT = 900;
export const options = { areas: [], settle: 5, rules: ['dodaylightcycle false'] };
export const scenarios = {};

const bed = (c, [x, y, z]) => {
  c.set([x, y, z], 'bed', { direction: 3, head_piece_bit: false, occupied_bit: false });
  c.set([x + 1, y, z], 'bed', { direction: 3, head_piece_bit: true, occupied_bit: false });
  c.set([x, y, z], 'bed', { direction: 3, head_piece_bit: false, occupied_bit: false });
};
// A stair from the floor at x = 1 up to `h` at x = h.
const stair = (c, h) => {
  for (let i = 1; i <= h; i++) c.fill([i, 0, -1], [i, i - 1, 1], 'stone');
  c.fill([h + 1, 0, -2], [h + 5, h - 1, 2], 'stone');
};
const cases = [];
for (const d of [15, 16, 17, 33, 49]) cases.push([`job ${d} away`, { job: [d, 0, 0] }], [`bed ${d} away`, { bed: [d, 0, 0] }]);
for (const h of [3, 4, 5, 6])
  for (const what of ['job', 'bed']) {
    cases.push([`${what} ${h} up`, { h, [what]: [h + 3, h, 0], other: [-3, 0, 0], from: [0, 0, 0] }]);
    cases.push([`${what} ${h} down`, { h, [what]: [-3, 0, 0], other: [h + 4, h, 2], from: [h + 2, h, 0] }]);
  }
cases.push(['a job, no bed', { bed: null }], ['a bed, no job', { job: null }], ['two villagers, one bed', { two: true }], ['both beside it', {}]);

const chosen = cases.slice(...shared.part);
chosen.forEach(([name, { h, two, from = [0, 0, 0], other, ...spots }], i) => {
  const job = 'job' in spots ? spots.job : other ?? [0, 0, 3];
  const sleep = 'bed' in spots ? spots.bed : other ?? [0, 0, -3];
  const origin = [(i >> 1) * 320 + 40, -60, 24 + (i % 2) * 112];
  scenarios[name] = {
    origin,
    unloaded: true,
    ticks: 60 + JOB_BY + NIGHT,
    at: {
      0: (c) => i % 2 || c.run(`tickingarea add ${origin[0] - 24} 0 0 ${origin[0] + 71} 0 159 v${i} true`),
      50(c) {
        if (h) stair(c, h);
        if (job) c.set(job, 'fletching_table');
        if (sleep) bed(c, sleep);
        c.summon('villager', from, '0 0 minecraft:ageable_grow_up');
        if (two) c.summon('villager', [from[0], from[1], from[2] + 1], '0 0 minecraft:ageable_grow_up');
      },
      52(c) {
        c.all = c.entities([[-8, 0, -8], [60, 12, 8]]).filter((e) => e.typeId === 'minecraft:villager_v2');
        c.all.forEach((e) => e.addEffect('slowness', JOB_BY + 8, { amplifier: 254, showParticles: false }));
      },
      [60 + JOB_BY]: (c) => i === 0 && c.run('time set midnight'),
    },
    each(c, t) {
      if (t < 52) return;
      c.all.forEach((e, n) => {
        if (!e.isValid) return c.change(`villager ${n}`, 'gone');
        c.change(`profession ${n}`, e.getComponent('minecraft:variant')?.value ?? 0);
        const { x, y, z } = e.location;
        const at = [x - c.origin.x, y - c.origin.y, z - c.origin.z].map((v) => Math.round(v * 10) / 10);
        if (t % 100 === 0) c.change(`at ${n}`, at);
      });
    },
  };
});
