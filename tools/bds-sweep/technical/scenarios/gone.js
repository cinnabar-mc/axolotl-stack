// M5: which mobs are taken away far from the only player, and when: every kind that has a rule for it, some near, some
// where chance decides, some beyond its reach, each in a glass pen on a grid around a still creative player.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[0.5, -60, 0.5]], settle: 100, time: 'midnight', areas: [], rules: ['dofiretick false', 'mobgriefing false'] };
const { kinds, rings, ticks, ways } = shared;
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
  for (let n = 0; n < each; n++) for (const kind of list) for (const way of ways) plan.push([kind, free.pop(), `${from} to ${to}`, way]);
}
const A_TICK = 4;
const START = Math.ceil(plan.length / A_TICK) + 1;
const dead = new Set();
world.afterEvents.entityDie.subscribe(({ deadEntity }) => dead.add(deadEntity.id));
export const scenarios = {
  gone: {
    origin: [0, -60, 0],
    unloaded: true,
    ticks: ticks + START + 10,
    build(c) {
      c.run(`gamemode creative ${P}`, false);
      c.missing = 0;
      c.all = [];
    },
    at: {
      [START]: (c) => c.note('places not loaded', c.missing),
    },
    each(c, t) {
      // A few pens a tick: a client leaves when too much comes at once.
      for (const [kind, at, ring, way] of t < START ? plan.slice(t * A_TICK, (t + 1) * A_TICK) : []) {
        let loaded = !!at;
        for (const [x, z] of [[-1, -1], [-1, 1], [1, -1], [1, 1]]) loaded &&= !!c.block([at[0] + x, 0, at[1] + z]);
        if (!loaded) {
          c.missing += 1;
          continue;
        }
        c.fill([at[0] - 1, 0, at[1] - 1], [at[0] + 1, 3, at[1] + 1], 'glass').fill([at[0], 0, at[1]], [at[0], 2, at[1]], 'air');
        const one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([at[0] + 0.5, 0, at[1] + 0.5]));
        if (way !== 'hurt') one.addEffect('resistance', 20000, { amplifier: 255, showParticles: false });
        one.addEffect('fire_resistance', 20000, { showParticles: false });
        c.all.push({ way, kind: way ? `${kind}, ${way}` : kind, ring, one, id: one.id, far: Math.hypot(at[0], at[1]), at, since: t });
      }
      for (const mob of c.all) {
        if (mob.over || t === mob.since) continue;
        if (mob.one.isValid) {
          const { x, z } = mob.one.location;
          mob.far = Math.hypot(x - 0.5, z - 0.5);
          // Does a blow, or one that costs nothing, start its idle time anew?
          if (mob.way?.startsWith('hurt') && (t - mob.since) % 100 === 0) {
            mob.one.applyDamage(1);
            if (mob.way === 'hurt') mob.one.getComponent('minecraft:health').resetToMaxValue();
          }
          if (t - mob.since === ticks) c.note(mob.kind, [mob.ring, Math.round(mob.far * 10) / 10, null]);
          if (t - mob.since >= ticks) mob.over = true;
          continue;
        }
        mob.over = true;
        const others = c.dimension.getEntities({ location: c.at([mob.at[0] + 0.5, 0, mob.at[1] + 0.5]), maxDistance: 1.5, excludeTypes: ['minecraft:item', 'minecraft:xp_orb'] });
        c.note(mob.kind, [mob.ring, Math.round(mob.far * 10) / 10, t - mob.since, ...(dead.has(mob.id) ? ['died'] : others.length ? [`turned into ${others[0].typeId.slice(10)}`] : [])]);
      }
    },
  },
};
