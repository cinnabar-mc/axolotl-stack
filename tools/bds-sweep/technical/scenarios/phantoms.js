// M12: a phantom over a still survival player at midnight: where it is every tick, and when it hurts; under the open sky, under glass
// (which it sees through but does not pass) and under stone.
export const options = { players: ['BDSSweep'], stand: [[80.5, -60, 80.5]], settle: 60, time: 'midnight', areas: [], rules: ['mobgriefing false', 'dodaylightcycle false', 'naturalregeneration false'] };
export const scenarios = {};
const P = 'BDSSweep';
const TICKS = 1100;
const r = (n) => Math.round(n * 1e3) / 1e3;
let shift = 0;
for (const roof of ['none', 'glass', 'stone']) {
  scenarios[`roof of ${roof}`] = {
    origin: [80, -60, 80],
    shift: shift * (TICKS + 10),
    ticks: TICKS,
    build(c) {
      c.dimension.getEntities({ type: 'minecraft:phantom' }).forEach((e) => e.remove());
      c.run(`gamemode survival ${P}`, false);
      c.run(`effect ${P} clear`, false);
      c.run(`effect ${P} health_boost infinite 100 true`, false);
      c.run(`effect ${P} instant_health 1 20 true`, false);
      c.run(`tp ${P} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y} ${c.origin.z + 0.5}`, false);
      c.fill([-4, 4, -4], [4, 4, 4], roof === 'none' ? 'air' : roof);
      c.health = 0;
    },
    at: { 20: (c) => (c.one = c.dimension.spawnEntity('minecraft:phantom', c.at([0.5, 24, 0.5]))), [TICKS - 1]: (c) => c.one.isValid && c.one.remove() },
    each(c, t) {
      if (t < 21 || !c.one.isValid) return;
      const { x, y, z } = c.one.location;
      c.note('at', [r(x - c.origin.x), r(y - c.origin.y), r(z - c.origin.z), Math.round(c.one.getRotation().y)]);
      const health = c.player(P).getComponent('minecraft:health').currentValue;
      if (health < c.health) c.note('hurts', r(c.health - health));
      c.health = health;
    },
  };
  shift += 1;
}
