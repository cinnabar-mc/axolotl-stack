// L1, the rest: does a fire of a chunk act before or after a piston that starts in the same tick? At a random tick speed of 100
// a fire acts about every tick. Wool is set beside it at the start of the very tick in which the piston behind the wool starts
// (four ticks after its power, `order_rest`), or one or two before: wool that burns in that tick is not carried off. If the
// piston came first, every wool that is there as its tick begins would ride away.
export const options = { spacing: 6, columns: 24, settle: 40, first: [8, 8], rules: ['dofiretick true', 'randomtickspeed 100'] };
export const scenarios = {};
const POWER = 40;
for (const early of [0, 1, 2])
  for (let n = 0; n < 96; n++)
    scenarios[`wool ${early} before, ${n}`] = {
      ticks: 60,
      states: [],
      build(c) {
        c.set([0, -1, 0], 'netherrack').set([0, 0, 0], 'fire');
        // 2 looks to the north and pushes to the south.
        c.set([1, 0, -1], 'piston', { facing_direction: 2 });
        c.fill([1, -1, -1], [1, -1, 1], 'stone');
      },
      at: {
        [POWER]: (c) => c.set([1, 0, -2], 'redstone_block'),
        [POWER + 3 - early]: (c) => c.set([1, 0, 0], 'white_wool'),
        58: (c) => c.fill([0, 0, -2], [1, 0, 2], 'air'),
      },
      blocks: { wool: [1, 0, 0], ahead: [1, 0, 1], fire: [0, 0, 0] },
    };
// How fast wool burns with no piston at all.
for (let n = 0; n < 96; n++)
  scenarios[`wool alone, ${n}`] = {
    ticks: 60,
    states: [],
    build: (c) => c.set([0, -1, 0], 'netherrack').set([0, 0, 0], 'fire'),
    at: { [POWER]: (c) => c.set([1, 0, 0], 'white_wool'), 58: (c) => c.fill([0, 0, 0], [1, 0, 0], 'air') },
    blocks: { wool: [1, 0, 0] },
  };
