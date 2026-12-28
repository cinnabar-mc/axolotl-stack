// A bullet into an open red shulker with 0 to 7 others beside it, and with eight of them all at one distance, to the side or over and under it: is there one more, where, in what colour.
import { EYE, RULES, attempt, clean, loose, shulker, tick, vec, watch } from './shulkers.js';
export const options = { players: [EYE], stand: [[0.5, -60, 0.5, 0, 0]], settle: 60, time: 'midnight', areas: [[-80, -64, 79, 63]], rules: RULES };
const RING = [[2, 0], [-2, 0], [0, -2], [2, -2], [-2, -2], [2, 2], [-2, 2]];
const side = (d) => [-1, 0, 1, 2].flatMap((z) => [[d, 9, z], [-d, 9, z]]);
const over = (d) => [[0, 0], [1, 0], [0, 1], [1, 1]].flatMap(([x, z]) => [[x, 9 + d, z], [x, 9 - d, z]]);
const KINDS = { 0: [], ...Object.fromEntries([1, 2, 3, 4, 5, 6, 7].map((n) => [n, RING.slice(0, n).map(([x, z]) => [x, 9, z])])), ...Object.fromEntries([3, 4, 5, 6].map((d) => [`side ${d}`, side(d)])), 'over 3': over(3), 'over 6': over(6) };
const names = Object.keys(KINDS);
const ROUND = 26;
export const scenarios = {};
for (let i = 0; i < 6; i++) scenarios[`crowd ${i}`] = {
  origin: [(i % 3) * 26 - 26, -60, Math.floor(i / 3) * 28 - 14], ticks: 1405,
  build(c) { if (i === 0) { clean(c, 120); watch(c); } for (const y of [2, 5, 8, 11, 14, 17]) c.fill([-8, y, -6], [8, y, 6], 'stone'); },
  each(c, t) {
    if (i === 0) tick(c, t);
    const k = t % ROUND, kind = names[(Math.floor(t / ROUND) * 5 + i * 2) % names.length];
    const near = () => c.dimension.getEntities({ location: c.at([0.5, 9, 0.5]), maxDistance: 14, excludeTypes: ['minecraft:player'] });
    const all = () => near().filter((e) => e.typeId === 'minecraft:shulker');
    if (k === 0) {
      near().forEach((e) => e.remove());
      c.set([0, 11, 0], 'air');
      c.one = shulker(c, [0, 9, 0], 'minecraft:turn_red');
      c.others = KINDS[kind].map((at) => shulker(c, at));
      c.cow = c.dimension.spawnEntity('minecraft:cow', c.at([0.5, 9, 5.5]));
      c.cow.addEffect('slowness', 20000, { amplifier: 255 }); c.cow.addEffect('resistance', 20000, { amplifier: 4 });
    }
    if (k === 3) attempt(() => c.one.applyDamage(1, { cause: 'entityAttack', damagingEntity: c.cow }));
    if (k === 15) {
      c.home = c.one.location; c.known = new Set(all().map((e) => e.id)); c.n = c.known.size;
      c.health = c.one.getComponent('minecraft:health').currentValue; c.hit = undefined;
      c.shot = loose(c, 'shulker_bullet', [0.5, 10.25, 0.5]);
    }
    if (k > 15 && !c.hit) { const lost = c.health - c.one.getComponent('minecraft:health').currentValue; if (lost > 0) c.hit = [k - 15, lost]; }
    if (k === ROUND - 1) c.note('crowd', [kind, c.n, c.hit ?? 'not hit', vec(c.one.location, c.home), all().filter((e) => !c.known.has(e.id)).map((e) => [...vec(e.location, c.home), attempt(() => e.getComponent('minecraft:variant')?.value) ?? null]), c.one.id]);
  },
};
// Alone on open ground, where five tries find a cell one time in four: does the copy ask for one?
for (let i = 0; i < 4; i++) scenarios[`open ground ${i}`] = {
  origin: [i * 22 - 33, -60, 44], ticks: 1405,
  each(c, t) {
    const k = t % ROUND;
    const near = () => c.dimension.getEntities({ location: c.at([0.5, 0, 0.5]), maxDistance: 13.5, excludeTypes: ['minecraft:player'] });
    const all = () => near().filter((e) => e.typeId === 'minecraft:shulker');
    if (k === 0) { near().forEach((e) => e.remove()); c.one = shulker(c, [0, 0, 0], 'minecraft:turn_red'); c.cow = c.dimension.spawnEntity('minecraft:cow', c.at([0.5, 0, 5.5])); c.cow.addEffect('slowness', 20000, { amplifier: 255 }); c.cow.addEffect('resistance', 20000, { amplifier: 4 }); }
    if (k === 3) attempt(() => c.one.applyDamage(1, { cause: 'entityAttack', damagingEntity: c.cow }));
    if (k === 15) { c.home = c.one.location; c.known = new Set(all().map((e) => e.id)); c.health = c.one.getComponent('minecraft:health').currentValue; c.hit = undefined; c.shot = loose(c, 'shulker_bullet', [0.5, 1.25, 0.5]); }
    if (k > 15 && !c.hit) { const lost = c.health - c.one.getComponent('minecraft:health').currentValue; if (lost > 0) c.hit = [k - 15, lost]; }
    if (k === ROUND - 1) c.note('crowd', ['ground', 1, c.hit ?? 'not hit', vec(c.one.location, c.home), all().filter((e) => !c.known.has(e.id)).map((e) => vec(e.location, c.home)), c.one.id]);
  },
};
