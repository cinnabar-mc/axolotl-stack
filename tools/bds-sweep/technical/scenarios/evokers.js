// Backlog B5: what an evoker casts, on BDS 1.26.71. Every lane is a walled hall with an evoker that cannot walk at its west end and
// a villager to the east. Each fang and vex is noted in the tick it appears (place, turn) and each fang in the tick it is gone, every
// blow in the tick it lands. A client in creative watches from above (flags, colours, owners and sounds: technical_wire.py evokers).
import { world } from '@minecraft/server';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[45.5, -35, 74.5]], settle: 20, areas: [[0, 0, 127, 159]], time: 'midnight', rules: ['naturalregeneration false'] };
export const scenarios = {};
const TICKS = 1500;
const round = (n) => Math.round(n * 1e3) / 1e3;
const came = [];
world.afterEvents.entitySpawn.subscribe(({ entity }) => entity.isValid && ['minecraft:evocation_fang', 'minecraft:vex'].includes(entity.typeId) && came.push(entity));
const hurt = [];
world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => hurt.push([hurtEntity.id, damage, damageSource.cause, damageSource.damagingEntity?.typeId]));
const still = (one, more = {}) => {
  for (const [name, amplifier] of Object.entries({ slowness: 255, weakness: 255, ...more })) one.isValid && one.addEffect(name, 20000, { amplifier, showParticles: false });
  return one;
};
const tough = (one) => still(one, { health_boost: 100 }).addEffect(['zombie', 'husk'].includes(one.typeId.slice(10)) ? 'instant_damage' : 'instant_health', 10, { amplifier: 10, showParticles: false });
let lane = 0;
const COLUMN = 13;
// `half`: how far the hall reaches to the north and south. `rows`: [x, y, block] of the lane's middle; y 0 stands on the floor.
const hall = (name, { target = [9.5, 0, 0.5], from = [0.5, 0, 0.5], half = 2, build, at = {}, each, keep, aim }) => {
  const n = lane++;
  scenarios[name] = {
    origin: [8 + 31 * Math.floor(n / COLUMN), -50, 8 + 11 * (n % COLUMN)],
    ticks: TICKS,
    build(c) {
      c.fill([-4, -6, -5], [25, 10, 5], 'stone').fill([-3, 0, -4], [24, 9, 4], 'air');
      build?.(c);
    },
    at: {
      2(c) {
        c.followed = [];
        c.put = (kind, [x, y, z], how = still) => {
          for (let i = 0; i < 60; i++) {
            const one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([x, y, z]));
            if (one.hasComponent('minecraft:is_baby')) {
              one.remove();
              continue;
            }
            how(one);
            return one;
          }
        };
        if (target) c.prey = c.put('villager_v2', target, tough);
        c.one = c.put('evocation_illager', from, (one) => still(one, { resistance: 255 }));
        c.begin?.(c);
      },
      ...at,
      [TICKS - 1]: (c) => c.entities([[-3, -4, -4], [24, 9, 4]]).forEach((e) => e.isValid && e.typeId !== 'minecraft:player' && e.remove()),
    },
    each(c, t) {
      if (t < 3) return;
      const { x: ox, y: oy, z: oz } = c.origin;
      const mine = ({ x, z }) => x > ox - 4 && x < ox + 25 && z > oz - 5 && z < oz + 6;
      c.fangs ??= new Map();
      for (const one of [...came]) {
        if (!one.isValid) came.splice(came.indexOf(one), 1);
        else if (mine(one.location)) {
          came.splice(came.indexOf(one), 1);
          const { x, y, z } = one.location;
          const at = [x - ox, y - oy, z - oz].map(round);
          if (one.typeId === 'minecraft:vex') (c.note('vex', [...at, round(one.getRotation().y)]), keep || (c.gone ??= []).push([t + 3, one]));
          else (c.fangs.set(one, (c.count = (c.count ?? -1) + 1)), c.note('fang', [c.fangs.get(one), ...at, round(one.getRotation().y)]));
        }
      }
      for (const [due, one] of c.gone ?? []) if (t >= due && one.isValid) one.remove();
      if (t < 200) for (const [one, i] of c.fangs) if (one.isValid && c.followed.length) c.change(`fang ${i} at`, [one.location.x - ox, one.location.y - oy, one.location.z - oz].map(round));
      const left = [...c.fangs].filter(([one]) => !one.isValid);
      if (left.length) c.note('sank', left.map(([, i]) => i));
      for (const [one] of left) c.fangs.delete(one);
      for (const [who, one] of [['villager', c.prey], ...c.followed]) {
        if (!one) continue;
        for (const row of hurt.filter(([id]) => id === one.id)) (hurt.splice(hurt.indexOf(row), 1), c.note(`${who} hurt`, [round(row[1]), row[2], row[3]?.slice(10) ?? '']));
      }
      if (c.prey?.isValid) c.prey.teleport(c.at(aim?.(c, t) ?? target));
      for (const [, one, at] of c.followed) if (at && one.isValid) one.teleport(c.at(at));
      if (c.one?.isValid) c.change('evoker looks', c.one.target?.typeId.slice(10) ?? 'nobody');
      each?.(c, t);
    },
  };
  return scenarios[name];
};
for (const far of [2, 2.9, 3.1, 5, 9, 16, 19.5]) hall(`villager ${far} away`, { target: [0.5 + far, 0, 0.5] });
hall('villager 2.6 away, 2 up', { target: [3.1, 2, 0.5], build: (c) => c.fill([2, 0, 0], [3, 1, 0], 'stone') });
hall('villager aside, near', { target: [0.5 + 2 * Math.cos(0.5), 0, 0.5 + 2 * Math.sin(0.5)] });
hall('villager aside, far', { target: [0.5 + 6 * Math.cos(0.5), 0, 0.5 + 6 * Math.sin(0.5)] });
// Fangs of a line are looked for along the floor: what stands or lacks at which x behind the villager.
const ground = (c, spots) => {
  for (const [x, y, block = 'stone'] of spots) {
    if (y >= 0 && block === 'stone' && y > 0) c.fill([x, 0, -1], [x, y - 1, 1], 'stone');
    else if (y < 0) c.fill([x, y, -1], [x, -1, 1], 'air');
    else c.run(`setblock ${c.text([x, 0, 0])} ${block}`, false);
  }
};
// The villager's and the evoker's height, and a column of each height behind the villager.
const HEIGHTS = [[5, -1], [6, -2], [8, -3], [9, 1], [10, 2], [11, 3], [13, 4], [14, 5], [15, 6], [16, 7], [18, -4]];
for (const [own, its] of [[0, 0], [0, 1], [0, 2], [0, 3], [1, 0], [2, 0], [3, 0], [2, 2], [0.5, 0], [0, 0.5]])
  hall(`evoker ${own} up, villager ${its} up, every height behind`, {
    from: [0.5, own, 0.5],
    target: [4.3, its, 0.5],
    build(c) {
      ground(c, HEIGHTS);
      for (const [x, y] of [[0, own], [4, its]]) if (y) (y % 1 ? c.run(`setblock ${c.text([x, 0, 0])} smooth_stone_slab`) : c.fill([x, 0, -1], [x, y - 1, 1], 'stone'));
    },
  });
hall('villager lifted during the line', { target: [4.3, 0, 0.5], build: (c) => ground(c, HEIGHTS), aim: (c, t) => (c.fangs?.size > 3 ? [4.3, 3, 0.5] : undefined) });
hall('villager moved aside during the line', { target: [9.3, 0, 0.5], aim: (c, t) => (c.fangs?.size > 3 ? [9.3, 0, 3.5] : undefined) });
hall('the same steps again', { target: [4.5, 0, 0.5], build: (c) => ground(c, [[6, 1], [8, 2], [11, 3], [13, -1], [16, -2], [18, -3]]) });
for (const n of [1, 2]) hall(`vexes on uneven ground ${n}`, { target: [18.5, 0, 0.5], build: (c) => (c.fill([1, 0, -1], [1, n - 1, 1], 'stone'), c.fill([-1, -n, 1], [0, -1, 2], 'air')) });
hall('evoker on another pillar', { from: [0.5, 2, 0.5], target: [18.5, 0, 0.5], build: (c) => c.fill([0, 0, 0], [0, 1, 0], 'stone') });
hall('things behind it', {
  target: [4.5, 0, 0.5],
  build(c) {
    ground(c, [[6, 0, 'stone_block_slab'], [7, 0, 'smooth_stone_slab ["minecraft:vertical_half"="top"]'], [8, 0, 'oak_fence'], [10, 0, 'white_carpet'], [11, 0, 'short_grass'], [15, 0, 'snow_layer ["height"=3]'], [16, 0, 'glass'], [18, 0, 'oak_leaves']]);
    c.fill([13, -1, 0], [13, -1, 0], 'water');
    c.set([12, 1, 0], 'stone');
    c.set([17, -1, 0], 'soul_sand');
  },
});
hall('evoker on a pillar', { from: [0.5, 3, 0.5], target: [18.5, 0, 0.5], build: (c) => c.fill([0, 0, 0], [0, 2, 0], 'stone') });
hall('up a stair', { target: [9.5, 4, 0.5], build: (c) => [2, 4, 6, 8].forEach((x, i) => c.fill([x, i, -1], [24, i, 1], 'stone')) });
hall('down a stair', { from: [0.5, 4, 0.5], target: [9.5, 0, 0.5], build: (c) => [2, 4, 6, 8].forEach((x, i) => c.fill([-3, i, -1], [9 - x, i, 1], 'stone')) });
hall('rings on uneven ground', { target: [2.5, 0, 0.5], build: (c) => (c.fill([-1, 0, 2], [1, 0, 3], 'stone'), c.fill([-1, 0, -3], [1, 1, -2], 'stone'), c.fill([-2, -2, 0], [-1, -1, 0], 'air')) });
// Whom a line bites: fangs stand at whole blocks (x 9, 10, 11, 13, ...; z 0); one victim each, its side so far from z 0.
const bitten = (name, rows, more = {}) => hall(name, {
  target: [19, 0, 0.5],
  ...more,
  build(c) {
    more.build?.(c);
    c.begin = () => rows.forEach(([label, kind, x, y, z, how = tough]) => c.followed.push([label, c.put(kind, [x, y, z], how), [x, y, z]]));
  },
});
// A pig is 0.9 wide: at x 3.55 only the fang at 3 (2.5 to 3.5 if its box is a block) and the one at 4 are near.
const sides = (gaps, sign) => gaps.map((gap, i) => [`pig ${sign < 0 ? 'north' : 'south'} ${gap}`, 'pig', 4 + 2.5 * i, 0, sign * (gap + 0.45)]);
bitten('pigs south of the line, near', sides([0.3, 0.4, 0.49, 0.51, 0.6, 0.69], 1));
bitten('pigs south of the line, far', sides([0.71, 0.8, 0.9, 1, 1.1, 1.3], 1));
bitten('pigs north of the line, near', sides([0.3, 0.4, 0.49, 0.51, 0.6, 0.69], -1));
bitten('pigs north of the line, far', sides([0.71, 0.8, 0.9, 1, 1.1, 1.3], -1));
bitten('pigs above the line', [0.4, 0.7, 0.79, 0.81, 1, 1.3].map((y, i) => [`pig ${y} up`, 'pig', 4 + 2.5 * i, y, 0.2]));
bitten('pigs below the line', [-0.8, -0.89, -0.91, -1, -1.2].map((y, i) => [`pig ${y} up`, 'pig', 4 + 3 * i, y, 0.95]), { build: (c) => c.fill([3, -3, 1], [18, -1, 1], 'air') });
bitten('whom it spares', ['pillager', 'vindicator', 'witch', 'zombie', 'cow', 'creeper', 'ravager', 'vex'].map((kind, i) => [kind, kind, 3.5 + 2 * i, 0, 0.2]));
bitten('whom else it spares', ['evocation_illager', 'husk', 'vex', 'armor_stand', 'sheep', 'pig'].map((kind, i) => [kind, kind, 3.5 + 2.2 * i, 0, 0.2, (one) => ['minecraft:armor_stand'].includes(one.typeId) || (one.typeId === 'minecraft:evocation_illager' ? still(one, { resistance: 255 }) : tough(one))]), { keep: true });
// One is put into the jaws so many ticks after the fang at 3 rose.
for (const [n, late] of [[1, [1, 2, 3, 4]], [2, [5, 6, 7, 8]]])
  hall(`pigs that come late ${n}`, {
    target: [19, 0, 0.5],
    build: (c) => (c.begin = () => (c.late = late.map((ticks, i) => [`pig ${ticks} late`, c.put('pig', [5 + 3 * i, 0, 3.4], tough), ticks, 5 + 3 * i]))),
    each(c, t) {
      for (const [label, one, ticks, x] of c.late ?? []) {
        if (!c.followed.some(([, other]) => other === one)) c.followed.push([label, one]);
        const fang = [...c.fangs].find(([f]) => f.isValid && f.location.x - c.origin.x === { 5: 5, 8: 8, 11: 11, 14: 14 }[x]);
        const age = fang ? t - (c.rose ??= new Map()).set(fang[0], c.rose?.get(fang[0]) ?? t).get(fang[0]) : -1;
        one.teleport(c.at([x, 0, age >= ticks ? 0.2 : 3.4]));
      }
    },
  });
const dress = (c) => {
  const sets = [['iron chest', { chest: 'iron_chestplate' }], ['diamond', { head: 'diamond_helmet', chest: 'diamond_chestplate', legs: 'diamond_leggings', feet: 'diamond_boots' }], ['protection', { chest: 'diamond_chestplate' }], ['resistance', {}], ['bare', {}]];
  const before = c.begin;
  c.begin = (cell) => {
    before(cell);
    c.followed.forEach(([, one], i) => {
      one.addTag('now');
      for (const [slot, item] of Object.entries(sets[i][1])) c.run(`replaceitem entity @e[tag=now] slot.armor.${slot} 0 ${item}`);
      if (sets[i][0] === 'protection') {
        const worn = one.getComponent('minecraft:equippable');
        c.note('can wear by script', !!worn);
      }
      if (sets[i][0] === 'resistance') one.addEffect('resistance', 20000, { amplifier: 1, showParticles: false });
      one.removeTag('now');
      c.followed[i][0] = `zombie, ${sets[i][0]}`;
    });
  };
};
const armoured = bitten('zombies in armour', [0, 1, 2, 3, 4].map((i) => ['zombie', 'zombie', 4 + 2.5 * i, 0, 0.2]));
const built = armoured.build;
armoured.build = (c) => (built(c), dress(c));
// A fang of nobody's.
hall('a fang by script', {
  target: null,
  from: [20.5, 0, 0.5],
  each(c, t) {
    if (t === 10) (c.followed.push(['pig', c.put('pig', [6.5, 0, 0.5], tough)]), c.followed.push(['pillager', c.put('pillager', [10.5, 0, 0.5], tough)]));
    if (t % 100 === 40) for (const x of [6.5, 10.5]) c.summon('evocation_fang', [x - 0.5, 0, 0]);
  },
});
hall('vexes left alone', { keep: true, each: (c, t) => t % 20 === 0 && c.change('vexes', c.dimension.getEntities({ type: 'minecraft:vex', location: c.one.location, maxDistance: 40 }).length) });
