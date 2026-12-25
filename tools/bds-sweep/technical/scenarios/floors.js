// M9: where mobs think they can walk. A hunter and its prey stand on a raised walk three wide; one row between them is
// another block, over a drop. Does the hunter cross, wait, or fall?
import { shared } from './shared.js';

export const options = { spacing: 6, columns: 16, settle: 20, first: [8, 8], time: 'midnight', rules: ['domobspawning false', 'mobgriefing false', 'dofiretick false'] };
export const scenarios = {};
const LONG = 11;
const ROW = 5;
const row = (c, y, name, states) => [0, 1, 2].forEach((x) => c.set([x, y, ROW], name, states));
const over = (name, states) => (c) => row(c, 4, name, states);
const instead = (name, states) => (c) => row(c, 3, name, states);
const both = (below, name, states) => (c) => (row(c, 3, below), row(c, 4, name, states));
const FLOORS = {
  'stone': () => {},
  'nothing, one wide': instead('air'),
  'nothing, two wide': (c) => c.fill([0, 3, ROW], [2, 3, ROW + 1], 'air'),
  'trapdoor, shut, at the top': instead('trapdoor', { upside_down_bit: true, open_bit: false }),
  'trapdoor, shut, at the bottom': instead('trapdoor', { upside_down_bit: false, open_bit: false }),
  'trapdoor, open': instead('trapdoor', { upside_down_bit: true, open_bit: true }),
  'iron trapdoor, open': instead('iron_trapdoor', { upside_down_bit: true, open_bit: true }),
  'trapdoor, open, on stone': over('trapdoor', { open_bit: true }),
  'trapdoor, shut, on stone': over('trapdoor', { open_bit: false }),
  'carpet on stone': over('white_carpet'),
  'carpet on a fence': both('oak_fence', 'white_carpet'),
  'fence': over('oak_fence'),
  'wall': over('cobblestone_wall'),
  'fence gate, open': over('fence_gate', { open_bit: true }),
  'fence gate, shut': over('fence_gate', { open_bit: false }),
  'button': over('wooden_button', { facing_direction: 1 }),
  'pressure plate': over('wooden_pressure_plate'),
  'rail': over('rail'),
  'powered rail': over('golden_rail'),
  'tripwire': over('trip_wire'),
  'torch': over('torch', { torch_facing_direction: 'top' }),
  'grass path': instead('grass_path'),
  'farmland': instead('farmland'),
  'slab': instead('smooth_stone_slab'),
  'slab on stone': over('smooth_stone_slab'),
  'stone, one high': over('stone'),
  'soul sand': instead('soul_sand'),
  'honey block': instead('honey_block'),
  'slime': instead('slime'),
  'magma': instead('magma'),
  'ice': instead('ice'),
  'cactus': (c) => (row(c, 3, 'sand'), [0, 2].forEach((x) => c.set([x, 4, ROW], 'cactus'))),
  'sweet berries': both('grass_block', 'sweet_berry_bush', { growth: 3 }),
  'wither rose': both('grass_block', 'wither_rose'),
  'campfire': over('campfire'),
  'fire': both('netherrack', 'fire'),
  'web': over('web'),
  'powder snow': instead('powder_snow'),
  'snow layer': over('snow_layer', { height: 0 }),
  'snow, five layers': over('snow_layer', { height: 4 }),
  'water, one deep': (c) => (c.fill([0, 2, ROW], [2, 2, ROW], 'stone'), row(c, 3, 'water')),
  'lava, one deep': (c) => (c.fill([0, 2, ROW], [2, 2, ROW], 'stone'), row(c, 3, 'lava')),
  'lily pads on water': (c) => (c.fill([0, 2, ROW], [2, 2, ROW], 'stone'), row(c, 3, 'water'), row(c, 4, 'waterlily')),
  'pointed dripstone': over('pointed_dripstone', { hanging: false }),
  'scaffolding': instead('scaffolding'),
  'big dripleaf': instead('big_dripleaf'),
  'azalea': over('azalea'),
  'bamboo': both('grass_block', 'bamboo'),
  'iron bars': over('iron_bars'),
  'glass pane': over('glass_pane'),
  'chest': over('chest'),
  'bed': over('bed'),
  'cauldron': over('cauldron'),
  'hopper': instead('hopper'),
  'lectern': over('lectern'),
  'end rod': over('end_rod'),
  'leaves': instead('oak_leaves', { persistent_bit: true }),
  'door, open': (c) => [0, 1, 2].forEach((x) => c.set([x, 4, ROW], 'wooden_door', { open_bit: true, upper_block_bit: false }).set([x, 5, ROW], 'wooden_door', { open_bit: true, upper_block_bit: true })),
  'door, shut': (c) => [0, 1, 2].forEach((x) => c.set([x, 4, ROW], 'wooden_door', { open_bit: false, upper_block_bit: false }).set([x, 5, ROW], 'wooden_door', { open_bit: false, upper_block_bit: true })),
  'step down of one': (c) => c.fill([0, 3, ROW], [2, 3, LONG], 'air').fill([0, 2, ROW], [2, 2, LONG], 'stone'),
  'step down of two': (c) => c.fill([0, 3, ROW], [2, 3, LONG], 'air').fill([0, 1, ROW], [2, 1, LONG], 'stone'),
  'step up of two': (c) => c.fill([0, 4, ROW], [2, 5, LONG], 'stone'),
};
const [hunter, prey] = { zombie: ['zombie', 'villager_v2'], golem: ['iron_golem', 'zombie'], wolf: ['wolf', 'sheep'] }[shared.hunt];
Object.entries(FLOORS).forEach(([name, make], i) => {
  scenarios[`${hunter}: ${name}`] = {
    origin: [8 + (i % 16) * 6, -60, 8 + Math.floor(i / 16) * (LONG + 6)],
    ticks: 420,
    build(c) {
      c.fill([-1, 0, -1], [3, 8, LONG + 1], 'glass').fill([0, 0, 0], [2, 8, LONG], 'air').fill([0, 3, 0], [2, 3, LONG], 'stone');
      make(c);
    },
    at: {
      20(c) {
        const high = { 'step up of two': 6, 'step down of one': 3, 'step down of two': 2 }[name] ?? 4;
        c.prey = c.dimension.spawnEntity(`minecraft:${prey}`, c.at([1.5, high, LONG - 0.5]));
        c.hunter = c.dimension.spawnEntity(`minecraft:${hunter}`, c.at([1.5, 4, 1.5]));
        for (const e of [c.prey, c.hunter]) for (const effect of ['fire_resistance', 'resistance']) e.addEffect(effect, 20000, { amplifier: 4, showParticles: false });
        c.prey.addEffect('slowness', 20000, { amplifier: 10, showParticles: false });
        c.last = '';
      },
      416: (c) => [c.prey, c.hunter].forEach((e) => e?.isValid && e.remove()),
    },
    each(c, t) {
      if (t < 21 || t > 415 || !c.hunter?.isValid) return;
      const { x, y, z } = c.hunter.location;
      const [px, py, pz] = [x - c.origin.x, y - c.origin.y, z - c.origin.z].map((v) => Math.round(v * 100) / 100);
      c.change('target', c.hunter.target?.typeId?.slice(10) ?? 'none');
      c.change('row', Math.floor(pz));
      if (py < 2.9 && !c.fell) c.note('is down at', [(c.fell = true) && px, py, pz]);
      if (t === 415) c.note('ends at', [px, py, pz]);
      if (pz > ROW + 1.4 && !c.over) c.note('is over', [(c.over = true) && px, py, pz]);
    },
  };
});
