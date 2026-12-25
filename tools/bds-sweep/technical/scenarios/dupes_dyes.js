// A crafter that dyes bundles and shulker boxes: does every result have what its own source held (reported otherwise by the
// Helix project's public issues)? A chest feeds it through a hopper, the next one right behind the first; the results fall into
// a chest below. `made` lists the results with their contents, `sum` all that is there.
export const options = { spacing: 11, columns: 12, settle: 30, first: [8, 8] };
export const scenarios = {};
const read = (stack) => {
  const component = stack.getComponent('minecraft:inventory');
  const box = component?.container;
  const held = [];
  for (let i = 0; box && i < box.size; i++) if (box.getItem(i)) held.push(`${box.getItem(i).typeId.slice(10)}*${box.getItem(i).amount}`);
  return `${stack.typeId.slice(10)}(${held.join(' ')})`;
};
const bundle = (c, name, item, amount) => {
  const stack = c.item(name);
  if (item) stack.getComponent('minecraft:inventory').container.addItem(c.item(item, amount));
  return stack;
};
const FEEDS = {
  'two bundles': (c) => [bundle(c, 'bundle', 'diamond', 7), c.item('red_dye'), bundle(c, 'bundle', 'emerald', 9), c.item('red_dye')],
  'a full and an empty one': (c) => [bundle(c, 'bundle', 'diamond', 7), c.item('red_dye'), bundle(c, 'bundle'), c.item('red_dye')],
  'an empty and a full one': (c) => [bundle(c, 'bundle'), c.item('red_dye'), bundle(c, 'bundle', 'emerald', 9), c.item('red_dye')],
  'two bundles, two dyes at once': (c) => [bundle(c, 'bundle', 'diamond', 7), c.item('red_dye', 2), bundle(c, 'bundle', 'emerald', 9)],
  'three bundles': (c) => [bundle(c, 'bundle', 'diamond', 7), c.item('blue_dye'), bundle(c, 'bundle', 'emerald', 9), c.item('red_dye'), bundle(c, 'bundle', 'apple', 11), c.item('green_dye')],
};
for (const [name, feed] of Object.entries(FEEDS))
  for (const every of [4, 6, 8, 10])
    scenarios[`${name}, fired every ${every}`] = {
      ticks: 260,
      build(c) {
        c.fill([-3, -1, -3], [3, 5, 3], 'barrier');
        c.fill([-2, 0, -2], [2, 4, 2], 'air');
        c.set([0, 0, 0], 'chest').set([0, 1, 0], 'crafter', { orientation: 'down_east' }).set([0, 2, 0], 'hopper', { facing_direction: 0 }).set([0, 3, 0], 'chest');
      },
      at: {
        5: (c) => feed(c).forEach((stack, i) => c.container([0, 3, 0]).setItem(i, stack)),
        ...Object.fromEntries(Array.from({ length: Math.floor(200 / every) }, (_, i) => [[12 + every * i, (c) => c.set([1, 1, 0], 'redstone_block')], [12 + every * i + every / 2, (c) => c.set([1, 1, 0], 'glass')]]).flat()),
        250: (c) => c.run(`setblock ${c.text([0, 1, 0])} air destroy`),
        259: (c) => c.entities([[-2, 0, -2], [2, 4, 2]]).forEach((e) => e.remove()),
      },
      each(c, t) {
        const box = c.container([0, 0, 0]);
        const made = [];
        for (let i = 0; box && i < box.size; i++) {
          const stack = box.getItem(i);
          if (stack) made.push(read(stack));
        }
        c.change('made', made);
        if (t === 252) for (const e of c.entities([[-2, 0, -2], [2, 4, 2]])) {
          const stack = e.getComponent('minecraft:item')?.itemStack;
          if (stack) c.note('left', read(stack));
        }
      },
    };
