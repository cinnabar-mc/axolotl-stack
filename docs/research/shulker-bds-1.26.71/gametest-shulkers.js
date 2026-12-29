// What was left open about shulkers: pushes into a cell that is taken, stone over and before a bullet on its way north, a bullet that falls back on its own
// shooter, and how far over it others count for the chance of a copy.
const DIR = { east: [[1, 0, 0], 4], west: [[-1, 0, 0], 5], south: [[0, 0, 1], 2], north: [[0, 0, -1], 3], up: [[0, 1, 0], 1], down: [[0, -1, 0], 0] };
const SEAT = { ground: [0, -1, 0], ceiling: [0, 1, 0], east: [1, 0, 0], west: [-1, 0, 0] };
const add = (a, b, n = 1) => a.map((v, i) => v + b[i] * n);
const blame = (one, cow) => one.isValid && cow.isValid && one.applyDamage(1, { cause: 'entityAttack', damagingEntity: cow });
const hold = (cow, a, at) => cow.isValid && cow.teleport(a.middle(at));
export const scenarios = {};
for (const [way, [d, facing]] of Object.entries(DIR)) for (const [seat, s] of Object.entries(SEAT)) {
  if (String(add([0, 0, 0], d, -1)) === String(s) || String(d) === String(s)) continue;
  for (const by of ['head', 'stone']) scenarios[`taken ${way} ${seat} ${by}`] = {
    repeat: 3, size: [9, 12, 9],
    run: async (a) => {
      const c = [4, 6, 4], back = by === 'head' ? 1 : 2;
      a.set(add(c, s), 'obsidian'); a.set(add(c, d), 'obsidian'); a.set(add(c, d, -back), 'piston', { facing_direction: facing });
      if (by === 'stone') a.set(add(c, d, -1), 'stone');
      const one = a.spawn('shulker', c, { label: 'one' });
      await a.wait(4);
      const sat = String(a.local(one.location)) === String([4.5, 6, 4.5]);
      a.set(add(c, d, -back - 1), 'redstone_block');
      const seen = [];
      for (let i = 0; i < 9; i++) { await a.wait(1); seen.push(a.local(one.location).map((v, k) => Math.round(v - [4.5, 6, 4.5][k]))); }
      a.note('went', { sat, seen: seen.filter((p, i) => !i || String(p) !== String(seen[i - 1])), hp: one.getComponent('minecraft:health').currentValue });
    },
  };
}
for (const [name, blocks] of Object.entries({ nothing: [], above: [[8, 6, 8], [8, 6, 5]], ahead: [[8, 5, 6], [8, 5, 6]] })) scenarios[`north, stone ${name}`] = {
  repeat: 2, size: [16, 12, 16],
  run: async (a) => {
    a.set([8, 4, 13], 'stone'); a.set([8, 4, 4], 'stone');
    if (blocks.length) a.fill([8, blocks[0][1], blocks[1][2]], [8, blocks[0][1], blocks[0][2]], 'stone');
    if (name === 'ahead') { a.set([8, 5, 6], 'air'); a.set([8, 5, 8], 'stone'); a.set([7, 5, 8], 'air'); }
    const one = a.spawn('shulker', [8, 5, 13], { label: 'one' }), cow = await a.grown('cow', [8, 5, 4], { label: 'cow' });
    cow.addEffect('resistance', 9999, { amplifier: 4 });
    for (let t = 0; t < 500; t++) { hold(cow, a, [8, 5, 4]); if (t % 40 === 2) { one.getComponent('minecraft:health').setCurrentValue(30); blame(one, cow); } await a.wait(1); }
  },
};
for (const over of [0, 5, 6, 7, 8, 9]) scenarios[over ? `crowd ${over} over` : 'own bullet'] = {
  repeat: over ? 8 : 6, size: [15, 16, 15],
  run: async (a) => {
    for (const y of [2, 5, 8, 11]) a.fill([1, y, 1], [13, y, 13], 'stone');
    a.fill([7, 3, 7], [7, 13, 7], 'air');
    const home = [7, 3, 7];
    const one = a.spawn('shulker', home, { label: 'one' });
    if (over) for (const [x, z] of [[5, 6], [5, 8], [9, 6], [9, 8], [5, 7], [9, 7], [6, 5], [8, 5]]) {
      const y = 3 + over;
      a.set([x, y, z], 'air'); a.set([x, y + 1, z], 'air'); a.set([x, y - 1, z], 'stone');
      a.spawn('shulker', [x, y, z], { label: 'other' });
    }
    const up = await a.grown('cow', [7, 12, 7], { label: 'up' }), aside = await a.grown('cow', [2, 3, 7], { label: 'aside' });
    aside.addEffect('resistance', 9999, { amplifier: 4 }); aside.addEffect('slowness', 9999, { amplifier: 255 });
    const health = one.getComponent('minecraft:health');
    for (let round = 0; round < 4; round++) {
      const cow = round ? await a.grown('cow', [7, 12, 7], { label: 'up' }) : up;
      const bullets = () => a.dimension.getEntities({ location: a.middle(home), maxDistance: 13, type: 'minecraft:shulker_bullet' });
      bullets().forEach((b) => b.remove());
      const known = new Set(a.dimension.getEntities({ location: a.middle(home), maxDistance: 14, type: 'minecraft:shulker' }).map((e) => e.id));
      health.setCurrentValue(30); blame(one, cow);
      let shot;
      for (let t = 0; t < 90 && !shot; t++) { hold(cow, a, [7, 12, 7]); shot = bullets()[0]; await a.wait(1); }
      for (let t = 0; t < 14; t++) { hold(cow, a, [7, 12, 7]); await a.wait(1); }
      cow.remove(); health.setCurrentValue(30); blame(one, aside);
      const before = health.currentValue;
      const high = shot?.isValid ? a.local(shot.location) : null;
      let hit = null;
      for (let t = 0; t < 34 && hit === null && shot?.isValid; t++) await a.wait(1);
      await a.wait(1);
      const lost = before - health.currentValue;
      const more = a.dimension.getEntities({ location: a.middle(home), maxDistance: 14, type: 'minecraft:shulker' }).filter((e) => !known.has(e.id));
      a.note('round', { high, lost, more: more.length, at: a.local(one.location), others: known.size - 1 });
      more.forEach((e) => e.remove());
    }
  },
};
