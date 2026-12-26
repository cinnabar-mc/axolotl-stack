// Where a minecart starts that a command or a script puts at a height over a stone floor, without rails and with one: each
// tick, until it rests. The floor is there long before. On BDS 1.26.51 a script's cart starts 0.35 lower than asked, so one
// asked for on the floor falls through its first block; a command's starts where it is told.
export const options = { spacing: 4, columns: 24, settle: 40, first: [8, 8] };
export const scenarios = {};
const round = (n) => Math.round(n * 1e4) / 1e4;
const HEIGHTS = [0, 0.1, 0.2, 0.3, 0.34, 0.35, 0.36, 0.4, 0.5, 0.75, 1];
const add = (name, build, start) => {
  scenarios[name] = {
    ticks: 60,
    build: (c) => (c.fill([-1, -3, -1], [1, -1, 1], 'stone'), build(c)),
    at: { 2: (c) => ((c.one = start(c)), c.change('at', round(c.one.location.y - c.origin.y))), 58: (c) => c.one?.isValid && c.one.remove() },
    each: (c, t) => t > 2 && t < 58 && c.one?.isValid && c.change('at', round(c.one.location.y - c.origin.y)),
  };
};
for (const kind of ['minecart', 'chest_minecart', 'tnt_minecart'])
  for (const y of kind === 'minecart' ? HEIGHTS : [0, 0.4])
    add(`${kind} by script at ${y}`, () => {}, (c) => c.dimension.spawnEntity(`minecraft:${kind}`, { x: c.origin.x + 0.5, y: c.origin.y + y, z: c.origin.z + 0.5 }));
for (const y of HEIGHTS)
  add(`minecart by command at ${y}`, () => {}, (c) => {
    c.run(`summon minecart ${c.origin.x + 0.5} ${c.origin.y + y} ${c.origin.z + 0.5}`);
    return c.dimension.getEntities({ type: 'minecraft:minecart', location: c.at([0.5, 0, 0.5]), maxDistance: 1.9 })[0];
  });
for (const y of [0, 0.1, 0.5]) add(`minecart by script at ${y} over a rail`, (c) => c.set([0, 0, 0], 'rail'), (c) => c.dimension.spawnEntity('minecraft:minecart', { x: c.origin.x + 0.5, y: c.origin.y + y, z: c.origin.z + 0.5 }));
