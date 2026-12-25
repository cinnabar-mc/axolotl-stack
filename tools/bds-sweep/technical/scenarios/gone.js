// M5: which mobs are taken away far from the only player, and when: every kind that has a rule for it, some near, some
// where chance decides, some beyond its reach, each in a glass pen on a grid around a still creative player.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[0.5, -60, 0.5]], settle: 100, time: 'midnight', areas: [], rules: ['dofiretick false', 'mobgriefing false'] };
const { kinds, rings, ticks } = shared;
// Cells of a ring from its inner to its outer edge, four blocks apart, in an order of their own.
const spots = (from, to) => {
  const all = [];
  for (let x = -200; x <= 200; x += 4) for (let z = -200; z <= 200; z += 4) if (Math.hypot(x, z) >= from && Math.hypot(x, z) <= to) all.push([x, z]);
  return all.map((at, i) => [(i * 7919) % 10007, at]).sort((a, b) => a[0] - b[0]).map(([, at]) => at);
};
const plan = [];
for (const [from, to, each, wide] of rings) {
  const free = spots(from, to);
  // What wants a ring of its own (the fish) is named in `wide`.
  const list = kinds.filter((kind) => (wide ? wide.includes(kind) : true));
  for (let n = 0; n < each; n++) for (const kind of list) plan.push([kind, free.pop(), `${from} to ${to}`]);
}
const dead = new Set();
world.afterEvents.entityDie.subscribe(({ deadEntity }) => dead.add(deadEntity.id));
export const scenarios = {
  gone: {
    origin: [0, -60, 0],
    unloaded: true,
    ticks: ticks + 10,
    build(c) {
      c.run(`gamemode creative ${P}`, false);
      c.missing = plan.filter(([, at]) => !at || !c.block([at[0], 0, at[1]])).length;
      for (const [, at] of plan) {
        if (!at || !c.block([at[0], 0, at[1]])) continue;
        c.fill([at[0] - 1, 0, at[1] - 1], [at[0] + 1, 3, at[1] + 1], 'glass').fill([at[0], 0, at[1]], [at[0], 2, at[1]], 'air');
      }
    },
    at: {
      1: (c) => c.note('places not loaded', c.missing),
      2(c) {
        c.all = [];
        for (const [kind, at, ring] of plan) {
          if (!at || !c.block([at[0], 0, at[1]])) continue;
          const spot = c.at([at[0] + 0.5, 0, at[1] + 0.5]);
          let one = c.dimension.spawnEntity(`minecraft:${kind}`, spot);
          // Many a mob draws a thing that keeps it, or a rider: a plain one of a few.
          one.addEffect('resistance', 20000, { amplifier: 255, showParticles: false });
          one.addEffect('fire_resistance', 20000, { showParticles: false });
          c.all.push({ kind, ring, one, id: one.id, far: Math.hypot(at[0], at[1]), at });
        }
      },
    },
    each(c, t) {
      if (t < 3 || !c.all) return;
      for (const mob of c.all) {
        if (mob.over) continue;
        if (mob.one.isValid) {
          const { x, z } = mob.one.location;
          mob.far = Math.hypot(x - 0.5, z - 0.5);
          if (t === ticks) c.note(mob.kind, [mob.ring, Math.round(mob.far * 10) / 10, null]);
          continue;
        }
        mob.over = true;
        const others = c.dimension.getEntities({ location: c.at([mob.at[0] + 0.5, 0, mob.at[1] + 0.5]), maxDistance: 1.5, excludeTypes: ['minecraft:item', 'minecraft:xp_orb'] });
        c.note(mob.kind, [mob.ring, Math.round(mob.far * 10) / 10, t - 2, ...(dead.has(mob.id) ? ['died'] : others.length ? [`turned into ${others[0].typeId.slice(10)}`] : [])]);
      }
    },
  },
};
