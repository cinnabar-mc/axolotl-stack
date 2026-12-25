// M1: every mob in water, blocks, snow, fire and air for a minute: each hurt with its cause, its height, its end. Each cell
// is three by three behind glass; what fills it goes in before the mob.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

export const options = { spacing: 6, columns: 26, settle: 20, first: [8, 8], time: shared.time ?? 'midnight', rules: ['naturalregeneration false', 'dofiretick false', 'tntexplodes false'] };
export const scenarios = {};
const LONG = 1200;
const inside = (c, low, high, block) => c.fill([-1, low, -1], [1, high, 1], block);
const PLACES = {
  'dry land': () => {},
  'under water': (c) => (inside(c, 0, 4, 'water'), inside(c, 5, 5, 'glass')),
  'water one deep': (c) => inside(c, 0, 0, 'water'),
  'water three deep': (c) => inside(c, 0, 2, 'water'),
  kelp: (c) => (inside(c, -1, -1, 'dirt'), inside(c, 0, 4, 'water'), inside(c, 0, 4, 'kelp'), inside(c, 5, 5, 'glass')),
  seagrass: (c) => (inside(c, -1, -1, 'dirt'), inside(c, 0, 2, 'water'), inside(c, 0, 0, 'seagrass'), inside(c, 1, 1, 'air')),
  'bubbles up': (c) => (inside(c, -1, -1, 'soul_sand'), inside(c, 0, 4, 'water')),
  'bubbles down': (c) => (inside(c, -1, -1, 'magma'), inside(c, 0, 4, 'water')),
  ...Object.fromEntries(['stone', 'ice', 'glass', 'farmland', 'grass_path', 'oak_leaves', 'soul_sand', 'mud', 'honey_block', 'slime', 'web', 'powder_snow', 'sweet_berry_bush ["growth"=3]', 'wither_rose', 'smooth_stone_slab',
    'chest', 'bamboo', 'scaffolding', 'iron_bars', 'piston'].map((block) => [`in ${block.split(' ')[0]}`, (c) => {
    if (['sweet_berry_bush', 'wither_rose', 'bamboo'].includes(block.split(' ')[0])) inside(c, -1, -1, 'dirt');
    inside(c, 0, 4, block);
  }])),
  'on magma': (c) => inside(c, -1, -1, 'magma'),
  'on a campfire': (c) => inside(c, 0, 0, 'campfire'),
  'on a soul campfire': (c) => inside(c, 0, 0, 'soul_campfire'),
  'beside cacti': (c) => (inside(c, -1, -1, 'sand'), [[-1, -1], [1, -1], [-1, 1], [1, 1]].forEach(([x, z]) => c.fill([x, 0, z], [x, 2, z], 'cactus'))),
  'in fire': (c) => (inside(c, -1, -1, 'netherrack'), inside(c, 0, 0, 'fire')),
  'in soul fire': (c) => (inside(c, -1, -1, 'soul_soil'), inside(c, 0, 0, 'soul_fire')),
  'in lava': (c) => inside(c, 0, 0, 'lava'),
  'on honey': (c) => inside(c, -1, -1, 'honey_block'),
  'under the open sky': () => {},
};
export const every = Object.keys(PLACES);
const hurts = new Map();
let listening = false;
const listen = () => {
  if (listening) return;
  listening = true;
  world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => hurts.get(hurtEntity.id)?.push([Math.round(damage * 100) / 100, damageSource.cause]));
};
const places = shared.places.length ? shared.places : every.filter((_, i) => i % shared.parts === shared.part);
for (const place of places)
  for (const kind of shared.kinds)
    scenarios[`${kind} ${place}`] = {
      ticks: LONG + 20,
      build(c) {
        listen();
        c.fill([-2, 0, -2], [2, 5, 2], 'glass').fill([-1, 0, -1], [1, 5, 1], 'air');
        PLACES[place](c);
      },
      at: {
        2(c) {
          c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 0.05, 0.5]));
          hurts.set(c.one.id, (c.hurt = []));
        },
        [LONG + 10](c) {
          c.note('end', c.one.isValid ? [Math.round((c.one.location.y - c.origin.y) * 10) / 10, c.one.getComponent('minecraft:health')?.currentValue ?? null] : 'gone');
          if (c.one.isValid) c.one.remove();
        },
      },
      each(c, t) {
        if (t < 3 || t > LONG + 9 || c.gone) return;
        for (const [damage, cause] of c.hurt.splice(0)) c.note('hurt', [damage, cause]);
        if (!c.one.isValid || c.one.typeId !== `minecraft:${kind}`) {
          c.gone = true;
          return void c.note('gone', c.one.isValid ? c.one.typeId : c.entities([[-2, -2, -2], [2, 6, 2]]).map((e) => e.typeId.slice(10)).sort());
        }
        if (t % 60 === 0) c.note('at', Math.round((c.one.location.y - c.origin.y) * 10) / 10);
        const states = [c.one.isInWater && 'in water', c.one.isOnGround && 'on ground', c.one.isClimbing && 'climbing', c.one.isSwimming && 'swimming', c.one.getComponent('minecraft:onfire') && 'burning'].filter(Boolean).join(', ');
        if (t % 10 === 0) c.change('state', states);
      },
    };
