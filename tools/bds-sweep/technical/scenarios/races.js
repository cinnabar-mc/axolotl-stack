// R1, R2: two pistons that push into the same gap in the same tick: which one moves. By direction, by the order the
// pistons were made in and by the order their power came in; four of each, spread over chunks.
export const options = { spacing: 16, columns: 10, y: -50, settle: 20 };
export const scenarios = {};
const AXES = { x: [[1, 0, 0], 4, 5], z: [[0, 0, 1], 2, 3], y: [[0, 1, 0], 1, 0] };
for (const [axis, [step, ahead, back]] of Object.entries(AXES))
  for (const made of ['ab', 'ba'])
    for (const powered of ['ab', 'ba'])
      for (let n = 0; n < 4; n++) {
        const at = (i) => step.map((s) => s * i);
        // The power of each piston, beside it.
        const beside = (i) => (axis === 'z' ? [1, 0, i] : at(i).map((v, k) => v + (k === 2 ? 1 : 0)));
        const parts = { a: [0, ahead, 1], b: [4, back, 3] };
        scenarios[`${axis}, made ${made}, powered ${powered}, ${n}`] = {
          ticks: 24,
          build(c) {
            for (const who of made) {
              const [piston, facing, block] = parts[who];
              c.set(at(piston), 'piston', { facing_direction: facing });
              c.set(at(block), who === 'a' ? 'stone' : 'dirt');
            }
          },
          at: { [4 + (n % 2)]: (c) => [...powered].forEach((who) => c.set(beside(parts[who][0]), 'redstone_block')) },
          blocks: { gap: at(2), 'a pushed': at(1), 'b pushed': at(3) },
          states: [],
        };
      }
