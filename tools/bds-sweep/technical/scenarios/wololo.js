// Backlog B5: sheep and evokers, and vexes by themselves, on BDS 1.26.71, each scene out of the others' reach.
import { world } from '@minecraft/server';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[84.5, -60, 124.5]], settle: 20, areas: [[0, 0, 207, 255]], time: 'midnight', rules: ['naturalregeneration false'] };
export const scenarios = {};
const TICKS = 2500;
// Only the timers need the whole time.
const SHORT = 1300;
const round = (n) => Math.round(n * 1e4) / 1e4;
const still = (one, more = {}) => {
  for (const [name, amplifier] of Object.entries({ slowness: 255, weakness: 255, ...more })) one.addEffect(name, 20000, { amplifier, showParticles: false });
  return one;
};
let n = 0;
const place = (name, scene) => {
  const i = n++;
  scenarios[name] = { origin: [12 + 48 * (i % 4), -60, 24 + 48 * Math.floor(i / 4)], ticks: name.includes('timer') || name.includes('rule') ? TICKS : SHORT, ...scene };
};
const spawn = (c, kind, [x, y, z], how = still) => {
  for (let i = 0; i < 60; i++) {
    const one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([x, y, z]));
    if (!one.hasComponent('minecraft:is_baby')) return how(one), one;
    one.remove();
  }
};
const flock = (name, spots, { build, villager, rule } = {}) =>
  place(name, {
    build,
    at: {
      2(c) {
        c.sheep = spots.map((at) => spawn(c, 'sheep', at));
        if (villager) c.prey = spawn(c, 'villager_v2', villager, (one) => still(one, { resistance: 255 }));
        c.one = spawn(c, 'evocation_illager', [0.5, 0, 0.5], (one) => still(one, { resistance: 255 }));
        c.sheep.forEach((one) => (one.getComponent('minecraft:color').value = 11));
      },
      ...(rule ? { 700: (c) => (c.run('gamerule mobgriefing false'), c.note('griefing', false)), 1400: (c) => (c.run('gamerule mobgriefing true'), c.note('griefing', true)) } : {}),
    },
    each(c, t) {
      if (t < 3 || !c.sheep) return;
      // Red again blue two ticks later, so that it always has the same choice.
      c.sheep.forEach((one, i) => {
        const wool = one.getComponent('minecraft:color');
        if (wool.value === 11) return;
        if (c.red?.[i] === undefined) ((c.red ??= {})[i] = t), c.note('turned', [i, wool.value]);
        else if (t > c.red[i] + 1) (delete c.red[i], (wool.value = 11));
      });
      if (villager) c.change('fangs', c.entities([[-3, 0, -3], [22, 3, 3]]).filter((e) => e.typeId === 'minecraft:evocation_fang').length > 0);
      if (villager) c.change('vexes', c.entities([[-3, 0, -3], [22, 9, 3]]).filter((e) => e.typeId === 'minecraft:vex').map((e) => e.remove()).length);
    },
  });
flock('a sheep 5 away, the rule off and on', [[5.5, 0, 0.5]], { rule: true });
flock('a sheep behind a wall', [[5.5, 0, 0.5]], { build: (c) => c.fill([3, 0, -4], [3, 6, 4], 'stone').fill([8, 0, -4], [8, 6, 4], 'stone').fill([3, 0, -4], [8, 6, -4], 'stone').fill([3, 0, 4], [8, 6, 4], 'stone') });
flock('three sheep, the nearest first', [[3.5, 0, 0.5], [6.5, 0, 0.5], [9.5, 0, 0.5]]);
flock('three sheep, the nearest last', [[9.5, 0, 0.5], [6.5, 0, 0.5], [3.5, 0, 0.5]]);
flock('three sheep, the nearest in the middle', [[6.5, 0, 0.5], [3.5, 0, 0.5], [0.5, 0, 9.5]]);
flock('a sheep and a villager', [[5.5, 0, 0.5]], { villager: [9.5, 0, 0.5] });
flock('sheep 15.9 away', [[16.4, 0, 0.5]]);
flock('sheep 16.1 away', [[16.6, 0, 0.5]]);
const fly = (one, c, label) => {
  if (!one.isValid) return c.change(label, 'gone');
  const { x, y, z } = one.location;
  const v = one.getVelocity();
  c.change(label, [x - c.origin.x, y - c.origin.y, z - c.origin.z, v.x, v.y, v.z].map(round));
};
// A vex by itself in the air, in a pool, among ladders and in a web: how it moves shows what the block adds.
const vexes = (name, fill, block) =>
  place(name, {
    build: (c) => block && c.fill([-7, 0, -7], [7, 14, 7], block),
    at: { 2: (c) => (c.vexes = [0, 1, 2].map((i) => c.dimension.spawnEntity('minecraft:vex', c.at([4 * i - 3.5, 6, 0.5])))) },
    each(c, t) {
      if (t < 3 || !c.vexes || t > 400) return;
      c.vexes.forEach((one, i) => fly(one, c, `vex ${i}`));
      if (t % 100 === 0) c.vexes.forEach((one, i) => one.isValid && one.teleport(c.at([4 * i - 3.5, 6, 0.5])));
    },
  });
vexes('vexes in the air');
vexes('vexes in water', 0, 'water');
vexes('vexes in webs', 0, 'web');
place('vexes on ladders', {
  build(c) {
    // Sheets of stone with ladders on them, three deep.
    for (let z = -6; z <= 6; z += 2) c.fill([-7, 0, z], [7, 14, z], 'stone');
    for (let z = -5; z <= 5; z += 2) c.run(`fill ${c.text([-7, 0, z])} ${c.text([7, 14, z])} ladder ["facing_direction"=3]`);
  },
  at: { 2: (c) => (c.vexes = [0, 1, 2].map((i) => c.dimension.spawnEntity('minecraft:vex', c.at([4 * i - 3.5, 6, 1.5])))) },
  each(c, t) {
    if (t < 3 || !c.vexes || t > 400) return;
    c.vexes.forEach((one, i) => {
      fly(one, c, `vex ${i}`);
      if (one.isValid && t % 20 === 0) c.change(`in ${i}`, c.dimension.getBlock(one.location)?.typeId.slice(10));
    });
    if (t % 100 === 0) c.vexes.forEach((one, i) => one.isValid && one.teleport(c.at([4 * i - 3.5, 6, 1.5])));
  },
});
// The time until it decays, and the decay.
place('vexes with a damage timer', {
  at: {
    2(c) {
      c.vexes = [...Array(40).keys()].map((i) => still(c.dimension.spawnEntity('minecraft:vex', c.at([(i % 8) - 3.5, 1, Math.floor(i / 8) - 2.5]))));
      c.vexes.forEach((one) => one.triggerEvent('minecraft:add_damage_timer'));
    },
  },
  each(c, t) {
    if (t < 3 || !c.vexes) return;
    c.vexes.forEach((one, i) => c.change(`health ${i}`, one.isValid ? one.getComponent('minecraft:health').currentValue : 0));
  },
});
// What it looks at: a cow, then a villager it cannot see... and a player in creative.
place('a vex beside a cow', {
  at: { 2: (c) => ((c.cow = spawn(c, 'cow', [2.5, 0, 0.5])), (c.vexes = [still(c.dimension.spawnEntity('minecraft:vex', c.at([0.5, 0, 0.5])))])) },
  each: (c, t) => t > 3 && t < 600 && c.vexes?.[0].isValid && c.change('turned', [c.vexes[0].getRotation().y, c.vexes[0].getRotation().x, c.vexes[0].location.x - c.origin.x, c.vexes[0].location.z - c.origin.z].map(round)),
});
// How many it may have around it: so many still vexes stand there when it casts, and what comes then is taken away.
for (const [there, far] of [[5, 6], [6, 6], [7, 6], [8, 6], [8, 15.5], [8, 16.5]])
  place(`an evoker among ${there} vexes ${far} away`, {
    at: {
      2(c) {
        c.prey = spawn(c, 'villager_v2', [9.5, 0, 0.5], (one) => still(one, { resistance: 255 }));
        c.old = new Set([...Array(there).keys()].map((i) => still(c.dimension.spawnEntity('minecraft:vex', c.at([0.5, 0, 0.5 + far]))).id));
        c.one = spawn(c, 'evocation_illager', [0.5, 0, 0.5], (one) => still(one, { resistance: 255 }));
      },
    },
    each(c, t) {
      if (t < 3 || !c.old) return;
      const all = c.entities([[-6, 0, -6], [22, 9, 18]]);
      for (const one of all.filter((e) => e.typeId === 'minecraft:vex' && c.old.has(e.id))) one.teleport(c.at([0.5, 0, 0.5 + far]));
      const fresh = all.filter((e) => e.typeId === 'minecraft:vex' && !c.old.has(e.id));
      if (fresh.length) (c.note('vexes come', fresh.length), fresh.forEach((e) => e.remove()));
      const fangs = all.filter((e) => e.typeId === 'minecraft:evocation_fang').length;
      if (fangs && !c.biting) c.note('fangs', true);
      c.biting = fangs > 0;
    },
  });
