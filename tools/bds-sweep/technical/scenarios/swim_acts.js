// M7: water mobs that are hurt, chased, dried out or beside their prey. Each scene in a pool (or on dry ground) of its own, 19 by 9 and five deep,
// several of what is chance.
import { world } from '@minecraft/server';
import { grown, hold } from './actors.js';

export const options = { spacing: 22, columns: 14, settle: 40, first: [16, 16], time: 'midnight', rules: ['mobgriefing true', 'naturalregeneration false', 'domobloot true'] };
export const scenarios = {};
const n = (v) => Math.round(v * 1e3) / 1e3;
const hurts = new Map();
let listening = false;
const listen = () => {
  if (listening) return;
  listening = true;
  world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => {
    const c = hurts.get(hurtEntity.id);
    c?.note('hurt', [c.names.get(hurtEntity.id), n(damage), damageSource.cause, damageSource.damagingEntity?.typeId.slice(10) ?? '']);
  });
};
const add = (name, ticks, { dry = false, act = {}, each }) => {
  scenarios[name] = {
    ticks: ticks + 6,
    build(c) {
      listen();
      c.names = new Map();
      c.fill([-9, 0, -4], [9, 5, 4], 'glass').fill([-8, 0, -3], [8, 4, 3], dry ? 'air' : 'water');
    },
    at: { ...act, [ticks + 5]: (c) => c.entities([[-10, -1, -5], [10, 6, 5]]).forEach((e) => e.remove()) },
    each: (c, t) => t > 1 && t < ticks + 5 && each?.(c, t),
  };
};
// A named mob whose hurts are told.
const put = (c, name, kind, at, still = false) => {
  const one = grown(c, kind, at);
  if (!still) one.removeEffect('slowness');
  one.addEffect('water_breathing', 20000, { showParticles: false });
  c.names.set(one.id, name);
  hurts.set(one.id, c);
  return one;
};
const path = (c, name, one) => {
  if (!one?.isValid) return c.change(name, 'gone');
  const { x, y, z } = one.location;
  c.change(name, [n(x - c.origin.x), n(y - c.origin.y), n(z - c.origin.z)]);
};
const strike = (one, by, damage) => one.applyDamage(damage, { cause: 'entityAttack', damagingEntity: by });
const MIDDLE = { x: 0.5, y: 2, z: 0.5 };

for (const kind of ['squid', 'glow_squid', 'cod', 'salmon', 'tropicalfish', 'tadpole', 'dolphin', 'turtle', 'axolotl', 'guardian', 'nautilus'])
  for (const copy of [1, 2, 3, 4])
    add(`${kind} hit ${copy}`, 160, {
      act: { 2: (c) => ((c.one = put(c, 'it', kind, MIDDLE)), (c.by = put(c, 'cow', 'cow', { x: -6.5, y: 1, z: 0.5 }, true))), 40: (c) => strike(c.one, c.by, 1) },
      each: (c, t) => t >= 30 && path(c, 'at', c.one),
    });
for (const other of ['cow', 'cod', 'axolotl'])
  for (const far of [1.2, 2.2, 2.4, 2.6, 2.8, 3.2, 4.5]) {
    const [here, there] = [{ x: -1, y: 2, z: 0.5 }, { x: -1 + far, y: 2, z: 0.5 }];
    add(`pufferfish ${far} from ${other}`, 330, {
      act: { 2: (c) => (c.one = put(c, 'it', 'pufferfish', here)), 20: (c) => (c.other = put(c, other, other, there)), 160: (c) => c.other.isValid && c.other.remove() },
      each(c, t) {
        hold(c, c.one, here);
        if (c.other?.isValid) hold(c, c.other, there);
        c.change('puffed', c.one.getComponent('minecraft:variant')?.value);
      },
    });
  }
// Forty at a time in one pool, each hit once: who gets Regeneration plays dead.
for (const [name, health, damage] of [['at full health for 1', 14, 1], ['at full health for 2', 14, 2], ['at full health for 3', 14, 3], ['down to 8', 9, 1], ['down to 9', 10, 1], ['down to 7', 9, 2]])
  for (const copy of [1, 2, 3])
    add(`axolotls hit ${name} ${copy}`, 260, {
      act: {
        2(c) {
          c.by = put(c, 'cow', 'cow', { x: -6.5, y: 1, z: 0.5 }, true);
          c.all = Array.from({ length: 40 }, (_, i) => grown(c, 'axolotl', { x: 0.5 + (i % 8) - 2, y: 1 + (i % 3), z: 0.5 + (Math.floor(i / 8) % 5) - 2 }));
          c.all.forEach((one) => (one.removeEffect('slowness'), one.getComponent('minecraft:health').setCurrentValue(health)));
        },
        12: (c) => c.all.forEach((one) => strike(one, c.by, damage)),
      },
      each(c, t) {
        if (t < 13) return;
        const dead = c.all.filter((one) => one.isValid && one.getEffect('regeneration'));
        c.change('playing dead', dead.length);
        if (t === 16) c.note('regeneration', [...new Set(dead.map((one) => `${one.getEffect('regeneration').amplifier} for ${one.getEffect('regeneration').duration}`))]);
      },
    });
for (const kind of ['axolotl', 'dolphin'])
  for (const way of ['on land', 'in a wet slab', 'on land, then in water at 150', 'on land, in water from 260'])
    add(`${kind} ${way}`, 420, {
      dry: true,
      act: {
        2(c) {
          if (way === 'in a wet slab') c.fill([-8, 0, -3], [8, 0, 3], 'water').run(`fill ${c.text([-8, 0, -3])} ${c.text([8, 0, 3])} smooth_stone_slab`, false);
          c.one = put(c, 'it', kind, { x: 0.5, y: way === 'in a wet slab' ? 0.5 : 0, z: 0.5 }, true);
        },
        [way.includes('150') ? 150 : 260]: (c) => way.includes('water') && c.fill([-8, 0, -3], [8, 2, 3], 'water'),
      },
    });
for (const prey of ['slime', 'magma_cube'])
  for (const copy of [1, 2, 3, 4, 5, 6])
    add(`frog and small ${prey} ${copy}`, 400, {
      dry: true,
      act: {
        2(c) {
          c.one = put(c, 'frog', 'frog', { x: -2.5, y: 0, z: 0.5 });
          for (let i = 0; i < 60 && !c.prey; i++) {
            const one = c.dimension.spawnEntity(`minecraft:${prey}`, c.at([2.5, 0, 0.5]));
            if (one.getComponent('minecraft:variant')?.value === 1) c.prey = one;
            else one.remove();
          }
          c.names.set(c.prey.id, 'prey');
          hurts.set(c.prey.id, c);
        },
      },
      each(c, t) {
        path(c, 'frog', c.one);
        path(c, 'prey', c.prey);
        const items = c.entities([[-9, -1, -4], [9, 6, 4]]).filter((e) => e.typeId === 'minecraft:item').map((e) => c.stackOf(e)).sort();
        c.change('items', items);
      },
    });
for (const kind of ['guardian', 'elder_guardian'])
  for (const far of [1.5, 2.5, 3.5, 4.5, 8, 12, 14.5]) {
    const [here, there] = [{ x: -7, y: 2, z: 0.5 }, { x: -7 + far, y: 2, z: 0.5 }];
    add(`${kind} ${far} from a squid`, 500, {
      act: { 2: (c) => ((c.one = put(c, 'it', kind, here)), (c.prey = put(c, 'squid', 'squid', there)), c.prey.addEffect('health_boost', 20000, { amplifier: 50, showParticles: false })) },
      each: (c) => (hold(c, c.one, here), hold(c, c.prey, there)),
    });
  }
for (const [hunter, prey] of [['axolotl', 'cod'], ['axolotl', 'tropicalfish'], ['axolotl', 'squid'], ['axolotl', 'tadpole'], ['axolotl', 'drowned'], ['dolphin', 'cod'], ['nautilus', 'pufferfish'], ['zombie_nautilus', 'cod'], ['guardian', 'axolotl']])
  for (const copy of [1, 2, 3])
    add(`${hunter} and ${prey} ${copy}`, 400, {
      act: { 2: (c) => ((c.one = put(c, 'hunter', hunter, { x: -4.5, y: 2, z: 0.5 })), (c.prey = put(c, 'prey', prey, { x: 4.5, y: 2, z: 0.5 }))) },
      each: (c, t) => t % 2 === 0 && (path(c, 'hunter', c.one), path(c, 'prey', c.prey)),
    });
for (const hunter of ['drowned', 'zombie', 'husk'])
  for (const copy of [1, 2, 3, 4])
    add(`${hunter} and turtle eggs ${copy}`, 900, {
      dry: true,
      act: {
        2(c) {
          c.fill([4, -1, 0], [4, -1, 0], 'sand').run(`setblock ${c.text([4, 0, 0])} turtle_egg ["turtle_egg_count"="three_egg"]`);
          c.one = put(c, 'it', hunter, { x: -4.5, y: 0, z: 0.5 });
        },
      },
      each: (c, t) => (c.change('eggs', c.describe([4, 0, 0])), t % 4 === 0 && path(c, 'at', c.one)),
    });
