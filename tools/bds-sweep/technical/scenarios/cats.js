// M9: which blocks a tamed cat sits on, how often and for how long: a cat a pen, 6,000 ticks, and every block it might like 4 blocks off, alone and with a
// block on top. `on` is the block it stands on when that changes.
import { pens, put } from './pens.js';

export const options = { spacing: 16, columns: 28, settle: 20, first: [8, 8], time: 'noon' };
export const scenarios = {};
const add = pens(scenarios);
const SEATS = { chest: ['chest'], trapped_chest: ['trapped_chest'], copper_chest: ['copper_chest'], barrel: ['barrel'], ender_chest: ['ender_chest'], furnace: ['furnace'], lit_furnace: ['lit_furnace'], lit_smoker: ['lit_smoker'], bed: ['bed'], stone: ['stone'] };
for (const [seat, [block]] of Object.entries(SEATS))
  for (const cover of ['', ' covered'])
    for (const copy of [1, 2, 3])
      add(`cat and ${seat}${cover} ${copy}`, 6000, {
        build(c) {
          c.set([4, 0, 0], block);
          if (seat === 'bed') c.set([4, 0, 1], block, { head_piece_bit: true });
          if (cover) c.fill([4, 1, 0], [4, 1, seat === 'bed' ? 1 : 0], 'stone');
        },
        act: { 2: (c) => (c.one = put(c, 'cat', 'cat', [-3.5, 0, 0.5], { event: 'minecraft:on_tame' })) },
        each(c) {
          if (!c.one.isValid) return c.change('gone', true);
          const { x, y, z } = c.one.location;
          const [dx, dy, dz] = [x - c.origin.x, y - c.origin.y, z - c.origin.z];
          c.change('on', dy > 0.2 ? [Math.floor(dx), Math.round(dy * 1e3) / 1e3, Math.floor(dz)] : null);
        },
      });
