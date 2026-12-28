// B3: what the bursts of both wind charges do to blocks: beside each, straight into each, at growing distance and behind walls;
// with mobGriefing on, then with it off.
import { attempt, launch, vec } from './trials.js';

const P = 'BDSSweep';
const SPACING = 12;
const COLUMNS = 13;
const LIT = { lit: true };
const DOOR = (name) => [name, {}, (c, at) => {
  c.set(at, name, { upper_block_bit: false });
  c.set([at[0], at[1] + 1, at[2]], name, { upper_block_bit: true });
}];
// Name, states, how it is built when it takes more than one block; the block stands on the floor.
const BLOCKS = [
  DOOR('wooden_door'), DOOR('iron_door'), DOOR('copper_door'), ['trapdoor'], ['iron_trapdoor'], ['copper_trapdoor'], ['fence_gate'], ['crimson_fence_gate'],
  ['wooden_button', { facing_direction: 1 }], ['stone_button', { facing_direction: 1 }], ['lever', { lever_direction: 'up_north_south' }],
  ['candle', LIT], ['red_candle', { lit: true, candles: 3 }], ['candle_cake', LIT], ['bell', { attachment: 'standing' }], ['decorated_pot'],
  ['chorus_flower', {}, (c, [x, y, z]) => c.set([x, y - 1, z], 'end_stone').set([x, y, z], 'chorus_flower')],
  ['campfire'], ['soul_campfire'], ['noteblock'], ['tnt'], ['target'], ['cake'], ['glass'], ['web'], ['ice'], ['azalea_leaves'],
  ['torch'], ['fire'], ['short_grass'], ['poppy'], ['flower_pot'], ['turtle_egg'], ['lantern'], ['stone_pressure_plate'], ['wooden_pressure_plate'],
  ['big_dripleaf', { big_dripleaf_head: true }, (c, [x, y, z]) => c.set([x, y - 1, z], 'clay').set([x, y, z], 'big_dripleaf', { big_dripleaf_head: true })],
  ['pointed_dripstone', { hanging: false, dripstone_thickness: 'tip' }], ['snow_layer'], ['powder_snow'], ['scaffolding'], ['unpowered_repeater'], ['unpowered_comparator'],
  ['daylight_detector'], ['red_mushroom'], ['sweet_berry_bush'], ['bamboo'], ['redstone_wire'], ['standing_sign'], ['skeleton_skull'], ['brewing_stand'], ['dispenser'],
];
const WALLS = ['air', 'glass', 'stone', 'obsidian', 'bedrock', 'oak_planks', 'wool', 'oak_leaves', 'smooth_stone_slab', 'oak_fence'];
export const scenarios = {};
const shoot = (c, kind, from, v) => {
  const one = launch(c, kind, from, v, kind === 'wind_charge_projectile' ? c.player(P) : undefined);
  if (one) (c.shots ??= []).push(one);
};
const cell = (name, kind, build, watch, from, v) => {
  scenarios[name] = {
    ticks: 130,
    blocks: watch,
    build(c) {
      c.fill([-5, -1, -5], [5, -1, 5], 'stone').fill([-5, 0, -5], [5, 5, 5], 'air');
      build(c);
    },
    at: {
      4: (c) => shoot(c, kind, from, v),
      // The second one with the rule off; what the first changed stays changed.
      70(c) {
        c.run('gamerule mobgriefing false', false);
        c.last.clear();
        shoot(c, kind, from, v);
      },
    },
    each(c, t) {
      c.shots = (c.shots ?? []).filter((one) => {
        // One that missed would burst in the next cell.
        if (one.isValid && t - (t < 70 ? 4 : 70) > 8) one.remove();
        if (one.isValid) c.change('charge', [...vec(one.location, c.origin), ...vec(one.getVelocity())]);
        else c.change('charge', 'gone');
        return one.isValid;
      });
      for (const e of attempt(() => c.dimension.getEntities({ location: c.at([0, 0, 0]), maxDistance: 5.5, type: 'minecraft:item' })) ?? []) {
        c.change(`drop#${c.number(e.id)}`, c.stackOf(e));
      }
    },
  };
};
for (const kind of ['wind_charge_projectile', 'breeze_wind_charge_projectile']) {
  const short = kind === 'wind_charge_projectile' ? 'wind' : 'breeze';
  for (const [name, states, build] of BLOCKS) {
    const at = [2, 0, 0];
    const put = (c) => (build ? build(c, at) : c.set(at, name, states ?? {}));
    cell(`${short}: beside ${name}`, kind, put, { block: at, above: [2, 1, 0] }, [0.9, 1.4, 0.5], [0, -0.5, 0]);
    cell(`${short}: into ${name}`, kind, put, { block: at, above: [2, 1, 0] }, [0.2, 0.25, 0.5], [0.5, 0, 0]);
  }
  // Levers on either side of a burst that stands ever nearer to the one and farther from the other; and one behind each wall.
  const [near, far] = short === 'wind' ? [2, 2] : [5, 4];
  for (let n = 0; n < 3; n++) for (let x = 0; x < 10; x++) {
    const line = { east: [near, 0, 0], west: [-near, 0, 0], south: [0, 0, far], north: [0, 0, -far] };
    const gap = 0.05 + x / 10;
    cell(`${short}: levers around ${gap.toFixed(2)}, ${n}`, kind, (c) => Object.values(line).forEach((at) => c.set(at, 'lever', { lever_direction: 'up_north_south' })), line, [gap, 1.4, (gap + 0.5) % 1], [0, -0.5, 0]);
  }
  for (const wall of WALLS) for (const thick of short === 'wind' ? [1] : [1, 2]) {
    cell(`${short}: lever behind ${thick} ${wall}`, kind, (c) => {
      c.fill([1, 0, -4], [thick, 4, 4], wall);
      c.set([thick + 1, 0, 0], 'lever', { lever_direction: 'up_north_south' });
    }, { lever: [thick + 1, 0, 0] }, [0.84, 1.4, 0.5], [0, -0.5, 0]);
  }
}
const rows = Math.ceil(Object.keys(scenarios).length / COLUMNS);
export const options = {
  spacing: SPACING, columns: COLUMNS, first: [8, 8], players: [P], stand: { [P]: [80.5, -60, 60.5] }, settle: 40, rules: ['mobgriefing true', 'dotiledrops true', 'dofiretick false'],
  areas: [[0, 0, 8 + COLUMNS * SPACING, 8 + rows * SPACING]],
};
