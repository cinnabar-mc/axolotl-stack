// Backlog B5: witches on BDS 1.26.71: which potion they throw at whom from how far, with its first place and speed, and when they
// drink what. Iron golems that cannot move are their targets, and a survival player at the end. A second client watches.
import { world } from '@minecraft/server';

const P = 'BDSSweep';
const W = 'BDSWatch';
export const options = { players: [W, P], stand: [[40.5, -42, 60.5], [40.5, -42, 64.5]], settle: 20, areas: [[0, 0, 127, 127]], time: 'midnight', rules: ['naturalregeneration false', 'dofiretick false'] };
export const scenarios = {};
const TICKS = 1500;
const round = (n) => Math.round(n * 1e3) / 1e3;
const thrown = [];
world.afterEvents.entitySpawn.subscribe(({ entity }) => entity.isValid && entity.typeId === 'minecraft:splash_potion' && thrown.push(entity));
const hurt = [];
world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => hurt.push([hurtEntity.id, damage, damageSource.cause]));
const give = (one, effects) => {
  for (const [name, amplifier] of Object.entries(effects)) one.addEffect(name, 20000, { amplifier, showParticles: false });
  return one;
};
const HELD = { slowness: 255 };
let lane = 0;
const hall = (name, { put, each, build }) => {
  const n = lane++;
  scenarios[name] = {
    origin: [8 + 31 * Math.floor(n / 9), -60, 8 + 11 * (n % 9)],
    ticks: TICKS,
    build(c) {
      c.fill([-4, -4, -5], [25, 7, 5], 'stone').fill([-3, 0, -4], [24, 6, 4], 'air');
      build?.(c);
    },
    at: {
      2(c) {
        c.who = {};
        c.put = (label, kind, [x, y, z], effects = {}) => give((c.who[label] = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([x, y, z]))), effects);
        put(c);
      },
      [TICKS - 1]: (c) => Object.values(c.who).forEach((e) => e.isValid && e.typeId !== 'minecraft:player' && e.remove()),
    },
    each(c, t) {
      if (t < 3) return;
      c.flying ??= [];
      for (const one of [...thrown]) {
        if (!one.isValid) {
          thrown.splice(thrown.indexOf(one), 1);
          continue;
        }
        const { x, y, z } = one.location;
        const at = [x - c.origin.x, y - c.origin.y, z - c.origin.z];
        if (at[0] < -4 || at[0] > 25 || Math.abs(at[2]) > 5) continue;
        thrown.splice(thrown.indexOf(one), 1);
        const v = one.getVelocity();
        c.flying.push(one);
        c.note('potion', [at.map(round), [v.x, v.y, v.z].map(round)]);
      }
      for (const one of c.flying) {
        if (!one.isValid) c.note('breaks', '');
        else if (t < 200) {
          const [p, v] = [one.location, one.getVelocity()];
          c.note('flies', [p.x - c.origin.x, p.y - c.origin.y, p.z - c.origin.z, v.x, v.y, v.z].map((n) => Math.round(n * 1e4) / 1e4));
        }
      }
      c.flying = c.flying.filter((one) => one.isValid);
      for (const [label, one] of Object.entries(c.who)) {
        if (!one.isValid) {
          c.change(label, 'gone');
          continue;
        }
        for (const row of hurt.filter(([id]) => id === one.id)) (hurt.splice(hurt.indexOf(row), 1), c.note(`${label} hurt`, [round(row[1]), row[2]]));
        c.change(`${label} looks at`, one.target ? one.target.typeId.slice(10) : 'nobody');
        c.change(`${label} feels`, one.getEffects().map((e) => e.typeId.replace('minecraft:', '')).filter((e) => !['slowness', 'health_boost'].includes(e) || (label !== 'witch' && e === 'slowness' && !one.held)).sort());
        const { x, y, z } = one.location;
        c.change(label, [round(x - c.origin.x), round(y - c.origin.y), round(z - c.origin.z)]);
      }
      each?.(c, t);
    },
  };
};
// The golem stands in a pit of its own shape: it needs no slowness, which the witch looks for.
const pen = (x) => (c) => c.fill([x - 1, 0, -2], [x + 1, 0, 2], 'iron_bars').fill([x - 1, 0, -1], [x + 1, 0, 1], 'air');
const golem = (c, far) => c.put('golem', 'iron_golem', [0.5 + far, 0, 0.5], { weakness: 255, health_boost: 100, regeneration: 5 });
for (const far of [5, 7.5, 9]) hall(`golem ${far} away`, { put: (c) => (c.put('witch', 'witch', [0.5, 0, 0.5], { ...HELD, resistance: 255 }), golem(c, far)), each: (c, t) => t % 20 === 0 && c.who.golem.isValid && (c.who.golem.teleport(c.at([0.5 + far, 0, 0.5])), t % 200 === 0 && ['poison', 'slowness', 'weakness'].forEach((e) => c.who.golem.removeEffect(e))) });
// A poisoned target that is never weak for long: every throw may be weakness (one in four) or harming.
for (const far of [2, 2.4, 2.5, 2.6, 2.7, 2.8, 2.95, 3.05])
  hall(`poisoned snow golem ${far} away`, {
    put: (c) => (c.put('witch', 'witch', [0.5, 0, 0.5], { ...HELD, resistance: 255 }), c.put('golem', 'snow_golem', [0.5 + far, 0, 0.5], { health_boost: 100, regeneration: 20, poison: 0, slowness: 255 })),
    each(c, t) {
      if (!c.who?.golem?.isValid) return;
      c.who.golem.teleport(c.at([0.5 + far, 0, 0.5]));
      if (c.who.golem.getEffect('weakness')) (c.note('weak', ''), c.who.golem.removeEffect('weakness'));
    },
  });
hall('hurt witches', { put: (c) => [...Array(20).keys()].forEach((i) => (c.put(`witch ${i}`, 'witch', [-2.5 + 1.2 * i, 0, i % 2 ? 2.5 : -1.5], HELD).applyDamage(12))) });
hall('witches under water', { build: (c) => c.fill([-3, 0, -4], [24, 5, 4], 'water'), put: (c) => [...Array(10).keys()].forEach((i) => c.put(`witch ${i}`, 'witch', [-2.5 + 2.4 * i, 0, 0.5], HELD)) });
for (const block of ['magma', 'campfire', 'soul_campfire', 'fire', 'soul_fire'])
  hall(`witches on ${block}`, {
    build: (c) => (block.endsWith('fire') && !block.includes('camp') ? c.fill([-2, 0, 0], [22, 0, 0], block.startsWith('soul') ? 'air' : 'air') : 0, [0, 4, 8, 12, 16, 20].forEach((x) => (block === 'soul_fire' && c.set([x, -1, 0], 'soul_sand'), block === 'fire' && c.set([x, -1, 0], 'netherrack'), c.run(`setblock ${c.text([x, block === 'magma' ? -1 : 0, 0])} ${block}`, false)))),
    put: (c) => [0, 4, 8, 12, 16, 20].forEach((x, i) => c.put(`witch ${i}`, 'witch', [x + 0.5, 0.5, 0.5], { ...HELD, health_boost: 20, instant_health: 5 })),
  });
// It hunts within 10; the golem is put farther off once it hunts, to and fro.
hall('a target that goes away', {
  put: (c) => (c.put('witch', 'witch', [0.5, 0, 0.5], HELD), golem(c, 8)),
  each: (c, t) => t % 100 === 0 && (c.note('golem put', t % 200 ? 12 : 8), c.who.golem.teleport(c.at([t % 200 ? 12.5 : 8.5, 0, 0.5]))),
});
hall('a hurt witch that may walk', { put: (c) => c.put('witch', 'witch', [10.5, 0, 0.5]).applyDamage(15), each: (c, t) => t % 200 === 0 && c.who.witch.isValid && c.who.witch.applyDamage(8) });
hall('player 3 away', {
  put(c) {
    c.put('witch', 'witch', [0.5, 0, 0.5], HELD);
    const who = c.player(P);
    c.run(`gamemode survival ${P}`, false);
    give(who, { health_boost: 100, instant_health: 10 });
    who.teleport(c.at([3, 0, 0.5]));
    c.who.player = who;
  },
  each(c, t) {
    // 0.5 + 2.3, 2.7 and 7.7 blocks from it.
    if (t % 20 === 0) c.who.player.teleport(c.at([t < 700 ? 2.8 : t < 1300 ? 3.2 : 8.2, 0, 0.5]));
    if (c.who.player.getEffect('weakness')) (c.note('weak', ''), c.who.player.removeEffect('weakness'));
    if (t > 1300 && t % 200 === 0) ['poison', 'slowness', 'weakness'].forEach((e) => c.who.player.removeEffect(e));
  },
});
