// L1, the rest: is a campfire's food done before or after a piston of its chunk starts? A player lays raw beef on sixteen
// campfires; the food comes off 599 ticks after what it carries has shrunk, and a piston over the fire breaks it in that very
// tick, or one before or after. Cooked beef on the ground says the campfire came first, raw that the piston did.
const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 8.5]], settle: 60, first: [8, 8], rules: ['naturalregeneration false'] };
export const scenarios = {};
const LENGTH = 740;
const ROUNDS = 3;
const FIRES = [];
for (const z of [-4, -2, 2, 4]) for (const x of [-4, -2, 0, 2, 4]) if (Math.abs(x) + Math.abs(z) < 8) FIRES.push([x, z]);
// From the click's tick to the tick the food is off, and from a piston's power to the tick its head has broken what is before it.
const COOKS = 599;
const STARTS = 4;
const beef = (c) => Object.values(c.carried(P)).reduce((all, text) => all + (text.startsWith('beef*') ? Number(text.slice(5)) : 0), 0);
for (let round = 0; round < ROUNDS; round++)
  scenarios[`campfires ${round}`] = {
    origin: [8, -60, 8],
    shift: round * LENGTH,
    ticks: LENGTH - 2,
    at: {
      0(c) {
        c.dimension.getEntities({ excludeTypes: ['minecraft:player'] }).forEach((e) => e.remove());
        c.fill([-5, 0, -5], [5, 3, 5], 'air');
        for (const [x, z] of FIRES) c.set([x, 0, z], 'campfire').set([x, 1, z], 'piston', { facing_direction: 0 });
        c.run(`tp ${P} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y} ${c.at([0, 0, 0]).z + 0.5}`);
        c.run(`clear ${P}`, false);
        c.run(`give ${P} beef 16`);
        c.laid = [];
        c.had = 16;
        c.food = new Set();
      },
      14: (c) => c.order(P, 'resync'),
      ...Object.fromEntries(FIRES.map(([x, z], i) => [20 + 6 * i, (c) => c.order(P, `use-on ${c.text([x, 0, z])} ${z > 0 ? 2 : 3}`)])),
    },
    each(c, t) {
      if (t > 14 && t < 200) {
        const has = beef(c);
        for (; c.had > has; c.had--) c.laid.push(t);
      }
      FIRES.forEach(([x, z], i) => {
        const laid = c.laid?.[i];
        if (laid === undefined) return;
        // Most of them in the same tick, every eighth one a tick before and one after.
        const off = { 3: -1, 7: 1 }[(i + round) % 8] ?? 0;
        if (t === laid + COOKS - STARTS + off) c.set([x, 2, z], 'redstone_block');
        if (t === laid + COOKS + off) c.note('broken', [i, off, t - laid, c.describe([x, 0, z]).split('[')[0]]);
      });
      if (t < 500) return;
      for (const e of c.dimension.getEntities({ type: 'minecraft:item' })) {
        const text = c.stackOf(e);
        if (c.food.has(e.id) || !text.includes('beef')) continue;
        c.food.add(e.id);
        // Whose it is: the fire it lies nearest to.
        const far = ([x, z]) => Math.hypot(e.location.x - c.origin.x - x - 0.5, e.location.z - c.origin.z - z - 0.5);
        const i = FIRES.indexOf([...FIRES].sort((a, b) => far(a) - far(b))[0]);
        c.note(text, [i, t - c.laid[i]]);
      }
    },
  };
