// M2, F2 of the review: how often each mob leaves each thing when a player's blow kills it: `kills` of every kind, one every two ticks for
// each of eight players. The loot falls with the blow, so nobody waits for the body to go.
import { PLACES, PLAYERS, options as eight, ready } from './clicks.js';
import { shared } from './shared.js';

export const options = { ...eight, time: 'midnight', rules: ['keepinventory true', 'naturalregeneration false', 'mobgriefing false'] };
const { kinds, kills } = shared;
const own = PLAYERS.map((_, i) => kinds.filter((_, n) => n % PLAYERS.length === i));
const LENGTH = kills * 2 + 2;
const near = (c) => c.dimension.getEntities({ location: c.at([0.5, 0, 0.5]), maxDistance: 8, excludeTypes: ['minecraft:player'] });
export const scenarios = Object.fromEntries(PLAYERS.map((player, i) => [`drops ${i}`, {
  origin: [PLACES[i][0], -60, PLACES[i][1]],
  ticks: own[i].length * LENGTH + 5,
  build: (c) => ready(c, player),
  each(c, t) {
    const kind = own[i][Math.floor(t / LENGTH)];
    if (!kind) return;
    const k = t % LENGTH;
    if (k === 0) c.sum = { killed: 0, lived: 0, items: {} };
    if (k % 2 === 0) {
      const lie = near(c);
      if (k > 0) {
        // Stack by stack of one kill, equal ones added up.
        const left = {};
        for (const one of lie.filter((e) => e.typeId === 'minecraft:item')) {
          const { typeId, amount } = one.getComponent('minecraft:item').itemStack;
          left[typeId.slice(10)] = (left[typeId.slice(10)] ?? 0) + amount;
        }
        for (const [item, many] of Object.entries(left)) ((c.sum.items[item] ??= {})[many] ??= 0), (c.sum.items[item][many] += 1);
      }
      lie.forEach((e) => e.isValid && e.remove());
      if (k < kills * 2) {
        const { x, y, z } = c.at([0.5, 0, 3.5]);
        c.run(`summon ${kind} ${x} ${y} ${z}`);
      } else c.note(kind, c.sum);
    } else {
      const who = c.player(player);
      const all = near(c).filter((e) => e.typeId.startsWith(`minecraft:${kind}`));
      for (const one of all) for (let n = 0; n < 3 && one.isValid && one.getComponent('minecraft:health')?.currentValue > 0; n++) one.applyDamage(10000, { cause: 'entityAttack', damagingEntity: who });
      c.sum[all.some((one) => one.isValid && one.getComponent('minecraft:health')?.currentValue > 0) || !all.length ? 'lived' : 'killed'] += 1;
    }
  },
}]));
