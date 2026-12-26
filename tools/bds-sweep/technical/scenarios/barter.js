// M8: piglins and gold, in the Nether, where they stay piglins: what comes back for an ingot and how long it takes, what a
// hurt one, a young one and one with full hands does with it, and which other gold they take.
import { ItemStack } from '@minecraft/server';
import { shared } from './shared.js';

export const options = { settle: 100, areas: [], rules: ['dofiretick false', 'mobgriefing true'] };
export const scenarios = {};
const LENGTH = 200;
const START = 300;
const grown = (c, baby) => {
  for (let i = 0; i < 200; i++) {
    const one = c.dimension.spawnEntity('minecraft:piglin', c.at([0.5, 0, 0.5]), baby ? { spawnEvent: 'minecraft:entity_born' } : undefined);
    if (one.hasComponent('minecraft:is_baby') === baby) return one;
    one.remove();
  }
  return undefined;
};
const held = (c, item, slot) => {
  try {
    return c.dimension.runCommand(`testfor @e[tag=asked,hasitem={item=${item},location=${slot}}]`).successCount > 0;
  } catch (error) {
    return false;
  }
};
const cell = (name, item, act, baby = false, early = undefined) => {
  const n = Object.keys(scenarios).length;
  scenarios[name] = {
    dimension: 'nether',
    unloaded: true,
    origin: [8 + 6 * (n % 16), 100, 8 + 6 * Math.floor(n / 16)],
    ticks: START + LENGTH * shared.rounds + 10,
    each(c, tick) {
      // The area in the Nether loads in its own time.
      const t = tick - START;
      if (t === -20) c.fill([-2, -1, -2], [2, 4, 2], 'glass').fill([-1, 0, -1], [1, 3, 1], 'air');
      if (t < 0) return;
      const k = t % LENGTH;
      if (k === 2) {
        c.entities([[-1, 0, -1], [1, 3, 1]]).forEach((e) => e.remove());
        c.one = grown(c, baby);
        c.one?.addTag('asked');
        c.began = undefined;
      }
      if (!c.one?.isValid) return;
      early?.(c, c.one, k);
      if (k === 12) c.gold = c.dimension.spawnItem(new ItemStack(`minecraft:${item}`, 1), c.at([0.5, 0.5, 0.5]));
      if (k > 12) {
        if (!c.began && !c.gold.isValid) {
          c.began = k;
          c.note('takes', k - 12);
          act?.(c, c.one);
        }
        const back = c.entities([[-1, 0, -1], [1, 3, 1]]).filter((e) => e.typeId === 'minecraft:item' && e.id !== c.gold.id);
        if (back.length) {
          c.note('gives', [c.began ? k - c.began : null, back.map((e) => c.stackOf(e))]);
          back.forEach((e) => e.remove());
        }
      }
      if (k === 30) c.note('holds', ['slot.weapon.mainhand', 'slot.weapon.offhand'].filter((slot) => held(c, item, slot)));
      if (k === LENGTH - 1) c.note('end', [c.gold.isValid ? 'lies there' : 'taken', c.one.isValid]);
    },
  };
};
for (let i = 0; i < shared.traders; i++) cell(`gold ingot, ${i}`, 'gold_ingot');
for (const item of ['gold_block', 'gold_nugget', 'raw_gold', 'golden_apple', 'golden_carrot', 'golden_helmet', 'golden_sword', 'clock', 'gilded_blackstone', 'iron_ingot', 'porkchop', 'bell']) cell(item, item);
cell('gold ingot, a young one', 'gold_ingot', undefined, true);
cell('gold ingot, hurt while it looks', 'gold_ingot', (c, e) => e.applyDamage(1));
// Hurt by somebody, which is another matter than hurt by nobody: a cow outside its cell.
const struck = (c, e) => {
  const cow = c.dimension.spawnEntity('minecraft:cow', c.at([0.5, 5, 0.5]));
  c.note('struck', e.applyDamage(1, { cause: 'entityAttack', damagingEntity: cow }));
  cow.remove();
};
for (const again of [0, 1, 2]) {
  cell(`gold ingot, struck as it takes it, ${again}`, 'gold_ingot', struck);
  cell(`gold ingot, struck 60 ticks into it, ${again}`, 'gold_ingot', undefined, false, (c, e, k) => k === 73 && struck(c, e));
  cell(`gold ingot, struck before, ${again}`, 'gold_ingot', undefined, false, (c, e, k) => k === 8 && struck(c, e));
  cell(`gold ingot, hurt by nobody before, ${again}`, 'gold_ingot', undefined, false, (c, e, k) => k === 8 && e.applyDamage(1));
}
