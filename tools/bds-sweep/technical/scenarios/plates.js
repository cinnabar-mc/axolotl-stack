// M3: every actor on each kind of pressure plate and on string: the power it gives, from the actor's coming at tick 4 to
// its going at tick 40; and an arrow in each button.
import { THROWN, follow, grown } from './actors.js';
import { shared } from './shared.js';

export const options = { spacing: 5, columns: 30, settle: 20, first: [8, 8], time: 'midnight', rules: ['tntexplodes false'] };
export const scenarios = {};
// One of each sort of actor for the plates of the other woods and of blackstone.
const SORTS = ['cow', 'armor_stand', 'item', 'arrow', 'boat', 'minecart', 'tnt', 'xp_orb'];
const OTHERS = ['acacia', 'bamboo', 'birch', 'cherry', 'crimson', 'dark_oak', 'jungle', 'mangrove', 'pale_oak', 'poplar', 'spruce', 'warped', 'polished_blackstone'].map((name) => `${name}_pressure_plate`);
for (const kind of shared.kinds)
  for (const plate of ['stone_pressure_plate', 'wooden_pressure_plate', 'light_weighted_pressure_plate', 'heavy_weighted_pressure_plate', 'trip_wire', ...(SORTS.includes(kind) ? OTHERS : [])])
    scenarios[`${kind} on ${plate}`] = {
      ticks: 90,
      states: ['redstone_signal', 'powered_bit'],
      build(c) {
        if (plate === 'trip_wire') {
          c.set([-1, 0, 0], 'stone').set([1, 0, 0], 'stone');
        }
        c.set([0, 0, 0], plate);
      },
      blocks: { plate: [0, 0, 0] },
      at: {
        4: (c) => (c.one = grown(c, kind, { x: 0.5, y: THROWN.includes(kind) ? 0.6 : 0.1, z: 0.5 })),
        40: (c) => c.one?.isValid && c.one.remove(),
      },
      each: (c, t) => (t === 5 || t === 39) && follow(c, 'at', c.one),
    };
for (const button of ['stone_button', 'wooden_button', 'polished_blackstone_button', 'crimson_button'])
  scenarios[`an arrow into ${button}`] = {
    ticks: 90,
    states: ['button_pressed_bit'],
    build: (c) => (c.set([2, 1, 0], 'stone'), c.run(`setblock ${c.text([1, 1, 0])} ${button} ["facing_direction"=4]`)),
    blocks: { button: [1, 1, 0] },
    at: {
      4(c) {
        c.one = c.dimension.spawnEntity('minecraft:arrow', c.at([-1, 1.5, 0.5]));
        c.one.applyImpulse({ x: 1, y: 0, z: 0 });
      },
      60: (c) => c.one?.isValid && c.one.remove(),
    },
    each: (c, t) => t < 20 && follow(c, 'at', c.one),
  };
