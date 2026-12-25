// M4 and M5: who is still there after two minutes at growing distances from the only player: mobs as they come, named by
// a script, by /summon, holding an item they picked up, in a boat, tamed, hurt, fed. Simulation distance 12, so that all ticks.
const P = 'BDSSweep';
export const options = { players: [P], stand: [[0.5, -60, 0.5]], settle: 100, time: 'midnight', areas: [] };
export const scenarios = {};
const LONG = 2400;
const WHO = {
  zombie: ['zombie'], 'zombie named by a script': ['zombie', (c, e) => (e.nameTag = 'Named')], 'zombie named by /summon': ['zombie', undefined, 'Named'], 'zombie by /summon': ['zombie', undefined, ''], 'cow by /summon': ['cow', undefined, ''],
  'zombie with a sword it was given': ['zombie', (c, e) => c.run(`replaceitem entity @e[type=zombie,x=${e.location.x},y=${e.location.y},z=${e.location.z},r=1,c=1] slot.weapon.mainhand 0 iron_sword`, false)],
  'zombie in a boat': ['zombie', (c, e) => c.dimension.spawnEntity('minecraft:boat', e.location).getComponent('minecraft:rideable').addRider(e)],
  creeper: ['creeper'], enderman: ['enderman'], bat: ['bat'], cow: ['cow'], 'cow named by a script': ['cow', (c, e) => (e.nameTag = 'Named')], wolf: ['wolf'], villager: ['villager_v2'], cod: ['cod'], squid: ['squid'], piglin: ['piglin'], iron_golem: ['iron_golem'],
};
const FAR = [20, 30, 34, 42, 46, 52, 56, 64, 80, 100, 126, 130, 140];
Object.entries(WHO).forEach(([who, [kind, act, name]], i) => {
  FAR.forEach((far, j) => {
    // Every kind on a ray of its own; rays are five blocks apart from 20 blocks on.
    const turn = ((i + (j % 2) / 2) * 2 * Math.PI) / Object.keys(WHO).length;
    const at = [Math.round(far * Math.sin(turn)), -60, Math.round(far * Math.cos(turn))];
    scenarios[`${who}, ${far} away`] = {
      origin: at,
      ticks: LONG + 5,
      build(c) {
        c.fill([-1, 0, -1], [1, 3, 1], 'glass').fill([0, 0, 0], [0, 2, 0], ['cod', 'squid'].includes(kind) ? 'water' : 'air');
      },
      at: {
        2(c) {
          c.far = Math.round(Math.hypot(at[0], at[2]) * 10) / 10;
          c.note('really', c.far);
          if (name !== undefined) c.run(`summon ${kind} ${name} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y} ${c.at([0, 0, 0]).z + 0.5}`);
          else c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 0, 0.5]));
        },
        3(c) {
          [c.one] = c.dimension.getEntities({ type: `minecraft:${kind}`, location: c.at([0.5, 0, 0.5]), maxDistance: 1.6 });
          c.note('there', !!c.one);
          if (c.one) act?.(c, c.one);
        },
        [LONG + 3]: (c) => c.one?.isValid && c.one.remove(),
      },
      each(c, t) {
        if (t > 4 && t < LONG + 3 && c.one && !c.gone && !c.one.isValid) c.note('gone', (c.gone = t));
      },
    };
  });
});
