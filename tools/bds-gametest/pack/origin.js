// Where arenas stand. No imports: `test_gametest.py` runs this file without a BDS.

// `y` is the first air over the arena's floor, `top` the first height the dimension does not have.
// The Overworld of the harness is flat with its grass at -61. The Nether and the End start at 0 and have terrain
// of their own, so an arena there makes its own room (`Arena.build`), in the Nether above the lava sea.
const PLACES = {
  overworld: { y: -60, top: 320, flat: true },
  nether: { y: 64, top: 128, flat: false },
  the_end: { y: 64, top: 256, flat: false },
};
const ROW = 8;

export const place = (dimension = 'overworld') => {
  const found = PLACES[dimension.replace(/^minecraft:/, '')];
  if (!found) throw new Error(`no dimension ${dimension}: ${Object.keys(PLACES).join(', ')}`);
  return found;
};

// The floor corner of the `n`th arena. Never a place twice: a scenario may leave its blocks.
export const origin = (n, spacing, dimension, height) => {
  const { y, top } = place(dimension);
  // One more block for the lid.
  if (y + height + 1 >= top) throw new Error(`an arena ${height} high does not fit into ${dimension} from ${y} to ${top}`);
  return { x: (n % ROW) * spacing, y, z: Math.floor(n / ROW) * spacing };
};
