// D5: one item (or a few) that several takers reach in the same ticks: hoppers under, beside and in a ring, hopper
// minecarts, a dropper that fires, a comparator clock, an item on the ground over two hoppers. Every cell twelve times;
// the items in all containers, carts and on the ground are counted every tick, and the sum must stay.
export const options = { spacing: 6, columns: 24, settle: 30, first: [8, 8] };
export const scenarios = {};
const LOW = [-2, -2, -2];
const HIGH = [2, 3, 2];
const sum = (c) => {
  let all = 0;
  for (const at of c.boxes) {
    const box = c.container(at);
    for (let i = 0; box && i < box.size; i++) all += box.getItem(i)?.amount ?? 0;
  }
  for (const e of c.entities([LOW, HIGH])) {
    if (e.typeId === 'minecraft:item') all += e.getComponent('minecraft:item').itemStack.amount;
    else {
      const box = e.getComponent('minecraft:inventory')?.container;
      for (let i = 0; box && i < box.size; i++) all += box.getItem(i)?.amount ?? 0;
    }
  }
  return all;
};
const hopper = (c, at, facing = 0) => (c.run(`setblock ${c.text(at)} hopper ["facing_direction"=${facing}]`), c.boxes.push(at));
const chest = (c, at, block = 'chest') => (c.set(at, block), c.boxes.push(at));
const cart = (c, at, kind = 'hopper_minecart') => (c.set(at, 'rail'), c.dimension.spawnEntity(`minecraft:${kind}`, c.at([at[0] + 0.5, at[1], at[2] + 0.5])));
const CASES = {
  'a hopper below and one beside': [(c) => (hopper(c, [0, -1, 0]), hopper(c, [1, 0, 0], 4), chest(c, [0, 0, 0])), (c) => c.put([0, 0, 0], 0, 'stone', 1)],
  'a hopper below that feeds one more': [(c) => (hopper(c, [0, -2, 0]), hopper(c, [0, -1, 0]), chest(c, [0, 0, 0])), (c) => c.put([0, 0, 0], 0, 'stone', 1)],
  'a ring of four hoppers': [(c) => (hopper(c, [0, 0, 0], 5), hopper(c, [1, 0, 0], 3), hopper(c, [1, 0, 1], 4), hopper(c, [0, 0, 1], 2)), (c) => c.put([0, 0, 0], 0, 'stone', 1)],
  'two hoppers that face each other': [(c) => (hopper(c, [0, 0, 0], 5), hopper(c, [1, 0, 0], 4)), (c) => c.put([0, 0, 0], 0, 'stone', 1)],
  'a hopper and a hopper minecart below': [(c) => (chest(c, [0, 0, 0]), hopper(c, [1, 0, 0], 5), hopper(c, [0, -2, 0]), cart(c, [0, -1, 0])), (c) => c.put([0, 0, 0], 0, 'stone', 1)],
  'two hopper minecarts below': [(c) => (chest(c, [0, 0, 0]), cart(c, [0, -1, 0]), cart(c, [0, -1, 0])), (c) => c.put([0, 0, 0], 0, 'stone', 1)],
  'a dropper fires as a hopper pulls': [(c) => (hopper(c, [0, -1, 0]), c.run(`setblock ${c.text([0, 0, 0])} dropper ["facing_direction"=5]`), c.boxes.push([0, 0, 0]), chest(c, [1, 0, 0])), (c, i) => (c.put([0, 0, 0], 0, 'stone', 1), (c.fire = i % 6))],
  'a dropper into a hopper that feeds it': [(c) => (c.run(`setblock ${c.text([0, 0, 0])} dropper ["facing_direction"=1]`), c.boxes.push([0, 0, 0]), hopper(c, [0, 1, 0], 0)), (c, i) => (c.put([0, 0, 0], 0, 'stone', 2), (c.fire = i % 6))],
  'an item over two hoppers': [(c) => (hopper(c, [0, 0, 0]), hopper(c, [1, 0, 0])), (c) => c.dimension.spawnItem(c.item('stone', 1), c.at([1, 1.2, 0.5])).clearVelocity()],
  'an item over a hopper and a hopper minecart': [(c) => (hopper(c, [0, 0, 0]), c.set([1, -1, 0], 'stone'), cart(c, [1, 0, 0])), (c) => c.dimension.spawnItem(c.item('stone', 1), c.at([1, 1.2, 0.5])).clearVelocity()],
  'a chest that breaks as a hopper pulls': [(c) => (hopper(c, [0, -1, 0]), chest(c, [0, 0, 0])), (c, i) => (c.put([0, 0, 0], 0, 'stone', 16), (c.broken = 10 + i))],
  'a hopper that breaks as it pushes': [(c) => (chest(c, [0, -1, 0]), hopper(c, [0, 0, 0])), (c, i) => (c.put([0, 0, 0], 0, 'stone', 16), (c.broken = 10 + i))],
  'a chest minecart that dies over a hopper': [(c) => (hopper(c, [0, -1, 0]), (c.cart = cart(c, [0, 0, 0], 'chest_minecart'))), (c, i) => (c.cart.getComponent('minecraft:inventory').container.setItem(0, c.item('stone', 16)), (c.dies = 10 + i))],
  'a hopper pushed by a piston as it pulls': [(c) => (chest(c, [0, 1, 0]), hopper(c, [0, 0, 0]), c.run(`setblock ${c.text([-1, 0, 0])} sticky_piston ["facing_direction"=4]`), c.boxes.push([1, 0, 0])), (c, i) => (c.put([0, 1, 0], 0, 'stone', 16), (c.pushed = 10 + i))],
};
for (const [name, [build, start]] of Object.entries(CASES))
  for (let i = 0; i < 12; i++)
    scenarios[`${name}, ${i}`] = {
      ticks: 90,
      build: (c) => ((c.boxes = []), build(c)),
      at: {
        3: (c) => (start(c, i), (c.first = sum(c)), c.note('put in', c.first)),
        88: (c) => (c.note('at the end', sum(c)), c.entities([LOW, HIGH]).forEach((e) => e.remove())),
      },
      each(c, t) {
        if (t <= 3 || t > 87) return;
        // Set off in a tick of its own each time.
        if (c.fire !== undefined && t >= 10 + c.fire && t < 70) c.run(`setblock ${c.text([0, 0, 1])} ${Math.floor((t - 10 - c.fire) / 4) % 2 ? 'air' : 'redstone_block'}`, false);
        if (t === c.broken) c.run(`setblock ${c.text([0, 0, 0])} air destroy`, false);
        if (t === c.dies) c.cart.kill();
        if (t === c.pushed) c.run(`setblock ${c.text([-2, 0, 0])} redstone_block`, false);
        c.change('sum', sum(c));
      },
    };
