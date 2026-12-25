// L1, R5: how long the order of the block actors in a chunk lasts. Two hoppers under one double chest get one item
// every 10 ticks (their cooldown is 8): the row of winners, one letter a contest, in sixteen chunks.
export const options = { spacing: 16, columns: 8, settle: 24 };
export const scenarios = {};
const CONTESTS = 60;
for (let n = 0; n < 16; n++)
  scenarios[`contest ${n}`] = {
    ticks: 10 + 10 * CONTESTS,
    build(c) {
      for (const x of [0, 1]) {
        c.set([x, 1, 0], 'chest', { 'minecraft:cardinal_direction': 'north' });
        c.set([x, 0, 0], 'hopper', { facing_direction: 0 });
      }
      c.wins = '';
      c.held = [0, 0];
    },
    at: Object.fromEntries([...Array(CONTESTS)].map((_, k) => [4 + 10 * k, (c) => c.put([0, 1, 0], 0, 'stone', 1)])),
    each(c, t) {
      [0, 1].forEach((x) => {
        const box = c.container([x, 0, 0]);
        let sum = 0;
        for (let i = 0; i < box.size; i++) sum += box.getItem(i)?.amount ?? 0;
        if (sum > c.held[x]) c.wins += 'ab'[x];
        c.held[x] = sum;
      });
      if (t === 9 + 10 * CONTESTS) c.note('winners', c.wins);
    },
  };
