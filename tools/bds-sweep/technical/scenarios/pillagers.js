// Backlog B5: pillagers, vindicators and a ravager by themselves on BDS 1.26.71: loading with and without a target, holding ground,
// patrol captains and followers walking, celebrating, a banner on the ground, a vindicator's name. A creative client watches (technical_wire.py seen
// by the marks); what each mob does is read from its place, its target and the arrows.
import { world, ItemStack } from '@minecraft/server';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[40.5, -42, 60.5]], settle: 20, areas: [[0, 0, 127, 127]], time: 'midnight', rules: ['naturalregeneration false', 'mobgriefing true'] };
export const scenarios = {};
const TICKS = 1500;
const round = (n) => Math.round(n * 1e3) / 1e3;
const arrows = [];
world.afterEvents.entitySpawn.subscribe(({ entity }) => entity.isValid && entity.typeId === 'minecraft:arrow' && arrows.push(entity));
const hurt = [];
world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => hurt.push([hurtEntity.id, damage, damageSource.cause]));
const give = (one, effects) => {
  for (const [name, amplifier] of Object.entries(effects)) one.addEffect(name, 20000, { amplifier, showParticles: false });
  return one;
};
const HELD = { slowness: 255 };
const SAFE = { slowness: 255, weakness: 255, resistance: 255 };
let lane = 0;
const hall = (name, { put, at = {}, each, build, open, origin }) => {
  const n = lane++;
  scenarios[name] = {
    origin: origin ?? [8 + 31 * Math.floor(n / 9), -60, 8 + 11 * (n % 9)],
    ticks: TICKS,
    build(c) {
      if (!open) c.fill([-4, -4, -5], [25, 7, 5], 'stone').fill([-3, 0, -4], [24, 6, 4], 'air');
      build?.(c);
    },
    at: {
      2(c) {
        c.who = {};
        c.put = (label, kind, [x, y, z], effects = {}, event) => {
          for (let i = 0; i < 60; i++) {
            const one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([x, y, z]), event ? { spawnEvent: event } : undefined);
            if (!one.hasComponent('minecraft:is_baby')) return give((c.who[label] = one), effects);
            one.remove();
          }
        };
        put(c);
      },
      ...at,
      1: (c) => c.entities([[-3, 0, -4], [24, 6, 4]]).forEach((e) => e.typeId !== 'minecraft:player' && e.remove()),
      [TICKS - 1]: (c) => Object.values(c.who).forEach((e) => e.isValid && e.remove()),
    },
    each(c, t) {
      if (t < 3) return;
      for (const arrow of [...arrows]) {
        if (!arrow.isValid) {
          arrows.splice(arrows.indexOf(arrow), 1);
          continue;
        }
        const { x, y, z } = arrow.location;
        const from = [x - c.origin.x, y - c.origin.y, z - c.origin.z];
        if (from[0] < -4 || from[0] > 25 || Math.abs(from[2]) > 5) continue;
        arrows.splice(arrows.indexOf(arrow), 1);
        const v = arrow.getVelocity();
        c.note('arrow', [from.map(round), [v.x, v.y, v.z].map(round)]);
      }
      for (const [label, one] of Object.entries(c.who)) {
        if (!one.isValid) {
          c.change(label, 'gone');
          continue;
        }
        for (const row of hurt.filter(([id]) => id === one.id)) (hurt.splice(hurt.indexOf(row), 1), c.note(`${label} hurt`, [round(row[1]), row[2]]));
        c.change(`${label} looks at`, one.target ? Object.entries(c.who).find(([, other]) => other.id === one.target.id)?.[0] ?? one.target.typeId.slice(10) : 'nobody');
        c.change(`${label} turned`, [round(one.getRotation().y), round(one.getRotation().x)]);
        const { x, y, z } = one.location;
        c.change(label, [round(x - c.origin.x), round(y - c.origin.y), round(z - c.origin.z)]);
      }
      each?.(c, t);
    },
  };
};
const FOLLOWER = 'minecraft:spawn_as_patrol_follower';
hall('pillager alone', { put: (c) => c.put('pillager', 'pillager', [0.5, 0, 0.5], HELD) });
for (const far of [5, 7.9, 9, 12]) hall(`pillager and a villager ${far} away`, { put: (c) => (c.put('pillager', 'pillager', [0.5, 0, 0.5], HELD), c.put('villager', 'villager_v2', [0.5 + far, 0, 0.5], SAFE)) });
hall('pillager free, villager 14 away', { put: (c) => (c.put('pillager', 'pillager', [0.5, 0, 0.5]), c.put('villager', 'villager_v2', [14.5, 0, 0.5], SAFE)) });
// A calm follower has no weapon goal: its ground is all it has. The villager comes nearer every 100 ticks.
const NEARER = [15, 13, 11, 10.6, 10.3, 10.1, 9.9, 9.7, 9, 6];
hall('calm follower, a villager comes nearer', {
  put(c) {
    c.put('pillager', 'pillager', [0.5, 0, 0.5], HELD, FOLLOWER).triggerEvent('minecraft:calm');
    c.put('near', 'pillager', [0.5, 0, 3.5], HELD, FOLLOWER).triggerEvent('minecraft:calm');
    c.put('villager', 'villager_v2', [15.5, 0, 0.5], SAFE);
  },
  each: (c, t) => t % 100 === 0 && NEARER[t / 100 - 1] && (c.who.villager.teleport(c.at([0.5 + NEARER[t / 100 - 1], 0, 0.5])), c.note('villager put', NEARER[t / 100 - 1])),
});
// Those around it that cannot see the villager: at 7.5 and at 8.5 behind a wall.
hall('calm follower that may walk', {
  put(c) {
    c.put('pillager', 'pillager', [0.5, 0, 0.5], {}, FOLLOWER).triggerEvent('minecraft:calm');
    c.put('villager', 'villager_v2', [15.5, 0, 0.5], SAFE);
  },
  each: (c, t) => t % 100 === 0 && NEARER[t / 100 - 1] && (c.who.villager.teleport(c.at([0.5 + NEARER[t / 100 - 1], 0, 0.5])), c.note('villager put', NEARER[t / 100 - 1])),
});
hall('calm followers behind a wall', {
  build: (c) => c.fill([4, 0, -4], [4, 6, -1], 'stone').fill([-3, 0, -1], [4, 6, -1], 'stone'),
  put(c) {
    c.put('pillager', 'pillager', [9.5, 0, 1.5], HELD, FOLLOWER).triggerEvent('minecraft:calm');
    c.put('at 7.6', 'pillager', [2.5, 0, -1.5], HELD, FOLLOWER).triggerEvent('minecraft:calm');
    c.put('at 9.7', 'pillager', [0.3, 0, -1.5], HELD, FOLLOWER).triggerEvent('minecraft:calm');
    c.put('vindicator at 6', 'vindicator', [3.4, 0, -1.7], HELD);
    c.put('villager', 'villager_v2', [15.5, 0, 1.5], SAFE);
  },
});
hall('calm follower, hit by a snowball', {
  put: (c) => (c.put('pillager', 'pillager', [0.5, 0, 0.5], HELD, FOLLOWER).triggerEvent('minecraft:calm'), c.put('villager', 'villager_v2', [7, 0, 0.5], SAFE)),
  each(c, t) {
    if (t === 200) c.dimension.spawnEntity('minecraft:snowball', c.at([0.5, 3, 0.5])).applyImpulse({ x: 0, y: -0.5, z: 0 });
    if (t === 600) c.who.pillager.applyDamage(1);
  },
});
for (const kind of ['pillager', 'vindicator', 'evocation_illager', 'witch', 'ravager'])
  hall(`celebrating ${kind}s`, {
    put(c) {
      for (let i = 0; i < 5; i++) c.put(`${kind} ${i}`, kind, [0.5 + 4.5 * i, 0, 0.5]);
      Object.values(c.who).forEach((one) => one.triggerEvent('minecraft:start_celebrating'));
    },
  });
hall('a banner on the ground', {
  put(c) {
    c.put('captain', 'pillager', [8.5, 0, 0.5], {}, 'minecraft:spawn_as_illager_captain');
    c.put('pillager', 'pillager', [6.5, 0, 0.5]);
    c.put('vindicator', 'vindicator', [10.5, 0, 0.5]);
  },
  each(c, t) {
    if (t === 60) c.who.captain.kill();
    for (const [label, one] of Object.entries(c.who)) if (one.isValid) c.change(`${label} leads`, one.hasComponent('minecraft:is_illager_captain'));
    c.change('on the ground', c.entities([[-3, 0, -4], [24, 6, 4]]).filter((e) => e.typeId === 'minecraft:item').map((e) => c.stackOf(e)).sort());
  },
});
for (const [name, tag] of [['Johnny', 'Johnny'], ['johnny', 'johnny'], ['Johnny by script', '']])
  hall(`a vindicator named ${name}`, {
    put(c) {
      if (tag) c.run(`summon vindicator ${c.text([0, 0, 0])} 0 0 minecraft:entity_spawned ${tag}`);
      else c.put('vindicator', 'vindicator', [0.5, 0, 0.5]).nameTag = 'Johnny';
      c.who.vindicator = c.entities([[-3, 0, -4], [24, 6, 4]]).find((e) => e.typeId === 'minecraft:vindicator');
      give(c.who.vindicator, HELD);
      c.put('cow', 'cow', [6.5, 0, 0.5], SAFE);
      c.put('pillager', 'pillager', [3.5, 0, 2.5], SAFE);
    },
  });
