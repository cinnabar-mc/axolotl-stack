// What was left open about shulkers: pushes into a cell that is taken, stone over and before a bullet on its way north, a bullet that falls back on its own
// shooter, and how far over it others count for the chance of a copy.
const DIR = { east: [[1, 0, 0], 4], west: [[-1, 0, 0], 5], south: [[0, 0, 1], 2], north: [[0, 0, -1], 3], up: [[0, 1, 0], 1], down: [[0, -1, 0], 0] };
const SEAT = { ground: [0, -1, 0], ceiling: [0, 1, 0], east: [1, 0, 0], west: [-1, 0, 0] };
const add = (a, b, n = 1) => a.map((v, i) => v + b[i] * n);
const blame = (one, cow) => one.isValid && cow.isValid && one.applyDamage(1, { cause: 'entityAttack', damagingEntity: cow });
const hold = (cow, a, at) => cow.isValid && cow.teleport(a.middle(at));
export const scenarios = {};

for (const [name, z] of Object.entries({ nothing: null, above: [[8, 6, 9], [8, 6, 11]] })) scenarios[`north, stone ${name}`] = {
  repeat: 2, size: [16, 12, 16],
  run: async (a) => {
    a.set([8, 4, 13], 'stone'); a.set([8, 4, 4], 'stone');
    if (z) a.fill(z[0], z[1], 'stone');
    const one = a.spawn('shulker', [8, 5, 13], { label: 'one' }), cow = await a.grown('cow', [8, 5, 4], { label: 'cow' });
    cow.addEffect('resistance', 9999, { amplifier: 4 });
    for (let t = 0; t < 500; t++) { hold(cow, a, [8, 5, 4]); if (t % 40 === 2) { one.getComponent('minecraft:health').setCurrentValue(30); blame(one, cow); } await a.wait(1); }
  },
};
for (const over of [0, 5, 6, 7, 8, 9]) scenarios[over ? `crowd ${over} over` : 'own bullet'] = {
  repeat: 8, size: [15, 16, 15],
  run: async (a) => {
    for (const y of [2, 5, 8, 11]) a.fill([1, y, 1], [13, y, 13], 'stone');
    const home = [7, 3, 7];
    const one = a.spawn('shulker', home, { label: 'one' });
    if (over) for (const [x, z] of [[5, 6], [5, 8], [9, 6], [9, 8], [5, 7], [9, 7], [7, 5], [7, 9]]) {
      const y = 3 + over;
      a.set([x, y, z], 'air'); a.set([x, y + 1, z], 'air'); a.set([x, y - 1, z], 'stone');
      a.spawn('shulker', [x, y, z], { label: 'other' });
    }
    const health = one.getComponent('minecraft:health');
    const all = (type) => a.dimension.getEntities({ location: a.middle([7, 7, 7]), maxDistance: 13, type: `minecraft:${type}` });
    const foe = async (at) => { const cow = await a.grown('cow', at, { label: 'cow' }); cow.addEffect('resistance', 9999, { amplifier: 4 }); cow.addEffect('slowness', 9999, { amplifier: 255 }); return cow; };
    for (let round = 0; round < 5; round++) {
      all('shulker_bullet').forEach((b) => b.remove());
      const known = new Set(all('shulker').map((e) => e.id));
      const first = await foe([1, 3, 7]);
      health.setCurrentValue(30); blame(one, first);
      let shot;
      for (let t = 0; t < 80 && !shot; t++) { await a.wait(1); shot = all('shulker_bullet')[0]; }
      await a.wait(10);
      const second = await foe([13, 3, 12]);
      first.remove(); health.setCurrentValue(30); blame(one, second);
      const before = health.currentValue;
      const flies = shot?.isValid ?? false;
      if (flies) { shot.teleport(a.at([7.5, 4.25, 7.5])); shot.clearVelocity(); if (over) shot.getComponent('minecraft:projectile').owner = second; }
      for (let t = 0; t < 14 && health.currentValue === before; t++) await a.wait(1);
      const lost = before - health.currentValue;
      await a.wait(1);
      const more = all('shulker').filter((e) => !known.has(e.id));
      a.note('round', { flies, lost, more: more.length, at: a.local(one.location), others: known.size - 1 });
      more.forEach((e) => e.remove()); second.remove();
      if (a.local(one.location)[0] !== 7.5) one.teleport(a.middle(home));
      await a.wait(3);
    }
  },
};
