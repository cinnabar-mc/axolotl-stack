// Machines players build, from commands. A machine is laid out in (along, up) and turned into a direction.
const TURN = {
  // direction: [offset of (along, up), piston facing ahead, piston facing back, observer ahead, observer back]
  east: [(a, u) => [a, u, 0], 4, 5, 'east', 'west'],
  west: [(a, u) => [-a, u, 0], 5, 4, 'west', 'east'],
  south: [(a, u) => [0, u, a], 2, 3, 'south', 'north'],
  north: [(a, u) => [0, u, -a], 3, 2, 'north', 'south'],
  up: [(a, u) => [u, a, 0], 1, 0, 'up', 'down'],
  down: [(a, u) => [u, -a, 0], 0, 1, 'down', 'up'],
};
export const cell = (direction, a, u, from = [0, 0, 0]) => TURN[direction][0](a, u).map((n, i) => n + from[i]);

// A one-way flying machine of eight blocks: the piston of the rear half pushes the front half on, the sticky
// piston of the front half pulls the rear half after it; each half carries the observer that starts it, which
// lands powered. `start` gives the first pulse.
export function flyer(c, direction, from = [0, 0, 0], block = 'slime') {
  const [, ahead, back, eyeAhead, eyeBack] = TURN[direction];
  const at = (a, u) => cell(direction, a, u, from);
  const eye = (side) => ({ 'minecraft:facing_direction': side });
  // Without block updates in between it cannot start half built: the pistons come last.
  c.set(at(0, 1), block);
  c.set(at(1, 1), block);
  c.set(at(2, 0), block);
  c.set(at(3, 0), block);
  c.set(at(1, 0), 'piston', { facing_direction: ahead });
  c.set(at(2, 1), 'sticky_piston', { facing_direction: back });
  c.set(at(0, 0), 'observer', eye(eyeBack));
  c.set(at(3, 1), 'observer', eye(eyeAhead));
}
export const start = (c, direction, from = [0, 0, 0]) => c.set(cell(direction, -1, 0, from), 'stone');

// What stands along a machine's way, one letter a block.
const LETTER = { air: '.', slime: 'S', honey_block: 'H', piston: 'P', sticky_piston: 'Q', observer: 'O', moving_block: 'm',
  piston_arm_collision: '-', sticky_piston_arm_collision: '=', stone: '#', redstone_block: 'R' };
export function strip(c, direction, from, first, last, ups = [0, 1]) {
  return ups.map((u) => {
    let row = '';
    for (let a = first; a <= last; a++) {
      const name = c.describe(cell(direction, a, u, from)).replace(/\[.*/, '');
      row += name === 'unloaded' ? '~' : LETTER[name] ?? '?';
    }
    return row;
  }).join(' ');
}
