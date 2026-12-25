// R8: which slot a dropper and a dispenser choose, and what several do in one tick. Each fires 60 times into a
// chest; the order in which its nine different stacks shrink shows the choice.
export const options = { spacing: 6, columns: 12, settle: 20 };
export const scenarios = {};
const ITEMS = ['stone', 'dirt', 'sand', 'gravel', 'cobblestone', 'oak_planks', 'glass', 'bricks', 'obsidian'];
const SHOTS = 60;
for (let n = 0; n < 24; n++)
  scenarios[`dropper ${n}`] = {
    ticks: 8 + SHOTS * 8,
    build(c) {
      c.set([1, 0, 0], 'dropper', { facing_direction: 5 });
      c.set([2, 0, 0], 'chest');
      ITEMS.forEach((item, i) => c.put([1, 0, 0], i, item, 64));
      c.left = ITEMS.map(() => 64);
      c.picks = [];
    },
    at: Object.fromEntries([...Array(SHOTS)].flatMap((_, k) => [[4 + 8 * k, (c) => c.set([0, 0, 0], 'redstone_block')], [8 + 8 * k, (c) => c.set([0, 0, 0], 'glass')]])),
    each(c, t) {
      const box = c.container([1, 0, 0]);
      ITEMS.forEach((_, i) => {
        const now = box.getItem(i)?.amount ?? 0;
        if (now !== c.left[i]) c.picks.push(i);
        c.left[i] = now;
      });
      if (t === 7 + SHOTS * 8) c.note('slots', c.picks.join(''));
    },
  };
