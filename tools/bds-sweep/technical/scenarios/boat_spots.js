// V6: where /summon puts a boat on the ground, for places along x and along the diagonal of a block, on flat ground, at
// the height it is drawn at (0.375 up), and beside a wall.
export const options = { spacing: 6, columns: 12, settle: 20 };
export const scenarios = {};
const spot = (name, dx, dz, dy, build = () => {}) => {
  scenarios[name] = {
    ticks: 14,
    build,
    at: {
      2(c) {
        const { x, y, z } = c.at([0, 0, 0]);
        c.asked = [x + dx, y + dy, z + dz];
        c.run(`summon boat ${c.asked.join(' ')}`);
      },
    },
    each(c, t) {
      if (t < 2) return;
      const e = c.entities([[-3, -1, -3], [3, 8, 3]]).find((one) => one.typeId === 'minecraft:boat');
      if (e) c.change('feet', [e.location.x - c.origin.x, e.location.y - c.origin.y, e.location.z - c.origin.z].map((v) => Math.round(v * 1e4) / 1e4));
    },
  };
};
for (const d of [0.05, 0.1, 0.2, 0.25, 0.3, 0.35, 0.4, 0.45, 0.49, 0.5, 0.51, 0.55, 0.6, 0.65, 0.7, 0.75, 0.8, 0.9, 0.95]) {
  spot(`x ${d}, z 0.5`, d, 0.5, 0);
  spot(`x ${d}, z ${d}`, d, d, 0);
}
for (const dy of [0.1, 0.3, 0.37, 0.38, 0.5]) spot(`centre, ${dy} up`, 0.5, 0.5, dy);
spot('centre, a wall to the east', 0.5, 0.5, 0, (c) => c.set([1, 0, 0], 'stone'));
spot('centre, a wall to the west', 0.5, 0.5, 0, (c) => c.set([-1, 0, 0], 'stone'));
