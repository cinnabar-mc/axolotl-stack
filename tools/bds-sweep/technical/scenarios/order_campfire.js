// L1, the rest: is a campfire's food done before or after a piston of its chunk starts? Five campfires around a player
// get raw beef by hand, ten ticks apart; each is broken by a piston about 600 ticks later, at another shift. Cooked beef
// on the ground says the campfire came first, raw that the piston did. The fifth has no piston: it tells how long after the
// click the food is done. What the player carries tells the tick each click counted in.
const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 8.5]], settle: 60, first: [8, 8], spacing: 16, rules: ['naturalregeneration false'] };
export const scenarios = {};
const LENGTH = 720;
const FIRES = [[-2, 2], [0, 3], [2, 2], [-2, -2], [2, -2]];
// Ticks a campfire cooks, from the click on.
const COOKS = 600;
for (let round = 0; round < 8; round++)
  scenarios[`campfires ${round}`] = {
    origin: [8, -60, 8],
    shift: round * (LENGTH + 4),
    ticks: LENGTH,
    build(c) {
      c.fill([-3, 0, -3], [4, 3, 4], 'air');
      for (const [x, z] of FIRES) {
        c.set([x, 0, z], 'campfire');
        // Its head comes down into the campfire.
        c.set([x, 1, z], 'piston', { facing_direction: 0 });
      }
    },
    at: {
      0(c) {
        c.run(`tp ${P} ${c.at([0, 0, 0]).x + 0.5} ${c.at([0, 0, 0]).y} ${c.at([0, 0, 0]).z + 0.5}`);
        c.run(`clear ${P}`, false);
        c.run(`give ${P} beef 16`);
      },
      ...Object.fromEntries(FIRES.map(([x, z], i) => [20 + 10 * i, (c) => c.order(P, `use-on ${c.text([x, 0, z])} ${z > 0 ? 2 : 3}`)])),
      ...Object.fromEntries(FIRES.map(([x, z], i) => [20 + 10 * i + COOKS - 4 + ((i + 3 * round) % 10), (c) => i < 4 && c.set([x, 2, z], 'redstone_block')])),
    },
    blocks: Object.fromEntries(FIRES.map(([x, z], i) => [`fire ${i}`, [x, 0, z]])),
    entities: [[-4, -1, -4], [4, 3, 4]],
    each: (c) => c.change('carried', c.carried(P)),
  };
