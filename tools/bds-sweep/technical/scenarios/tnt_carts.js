// V5: TNT minecarts dropped, driven into a wall, lit by fire, flint and steel's fire, an activator rail, and hurt.
export const options = { spacing: 20, columns: 6, settle: 30, first: [16, 16], rules: ['dofiretick true'] };
export const scenarios = {};
const cart = (name, { build = () => {}, start = [0, 0, 0], at = {}, ticks = 130 }) => {
  scenarios[name] = {
    ticks,
    build,
    at: {
      ...at,
      0(c) {
        c.summon('tnt_minecart', start);
        at[0]?.(c);
      },
    },
    entities: [[-8, -1, -4], [12, 24, 4]],
  };
};
for (const h of [1, 2, 3, 4, 5, 10]) cart(`dropped from ${h}`, { start: [0, h, 0] });
for (const n of [2, 4, 8])
  cart(`into a wall after ${n} powered rails`, {
    build(c) {
      c.fill([0, 0, 0], [10, 0, 0], 'rail ["rail_direction"=1]');
      c.set([-1, 0, 0], 'stone');
      for (let x = 0; x < n; x++) (c.set([x, -1, 0], 'redstone_block'), c.set([x, 0, 0], 'golden_rail', { rail_direction: 1, rail_data_bit: true }));
      c.fill([11, 0, 0], [11, 2, 0], 'obsidian');
    },
  });
cart('on a powered activator rail', { build: (c) => (c.set([0, -1, 0], 'redstone_block'), c.set([0, 0, 0], 'activator_rail', { rail_direction: 1, rail_data_bit: true })) });
cart('fire set in its block', { at: { 20: (c) => c.set([0, 0, 0], 'fire') } });
cart('fire beside it', { at: { 20: (c) => c.set([1, 0, 0], 'fire') } });
cart('lava set in its block', { at: { 20: (c) => c.set([0, 0, 0], 'lava') } });
cart('hurt by 1', { at: { 20: (c) => c.run('damage @e[type=tnt_minecart,c=1,x=' + c.at([0, 0, 0]).x + ',y=-60,z=' + c.at([0, 0, 0]).z + ',r=3] 1 entity_attack') } });
cart('hurt by 20', { at: { 20: (c) => c.run('damage @e[type=tnt_minecart,c=1,x=' + c.at([0, 0, 0]).x + ',y=-60,z=' + c.at([0, 0, 0]).z + ',r=3] 20 entity_attack') } });
cart('killed', { at: { 20: (c) => c.run('kill @e[type=tnt_minecart,c=1,x=' + c.at([0, 0, 0]).x + ',y=-60,z=' + c.at([0, 0, 0]).z + ',r=3]') } });
cart('beside an explosion', { at: { 20: (c) => c.dimension.createExplosion(c.at([3, 1, 0]), 2, { breaksBlocks: false }) } });
