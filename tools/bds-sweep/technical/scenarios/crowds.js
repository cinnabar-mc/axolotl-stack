// M3: cows and minecarts, more and more of them in one block with glass around, for a minute: who is hurt, and how often.
export const options = { spacing: 6, columns: 6, settle: 20, first: [8, 8] };
export const scenarios = {};
for (const [kind, wide] of [['cow', 1], ['chicken', 1], ['item', 1], ['minecart', 1], ['villager_v2', 1], ['zombie', 1]])
  for (const count of [10, 23, 24, 25, 30, 50])
    scenarios[`${count} of ${kind}`] = {
      ticks: 1210,
      build(c) {
        c.fill([-1, 0, -1], [wide, 3, 1], 'glass').fill([0, 0, 0], [0, 3, 0], 'air');
      },
      at: {
        2(c) {
          c.all = [];
          for (let i = 0; i < count; i++) {
            if (kind === 'item') c.all.push(c.drop([0, 1, 0], 'wooden_sword'));
            else c.all.push(c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, kind === 'minecart' ? 0.46 : 0.1, 0.5])));
          }
          if (kind === 'zombie') c.all.forEach((e) => e.addEffect('fire_resistance', 20000));
        },
        1208: (c) => c.all.forEach((e) => e?.isValid && e.remove()),
      },
      each(c, t) {
        if (t < 3 || t > 1207) return;
        const left = c.all.filter((e) => e?.isValid);
        c.change('left', left.length);
        if (kind !== 'item' && kind !== 'minecart') c.change('hurt', left.filter((e) => e.getComponent('minecraft:health').currentValue < e.getComponent('minecraft:health').effectiveMax).length);
        if (t % 100 === 0) c.note('inside', left.filter((e) => Math.abs(e.location.x - c.origin.x - 0.5) < 0.5 && Math.abs(e.location.z - c.origin.z - 0.5) < 0.5).length);
      },
    };
