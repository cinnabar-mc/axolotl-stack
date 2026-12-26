// Backlog B5: a ravager on BDS 1.26.71: whom its roar throws and hurts how far away, whom its horns reach, and where in its cell a flower
// stands (a ravager that is moved up to it step by step tells).
export const options = { players: ['BDSSweep'], stand: [[8.5, -60, 40.5]], settle: 20, areas: [[-16, -16, 143, 143]], time: 'midnight', rules: ['naturalregeneration false'] };
export const scenarios = {};
const P = 'BDSSweep';
const round = (n) => Math.round(n * 1e4) / 1e4;
const give = (one, effects) => {
  for (const [name, amplifier] of Object.entries(effects)) one.addEffect(name, 20000, { amplifier, showParticles: false });
  return one;
};
const HELD = { slowness: 255 };
// One roar after the other at the player: [name, mode, how far its middle is, a wall between].
const ROARS = [['survival', 1.5], ['survival', 3], ['survival', 5], ['survival', 5.2], ['survival', 5.35], ['survival', 6], ['creative', 2], ['creative', 4], ['adventure', 3], ['spectator', 3], ['survival', 3, true]];
let shift = 0;
for (const [mode, far, wall] of ROARS) {
  scenarios[`roar, ${mode} player ${far} away${wall ? ', wall between' : ''}`] = {
    origin: [8, -60, 40],
    shift,
    ticks: 60,
    at: {
      0(c) {
        c.run(`gamemode ${mode} ${P}`, false);
        c.run(`effect ${P} health_boost infinite 100 true`);
        c.run(`effect ${P} instant_health 1 20 true`);
        c.mark(`${mode} ${far}${wall ? ' wall' : ''}`);
        c.one = give(c.dimension.spawnEntity('minecraft:ravager', c.at([0.5, 0, 0.5])), HELD);
        c.player(P).teleport(c.at([0.5 + far, 0, 0.5]));
        if (wall) c.fill([2, 0, -2], [2, 4, 2], 'stone');
      },
      20: (c) => c.one.triggerEvent('minecraft:start_roar'),
      58: (c) => (c.one.remove(), wall && c.fill([2, 0, -2], [2, 4, 2], 'air')),
    },
    each(c, t) {
      const who = c.player(P);
      if (t < 5) return;
      const v = who.getVelocity();
      c.change('player speed', [v.x, v.y, v.z].map(round));
      c.change('player', [who.location.x - 8, who.location.y + 60, who.location.z - 40].map(round));
      c.change('health', who.getComponent('minecraft:health').currentValue);
    },
  };
  shift += 64;
}
// Its horns: a villager so far from its middle to middle; the second one is taken away as it swings and is put back later.
[2.4, 2.8, 3, 3.05, 3.1, 3.3, 3.6, 4].forEach((far, i) => {
  scenarios[`horns, villager ${far} away`] = {
    origin: [40, -60, 8 + 14 * i],
    ticks: 200,
    build: (c) => c.fill([-3, 0, -5], [9, 5, 5], 'stone').fill([-2, 0, -4], [8, 4, 4], 'air'),
    at: {
      2(c) {
        c.one = give(c.dimension.spawnEntity('minecraft:ravager', c.at([0.5, 0, 0.5])), HELD);
        for (let j = 0; j < 60; j++) {
          c.prey = c.dimension.spawnEntity('minecraft:villager_v2', c.at([0.5 + far, 0, 0.5]));
          if (!c.prey.hasComponent('minecraft:is_baby')) break;
          c.prey.remove();
        }
        give(c.prey, { ...HELD, health_boost: 100, instant_health: 10 });
      },
      198: (c) => [c.one, c.prey].forEach((e) => e.isValid && e.remove()),
    },
    each(c, t) {
      if (t < 3 || !c.prey?.isValid) return;
      c.change('health', round(c.prey.getComponent('minecraft:health').currentValue));
      if (t % 10 === 0) c.prey.teleport(c.at([0.5 + far, 0, 0.5]));
    },
  };
});
// 48 flowers, each approached from the west and then from the north, 0.02 nearer every other tick.
for (let i = 0; i < 48; i++) {
  const [kind, x, z] = [['poppy', 'dandelion', 'short_grass', 'fern'][i % 4], 72 + 9 * (i % 7) + (i % 3), 8 + 9 * Math.floor(i / 7) + (i % 2)];
  scenarios[`${kind} at ${x} ${z}`] = {
    origin: [x, -60, z],
    ticks: 200,
    at: {
      2: (c) => (c.one = give(c.dimension.spawnEntity('minecraft:ravager', c.at([-2, 0, 0.5])), HELD)),
    },
    each(c, t) {
      if (t < 5 || !c.one?.isValid || t > 196) return void (t > 196 && c.one?.isValid && c.one.remove());
      const [half, first] = [Math.floor(t / 100), t % 100];
      if (first === 5) (c.one.teleport(c.at(half ? [0.5, 0, -2] : [-2, 0, 0.5])), c.set([0, 0, 0], kind), (c.found = false));
      if (first < 8 || c.found) return;
      if (c.describe([0, 0, 0]) === 'air') {
        c.found = true;
        c.note(half ? 'from the north' : 'from the west', round((half ? c.one.location.z - z : c.one.location.x - x) + 0.975));
        return;
      }
      // Its side from -0.2 on.
      const side = -0.2 + 0.02 * (first - 8) * 0.5;
      if (first % 2 === 0) c.one.teleport(c.at(half ? [0.5, 0, side - 0.975] : [side - 0.975, 0, 0.5]));
    },
  };
}
