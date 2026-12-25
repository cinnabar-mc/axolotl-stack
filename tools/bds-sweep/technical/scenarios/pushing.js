// M3: every actor in the way of a piston head: straight on, from below, at its edge, with a slime block on the head,
// and left alone. The head comes at tick 12 (its first half is seen at 16, the second at 17) and goes back at tick 32.
// What lives is held where it stands until then, as a fish or a flyer would be gone. And an arrow and a trident that
// stick in a block behind the head, or in a wall opposite it.
import { THROWN, follow, grown, hold, make } from './actors.js';
import { shared } from './shared.js';

export const options = { spacing: 6, columns: 26, settle: 20, first: [8, 8], time: 'midnight', rules: ['tntexplodes false', 'mobgriefing false'] };
export const scenarios = {};
const WAYS = {
  'straight on': { piston: [-1, 0, 0], facing: 5, power: [-2, 0, 0] },
  'at its edge': { piston: [-1, 0, 0], facing: 5, power: [-2, 0, 0], z: 1.2 },
  'from below': { piston: [0, 0, 0], facing: 1, power: [1, 0, 0], y: 1 },
  'by slime': { piston: [-2, 0, 0], facing: 5, power: [-3, 0, 0], more: [[-1, 0, 0], 'slime'] },
  alone: {},
};
// Wider than a block: they stand so far off that they are not in the piston, which would push them out by itself.
const WIDE = {boat: 1.4, camel: 1.7, camel_husk: 1.7, chest_boat: 1.4, donkey: 1.4, elder_guardian: 1.99, ender_crystal: 2, ghast: 4.04, happy_ghast: 4, hoglin: 1.4, horse: 1.4, iron_golem: 1.4, magma_cube: 1.04, mule: 1.4, panda: 1.3, polar_bear: 1.4, ravager: 1.95, skeleton_horse: 1.4, slime: 1.04, sniffer: 1.9, spider: 1.4, turtle: 1.2, zoglin: 1.4, zombie_horse: 1.4};
const FREE = 15;
const head = (c, [x, y, z], facing) => c.change('head', c.describe([x + (facing === 5 ? 1 : 0), y + (facing === 1 ? 1 : 0), z]).split('[')[0]);
for (const kind of [...shared.kinds, ...shared.shot])
  for (const [way, { piston, facing, power, more, y = 0, z = 0.5 }] of Object.entries(WAYS)) {
    const flies = THROWN.includes(kind) || shared.shot.includes(kind);
    const start = flies ? 14 : 2;
    const at = { x: facing === 1 ? 0.5 : (WIDE[kind] ?? 1) / 2, y: y + (flies ? 0.25 : 0), z };
    scenarios[`${kind}, ${way}`] = {
      ticks: 46,
      build(c) {
        if (!piston) return;
        c.run(`setblock ${c.text(piston)} piston ["facing_direction"=${facing === 5 ? 4 : facing}]`);
        // Slime would hold on to the ground under it.
        if (more) c.set([more[0][0], more[0][1] - 1, more[0][2]], 'air').set(...more);
      },
      at: {
        [start]: (c) => (c.one = grown(c, kind, at)),
        12: (c) => power && c.set(power, 'redstone_block'),
        32: (c) => power && c.set(power, 'air'),
        45: (c) => c.one?.isValid && c.one.remove(),
      },
      each(c, t) {
        if (t >= start && t < FREE) hold(c, c.one, at);
        if (t >= FREE - 1 && t < 45) follow(c, 'at', c.one);
        if (t >= 10 && piston) head(c, piston, facing);
      },
    };
  }
// Shot into a stone, which it sticks in: the head comes along the block (it only brushes the arrow), or towards the stone.
for (const kind of ['arrow', 'thrown_trident'])
  for (const [way, piston, facing] of [['in the block beside the head', [1, 0, 0], 1], ['in the wall opposite', [-1, 1, 0], 5]])
    scenarios[`${kind}, stuck ${way}`] = {
      ticks: 60,
      build(c) {
        c.set(facing === 1 ? [2, 1, 0] : [1, 1, 0], 'stone');
        c.run(`setblock ${c.text(piston)} piston ["facing_direction"=${facing === 5 ? 4 : 1}]`);
      },
      at: {
        2(c) {
          // Beside the piston's own way, so that it does not hit the piston.
          c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([facing === 1 ? 0.2 : 0.2, 1.5, 0.5]));
          c.one.applyImpulse({ x: 0.8, y: 0, z: 0 });
        },
        20: (c) => c.set(facing === 1 ? [0, 0, 0] : [-2, 1, 0], 'redstone_block'),
        58: (c) => c.one?.isValid && c.one.remove(),
      },
      each(c, t) {
        if (t >= 3 && t < 58) follow(c, 'at', c.one);
        head(c, piston, facing);
      },
    };
