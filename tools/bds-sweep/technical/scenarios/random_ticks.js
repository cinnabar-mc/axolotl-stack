// L6: how many random ticks a block gets, by the height of its chunk's highest block and by its own height.
// Bare farmland dries by one a random tick: what a 16 x 16 field lost counts them. Fields are wetted again
// every 100 ticks.
const FIELD = 256;
const SPEED = 40;
const ROUNDS = 10;
export const options = { first: [32, 32], spacing: 16, columns: 12, rules: [`randomtickspeed ${SPEED}`], settle: 5, y: -64 };
export const scenarios = {};

const field = (top, own) => {
  // Sub-chunk `own` holds the field, sub-chunk `top` the highest block (0 is y -64 to -49).
  const y = own * 16 + 4;
  const wet = (c) => c.fill([0, y, 0], [15, y, 15], 'farmland ["moisturized_amount"=7]');
  const count = (c) => {
    let lost = 0;
    let gone = 0;
    for (let x = 0; x < 16; x++) for (let z = 0; z < 16; z++) {
      const block = c.block([x, y, z]);
      if (block.typeId !== 'minecraft:farmland') gone++;
      else lost += 7 - block.permutation.getState('moisturized_amount');
    }
    c.note('lost', [lost, gone]);
  };
  const at = {};
  for (let round = 0; round <= ROUNDS; round++)
    at[round * 100] = (c) => {
      if (round) count(c);
      wet(c);
    };
  return {
    ticks: ROUNDS * 100 + 1,
    build: (c) => c.set([0, top * 16 + 8, 0], 'stone'),
    at,
  };
};
for (const top of [0, 1, 2, 3, 4, 5, 7, 10, 15, 22]) scenarios[`top${top}_own0`] = field(top, 0);
scenarios.top5_own5 = field(5, 5);
scenarios.top10_own5 = field(10, 5);

