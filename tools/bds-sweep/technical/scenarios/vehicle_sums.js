// V3 to the tick: blows of known strength at known ticks on boats and minecarts, without a player: when one breaks.
export const options = { spacing: 5, columns: 20, settle: 20, first: [8, 8] };
export const scenarios = {};
const SERIES = {
  '3 once': [[10, 3]], '4 once': [[10, 4]], '5 once': [[10, 5]], '40 once': [[10, 40]],
  ...Object.fromEntries([1, 2, 5, 8, 9, 10, 11].map((gap) => [`1 every ${gap}`, Array.from({ length: 40 }, (_, i) => [10 + i * gap, 1])])),
  // Sums of 41, 40 and 39 if a tick takes one.
  ...Object.fromEntries([9, 10, 11].map((wait) => [`2, then 3 after ${wait}`, [[10, 2], [10 + wait, 3]]])),
  '2 and 2 in one tick': [[10, 2], [10, 2]], '3 and 2 in one tick': [[10, 3], [10, 2]],
};
for (const kind of ['boat', 'chest_boat', 'minecart', 'chest_minecart', 'hopper_minecart', 'tnt_minecart', 'command_block_minecart'])
  for (const [name, blows] of Object.entries(SERIES))
    scenarios[`${kind}, ${name}`] = {
      ticks: Math.min(blows.at(-1)[0] + 30, 460),
      at: { 2: (c) => (c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 0, 0.5]))) },
      each(c, t) {
        if (t < 3 || c.gone) return;
        for (const [tick, strength] of blows) if (tick === t && c.one.isValid) {
          c.blows = (c.blows ?? 0) + 1;
          c.one.applyDamage(strength, { cause: 'entityAttack' });
        }
        if (!c.one.isValid) {
          c.gone = true;
          c.note('gone', [c.blows, c.entities([[-1, -1, -1], [1, 2, 1]]).filter((e) => e.typeId === 'minecraft:item').map((e) => c.stackOf(e))]);
        } else if (t === Math.min(blows.at(-1)[0] + 25, 455)) (c.note('stands', c.blows), c.one.remove(), (c.gone = true));
      },
    };
