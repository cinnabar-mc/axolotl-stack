// M12, without players: how bees, allays, parrots, bats and phantoms fly by themselves in a glass hall: where each is every tick, and which
// way it faces.
export const options = { settle: 60, areas: [[0, 0, 150, 92]], rules: ['mobgriefing false', 'dodaylightcycle false'], time: 'noon' };
export const scenarios = {};
const r = (n) => Math.round(n * 1e3) / 1e3;
const TICKS = 620;
let n = 0;
for (const [kind, ...ways] of [['bee', 0, 1, 'swift', 'slow'], ['allay', 0, 1, 'swift', 'slow'], ['parrot', 0, 1, 'swift'], ['bat', 0, 1], ['phantom', 0, 1]])
  for (const i of ways) {
    const at = n++;
    scenarios[`${kind}, ${i}`] = {
      origin: [4 + 28 * (at % 5), -59, 4 + 28 * Math.floor(at / 5)],
      ticks: TICKS,
      // A phantom burns by day.
      build: (c) => (c.run(`fill ${c.text([0, 0, 0])} ${c.text([24, 14, 24])} glass hollow`), c.fill([1, 14, 1], [23, 14, 23], 'stone')),
      at: {
        10(c) {
          for (let k = 0; k < 40; k++) {
            c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([12.5, 5, 12.5]));
            if (!c.one.hasComponent('minecraft:is_baby')) break;
            c.one.remove();
          }
          // Does its movement speed count at all?
          if (i === 'swift') c.one.addEffect('speed', 20000, { amplifier: 4, showParticles: false });
          if (i === 'slow') c.one.addEffect('slowness', 20000, { amplifier: 3, showParticles: false });
        },
        [TICKS - 1]: (c) => c.one.isValid && c.one.remove(),
      },
      each(c, t) {
        if (t < 11 || !c.one.isValid) return;
        const { x, y, z } = c.one.location;
        c.note('at', [r(x - c.origin.x), r(y - c.origin.y), r(z - c.origin.z), Math.round(c.one.getRotation().y)]);
      },
    };
  }
