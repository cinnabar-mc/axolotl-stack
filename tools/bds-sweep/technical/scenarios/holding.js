// Backlog B5: when a calm patrol follower or captain takes its weapon up again on BDS 1.26.71: its target comes near, others do, or
// something hits it. Every scene is out of the others' sight and reach. The client is told when it aims (actor flag 88).
export const options = { players: ['BDSSweep'], stand: [[68.5, -60, 102.5]], settle: 20, areas: [[0, 0, 127, 239]], time: 'midnight', rules: ['naturalregeneration false'] };
export const scenarios = {};
const FOLLOWER = 'minecraft:spawn_as_patrol_follower';
let n = 0;
const give = (one, effects) => {
  for (const [name, amplifier] of Object.entries(effects)) one.addEffect(name, 20000, { amplifier, showParticles: false });
  return one;
};
// `steps`: how far the villager stands from the first member, 80 ticks each.
const scene = (name, members, steps, more = {}) => {
  const i = n++;
  const origin = [8 + 40 * (i % 3), -60, 8 + 26 * Math.floor(i / 3)];
  scenarios[name] = {
    origin,
    ticks: 80 * steps.length + 20,
    at: {
      2(c) {
        c.who = members.map(([at, { free, kind = 'pillager', event = FOLLOWER } = {}]) => {
          const one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at(at), { spawnEvent: event });
          one.triggerEvent('minecraft:calm');
          return free ? one : give(one, { slowness: 255 });
        });
        for (let j = 0; j < 60; j++) {
          c.villager = c.dimension.spawnEntity('minecraft:villager_v2', c.at([0.5 + steps[0], 0, 0.5]));
          if (!c.villager.hasComponent('minecraft:is_baby')) break;
          c.villager.remove();
        }
        give(c.villager, { slowness: 255, resistance: 255 });
      },
      [80 * steps.length + 18]: (c) => [...c.who, c.villager].forEach((e) => e.isValid && e.remove()),
    },
    each(c, t) {
      if (t < 3 || !c.villager?.isValid) return;
      const far = steps[Math.floor(t / 80)];
      if (far === undefined) return;
      if (t % 80 === 0) (c.mark(`${name} ${far}`), c.note('villager put', far));
      c.villager.teleport(c.at([0.5 + far, 0, 0.5]));
      more.each?.(c, t);
      c.who.forEach((one, j) => c.change(`member ${j}`, one.isValid ? [one.location.x - origin[0], one.location.z - origin[2]].map((v) => Math.round(v * 10) / 10) : 'gone'));
    },
  };
};
const COMING = [14, 12, 10.2, 9.8, 9, 6];
const A = [0.5, 0, 0.5];
scene('alone', [[A]], COMING);
scene('two', [[A], [[0.5, 0, 3.5]]], COMING);
scene('two, 7.9 apart', [[A], [[0.5, 0, 8.4]]], COMING);
scene('two, 8.1 apart', [[A], [[0.5, 0, 8.6]]], COMING);
scene('alone, free', [[A, { free: true }]], COMING);
scene('alone, near from the start', [[A]], [6, 6, 6]);
scene('two, near from the start', [[A], [[0.5, 0, 3.5]]], [6, 6, 6]);
scene('a captain alone', [[A, { event: 'minecraft:promote_to_patrol_captain' }]], COMING);
scene('a captain and a follower', [[A, { event: 'minecraft:promote_to_patrol_captain' }], [[0.5, 0, 3.5]]], COMING);
const struck = (name, blow) => scene(`struck: ${name}`, [[A]], [13, 13, 13], { each: (c, t) => t === 120 && (c.mark(`struck ${name}`), blow(c, c.who[0])) });
const thrown = (c, owner) => {
  const ball = c.dimension.spawnEntity('minecraft:snowball', c.at([0.5, 3.2, 0.5]));
  const flight = ball.getComponent('minecraft:projectile');
  if (owner) flight.owner = owner;
  flight.shoot({ x: 0, y: -0.6, z: 0 });
};
struck('by the villager', (c, one) => one.applyDamage(1, { cause: 'entityAttack', damagingEntity: c.villager }));
struck('by a player', (c, one) => one.applyDamage(1, { cause: 'entityAttack', damagingEntity: c.player('BDSSweep') }));
struck('by nobody', (c, one) => one.applyDamage(1, { cause: 'magic' }));
struck('by a snowball of the villager', (c) => thrown(c, c.villager));
struck('by a snowball of a player', (c) => thrown(c, c.player('BDSSweep')));
struck('by a snowball of nobody', (c) => thrown(c));
scene('two, 8.5 apart', [[A], [[0.5, 0, 9]]], COMING);
scene('two, 9 apart', [[A], [[0.5, 0, 9.5]]], COMING);
scene('two, 12 apart', [[A], [[0.5, 0, 12.5]]], COMING);
// The second one stands in a closed room: it learns of the villager from the first alone.
const room = (c, t) => t === 3 && c.fill([-2, 0, 3], [3, 4, 8], 'stone').fill([-1, 0, 4], [2, 3, 7], 'air');
scene('two, one in a closed room', [[A], [[0.5, 0, 5.5]]], COMING, { each: room });
scene('a pillager and a vindicator', [[A], [[0.5, 0, 3.5], { kind: 'vindicator' }]], COMING);
// Something that fights hits it.
const enemy = (name, kind) => scene(`struck: in a fight with ${name}`, [[A]], [13, 13, 13, 13], { each(c, t) {
  if (t === 40) c.foe = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([-1.2, 0, 0.5]));
  if (c.foe?.isValid && c.who[0].isValid) c.change('health', c.who[0].getComponent('minecraft:health').currentValue);
  if (t === 330) c.foe?.isValid && c.foe.remove();
} });
enemy('an iron golem', 'iron_golem');
struck('by a zombie, as told', (c, one) => { const z = c.dimension.spawnEntity('minecraft:zombie', c.at([4.5, 0, 6.5])); one.applyDamage(1, { cause: 'entityAttack', damagingEntity: z }); z.remove(); });
