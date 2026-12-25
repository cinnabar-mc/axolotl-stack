// Evokers (M13). Each stone room has a caged evoker and a caged victim so many blocks apart, or something between them, or a step; what it casts, when and
// where, and what the victim loses. Its vexes go after 80 ticks, but in the room `keeps its vexes`. Rooms of their own: a vex in water, at a ladder, in air;
// a lone fang beside a villager and beside a pillager; a blue sheep in sight and behind a wall; a golem with villagers; zombie villager children with chickens.
import { system, world } from '@minecraft/server';
import { shared } from './shared.js';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[70, -60, 60, 0, 0]], spacing: 28, columns: 6, first: [8, 8], settle: 60, time: 'noon', areas: [], rules: [`mobgriefing ${shared.griefing}`] };
export const scenarios = {};
const born = [];
world.afterEvents.entitySpawn.subscribe(({ entity }) => ['minecraft:vex', 'minecraft:evocation_fang'].includes(entity.typeId) && born.push([entity, { ...entity.location }]));
const round = (value) => Math.round(value * 100) / 100;
const at = (c, { x, y, z }) => [round(x - c.origin.x - 0.5), round(y - c.origin.y), round(z - c.origin.z - 0.5)];
const health = (e) => round(e.getComponent('minecraft:health')?.currentValue ?? -1);
// A room of 22 by 7 by 7, in x from -3 to 18.
const room = (c, height = 6) => c.fill([-4, 0, -4], [19, height, 4], 'stone').fill([-3, 0, -3], [18, height - 1, 3], 'air');
const cage = (c, [x, y, z]) => [[-1, 0], [1, 0], [0, -1], [0, 1], [-1, -1], [-1, 1], [1, -1], [1, 1]].forEach(([dx, dz]) => c.set([x + dx, y, z + dz], 'oak_fence'));
const one = (c, kind) => c.entities([[-3, -6, -3], [18, 6, 3]]).find((e) => e.typeId === `minecraft:${kind}`);
const casts = (c, t) => {
  // Everything born since the last tick inside this room.
  for (let i = born.length - 1; i >= 0; i--) {
    const [e, place] = born[i];
    const here = at(c, place);
    if (Math.abs(here[0] - 7) > 13 || Math.abs(here[2]) > 5) continue;
    born.splice(i, 1);
    c.note(e.typeId.slice(10), [...here, e.isValid ? round(e.getRotation().y) : null]);
    if (e.typeId === 'minecraft:vex') (c.vexes ??= []).push([e, t]);
  }
  for (const pair of c.vexes ?? []) if (pair[0].isValid && t - pair[1] === 80 && !c.name.startsWith('keeps')) pair[0].remove();
  if (c.victim?.isValid) {
    const now = health(c.victim);
    c.change('victim', now);
    if (now > 0 && now < 9) c.victim.getComponent('minecraft:health').resetToMaxValue();
  } else if (c.victim) c.change('victim', 'gone');
};
const duel = (name, distance, { between, rise = 0, victim = 'villager', ticks = 1500 } = {}) => {
  scenarios[name] = {
    ticks,
    build(c) {
      if (rise < 0) c.fill([-4, rise - 1, -4], [19, -1, 4], 'stone').fill([Math.ceil(distance / 2), rise, -3], [18, -1, 3], 'air');
      room(c);
      if (rise > 0) c.fill([Math.ceil(distance / 2), 0, -3], [18, rise - 1, 3], 'stone');
      between?.(c);
      if (distance > 2) (cage(c, [0, 0, 0]), cage(c, [distance, rise, 0]));
    },
    at: {
      0: (c) => (c.summon('evocation_illager', [0, 0, 0]), c.summon(victim, [distance, rise, 0], victim === 'sheep' ? '' : '0 0 minecraft:spawn_from_village')),
      2(c) {
        c.victim = one(c, victim === 'villager' ? 'villager_v2' : victim);
        if (victim === 'sheep') c.victim.getComponent('minecraft:color').value = 11;
        c.victim.addEffect('slowness', 20000, { amplifier: 254, showParticles: false });
        c.note('apart', at(c, c.victim.location));
      },
    },
    each(c, t) {
      casts(c, t);
      if (victim === 'sheep' && c.victim?.isValid) c.change('colour', c.victim.getComponent('minecraft:color')?.value);
    },
  };
};
for (const distance of [2, 3, 5, 9, 15]) duel(`${distance} apart`, distance);
const wall = (what) => (c) => c.fill([3, 0, -3], [3, 5, 3], 'stone') && what(c);
const door = (kind, open) => (c) => {
  c.fill([3, 0, 0], [3, 1, 0], 'air');
  c.run(`setblock ${c.text([3, 0, 0])} ${kind} ["direction"=0,"open_bit"=${open},"upper_block_bit"=false,"door_hinge_bit"=false]`);
  c.run(`setblock ${c.text([3, 1, 0])} ${kind} ["direction"=0,"open_bit"=${open},"upper_block_bit"=true,"door_hinge_bit"=false]`, false);
};
duel('6 apart, a closed wooden door between', 6, { between: wall(door('wooden_door', false)) });
duel('6 apart, an open wooden door between', 6, { between: wall(door('wooden_door', true)) });
duel('6 apart, a closed iron door between', 6, { between: wall(door('iron_door', false)) });
duel('6 apart, glass between', 6, { between: wall((c) => c.fill([3, 0, -3], [3, 5, 3], 'glass')) });
duel('6 apart, stone between', 6, { between: wall(() => {}) });
for (const rise of [1, 2, 3, -1, -2, -4]) duel(`6 apart, the victim ${Math.abs(rise)} ${rise > 0 ? 'up' : 'down'}`, 6, { rise });
duel('keeps its vexes', 6, { ticks: 1500 });
duel('6 apart, a blue sheep', 6, { victim: 'sheep', ticks: 600 });
duel('6 apart, a blue sheep behind stone', 6, { victim: 'sheep', ticks: 600, between: wall(() => {}) });

// A fang that nobody cast.
for (const kind of ['villager', 'pillager', 'zombie', 'iron_golem'])
  scenarios[`a lone fang under a ${kind}`] = {
    ticks: 200,
    build: (c) => (room(c), cage(c, [2, 0, 0])),
    at: {
      0: (c) => c.summon(kind, [2, 0, 0]),
      10: (c) => (c.victim = c.entities([[1, 0, -1], [3, 4, 1]]).find((e) => e.typeId.startsWith(`minecraft:${kind}`))),
      60: (c) => c.summon('evocation_fang', [2, 0, 0]),
      130: (c) => c.summon('evocation_fang', [3, 0, 0]),
    },
    each(c, t) {
      casts(c, t);
      const fang = one(c, 'evocation_fang');
      c.change('a fang is there', !!fang);
      if (c.victim?.isValid) c.change('victim moves', at(c, c.victim.location));
    },
  };

// A vex by itself, no victim in sight, held where it is by nothing.
for (const [name, lay] of Object.entries({
  air: () => {}, water: (c) => c.fill([-3, 0, -3], [18, 4, 3], 'water'), lava: (c) => c.fill([-3, 0, -3], [18, 4, 3], 'lava'),
  ladders: (c) => { for (let x = -3; x <= 18; x++) c.run(`fill ${c.text([x, 0, 3])} ${c.text([x, 4, 3])} ladder ["facing_direction"=2]`, false); },
}))
  scenarios[`a vex in ${name}`] = {
    ticks: 900,
    build: (c) => (room(c), lay(c)),
    at: { 0: (c) => c.summon('vex', name === 'ladders' ? [4, 2, 3] : [4, 2, 0]), 2: (c) => (c.vex = one(c, 'vex')) },
    each(c) {
      if (!c.vex?.isValid) return void (c.vex && c.change('vex', 'gone'));
      const { x, y } = c.vex.getRotation();
      c.change('vex', [...at(c, c.vex.location), round(y), round(x), health(c.vex)]);
      born.length = 0;
    },
  };

// A golem by day among grown villagers and children, and one alone: the flower is told to clients only.
for (const [name, grown, children] of [['two grown and two children', 2, 2], ['two children', 0, 2], ['nobody', 0, 0]])
  scenarios[`a golem with ${name}`] = {
    ticks: 6000,
    build: (c) => room(c),
    at: {
      0(c) {
        c.summon('iron_golem', [4, 0, 0]);
        for (let i = 0; i < grown; i++) c.summon('villager', [6 + i, 0, 1], '0 0 minecraft:spawn_from_village');
        for (let i = 0; i < children; i++) c.summon('villager', [6 + i, 0, -1], '0 0 minecraft:entity_born');
      },
      5: (c) => c.note('golem', (c.golem = one(c, 'iron_golem'))?.id),
    },
    each(c, t) {
      if (t % 20 || !c.golem?.isValid) return;
      c.change('golem at', at(c, c.golem.location));
      c.change('children', c.entities([[-3, 0, -3], [18, 4, 3]]).filter((e) => e.getComponent('minecraft:is_baby')).map((e) => [...at(c, e.location), e.getComponent('minecraft:equippable')?.getEquipment('Mainhand')?.typeId ?? '']));
    },
  };
for (const [kind, event] of [['zombie_villager_v2', 'minecraft:as_baby'], ['zombie_villager_v2', 'minecraft:entity_spawned'], ['zombie', 'minecraft:as_baby'], ['zombie', 'minecraft:as_baby_jockey']])
  scenarios[`${kind} by ${event.slice(10)}, chickens`] = {
    ticks: 1200,
    build: (c) => room(c),
    at: {
      0(c) {
        for (let i = 0; i < 6; i++) c.summon('chicken', [3 * i, 0, 2], '0 0 minecraft:spawn_adult');
        for (let i = 0; i < 6; i++) c.summon(kind, [3 * i, 0, -2], `0 0 ${event}`);
      },
    },
    each(c, t) {
      if (t % 10) return;
      const all = c.entities([[-3, 0, -3], [18, 4, 3]]);
      c.change('children', all.filter((e) => e.typeId === `minecraft:${kind}` && e.getComponent('minecraft:is_baby')).length);
      c.change('ridden', all.filter((e) => e.typeId === 'minecraft:chicken' && e.getComponent('minecraft:rideable')?.getRiders().length).length);
    },
  };
if (shared.griefing === 'false') for (const name of Object.keys(scenarios)) if (!name.includes('sheep')) delete scenarios[name];
