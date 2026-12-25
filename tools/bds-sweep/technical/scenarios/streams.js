// M5, second half: what moves things along. Water that runs eight blocks over each floor, and things pushed off with one
// speed over each floor without water: where they are every tick, and where they stop.
export const options = { spacing: 6, columns: 6, settle: 20, first: [8, 8], rules: ['domobspawning false'] };
export const scenarios = {};
const FLOORS = ['stone', 'ice', 'packed_ice', 'blue_ice', 'soul_sand', 'slime', 'honey_block', 'glass'];
const LONG = 28;
const channel = (c, floor, z) => c.fill([-1, 0, -1], [1, 2, z], 'glass').fill([0, 1, 0], [0, 2, z - 1], 'air').fill([0, 0, 0], [0, 0, z - 1], floor);
const spawn = (c, thing, z) => (thing === 'item' ? c.drop([0, 1, z], 'wooden_sword') : c.dimension.spawnEntity(`minecraft:${thing}`, { x: c.origin.x + 0.5, y: c.origin.y + (thing === 'minecart' ? 1.41 : 1.05), z: c.origin.z + z + 0.5 }));
options.columns = 24;
const add = (name, scenario) => {
  // Rows of cells, each as long as a channel.
  const i = Object.keys(scenarios).length;
  scenarios[name] = { origin: [8 + (i % 24) * 4, -60, 8 + Math.floor(i / 24) * (LONG + 4)], entities: [[-2, -1, -2], [2, 4, LONG + 2]], ...scenario };
};
for (const floor of FLOORS)
  for (const thing of ['item', 'cow', 'minecart'])
    add(`${thing} in a stream over ${floor}`, {
      ticks: 200,
      build: (c) => channel(c, floor, 12),
      at: {
        2: (c) => c.set([0, 1, 0], 'water'),
        // The stream has run out by then.
        70(c) {
          const one = spawn(c, thing, 1);
          if (thing === 'cow') one.addEffect('slowness', 20000, { amplifier: 10, showParticles: false });
        },
      },
    });
for (const floor of FLOORS)
  for (const thing of ['item', 'cow', 'minecart', 'xp_orb'])
    add(`${thing} pushed over ${floor}`, {
      ticks: 140,
      build: (c) => channel(c, floor, LONG),
      at: {
        4: (c) => (c.one = spawn(c, thing, 1)),
        20(c) {
          if (thing === 'cow') {
            c.one.addEffect('slowness', 20000, { amplifier: 10, showParticles: false });
            c.one.applyKnockback({ x: 0, z: 1 }, 0);
          } else c.one.applyImpulse({ x: 0, y: 0, z: 0.8 });
        },
      },
    });
for (const thing of ['item', 'cow', 'xp_orb', 'minecart', 'tnt'])
  for (const wall of ['honey_block', 'slime', 'stone'])
    add(`${thing} falls along ${wall}`, {
      ticks: 120,
      entities: [[-2, -1, -2], [2, 16, 2]],
      build: (c) => c.fill([-1, 0, -1], [1, 14, 1], wall).fill([0, 1, 0], [0, 14, 0], 'air'),
      at: {
        4(c) {
          // Against the wall: a honey block is a little narrower than its cell.
          const half = { item: 0.125, cow: 0.45, xp_orb: 0.125, minecart: 0.49, tnt: 0.49 }[thing];
          const place = { x: c.origin.x + half - 0.05 + 0.0, y: c.origin.y + 12, z: c.origin.z + 0.5 };
          if (thing === 'item') c.drop([0, 12, 0], 'wooden_sword').teleport(place);
          else c.dimension.spawnEntity(`minecraft:${thing}`, place);
        },
      },
    });
// How long a slide one stream of water allows: sources and turns.
for (const [name, blocks] of [['one source', [[0, 0]]], ['two sources, eight apart', [[0, 0], [0, 8]]]])
  add(`item, ${name}, 16 long`, {
    ticks: 260,
    build: (c) => channel(c, 'glass', 18),
    at: { 2: (c) => blocks.forEach(([x, z]) => c.set([x, 1, z], 'water')), 80: (c) => spawn(c, 'item', 1) },
  });
