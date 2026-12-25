// M8, without players, at night: how long mobs take to stomp turtle eggs and how many break at once; how slimes float; how far a
// zoglin's hit throws, and a hoglin's, against a husk's.
export const options = { settle: 40, areas: [], rules: ['dofiretick false', 'mobgriefing true', 'dodaylightcycle false', 'naturalregeneration false'], time: 'midnight' };
export const scenarios = {};
const TICKS = 1100;
const r = (n) => Math.round(n * 1e3) / 1e3;
const still = (e) => e.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
const grown = (c, kind, at) => {
  for (let i = 0; i < 200; i++) {
    const one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at(at));
    if (!one.hasComponent('minecraft:is_baby')) return one;
    one.remove();
  }
};
let n = 0;
const cell = (name, build, each, size = 9) => {
  const at = n++;
  scenarios[name] = {
    origin: [4 + 26 * (at % 6), -59, 4 + 26 * Math.floor(at / 6)],
    ticks: TICKS,
    build: (c) => c.fill([-1, -1, -1], [size + 1, 5, 5], 'glass').fill([0, -1, 0], [size, -1, 4], 'sand').fill([0, 0, 0], [size, 4, 4], 'air').fill([0, -2, 0], [size, -2, 4], 'glass'),
    at: { 20: build, [TICKS - 1]: (c) => (c.all ?? []).forEach((e) => e.isValid && e.remove()) },
    each: (c, t) => t > 20 && each(c, t),
  };
};
for (const kind of ['zombie', 'husk', 'zombie_pigman', 'zombie_villager_v2', 'skeleton'])
  for (const i of kind === 'skeleton' ? [0] : [0, 1, 2])
    cell(`${kind} and eggs, ${i}`, (c) => {
      c.run(`setblock ${c.text([7, 0, 2])} turtle_egg ["turtle_egg_count"="four_egg"]`);
      c.all = [grown(c, kind, [1.5, 0, 2.5])];
    }, (c) => {
      const [one] = c.all;
      c.change('eggs', c.describe([7, 0, 2]));
      if (one.isValid && c.describe([7, 0, 2]).startsWith('turtle')) c.change('far off', Math.round(Math.hypot(one.location.x - c.origin.x - 7.5, one.location.z - c.origin.z - 2.5) * 5) / 5);
    });
for (const [kind, liquid, immune] of [['slime', 'water'], ['slime', 'lava'], ['magma_cube', 'water'], ['magma_cube', 'lava'], ['slime', 'lava', true]])
  cell(`${kind}${immune ? ' that fire does not hurt' : ''} in ${liquid}`, (c) => {
    c.fill([0, 0, 0], [9, 3, 4], liquid);
    c.all = [c.dimension.spawnEntity(`minecraft:${kind}`, c.at([4.5, 1, 2.5]), { spawnEvent: 'spawn_medium' })];
    c.all[0].addEffect('resistance', 20000, { amplifier: 255, showParticles: false });
    if (immune) c.all[0].addEffect('fire_resistance', 20000, { showParticles: false });
  }, (c, t) => {
    const [one] = c.all;
    if (t < 160 && one.isValid) c.note('at', [r(one.location.y - c.origin.y), r(one.getVelocity().y)]);
  });
for (const kind of ['zoglin', 'husk', 'hoglin'])
  for (const i of [0, 1, 2])
    cell(`${kind} hits, ${i}`, (c) => {
      const prey = grown(c, 'villager_v2', [2.5, 0, 2.5]);
      prey.addEffect('regeneration', 20000, { amplifier: 10, showParticles: false });
      prey.addEffect('resistance', 20000, { amplifier: 3, showParticles: false });
      still(prey);
      const one = grown(c, kind, [0.5, 0, 2.5]);
      // A hoglin hunts players only, but it strikes back.
      if (kind === 'hoglin') one.applyDamage(1, { cause: 'entityAttack', damagingEntity: prey });
      c.all = [one, prey];
      c.health = prey.getComponent('minecraft:health').currentValue;
      c.track = undefined;
    }, (c, t) => {
      const [one, prey] = c.all;
      if (!prey.isValid || !one.isValid) return void c.change('stands', [one.isValid, prey.isValid]);
      const health = prey.getComponent('minecraft:health').currentValue;
      const { x, y, z } = prey.location;
      if (c.track) {
        c.track.path.push([r(Math.hypot(x - c.track.x, z - c.track.z)), r(y - c.track.y)]);
        // Back where it stood, before the next one falls.
        if (c.track.path.length === 12) {
          c.note('hit', [c.track.cost, c.track.path]);
          c.track = undefined;
          prey.teleport(c.at([2.5, 0, 2.5]));
          one.teleport(c.at([0.5, 0, 2.5]));
        }
      } else if (health < c.health) c.track = { cost: r(c.health - health), x: c.origin.x + 2.5, y: c.origin.y, z: c.origin.z + 2.5, path: [[r(Math.hypot(x - c.origin.x - 2.5, z - c.origin.z - 2.5)), r(y - c.origin.y)]] };
      c.health = health;
    });
options.areas = [[0, 0, 160, 26 * Math.ceil(n / 6) + 8]];
