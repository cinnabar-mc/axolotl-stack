// Backlog B5: what a client hears of a piglin and a pillager that shoot a crossbow on BDS 1.26.71 (each at what it hunts, 5 blocks away).
export const options = { players: ['BDSSweep'], stand: [[20.5, -60, 40.5]], settle: 20, areas: [[0, 0, 63, 63]], time: 'midnight', rules: ['naturalregeneration false'] };
export const scenarios = {};
for (const [i, [kind, prey]] of [['pillager', 'iron_golem'], ['piglin', 'wither_skeleton']].entries())
  scenarios[kind] = {
    origin: [8 + 24 * i, -60, 8],
    ticks: 260,
    at: {
      2(c) {
        for (let j = 0; j < 60; j++) {
          c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 0, 0.5]));
          if (!c.one.hasComponent('minecraft:is_baby')) break;
          c.one.remove();
        }
        c.one.addTag('now');
        c.run('replaceitem entity @e[tag=now] slot.weapon.mainhand 0 crossbow');
        c.one.removeTag('now');
        c.prey = c.dimension.spawnEntity(`minecraft:${prey}`, c.at([5.5, 0, 0.5]));
        for (const one of [c.one, c.prey]) for (const effect of ['slowness', 'weakness', 'resistance']) one.addEffect(effect, 20000, { amplifier: 255, showParticles: false });
      },
    },
  };
