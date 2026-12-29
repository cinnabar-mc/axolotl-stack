// Mobs of our own with a `minecraft:timer`, and a copper golem, saved into a structure while the timer runs; the structure is loaded soon, and again after the timer was due.
// `MODE=young` loads the same structure, saved at tick 1500 of an older world, near the start of a fresh one (`timers.py`). A row `up` is the timer's event: [kind, place, how often so far].
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const YOUNG = shared.mode === 'young';
const KINDS = ['once', 'loop', 'some'];
// Which row of mobs by its z: where they were summoned, and the loads.
const ROWS = YOUNG ? { 4: 'loaded at 60', 8: 'loaded at 600' } : { 0: 'the first', 4: 'loaded at 1520', 8: 'loaded at 2700' };
export const options = { players: [], settle: 20, first: [8, 8], areas: [[0, 0, 31, 31]], rules: ['domobspawning false'] };
export const scenarios = {};
const load = (z) => (c) => c.run(`structure load tech:half ${c.text([0, 0, z])}`);
const at = YOUNG
  ? { 60: load(4), 600: load(8) }
  : {
      1190: (c) => c.fill([8, 0, 0], [10, 2, 2], 'glass').set([9, 0, 1], 'air').set([9, 1, 1], 'air'),
      1200(c) {
        KINDS.forEach((kind, i) => c.run(`summon sweep:${kind} ${c.text([2 * i, 0, 0])}`));
        c.run(`summon copper_golem ${c.text([9, 0, 1])}`);
      },
      1500: (c) => c.run(`structure save tech:half ${c.text([0, 0, 0])} ${c.text([10, 2, 2])} true disk true`),
      1520: load(4),
      2700: load(8),
    };
scenarios.timers = {
  ticks: YOUNG ? 2800 : 4100,
  at: {
    0(c) {
      c.ups = {};
      world.afterEvents.dataDrivenEntityTrigger.subscribe((event) => {
        if (event.eventId !== 'sweep:up') return;
        const e = event.entity;
        const key = `${e.typeId.slice(6)} ${ROWS[Math.round(e.location.z - 0.5 - c.origin.z)] ?? 'elsewhere'}`;
        c.ups[key] = (c.ups[key] ?? 0) + 1;
        c.note('up', [key, c.ups[key]]);
      });
    },
    ...at,
  },
  each(c, t) {
    if (t % 20) return;
    for (const kind of [...KINDS, 'golem']) {
      const type = kind === 'golem' ? 'minecraft:copper_golem' : `sweep:${kind}`;
      c.change(kind, c.dimension.getEntities({ type }).length);
    }
  },
};
