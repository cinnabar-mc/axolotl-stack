// Villages as BDS keeps them, read out of the saved world at the end (`village_life.py`), and what they bring forth. MODE
// bounds: a village of two beds (or one), and one more bed so many blocks from the first with a villager of its own: two such pairs a session;
// players: one village, eight players that each do one thing to it; children: two villagers with bread and 2, 3, 4 beds, and without bread;
// golems: 20 beds and 10 villagers of whom 10, 8 and 7 have work, and 10 with one far from every bed; cats: 3, 4, 8 and 20 villagers with a bed each.
// What golems and cats come is noted, and taken away at once with TAKE=1.
import { world } from '@minecraft/server';
import { bed, villager } from './village.js';
import { shared } from './shared.js';

const { mode, part, take } = shared;
const WHO = mode === 'players' ? ['Hits1', 'Hits5', 'HitsChild', 'Kills', 'KillsChild', 'KillsGolem', 'Hits15', 'Watches'] : ['BDSSweep'];
export const options = {
  players: WHO, stand: WHO.map((_, i) => [6.5 + (i % 4), -60, 6.5 + Math.floor(i / 4)]), settle: 5, time: '2000', areas: [],
  rules: ['dodaylightcycle false', 'dotiledrops false', `domobspawning ${mode === 'golems' || mode === 'cats'}`],
};
export const scenarios = {};
const JOBS = ['fletching_table', 'cartography_table', 'smithing_table', 'stonecutter_block', 'composter', 'barrel', 'smoker', 'blast_furnace', 'loom', 'brewing_stand'];
const spawned = [];
world.afterEvents.entitySpawn.subscribe(({ entity, cause }) => spawned.push([entity, cause]));
const people = (c, box = [[-45, 0, -45], [45, 20, 45]]) => c.entities(box).filter((e) => e.typeId === 'minecraft:villager_v2');
const NEAR = [[72, 0], [-72, 0], [0, 72], [0, -72]];
// Rows of beds in the west, villagers beside them, their work in the east.
const settle = (c, beds, count, jobs) => {
  for (let n = 0; n < beds; n++) bed(c, [-14 + 3 * (n % 5), 0, -9 + 2 * Math.floor(n / 5)]);
  for (let n = 0; n < jobs; n++) c.set([4 + 2 * (n % 5), 0, -8 + 6 * Math.floor(n / 5)], JOBS[n]);
  for (let n = 0; n < count; n++) villager(c, [-13 + 3 * (n % 5), 0, 1 + 2 * Math.floor(n / 5)]);
};
const count = (c, t) => {
  if (t % 200) return;
  const all = people(c);
  c.change('villagers, children', [all.length, all.filter((e) => e.getComponent('minecraft:is_baby')).length]);
  c.change('trades', all.map((e) => e.getComponent('minecraft:variant')?.value ?? 0).filter((v) => v).length);
};

if (mode === 'bounds') {
  // [blocks from the first bed to the last, beds beside the first].
  const pairs = [[[64, 2], [65, 2]], [[65, 1], [80, 1]], [[96, 1], [97, 1]], [[98, 1], [110, 1]]][part];
  pairs.forEach(([far, beds], i) => {
    const west = -Math.floor(far / 2);
    scenarios[`${far} from ${beds === 1 ? 'the only bed' : 'the first of two beds'}`] = {
      origin: [8 + west, -60, 8 + (i ? 62 : -62)],
      ticks: 2400,
      build(c) {
        for (let n = 0; n < beds; n++) (bed(c, [0, 0, 3 * n]), villager(c, [0, 0, 3 * n + 1]));
        c.set([3, 0, 1], 'fletching_table');
      },
      // The first village is there before the other bed.
      at: { 1000: (c) => (bed(c, [far, 0, 0]), villager(c, [far, 0, 1])) },
      each: (c, t) => t % 200 || c.change('villagers at', people(c, [[-20, 0, -20], [far + 20, 10, 20]]).map((e) => [Math.round(e.location.x - c.origin.x), Math.round(e.location.z - c.origin.z)])),
    };
  });
}
if (mode === 'players') {
  const hit = (name, times, target, gap = 15) => Object.fromEntries(Array.from({ length: times }, (_, n) => [200 + n * gap, [name, target]]));
  const plan = {};
  const add = (acts) => Object.entries(acts).forEach(([t, act]) => (plan[t] ??= []).push(act));
  const damage = (e, by, amount) => e?.isValid && e.applyDamage(amount, { cause: 'entityAttack', damagingEntity: by });
  add(hit('Hits1', 1, 'grown'));
  add(hit('Hits5', 5, 'grown'));
  add(hit('Hits15', 15, 'grown'));
  add(hit('HitsChild', 1, 'child'));
  add({ 460: ['Kills', 'grown', 1000], 480: ['KillsChild', 'child', 1000], 500: ['KillsGolem', 'golem', 1000] });
  scenarios.players = {
    origin: [8, -60, 28],
    ticks: 1400,
    build(c) {
      for (let n = 0; n < 6; n++) (bed(c, [3 * n - 9, 0, 0]), villager(c, [3 * n - 9, 0, 2]));
      for (let n = 0; n < 4; n++) c.set([3 * n - 6, 0, 6], JOBS[n]);
      c.summon('villager', [0, 0, 3], '0 0 minecraft:entity_born');
      c.summon('villager', [2, 0, 3], '0 0 minecraft:entity_born');
      c.summon('iron_golem', [8, 0, 8]);
      WHO.forEach((name) => (c.run(`gamemode survival ${name}`), c.run(`effect ${name} resistance infinite 255 true`)));
    },
    each(c, t) {
      const all = people(c);
      const child = (e) => !!e.getComponent('minecraft:is_baby');
      for (const [name, target, amount = 1] of plan[t] ?? []) {
        // The same grown one takes the blows, healed in between.
        const one = target === 'golem' ? c.entities([[-45, 0, -45], [45, 20, 45]]).find((e) => e.typeId === 'minecraft:iron_golem') : target === 'child' ? all.find(child) : amount > 1 ? all.filter((e) => !child(e)).at(-1) : all.find((e) => !child(e));
        c.note(name, [target, damage(one, c.player(name), amount) ?? 'nobody']);
        if (amount === 1) one?.getComponent('minecraft:health')?.resetToMaxValue();
      }
      const golem = c.entities([[-45, 0, -45], [45, 20, 45]]).find((e) => e.typeId === 'minecraft:iron_golem');
      c.change('golem goes for', golem ? golem.target?.name ?? golem.target?.typeId.slice(10) ?? 'nobody' : 'no golem');
      count(c, t);
    },
  };
}
if (mode === 'children') {
  [[2, true], [3, true], [4, true], [4, false]].forEach(([beds, fed], i) => {
    scenarios[`two villagers, ${beds} beds${fed ? '' : ', no bread'}`] = {
      origin: [8 + NEAR[i][0], -60, 8 + NEAR[i][1]],
      ticks: 5000,
      build(c) {
        c.fill([-8, 0, -6], [8, 3, 6], 'barrier').fill([-7, 0, -5], [7, 3, 5], 'air');
        for (let n = 0; n < beds; n++) bed(c, [-6 + 3 * n, 0, -3]);
        villager(c, [0, 0, 2]);
        villager(c, [2, 0, 2]);
      },
      at: fed ? { 100: (c) => people(c).forEach((e) => { const box = e.getComponent('minecraft:inventory')?.container; if (box) box.addItem(c.item('bread', 12)); else c.note('no inventory', true); }) } : {},
      each(c, t) {
        count(c, t);
        if (t % 1000 === 0) c.note('carry', people(c).map((e) => { const box = e.getComponent('minecraft:inventory')?.container; let n = 0; for (let i = 0; box && i < box.size; i++) n += box.getItem(i)?.amount ?? 0; return n; }));
      },
    };
  });
}
if (mode === 'golems' || mode === 'cats') {
  const villages = mode === 'golems' ? [[20, 10, 10], [20, 10, 8], [20, 10, 7], [20, 10, 10, true]] : [[3, 3, 0], [4, 4, 0], [8, 8, 0], [20, 20, 0]];
  villages.forEach(([beds, count_, jobs, homeless], i) => {
    scenarios[`${beds} beds, ${count_} villagers, ${jobs} at work${homeless ? ', one without a bed' : ''}`] = {
      origin: [8 + NEAR[i][0], -60, 8 + NEAR[i][1]],
      ticks: shared.ticks,
      build: (c) => settle(c, beds, count_, jobs),
      at: { 5: (c) => homeless && people(c).at(-1).teleport(c.at([30.5, 0, 30.5])), 6: (c) => homeless && c.fill([29, 0, 29], [31, 2, 31], 'barrier').set([30, 0, 30], 'air').set([30, 1, 30], 'air') },
      each(c, t) {
        count(c, t);
        for (const one of spawned) {
          const [entity, cause] = one;
          if (one.seen || !entity.isValid || !['minecraft:iron_golem', 'minecraft:cat'].includes(entity.typeId)) continue;
          const { x, y, z } = entity.location;
          if (Math.abs(x - c.origin.x) > 50 || Math.abs(z - c.origin.z) > 50) continue;
          one.seen = true;
          c.note(entity.typeId.slice(10), [cause, Math.round((x - c.origin.x) * 10) / 10, Math.round(y - c.origin.y), Math.round((z - c.origin.z) * 10) / 10]);
          if (take) entity.remove();
        }
        if (t % 400 === 0) for (const kind of ['iron_golem', 'cat']) c.change(`${kind}s`, c.entities([[-50, 0, -50], [50, 20, 50]]).filter((e) => e.typeId === `minecraft:${kind}`).length);
        // Other mobs would eat the villagers.
        if (t % 20 === 0) for (const e of c.dimension.getEntities({ families: ['monster'] })) e.remove();
      },
    };
  });
}
