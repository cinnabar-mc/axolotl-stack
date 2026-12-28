// What was left open about shulkers: pushes into a cell that is taken, stone over and before a bullet on its way north, a bullet that falls back on its own
// shooter, and how far over it others count for the chance of a copy.
const DIR = { east: [[1, 0, 0], 4], west: [[-1, 0, 0], 5], south: [[0, 0, 1], 2], north: [[0, 0, -1], 3], up: [[0, 1, 0], 1], down: [[0, -1, 0], 0] };
const SEAT = { ground: [0, -1, 0], ceiling: [0, 1, 0], east: [1, 0, 0], west: [-1, 0, 0] };
const add = (a, b, n = 1) => a.map((v, i) => v + b[i] * n);
const blame = (one, cow) => one.isValid && cow.isValid && one.applyDamage(1, { cause: 'entityAttack', damagingEntity: cow });
const hold = (cow, a, at) => cow.isValid && cow.teleport(a.middle(at));
export const scenarios = {};


// A pillar in a bullet's way north and south (its shulker sees past it), and a roof over one that goes up.
const CASES = { north: [[8, 5, 13], [5, 5, 4], [8, 5, 8]], south: [[8, 5, 2], [5, 5, 11], [8, 5, 7]], 'north, free': [[8, 5, 13], [5, 5, 4], null], 'south, free': [[8, 5, 2], [5, 5, 11], null],
  up: [[8, 2, 13], [5, 9, 5], 'roof'], 'up, free': [[8, 2, 13], [5, 9, 5], null] };
for (const [name, [from, to, pillar]] of Object.entries(CASES)) scenarios[name] = {
  repeat: 3, size: [16, 14, 16],
  run: async (a) => {
    a.set(add(from, [0, -1, 0]), 'stone'); a.set(add(to, [0, -1, 0]), 'stone');
    if (pillar === 'roof') a.fill([7, 6, 10], [8, 6, 13], 'stone'); else if (pillar) a.set(pillar, 'stone');
    const one = a.spawn('shulker', from, { label: 'one' }), cow = await a.grown('cow', to, { label: 'cow' });
    cow.addEffect('resistance', 9999, { amplifier: 4 });
    for (let t = 0; t < 900; t++) { hold(cow, a, to); if (t % 40 === 2) { one.getComponent('minecraft:health').setCurrentValue(30); blame(one, cow); } await a.wait(1); }
  },
};
