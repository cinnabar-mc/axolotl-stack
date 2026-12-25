// D1: does BDS double what a piston moves in the tick it breaks, falls or is lit? One thing on, beside or in the way of
// what moves; afterwards every block, item and actor of its kind in the cell is counted. One in, more than one out is a
// duplication.
export const options = { spacing: 8, columns: 24, settle: 30, first: [8, 8], rules: ['tntexplodes false', 'dofiretick false'] };
export const scenarios = {};
const LOW = [-3, 0, -3];
const HIGH = [4, 5, 3];
// Blocks and what they drop, by one name.
const ITEM = { redstone_wire: 'redstone', trip_wire: 'string', standing_sign: 'oak_sign', wall_sign: 'oak_sign', snow_layer: 'snowball', unpowered_repeater: 'repeater', unlit_redstone_torch: 'redstone_torch', wheat: 'wheat_seeds', bed: 'bed' };
const count = (c, block) => {
  let blocks = 0;
  for (let x = LOW[0]; x <= HIGH[0]; x++) for (let y = LOW[1]; y <= HIGH[1]; y++) for (let z = LOW[2]; z <= HIGH[2]; z++) if (c.describe([x, y, z]).split('[')[0] === block) blocks++;
  let items = 0;
  const actors = [];
  for (const e of c.entities([LOW, HIGH])) {
    if (e.typeId === 'minecraft:item') {
      const [name, amount] = c.stackOf(e).split(/[* ]/);
      if (name === block || name === ITEM[block]) items += Number(amount) || 1;
    } else actors.push(e.typeId.slice(10));
  }
  return { blocks, items, ...(actors.length ? { actors: actors.sort() } : {}) };
};
// `build` lays all but the power; `power` is set to redstone at tick 10 and taken away at 30; `more` acts by tick.
const cell = (name, block, build, power, more = {}, ticks = 80) => {
  scenarios[name] = {
    ticks,
    build,
    at: {
      8: (c) => c.note('before', count(c, block)),
      10: (c) => (power.forEach((at) => c.run(`setblock ${c.text(at)} redstone_block`, false)), more[10]?.(c)),
      30: (c) => (power.forEach((at) => c.run(`setblock ${c.text(at)} air`, false)), more[30]?.(c)),
      ...Object.fromEntries(Object.entries(more).filter(([t]) => t !== '10' && t !== '30')),
      [ticks - 2]: (c) => (c.note('after', count(c, block)), c.entities([LOW, HIGH]).forEach((e) => e.remove())),
    },
  };
};
const THINGS = ['rail', 'golden_rail', 'detector_rail', 'activator_rail', 'white_carpet', 'moss_carpet', 'snow_layer', 'redstone_wire', 'unpowered_repeater', 'torch', 'redstone_torch', 'stone_pressure_plate', 'wooden_pressure_plate', 'stone_button ["facing_direction"=1]', 'lever ["lever_direction"="up_north_south"]',
  'standing_sign', 'tube_coral_fan', 'dead_tube_coral_fan', 'tube_coral', 'sea_pickle', 'candle', 'flower_pot', 'cactus', 'trip_wire', 'scaffolding', 'lantern', 'bell', 'skeleton_skull', 'cake', 'turtle_egg', 'azalea', 'sand', 'gravel', 'red_sand', 'white_concrete_powder', 'anvil', 'dragon_egg', 'tnt', 'pointed_dripstone'];
for (const thing of THINGS) {
  const block = thing.split(' ')[0];
  const put = (c, at) => c.run(`setblock ${c.text(at)} ${thing}`, false);
  // On a slime block, on stone and on honey that a piston pushes along and, sticky, pulls back; and up.
  for (const carrier of ['slime', 'stone', 'honey_block']) {
    cell(`${block} on ${carrier}, pushed along`, block, (c) => (c.run(`setblock ${c.text([-1, 0, 0])} sticky_piston ["facing_direction"=4]`), c.set([0, 0, 0], carrier), put(c, [0, 1, 0])), [[-2, 0, 0]]);
    cell(`${block} on ${carrier}, pushed up`, block, (c) => (c.run(`setblock ${c.text([0, 0, 0])} sticky_piston ["facing_direction"=1]`), c.set([0, 1, 0], carrier), put(c, [0, 2, 0])), [[1, 0, 0]]);
  }
  // Itself in the way of the head, of a block and of slime; and pulled from its floor.
  cell(`${block} before the head`, block, (c) => (c.run(`setblock ${c.text([-1, 0, 0])} piston ["facing_direction"=4]`), put(c, [0, 0, 0])), [[-2, 0, 0]]);
  cell(`${block} before a pushed stone`, block, (c) => (c.run(`setblock ${c.text([-1, 0, 0])} piston ["facing_direction"=4]`), c.set([0, 0, 0], 'stone'), put(c, [1, 0, 0])), [[-2, 0, 0]]);
  cell(`${block} between two heads`, block, (c) => (c.run(`setblock ${c.text([-1, 0, 0])} piston ["facing_direction"=4]`), c.run(`setblock ${c.text([1, 0, 0])} piston ["facing_direction"=5]`), put(c, [0, 0, 0])), [[-2, 0, 0], [2, 0, 0]]);
  // Pushed in the tick its floor goes, one before and one after.
  for (const wait of [-1, 0, 1, 2, 3])
    cell(`${block} pushed ${wait} ticks after its floor went`, block, (c) => (c.set([0, 0, 0], 'stone'), c.run(`setblock ${c.text([-1, 1, 0])} piston ["facing_direction"=4]`), put(c, [0, 1, 0])), [[-2, 1, 0]], { [10 - wait]: (c) => c.run(`setblock ${c.text([0, 0, 0])} air`, false) });
}
// TNT lit and pushed at about the same time, by the power beside it.
for (const wait of [-2, -1, 0, 1, 2, 3])
  for (const how of ['by a block', 'by fire'])
    cell(`tnt lit ${how} ${wait} ticks after the push`, 'tnt', (c) => (c.run(`setblock ${c.text([-1, 0, 0])} sticky_piston ["facing_direction"=4]`), c.set([0, 0, 0], 'slime'), c.set([0, 1, 0], 'tnt')), [[-2, 0, 0]],
      { [10 + wait]: (c) => c.run(`setblock ${c.text([0, 2, 0])} ${how === 'by fire' ? 'fire' : 'redstone_block'}`, false) }, 60);
