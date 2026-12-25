// T2, B9: in which order things move within a tick. Arrows let go at the same height land in the same tick, and the hits come in
// the order they moved; lit TNT made in one tick blows up in one tick, in the order it ticked. Made in one chunk, in four in
// turn, and made in one chunk and moved into another in the other order. Nothing is taken away between two rounds, for what is
// made next takes the place of what went (`one chunk, the last ones removed` shows it).
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const ROUND = 40;
const ROUNDS = 8;
export const options = { settle: 40, players: shared.players, stand: [[40.5, -60, 40.5]], ...(shared.players.length ? {} : { areas: [[0, 0, 127, 127]] }) };
const hits = [];
const hit = ({ projectile }) => hits.push(projectile.id);
world.afterEvents.projectileHitBlock.subscribe(hit);
world.beforeEvents.explosion.subscribe((event) => {
  hits.push(event.source.id);
  event.cancel = true;
});
const up = (x, z, y = 6) => ({ x, y: -60 + y, z });
const make = (c, kind, at) => {
  const one = c.dimension.spawnEntity(`minecraft:${kind}`, at);
  one.clearVelocity();
  return one;
};
// Eight places in the order things are made there; not in the order of their coordinates.
const ONE = [[18, 20], [28, 18], [22, 28], [20, 24], [26, 26], [24, 19], [19, 27], [29, 22]].map(([x, z]) => [x + 0.5, z + 0.5]);
const FOUR = [[20, 20], [52, 20], [20, 52], [52, 52], [24, 24], [56, 24], [24, 56], [56, 56]].map(([x, z]) => [x + 0.5, z + 0.5]);
const KINDS = {
  'arrows in one chunk': (c) => ONE.map(([x, z]) => make(c, 'arrow', up(x, z))),
  'arrows in four chunks in turn': (c) => FOUR.map(([x, z]) => make(c, 'arrow', up(x, z))),
  // Made far up beside the chunk, then taken into it the other way round.
  'arrows made in one order, taken into the chunk in the other': (c) => {
    const made = ONE.map(([x, z]) => make(c, 'arrow', up(x + 48, z)));
    [...made].reverse().forEach((arrow, i) => arrow.teleport(up(...ONE[ONE.length - 1 - i])));
    return made;
  },
  'arrows in one chunk, the last ones removed': (c) => ONE.map(([x, z]) => make(c, 'arrow', up(x, z))),
  'snowballs in one chunk': (c) => ONE.map(([x, z]) => make(c, 'snowball', up(x, z))),
  'TNT in one chunk': (c) => ONE.map(([x, z]) => make(c, 'tnt', up(x, z, 0))),
  'TNT in four chunks in turn': (c) => FOUR.map(([x, z]) => make(c, 'tnt', up(x, z, 0))),
};
const names = Object.keys(KINDS);
const LONG = (name) => (name.startsWith('TNT') ? 100 : ROUND);
const plan = names.flatMap((name) => Array.from({ length: name.startsWith('TNT') ? 5 : ROUNDS }, (_, n) => [name, n, LONG(name)]));
let from = 0;
for (const row of plan) (row.push(from), (from += row[2]));
export const scenarios = {
  order: {
    origin: [0, -60, 0],
    ticks: from + 5,
    build() {},
    each(c, t) {
      const row = plan.findLast(([, , , start]) => start <= t);
      const [name, n, long, start] = row;
      if (t >= start + long) return;
      if (t === start) {
        hits.length = 0;
        c.made = KINDS[name](c).map((one) => one.id);
        c.seen = [];
      }
      if (hits.length) c.seen.push([t - start, hits.splice(0).map((id) => c.made.indexOf(id))]);
      if (t === start + long - 1) {
        c.note(name, c.seen);
        if (name.endsWith('removed')) for (const id of c.made) world.getEntity(id)?.remove();
      }
    },
  },
};
