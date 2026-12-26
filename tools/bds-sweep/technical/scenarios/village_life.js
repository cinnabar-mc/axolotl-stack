// Villages as BDS keeps them, read out of the saved world at the end (`village_life.py`), and what they bring forth. MODE
// bounds: a village of two beds (or one), and one more bed so many blocks from the first with a villager of its own: two such pairs a session;
// players: one village, eight players that each do one thing to a villager, child or golem of their own (PART 0: 1 to 20 blows; 1: kills and children; 2: the
// blows of part 0 and a wait of four minutes; 4: of 13,000 ticks, and 6: of 1,400 with 12,500 added to the clock, past the 12,000 of a village's `BDTime`); children: two villagers with bread and 2, 3, 4 beds, and without bread;
// golems: 20 beds and 10 villagers of whom 10, 8 and 7 have work, and 10 with one far from every bed; cats: 3, 4, 8 and 20 villagers with a bed each.
// What golems and cats come is noted, and taken away at once with TAKE=1.
import { world } from '@minecraft/server';
import { bed, villager } from './village.js';
import { shared } from './shared.js';

const { mode, part, take } = shared;
// [player, whom, blows, the damage of the last one].
const ACTS = [
  [['Hits1', 'grown', 1], ['Hits2', 'grown', 2], ['Hits5', 'grown', 5], ['Hits10', 'grown', 10], ['Hits14', 'grown', 14], ['Hits15', 'grown', 15], ['Hits20', 'grown', 20], ['Watches']],
  [['Kills', 'grown', 1, 1000], ['Kills3', 'grown', 3, 1000], ['Child1', 'child', 1], ['Child4', 'child', 4], ['KillsChild', 'child', 1, 1000], ['Golem3', 'golem', 3], ['KillsGolem', 'golem', 1, 1000], ['Watches']],
][part % 2] ?? [];
const WHO = mode === 'players' ? ACTS.map(([name]) => name) : ['BDSSweep'];
export const options = {
  players: WHO, stand: WHO.map((_, i) => [6.5 + (i % 4), -60, 6.5 + Math.floor(i / 4)]), settle: 5, time: '2000', areas: [],
  rules: [`dodaylightcycle ${mode === 'players' && part > 2}`, 'dotiledrops false', `domobspawning ${mode === 'golems' || mode === 'cats'}`],
};
export const scenarios = {};
const JOBS = ['fletching_table', 'cartography_table', 'smithing_table', 'stonecutter_block', 'composter', 'barrel', 'smoker', 'blast_furnace', 'loom', 'brewing_stand'];
const spawned = [];
world.afterEvents.entitySpawn.subscribe(({ entity, cause }) => spawned.push([entity, cause]));
const people = (c, box = [[-45, 0, -45], [45, 20, 45]]) => c.entities(box).filter((e) => e.typeId === 'minecraft:villager_v2');
// A bed up to 64 blocks outside a village's bounds joins it: 140 apart they stay four villages, all within 128 blocks of the player.
const NEAR = [[70, 70], [-70, 70], [70, -70], [-70, -70]];
// Rows of beds in the west, villagers beside them, their work in the east.
const settle = (c, beds, count, jobs) => {
  for (let n = 0; n < beds; n++) bed(c, [-14 + 3 * (n % 5), 0, -9 + 2 * Math.floor(n / 5)]);
  for (let n = 0; n < jobs; n++) c.set([4 + 2 * (n % 5), 0, -8 + 6 * Math.floor(n / 5)], JOBS[n % JOBS.length]);
  for (let n = 0; n < count; n++) villager(c, [-13 + 3 * (n % 5), 0, 1 + 2 * Math.floor(n / 5)]);
};
const count = (c, t, every = 200) => {
  if (t % every) return;
  const all = people(c);
  c.change('villagers, children', [all.length, all.filter((e) => e.getComponent('minecraft:is_baby')).length]);
  c.change('trades', all.map((e) => e.getComponent('minecraft:variant')?.value ?? 0).filter((v) => v).length);
};

if (mode === 'bounds') {
  // [blocks from the first bed to the last, beds beside the first, beds that come between the two later, 700 ticks apart].
  const pairs = [[[64, 2], [65, 2]], [[65, 1], [80, 1]], [[96, 1], [97, 1]], [[98, 1], [110, 1]], [[110, 1, [50, 60]], [110, 1, [60, 50]]], [[110, 1, [55, 40, 70]], [97, 1, [48]]],
    // The west village grown by a bed at 90 has its middle at 29: 110 is nearer to that than to the bed at 200, and further from the bed at 0.
    [[200, 1, [90, 110]]], [[200, 1, [110, 90]]]][part];
  pairs.forEach(([far, beds, later = []], i) => {
    const west = -Math.floor(far / 2);
    scenarios[`${far} from ${beds === 1 ? 'the only bed' : 'the first of two beds'}${later.length ? `, then ${later.join(', ')}` : ''}`] = {
      origin: [8 + west, -60, 8 + (i ? 62 : -62)],
      ticks: 2400 + 700 * later.length,
      build(c) {
        for (let n = 0; n < beds; n++) (bed(c, [0, 0, 3 * n]), villager(c, [0, 0, 3 * n + 1]));
        c.set([3, 0, 1], 'fletching_table');
      },
      // The first village is there before the other bed.
      at: Object.fromEntries([far, ...later].map((x, n) => [1000 + 700 * n, (c) => (bed(c, [x, 0, 0]), villager(c, [x, 0, 1]))])),
      each: (c, t) => t % 200 || c.change('villagers at', people(c, [[-20, 0, -20], [far + 20, 10, 20]]).map((e) => [Math.round(e.location.x - c.origin.x), Math.round(e.location.z - c.origin.z)])),
    };
  });
}
if (mode === 'players') {
  scenarios[{ 2: 'players, four minutes later', 4: 'players, 13000 ticks later', 6: 'players, 12500 added to the clock' }[part] ?? `players ${part}`] = {
    origin: [8, -60, 28],
    ticks: { 2: 6200, 4: 14000, 6: 2800 }[part] ?? 1400,
    build(c) {
      // A cell of barriers for each victim, a bed in it for the grown ones.
      ACTS.forEach(([name, whom], n) => {
        const x = 5 * n - 18;
        c.fill([x - 2, 0, -1], [x + 2, 4, 5], 'barrier').fill([x - 1, 0, 0], [x + 1, 3, 4], 'air');
        c.run(`gamemode survival ${name}`);
        c.run(`effect ${name} resistance infinite 255 true`);
        if (!whom) return;
        if (whom === 'golem') c.summon('iron_golem', [x, 0, 2]);
        else {
          bed(c, [x - 1, 0, 0]);
          c.summon('villager', [x, 0, 2], `0 0 minecraft:${whom === 'child' ? 'entity_born' : 'spawn_from_village'}`);
        }
      });
      // One more villager with a bed, and a golem that nobody touches.
      bed(c, [24, 0, 0]);
      villager(c, [24, 0, 2]);
      c.summon('iron_golem', [0, 0, 12]);
    },
    at: { 5: (c) => c.note('who is who', Object.fromEntries(WHO.map((name) => [name, c.player(name).id]))), ...(part === 6 ? { 1400: (c) => c.run('time add 12500') } : {}) },
    each(c, t) {
      ACTS.forEach(([name, whom, blows, last], n) => {
        const nth = (t - 600) / 15;
        if (!whom || !Number.isInteger(nth) || nth < 0 || nth >= blows) return;
        const x = 5 * n - 18;
        const victim = c.entities([[x - 2, 0, -1], [x + 2, 4, 5]]).find((e) => ['minecraft:villager_v2', 'minecraft:iron_golem'].includes(e.typeId));
        const hurt = victim?.applyDamage(nth === blows - 1 && last ? last : 1, { cause: 'entityAttack', damagingEntity: c.player(name) });
        if (!hurt) c.note(name, ['no blow', nth]);
        if (victim?.isValid && !last) victim.getComponent('minecraft:health')?.resetToMaxValue();
      });
      const free = c.entities([[-45, 0, 7], [45, 20, 45]]).find((e) => e.typeId === 'minecraft:iron_golem');
      c.change('the free golem goes for', free ? free.target?.name ?? free.target?.typeId.slice(10) ?? 'nobody' : 'no golem');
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
        count(c, t, 10);
        if (t % 1000 === 0) c.note('carry', people(c).map((e) => { const box = e.getComponent('minecraft:inventory')?.container; let n = 0; for (let i = 0; box && i < box.size; i++) n += box.getItem(i)?.amount ?? 0; return n; }));
      },
    };
  });
}
if (mode === 'golems' || mode === 'cats') {
  // PART=1: what a golem takes: villagers, beds, a bed for each, and whether a child counts. Every nitwit and stray child is replaced there.
  const rules = [[20, 9, 9, false, 'nine villagers'], [19, 10, 10, false, 'nineteen beds'], [20, 10, 9, false, 'one held out of reach of any bed'], [20, 10, 7, false, 'one child and two without work']];
  // PART=2: one villager more than the village has beds, the same with a bed for each, and three in four at work to the man.
  const more = [[20, 21, 20, false, 'one more than beds'], [20, 20, 20, false, 'a bed for each'], [21, 21, 20, false, 'a bed for each of 21'], [20, 12, 9, false, 'nine of twelve at work']];
  const villages = mode === 'golems' && part === 1 ? rules : mode === 'golems' && part === 2 ? more : mode === 'golems' ? [[20, 10, 10], [20, 10, 8], [20, 10, 7], [20, 10, 10, true]] : shared.near ? [[shared.near, shared.near, 0]] : [[3, 3, 0], [4, 4, 0], [8, 8, 0], [20, 20, 0]];
  villages.forEach(([beds, count_, jobs, homeless, rule], i) => {
    const bedless = rule === rules[2][4], child = rule === rules[3][4];
    scenarios[`${beds} beds, ${count_} villagers, ${jobs} at work${homeless ? ', one walled in after it had its bed' : ''}${rule ? `: ${rule}` : ''}`] = {
      // With the player in its middle nothing despawns: then it shows how many cats a village has at most.
      origin: shared.near ? [16, -60, 16] : [8 + NEAR[i][0], -60, 8 + NEAR[i][1]],
      ticks: shared.ticks,
      build(c) {
        settle(c, beds, count_ - (bedless || child ? 1 : 0), jobs);
        // Inside the bounds, 19 blocks from the nearest bed: it looks 16 far.
        if (bedless) c.fill([17, 0, 9], [19, 2, 11], 'barrier').set([18, 0, 10], 'air').set([18, 1, 10], 'air'), villager(c, [18, 0, 10]);
        if (child) c.summon('villager', [-1, 0, 5], '0 0 minecraft:entity_born');
      },
      at: { 5: (c) => homeless && people(c).at(-1).teleport(c.at([30.5, 0, 30.5])), 6: (c) => homeless && c.fill([29, 0, 29], [31, 2, 31], 'barrier').set([30, 0, 30], 'air').set([30, 1, 30], 'air') },
      each(c, t) {
        if (rule && t > 0 && t < 40) {
          let children = child ? 1 : 0;
          for (const e of people(c)) {
            if (e.getComponent('minecraft:variant')?.value !== 14 && !(e.getComponent('minecraft:is_baby') && --children < 0)) continue;
            const at = [e.location.x, e.location.y, e.location.z].map((v, n) => Math.floor(v - [c.origin.x, c.origin.y, c.origin.z][n]));
            e.remove();
            villager(c, at);
          }
        }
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
