// Which items over the line of a chunk a hopper takes (`contraptions.json` has the x axis): the hopper stands in the first, a middle or
// the last row of its chunk by x and by z, and the item's middle is 9 sixteenths from the hopper's along x, z or both.
export const options = { spacing: 48, columns: 6, first: [16, 16], settle: 30 };
export const scenarios = {};
const ROWS = { first: 0, middle: 8, last: 15 };
for (const [byX, x] of Object.entries(ROWS))
  for (const [byZ, z] of Object.entries(ROWS))
    scenarios[`${byX} by x, ${byZ} by z`] = {
      ticks: 90,
      build() {},
      each(c, t) {
        // Eight sides, ten ticks each, every time with a new hopper.
        const n = Math.floor(t / 10);
        const sides = [[-9, 0], [9, 0], [0, -9], [0, 9], [-9, -9], [9, 9], [-9, 9], [9, -9]];
        if (n >= sides.length) return;
        const [dx, dz] = sides[n];
        if (t % 10 === 0) {
          c.set([x, 0, z], 'air');
          c.dimension.getEntities({ type: 'minecraft:item', location: c.at([x, 0, z]), maxDistance: 8 }).forEach((e) => e.remove());
          c.set([x, 0, z], 'hopper', { facing_direction: 0 });
        }
        if (t % 10 === 4) c.dimension.spawnItem(c.item('stone', 1), c.at([x + 0.5 + dx / 16, 1.02, z + 0.5 + dz / 16])).clearVelocity();
        if (t % 10 === 8) c.note(`${dx} ${dz}`, c.container([x, 0, z]).getItem(0) ? 'taken' : 'left');
      },
    };
